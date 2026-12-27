//! End-to-end checks of the sync loop: the real rclone.exe copies into a local
//! `alias` remote, so nothing here touches Google Drive or the user's config.
use crate::config::{AppConfig, AppPaths, FolderMapping};
use crate::rclone::start_sync;
use crate::state::{AppHandle, RemoteInfo, SharedState};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

fn root() -> PathBuf {
    std::env::temp_dir().join(format!("drivesync-e2e-{}", std::process::id()))
}

fn rclone() -> Option<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.join("rclone.exe");
    p.exists().then(|| p.to_string_lossy().into_owned())
}

fn setup(name: &str, folders: &[&str], excludes: &str) -> Option<(AppHandle, PathBuf)> {
    let Some(rclone) = rclone() else {
        eprintln!("rclone.exe is not beside the repo: end-to-end check skipped");
        return None;
    };
    static CONF: Once = Once::new();
    CONF.call_once(|| {
        fs::create_dir_all(root().join("remote")).unwrap();
        let conf = root().join("rclone.conf");
        fs::write(&conf, format!("[fake]\ntype = alias\nremote = {}\n", root().join("remote").display())).unwrap();
        std::env::set_var("RCLONE_CONFIG", &conf);
    });
    let base = root().join(name);
    let logs = base.join("logs");
    fs::create_dir_all(&logs).unwrap();
    fs::write(base.join("exclude.txt"), excludes).unwrap();
    let mut cfg = AppConfig::default();
    cfg.remote = "fake".into();
    for f in folders {
        let local = base.join(f);
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("note.txt"), f).unwrap();
        cfg.folders.push(FolderMapping {
            enabled: true,
            local_path: local.to_string_lossy().into_owned(),
            remote_path: format!("{name}/{f}"),
            archive_upload: false,
        });
    }
    let paths = AppPaths {
        exe_dir: base.clone(),
        config_path: base.join("config.json"),
        exclude_path: base.join("exclude.txt"),
        summary_path: logs.join("last_summary.json"),
        session_log_path: logs.join("sync_session.jsonl"),
        checkpoint_path: logs.join("checkpoint.json"),
        history_path: logs.join("history.json"),
        app_logs_path: logs.join("app_logs.json"),
        staging_dir: base.join("staging"),
        vfs_cache_dir: base.join("vfs-cache"),
        logs_dir: logs,
        base_dir: base.clone(),
    };
    let mut s = SharedState::new(paths, rclone, cfg);
    s.remotes.push(RemoteInfo { name: "fake".into(), has_token: true, ..Default::default() });
    Some((Arc::new(Mutex::new(s)), base))
}

fn wait_for(st: &AppHandle, secs: u64, what: &str, ok: impl Fn(&SharedState) -> bool) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if ok(&st.lock().unwrap()) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let s = st.lock().unwrap();
    let logs: Vec<_> = s.logs.iter().map(|l| format!("{} {}", l.level, l.text)).collect();
    panic!("timed out: {what}\nstatus: {}\n{}", s.sync.last_status, logs.join("\n"));
}

/// The rule that stopped every run from 16 Dec 2026.
#[test]
fn a_rule_rclone_rejects_stops_once_and_is_named() {
    let Some((st, _)) = setup("badrule", &["one"], "[broken\r\n") else { return };
    start_sync(st.clone(), false, true, true);
    wait_for(&st, 12, "a rejected rule must stop at once, not after six retries", |s| !s.sync.running);
    let s = st.lock().unwrap();
    assert!(s.sync.last_status.contains("[broken"), "status must name the rule: {}", s.sync.last_status);
    assert_eq!(s.checkpoint.reason, "error");
}

#[test]
fn a_change_in_a_finished_folder_does_not_pause_the_run() {
    let Some((st, base)) = setup("changed", &["one", "two"], "*.skip\r\n") else { return };
    fs::write(base.join("two").join("big.bin"), vec![7u8; 5 * 1024 * 1024]).unwrap();
    let first = {
        let mut s = st.lock().unwrap();
        s.config.bwlimit_mb = 1;
        s.config.folders[0].clone()
    };
    start_sync(st.clone(), false, true, true);
    wait_for(&st, 15, "first folder", |s| s.checkpoint.done_contains(&first.key()));
    crate::watcher::invalidate_checkpoint_folder(&st, &first);
    wait_for(&st, 30, "run ends", |s| !s.sync.running);
    let s = st.lock().unwrap();
    assert!(!s.user_hold && !s.checkpoint.user_hold, "nobody pressed Pause: {}", s.sync.last_status);
    assert!(s.sync.last_completed, "{}", s.sync.last_status);
    assert!(root().join("remote/changed/two/big.bin").exists());
}
