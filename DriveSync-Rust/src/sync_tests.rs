//! End-to-end checks of the sync loop: the real rclone.exe copies into a local
//! `alias` remote, so nothing here touches Google Drive or the user's config.
use crate::config::{AppConfig, AppPaths, FolderMapping};
use crate::rclone::{check_storage, start_sync};
use crate::state::{run_task, AppHandle, RemoteInfo, SharedState, ToastKind};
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
        fs::write(&conf, format!("[fake]\ntype = alias\nremote = {}\ntoken = {{\"access_token\":\"test\"}}\nclient_id = mine\n", root().join("remote").display())).unwrap();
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
    // An edit there goes up by itself while the second folder is still copying.
    let note = base.join("one").join("note.txt");
    fs::write(&note, "two").unwrap();
    crate::changes::edited(&st, &first, &note, &[], true);
    wait_for(&st, 30, "run ends", |s| !s.sync.running);
    let s = st.lock().unwrap();
    assert!(!s.user_hold && !s.checkpoint.user_hold, "nobody pressed Pause: {}", s.sync.last_status);
    assert!(s.sync.last_completed, "{}", s.sync.last_status);
    assert!(root().join("remote/changed/two/big.bin").exists());
    drop(s);
    wait_for(&st, 20, "the edit reaches Drive", |_| remote("changed/one/note.txt") == "two");
}

fn remote(path: &str) -> String {
    fs::read_to_string(root().join("remote").join(path)).unwrap_or_default()
}

/// Saves files the way editors do and checks what Drive ends up with.
#[test]
fn an_edit_replaces_the_file_on_drive() {
    let Some((st, base)) = setup("edit", &["code"], "node_modules/**\r\n*.log\r\n") else { return };
    let code = base.join("code");
    fs::create_dir_all(code.join("src")).unwrap();
    fs::write(code.join("src/app.js"), "let a = 1;").unwrap();
    start_sync(st.clone(), false, true, true);
    wait_for(&st, 20, "first copy", |s| s.sync.last_completed && !s.sync.running);
    assert_eq!(remote("edit/code/src/app.js"), "let a = 1;");

    st.lock().unwrap().config.watch_folders = true;
    let mut watch = crate::watcher::FolderWatcherManager::new();
    watch.reload(&st);
    // Same size and same date: only the contents tell the two apart.
    let app = code.join("src/app.js");
    let date = fs::metadata(&app).unwrap().modified().unwrap();
    fs::write(&app, "let a = 2;").unwrap();
    fs::File::options().write(true).open(&app).unwrap().set_modified(date).unwrap();
    // A save through a temporary file, a new folder moved in, and things to leave out.
    fs::write(code.join("note.tmp~"), "saved").unwrap();
    fs::rename(code.join("note.tmp~"), code.join("note.txt")).unwrap();
    fs::create_dir_all(base.join("lib/node_modules/x")).unwrap();
    fs::write(base.join("lib/util.js"), "util").unwrap();
    fs::write(base.join("lib/node_modules/x/i.js"), "x").unwrap();
    fs::rename(base.join("lib"), code.join("lib")).unwrap();
    fs::create_dir_all(code.join("node_modules/y")).unwrap();
    fs::write(code.join("node_modules/y/i.js"), "y").unwrap();
    fs::write(code.join("run.LOG"), "log").unwrap();

    wait_for(&st, 25, "edits reach Drive", |s| s.changes.sending == 0 && s.changes.waiting() == 0 && s.changes.sent.len() >= 3);
    assert_eq!(remote("edit/code/src/app.js"), "let a = 2;");
    assert_eq!(remote("edit/code/note.txt"), "saved");
    assert_eq!(remote("edit/code/lib/util.js"), "util");
    let there = |p: &str| root().join("remote/edit/code").join(p).exists();
    assert!(!there("node_modules") && !there("lib/node_modules") && !there("run.LOG"));
    let s = st.lock().unwrap();
    assert_eq!(s.changes.sent.len(), 3, "{:?}", s.changes.sent);
    assert!(s.history.len() <= 1, "an edit must not start a full copy");
}

#[test]
fn edits_made_while_closed_are_found_at_the_next_start() {
    let Some((st, base)) = setup("closed", &["docs"], "*.skip\r\n") else { return };
    start_sync(st.clone(), false, true, true);
    wait_for(&st, 20, "first copy", |s| s.sync.last_completed && !s.sync.running);
    assert!(st.lock().unwrap().checkpoint.since > 0);
    fs::write(base.join("docs/note.txt"), "DOCS").unwrap();
    st.lock().unwrap().config.watch_folders = true;
    crate::changes::catch_up(&st);
    wait_for(&st, 20, "the edit reaches Drive", |_| remote("closed/docs/note.txt") == "DOCS");
}

/// Two copies of one folder at once would leave doubled files on Drive.
#[test]
fn a_copy_left_by_the_last_window_finishes_before_the_folder_is_copied_again() {
    let Some((st, base)) = setup("handover", &["f"], "") else { return };
    fs::write(base.join("f/big.bin"), vec![7u8; 6 << 20]).unwrap();
    let rclone = st.lock().unwrap().rclone_path.clone();
    let mut left = std::process::Command::new(rclone)
        .args(["copy", &base.join("f").to_string_lossy(), "fake:handover/f", "--bwlimit", "2M", "--log-file"])
        .arg(base.join("logs/sync_side.jsonl"))
        .spawn()
        .unwrap();
    crate::rclone::adopt_side_copy(&st);
    assert_eq!(st.lock().unwrap().side_rclone_pid, Some(left.id()));
    start_sync(st.clone(), false, true, true);
    wait_for(&st, 30, "the copy ends", |s| s.sync.last_completed && !s.sync.running);
    assert!(left.try_wait().unwrap().is_some_and(|c| c.success()), "the earlier copy was cut short");
    let s = st.lock().unwrap();
    assert_eq!((s.sync.transfers, s.sync.errors), (0, 0), "files were sent twice");
}

/// The app and rclone must agree on what is left out, or a cache folder slips through.
#[test]
fn the_app_and_rclone_leave_out_the_same_files() {
    let Some((st, base)) = setup("rules", &["w"], "") else { return };
    let text = crate::config::normalize_exclude_text(
        "**/node_modules/**\n.git\n**/.venv*/**\n**/dist/**\n*.log\n/top/only/**\nimg?.png\n{a,b}.txt\nx[0-9].dat\n!no\ndocs/*/old/**",
    )
    .replace("!no\r\n", "");
    let rules_file = base.join("exclude.txt");
    fs::write(&rules_file, &text).unwrap();
    let rules = crate::config::load_exclude_patterns(&rules_file);
    let files = [
        "node_modules/a.js", "app/node_modules/b/c.js", "Node_Modules2/a.js", ".git/config", "sub/.git/HEAD", "x.git/HEAD", ".gitignore",
        ".venv/a", "p/.venv312/lib/b", "dist/a", "p/DIST/b", "q/dist", "run.log", "p/RUN.LOG", "log", "top/only/a", "p/top/only/a", "top/b",
        "img1.png", "p/img2.png", "img12.png", "a.txt", "p/b.txt", "c.txt", "x5.dat", "xy.dat", "docs/v1/old/a", "docs/v1/new/a", "docs/old/a",
    ];
    let w = base.join("w");
    let _ = fs::remove_file(w.join("note.txt"));
    for f in files {
        fs::create_dir_all(w.join(f).parent().unwrap()).unwrap();
        fs::write(w.join(f), "x").unwrap();
    }
    let mut args: Vec<String> = vec!["lsf".into(), w.to_string_lossy().into_owned(), "-R".into(), "--files-only".into()];
    args.extend(crate::rclone::exclude_args(&rules_file));
    let out = std::process::Command::new(&st.lock().unwrap().rclone_path).args(&args).output().unwrap();
    let mut theirs: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect();
    let mut ours: Vec<String> = files.iter().filter(|f| !crate::config::is_excluded_rel(f, &rules)).map(|f| f.to_string()).collect();
    theirs.sort_by_key(|f| f.to_lowercase());
    ours.sort_by_key(|f| f.to_lowercase());
    assert_eq!(ours, theirs, "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!theirs.iter().any(|f| f.starts_with("node_modules/")));
}

#[test]
fn signing_in_again_does_not_wait_for_a_copy_of_the_same_client() {
    let Some((st, _)) = setup("sign-in", &[], "") else { return };
    let mut s = st.lock().unwrap();
    s.remotes[0].client_id = "mine".into();
    assert!(!s.copy_blocks_sign_in("fake", "another"), "nothing is being copied");
    s.sync.running = true;
    assert!(!s.copy_blocks_sign_in("fake", "mine"));
    assert!(s.copy_blocks_sign_in("fake", "another"));
    assert!(s.copy_blocks_sign_in("second", "mine"));
}

#[test]
fn sign_in_is_offered_only_when_it_is_needed() {
    let Some((st, _)) = setup("sign-in-button", &[], "") else { return };
    st.lock().unwrap().auth_error = "an old problem".into();
    assert!(st.lock().unwrap().needs_sign_in());
    crate::rclone::refresh_accounts_and_quota(st.clone());
    let mut s = st.lock().unwrap();
    assert!(!s.needs_sign_in(), "the account answers: {}", s.auth_error);
    s.config.client_id = "a new client".into();
    assert!(s.needs_sign_in(), "the new client was never signed in");
    s.config.client_id = "mine".into();
    s.remotes[0].has_token = false;
    assert!(s.needs_sign_in(), "Google ended the sign-in");
}

#[test]
fn a_button_shows_its_work_and_always_says_what_came_of_it() {
    let Some((st, _)) = setup("button-work", &[], "") else { return };
    let check = || {
        run_task(&st, "storage", check_storage);
        // Pressed again while it runs: must not start a second one.
        run_task(&st, "storage", |_| ("Twice", String::new(), ToastKind::Bad));
        assert!(st.lock().unwrap().busy.contains("storage"));
        let began = Instant::now();
        wait_for(&st, 20, "the check to end", |s| s.busy.is_empty());
        assert!(began.elapsed() >= Duration::from_millis(400), "too quick to be seen");
    };
    check();
    let first = st.lock().unwrap().next_toast_id;
    check();
    let s = st.lock().unwrap();
    assert_eq!(s.next_toast_id, first + 1, "the second check answers too");
    assert_eq!(s.toasts.len(), 1, "and takes the place of the first answer");
    assert_eq!(s.toasts[0].title, "Storage checked");
    assert!(!s.quota_at.is_empty());
}

/// Every run used to read every file again, which kept the disk busy for minutes.
#[test]
fn unchanged_files_are_not_read_again() {
    let Some((st, base)) = setup("reread", &["one"], "") else { return };
    let run = |what: &str| {
        start_sync(st.clone(), false, true, true);
        wait_for(&st, 30, what, |s| !s.sync.running && s.sync.last_completed);
        st.lock().unwrap().sync.uploaded_listed
    };
    assert_eq!(run("first copy"), 1);
    let file = base.join("one").join("note.txt");
    let date = fs::metadata(&file).unwrap().modified().unwrap();
    let write = |text: &str, date| {
        fs::write(&file, text).unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(date).unwrap();
    };
    // Same size and date: only somebody who reads it can tell, and the folder watcher does.
    write("eno", date);
    assert_eq!(run("second copy"), 0, "the file was read again");
    write("two", date + Duration::from_secs(5));
    assert_eq!(run("third copy"), 1, "a new date must be noticed");
    assert_eq!(fs::read_to_string(root().join("remote/reread/one/note.txt")).unwrap(), "two");
}

/// Needs WinFsp and the free letter T, so it only runs when asked for.
#[test]
#[ignore]
fn a_file_pasted_into_the_letter_draws_the_chart() {
    use crate::{library, rclone};
    let Some((st, base)) = setup("paste", &[], "") else { return };
    rclone::init_rc_password(&base.join("logs"));
    let port = rclone::free_rc_port();
    let mut args = library::mount_args("fake:", "T", &base.join("vfs-cache"), &base.join("logs/mount.log"));
    args.extend(rclone::rc_args(port));
    args.extend(["--bwlimit".into(), "2M".into()]);
    let exe = st.lock().unwrap().rclone_path.clone();
    let mut mount = rclone::spawn_no_window(&exe, &args, Some(&base)).unwrap();
    {
        let mut s = st.lock().unwrap();
        (s.mount.pid, s.mount.rc_port, s.mount.letter) = (Some(mount.id()), Some(port), "T".into());
    }
    let t = Instant::now();
    while !Path::new("T:\\").exists() && t.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(100));
    }
    fs::write("T:\\film.bin", vec![7u8; 12 << 20]).unwrap();
    let mut chart = Vec::new();
    for _ in 0..20 {
        library::refresh_mount_state(&st, false);
        let mut s = st.lock().unwrap();
        s.chart_speed();
        chart = s.sync.speed_history.clone();
        println!("{:>6.0} KB/s, {} waiting", s.upload_speed() / 1024.0, s.mount.pending.len());
        drop(s);
        thread::sleep(Duration::from_secs(1));
    }
    mount.kill().unwrap();
    let top = chart.iter().copied().fold(0.0, f64::max) / 1024.0;
    assert!((1200.0..3500.0).contains(&top), "2 MB/s went over the line, the chart shows {top} KB/s");
    assert_eq!(chart.last(), Some(&0.0), "it ends at zero");
}
