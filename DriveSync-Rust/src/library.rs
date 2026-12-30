use crate::config::{compare_arg, is_excluded_rel, load_exclude_patterns};
use crate::rclone::{
    current_speed_of, drain_pipes, free_rc_port, query_rc_stats, rc_args, rc_port_of, run_rclone_exit,
    spawn_no_window, trim_err,
};
use crate::state::{AppHandle, DriveBrowserItem, PendingUpload, PreviewSnapshot, ToastKind};
use crate::win::{kill_pid, list_rclone_commands, winfsp_installed};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

// --- Preview Scan ---

pub fn begin_preview_scan(state: AppHandle, local_path: &str) {
    let (roots, exclude_path) = {
        let mut s = state.lock().unwrap();
        let mut roots = Vec::new();
        if !local_path.is_empty() && Path::new(local_path).is_dir() {
            roots.push(local_path.to_string());
        } else {
            for f in &s.config.folders {
                if f.enabled && Path::new(&f.local_path).is_dir() {
                    roots.push(f.local_path.clone());
                }
            }
        }
        s.preview = PreviewSnapshot {
            running: !roots.is_empty(),
            error: if roots.is_empty() {
                "No folder to scan.".into()
            } else {
                String::new()
            },
            ..Default::default()
        };
        (roots, s.paths.exclude_path.clone())
    };

    if roots.is_empty() {
        return;
    }

    thread::spawn(move || {
        let patterns = load_exclude_patterns(&exclude_path);
        let mut total_files = 0i64;
        let mut total_bytes = 0i64;
        let mut capped = false;
        let mut size_rank: Vec<(String, i64)> = Vec::new();
        let mut count_rank: Vec<(String, i64)> = Vec::new();
        let mut per_folder: Vec<(String, i64, i64)> = Vec::new();

        for root in &roots {
            let mut root_files = 0i64;
            let mut root_bytes = 0i64;
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if p.is_dir() {
                    if is_excluded_rel(&format!("{name}/"), &patterns) {
                        continue;
                    }
                    let (mut sub_files, mut sub_bytes) = (0i64, 0i64);
                    walk_preview(&p, &name, &patterns, &mut sub_files, &mut sub_bytes, &mut total_files, &mut capped);
                    total_files += sub_files;
                    total_bytes += sub_bytes;
                    root_files += sub_files;
                    root_bytes += sub_bytes;
                    size_rank.push((name.clone(), sub_bytes));
                    count_rank.push((name, sub_files));
                    if capped {
                        break;
                    }
                } else if p.is_file() {
                    if is_excluded_rel(&name, &patterns) {
                        continue;
                    }
                    total_files += 1;
                    root_files += 1;
                    let len = entry.metadata().map(|m| m.len() as i64).unwrap_or(0);
                    total_bytes += len;
                    root_bytes += len;
                }
            }
            per_folder.push((root.clone(), root_files, root_bytes));
            if capped {
                break;
            }
        }

        size_rank.sort_by(|a, b| b.1.cmp(&a.1));
        count_rank.sort_by(|a, b| b.1.cmp(&a.1));
        size_rank.truncate(8);
        count_rank.truncate(8);

        let mut s = state.lock().unwrap();
        s.preview.running = false;
        s.push_toast("Counted", format!("{total_files} files would be copied."), ToastKind::Ok);
        s.preview.files = total_files;
        s.preview.bytes = total_bytes;
        s.preview.capped = capped;
        s.preview.largest = size_rank;
        s.preview.busiest = count_rank;
        s.preview.per_folder = per_folder;
    });
}

fn walk_preview(
    dir: &Path,
    rel: &str,
    patterns: &[String],
    sub_files: &mut i64,
    sub_bytes: &mut i64,
    total_files: &mut i64,
    capped: &mut bool,
) {
    if *capped || *total_files + *sub_files > 250_000 {
        *capped = true;
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = format!("{rel}/{name}");
        if p.is_dir() && is_excluded_rel(&format!("{child}/"), patterns) || is_excluded_rel(&child, patterns) {
            continue;
        }
        if p.is_file() {
            *sub_files += 1;
            *sub_bytes += entry.metadata().map(|m| m.len() as i64).unwrap_or(0);
            if *total_files + *sub_files > 250_000 {
                *capped = true;
                return;
            }
        } else if p.is_dir() {
            walk_preview(&p, &child, patterns, sub_files, sub_bytes, total_files, capped);
            if *capped {
                return;
            }
        }
    }
}

// --- Drive Browser ---

pub fn begin_drive_list(state: AppHandle, sub: &str) {
    let clean = sub.replace('\\', "/").trim().trim_matches('/').to_string();
    if clean.contains("..") || clean.contains('"') {
        let mut s = state.lock().unwrap();
        s.drive_browser.error = "That Drive path is not valid.".into();
        s.drive_browser.busy = false;
        return;
    }
    let (remote, rclone_path) = {
        let mut s = state.lock().unwrap();
        s.drive_browser.busy = true;
        s.drive_browser.path = clean.clone();
        s.drive_browser.error.clear();
        (s.config.remote.clone(), s.rclone_path.clone())
    };

    thread::spawn(move || {
        let spec = format!("{remote}:{clean}");
        let (code, output) = run_rclone_exit(
            &rclone_path,
            &["lsjson".into(), spec, "--max-depth".into(), "1".into()],
        );
        let mut items = Vec::new();
        let mut error = String::new();
        if code != 0 {
            error = trim_err(&output, code);
        } else if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&output) {
            for row in arr {
                let name = row
                    .get("Name")
                    .or_else(|| row.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let path = row
                    .get("Path")
                    .or_else(|| row.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&name)
                    .to_string();
                let size = row
                    .get("Size")
                    .or_else(|| row.get("size"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                let is_dir = row
                    .get("IsDir")
                    .or_else(|| row.get("isDir"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                items.push(DriveBrowserItem {
                    name,
                    path,
                    size,
                    is_dir,
                });
            }
            items.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
        } else {
            error = "Could not parse Drive listing.".into();
        }
        let mut s = state.lock().unwrap();
        s.drive_browser.items = items;
        s.drive_browser.loaded_at = if error.is_empty() { chrono::Local::now().format("%H:%M:%S").to_string() } else { String::new() };
        s.drive_browser.error = error;
        s.drive_browser.busy = false;
    });
}

// --- Folder & Single File Download ---

pub fn start_backup(state: AppHandle, remote_sub: &str, local_dir: &str) -> Result<(), String> {
    let clean_remote = remote_sub.replace('\\', "/").trim().trim_matches('/').to_string();
    if clean_remote.is_empty() || clean_remote.contains("..") || clean_remote.contains(':') {
        return Err("Enter a Drive folder such as LaptopSync/Documents.".into());
    }
    if local_dir.trim().is_empty() || local_dir.contains("..") {
        return Err("Enter a folder on this PC, such as D:\\DriveBackup.".into());
    }
    fs::create_dir_all(local_dir).map_err(|e| format!("Could not create that folder. {e}"))?;

    let (remote, bw_arg, rclone_path, base_dir, blog) = {
        let mut s = state.lock().unwrap();
        if s.backup.running {
            return Err("A download is already running.".into());
        }
        let rem = s.config.remote.clone();
        s.backup.running = true;
        s.backup.error = false;
        s.backup.remote_path = clean_remote.clone();
        s.backup.local_path = local_dir.to_string();
        s.backup.bytes = 0;
        s.backup.total_bytes = 0;
        s.backup.speed = 0.0;
        s.backup.status = format!(
            "Downloading {rem}:{clean_remote} into {local_dir}. Files already there at the same size are skipped."
        );
        (
            rem,
            s.config.bwlimit_arg(),
            s.rclone_path.clone(),
            s.paths.base_dir.clone(),
            s.paths.logs_dir.join("backup_session.log"),
        )
    };

    let dest = local_dir.to_string();
    let source = format!("{remote}:{clean_remote}");
    thread::spawn(move || {
        let _ = fs::remove_file(&blog);
        let args = vec![
            "copy".into(),
            source,
            dest.clone(),
            "--size-only".into(),
            "--fast-list".into(),
            "--bwlimit".into(),
            bw_arg,
            "--transfers".into(),
            "4".into(),
            "--checkers".into(),
            "8".into(),
            "--retries".into(),
            "8".into(),
            "--retries-sleep".into(),
            "5s".into(),
            "--low-level-retries".into(),
            "10".into(),
            "--timeout".into(),
            "10m".into(),
            "--stats".into(),
            "2s".into(),
            "--stats-one-line".into(),
            "--log-level".into(),
            "INFO".into(),
            "--log-file".into(),
            blog.to_string_lossy().into_owned(),
        ];
        run_download_process(state, &rclone_path, &args, &base_dir, &blog, format!("Download finished in {dest}."));
    });
    Ok(())
}

pub fn start_file_download(state: AppHandle, remote_path: &str, local_dir: &str) -> Result<(), String> {
    let clean_remote = remote_path.replace('\\', "/").trim().trim_matches('/').to_string();
    if clean_remote.is_empty() || clean_remote.contains("..") || clean_remote.contains('"') {
        return Err("Choose a file on Drive.".into());
    }
    if local_dir.trim().is_empty() {
        return Err("Choose a folder on this PC first.".into());
    }
    fs::create_dir_all(local_dir).map_err(|e| e.to_string())?;
    let file_name = clean_remote.rsplit('/').next().unwrap_or(&clean_remote);
    let dest = Path::new(local_dir).join(file_name);

    let (remote, cmp_mode, bw_arg, rclone_path, base_dir, blog) = {
        let mut s = state.lock().unwrap();
        if s.backup.running {
            return Err("A download is already running.".into());
        }
        s.backup.running = true;
        s.backup.error = false;
        s.backup.remote_path = clean_remote.clone();
        s.backup.local_path = dest.to_string_lossy().into_owned();
        s.backup.bytes = 0;
        s.backup.total_bytes = 0;
        s.backup.speed = 0.0;
        s.backup.status = format!("Downloading {clean_remote}.");
        (
            s.config.remote.clone(),
            s.config.compare_mode.clone(),
            s.config.bwlimit_arg(),
            s.rclone_path.clone(),
            s.paths.base_dir.clone(),
            s.paths.logs_dir.join("backup_session.log"),
        )
    };

    thread::spawn(move || {
        let _ = fs::remove_file(&blog);
        let mut args = vec![
            "copyto".into(),
            format!("{remote}:{clean_remote}"),
            dest.to_string_lossy().into_owned(),
        ];
        let cmp = compare_arg(&cmp_mode);
        if !cmp.is_empty() {
            args.push(cmp.into());
        }
        args.extend([
            "--bwlimit".into(),
            bw_arg,
            "--retries".into(),
            "8".into(),
            "--stats".into(),
            "2s".into(),
            "--stats-one-line".into(),
            "--log-level".into(),
            "INFO".into(),
            "--log-file".into(),
            blog.to_string_lossy().into_owned(),
        ]);
        let msg = format!("Saved {}.", dest.display());
        run_download_process(state, &rclone_path, &args, &base_dir, &blog, msg);
    });
    Ok(())
}

fn run_download_process(
    state: AppHandle,
    rclone_path: &str,
    args: &[String],
    base_dir: &Path,
    blog: &Path,
    done_msg: String,
) {
    match spawn_no_window(rclone_path, args, Some(base_dir)) {
        Ok(mut child) => {
            {
                state.lock().unwrap().backup.active_pid = Some(child.id());
            }
            let stderr_tail = drain_pipes(&mut child);
            loop {
                match child.try_wait() {
                    Ok(Some(st)) => {
                        read_backup_progress(&state, blog);
                        let code = st.code().unwrap_or(-1);
                        let why = stderr_tail.join().unwrap_or_default();
                        let mut s = state.lock().unwrap();
                        s.backup.running = false;
                        // cancel_backup takes the pid, and has already set the status.
                        let cancelled = s.backup.active_pid.take().is_none();
                        s.backup.error = code != 0 && !cancelled;
                        if !cancelled {
                            s.backup.status = if code == 0 {
                                done_msg
                            } else {
                                format!("Download stopped. {}", trim_err(&why, code))
                            };
                            let (title, kind) = if code == 0 { ("Download finished", ToastKind::Ok) } else { ("Download stopped", ToastKind::Bad) };
                            let detail = s.backup.status.clone();
                            s.push_toast(title, detail, kind);
                        }
                        break;
                    }
                    _ => {
                        read_backup_progress(&state, blog);
                        if state.lock().unwrap().shutting_down {
                            let _ = child.kill();
                            break;
                        }
                        thread::sleep(Duration::from_millis(800));
                    }
                }
            }
        }
        Err(e) => {
            let mut s = state.lock().unwrap();
            s.backup.running = false;
            s.backup.error = true;
            s.backup.status = format!("Download failed. {e}");
        }
    }
}

pub fn cancel_backup(state: &AppHandle) {
    let pid = {
        let mut s = state.lock().unwrap();
        s.backup.status = "Download cancelled.".into();
        s.backup.active_pid.take()
    };
    if let Some(p) = pid {
        kill_pid(p);
    }
}

fn read_backup_progress(state: &AppHandle, log: &Path) {
    let Ok(mut f) = fs::File::open(log) else {
        return;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(2500);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    // The window can start in the middle of a character.
    let tail = String::from_utf8_lossy(&bytes);
    let Some(mark) = tail.rfind("Transferred:") else {
        return;
    };
    let line = tail[mark..].lines().next().unwrap_or("");
    if let Some((sent, total, spd)) = parse_transferred_stats_line(line) {
        let mut s = state.lock().unwrap();
        s.backup.bytes = sent;
        s.backup.total_bytes = total;
        s.backup.speed = spd;
    }
}

fn parse_transferred_stats_line(line: &str) -> Option<(i64, i64, f64)> {
    // e.g. "Transferred:   12.34 MiB / 50.00 MiB, 25%, 4.50 MiB/s, ETA 8s"
    let after = line.split("Transferred:").nth(1)?;
    let parts: Vec<&str> = after.split(',').collect();
    if parts.is_empty() {
        return None;
    }
    let (sent_s, tot_s) = parts[0].split_once('/')?;
    let sent = parse_rclone_size_token(sent_s);
    let total = parse_rclone_size_token(tot_s);
    let mut speed = 0.0;
    for p in parts.iter().skip(1) {
        if let Some(spd_part) = p.trim().strip_suffix("/s") {
            speed = parse_rclone_size_token(spd_part) as f64;
            break;
        }
    }
    Some((sent, total, speed))
}

fn parse_rclone_size_token(tok: &str) -> i64 {
    let t = tok.trim();
    let split_at = t
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(t.len());
    let num: f64 = t[..split_at].trim().parse().unwrap_or(0.0);
    let unit = t[split_at..].trim().to_ascii_uppercase();
    let mul = if unit.starts_with('K') {
        1024.0
    } else if unit.starts_with('M') {
        1024.0 * 1024.0
    } else if unit.starts_with('G') {
        1024.0 * 1024.0 * 1024.0
    } else if unit.starts_with('T') {
        1024.0 * 1024.0 * 1024.0 * 1024.0
    } else {
        1.0
    };
    (num * mul) as i64
}

// --- Drive Letter Mount & VFS Cache ---

static LAST_MOUNT_SCAN: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

pub fn refresh_mount_state(state: &AppHandle, force_scan: bool) {
    let has_winfsp = winfsp_installed();
    let (cache_dir, current_pid, rc_port, def_letter, def_remote) = {
        let mut s = state.lock().unwrap();
        if s.preview_ui {
            // Shows what the cache holds, but never adopts or stops a real mount.
            s.mount.pending = pending_uploads(&s.paths.vfs_cache_dir);
            return;
        }
        s.mount.winfsp_installed = has_winfsp;
        (
            s.paths.vfs_cache_dir.clone(),
            s.mount.pid,
            s.mount.rc_port,
            s.config.mount_letter.clone(),
            s.config.mount_remote.clone(),
        )
    };

    if let Some(pid) = current_pid {
        if crate::win::is_pid_alive(pid) {
            let cache_bytes = folder_bytes(&cache_dir);
            let mut pending = pending_uploads(&cache_dir);
            let was_sending = !state.lock().unwrap().mount.pending.is_empty();
            let stats = if was_sending || !pending.is_empty() { rc_port.and_then(query_rc_stats) } else { None };
            let total = stats.as_ref().map(|s| add_progress(&mut pending, s));
            let mut s = state.lock().unwrap();
            s.mount.running = true;
            s.mount.cache_bytes = cache_bytes;
            // Reading a file from the letter counts in rclone's total too, so only what the waiting
            // files lost is taken, and never more than went over the line: a file can be deleted.
            let sent = match (s.mount.rc_total, total) {
                (Some(old), Some(new)) => sent_between(&s.mount.pending, &pending).min((new - old).max(0)),
                _ => 0,
            };
            s.mount.rc_total = total;
            s.mount.meter.add(sent);
            let (before, now) = (s.mount.pending.len(), pending.len());
            s.mount.pending = pending;
            if before > 0 && now == 0 {
                let letter = s.mount.letter.clone();
                s.add_log("upload", format!("Everything pasted into {letter}: is on Drive."));
                s.push_toast(
                    "Uploads finished",
                    format!("Everything pasted into {letter}: is on Drive."),
                    ToastKind::Ok,
                );
            }
            return;
        } else {
            let mut s = state.lock().unwrap();
            s.mount.pid = None;
            s.mount.running = false;
            if s.mount.status.to_ascii_lowercase().contains("shows") {
                s.mount.status = "Drive letter is off.".into();
            }
        }
    }

    let should_scan = force_scan
        || LAST_MOUNT_SCAN
            .lock()
            .map(|g| g.map(|t| t.elapsed() >= Duration::from_secs(3)).unwrap_or(true))
            .unwrap_or(true);
    if should_scan {
        if let Ok(mut g) = LAST_MOUNT_SCAN.lock() {
            *g = Some(Instant::now());
        }
        for (pid, cmd) in list_rclone_commands() {
            if let Some((letter, remote_sub, source_label)) = parse_mount_cmd(&cmd) {
                let cache_bytes = folder_bytes(&cache_dir);
                let mut s = state.lock().unwrap();
                s.mount.pid = Some(pid);
                s.mount.rc_port = rc_port_of(&cmd);
                s.mount.running = true;
                s.mount.letter = letter.clone();
                s.mount.remote_path = remote_sub.clone();
                s.mount.error = false;
                s.mount.cache_bytes = cache_bytes;
                s.mount.status = format!(
                    "Drive letter {letter}: shows {}. Pasting a file here uploads it. Copying a file out saves a copy on this PC.",
                    if remote_sub.is_empty() { "all of Google Drive" } else { &source_label }
                );
                return;
            }
        }
    }

    let cache_bytes = folder_bytes(&cache_dir);
    let pending = pending_uploads(&cache_dir);
    let mut s = state.lock().unwrap();
    s.mount.pending = pending;
    s.mount.running = false;
    if s.mount.letter.is_empty() {
        s.mount.letter = def_letter;
    }
    if s.mount.remote_path.is_empty() {
        s.mount.remote_path = def_remote;
    }
    s.mount.cache_bytes = cache_bytes;
}

/// What the user should do while pasted files are still going up.
pub fn pending_note(m: &crate::state::MountState) -> String {
    if m.running {
        "They are safe on this laptop until Drive has them. Keep it on and online; you can close DriveSync.".into()
    } else {
        "They are safe on this laptop, but nothing is being sent. Turn the drive letter on to continue.".into()
    }
}

/// Files written to the drive letter that Drive does not have yet. rclone's own cache
/// records are the authority; `add_progress` adds what a running mount knows.
fn pending_uploads(cache_dir: &Path) -> Vec<PendingUpload> {
    let mut out = Vec::new();
    collect_unsent(&cache_dir.join("vfsMeta"), "", &mut out);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Returns all bytes that the mount has moved since it started.
fn add_progress(pending: &mut [PendingUpload], stats: &serde_json::Value) -> i64 {
    for t in stats.get("transferring").and_then(|t| t.as_array()).into_iter().flatten() {
        let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let size = t.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
        // The cache puts the name of the remote, and the mounted folder, in front.
        let same = |p: &str| p.strip_suffix(name).is_some_and(|rest| rest.is_empty() || rest.ends_with('/'));
        if let Some(p) = pending.iter_mut().find(|p| p.size == size && same(&p.path)) {
            p.bytes = t.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
            p.speed = current_speed_of(t);
        }
    }
    stats.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0)
}

/// What the files in `before` have sent since then. One that is gone from the list has arrived.
fn sent_between(before: &[PendingUpload], now: &[PendingUpload]) -> i64 {
    let done: std::collections::HashMap<&str, i64> = now.iter().map(|p| (p.path.as_str(), p.bytes)).collect();
    before.iter().map(|p| (done.get(p.path.as_str()).copied().unwrap_or(p.size) - p.bytes).max(0)).sum()
}

fn collect_unsent(dir: &Path, inside: &str, out: &mut Vec<PendingUpload>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if inside.is_empty() { name.clone() } else { format!("{inside}/{name}") };
        if path.is_dir() {
            collect_unsent(&path, &rel, out);
            continue;
        }
        let meta = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        if let Some(m) = meta.filter(|m| m.get("Dirty").and_then(|d| d.as_bool()) == Some(true)) {
            out.push(PendingUpload {
                name,
                path: rel,
                size: m.get("Size").and_then(|v| v.as_i64()).unwrap_or(0),
                ..Default::default()
            });
        }
    }
}

fn parse_mount_cmd(cmd: &str) -> Option<(String, String, String)> {
    let idx = crate::rclone::find_ascii_ci(cmd, " mount ")?;
    let rest = cmd.get(idx + 7..)?.trim_start();
    let (src, after) = if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        (&stripped[..end], stripped[end + 1..].trim_start())
    } else {
        let end = rest.find(char::is_whitespace)?;
        (&rest[..end], rest[end + 1..].trim_start())
    };
    let letter_tok = after.split_whitespace().next()?;
    let letter = letter_tok.trim_end_matches(':').to_uppercase();
    if letter.len() != 1 || !matches!(letter.as_bytes()[0], b'D'..=b'Z') {
        return None;
    }
    let remote_sub = src
        .split_once(':')
        .map(|(_, r)| r.trim_matches('/').to_string())
        .unwrap_or_default();
    Some((letter, remote_sub, src.to_string()))
}

pub fn try_auto_mount_on_launch(state: AppHandle) {
    let (should, letter, remote_sub) = {
        let s = state.lock().unwrap();
        (
            s.config.mount_on_launch,
            s.config.mount_letter.clone(),
            s.config.mount_remote.clone(),
        )
    };
    if !should || !winfsp_installed() {
        return;
    }
    refresh_mount_state(&state, true);
    if state.lock().unwrap().mount.running {
        return;
    }
    match try_start_mount(state.clone(), &letter, &remote_sub) {
        Ok(()) => state
            .lock()
            .unwrap()
            .add_log("info", format!("Auto-mounted Google Drive as {letter}:.")),
        Err(e) => state
            .lock()
            .unwrap()
            .add_log("notice", format!("Auto-mount skipped: {e}")),
    }
}

/// rclone names its cache folder after the `--drive-*` flags in use. Adding or changing
/// one opens an empty cache, and files still waiting in the old one are never sent.
pub fn mount_args(source: &str, letter: &str, cache_dir: &Path, log_file: &Path) -> Vec<String> {
    let mut args: Vec<String> = ["mount", source, &format!("{letter}:")].map(String::from).to_vec();
    args.extend(["--vfs-cache-mode", "writes", "--vfs-write-back", "5s", "--drive-use-trash", "--dir-cache-time", "30s"].map(String::from));
    // Drive takes each file over one connection: several at once fill the line.
    args.extend(["--transfers", "6", "--log-level", "INFO"].map(String::from));
    args.extend(["--cache-dir".into(), cache_dir.to_string_lossy().into_owned()]);
    args.extend(["--log-file".into(), log_file.to_string_lossy().into_owned()]);
    args
}

pub fn try_start_mount(state: AppHandle, letter_in: &str, remote_sub_in: &str) -> Result<(), String> {
    if !winfsp_installed() {
        return Err("A Drive letter needs WinFsp, and it is not installed. Upload and download work without it. Install WinFsp, then turn the drive letter on.".into());
    }
    let letter = letter_in.trim().trim_end_matches(':').to_uppercase();
    if letter.len() != 1 || !matches!(letter.as_bytes()[0], b'D'..=b'Z') {
        return Err("Choose a drive letter from D to Z.".into());
    }
    let remote_sub = remote_sub_in.replace('\\', "/").trim().trim_matches('/').to_string();
    if remote_sub.contains("..") || remote_sub.contains(':') {
        return Err("Enter a Drive folder, or leave it blank to mount the whole remote.".into());
    }

    refresh_mount_state(&state, true);
    {
        let s = state.lock().unwrap();
        if s.mount.running {
            return Err(format!(
                "Drive letter {}: is already on. Turn it off first if you want to change it.",
                s.mount.letter
            ));
        }
    }
    if Path::new(&format!("{letter}:\\")).exists() {
        return Err(format!(
            "Drive letter {letter}: is already in use on this PC. Choose another letter."
        ));
    }

    let (remote, rclone_path, base_dir, cache_dir, logs_dir) = {
        let s = state.lock().unwrap();
        (
            s.config.remote.clone(),
            s.rclone_path.clone(),
            s.paths.base_dir.clone(),
            s.paths.vfs_cache_dir.clone(),
            s.paths.logs_dir.clone(),
        )
    };
    let log_file = logs_dir.join("mount.log");
    crate::state::trim_log(&log_file, 4 * 1024 * 1024);
    let _ = fs::create_dir_all(&cache_dir);
    let source = if remote_sub.is_empty() {
        format!("{remote}:")
    } else {
        format!("{remote}:{remote_sub}")
    };
    let rc_port = free_rc_port();
    let mut args = mount_args(&source, &letter, &cache_dir, &log_file);
    args.extend(rc_args(rc_port));

    let mut child = spawn_no_window(&rclone_path, &args, Some(&base_dir)).map_err(|e| {
        let msg = format!("Could not start the drive letter. {e}");
        let mut s = state.lock().unwrap();
        s.mount.error = true;
        s.mount.status = msg.clone();
        msg
    })?;
    let pid = child.id();
    let stderr_tail = drain_pipes(&mut child);

    for _ in 0..15 {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        if Path::new(&format!("{letter}:\\")).exists() {
            break;
        }
        thread::sleep(Duration::from_millis(150));
    }

    if let Ok(Some(st)) = child.try_wait() {
        let code = st.code().unwrap_or(-1);
        let mut err_buf = stderr_tail.join().unwrap_or_default();
        if err_buf.trim().is_empty() {
            err_buf = fs::read_to_string(&log_file).unwrap_or_default();
        }
        let first = err_buf
            .lines()
            .last()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .unwrap_or_else(|| format!("rclone exited with code {code}"));
        let msg = format!("Could not start drive letter {letter}:. {first}");
        let mut s = state.lock().unwrap();
        s.mount.running = false;
        s.mount.pid = None;
        s.mount.error = true;
        s.mount.status = msg.clone();
        return Err(msg);
    }

    // Spawn waiter thread so child doesn't become a zombie
    let st_wait = state.clone();
    thread::spawn(move || {
        let _ = child.wait();
        let mut s = st_wait.lock().unwrap();
        if s.mount.pid == Some(pid) {
            s.mount.pid = None;
            s.mount.running = false;
        }
    });

    let mut s = state.lock().unwrap();
    s.mount.pid = Some(pid);
    s.mount.rc_port = Some(rc_port);
    s.mount.running = true;
    s.mount.letter = letter.clone();
    s.mount.remote_path = remote_sub.clone();
    s.mount.error = false;
    s.mount.status = format!(
        "Drive letter {letter}: shows {}. Pasting a file here uploads it. Copying a file out saves a copy on this PC.",
        if remote_sub.is_empty() { "all of Google Drive" } else { &source }
    );
    s.config.mount_letter = letter;
    s.config.mount_remote = remote_sub;
    s.save_config();
    Ok(())
}

pub fn try_stop_mount(state: &AppHandle) {
    refresh_mount_state(state, true);
    let stopped_letter = {
        let mut s = state.lock().unwrap();
        s.mount.rc_port = None;
        if let Some(pid) = s.mount.pid.take() {
            kill_pid(pid);
        }
        s.mount.letter.clone()
    };
    for (pid, cmd) in list_rclone_commands() {
        if parse_mount_cmd(&cmd).is_some() {
            kill_pid(pid);
        }
    }
    let mut s = state.lock().unwrap();
    s.mount.pid = None;
    s.mount.running = false;
    s.mount.error = false;
    s.mount.status = format!("Drive letter {stopped_letter}: is off.");
}

pub fn clear_vfs_cache(state: &AppHandle) -> Result<(), String> {
    refresh_mount_state(state, false);
    let cache_dir = {
        let s = state.lock().unwrap();
        if s.mount.running {
            return Err("Turn the drive letter off before clearing its cache.".into());
        }
        s.paths.vfs_cache_dir.clone()
    };
    let unsent = pending_uploads(&cache_dir).len();
    if unsent > 0 {
        return Err(format!(
            "{unsent} file(s) in this cache are not on Drive yet, and this may be the only copy. Turn the drive letter on and let them finish first."
        ));
    }
    if cache_dir.exists() {
        fs::remove_dir_all(&cache_dir).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(&cache_dir).map_err(|e| e.to_string())?;
    let mut s = state.lock().unwrap();
    s.mount.cache_bytes = 0;
    s.add_log("notice", "Cleared the drive-letter cache.");
    Ok(())
}

fn folder_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            total += entry.metadata().map(|m| m.len()).unwrap_or(0);
        } else if p.is_dir() {
            total += folder_bytes(&p);
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mount_keeps_the_cache_folder_of_earlier_versions() {
        let args = mount_args("g:", "G", Path::new("c"), Path::new("l"));
        let drive: Vec<_> = args.iter().filter(|a| a.starts_with("--drive-")).collect();
        assert_eq!(drive, ["--drive-use-trash"], "a new --drive flag strands unsent files");
    }

    #[test]
    fn unsent_files_are_found_in_the_cache_records() {
        let dir = std::env::temp_dir().join(format!("drivesync-vfs-{}", std::process::id()));
        let meta = dir.join("vfsMeta").join("gdrive2{6Cm8i}").join("Trip");
        fs::create_dir_all(&meta).unwrap();
        fs::write(meta.join("sent.mkv"), r#"{"Size":10,"Dirty":false}"#).unwrap();
        fs::write(meta.join("waiting.mkv"), r#"{"Size":42,"Dirty":true}"#).unwrap();
        let got = pending_uploads(&dir);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].size), ("waiting.mkv", 42));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pasted_files_count_as_sent_until_the_last_one_arrives() {
        let file = |path: &str, size| PendingUpload { path: path.into(), size, ..Default::default() };
        let stats = |bytes: i64| serde_json::json!({"bytes": bytes, "transferring": [
            {"name": "b/film.mkv", "size": 100, "bytes": bytes, "speed": 1.0, "speedAvg": 7.0},
            {"name": "watched.mkv", "size": 900, "bytes": 500}]});
        // The same name and size twice: only the one in folder b is on its way.
        let mut first = vec![file("gdrive2{x}/a/film.mkv", 100), file("gdrive2{x}/b/film.mkv", 100)];
        assert_eq!(add_progress(&mut first, &stats(40)), 40);
        assert_eq!((first[0].bytes, first[1].bytes, first[1].speed), (0, 40, 7.0));
        let mut then = first.clone();
        add_progress(&mut then, &stats(70));
        assert_eq!(sent_between(&first, &then), 30);
        assert_eq!(sent_between(&then, &then[..1]), 30, "the rest of a file that arrived");
        assert_eq!(sent_between(&[], &then), 0);
    }
}
