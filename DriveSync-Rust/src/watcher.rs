use crate::config::{is_excluded_rel, load_exclude_patterns, FolderMapping};
use crate::state::AppHandle;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub struct FolderWatcherManager {
    watchers: Vec<RecommendedWatcher>,
}

impl FolderWatcherManager {
    pub fn new() -> Self {
        Self {
            watchers: Vec::new(),
        }
    }

    pub fn reload(&mut self, state: &AppHandle) {
        self.watchers.clear();
        let (enabled, folders, logs_dir, exclude_path) = {
            let s = state.lock().unwrap();
            (
                s.config.watch_folders,
                s.config.folders.clone(),
                s.paths.logs_dir.clone(),
                s.paths.exclude_path.clone(),
            )
        };
        if !enabled {
            return;
        }
        let patterns = load_exclude_patterns(&exclude_path);

        for fm in folders {
            if !fm.enabled || fm.local_path.is_empty() || !Path::new(&fm.local_path).is_dir() {
                continue;
            }
            let st = state.clone();
            let logs = logs_dir.clone();
            let pats = patterns.clone();
            let folder_cap = fm.clone();

            let res = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
                let Ok(ev) = res else { return };
                if matches!(ev.kind, EventKind::Remove(_)) {
                    return;
                }
                let relevant = ev
                    .paths
                    .iter()
                    .any(|p| !should_ignore_watch_event(&folder_cap, p, &logs, &pats));
                if !relevant {
                    return;
                }
                invalidate_checkpoint_folder(&st, &folder_cap);
                schedule_watched_sync(&st);
            });

            if let Ok(mut w) = res {
                if w.watch(Path::new(&fm.local_path), RecursiveMode::Recursive).is_ok() {
                    self.watchers.push(w);
                }
            }
        }
    }
}

pub type WatcherHandle = Arc<Mutex<FolderWatcherManager>>;

fn is_ignored_watch_path(path: &Path) -> bool {
    let p = path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    const NOISE: [&str; 14] = [
        "\\node_modules\\",
        "\\.git\\",
        "\\.next\\",
        "\\__pycache__\\",
        "\\.venv",
        "\\venv\\",
        "\\.data\\",
        "\\.pytest_cache\\",
        "\\.ruff_cache\\",
        "\\dist\\",
        "\\build\\",
        ".egg-info\\",
        "\\thumbs.db",
        "\\desktop.ini",
    ];
    NOISE.iter().any(|n| p.contains(n)) || p.contains("\\.tmp.driveupload\\")
}

fn should_ignore_watch_event(
    folder: &FolderMapping,
    full_path: &Path,
    logs_dir: &Path,
    patterns: &[String],
) -> bool {
    let cand_str = full_path.to_string_lossy().to_ascii_lowercase();
    let logs_str = logs_dir
        .to_string_lossy()
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    if !logs_str.is_empty() && cand_str.starts_with(&format!("{logs_str}\\")) {
        return true;
    }
    if is_ignored_watch_path(full_path) {
        return true;
    }
    if !patterns.is_empty() {
        let root = PathBuf::from(&folder.local_path);
        if let Ok(rel) = full_path.strip_prefix(&root) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty() && is_excluded_rel(&rel_str, patterns) {
                return true;
            }
        }
    }
    false
}

pub fn invalidate_checkpoint_folder(state: &AppHandle, fm: &FolderMapping) {
    let key = fm.key();
    let mut s = state.lock().unwrap();
    let before = s.checkpoint.done.len();
    s.checkpoint
        .done
        .retain(|d| !d.eq_ignore_ascii_case(&key));
    if s.checkpoint.done.len() != before && s.checkpoint.resumable {
        s.save_checkpoint();
    }
}

fn schedule_watched_sync(state: &AppHandle) {
    let mut gen = {
        let mut s = state.lock().unwrap();
        s.watcher_generation = s.watcher_generation.wrapping_add(1);
        // One timer serves every event: a checkout or an unzip raises thousands.
        if std::mem::replace(&mut s.watch_timer_active, true) {
            return;
        }
        s.watcher_generation
    };
    let st = state.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(12));
            let mut s = st.lock().unwrap();
            if s.watcher_generation == gen || s.shutting_down {
                s.watch_timer_active = false;
                break;
            }
            gen = s.watcher_generation;
        }
        let should_run = {
            let mut s = st.lock().unwrap();
            if s.shutting_down || !s.config.watch_folders {
                false
            } else if s.user_hold || s.stop_requested || s.auto_start_blocked() {
                s.watch_restart = false;
                false
            } else if s.sync.running {
                s.watch_restart = true;
                false
            } else {
                s.stop_requested = false;
                true
            }
        };
        if should_run {
            crate::rclone::start_sync(st, false, false, false);
        }
    });
}
