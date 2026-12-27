use crate::config::{is_excluded_rel, load_exclude_patterns, FolderMapping};
use crate::state::AppHandle;
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::Path;
use std::sync::{Arc, Mutex};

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
                // Windows drops events when thousands arrive at once: compare the folder then.
                let ev = match res {
                    Ok(ev) if !ev.need_rescan() => ev,
                    _ => return crate::changes::too_many(&st, &folder_cap),
                };
                if matches!(ev.kind, EventKind::Remove(_)) {
                    return;
                }
                // A folder that was moved in or renamed raises one event for all its files.
                let look_inside = matches!(ev.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)));
                for p in ev.paths.iter().filter(|p| !should_ignore_watch_event(&folder_cap, p, &logs, &pats)) {
                    crate::changes::edited(&st, &folder_cap, p, &pats, look_inside);
                }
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
    if !patterns.is_empty() {
        if let Ok(rel) = full_path.strip_prefix(&folder.local_path) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty() && is_excluded_rel(&rel_str, patterns) {
                return true;
            }
        }
    }
    false
}
