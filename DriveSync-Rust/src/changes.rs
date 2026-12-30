//! Sends edited files on their own, seconds after they are saved. A full copy compares
//! every file in every folder; an edit only needs the files that changed.
use crate::config::{is_excluded_rel, load_exclude_patterns, FolderMapping};
use crate::rclone::{changed_files_args, free_rc_port, note_sent_files, query_rc_stats, rc_args, spawn_no_window, start_sync, trim_err};
use crate::state::{AppHandle, Meter, SharedState, ToastKind};
use crate::win::{is_metered_connection, is_network_online};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Past this many files a normal compare of the folder is quicker than a list.
const LIST_CAP: usize = 1000;
const QUIET: Duration = Duration::from_secs(5);
/// A file that never stops changing must not hold back the others.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const TRIES: u32 = 3;

/// Edits not on Drive yet, by folder key.
#[derive(Default)]
pub struct Changes {
    folders: HashMap<String, Edited>,
    first: Option<Instant>,
    last: Option<Instant>,
    timer_on: bool,
    tries: u32,
    not_before: Option<Instant>,
    /// Files being sent right now.
    pub sending: usize,
    pub pid: Option<u32>,
    /// Where the rclone that sends them can be asked, and the bytes it told last.
    pub rc: Option<(u16, i64)>,
    pub meter: Meter,
    /// Newest last: when, and what was sent.
    pub sent: Vec<(String, String)>,
}

#[derive(Clone)]
enum Edited {
    Files(BTreeSet<String>),
    /// Too many to list: compare the folder.
    Whole,
}

impl Changes {
    fn add(&mut self, key: &str, more: Edited) {
        let slot = self.folders.entry(key.to_string()).or_insert_with(|| Edited::Files(BTreeSet::new()));
        *slot = match (std::mem::replace(slot, Edited::Whole), more) {
            (Edited::Files(mut a), Edited::Files(b)) => {
                a.extend(b);
                if a.len() > LIST_CAP { Edited::Whole } else { Edited::Files(a) }
            }
            _ => Edited::Whole,
        };
    }

    pub fn waiting(&self) -> usize {
        self.folders.values().map(|e| if let Edited::Files(f) = e { f.len() } else { 1 }).sum()
    }
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Lists the files at or under `path` that rclone would copy. `None` means too many.
fn files_under(root: &Path, path: &Path, rules: &[String], keep: &dyn Fn(&fs::Metadata) -> bool, out: &mut BTreeSet<String>) -> Option<()> {
    let Ok(meta) = fs::symlink_metadata(path) else { return Some(()) };
    if meta.file_type().is_symlink() {
        return Some(());
    }
    let rel = path.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let probe = if meta.is_dir() { format!("{rel}/") } else { rel.clone() };
    if !rel.is_empty() && is_excluded_rel(&probe, rules) {
        return Some(());
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            files_under(root, &entry.path(), rules, keep, out)?;
        }
    } else if keep(&meta) {
        out.insert(rel);
        if out.len() > LIST_CAP {
            return None;
        }
    }
    Some(())
}

/// Called by the folder watcher for each path that was created, written or renamed.
pub fn edited(state: &AppHandle, fm: &FolderMapping, path: &Path, rules: &[String], look_inside: bool) {
    // Windows also reports a folder whenever something in it changes.
    if !look_inside && path.is_dir() {
        return;
    }
    let mut files = BTreeSet::new();
    let found = files_under(Path::new(&fm.local_path), path, rules, &|_| true, &mut files);
    if found.is_some() && files.is_empty() {
        return;
    }
    remember(state, fm, if found.is_some() { Edited::Files(files) } else { Edited::Whole });
}

pub fn too_many(state: &AppHandle, fm: &FolderMapping) {
    remember(state, fm, Edited::Whole);
}

fn remember(state: &AppHandle, fm: &FolderMapping, what: Edited) {
    {
        let mut s = state.lock().unwrap();
        let now = Instant::now();
        let c = &mut s.changes;
        c.add(&fm.key(), what);
        c.first.get_or_insert(now);
        c.last = Some(now);
        if std::mem::replace(&mut c.timer_on, true) {
            return;
        }
    }
    let st = state.clone();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(1));
        if !tick(&st) {
            break;
        }
    });
}

/// Asks how much of the edited files has gone up, for the speed.
pub fn measure(state: &AppHandle) {
    let rc = state.lock().unwrap().changes.rc;
    let total = rc.and_then(|(port, _)| query_rc_stats(port)?.get("bytes")?.as_i64());
    let c = &mut state.lock().unwrap().changes;
    let sent = match (&mut c.rc, rc, total) {
        (Some((port, told)), Some((asked, _)), Some(total)) if *port == asked => total - std::mem::replace(told, total),
        _ => 0,
    };
    c.meter.add(sent);
}

/// Finds files edited while DriveSync was closed, by their dates.
pub fn catch_up(state: &AppHandle) {
    let (since, folders, rules) = {
        let s = state.lock().unwrap();
        if !s.config.watch_folders || s.checkpoint.since <= 0 {
            return;
        }
        let folders: Vec<_> = s.config.folders.iter().filter(|f| f.enabled).cloned().collect();
        (s.checkpoint.since - 120, folders, load_exclude_patterns(&s.paths.exclude_path))
    };
    let newer = |t: std::io::Result<SystemTime>| {
        t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).is_some_and(|d| d.as_secs() as i64 > since)
    };
    let mut total = 0;
    for fm in folders {
        let root = Path::new(&fm.local_path);
        let mut files = BTreeSet::new();
        let found = files_under(root, root, &rules, &|m| newer(m.modified()) || newer(m.created()), &mut files);
        total += files.len();
        if found.is_none() {
            remember(state, &fm, Edited::Whole);
        } else if !files.is_empty() {
            remember(state, &fm, Edited::Files(files));
        }
    }
    if total > 0 {
        state.lock().unwrap().add_log("info", format!("Found {total} file(s) edited while DriveSync was closed."));
    }
}

/// What can go now, or whether to keep waiting. Returns false when nothing is left.
fn tick(state: &AppHandle) -> bool {
    let (jobs, whole) = {
        let mut guard = state.lock().unwrap();
        let s = &mut *guard;
        if s.shutting_down || s.changes.folders.is_empty() || !s.config.watch_folders {
            s.changes.folders.clear();
            s.changes.timer_on = false;
            s.changes.first = None;
            return false;
        }
        if s.user_hold || s.stop_requested || s.auto_start_blocked() {
            // Resume compares these folders again, so nothing is lost by letting go here.
            let keys: Vec<_> = s.changes.folders.drain().map(|(k, _)| k).collect();
            s.checkpoint.done.retain(|d| !keys.iter().any(|k| k.eq_ignore_ascii_case(d)));
            s.save_checkpoint();
            s.changes.timer_on = false;
            s.changes.first = None;
            return false;
        }
        let quiet = QUIET.max(Duration::from_secs(s.config.min_age_minutes.max(0) as u64 * 60));
        let still = s.changes.last.map_or(true, |t| t.elapsed() >= quiet);
        let overdue = s.changes.first.is_some_and(|t| t.elapsed() >= LONGEST_WAIT.max(quiet));
        if !(still || overdue) || s.retry.running || !s.is_connected() || s.changes.not_before.is_some_and(|t| Instant::now() < t) {
            return true;
        }
        if s.sync.running && s.sync.dry_run {
            return true;
        }
        take_ready(s)
    };
    if jobs.is_empty() && whole.is_empty() {
        return true;
    }
    let metered_stop = state.lock().unwrap().config.pause_on_metered && is_metered_connection();
    if !is_network_online() || metered_stop {
        put_back(state, jobs, whole, 15);
        return true;
    }
    if !whole.is_empty() {
        let mut s = state.lock().unwrap();
        let resumable = s.checkpoint.resumable;
        s.checkpoint.done.retain(|d| !whole.iter().any(|f| f.key().eq_ignore_ascii_case(d)));
        if !resumable {
            s.one_folder = Some(whole);
        }
        drop(s);
        put_back(state, jobs, Vec::new(), 2);
        start_sync(state.clone(), false, !resumable, false);
        return true;
    }
    send(state, jobs);
    true
}

type Jobs = Vec<(FolderMapping, BTreeSet<String>)>;

/// Splits the edits into file lists that can go now and folders that need a compare.
/// Drive allows two files with one name, so a folder the main copy is working on, or
/// will still reach, is never sent to from here at the same time.
fn take_ready(s: &mut SharedState) -> (Jobs, Vec<FolderMapping>) {
    let (mut jobs, mut whole) = (Vec::new(), Vec::new());
    let unfinished = s.sync.running || s.checkpoint.resumable;
    for key in s.changes.folders.keys().cloned().collect::<Vec<_>>() {
        let Some(fm) = s.config.folders.iter().find(|f| f.enabled && f.key() == key).cloned() else {
            s.changes.folders.remove(&key);
            continue;
        };
        let in_run = !s.sync.running || s.checkpoint.order.iter().any(|k| k.eq_ignore_ascii_case(&key));
        if unfinished && in_run && !s.checkpoint.done_contains(&key) {
            let busy = s.sync.running
                && (s.sync.current_local.eq_ignore_ascii_case(&fm.local_path) || s.side_folder_key.eq_ignore_ascii_case(&key));
            if !busy {
                s.changes.folders.remove(&key);
            }
            continue;
        }
        match s.changes.folders.get(&key) {
            Some(Edited::Files(f)) if !fm.archive_upload => {
                jobs.push((fm, f.clone()));
                s.changes.folders.remove(&key);
            }
            Some(_) if !s.sync.running => {
                whole.push(fm);
                s.changes.folders.remove(&key);
            }
            _ => {}
        }
    }
    if !jobs.is_empty() {
        s.changes.sending = jobs.iter().map(|(_, f)| f.len()).sum();
    }
    if s.changes.folders.is_empty() {
        s.changes.first = None;
    }
    (jobs, whole)
}

fn put_back(state: &AppHandle, jobs: Jobs, whole: Vec<FolderMapping>, wait_secs: u64) {
    let mut s = state.lock().unwrap();
    let c = &mut s.changes;
    c.sending = 0;
    for (fm, files) in jobs {
        c.add(&fm.key(), Edited::Files(files));
    }
    for fm in whole {
        c.add(&fm.key(), Edited::Whole);
    }
    c.first.get_or_insert(Instant::now());
    c.not_before = Some(Instant::now() + Duration::from_secs(wait_secs));
}

fn send(state: &AppHandle, jobs: Jobs) {
    let started = now_secs();
    let (cfg, rclone, base, logs) = {
        let s = state.lock().unwrap();
        (s.config.clone(), s.rclone_path.clone(), s.paths.base_dir.clone(), s.paths.logs_dir.clone())
    };
    let list = logs.join("changed-files.txt");
    let mut failed: Jobs = Vec::new();
    let mut why = String::new();
    for (fm, files) in jobs {
        let there: BTreeSet<String> = files.into_iter().filter(|f| Path::new(&fm.local_path).join(f).is_file()).collect();
        if there.is_empty() {
            continue;
        }
        let names: Vec<&str> = there.iter().map(String::as_str).collect();
        let port = free_rc_port();
        let mut args = changed_files_args(&cfg, &fm, &list, there.len());
        args.extend(rc_args(port));
        let result = fs::write(&list, names.join("\n")).and_then(|_| spawn_no_window(&rclone, &args, Some(&base)));
        let (code, log) = match result {
            Ok(mut child) => {
                {
                    let c = &mut state.lock().unwrap().changes;
                    (c.pid, c.rc) = (Some(child.id()), Some((port, 0)));
                }
                let mut log = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut log);
                }
                (child.wait().ok().and_then(|c| c.code()).unwrap_or(-1), log)
            }
            Err(e) => (-1, e.to_string()),
        };
        let mut s = state.lock().unwrap();
        (s.changes.pid, s.changes.rc) = (None, None);
        let sent = note_sent_files(&mut s, &log, &fm.local_path);
        let at = chrono::Local::now().format("%H:%M").to_string();
        s.changes.sent.extend(sent.into_iter().map(|n| (at.clone(), n)));
        let extra = s.changes.sent.len().saturating_sub(200);
        s.changes.sent.drain(..extra);
        if code != 0 {
            why = trim_err(log.lines().rev().find(|l| l.contains("\"error\"")).unwrap_or(&log), code);
            failed.push((fm, there));
        }
    }
    let mut s = state.lock().unwrap();
    s.changes.sending = 0;
    if failed.is_empty() {
        s.changes.tries = 0;
        if s.changes.folders.is_empty() && !s.sync.running && !s.checkpoint.resumable && s.checkpoint.since > 0 {
            s.checkpoint.since = started;
            s.save_checkpoint();
        }
        return;
    }
    if s.shutting_down {
        return;
    }
    s.changes.tries += 1;
    s.add_log("notice", format!("Some edited files did not go up yet: {why}"));
    if s.changes.tries < TRIES {
        let wait = 20 * s.changes.tries as u64;
        drop(s);
        put_back(state, failed, Vec::new(), wait);
        return;
    }
    s.changes.tries = 0;
    let count: usize = failed.iter().map(|(_, f)| f.len()).sum();
    for (fm, files) in &failed {
        for f in files {
            let entry = format!("{}|{f}", fm.local_path);
            if s.checkpoint.failed_files.len() < 200 && !s.checkpoint.failed_files.contains(&entry) {
                s.checkpoint.failed_files.push(entry);
            }
        }
    }
    s.save_checkpoint();
    s.push_toast("Edited files did not upload", format!("{count} file(s) are listed on the dashboard to retry."), ToastKind::Bad);
}
