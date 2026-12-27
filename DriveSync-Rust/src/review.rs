use crate::config::{is_excluded_rel, load_exclude_patterns, FolderMapping};
use crate::rclone::{exclude_args, run_rclone_exit, spawn_no_window, trim_err};
use crate::state::{AppHandle, ReviewItem, ReviewSnapshot, ToastKind};
use chrono::Local;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::thread;

const REVIEW_ITEM_CAP: usize = 8000;

pub fn normalize_slashes(path: &str) -> String {
    path.replace('\\', "/").trim().trim_matches('/').to_string()
}

fn safe_name(rel: &str) -> String {
    let p = normalize_slashes(rel);
    p.rsplit('/').next().unwrap_or(&p).to_string()
}

fn depth(path: &str) -> usize {
    if path.is_empty() {
        0
    } else {
        path.bytes().filter(|&b| b == b'/').count() + 1
    }
}

fn is_under_any(path: &str, prefixes: &[String]) -> bool {
    let low = path.to_ascii_lowercase();
    prefixes.iter().any(|c| {
        !c.is_empty() && low.starts_with(&format!("{}/", c.to_ascii_lowercase()))
    })
}

fn try_map_remote_path(
    candidate: &str,
    folders: &[FolderMapping],
) -> Option<(String, String, String)> {
    let path = normalize_slashes(candidate);
    if path.is_empty() || path.contains('"') || path.contains('\n') || path.contains('\r') {
        return None;
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
    }
    let mut best_root: Option<String> = None;
    for f in folders {
        if !f.enabled {
            continue;
        }
        let rp = normalize_slashes(&f.remote_path);
        if rp.is_empty() || rp.contains("..") {
            continue;
        }
        let prefix = format!("{rp}/");
        if let Some(head) = path.get(..prefix.len()) {
            if path.len() > prefix.len() && head.eq_ignore_ascii_case(&prefix) {
                if best_root.as_ref().map(|b| rp.len() > b.len()).unwrap_or(true) {
                    best_root = Some(rp);
                }
            }
        }
    }
    let root = best_root?;
    let relative = path.get(root.len() + 1..)?.to_string();
    if relative.is_empty() || relative.contains("..") {
        return None;
    }
    let normalized = format!("{root}/{relative}");
    Some((root, relative, normalized))
}

fn is_soft_listing_error(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("directory not found")
        || m.contains("doesn't exist")
        || m.contains("does not exist")
        || m.contains("object not found")
}

fn try_parse_lsf_line(line: &str) -> Option<(i64, String, bool)> {
    let raw = line.trim();
    if raw.is_empty() {
        return None;
    }
    let bar = raw.find('|').or_else(|| raw.find(';'));
    match bar {
        None | Some(0) => {
            let is_dir = raw.ends_with('/');
            let rel = raw.replace('\\', "/").trim().trim_matches('/').to_string();
            if rel.is_empty() || rel.contains("..") {
                None
            } else {
                Some((0, rel, is_dir))
            }
        }
        Some(idx) => {
            let left = raw.get(..idx).unwrap_or("").trim();
            let right = raw
                .get(idx + 1..)
                .unwrap_or("")
                .trim()
                .trim_end_matches(['|', ';', ' ']);
            if let Ok(parsed) = left.parse::<i64>() {
                let is_dir = right.ends_with('/');
                let rel = right.replace('\\', "/").trim_matches('/').to_string();
                if rel.is_empty() || rel.contains("..") {
                    None
                } else {
                    Some((parsed.max(0), rel, is_dir))
                }
            } else if let Ok(parsed) = right.trim_end_matches('/').parse::<i64>() {
                let is_dir = left.ends_with('/') || right.ends_with('/');
                let rel = left.replace('\\', "/").trim_matches('/').to_string();
                if rel.is_empty() || rel.contains("..") {
                    None
                } else {
                    Some((parsed.max(0), rel, is_dir))
                }
            } else {
                let is_dir = raw.ends_with('/');
                let rel = raw.replace('\\', "/").trim_matches('/').to_string();
                if rel.is_empty() || rel.contains("..") {
                    None
                } else {
                    Some((0, rel, is_dir))
                }
            }
        }
    }
}

fn collect_local(root: &Path, current: &Path, set: &mut HashSet<String>, patterns: &[String]) {
    let rel_base = if root == current {
        String::new()
    } else {
        current
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default()
    };
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = if rel_base.is_empty() {
            name
        } else {
            format!("{rel_base}/{name}")
        };
        let probe = if meta.is_dir() { format!("{child}/") } else { child.clone() };
        if is_excluded_rel(&probe, patterns) {
            continue;
        }
        if meta.is_dir() {
            set.insert(format!("{child}/").to_ascii_lowercase());
            collect_local(root, &path, set, patterns);
        } else {
            set.insert(child.to_ascii_lowercase());
        }
    }
}

pub fn start_review_scan(state: AppHandle) -> Result<(), String> {
    {
        let mut s = state.lock().unwrap();
        if s.review.running {
            return Err("A Drive review is already running.".into());
        }
        if s.review.deleting || s.review.restoring {
            return Err("Wait until the current Drive-only operation finishes.".into());
        }
        s.review = ReviewSnapshot {
            running: true,
            status: "Listing mapped Drive folders...".into(),
            ..Default::default()
        };
    }
    thread::spawn(move || run_review_scan(state));
    Ok(())
}

fn run_review_scan(state: AppHandle) {
    let (remote, folders, rclone_path, exclude_path, base_dir) = {
        let s = state.lock().unwrap();
        (
            s.config.remote.clone(),
            s.config.folders.clone(),
            s.rclone_path.clone(),
            s.paths.exclude_path.clone(),
            s.paths.base_dir.clone(),
        )
    };

    let patterns = load_exclude_patterns(&exclude_path);
    let mut items = Vec::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();
    let mut truncated = false;
    let mut mapped = 0usize;

    for fm in &folders {
        if !fm.enabled {
            continue;
        }
        let root = normalize_slashes(&fm.remote_path);
        if root.is_empty() || root.contains("..") {
            warnings.push("Skipped a mapping with an empty or unsafe Drive path so the scan cannot target all of My Drive.".to_string());
            continue;
        }
        mapped += 1;
        {
            state.lock().unwrap().review.status = format!("Reading files on this laptop for {root}");
        }
        let local_missing = fm.local_path.is_empty() || !Path::new(&fm.local_path).is_dir();
        if local_missing {
            warnings.push(format!(
                "Local folder is missing for {root}. Everything still on Drive under that path is listed."
            ));
        }
        let mut local_set = HashSet::new();
        if !local_missing {
            let root_p = PathBuf::from(&fm.local_path);
            collect_local(&root_p, &root_p, &mut local_set, &patterns);
        }

        diff_remote(
            &state,
            &rclone_path,
            &base_dir,
            &exclude_path,
            &remote,
            &root,
            &fm.local_path,
            &folders,
            &local_set,
            &mut items,
            &mut errors,
            &mut truncated,
        );
        if truncated {
            break;
        }
    }

    // A folder that is not on Drive yet has nothing to list, which is no fault.
    let hard: Vec<String> = errors.into_iter().filter(|e| !is_soft_listing_error(e)).collect();

    let err = if mapped == 0 {
        "No mapped Drive folder to review. Add a folder with a Drive path first.".to_string()
    } else if !hard.is_empty() && items.is_empty() {
        hard.join(" ")
    } else {
        if !hard.is_empty() {
            warnings.push(hard.join(" "));
        }
        String::new()
    };

    let warn = warnings.join(" ");
    let mut s = state.lock().unwrap();
    s.review.running = false;
    s.review.active_pid = None;
    s.review.scanned = err.is_empty();
    s.review.error = err.clone();
    s.review.warning = warn;
    s.review.truncated = truncated;
    s.review.scanned_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    s.review.status = if !err.is_empty() {
        "Review failed".into()
    } else if items.is_empty() {
        "Nothing on Drive is missing from this laptop.".into()
    } else {
        format!("Found {} Drive-only items.", items.len())
    };
    s.review.items = items;
    let log_msg = if err.is_empty() {
        s.review.status.clone()
    } else {
        err
    };
    let lvl = if s.review.error.is_empty() { "info" } else { "error" };
    s.add_log(lvl, format!("Drive-only review: {log_msg}"));
    s.push_toast("Finished looking", log_msg, if lvl == "info" { ToastKind::Ok } else { ToastKind::Bad });
}

#[allow(clippy::too_many_arguments)]
fn diff_remote(
    state: &AppHandle,
    rclone_path: &str,
    base_dir: &Path,
    exclude_path: &Path,
    remote: &str,
    root: &str,
    local_root: &str,
    folders: &[FolderMapping],
    local_set: &HashSet<String>,
    items: &mut Vec<ReviewItem>,
    errors: &mut Vec<String>,
    truncated: &mut bool,
) {
    if *truncated || items.len() >= REVIEW_ITEM_CAP {
        *truncated = true;
        return;
    }
    let mut args = vec![
        "lsf".into(),
        format!("{remote}:{root}"),
        "--recursive".into(),
        "--fast-list".into(),
        "--format".into(),
        "sp".into(),
        "--separator".into(),
        "|".into(),
        "--dir-slash".into(),
    ];
    args.extend(exclude_args(exclude_path));
    {
        state.lock().unwrap().review.status = format!("Listing {root}");
    }

    let mut child = match spawn_no_window(rclone_path, &args, Some(base_dir)) {
        Ok(c) => c,
        Err(e) => {
            errors.push(format!("{root}: {e}"));
            return;
        }
    };
    {
        state.lock().unwrap().review.active_pid = Some(child.id());
    }

    let stderr_handle = child.stderr.take().map(|se| {
        thread::spawn(move || {
            let mut buf = String::new();
            let mut r = BufReader::new(se);
            let _ = r.read_to_string(&mut buf);
            buf
        })
    });

    let count_before = items.len();
    let mut published = items.len();

    if let Some(so) = child.stdout.take() {
        let reader = BufReader::new(so);
        for line in reader.lines().map_while(Result::ok) {
            let Some((size, rel, is_dir)) = try_parse_lsf_line(&line) else {
                continue;
            };
            let key = if is_dir {
                format!("{rel}/")
            } else {
                rel.clone()
            }
            .to_ascii_lowercase();
            if local_set.contains(&key) {
                continue;
            }
            let (mapped_root, relative, normalized) =
                try_map_remote_path(&format!("{root}/{rel}"), folders)
                    .unwrap_or_else(|| (root.to_string(), rel.clone(), format!("{root}/{rel}")));
            items.push(ReviewItem {
                path: normalized,
                relative: relative.clone(),
                mapping: mapped_root,
                local_root: local_root.to_string(),
                size,
                is_dir,
                name: safe_name(&relative),
            });

            if items.len() - published >= 40 {
                published = items.len();
                let mut s = state.lock().unwrap();
                s.review.items = items.clone();
                s.review.truncated = *truncated;
                s.review.status = format!("Found {} Drive-only items. Still listing {root}.", items.len());
                s.review.scanned_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            }
            if items.len() >= REVIEW_ITEM_CAP {
                *truncated = true;
                let _ = child.kill();
                break;
            }
        }
    }

    if items.len() > count_before {
        let mut s = state.lock().unwrap();
        s.review.items = items.clone();
        s.review.truncated = *truncated;
        s.review.status = format!("Found {} Drive-only items.", items.len());
        s.review.scanned_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    }

    let exit_code = child.wait().map(|x| x.code().unwrap_or(-1)).unwrap_or(-1);
    {
        state.lock().unwrap().review.active_pid = None;
    }
    let err_out = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !*truncated && exit_code != 0 {
        let msg = trim_err(&err_out, exit_code);
        errors.push(format!("{root}: {msg}"));
    }
}

fn validate_review_selection(
    s: &crate::state::SharedState,
    requested: &[String],
    action_verb: &str,
) -> Result<Vec<ReviewItem>, String> {
    if s.review.deleting || s.review.restoring {
        return Err("A Drive-only file operation is already running.".into());
    }
    if s.review.running {
        return Err(format!("Wait for the review list to finish before {action_verb}."));
    }
    if !s.review.scanned && s.review.items.is_empty() {
        return Err("Run a review first.".into());
    }
    let mut by_path: HashMap<String, ReviewItem> = HashMap::new();
    for it in &s.review.items {
        if !it.path.is_empty() {
            by_path
                .entry(it.path.to_ascii_lowercase())
                .or_insert_with(|| it.clone());
        }
    }
    let mut seen = HashSet::new();
    let mut jobs = Vec::new();
    for raw in requested {
        let (_, _, normalized) = try_map_remote_path(raw, &s.config.folders)
            .ok_or_else(|| "Refused a path outside the mapped Drive folders.".to_string())?;
        if !seen.insert(normalized.to_ascii_lowercase()) {
            continue;
        }
        let found = by_path
            .get(&normalized.to_ascii_lowercase())
            .ok_or_else(|| "Refused a path that is not in the current review list.".to_string())?;
        jobs.push(found.clone());
    }
    Ok(jobs)
}

pub fn try_begin_review_delete(state: AppHandle, requested: Vec<String>) -> Result<usize, String> {
    if requested.is_empty() {
        return Err("Select at least one item. Nothing was deleted.".into());
    }
    let jobs = {
        let mut s = state.lock().unwrap();
        let jobs = validate_review_selection(&s, &requested, "deleting")
            .map_err(|e| format!("{e} Nothing was deleted."))?;
        s.review.deleting = true;
        s.review.delete_errors.clear();
        s.review.trashed = 0;
        s.review.delete_status = format!("Moving {} items to Drive trash.", jobs.len());
        jobs
    };
    let count = jobs.len();
    thread::spawn(move || run_review_delete(state, jobs));
    Ok(count)
}

fn run_review_delete(state: AppHandle, jobs: Vec<ReviewItem>) {
    let (remote, folders, rclone_path, logs_dir) = {
        let s = state.lock().unwrap();
        (
            s.config.remote.clone(),
            s.config.folders.clone(),
            s.rclone_path.clone(),
            s.paths.logs_dir.clone(),
        )
    };
    let mut trashed = 0usize;
    let mut errors = Vec::new();
    let mut covered = Vec::new();

    let mut selected_dirs: Vec<ReviewItem> = jobs.iter().filter(|i| i.is_dir).cloned().collect();
    selected_dirs.sort_by_key(|d| depth(&d.path));

    let mut purge = Vec::new();
    for d in selected_dirs {
        if is_under_any(&d.path, &covered) {
            continue;
        }
        let Some((_, _, norm)) = try_map_remote_path(&d.path, &folders) else {
            errors.push("Skipped an unsafe folder.".to_string());
            continue;
        };
        covered.push(norm);
        purge.push(d);
    }

    let mut files_by_root: HashMap<String, Vec<String>> = HashMap::new();
    for it in &jobs {
        if it.is_dir || is_under_any(&it.path, &covered) {
            continue;
        }
        let Some((root, rel, _)) = try_map_remote_path(&it.path, &folders) else {
            errors.push("Skipped an unsafe file.".to_string());
            continue;
        };
        files_by_root.entry(root).or_default().push(rel);
    }

    for (root, rels) in files_by_root {
        let tmp = logs_dir.join(format!("trash_{}.txt", std::process::id()));
        if fs::write(&tmp, rels.join("\n").as_bytes()).is_ok() {
            let args = vec![
                "delete".into(),
                format!("{remote}:{root}"),
                "--files-from-raw".into(),
                tmp.to_string_lossy().into_owned(),
                "--drive-use-trash".into(),
            ];
            let (code, output) = run_rclone_exit(&rclone_path, &args);
            if code == 0 {
                trashed += rels.len();
            } else {
                errors.push(format!("{root}: {}", trim_err(&output, code)));
            }
            let _ = fs::remove_file(&tmp);
        }
    }

    for d in purge {
        let Some((_, _, norm)) = try_map_remote_path(&d.path, &folders) else {
            continue;
        };
        let args = vec![
            "purge".into(),
            format!("{remote}:{norm}"),
            "--drive-use-trash".into(),
        ];
        let (code, output) = run_rclone_exit(&rclone_path, &args);
        if code == 0 {
            trashed += 1;
        } else {
            errors.push(format!("{norm}: {}", trim_err(&output, code)));
        }
    }

    let mut s = state.lock().unwrap();
    let remove: HashSet<String> = jobs
        .iter()
        .map(|it| it.path.to_ascii_lowercase())
        .collect();
    s.review
        .items
        .retain(|it| !remove.contains(&it.path.to_ascii_lowercase()) && !is_under_any(&it.path, &covered));
    s.review.deleting = false;
    s.review.trashed = trashed;
    s.review.delete_errors = errors.join(" ");
    s.review.delete_status = if errors.is_empty() {
        format!("Moved {trashed} items to Drive trash.")
    } else {
        format!("Trash move finished with problems. {}", s.review.delete_errors)
    };
    s.review.scanned_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let lvl = if errors.is_empty() { "notice" } else { "error" };
    let msg = s.review.delete_status.clone();
    s.add_log(lvl, msg.clone());
    s.push_toast("Drive trash", msg, if errors.is_empty() { ToastKind::Ok } else { ToastKind::Bad });
}

pub fn try_begin_review_restore(state: AppHandle, requested: Vec<String>) -> Result<usize, String> {
    if requested.is_empty() {
        return Err("Select at least one item to restore.".into());
    }
    let jobs = {
        let mut s = state.lock().unwrap();
        let jobs = validate_review_selection(&s, &requested, "restoring")?;
        s.review.restoring = true;
        s.review.restore_errors.clear();
        s.review.restored = 0;
        s.review.restore_status = format!("Restoring {} item(s) to this PC…", jobs.len());
        jobs
    };
    let count = jobs.len();
    thread::spawn(move || run_review_restore(state, jobs));
    Ok(count)
}

fn is_path_under_base(candidate: &Path, base: &Path) -> bool {
    let c = candidate.to_string_lossy().trim_end_matches('\\').to_ascii_lowercase();
    let b = base.to_string_lossy().trim_end_matches('\\').to_ascii_lowercase();
    c == b || c.starts_with(&format!("{b}\\"))
}

fn run_review_restore(state: AppHandle, jobs: Vec<ReviewItem>) {
    let (remote, folders, rclone_path, logs_dir) = {
        let s = state.lock().unwrap();
        (
            s.config.remote.clone(),
            s.config.folders.clone(),
            s.rclone_path.clone(),
            s.paths.logs_dir.clone(),
        )
    };

    let mut root_map: HashMap<String, String> = HashMap::new();
    let mut known_locals: HashSet<String> = HashSet::new();
    for f in &folders {
        if !f.enabled || f.local_path.is_empty() {
            continue;
        }
        let rp = normalize_slashes(&f.remote_path).to_ascii_lowercase();
        root_map.entry(rp).or_insert_with(|| f.local_path.clone());
        known_locals.insert(f.local_path.trim_end_matches(['\\', '/']).to_ascii_lowercase());
    }

    let resolve_trusted = |mapped_root: &str, hint: &str| -> Option<String> {
        if let Some(m) = root_map.get(&mapped_root.to_ascii_lowercase()) {
            return Some(m.clone());
        }
        let trimmed = hint.trim_end_matches(['\\', '/']).to_ascii_lowercase();
        if !trimmed.is_empty() && known_locals.contains(&trimmed) {
            return Some(hint.to_string());
        }
        None
    };

    let mut restored = 0usize;
    let mut errors = Vec::new();
    let mut remove: HashSet<String> = HashSet::new();
    let mut covered: Vec<String> = Vec::new();

    let mut dirs: Vec<ReviewItem> = jobs.iter().filter(|i| i.is_dir).cloned().collect();
    dirs.sort_by_key(|d| depth(&d.path));

    for d in dirs {
        if is_under_any(&d.path, &covered) {
            continue;
        }
        let Some((root, rel, norm)) = try_map_remote_path(&d.path, &folders) else {
            errors.push("Skipped an unsafe folder.".to_string());
            continue;
        };
        let Some(local_root) = resolve_trusted(&root, &d.local_root) else {
            errors.push(format!("{norm}: No matching mapped folder on this PC."));
            continue;
        };
        let base_full = PathBuf::from(&local_root);
        let dest_full = if rel.is_empty() {
            base_full.clone()
        } else {
            base_full.join(rel.replace('/', "\\"))
        };
        if !is_path_under_base(&dest_full, &base_full) {
            errors.push("Skipped an unsafe local path.".to_string());
            continue;
        }
        let _ = fs::create_dir_all(&dest_full);
        let args = vec![
            "copy".into(),
            format!("{remote}:{norm}"),
            dest_full.to_string_lossy().into_owned(),
            "--ignore-existing".into(),
            "--fast-list".into(),
            "--transfers".into(),
            "4".into(),
            "--checkers".into(),
            "8".into(),
        ];
        let (code, output) = run_rclone_exit(&rclone_path, &args);
        if code == 0 {
            restored += 1;
            covered.push(norm);
            remove.insert(d.path.to_ascii_lowercase());
        } else {
            errors.push(format!("{norm}: {}", trim_err(&output, code)));
        }
    }

    let mut files_by_key: HashMap<String, (String, String, Vec<String>, Vec<String>)> = HashMap::new();
    for it in &jobs {
        if it.is_dir || is_under_any(&it.path, &covered) {
            continue;
        }
        let Some((root, rel, norm)) = try_map_remote_path(&it.path, &folders) else {
            errors.push("Skipped an unsafe file.".to_string());
            continue;
        };
        let Some(local_root) = resolve_trusted(&root, &it.local_root) else {
            errors.push(format!("{norm}: No matching mapped folder on this PC."));
            continue;
        };
        let base_full = PathBuf::from(&local_root);
        let dest_full = base_full.join(rel.replace('/', "\\"));
        if !is_path_under_base(&dest_full, &base_full) {
            errors.push("Skipped an unsafe local path.".to_string());
            continue;
        }
        let key = format!("{}|{}", root.to_ascii_lowercase(), local_root.to_ascii_lowercase());
        let entry = files_by_key.entry(key).or_insert_with(|| {
            (root.clone(), local_root.clone(), Vec::new(), Vec::new())
        });
        entry.2.push(rel);
        entry.3.push(it.path.to_ascii_lowercase());
    }

    for (_, (remote_root, base_full, rels, item_paths)) in files_by_key {
        let _ = fs::create_dir_all(&base_full);
        let tmp = logs_dir.join(format!("restore_{}.txt", std::process::id()));
        if fs::write(&tmp, rels.join("\n").as_bytes()).is_ok() {
            let args = vec![
                "copy".into(),
                format!("{remote}:{remote_root}"),
                base_full,
                "--files-from-raw".into(),
                tmp.to_string_lossy().into_owned(),
                "--ignore-existing".into(),
                "--fast-list".into(),
                "--transfers".into(),
                "4".into(),
                "--checkers".into(),
                "8".into(),
            ];
            let (code, output) = run_rclone_exit(&rclone_path, &args);
            if code == 0 {
                restored += rels.len();
                for p in item_paths {
                    remove.insert(p);
                }
            } else {
                errors.push(format!("{remote_root}: {}", trim_err(&output, code)));
            }
            let _ = fs::remove_file(&tmp);
        }
    }

    let mut s = state.lock().unwrap();
    if !remove.is_empty() {
        s.review
            .items
            .retain(|it| !remove.contains(&it.path.to_ascii_lowercase()) && !is_under_any(&it.path, &covered));
        s.review.scanned_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    }
    s.review.restoring = false;
    s.review.restored = restored;
    s.review.restore_errors = errors.join(" ");
    s.review.restore_status = if errors.is_empty() {
        format!("Restored {restored} item(s) to this PC (existing files kept safely).")
    } else {
        format!("Restore finished with problems. {}", s.review.restore_errors)
    };
    let lvl = if errors.is_empty() { "info" } else { "error" };
    let msg = s.review.restore_status.clone();
    s.add_log(lvl, msg.clone());
    s.push_toast("Brought back", msg, if errors.is_empty() { ToastKind::Ok } else { ToastKind::Bad });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_try_parse_lsf_line() {
        assert_eq!(
            try_parse_lsf_line("1048576|docs/report.pdf"),
            Some((1048576, "docs/report.pdf".into(), false))
        );
        assert_eq!(
            try_parse_lsf_line("-1|photos/2026/"),
            Some((0, "photos/2026".into(), true))
        );
        assert_eq!(try_parse_lsf_line("100|../escape.txt"), None);
    }

    #[test]
    fn test_try_map_remote_path_safety() {
        let folders = vec![FolderMapping {
            enabled: true,
            local_path: r"D:\Documents".into(),
            remote_path: "LaptopSync/Documents".into(),
            archive_upload: false,
        }];
        let hit = try_map_remote_path("LaptopSync/Documents/sub/file.txt", &folders);
        assert_eq!(
            hit,
            Some((
                "LaptopSync/Documents".into(),
                "sub/file.txt".into(),
                "LaptopSync/Documents/sub/file.txt".into()
            ))
        );
        assert_eq!(try_map_remote_path("OtherRoot/secret.txt", &folders), None);
        assert_eq!(try_map_remote_path("LaptopSync/Documents/../evil", &folders), None);
    }
}
