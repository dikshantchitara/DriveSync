use crate::config::{
    buffer_mb_for, chunk_within, compare_arg, compare_label, effective_chunk_mb, format_bytes_short,
    is_excluded_rel, load_exclude_patterns, order_by_arg, sanitize_remote_name, AppConfig,
    FolderMapping,
};
use crate::state::{rotate_logs, AppHandle, Outcome, QuotaInfo, RemoteInfo, ToastKind, TransferItem};
use crate::win::{
    is_metered_connection, is_network_online, kill_pid, list_rclone_commands, open_shell,
    CREATE_NO_WINDOW,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

const SKIP_NAME_CAP: usize = 500;

static RC_PASS: OnceLock<String> = OnceLock::new();
const RC_USER: &str = "drivesync";

/// The rclone control port can delete Drive files, so it gets a password. It is kept
/// beside the logs so a restarted DriveSync can still talk to a mount it left running.
pub fn init_rc_password(logs_dir: &Path) {
    let path = logs_dir.join("rc.key");
    let saved = fs::read_to_string(&path).unwrap_or_default();
    let saved = saved.trim();
    if saved.len() >= 32 {
        let _ = RC_PASS.set(saved.to_string());
        return;
    }
    let fresh = random_token();
    let _ = fs::write(&path, &fresh);
    let _ = RC_PASS.set(fresh);
}

fn random_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    // Each RandomState is keyed from the operating system's random source.
    (0..4)
        .map(|_| {
            let state = std::collections::hash_map::RandomState::new();
            format!("{:016x}", state.build_hasher().finish())
        })
        .collect()
}

fn rc_pass() -> &'static str {
    RC_PASS.get_or_init(random_token)
}

/// A port nothing else is using, so a leftover rclone cannot stop the next copy.
pub fn free_rc_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(5572)
}

pub fn rc_args(port: u16) -> [String; 3] {
    ["--rc".into(), "--rc-addr".into(), format!("127.0.0.1:{port}")]
}

/// The control port in a running rclone's command line.
pub fn rc_port_of(cmd: &str) -> Option<u16> {
    let rest = cmd.split("--rc-addr").nth(1)?;
    let addr = rest.trim_start_matches([' ', '=', '"']).split([' ', '"']).next()?;
    addr.rsplit(':').next()?.parse().ok()
}

pub fn rc_post(port: u16, path: &str, body: serde_json::Value) -> Option<serde_json::Value> {
    use base64::Engine;
    let login = base64::engine::general_purpose::STANDARD.encode(format!("{RC_USER}:{}", rc_pass()));
    ureq::post(&format!("http://127.0.0.1:{port}/{path}"))
        .timeout(Duration::from_millis(1500))
        .set("Authorization", &format!("Basic {login}"))
        .send_json(body)
        .ok()?
        .into_json()
        .ok()
}

/// Empties both pipes so rclone never blocks on a full one, and returns the end of
/// stderr: the only place rclone explains why it refused to start.
pub fn drain_pipes(child: &mut Child) -> thread::JoinHandle<String> {
    if let Some(mut so) = child.stdout.take() {
        thread::spawn(move || std::io::copy(&mut so, &mut std::io::sink()));
    }
    let se = child.stderr.take();
    thread::spawn(move || {
        let mut tail: Vec<u8> = Vec::new();
        if let Some(mut se) = se {
            let mut buf = [0u8; 4096];
            while let Ok(n) = se.read(&mut buf) {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > 32 * 1024 {
                    tail.drain(..tail.len() - 16 * 1024);
                }
            }
        }
        String::from_utf8_lossy(&tail).into_owned()
    })
}

pub fn spawn_no_window(exe: &str, args: &[String], cwd: Option<&Path>) -> std::io::Result<Child> {
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .env("RCLONE_RC_USER", RC_USER)
        .env("RCLONE_RC_PASS", rc_pass())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.spawn()
}

pub fn run_rclone_simple(rclone_path: &str, args: &[String]) -> String {
    let mut cmd = Command::new(rclone_path);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .stdin(Stdio::null());
    match cmd.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            if stdout.trim().is_empty() {
                String::from_utf8_lossy(&out.stderr).into_owned()
            } else {
                stdout
            }
        }
        Err(e) => e.to_string(),
    }
}

pub fn run_rclone_exit(rclone_path: &str, args: &[String]) -> (i32, String) {
    let mut cmd = Command::new(rclone_path);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .stdin(Stdio::null());
    match cmd.output() {
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            let text = if stderr.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout).into_owned()
            } else {
                stderr
            };
            (out.status.code().unwrap_or(-1), text)
        }
        Err(e) => (-1, e.to_string()),
    }
}

pub fn trim_err(output: &str, code: i32) -> String {
    let t = output.trim();
    if t.is_empty() {
        format!("rclone exit {code}")
    } else {
        t.chars().take(240).collect()
    }
}

pub fn is_fatal_copy_fault(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    low.contains("invalid_grant")
        || low.contains("token expired")
        || low.contains("invalid_client")
        || low.contains("unauthorized_client")
}

fn is_network_fault(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    [
        "no such host",
        "dial tcp",
        "connectex",
        "network is unreachable",
        "closed network connection",
        "forcibly closed",
        "wsasend",
        "wsarecv",
        "connection reset",
        "broken pipe",
        "i/o timeout",
        "handshake timeout",
        "unexpected eof",
    ]
    .iter()
    .any(|n| low.contains(n))
}

#[derive(Debug, PartialEq)]
enum Fault {
    /// Google sign-in expired.
    SignIn,
    /// rclone refused its own settings: trying again cannot help.
    Setup(String),
    /// The connection dropped: wait for it, however long that takes.
    Network,
    /// The folder copied, apart from some files.
    Files,
    Other(String),
}

fn classify_fault(stderr: &str, last_error: &str, sign_in: bool, folder_moved: bool) -> Fault {
    if sign_in || is_fatal_copy_fault(stderr) {
        return Fault::SignIn;
    }
    if !folder_moved {
        if let Some(msg) = setup_fault(stderr) {
            return Fault::Setup(msg);
        }
    }
    if is_network_fault(last_error) || is_network_fault(stderr) || !is_network_online() {
        return Fault::Network;
    }
    if folder_moved {
        return Fault::Files;
    }
    let why = if last_error.is_empty() { stderr.trim() } else { last_error };
    Fault::Other(why.lines().last().unwrap_or("").chars().take(240).collect())
}

fn setup_fault(stderr: &str) -> Option<String> {
    let low = stderr.to_ascii_lowercase();
    let quoted = ["bad glob pattern \"", " in glob \"", "too many stars in \""];
    if let Some(rest) = quoted.iter().find_map(|q| stderr.split(q).nth(1)) {
        let rest = rest.lines().next().unwrap_or(rest);
        let rule = rest.split("\" (").next().unwrap_or(rest).trim_end_matches('"').replace("\\\\", "\\");
        return Some(format!(
            "The exclude rule {rule} is not valid, so nothing was copied. Fix it in Folders, then press Resume."
        ));
    }
    let known = [
        "failed to initialise",
        "failed to load filter",
        "failed to reload",
        "unknown flag",
        "invalid argument",
        "didn't find section in config file",
    ];
    if !known.iter().any(|k| low.contains(k)) {
        return None;
    }
    let line = stderr.lines().rev().find(|l| known.iter().any(|k| l.to_ascii_lowercase().contains(k)))?;
    let line = line.split("CRITICAL: ").last().unwrap_or(line);
    Some(format!("rclone could not start: {}", line.trim().chars().take(240).collect::<String>()))
}

/// Windows ignores case in names, so the rules do too.
pub fn exclude_args(file: &Path) -> Vec<String> {
    if !file.exists() {
        return Vec::new();
    }
    vec!["--ignore-case".into(), "--exclude-from".into(), file.to_string_lossy().into_owned()]
}

/// Asks rclone itself whether it accepts these exclude rules.
pub fn check_exclude_rules(rclone_path: &str, exclude_file: &Path) -> Result<(), String> {
    let args = [
        "version".to_string(),
        "--exclude-from".into(),
        exclude_file.to_string_lossy().into_owned(),
    ];
    let (code, out) = run_rclone_exit(rclone_path, &args);
    match (code, setup_fault(&out)) {
        (0, _) | (_, None) => Ok(()),
        (_, Some(msg)) => Err(msg),
    }
}

#[derive(Default, Clone)]
struct RemoteConfFlags {
    has_custom_client: bool,
    has_token: bool,
    client_id: String,
    client_secret: String,
    root_folder_id: String,
}

fn rclone_conf_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RCLONE_CONFIG") {
        let pb = PathBuf::from(p);
        if !pb.as_os_str().is_empty() {
            return Some(pb);
        }
    }
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("rclone").join("rclone.conf"))
}

fn parse_rclone_conf_text(text: &str) -> HashMap<String, RemoteConfFlags> {
    let mut res = HashMap::new();
    let mut cur: Option<String> = None;
    for raw in text.lines() {
        let t = raw.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            let name = t[1..t.len() - 1].trim().to_string();
            res.entry(name.clone()).or_insert_with(RemoteConfFlags::default);
            cur = Some(name);
        } else if let Some(ref section) = cur {
            if let Some((k, v)) = t.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                if let Some(flags) = res.get_mut(section) {
                    if key.eq_ignore_ascii_case("client_id") && !val.is_empty() {
                        flags.has_custom_client = true;
                        flags.client_id = val.to_string();
                    } else if key.eq_ignore_ascii_case("client_secret") && !val.is_empty() {
                        flags.client_secret = val.to_string();
                    } else if key.eq_ignore_ascii_case("root_folder_id") && !val.is_empty() {
                        flags.root_folder_id = val.to_string();
                    } else if key.eq_ignore_ascii_case("token") && val.contains("access_token") {
                        flags.has_token = true;
                    }
                }
            }
        }
    }
    res
}

fn inspect_rclone_conf() -> HashMap<String, RemoteConfFlags> {
    let Some(conf) = rclone_conf_path() else {
        return HashMap::new();
    };
    let Ok(text) = fs::read_to_string(conf) else {
        return HashMap::new();
    };
    parse_rclone_conf_text(&text)
}

fn extract_ini_section(text: &str, section_name: &str) -> Option<String> {
    let mut lines_out = Vec::new();
    let mut in_target = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            let hdr = t[1..t.len() - 1].trim();
            if in_target {
                break;
            }
            if hdr.eq_ignore_ascii_case(section_name) {
                in_target = true;
                lines_out.push(line.to_string());
            }
        } else if in_target {
            lines_out.push(line.to_string());
        }
    }
    if in_target {
        while lines_out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
            lines_out.pop();
        }
        Some(lines_out.join("\n"))
    } else {
        None
    }
}

fn replace_ini_section(text: &str, section_name: &str, replacement: Option<&str>) -> String {
    let mut out = Vec::new();
    let mut skipping = false;
    let mut replaced = false;

    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            let hdr = t[1..t.len() - 1].trim();
            if skipping {
                skipping = false;
            }
            if hdr.eq_ignore_ascii_case(section_name) {
                skipping = true;
                if !replaced {
                    if let Some(rep) = replacement {
                        out.push(rep.trim_end().to_string());
                    }
                    replaced = true;
                }
                continue;
            }
        }
        if !skipping {
            out.push(line.to_string());
        }
    }
    if !replaced {
        if let Some(rep) = replacement {
            if !out.is_empty() && !out.last().map(|l| l.trim().is_empty()).unwrap_or(true) {
                out.push(String::new());
            }
            out.push(rep.trim_end().to_string());
        }
    }
    let joined = out.join("\n").trim().to_string();
    if joined.is_empty() {
        String::new()
    } else {
        format!("{joined}\n")
    }
}

fn snapshot_rclone_section(name: &str) -> Option<(String, bool)> {
    let conf = rclone_conf_path()?;
    let text = fs::read_to_string(conf).ok()?;
    let sec = extract_ini_section(&text, name)?;
    let has_tok = parse_rclone_conf_text(&sec)
        .values()
        .any(|f| f.has_token);
    Some((sec, has_tok))
}

fn restore_or_cleanup_rclone_section(name: &str, prev: Option<(String, bool)>) {
    let Some(conf) = rclone_conf_path() else {
        return;
    };
    let Ok(text) = fs::read_to_string(&conf) else {
        return;
    };
    let replacement = match prev {
        Some((ref sec, true)) => Some(sec.as_str()),
        _ => None,
    };
    let next = replace_ini_section(&text, name, replacement);
    let _ = fs::write(&conf, next.as_bytes());
}

/// Reads the accounts and the storage figures. True when Google answered.
pub fn refresh_accounts_and_quota(state: AppHandle) -> bool {
    let rclone = {
        let s = state.lock().unwrap();
        s.rclone_path.clone()
    };
    let list_out = run_rclone_simple(&rclone, &["listremotes".into()]);
    let conf_info = inspect_rclone_conf();
    let mut list = Vec::new();
    for raw in list_out.lines() {
        // Remotes are listed as `name:`; anything else is an rclone message.
        let Some(name) = raw.trim().strip_suffix(':').filter(|n| !n.is_empty() && !n.contains(' ')) else {
            continue;
        };
        let flags = conf_info.get(name);
        list.push(RemoteInfo {
            name: name.to_string(),
            has_custom_client: flags.map(|f| f.has_custom_client).unwrap_or(false),
            has_token: flags.map(|f| f.has_token).unwrap_or(false),
            client_id: flags.map(|f| f.client_id.clone()).unwrap_or_default(),
            root_folder_id: flags.map(|f| f.root_folder_id.clone()).unwrap_or_default(),
        });
    }

    let active = {
        let mut s = state.lock().unwrap();
        s.remotes = list.clone();
        let mut config_changed = false;
        if !list.is_empty()
            && !list
                .iter()
                .any(|r| r.name.eq_ignore_ascii_case(&s.config.remote))
        {
            let preferred = list
                .iter()
                .find(|r| r.has_token)
                .or_else(|| list.first())
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "gdrive".into());
            s.config.remote = preferred;
            config_changed = true;
        }
        if let Some(flags) = conf_info.get(&s.config.remote) {
            if s.config.client_id.trim().is_empty() && !flags.client_id.is_empty() {
                s.config.client_id = flags.client_id.clone();
                if !flags.client_secret.is_empty() {
                    s.config.client_secret = flags.client_secret.clone();
                }
                if s.config.root_folder_id.trim().is_empty() && !flags.root_folder_id.is_empty() {
                    s.config.root_folder_id = flags.root_folder_id.clone();
                }
                s.config.use_custom_client = true;
                config_changed = true;
            }
        }
        if config_changed {
            s.save_config();
        }
        s.config.remote.clone()
    };

    let is_connected = list
        .iter()
        .any(|r| r.name.eq_ignore_ascii_case(&active) && r.has_token);

    let mut quota = None;
    if is_connected {
        let about_out = run_rclone_simple(
            &rclone,
            &["about".into(), format!("{active}:"), "--json".into()],
        );
        let json = about_out
            .find('{')
            .zip(about_out.rfind('}'))
            .and_then(|(a, b)| about_out.get(a..=b))
            .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok());
        if let Some(val) = json.filter(|v| v.get("total").is_some() || v.get("used").is_some()) {
            let num = |k: &str| val.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
            quota = Some(QuotaInfo {
                total: num("total"),
                used: num("used"),
                free: num("free"),
                trashed: num("trashed"),
                other: num("other"),
            });
        } else if is_fatal_copy_fault(&about_out) {
            let mut s = state.lock().unwrap();
            for r in &mut s.remotes {
                if r.name.eq_ignore_ascii_case(&active) {
                    r.has_token = false;
                }
            }
            let msg = format!(
                "Google ended the sign-in for {active}. Press Sign in on the Account page, then Resume. If this happens every week, open Audience in Google Cloud and press Publish app."
            );
            s.auth_error = msg.clone();
            s.add_log("notice", msg);
        }
    }

    // A failed lookup keeps the last known figures instead of showing zero.
    let mut s = state.lock().unwrap();
    let answered = quota.is_some();
    if let Some(q) = quota {
        s.quota = q;
        s.quota_at = chrono::Local::now().format("%H:%M:%S").to_string();
        // Google just answered, so an older sign-in problem is over.
        s.auth_error.clear();
    } else if !is_connected {
        s.quota = QuotaInfo::default();
        s.quota_at.clear();
    }
    answered
}

/// The answer to a button that asks Google, also when nothing changed.
fn google_outcome(state: &AppHandle, answered: bool, title: &'static str, detail: String) -> Outcome {
    let s = state.lock().unwrap();
    if answered {
        (title, detail, ToastKind::Ok)
    } else if s.needs_sign_in() {
        ("Sign-in needed", format!("Press Sign in on the Account page to connect {}.", s.config.remote), ToastKind::Bad)
    } else {
        ("Google Drive did not answer", "Check the internet connection, then try again.".into(), ToastKind::Bad)
    }
}

pub fn check_storage(state: &AppHandle) -> Outcome {
    let before = state.lock().unwrap().quota.clone();
    let answered = refresh_accounts_and_quota(state.clone());
    let now = state.lock().unwrap().quota.clone();
    let free = format_bytes_short(now.free as f64);
    let detail = if now == before { format!("Nothing changed: {free} free.") } else { format!("{free} free now.") };
    google_outcome(state, answered, "Storage checked", detail)
}

pub fn select_remote(state: &AppHandle, raw_name: &str) -> Outcome {
    let name = sanitize_remote_name(raw_name);
    let conf_info = inspect_rclone_conf();
    {
        let mut s = state.lock().unwrap();
        s.config.remote = name.clone();
        s.config.signed_in_at.clear();
        s.auth_error.clear();
        if let Some(flags) = conf_info.get(&name) {
            if !flags.client_id.is_empty() {
                s.config.client_id = flags.client_id.clone();
                if !flags.client_secret.is_empty() {
                    s.config.client_secret = flags.client_secret.clone();
                }
                s.config.root_folder_id = flags.root_folder_id.clone();
                s.config.use_custom_client = true;
            }
        }
        s.save_config();
        s.add_log("info", format!("Switched active Google Drive remote to '{name}'."));
    }
    let answered = refresh_accounts_and_quota(state.clone());
    google_outcome(state, answered, "Account changed", format!("Files are now copied to {name}."))
}

pub fn kill_active_auth_proc(state: &AppHandle) {
    let pid = {
        let mut s = state.lock().unwrap();
        s.active_auth_pid.take()
    };
    if let Some(p) = pid {
        kill_pid(p);
    }
    // Also clean up any orphaned rclone OAuth webserver holding port 53682
    for (p, cmd) in list_rclone_commands() {
        let low = cmd.to_ascii_lowercase();
        if low.contains("config create") || low.contains(" authorize ") {
            kill_pid(p);
        }
    }
}

pub fn run_rclone_auth_flow(
    state: AppHandle,
    name: String,
    _use_custom: bool,
    cid: String,
    csec: String,
    root_id: String,
) {
    kill_active_auth_proc(&state);
    thread::sleep(Duration::from_millis(200));

    let cid = cid.trim().to_string();
    let csec = csec.trim().to_string();
    let root_id = root_id.trim().to_string();

    if cid.is_empty() || csec.is_empty() {
        let msg = "Custom Google Cloud OAuth Client ID and Client Secret are required first (shared rclone client causes Google rate-limit errors). Import your client_secret JSON or enter credentials in Accounts.";
        let mut s = state.lock().unwrap();
        s.auth_error = msg.into();
        s.add_log("error", msg);
        s.push_toast("Custom OAuth required", "Import JSON or enter Client ID & Secret first.", ToastKind::Bad);
        return;
    }

    let (rclone_path, base_dir) = {
        let mut s = state.lock().unwrap();
        s.pending_auth_url.clear();
        s.auth_error.clear();
        s.add_log(
            "info",
            format!("Configuring remote '{name}' (Custom Google Cloud OAuth Client) — check browser to authorize..."),
        );
        (s.rclone_path.clone(), s.paths.base_dir.clone())
    };

    let prev_section = snapshot_rclone_section(&name);

    let mut args = vec![
        "config".into(),
        "create".into(),
        name.clone(),
        "drive".into(),
        "scope=drive".into(),
        format!("client_id={cid}"),
        format!("client_secret={csec}"),
    ];
    if !root_id.is_empty() {
        args.push(format!("root_folder_id={root_id}"));
    }

    let mut exit_ok = false;
    match spawn_no_window(&rclone_path, &args, Some(&base_dir)) {
        Ok(mut child) => {
            let pid = child.id();
            {
                state.lock().unwrap().active_auth_pid = Some(pid);
            }
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let state_err = state.clone();
            let err_handle = thread::spawn(move || {
                if let Some(se) = stderr {
                    let reader = BufReader::new(se);
                    for line in reader.lines().map_while(Result::ok) {
                        let t = line.trim();
                        if let Some(url) = extract_auth_url(t) {
                            let mut s = state_err.lock().unwrap();
                            s.pending_auth_url = url.clone();
                            s.add_log(
                                "notice",
                                format!("Sign-in URL ready (open in InPrivate/Incognito if Google shows 400): {url}"),
                            );
                        } else if t.to_ascii_lowercase().contains("fatal error:")
                            || t.to_ascii_lowercase().starts_with("error:")
                        {
                            let mut s = state_err.lock().unwrap();
                            s.auth_error = t.to_string();
                            s.add_log("error", t.to_string());
                        }
                    }
                }
            });

            if let Some(so) = stdout {
                let mut out_text = String::new();
                let mut r = BufReader::new(so);
                let _ = r.read_to_string(&mut out_text);
                let clean = redact_rclone_output(&out_text);
                if !clean.trim().is_empty() && !clean.to_ascii_lowercase().contains("access_token") {
                    state.lock().unwrap().add_log("info", clean.trim().to_string());
                }
            }
            exit_ok = child.wait().map(|st| st.success()).unwrap_or(false);
            let _ = err_handle.join();
        }
        Err(e) => {
            let mut s = state.lock().unwrap();
            s.auth_error = e.to_string();
            s.add_log("error", format!("OAuth launch failed: {e}"));
        }
    }

    let authed_ok = exit_ok
        && inspect_rclone_conf()
            .get(&name)
            .map(|f| f.has_token && f.has_custom_client)
            .unwrap_or(false);

    if authed_ok {
        let hwnd = state.lock().unwrap().main_hwnd;
        // The browser is in front, so the result would go unseen. Not under the lock: the
        // window's own thread may be waiting for it.
        crate::win::show_and_focus_hwnd(hwnd);
        let mut s = state.lock().unwrap();
        s.request_focus = true;
        s.config.signed_in_at = chrono::Local::now().format("%-d %B at %H:%M").to_string();
        s.active_auth_pid = None;
        s.pending_auth_url.clear();
        s.auth_error.clear();
        s.config.remote = name.clone();
        s.config.client_id = cid;
        s.config.client_secret = csec;
        s.config.root_folder_id = root_id;
        s.config.use_custom_client = true;
        s.save_config();
        s.add_log(
            "info",
            format!("Authorized remote '{name}' with Custom OAuth Client."),
        );
        s.push_toast(
            "Account connected",
            "Saved on this laptop. You do not need to sign in again.",
            ToastKind::Ok,
        );
    } else {
        restore_or_cleanup_rclone_section(&name, prev_section);
        let mut s = state.lock().unwrap();
        s.active_auth_pid = None;
        s.pending_auth_url.clear();
        if s.auth_error.is_empty() {
            s.auth_error = format!("Sign-in for '{name}' did not finish. Previous account settings were preserved.");
        }
        let why = s.auth_error.clone();
        s.push_toast("Sign-in did not finish", why, ToastKind::Bad);
    }
    refresh_accounts_and_quota(state);
}

fn extract_auth_url(line: &str) -> Option<String> {
    let idx = line.find("http://127.0.0.1:")?;
    let rest = &line[idx..];
    if !rest.contains("/auth?state=") {
        return None;
    }
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

fn redact_rclone_output(text: &str) -> String {
    text.lines()
        .map(|l| {
            let t = l.trim_start();
            if t.to_ascii_lowercase().starts_with("token")
                && t.contains('=')
                || t.to_ascii_lowercase().starts_with("client_secret") && t.contains('=')
            {
                let key = t.split('=').next().unwrap_or("secret").trim();
                format!("{key} = [REDACTED]")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn disconnect_remote(state: &AppHandle, raw_name: &str) -> Outcome {
    let name = sanitize_remote_name(raw_name);
    let rclone = state.lock().unwrap().rclone_path.clone();
    let _ = run_rclone_simple(&rclone, &["config".into(), "delete".into(), name.clone()]);
    {
        state
            .lock()
            .unwrap()
            .add_log("notice", format!("Disconnected Google Drive remote: {name}"));
    }
    refresh_accounts_and_quota(state.clone());
    if state.lock().unwrap().remotes.iter().any(|r| r.name == name) {
        ("Still connected", format!("{name} could not be removed from this laptop."), ToastKind::Bad)
    } else {
        ("Disconnected", format!("{name} is no longer on this laptop. Files on Drive stay."), ToastKind::Ok)
    }
}

// --- rclone control channel ---

pub fn query_rc_stats(port: u16) -> Option<serde_json::Value> {
    rc_post(port, "core/stats", serde_json::json!({}))
}

/// Applies speed settings to the copy that is running now.
pub fn apply_live_settings(state: &AppHandle) {
    let (port, transfers, checkers, rate) = {
        let s = state.lock().unwrap();
        if s.active_rclone_pid.is_none() || s.rc_port == 0 {
            return;
        }
        (s.rc_port, s.config.transfers, s.config.checkers, s.config.bwlimit_arg())
    };
    rc_post(
        port,
        "options/set",
        serde_json::json!({"main": {"Transfers": transfers, "Checkers": checkers}}),
    );
    rc_post(port, "core/bwlimit", serde_json::json!({ "rate": rate }));
}

pub fn post_rc_quit(port: u16) {
    if port != 0 {
        rc_post(port, "core/quit", serde_json::json!({}));
    }
}

// --- Sync Control ---

pub fn start_sync(state: AppHandle, dry_run: bool, fresh: bool, user_initiated: bool) {
    let (should_start, paths_to_clean) = {
        let mut s = state.lock().unwrap();
        if !user_initiated && s.auto_start_blocked() {
            if !s.hold_noted {
                s.hold_noted = true;
                s.add_log("info", "Staying paused until you press Resume.");
            }
            return;
        }
        if s.sync.running {
            return;
        }
        let has_valid_folder = s.one_folder.as_ref().map(|v| !v.is_empty()).unwrap_or_else(|| {
            s.config
                .folders
                .iter()
                .any(|f| f.enabled && Path::new(&f.local_path).is_dir())
        });
        if !has_valid_folder {
            s.one_folder = None;
            s.sync.last_status = "No enabled existing folders to sync".into();
            s.add_log("notice", "No enabled local folders exist to sync.");
            s.push_toast("Nothing to sync", "Add an enabled folder in Folders first.", ToastKind::Info);
            return;
        }
        if !s.is_connected() {
            s.one_folder = None;
            s.sync.last_status = "Connect a Google Drive account first".into();
            s.add_log("notice", "Connect a Google Drive account in Accounts before starting sync.");
            s.push_toast("Account needed", "Press Sign in on the Account page first.", ToastKind::Bad);
            return;
        }
        // A dry run only looks: it must not release a copy the user paused.
        if user_initiated && !dry_run {
            s.user_hold = false;
            s.hold_noted = false;
            s.checkpoint.user_hold = false;
            if s.checkpoint.reason.eq_ignore_ascii_case("user")
                || s.checkpoint.reason.eq_ignore_ascii_case("error")
            {
                s.checkpoint.reason.clear();
            }
            s.save_checkpoint();
        }
        s.announce_resume = user_initiated;
        s.fatal_copy_fault = false;
        s.stop_requested = false;
        s.halt_for_error = false;
        s.pause_reason.clear();
        s.pause_message.clear();
        s.network_announced = false;
        s.track_checkpoint = !dry_run;
        s.resume_this_run = s.track_checkpoint && !fresh && s.checkpoint.resumable;

        let since = if s.one_folder.is_some() || (!fresh && s.checkpoint.since > 0) { s.checkpoint.since } else { crate::changes::now_secs() };
        if s.track_checkpoint && fresh {
            s.checkpoint = Default::default();
            s.checkpoint.phase = "complete".into();
            s.checkpoint.resumable = false;
            s.save_checkpoint();
        }
        if s.track_checkpoint && !s.resume_this_run {
            s.checkpoint = Default::default();
            s.checkpoint.resumable = true;
            s.checkpoint.phase = "running".into();
        }
        if s.track_checkpoint {
            s.checkpoint.since = since;
        }

        let resume = s.resume_this_run;
        let cp = s.checkpoint.clone();
        let cfg = &mut s.config;
        cfg.compare_mode = crate::config::normalize_compare(&cfg.compare_mode);
        cfg.verbose_skips = true;
        let cmp_lbl = compare_label(&cfg.compare_mode).to_string();
        let eff_chunk = effective_chunk_mb(cfg.transfers, cfg.chunk_size_mb);
        let par = cfg.transfers;

        let mut next_sync = crate::state::SyncStatus::default();
        next_sync.running = true;
        next_sync.dry_run = dry_run;
        next_sync.upload_verb = "copy".into();
        next_sync.compare = cmp_lbl;
        next_sync.parallelism = par;
        next_sync.effective_chunk_mb = eff_chunk;
        next_sync.resumed_run = resume;
        next_sync.failed_files = cp.failed_files.clone();
        if resume {
            next_sync.bytes = cp.bytes;
            next_sync.transfers = cp.transfers;
            next_sync.checks = cp.checks;
            next_sync.skipped = cp.checks;
            next_sync.skipped_bytes = cp.skipped_bytes;
            next_sync.skipped_listed = cp.skipped_listed;
            next_sync.skipped_files = cp.skipped_files.clone();
            next_sync.uploaded_listed = cp.uploaded_listed;
            next_sync.uploaded_files = cp.uploaded_files.clone();
            let cur = if cp.current_local.is_empty() {
                "the unfinished folder"
            } else {
                &cp.current_local
            };
            next_sync.last_status =
                format!("Resuming at {cur}. Finished folders stay finished.");
        } else {
            next_sync.last_status = if dry_run {
                format!("Starting dry run (copy, {})...", next_sync.compare)
            } else {
                format!("Starting one-way copy ({})...", next_sync.compare)
            };
        }
        s.sync = next_sync;
        s.side_done_bytes = 0;
        s.side_done_total_bytes = 0;
        s.side_done_transfers = 0;
        s.side_done_total_transfers = 0;
        s.side_done_checks = 0;
        s.side_done_total_checks = 0;
        s.side_done_errors = 0;
        s.rate_bytes = -1;
        s.rate_at = None;
        s.last_current_speed = 0.0;
        s.last_skip_log_at = None;
        s.last_progress_log_checks = -1;
        s.last_progress_log_transfers = -1;

        let clean = if !resume {
            Some((s.paths.summary_path.clone(), s.paths.session_log_path.clone()))
        } else {
            None
        };
        (true, clean)
    };

    if !should_start {
        return;
    }
    if let Some((sum_p, log_p)) = paths_to_clean {
        let _ = fs::remove_file(sum_p);
        let _ = fs::remove_file(log_p);
    }

    thread::spawn(move || run_sync_loop(state, dry_run));
}

pub fn start_one_folder(state: AppHandle, local_path: &str) -> Result<(), String> {
    if local_path.is_empty() || !Path::new(local_path).is_dir() {
        return Err("That folder is not on this laptop.".into());
    }
    {
        let mut s = state.lock().unwrap();
        if s.sync.running {
            return Err("A copy is already running.".into());
        }
        if s.checkpoint.resumable {
            return Err("Resume or start over before copying a single folder. A paused copy is still waiting.".into());
        }
        let found: Vec<FolderMapping> = s
            .config
            .folders
            .iter()
            .filter(|f| f.local_path.eq_ignore_ascii_case(local_path))
            .map(|f| FolderMapping {
                enabled: true,
                local_path: f.local_path.clone(),
                remote_path: f.remote_path.clone(),
                archive_upload: f.archive_upload,
            })
            .collect();
        if found.is_empty() {
            return Err("That folder is not in the mapped list.".into());
        }
        s.one_folder = Some(found);
    }
    start_sync(state, false, true, true);
    Ok(())
}

/// Pauses, and waits until nothing is being sent any more.
pub fn pause_sync(state: &AppHandle) -> Outcome {
    stop_sync(state);
    for _ in 0..150 {
        if !state.lock().unwrap().sync.running {
            return ("Copy paused", "Stays paused until you press Resume.".into(), ToastKind::Ok);
        }
        thread::sleep(Duration::from_millis(100));
    }
    ("Still stopping", "The last files are taking longer than usual to stop.".into(), ToastKind::Info)
}

pub fn stop_sync(state: &AppHandle) {
    let (active_pid, side_pid, port) = {
        let mut s = state.lock().unwrap();
        if !s.shutting_down {
            s.user_hold = true;
            s.hold_noted = true;
            s.pause_reason = "user".into();
            s.watch_restart = false;
            s.stop_requested = true;
            s.checkpoint.user_hold = true;
            if s.sync.running || s.checkpoint.resumable {
                s.checkpoint.reason = "user".into();
                s.checkpoint.phase = "paused".into();
                s.checkpoint.resumable = true;
            }
            s.save_checkpoint();
        }
        if !s.sync.running && !s.sync.waiting_network {
            return;
        }
        if s.pause_reason.is_empty() {
            s.pause_reason = "user".into();
        }
        s.stop_requested = true;
        s.watch_restart = false;
        (s.active_rclone_pid, s.side_rclone_pid, s.rc_port)
    };

    if active_pid.is_some() {
        post_rc_quit(port);
    }
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(1200));
        if let Some(p) = active_pid {
            kill_pid(p);
        }
        if let Some(sp) = side_pid {
            kill_pid(sp);
        }
    });
}

pub fn shutdown_app(state: &AppHandle) {
    let (active_pid, side_pid, auth_pid, rev_pid, bak_pid, mount_pid, port) = {
        let mut s = state.lock().unwrap();
        s.shutting_down = true;
        s.stop_requested = true;
        s.watch_restart = false;
        if s.sync.running && s.track_checkpoint {
            s.checkpoint.phase = "interrupted".into();
            s.checkpoint.reason = "shutdown".into();
            s.checkpoint.resumable = true;
            s.save_checkpoint();
        }
        s.save_config();
        s.save_last_summary();
        s.save_app_logs();
        s.sync.running = false;
        s.request_exit = true;
        (
            s.active_rclone_pid,
            s.side_rclone_pid,
            s.active_auth_pid,
            s.review.active_pid,
            s.backup.active_pid.or(s.changes.pid),
            // Killing a mount restarts every unfinished upload from zero, so one that
            // still has files to send stays on. The next launch picks it up again.
            if s.mount.pending.is_empty() { s.mount.pid.take() } else { None },
            s.rc_port,
        )
    };
    if active_pid.is_some() {
        post_rc_quit(port);
    }
    for pid in [active_pid, side_pid, auth_pid, rev_pid, bak_pid, mount_pid]
        .into_iter()
        .flatten()
    {
        kill_pid(pid);
    }
}

/// Finds an early copy of the next folder that outlived the last DriveSync. Copying that
/// folder a second time beside it would leave two files of each name on Drive.
pub fn adopt_side_copy(state: &AppHandle) {
    for (pid, cmd) in list_rclone_commands() {
        let low = cmd.to_lowercase();
        if !low.contains(" copy ") || !low.contains("sync_side.jsonl") {
            continue;
        }
        let mut s = state.lock().unwrap();
        let found = s.config.folders.iter().find(|f| {
            let target = format!("{}:{}", s.config.remote, f.remote_path.trim_matches('/'));
            low.contains(&f.local_path.to_lowercase()) && low.contains(&target.to_lowercase())
        });
        if let Some((key, path)) = found.map(|f| (f.key(), f.local_path.clone())) {
            s.side_rclone_pid = Some(pid);
            s.side_folder_key = key;
            s.add_log("info", format!("{path} is still being copied from before. It is left to finish first."));
            return;
        }
    }
}

pub fn adopt_live_copy(state: AppHandle) -> bool {
    adopt_side_copy(&state);
    let cmds = list_rclone_commands();
    for (pid, cmd) in cmds {
        let low = cmd.to_ascii_lowercase();
        if !low.contains(" copy ") || !low.contains("sync_session.jsonl") {
            continue;
        }
        let port = rc_port_of(&cmd).unwrap_or(0);
        if let Some(stats) = query_rc_stats(port) {
            let items = parse_transferring(&stats);
            {
                let mut s = state.lock().unwrap();
                s.sync.running = true;
                s.sync.dry_run = low.contains("--dry-run");
                s.active_rclone_pid = Some(pid);
                s.rc_port = port;
                s.stop_requested = false;
                if let Some(first) = items.first() {
                    let norm = first.name.replace('\\', "/");
                    let folders = s.config.folders.clone();
                    for (idx, f) in folders.iter().enumerate() {
                        if !f.enabled {
                            continue;
                        }
                        if Path::new(&f.local_path).join(&norm).exists() {
                            s.sync.folder_index = idx;
                            s.sync.folder_total = folders.iter().filter(|x| x.enabled).count();
                            s.sync.current_local = f.local_path.clone();
                            s.sync.current_remote = f.remote_path.clone();
                            break;
                        }
                    }
                }
                s.sync.last_status = "Attached to the copy that was already running.".into();
                s.add_log("info", "Attached to the copy that was already running. It was not started again.");
            }
            thread::spawn(move || watch_adopted_rclone(state, pid, port));
            return true;
        }
    }
    false
}

fn watch_adopted_rclone(state: AppHandle, pid: u32, port: u16) {
    while crate::win::is_pid_alive(pid) {
        {
            let s = state.lock().unwrap();
            if s.shutting_down || s.stop_requested {
                break;
            }
        }
        if let Some(stats) = query_rc_stats(port) {
            let bytes = stats.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
            let total_bytes = stats.get("totalBytes").and_then(|v| v.as_i64()).unwrap_or(0);
            let transfers = stats.get("transfers").and_then(|v| v.as_i64()).unwrap_or(0);
            let total_transfers = stats.get("totalTransfers").and_then(|v| v.as_i64()).unwrap_or(0);
            let checks = stats.get("checks").and_then(|v| v.as_i64()).unwrap_or(0);
            let total_checks = stats.get("totalChecks").and_then(|v| v.as_i64()).unwrap_or(0);
            let errors = stats.get("errors").and_then(|v| v.as_i64()).unwrap_or(0);
            let speed = stats.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let elapsed = stats.get("elapsedTime").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let eta = stats.get("eta").and_then(|v| v.as_f64());
            let tr = parse_transferring(&stats);
            let chk = parse_checking(&stats);

            let live_tr_speed: f64 = tr.iter().map(|t| t.speed.max(0.0)).sum();
            let mut s = state.lock().unwrap();
            let cur = s.update_current_speed(bytes, live_tr_speed);
            s.sync.bytes = bytes;
            s.sync.total_bytes = total_bytes;
            s.sync.transfers = transfers;
            s.sync.total_transfers = total_transfers;
            s.sync.checks = checks;
            s.sync.total_checks = total_checks;
            s.sync.skipped = checks;
            s.sync.errors = errors;
            s.sync.speed = speed;
            s.sync.average_speed = speed;
            s.sync.current_speed = cur;
            s.sync.eta = eta;
            s.sync.elapsed_time = elapsed;
            s.sync.uploading_now = tr.len();
            s.sync.transferring = tr;
            s.sync.checking = chk;
        }
        thread::sleep(Duration::from_millis(900));
    }
    let go_on = {
        let mut s = state.lock().unwrap();
        s.sync.running = false;
        s.sync.transferring.clear();
        s.sync.checking.clear();
        s.sync.uploading_now = 0;
        s.sync.speed = 0.0;
        s.sync.current_speed = 0.0;
        s.sync.eta = None;
        s.active_rclone_pid = None;
        s.sync.last_status = "Attached copy finished.".into();
        s.checkpoint.resumable && !s.stop_requested && !s.auto_start_blocked()
    };
    refresh_accounts_and_quota(state.clone());
    // The attached copy was one folder of an unfinished run: carry on with the rest.
    if go_on {
        start_sync(state, false, false, false);
    }
}

// --- Main Sync Loop ---

/// After this time a file is read again, even if its size and date are the same.
const REREAD: &str = "168h";

/// A folder name for a path. Two copies run at once, and one store cannot serve both.
fn safe_name(path: &str) -> String {
    path.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect()
}

/// Bigger pieces are quicker, but all of them wait in memory. A quarter of what is free is enough.
fn affordable_chunk_mb(transfers: i32, requested_mb: i32) -> i32 {
    chunk_within(transfers, requested_mb, (crate::win::free_ram_mb() / 4).clamp(128, 1024) as i64)
}

fn build_copy_args(
    cfg: &AppConfig,
    exclude_path: &Path,
    local: &str,
    target: &str,
    transfers: i32,
    checkers: i32,
    chunk_mb: i32,
    log_file: &Path,
    dry_run: bool,
    rc_port: Option<u16>,
) -> Vec<String> {
    let mut args = vec!["copy".into(), local.into(), target.into()];
    if compare_arg(&cfg.compare_mode) == "--checksum" {
        // Without this, every run reads every file on the laptop again.
        let store = exclude_path.with_file_name("checksums").join(safe_name(local));
        args[1] = format!(":hasher,remote='{}',hashes=md5,max_age={REREAD}:", local.replace('\'', "''"));
        args.extend(["--cache-dir".into(), store.to_string_lossy().into_owned()]);
    }
    if let Some(port) = rc_port {
        args.extend(rc_args(port));
    }
    let cmp = compare_arg(&cfg.compare_mode);
    if !cmp.is_empty() {
        args.push(cmp.into());
    }
    args.push("--fast-list".into());
    args.push("--bwlimit".into());
    args.push(cfg.bwlimit_arg());
    args.push("--buffer-size".into());
    args.push(format!("{}M", buffer_mb_for(transfers)));
    args.push("--max-buffer-memory".into());
    args.push("256M".into());
    // Gives the memory of finished pieces back to Windows straight away.
    args.push("--use-mmap".into());
    args.push("--retries".into());
    args.push("12".into());
    args.push("--retries-sleep".into());
    args.push("5s".into());
    args.push("--low-level-retries".into());
    args.push("20".into());
    args.push("--timeout".into());
    args.push("10m".into());
    args.push("--contimeout".into());
    args.push("60s".into());
    args.push("--transfers".into());
    args.push(transfers.to_string());
    args.push("--checkers".into());
    args.push(checkers.to_string());
    let ord = order_by_arg(&cfg.order_by);
    if !ord.is_empty() {
        for part in ord.split_whitespace() {
            args.push(part.into());
        }
    }
    args.push("--drive-chunk-size".into());
    args.push(format!("{chunk_mb}M"));
    args.push("--drive-upload-cutoff".into());
    args.push("8M".into());
    args.push("--drive-pacer-min-sleep".into());
    args.push(format!("{}ms", cfg.pacer_min_sleep_ms));
    args.push("--drive-pacer-burst".into());
    args.push("1000".into());
    if cfg.tps_limit > 0 {
        args.push("--tpslimit".into());
        args.push(cfg.tps_limit.to_string());
    }
    if cfg.min_age_minutes > 0 {
        args.push("--min-age".into());
        args.push(format!("{}m", cfg.min_age_minutes));
    }
    args.extend(exclude_args(exclude_path));
    args.push("--use-json-log".into());
    args.push("--stats".into());
    args.push("2s".into());
    args.push("--log-level".into());
    args.push("DEBUG".into());
    args.push("--log-file".into());
    args.push(log_file.to_string_lossy().into_owned());
    if dry_run {
        args.push("--dry-run".into());
    }
    args
}

fn run_sync_loop(state: AppHandle, dry_run: bool) {
    let (
        cfg,
        rclone_path,
        base_dir,
        logs_dir,
        exclude_path,
        log_file,
        staging_dir,
        enabled_folders,
        resume_this_run,
        track_checkpoint,
        mut base_bytes,
        mut base_total_bytes,
        mut base_transfers,
        mut base_total_transfers,
        mut base_checks,
        mut base_total_checks,
    ) = {
        let mut s = state.lock().unwrap();
        let cfg = s.config.clone();
        let folders = if let Some(one) = s.one_folder.take() {
            one
        } else {
            cfg.folders
                .iter()
                .filter(|f| f.enabled && Path::new(&f.local_path).is_dir())
                .cloned()
                .collect()
        };
        s.sync.folder_total = folders.len();
        (
            cfg,
            s.rclone_path.clone(),
            s.paths.base_dir.clone(),
            s.paths.logs_dir.clone(),
            s.paths.exclude_path.clone(),
            s.paths.session_log_path.clone(),
            s.paths.staging_dir.clone(),
            folders,
            s.resume_this_run,
            s.track_checkpoint,
            s.sync.bytes,
            s.sync.total_bytes,
            s.sync.transfers,
            s.sync.total_transfers,
            s.sync.checks,
            s.sync.total_checks,
        )
    };

    if enabled_folders.is_empty() {
        let mut s = state.lock().unwrap();
        s.sync.running = false;
        s.sync.last_status = "No enabled existing folders to sync".into();
        s.add_log("notice", "No enabled local folders exist to sync.");
        return;
    }

    if !resume_this_run {
        let _ = fs::remove_file(&log_file);
    }

    let chunk_used = affordable_chunk_mb(cfg.transfers, cfg.chunk_size_mb);
    let mut start_idx = 0usize;
    {
        let mut s = state.lock().unwrap();
        if resume_this_run {
            start_idx = enabled_folders.len();
            for (i, f) in enabled_folders.iter().enumerate() {
                if !s.checkpoint.done_contains(&f.key()) {
                    start_idx = i;
                    break;
                }
            }
            let cur_num = (start_idx + 1).min(enabled_folders.len());
            s.add_log(
                "info",
                format!(
                    "Resuming copy. {start_idx} folder(s) already finished. Continuing at folder {cur_num} of {}.",
                    enabled_folders.len()
                ),
            );
            if s.announce_resume && s.config.notify_on_complete {
                s.push_toast(
                    "Resuming backup",
                    "Finished folders are not started again.",
                    ToastKind::Info,
                );
            }
            s.announce_resume = false;
        } else if track_checkpoint {
            s.checkpoint.order = enabled_folders.iter().map(FolderMapping::key).collect();
            s.checkpoint.done.clear();
            s.checkpoint.failed_files.clear();
            s.checkpoint.folder_total = enabled_folders.len();
            s.checkpoint.folder_index = 0;
            s.checkpoint.phase = "running".into();
            s.checkpoint.resumable = true;
            s.checkpoint.dry_run = false;
            s.save_checkpoint();
        }
    }

    rotate_logs(&logs_dir, &log_file);

    let mut reached_end = true;
    let mut problem_folders = 0usize;
    let finished = |key: &str| {
        let s = state.lock().unwrap();
        s.track_checkpoint && s.checkpoint.done_contains(key)
    };

    for (idx, fm) in enabled_folders.iter().enumerate().skip(start_idx) {
        {
            let s = state.lock().unwrap();
            if s.stop_requested || s.shutting_down {
                reached_end = false;
                break;
            }
        }
        let folder_key = fm.key();
        if finished(&folder_key) {
            state
                .lock()
                .unwrap()
                .add_log("info", format!("Skipping finished folder {}", fm.local_path));
            continue;
        }
        wait_for_side_folder(&state, &folder_key);
        if finished(&folder_key) {
            state
                .lock()
                .unwrap()
                .add_log("info", format!("Skipping finished folder {}", fm.local_path));
            continue;
        }

        if fm.archive_upload {
            if dry_run {
                state
                    .lock()
                    .unwrap()
                    .add_log("notice", format!("Would pack {} into one archive.", fm.local_path));
                continue;
            }
            if !wait_until_online(&state, &fm.local_path, idx, enabled_folders.len()) {
                reached_end = false;
                break;
            }
            if upload_folder_as_archive(
                &state,
                &cfg,
                &rclone_path,
                &base_dir,
                &exclude_path,
                &staging_dir,
                &log_file,
                fm,
                idx,
                enabled_folders.len(),
            ) {
                mark_folder_done(&state, &folder_key, idx, enabled_folders.len(), fm);
                state
                    .lock()
                    .unwrap()
                    .add_log("info", format!("Uploaded {} as one archive.", fm.local_path));
            } else {
                problem_folders += 1;
            }
            continue;
        }

        maybe_start_next_folder(
            &state,
            &cfg,
            &rclone_path,
            &base_dir,
            &logs_dir,
            &exclude_path,
            &enabled_folders,
            idx,
            chunk_used,
            dry_run,
        );

        {
            state.lock().unwrap().active_folder_index = idx;
        }

        let target = format!("{}:{}", cfg.remote, fm.remote_path.trim_matches('/'));
        let mut folder_done = false;
        let mut attempt = 0;
        let mut network_waits = 0;
        let mut moved_on = false;

        while !folder_done {
            {
                let s = state.lock().unwrap();
                if s.stop_requested || s.shutting_down {
                    break;
                }
            }
            {
                let mut s = state.lock().unwrap();
                s.fatal_copy_fault = false;
                s.last_rclone_error.clear();
            }
            attempt += 1;
            if !wait_until_online(&state, &fm.local_path, idx, enabled_folders.len()) {
                break;
            }

            {
                let mut s = state.lock().unwrap();
                s.sync.folder_index = idx;
                s.sync.current_local = fm.local_path.clone();
                s.sync.current_remote = fm.remote_path.clone();
                s.sync.transferring.clear();
                s.sync.checking.clear();
                s.rate_bytes = -1;
                s.rate_at = None;
                s.log_folder_bytes = 0;
                (s.sync.folder_bytes, s.sync.folder_total_bytes) = (0, 0);
                s.log_folder_total_bytes = 0;
                s.log_folder_transfers = 0;
                s.log_folder_total_transfers = 0;
                s.log_folder_checks = 0;
                s.log_folder_total_checks = 0;
                s.log_folder_errors = 0;
                s.log_folder_speed = 0.0;
                s.log_folder_elapsed = 0.0;
                s.add_log(
                    "info",
                    format!(
                        "=== [{}/{}] COPY {} -> {}{} ===",
                        idx + 1,
                        enabled_folders.len(),
                        fm.local_path,
                        target,
                        if dry_run { " (DRY RUN)" } else { "" }
                    ),
                );
            }

            let mut log_offset = fs::metadata(&log_file).map(|m| m.len()).unwrap_or(0);
            let rc_port = free_rc_port();
            let args = build_copy_args(
                &cfg,
                &exclude_path,
                &fm.local_path,
                &target,
                cfg.transfers,
                cfg.checkers,
                chunk_used,
                &log_file,
                dry_run,
                Some(rc_port),
            );
            {
                state
                    .lock()
                    .unwrap()
                    .add_log("info", format!("rclone {}", args.join(" ")));
            }

            let mut folder_bytes = 0i64;
            let mut folder_total_bytes = 0i64;
            let mut folder_transfers = 0i64;
            let mut folder_total_transfers = 0i64;
            let mut folder_checks = 0i64;
            let mut folder_total_checks = 0i64;
            let mut folder_errors = 0i64;

            match spawn_no_window(&rclone_path, &args, Some(&base_dir)) {
                Ok(mut child) => {
                    let pid = child.id();
                    {
                        let mut s = state.lock().unwrap();
                        s.active_rclone_pid = Some(pid);
                        s.rc_port = rc_port;
                    }
                    let stderr_tail = drain_pipes(&mut child);

                    let mut first_stats = true;
                    let mut progress_tick = 0u64;
                    let exit_code: i32;

                    loop {
                        {
                            let s = state.lock().unwrap();
                            if s.stop_requested || s.shutting_down {
                                drop(s);
                                post_rc_quit(rc_port);
                                thread::sleep(Duration::from_millis(400));
                                let _ = child.kill();
                                exit_code = child.wait().map(|st| st.code().unwrap_or(-1)).unwrap_or(-1);
                                break;
                            }
                        }

                        if let Ok(Some(st)) = child.try_wait() {
                            exit_code = st.code().unwrap_or(-1);
                            break;
                        }

                        if first_stats {
                            thread::sleep(Duration::from_millis(250));
                            first_stats = false;
                        }

                        log_offset = tail_json_log(&state, &log_file, log_offset, &fm.local_path);
                        if let Some(stats) = query_rc_stats(rc_port) {
                            folder_bytes = stats.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
                            folder_total_bytes = stats.get("totalBytes").and_then(|v| v.as_i64()).unwrap_or(0);
                            folder_transfers = stats.get("transfers").and_then(|v| v.as_i64()).unwrap_or(0);
                            folder_total_transfers = stats.get("totalTransfers").and_then(|v| v.as_i64()).unwrap_or(0);
                            folder_checks = stats.get("checks").and_then(|v| v.as_i64()).unwrap_or(0);
                            folder_total_checks = stats.get("totalChecks").and_then(|v| v.as_i64()).unwrap_or(0);
                            folder_errors = stats.get("errors").and_then(|v| v.as_i64()).unwrap_or(0);
                            let speed = stats.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0);
                            let elapsed = stats.get("elapsedTime").and_then(|v| v.as_f64()).unwrap_or(0.0);
                            let eta = stats.get("eta").and_then(|v| v.as_f64());

                            let tr_list = parse_transferring(&stats);
                            let chk_list = parse_checking(&stats);
                            let live_tr_speed: f64 = tr_list.iter().map(|t| t.speed.max(0.0)).sum();

                            let mut s = state.lock().unwrap();
                            let session_bytes = base_bytes + s.side_done_bytes + folder_bytes;
                            let current = s.update_current_speed(session_bytes, live_tr_speed);

                            s.sync.bytes = session_bytes;
                            s.sync.total_bytes = base_total_bytes + s.side_done_total_bytes + folder_total_bytes;
                            (s.sync.folder_bytes, s.sync.folder_total_bytes) = (folder_bytes, folder_total_bytes);
                            s.sync.transfers = base_transfers + s.side_done_transfers + folder_transfers;
                            s.sync.total_transfers = base_total_transfers + s.side_done_total_transfers + folder_total_transfers;
                            s.sync.checks = base_checks + s.side_done_checks + folder_checks;
                            s.sync.total_checks = base_total_checks + s.side_done_total_checks + folder_total_checks;
                            s.sync.skipped = s.sync.checks;
                            s.sync.errors = s.side_done_errors + folder_errors;
                            s.sync.speed = speed;
                            s.sync.average_speed = speed;
                            s.sync.current_speed = current;
                            s.sync.eta = eta;
                            s.sync.elapsed_time = elapsed;
                            s.sync.uploading_now = tr_list.len();
                            s.sync.parallelism = cfg.transfers;
                            s.sync.effective_chunk_mb = chunk_used;

                            progress_tick += 1;
                            if track_checkpoint && progress_tick % 4 == 0 {
                                remember_progress_locked(
                                    &mut s,
                                    idx,
                                    enabled_folders.len(),
                                    &fm.local_path,
                                    &fm.remote_path,
                                );
                            }
                            if progress_tick == 1 || progress_tick % 4 == 0 {
                                let total_chk = s.sync.checks;
                                let total_tr = s.sync.transfers;
                                log_compare_progress_locked(
                                    &mut s,
                                    &fm.local_path,
                                    &chk_list,
                                    &tr_list,
                                    total_chk,
                                    total_tr,
                                );
                            }
                            s.sync.transferring = tr_list;
                            s.sync.checking = chk_list;
                        }
                        thread::sleep(Duration::from_millis(800));
                    }

                    tail_json_log(&state, &log_file, log_offset, &fm.local_path);
                    let stderr_text = stderr_tail.join().unwrap_or_default();
                    let (stop_req, shut, sign_in, last_error) = {
                        let mut s = state.lock().unwrap();
                        s.active_rclone_pid = None;
                        folder_bytes = folder_bytes.max(s.log_folder_bytes);
                        folder_total_bytes = folder_total_bytes.max(s.log_folder_total_bytes);
                        folder_transfers = folder_transfers.max(s.log_folder_transfers);
                        folder_total_transfers = folder_total_transfers.max(s.log_folder_total_transfers);
                        folder_checks = folder_checks.max(s.log_folder_checks);
                        folder_total_checks = folder_total_checks.max(s.log_folder_total_checks);
                        folder_errors = folder_errors.max(s.log_folder_errors);

                        s.sync.bytes = base_bytes + s.side_done_bytes + folder_bytes;
                        s.sync.total_bytes = base_total_bytes + s.side_done_total_bytes + folder_total_bytes;
                            (s.sync.folder_bytes, s.sync.folder_total_bytes) = (folder_bytes, folder_total_bytes);
                        s.sync.transfers = base_transfers + s.side_done_transfers + folder_transfers;
                        s.sync.total_transfers = base_total_transfers + s.side_done_total_transfers + folder_total_transfers;
                        s.sync.checks = base_checks + s.side_done_checks + folder_checks;
                        s.sync.total_checks = base_total_checks + s.side_done_total_checks + folder_total_checks;
                        s.sync.skipped = s.sync.checks;
                        s.sync.errors = s.side_done_errors + folder_errors;
                        if s.log_folder_elapsed > s.sync.elapsed_time {
                            s.sync.elapsed_time = s.log_folder_elapsed;
                        }
                        if s.log_folder_speed > 0.0 && s.sync.average_speed <= 0.0 {
                            s.sync.average_speed = s.log_folder_speed;
                        }
                        (
                            s.stop_requested,
                            s.shutting_down,
                            s.fatal_copy_fault,
                            s.last_rclone_error.clone(),
                        )
                    };

                    if exit_code == 0 && !stop_req && !shut {
                        folder_done = true;
                        mark_folder_done(&state, &folder_key, idx, enabled_folders.len(), fm);
                        state.lock().unwrap().add_log(
                            "info",
                            format!("Finished folder {}. Later resumes skip it.", fm.local_path),
                        );
                    } else if !stop_req && !shut {
                        let moved = folder_checks + folder_transfers > 0;
                        let fault = classify_fault(&stderr_text, &last_error, sign_in, moved);
                        let mut s = state.lock().unwrap();
                        let detail = match &fault {
                            Fault::SignIn => "Google sign-in expired".to_string(),
                            Fault::Setup(m) | Fault::Other(m) => m.clone(),
                            Fault::Network => "the connection dropped".into(),
                            Fault::Files => "some files did not upload".into(),
                        };
                        s.add_log(
                            "error",
                            format!("Folder {} stopped (rclone exit code {exit_code}, attempt {attempt}): {detail}", fm.local_path),
                        );
                        let stop_with = match fault {
                            Fault::SignIn => Some("Paused because Google sign-in needs to be refreshed. Re-authorize in Accounts, then press Resume.".to_string()),
                            Fault::Setup(m) => Some(m),
                            Fault::Network => {
                                // Outages are not failures: keep waiting without using up attempts.
                                attempt -= 1;
                                network_waits += 1;
                                None
                            }
                            Fault::Files => {
                                if attempt >= 3 {
                                    problem_folders += 1;
                                    s.add_log("notice", format!("Moving on from {}. The files that failed are listed on the dashboard.", fm.local_path));
                                    moved_on = true;
                                }
                                None
                            }
                            Fault::Other(m) if attempt >= 6 => Some(format!("Paused at {}: {m}", fm.local_path)),
                            Fault::Other(_) => None,
                        };
                        if let Some(msg) = stop_with {
                            s.halt_for_error = true;
                            s.pause_reason = "error".into();
                            s.stop_requested = true;
                            s.user_hold = true;
                            s.watch_restart = false;
                            s.add_log("notice", msg.clone());
                            s.pause_message = msg;
                        }
                    }
                }
                Err(e) => {
                    let mut s = state.lock().unwrap();
                    s.add_log("error", format!("Failed to start rclone: {e}"));
                    s.halt_for_error = true;
                    s.stop_requested = true;
                    s.user_hold = true;
                    s.pause_message = format!("rclone.exe could not be started: {e}");
                    break;
                }
            }

            base_bytes += folder_bytes;
            base_total_bytes += folder_total_bytes;
            base_transfers += folder_transfers;
            base_total_transfers += folder_total_transfers;
            // A repeated attempt re-checks the same files, so only the last one counts.
            if folder_done || moved_on {
                base_checks += folder_checks;
                base_total_checks += folder_total_checks;
            }
            if moved_on {
                break;
            }

            let stop_or_shut = {
                let s = state.lock().unwrap();
                s.stop_requested || s.shutting_down
            };
            if !folder_done && !stop_or_shut {
                let wait_sec = if network_waits > 0 {
                    (10 * network_waits).min(60)
                } else {
                    (5 * attempt).min(30)
                };
                state.lock().unwrap().add_log(
                    "notice",
                    format!(
                        "Retrying {} in {wait_sec}s. Files already copied stay skipped.",
                        fm.local_path
                    ),
                );
                for _ in 0..wait_sec {
                    let s = state.lock().unwrap();
                    if s.stop_requested || s.shutting_down {
                        break;
                    }
                    drop(s);
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }
        if !folder_done && !moved_on {
            reached_end = false;
            break;
        }
    }

    // Finalize sync status
    let restart_later = {
        let mut s = state.lock().unwrap();
        s.sync.running = false;
        s.sync.transferring.clear();
        s.sync.checking.clear();
        s.sync.uploading_now = 0;
        s.sync.speed = 0.0;
        s.sync.current_speed = 0.0;
        s.sync.eta = None;
        s.sync.skipped = s.sync.checks;
        s.sync.summary_ready = true;
        s.sync.summary_uploaded = s.sync.transfers;
        s.sync.summary_skipped = s.sync.checks;
        s.sync.summary_errors = s.sync.errors;
        s.sync.summary_bytes = s.sync.bytes;
        s.sync.summary_skipped_bytes = s.sync.skipped_bytes;
        s.sync.summary_text = format!(
            "Uploaded {}, skipped {} (already on Drive), errors {}, bytes sent {}.",
            s.sync.transfers,
            s.sync.checks,
            s.sync.errors,
            format_bytes_short(s.sync.bytes as f64)
        );

        // Judge the run by what this loop did. The saved `done` list can lose a folder
        // while the run is still going, because the watcher clears one when a file in it changes.
        let all_done = !dry_run && reached_end && !s.stop_requested && !s.shutting_down && !s.halt_for_error;
        if !all_done {
            // Left alone, it could mark a folder finished in the next run's checkpoint.
            if let Some(pid) = s.side_rclone_pid.take() {
                kill_pid(pid);
            }
        }

        if dry_run {
            s.sync.last_completed = !s.stop_requested && !s.shutting_down;
            s.sync.last_status = if s.sync.last_completed {
                format!("Dry run finished. {}", s.sync.summary_text)
            } else {
                format!("Dry run paused. {}", s.sync.summary_text)
            };
        } else if s.stop_requested || s.shutting_down || !all_done {
            s.sync.last_completed = false;
            let why = if s.halt_for_error {
                "error"
            } else if s.shutting_down {
                "shutdown"
            } else if s.user_hold {
                "user"
            } else if s.pause_reason == "network" {
                "network"
            } else {
                "interrupted"
            };
            let place = if !s.sync.current_local.is_empty() {
                s.sync.current_local.clone()
            } else if !enabled_folders.is_empty() {
                let at = s.active_folder_index.min(enabled_folders.len() - 1);
                enabled_folders[at].local_path.clone()
            } else {
                String::new()
            };
            s.sync.last_status = if !s.pause_message.is_empty() {
                s.pause_message.clone()
            } else if why == "user" || why == "error" {
                format!(
                    "Paused at {place}. It stays paused until you press Resume. Finished folders are not copied again. {}",
                    s.sync.summary_text
                )
            } else {
                format!(
                    "Paused at {place}. Resume continues here. Finished folders are not copied again. {}",
                    s.sync.summary_text
                )
            };
            if track_checkpoint {
                mark_paused_locked(&mut s, why, &place);
            }
        } else {
            s.sync.last_completed = true;
            // Earlier attempts' errors are settled by now: what is left is the failed files.
            s.sync.errors = s.checkpoint.failed_files.len().max(problem_folders) as i64;
            s.sync.summary_errors = s.sync.errors;
            s.sync.summary_text = format!(
                "Uploaded {}, already on Drive {}, sent {}.",
                s.sync.transfers,
                s.sync.checks,
                format_bytes_short(s.sync.bytes as f64)
            );
            s.sync.last_status = if s.sync.errors > 0 {
                format!("Finished, but some files did not upload. {}", s.sync.summary_text)
            } else {
                format!("Completed. {}", s.sync.summary_text)
            };
            if track_checkpoint {
                mark_complete_locked(&mut s);
            }
        }

        s.sync.summary_stopped = !s.sync.last_completed;
        s.save_last_summary();
        if track_checkpoint && !dry_run {
            let kind = if s.sync.last_completed { "completed" } else { "paused" };
            let text = s.sync.last_status.clone();
            let resumed = s.sync.resumed_run;
            s.push_history(kind, &text, resumed);
        }
        let status_msg = s.sync.last_status.clone();
        s.add_log("info", status_msg);

        let restart = s.watch_restart
            && s.sync.last_completed
            && !s.stop_requested
            && !s.user_hold
            && !s.shutting_down
            && !dry_run
            && s.config.watch_folders;
        s.watch_restart = false;

        if s.config.notify_on_complete {
            if s.sync.last_completed {
                let sum = s.sync.summary_text.clone();
                s.push_toast("Copy finished", sum, ToastKind::Ok);
            } else if !restart {
                let (detail, kind) = if s.pause_message.is_empty() {
                    ("Stays paused until you press Resume.".to_string(), ToastKind::Info)
                } else {
                    (s.pause_message.clone(), ToastKind::Bad)
                };
                s.push_toast("Copy paused", detail, kind);
            }
        }
        restart
    };

    refresh_accounts_and_quota(state.clone());

    if restart_later {
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            let blocked = {
                let s = state.lock().unwrap();
                s.shutting_down || s.stop_requested || s.auto_start_blocked()
            };
            if !blocked {
                start_sync(state, false, false, false);
            }
        });
    }
}

fn wait_until_online(state: &AppHandle, place: &str, index: usize, total: usize) -> bool {
    loop {
        let (stop, shut, pause_metered) = {
            let s = state.lock().unwrap();
            (s.stop_requested, s.shutting_down, s.config.pause_on_metered)
        };
        if stop || shut {
            return false;
        }
        let online = is_network_online();
        let metered = online && pause_metered && is_metered_connection();
        if online && !metered {
            let mut s = state.lock().unwrap();
            s.sync.waiting_network = false;
            s.network_announced = false;
            s.network_online = true;
            s.network_metered = false;
            return true;
        }

        {
            let mut s = state.lock().unwrap();
            s.network_online = online;
            s.network_metered = metered;
            if !s.network_announced {
                s.network_announced = true;
                let why = if metered {
                    "This network is metered. The copy stays paused until an unmetered connection is available.".into()
                } else {
                    format!("Network is down. The copy stays on {place} and continues when the connection returns.")
                };
                s.add_log("notice", why);
                if s.config.notify_on_complete {
                    s.push_toast(
                        if metered { "Metered network" } else { "Network offline" },
                        format!("Copy will continue at {place}"),
                        ToastKind::Info,
                    );
                }
            }
            s.sync.waiting_network = true;
            s.sync.last_status = if metered {
                format!("Paused because this connection is metered. Will continue at {place}.")
            } else {
                format!(
                    "Waiting for network. Will continue at {place} (folder {} of {total}).",
                    index + 1
                )
            };
            if s.track_checkpoint {
                s.pause_reason = if metered { "metered" } else { "network" }.into();
                let rem = s.sync.current_remote.clone();
                remember_progress_locked(&mut s, index, total, place, &rem);
                s.checkpoint.phase = "interrupted".into();
                s.checkpoint.reason = s.pause_reason.clone();
                s.checkpoint.resumable = true;
                s.checkpoint.status_text = s.sync.last_status.clone();
                s.save_checkpoint();
            }
        }
        thread::sleep(Duration::from_secs(3));
    }
}

fn remember_progress_locked(
    s: &mut crate::state::SharedState,
    index: usize,
    total: usize,
    local: &str,
    remote: &str,
) {
    s.checkpoint.folder_index = index;
    s.checkpoint.folder_total = total;
    s.checkpoint.current_local = local.to_string();
    s.checkpoint.current_remote = remote.to_string();
    s.checkpoint.bytes = s.sync.bytes;
    s.checkpoint.transfers = s.sync.transfers;
    s.checkpoint.checks = s.sync.checks;
    s.checkpoint.errors = s.sync.errors;
    s.checkpoint.skipped_bytes = s.sync.skipped_bytes;
    s.checkpoint.skipped_listed = s.sync.skipped_listed;
    s.checkpoint.skipped_files = s.sync.skipped_files.clone();
    if s.checkpoint.phase != "interrupted" {
        s.checkpoint.phase = "running".into();
    }
    s.checkpoint.resumable = true;
    s.save_checkpoint();
}

fn mark_folder_done(
    state: &AppHandle,
    key: &str,
    index: usize,
    total: usize,
    fm: &FolderMapping,
) {
    let mut s = state.lock().unwrap();
    if !s.track_checkpoint {
        return;
    }
    if !s.checkpoint.done_contains(key) {
        s.checkpoint.done.push(key.to_string());
    }
    // rclone only reports success once every file arrived, so earlier failures are settled.
    let prefix = format!("{}|", fm.local_path).to_ascii_lowercase();
    let (settled, open): (Vec<_>, Vec<_>) = std::mem::take(&mut s.checkpoint.failed_files)
        .into_iter()
        .partition(|f| f.to_ascii_lowercase().starts_with(&prefix));
    s.checkpoint.failed_files = open;
    let settled: HashSet<String> = settled
        .iter()
        .filter_map(|f| f.get(prefix.len()..).map(str::to_ascii_lowercase))
        .collect();
    s.sync.failed_files.retain(|f| !settled.contains(&f.to_ascii_lowercase()));
    remember_progress_locked(&mut s, index, total, &fm.local_path, &fm.remote_path);
    s.checkpoint.phase = "running".into();
    s.save_checkpoint();
}

fn mark_paused_locked(s: &mut crate::state::SharedState, reason: &str, place: &str) {
    s.checkpoint.resumable = true;
    s.checkpoint.phase = if reason == "shutdown" {
        "interrupted"
    } else {
        "paused"
    }
    .into();
    s.checkpoint.reason = reason.to_string();
    let hold = reason == "user" || reason == "error";
    s.checkpoint.user_hold = hold;
    if hold {
        s.user_hold = true;
    }
    s.checkpoint.folder_index = s.active_folder_index;
    if !place.is_empty() {
        s.checkpoint.current_local = place.to_string();
    }
    if !s.sync.current_remote.is_empty() {
        s.checkpoint.current_remote = s.sync.current_remote.clone();
    }
    s.checkpoint.status_text = s.sync.last_status.clone();
    s.checkpoint.bytes = s.sync.bytes;
    s.checkpoint.transfers = s.sync.transfers;
    s.checkpoint.checks = s.sync.checks;
    s.checkpoint.errors = s.sync.errors;
    s.checkpoint.skipped_bytes = s.sync.skipped_bytes;
    s.checkpoint.skipped_listed = s.sync.skipped_listed;
    s.checkpoint.skipped_files = s.sync.skipped_files.clone();
    s.checkpoint.uploaded_listed = s.sync.uploaded_listed;
    s.checkpoint.uploaded_files = s.sync.uploaded_files.clone();
    s.save_checkpoint();
}

fn mark_complete_locked(s: &mut crate::state::SharedState) {
    s.checkpoint.resumable = false;
    s.checkpoint.phase = "complete".into();
    s.checkpoint.reason.clear();
    s.checkpoint.user_hold = false;
    s.user_hold = false;
    s.checkpoint.status_text = s.sync.last_status.clone();
    s.checkpoint.bytes = s.sync.bytes;
    s.checkpoint.transfers = s.sync.transfers;
    s.checkpoint.checks = s.sync.checks;
    s.checkpoint.errors = s.sync.errors;
    s.save_checkpoint();
}

// --- Pipeline next folder & Archive Zip ---

fn maybe_start_next_folder(
    state: &AppHandle,
    cfg: &AppConfig,
    rclone_path: &str,
    base_dir: &Path,
    logs_dir: &Path,
    exclude_path: &Path,
    folders: &[FolderMapping],
    index: usize,
    chunk_mb: i32,
    dry_run: bool,
) {
    if !cfg.pipeline_folders || dry_run {
        return;
    }
    let next = index + 1;
    if next >= folders.len() {
        return;
    }
    let fm = folders[next].clone();
    if fm.archive_upload {
        return;
    }
    let key = fm.key();
    {
        let s = state.lock().unwrap();
        if s.checkpoint.done_contains(&key) {
            return;
        }
        if let Some(pid) = s.side_rclone_pid {
            if crate::win::is_pid_alive(pid) {
                return;
            }
        }
    }

    let side_transfers = cfg.transfers.clamp(1, 4);
    let side_chunk = affordable_chunk_mb(side_transfers, chunk_mb);
    let target = format!("{}:{}", cfg.remote, fm.remote_path.trim_matches('/'));
    let log_file = logs_dir.join("sync_side.jsonl");
    let _ = fs::remove_file(&log_file);
    let args = build_copy_args(
        cfg,
        exclude_path,
        &fm.local_path,
        &target,
        side_transfers,
        cfg.checkers.min(8),
        side_chunk,
        &log_file,
        false,
        None,
    );

    {
        let mut s = state.lock().unwrap();
        s.side_folder_key = key.clone();
        s.add_log(
            "info",
            format!("Preparing the next folder while this one uploads: {}", fm.local_path),
        );
    }

    let st = state.clone();
    let rclone = rclone_path.to_string();
    let base = base_dir.to_path_buf();
    thread::spawn(move || {
        match spawn_no_window(&rclone, &args, Some(&base)) {
            Ok(mut child) => {
                {
                    st.lock().unwrap().side_rclone_pid = Some(child.id());
                }
                let _ = drain_pipes(&mut child);
                let exit = child.wait().map(|x| x.code().unwrap_or(-1)).unwrap_or(-1);
                let stop_req = {
                    let mut s = st.lock().unwrap();
                    s.side_rclone_pid = None;
                    s.stop_requested
                };
                if exit == 0 && !stop_req {
                    consume_side_folder_log(&st, &log_file, &fm.local_path);
                    let mut s = st.lock().unwrap();
                    if s.track_checkpoint && !s.checkpoint.done_contains(&key) {
                        s.checkpoint.done.push(key);
                        s.save_checkpoint();
                    }
                    s.add_log(
                        "info",
                        format!("Finished the overlapping folder {}.", fm.local_path),
                    );
                }
            }
            Err(e) => {
                st.lock()
                    .unwrap()
                    .add_log("notice", format!("Could not overlap the next folder. {e}"));
            }
        }
    });
}

fn wait_for_side_folder(state: &AppHandle, key: &str) {
    loop {
        let (same, pid, stop) = {
            let s = state.lock().unwrap();
            (
                s.side_folder_key.eq_ignore_ascii_case(key),
                s.side_rclone_pid,
                s.stop_requested || s.shutting_down,
            )
        };
        if !same || stop {
            return;
        }
        match pid {
            Some(p) if crate::win::is_pid_alive(p) => thread::sleep(Duration::from_millis(500)),
            _ => return,
        }
    }
}

fn upload_folder_as_archive(
    state: &AppHandle,
    cfg: &AppConfig,
    rclone_path: &str,
    base_dir: &Path,
    exclude_path: &Path,
    staging_dir: &Path,
    log_file: &Path,
    fm: &FolderMapping,
    index: usize,
    total: usize,
) -> bool {
    let local = Path::new(&fm.local_path);
    if !local.is_dir() {
        return false;
    }
    let _ = fs::create_dir_all(staging_dir);
    let leaf = local
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("folder")
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    let zip_path = staging_dir.join(format!("{leaf}.zip"));
    let _ = fs::remove_file(&zip_path);
    let patterns = load_exclude_patterns(exclude_path);

    let Ok(zf) = File::create(&zip_path) else {
        return false;
    };
    let mut writer = zip::ZipWriter::new(zf);
    let mut added = 0usize;
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    let stopped = || {
        let s = state.lock().unwrap();
        s.stop_requested || s.shutting_down
    };
    if let Err(e) = add_zip_tree(&mut writer, local, "", &patterns, &mut added, opts, &stopped) {
        drop(writer);
        let _ = fs::remove_file(&zip_path);
        if !stopped() {
            state
                .lock()
                .unwrap()
                .add_log("error", format!("Could not pack {}: {e}", fm.local_path));
        }
        return false;
    }
    if writer.finish().is_err() {
        return false;
    }
    if added == 0 {
        let _ = fs::remove_file(&zip_path);
        state
            .lock()
            .unwrap()
            .add_log("notice", format!("Nothing to archive in {}.", fm.local_path));
        return false;
    }

    {
        state.lock().unwrap().add_log(
            "info",
            format!(
                "Packed {added} files from {} (folder {} of {total}) into one archive.",
                fm.local_path,
                index + 1
            ),
        );
    }

    let dest = format!(
        "{}:{}/{leaf}.zip",
        cfg.remote,
        fm.remote_path.trim_matches('/')
    );
    let mut args = vec![
        "copyto".into(),
        zip_path.to_string_lossy().into_owned(),
        dest,
    ];
    let rc_port = free_rc_port();
    args.extend(rc_args(rc_port));
    let cmp = compare_arg(&cfg.compare_mode);
    if !cmp.is_empty() {
        args.push(cmp.into());
    }
    args.push("--bwlimit".into());
    args.push(cfg.bwlimit_arg());
    args.extend([
        "--buffer-size".into(),
        "16M".into(),
        "--max-buffer-memory".into(),
        "2G".into(),
        "--transfers".into(),
        "1".into(),
        "--drive-chunk-size".into(),
        "256M".into(),
        "--retries".into(),
        "12".into(),
        "--use-json-log".into(),
        "--stats".into(),
        "2s".into(),
        "--log-level".into(),
        "INFO".into(),
        "--log-file".into(),
        log_file.to_string_lossy().into_owned(),
    ]);

    match spawn_no_window(rclone_path, &args, Some(base_dir)) {
        Ok(mut child) => {
            {
                let mut s = state.lock().unwrap();
                s.active_rclone_pid = Some(child.id());
                s.rc_port = rc_port;
                s.sync.current_local = fm.local_path.clone();
                s.sync.current_remote = fm.remote_path.clone();
                s.sync.folder_index = index;
            }
            let _ = drain_pipes(&mut child);
            let code = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st.code().unwrap_or(-1),
                    Err(_) => break -1,
                    Ok(None) => {}
                }
                if let Some(stats) = query_rc_stats(rc_port) {
                    let list = parse_transferring(&stats);
                    let mut s = state.lock().unwrap();
                    s.sync.uploading_now = list.len();
                    s.sync.current_speed = list.iter().map(|t| t.speed.max(0.0)).sum();
                    s.sync.folder_bytes = list.iter().map(|t| t.bytes).sum();
                    s.sync.folder_total_bytes = list.iter().map(|t| t.size).sum();
                    s.sync.transferring = list;
                }
                thread::sleep(Duration::from_millis(800));
            };
            let stop = {
                let mut s = state.lock().unwrap();
                s.active_rclone_pid = None;
                s.stop_requested
            };
            if code == 0 && !stop {
                let _ = fs::remove_file(&zip_path);
                true
            } else {
                state.lock().unwrap().add_log(
                    "error",
                    format!("Archive upload stopped with exit code {code}."),
                );
                false
            }
        }
        Err(e) => {
            state
                .lock()
                .unwrap()
                .add_log("error", format!("Could not archive {}: {e}", fm.local_path));
            false
        }
    }
}

fn add_zip_tree(
    writer: &mut zip::ZipWriter<File>,
    dir: &Path,
    rel: &str,
    patterns: &[String],
    added: &mut usize,
    opts: SimpleFileOptions,
    stopped: &dyn Fn() -> bool,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if stopped() {
            return Err(std::io::Error::other("stopped"));
        }
        // Links are skipped, as rclone does: a junction can point back at its own parent.
        if entry.file_type()?.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if path.is_dir() && is_excluded_rel(&format!("{child}/"), patterns) || is_excluded_rel(&child, patterns) {
            continue;
        }
        if path.is_dir() {
            add_zip_tree(writer, &path, &child, patterns, added, opts, stopped)?;
        } else if path.is_file() {
            writer.start_file(child.replace('\\', "/"), opts)?;
            let mut f = File::open(&path)?;
            std::io::copy(&mut f, writer)?;
            *added += 1;
        }
    }
    Ok(())
}

// --- Log & RC Stats Parsers ---

/// How fast a file goes now. rclone's "speed" is the mean since the file began.
pub fn current_speed_of(item: &serde_json::Value) -> f64 {
    ["speedAvg", "speed"].iter().find_map(|k| item.get(*k)?.as_f64()).unwrap_or(0.0)
}

fn parse_transferring(stats: &serde_json::Value) -> Vec<TransferItem> {
    let mut out = Vec::new();
    let Some(arr) = stats.get("transferring").and_then(|v| v.as_array()) else {
        return out;
    };
    for item in arr {
        out.push(TransferItem {
            name: item.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            size: item.get("size").and_then(|v| v.as_i64()).unwrap_or(0),
            bytes: item.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0),
            percentage: item.get("percentage").and_then(|v| v.as_f64()).unwrap_or(0.0),
            speed: current_speed_of(item),
        });
    }
    out
}

fn parse_checking(stats: &serde_json::Value) -> Vec<String> {
    stats
        .get("checking")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// One parsed rclone log line. Lines are parsed, and files measured, before the state
/// lock is taken: a big folder logs thousands of them and the window waits on that lock.
struct LogLine {
    raw: String,
    json: Option<serde_json::Value>,
    skipped_size: i64,
}

fn read_log_line(raw: &str, folder: &str) -> Option<LogLine> {
    let raw = raw.trim();
    // Most lines are debug chatter, five or more for each file. Parsing them all cost more
    // processor time than the rest of the app.
    if raw.is_empty() || (raw.contains("\"level\":\"debug\"") && !raw.contains("nchanged skipping")) {
        return None;
    }
    let json = serde_json::from_str::<serde_json::Value>(raw).ok();
    let mut skipped_size = 0;
    if let Some(m) = &json {
        let text = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("");
        if text("level") == "debug" {
            if !text("msg").to_ascii_lowercase().contains("unchanged skipping") {
                return None;
            }
            let full = Path::new(folder).join(text("object").replace('/', "\\"));
            skipped_size = fs::metadata(full).map(|f| f.len() as i64).unwrap_or(0);
        }
    }
    Some(LogLine { raw: raw.to_string(), json, skipped_size })
}

fn tail_json_log(state: &AppHandle, path: &Path, mut offset: u64, folder_label: &str) -> u64 {
    let Ok(mut f) = File::open(path) else {
        return offset;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < offset {
        return len;
    }
    let mut buf = vec![0u8; 1024 * 1024];
    while offset < len {
        if f.seek(SeekFrom::Start(offset)).is_err() {
            break;
        }
        let Ok(n) = f.read(&mut buf) else { break };
        let Some(last_nl) = buf[..n].iter().rposition(|&b| b == b'\n') else {
            break;
        };
        let lines: Vec<LogLine> = String::from_utf8_lossy(&buf[..=last_nl])
            .lines()
            .filter_map(|l| read_log_line(l, folder_label))
            .collect();
        let mut s = state.lock().unwrap();
        for line in &lines {
            parse_and_append_rclone_log(&mut s, line, folder_label);
        }
        offset += last_nl as u64 + 1;
    }
    offset
}

fn consume_side_folder_log(state: &AppHandle, path: &Path, folder_label: &str) {
    let Ok(f) = File::open(path) else {
        return;
    };
    let lines: Vec<LogLine> = BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| read_log_line(&l, folder_label))
        .collect();
    let (mut bytes, mut total_bytes, mut transfers, mut total_transfers, mut checks, mut total_checks, mut errors) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
    let mut s = state.lock().unwrap();
    for line in &lines {
        let Some(m) = &line.json else {
            continue;
        };
        if let Some(st) = m.get("stats") {
            bytes = bytes.max(st.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0));
            total_bytes = total_bytes.max(st.get("totalBytes").and_then(|v| v.as_i64()).unwrap_or(0));
            transfers = transfers.max(st.get("transfers").and_then(|v| v.as_i64()).unwrap_or(0));
            total_transfers = total_transfers.max(st.get("totalTransfers").and_then(|v| v.as_i64()).unwrap_or(0));
            checks = checks.max(st.get("checks").and_then(|v| v.as_i64()).unwrap_or(0));
            total_checks = total_checks.max(st.get("totalChecks").and_then(|v| v.as_i64()).unwrap_or(0));
            errors = errors.max(st.get("errors").and_then(|v| v.as_i64()).unwrap_or(0));
        }
        let lvl = m.get("level").and_then(|v| v.as_str()).unwrap_or("info").to_ascii_lowercase();
        let msg = m.get("msg").and_then(|v| v.as_str()).unwrap_or("").trim();
        let obj = m.get("object").and_then(|v| v.as_str()).unwrap_or("").trim();
        let sz = m.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
        if lvl == "debug" {
            if msg.to_ascii_lowercase().contains("unchanged skipping") {
                record_skip(&mut s, if obj.is_empty() { msg } else { obj }, line.skipped_size);
            }
        } else if lvl == "notice" && msg.to_ascii_lowercase().contains("skipped copy as --dry-run is set") {
            record_upload(&mut s, obj, "Pending", sz, folder_label);
        } else if msg.to_ascii_lowercase().starts_with("copied") || msg.to_ascii_lowercase().contains("copied (") {
            let replaced = msg.to_ascii_lowercase().contains("replaced");
            let tag = if replaced { "Updated" } else { "New" };
            let reason = if replaced { "changed — uploading update" } else { "new file — uploading" };
            record_upload(&mut s, obj, tag, sz, folder_label);
            let txt = if obj.is_empty() {
                format!("Uploading ({reason})")
            } else {
                format!("Uploading ({reason}): {obj}")
            };
            s.add_log("upload", txt);
        }
    }
    s.side_done_bytes += bytes;
    s.side_done_total_bytes += total_bytes;
    s.side_done_transfers += transfers;
    s.side_done_total_transfers += total_transfers;
    s.side_done_checks += checks;
    s.side_done_total_checks += total_checks;
    s.side_done_errors += errors;
    s.sync.bytes += bytes;
    s.sync.total_bytes += total_bytes;
    s.sync.transfers += transfers;
    s.sync.total_transfers += total_transfers;
    s.sync.checks += checks;
    s.sync.total_checks += total_checks;
    s.sync.skipped = s.sync.checks;
    s.sync.errors += errors;
}

fn parse_and_append_rclone_log(s: &mut crate::state::SharedState, line: &LogLine, folder_label: &str) {
    let Some(m) = &line.json else {
        s.add_log("info", line.raw.clone());
        return;
    };
    if let Some(st) = m.get("stats") {
        s.log_folder_bytes = s.log_folder_bytes.max(st.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_total_bytes = s.log_folder_total_bytes.max(st.get("totalBytes").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_transfers = s.log_folder_transfers.max(st.get("transfers").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_total_transfers = s.log_folder_total_transfers.max(st.get("totalTransfers").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_checks = s.log_folder_checks.max(st.get("checks").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_total_checks = s.log_folder_total_checks.max(st.get("totalChecks").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_errors = s.log_folder_errors.max(st.get("errors").and_then(|v| v.as_i64()).unwrap_or(0));
        s.log_folder_speed = s.log_folder_speed.max(st.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0));
        s.log_folder_elapsed = s.log_folder_elapsed.max(st.get("elapsedTime").and_then(|v| v.as_f64()).unwrap_or(0.0));
    }
    let lvl = m.get("level").and_then(|v| v.as_str()).unwrap_or("info").to_ascii_lowercase();
    let msg = m.get("msg").and_then(|v| v.as_str()).unwrap_or("").trim();
    let obj = m.get("object").and_then(|v| v.as_str()).unwrap_or("").trim();
    let sz = m.get("size").and_then(|v| v.as_i64()).unwrap_or(0);

    if lvl == "debug" {
        if msg.to_ascii_lowercase().contains("unchanged skipping") {
            record_skip(s, if obj.is_empty() { msg } else { obj }, line.skipped_size);
        }
        return;
    }
    let msg_low = msg.to_ascii_lowercase();
    if msg_low.contains("transferred:") {
        return;
    }
    if msg_low.contains("elapsed time:") && msg_low.contains("checks:") {
        return;
    }
    if lvl == "notice" && msg_low.contains("skipped copy as --dry-run is set") {
        record_upload(s, obj, "Pending", sz, folder_label);
        let dry_txt = if obj.is_empty() {
            msg.to_string()
        } else {
            format!("Would upload: {obj}")
        };
        s.add_log("notice", shorten_user_log(&dry_txt));
        return;
    }
    if msg_low.starts_with("copied") || msg_low.contains("copied (") {
        let replaced = msg_low.contains("replaced");
        let is_new = msg_low.contains("new");
        let tag = if replaced { "Updated" } else { "New" };
        record_upload(s, obj, tag, sz, folder_label);
        let reason = if replaced {
            "changed — uploading update"
        } else if is_new {
            "new file — uploading"
        } else {
            "changed or new"
        };
        let txt = if obj.is_empty() {
            format!("Uploading ({reason})")
        } else {
            format!("Uploading ({reason}): {obj}")
        };
        let clean = shorten_user_log(&txt);
        if !clean.is_empty() {
            s.add_log("upload", clean);
        }
        return;
    }

    let out_level = if lvl == "error" || lvl == "critical" {
        "error"
    } else if lvl == "warning" || lvl == "notice" {
        "notice"
    } else {
        "info"
    };

    if out_level == "error" {
        s.last_rclone_error = msg.to_string();
    }
    if out_level == "error" && is_fatal_copy_fault(msg) {
        s.fatal_copy_fault = true;
        s.auth_error = format!(
            "Google ended the sign-in for {}. Press Sign in on the Account page, then Resume.",
            s.config.remote
        );
    }
    if out_level == "error"
        && !obj.is_empty()
        && !is_fatal_copy_fault(msg)
        && !msg_low.contains("failed to create file system")
    {
        record_failure(s, obj, folder_label);
    }

    let raw = if obj.is_empty() {
        msg.to_string()
    } else {
        format!("{obj}: {msg}")
    };
    let clean = shorten_user_log(&raw);
    if !clean.is_empty() {
        s.add_log(out_level, clean);
    }
}

pub fn find_ascii_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return Some(0);
    }
    if h.len() < n.len() {
        return None;
    }
    for i in 0..=(h.len() - n.len()) {
        if h[i..i + n.len()].eq_ignore_ascii_case(n) && haystack.is_char_boundary(i) {
            return Some(i);
        }
    }
    None
}

pub fn shorten_user_log(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    if is_fatal_copy_fault(text) {
        return "Google sign-in expired. Open Accounts and press Re-authorize, then Resume.".into();
    }
    let low = text.to_ascii_lowercase();
    let file = if let Some(idx) = find_ascii_ci(text, ": failed to copy:") {
        &text[..idx]
    } else {
        text
    };
    if low.contains("failed to create file system") || low.contains("couldn't find root directory id") {
        return "Drive could not open the remote folder. Check Accounts, then Resume.".into();
    }
    let net = low.contains("closed network connection")
        || low.contains("forcibly closed")
        || low.contains("wsasend")
        || low.contains("connection reset")
        || low.contains("broken pipe")
        || low.contains("i/o timeout")
        || low.contains("handshake timeout");
    if net {
        return format!("{file} — network dropped. This file will be tried again.");
    }
    if low.contains(": failed to copy:") && low.contains("https://www.googleapis.com") {
        return format!("{file} — upload failed and will be tried again.");
    }
    text.to_string()
}

fn log_compare_progress_locked(
    s: &mut crate::state::SharedState,
    folder: &str,
    checking: &[String],
    transferring: &[TransferItem],
    checks: i64,
    transfers: i64,
) {
    if checks == s.last_progress_log_checks
        && transfers == s.last_progress_log_transfers
        && checking.is_empty()
        && transferring.is_empty()
    {
        return;
    }
    s.last_progress_log_checks = checks;
    s.last_progress_log_transfers = transfers;
    let mut parts = Vec::new();
    for c in checking.iter().take(4) {
        if !c.is_empty() {
            parts.push(format!("checking {c}"));
        }
    }
    for t in transferring.iter().take(3) {
        if !t.name.is_empty() {
            parts.push(format!("uploading {}", t.name));
        }
    }
    let detail = if parts.is_empty() {
        String::new()
    } else {
        format!(" Now: {}.", parts.join("; "))
    };
    s.add_log(
        "info",
        format!("Comparing {folder} — already on Drive {checks}, uploaded {transfers}.{detail}"),
    );
}

fn record_skip(s: &mut crate::state::SharedState, obj: &str, size: i64) {
    let mut name = obj.trim();
    if name.is_empty() {
        return;
    }
    if let Some(head) = name.get(..18) {
        if head.eq_ignore_ascii_case("Unchanged skipping") {
            name = name
                .get(18..)
                .unwrap_or("")
                .trim()
                .trim_start_matches(':')
                .trim();
        }
    }
    s.sync.skipped_listed += 1;
    s.sync.skipped_bytes += size;
    let label = if size > 0 {
        format!("{name}  [{}]", format_bytes_short(size as f64))
    } else {
        name.to_string()
    };
    s.sync.skipped_files.push(label);
    if s.sync.skipped_files.len() > SKIP_NAME_CAP {
        s.sync.skipped_files.remove(0);
    }
    let sample = s.sync.skipped_listed <= 8
        || s.last_skip_log_at
            .map(|t| t.elapsed() > Duration::from_secs(2))
            .unwrap_or(true);
    if sample {
        s.last_skip_log_at = Some(Instant::now());
        let lbl = compare_label(&s.config.compare_mode);
        s.add_log("skip", format!("Already on Drive ({lbl}): {name}"));
    }
}

/// Arguments for sending a short list of edited files. Contents are always compared: an
/// edit that keeps the size, or a restored date, must still replace the copy on Drive.
pub fn changed_files_args(cfg: &AppConfig, fm: &FolderMapping, list: &Path, files: usize) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "copy".into(),
        fm.local_path.clone(),
        format!("{}:{}", cfg.remote, fm.remote_path.trim_matches('/')),
        "--files-from-raw".into(),
        list.to_string_lossy().into_owned(),
        "--bwlimit".into(),
        cfg.bwlimit_arg(),
        "--drive-pacer-min-sleep".into(),
        format!("{}ms", cfg.pacer_min_sleep_ms),
    ];
    args.extend(
        "--checksum --transfers 8 --checkers 8 --retries 3 --retries-sleep 5s --low-level-retries 10 --contimeout 60s --use-json-log --log-level INFO --stats 0"
            .split(' ')
            .map(String::from),
    );
    if files <= 200 {
        args.push("--no-traverse".into());
    }
    if cfg.tps_limit > 0 {
        args.extend(["--tpslimit".into(), cfg.tps_limit.to_string()]);
    }
    args
}

/// Lists what such a copy sent, and settles earlier failures of the same files.
pub fn note_sent_files(s: &mut crate::state::SharedState, log: &str, local_root: &str) -> Vec<String> {
    let mut sent = Vec::new();
    for line in log.lines() {
        let Ok(m) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let text = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let (msg, obj) = (text("msg"), text("object"));
        if !msg.starts_with("Copied") || obj.is_empty() {
            continue;
        }
        let (tag, verb) = if msg.contains("replaced") { ("Updated", "Replaced on Drive") } else { ("New", "Added to Drive") };
        record_upload(s, obj, tag, m.get("size").and_then(|v| v.as_i64()).unwrap_or(0), local_root);
        s.add_log("upload", format!("{verb}: {obj}"));
        let entry = format!("{local_root}|{obj}");
        s.checkpoint.failed_files.retain(|f| !f.eq_ignore_ascii_case(&entry));
        s.sync.failed_files.retain(|f| !f.eq_ignore_ascii_case(obj));
        sent.push(format!("{verb}: {obj}"));
    }
    sent
}

fn record_upload(s: &mut crate::state::SharedState, obj: &str, tag: &str, json_size: i64, local_root: &str) {
    let name = obj.replace('\\', "/");
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let mut size = json_size;
    if size <= 0 && !local_root.is_empty() {
        let full = if Path::new(name).is_absolute() {
            PathBuf::from(name)
        } else {
            Path::new(local_root).join(name.replace('/', "\\"))
        };
        if let Ok(m) = fs::metadata(full) {
            size = m.len() as i64;
        }
    }
    let kind = if tag.is_empty() { "New" } else { tag };
    let label = if size > 0 {
        format!("{kind}: {name}  [{}]", format_bytes_short(size as f64))
    } else {
        format!("{kind}: {name}")
    };
    s.sync.uploaded_listed += 1;
    s.sync.uploaded_files.push(label);
    if s.sync.uploaded_files.len() > 300 {
        s.sync.uploaded_files.remove(0);
    }
}

fn record_failure(s: &mut crate::state::SharedState, obj: &str, local_root: &str) {
    let mut rel = obj.trim().to_string();
    if rel.is_empty() {
        return;
    }
    if Path::new(&rel).is_absolute() && !local_root.is_empty() {
        if let Some(stripped) = strip_one_root(&rel, local_root) {
            rel = stripped;
        }
    }
    rel = rel.replace('\\', "/");
    let entry = format!("{local_root}|{rel}");
    if !s
        .checkpoint
        .failed_files
        .iter()
        .any(|f| f.eq_ignore_ascii_case(&entry))
        && s.checkpoint.failed_files.len() < 200
    {
        s.checkpoint.failed_files.push(entry);
    }
    if s.sync.failed_files.len() < 200 {
        s.sync.failed_files.push(rel);
    }
}

// --- Retry / Re-upload Failed Files ---

pub fn start_reupload(state: AppHandle, requested: Option<Vec<String>>) -> Result<usize, String> {
    if let Some(ref req) = requested {
        if req.is_empty() {
            return Err("Select at least one failed file to re-upload.".into());
        }
    }
    let (jobs, stale_entries) = {
        let s = state.lock().unwrap();
        if s.retry.running {
            return Err("A re-upload is already running.".into());
        }
        resolve_reupload(&s, requested.clone())
    };
    let count: usize = jobs.values().map(Vec::len).sum();
    if count == 0 {
        if !stale_entries.is_empty() {
            let mut s = state.lock().unwrap();
            let maps = s.config.folders.clone();
            let stale_set: HashSet<String> = stale_entries
                .iter()
                .map(|x| normalize_rel(x, &maps).to_ascii_lowercase())
                .filter(|x| !x.is_empty())
                .collect();
            s.checkpoint.failed_files.retain(|e| {
                let rel = normalize_rel(e, &maps).to_ascii_lowercase();
                !stale_set.contains(&rel) && !stale_entries.iter().any(|x| x.eq_ignore_ascii_case(e))
            });
            s.sync.failed_files.retain(|e| {
                let rel = normalize_rel(e, &maps).to_ascii_lowercase();
                !stale_set.contains(&rel) && !stale_entries.iter().any(|x| x.eq_ignore_ascii_case(e))
            });
            if s.checkpoint.failed_files.is_empty() && s.sync.failed_files.is_empty() {
                s.sync.errors = 0;
            }
            s.save_checkpoint();
            s.push_toast(
                "Cleared missing temp files",
                "Removed files that no longer exist on this PC.",
                crate::state::ToastKind::Info,
            );
            return Ok(0);
        }
        return Err("None of those files are available yet (they may still be uploading).".into());
    }
    {
        let mut s = state.lock().unwrap();
        s.retry.total = count;
        s.retry.done = 0;
        s.retry.running = true;
        s.retry.status = format!("Re-uploading {count} file(s) into the same Drive folder.");
        let msg = s.retry.status.clone();
        s.add_log("info", msg);
    }
    thread::spawn(move || run_reupload(state, jobs));
    Ok(count)
}

fn resolve_reupload(
    s: &crate::state::SharedState,
    requested: Option<Vec<String>>,
) -> (HashMap<String, Vec<String>>, Vec<String>) {
    let mut jobs: HashMap<String, Vec<String>> = HashMap::new();
    let mut stale: Vec<String> = Vec::new();
    let mut busy = HashSet::new();
    for t in &s.sync.transferring {
        if !t.name.is_empty() {
            busy.insert(t.name.replace('\\', "/").to_ascii_lowercase());
            let rel = normalize_rel(&t.name, &s.config.folders);
            if !rel.is_empty() {
                busy.insert(rel.to_ascii_lowercase());
            }
        }
    }
    let raws = requested.unwrap_or_else(|| {
        let mut combined = s.checkpoint.failed_files.clone();
        for f in &s.sync.failed_files {
            if !combined.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                combined.push(f.clone());
            }
        }
        combined
    });
    let prefer = s.sync.current_local.as_str();
    let mut seen = HashSet::new();
    for raw in raws {
        if raw.trim().is_empty() {
            continue;
        }
        let (pinned, rel) = resolve_one_reupload(&raw, &s.config.folders);
        if rel.is_empty() {
            stale.push(raw);
            continue;
        }
        if busy.contains(&rel.to_ascii_lowercase()) {
            continue;
        }
        let dedup_key = format!("{}|{}", pinned.to_ascii_lowercase(), rel.to_ascii_lowercase());
        if !seen.insert(dedup_key) {
            continue;
        }
        let root = if !pinned.is_empty() && file_under_root(&pinned, &rel) {
            pinned
        } else {
            find_mapped_file(&rel, &s.config.folders, prefer)
        };
        if root.is_empty() {
            stale.push(raw);
            continue;
        }
        jobs.entry(root).or_default().push(rel);
    }
    (jobs, stale)
}

pub fn normalize_rel(raw: &str, maps: &[FolderMapping]) -> String {
    let mut rel = raw.trim().to_string();
    if let Some(cut) = rel.find(" — ") {
        if let Some(head) = rel.get(..cut) {
            rel = head.trim().to_string();
        }
    }
    if let Some(cut) = find_ascii_ci(&rel, ": failed to copy:") {
        if let Some(head) = rel.get(..cut) {
            rel = head.trim().to_string();
        }
    }
    if let Some(bar) = rel.rfind('|') {
        if let (Some(left), Some(right)) = (rel.get(..bar), rel.get(bar + 1..)) {
            let right = right.trim();
            if !right.is_empty() && (left.contains(':') || left.contains('\\') || left.contains('/')) {
                rel = right.to_string();
            }
        }
    }
    rel = rel.replace('\\', "/").trim().to_string();
    if rel.len() >= 2 && rel.as_bytes()[0].is_ascii_alphabetic() && rel.as_bytes()[1] == b':' {
        let win = rel.replace('/', "\\");
        let best = match_mapped_root(&win, maps);
        if best.is_empty() {
            return String::new();
        }
        rel = strip_one_root(&win, &best).unwrap_or_default();
    }
    rel = rel.trim_start_matches('/').to_string();
    if rel.is_empty() || rel.contains("..") || rel.contains(':') {
        return String::new();
    }
    rel
}

fn resolve_one_reupload(raw: &str, maps: &[FolderMapping]) -> (String, String) {
    let mut text = raw.trim().to_string();
    if let Some(cut) = text.find(" — ") {
        if let Some(head) = text.get(..cut) {
            text = head.trim().to_string();
        }
    }
    if let Some(cut) = find_ascii_ci(&text, ": failed to copy:") {
        if let Some(head) = text.get(..cut) {
            text = head.trim().to_string();
        }
    }
    if let Some(bar) = text.rfind('|') {
        if let (Some(left), Some(right_raw)) = (text.get(..bar), text.get(bar + 1..)) {
            let left = left.trim();
            let right = normalize_rel(right_raw, maps);
            if !right.is_empty() && Path::new(left).is_dir() {
                return (left.to_string(), right);
            }
        }
    }
    let win = text.replace('/', "\\");
    if win.len() >= 2 && win.as_bytes()[0].is_ascii_alphabetic() && win.as_bytes()[1] == b':' {
        let root = match_mapped_root(&win, maps);
        if !root.is_empty() {
            if let Some(rel) = strip_one_root(&win, &root) {
                if !rel.is_empty() {
                    return (root, rel);
                }
            }
        }
    }
    (String::new(), normalize_rel(&text, maps))
}

fn match_mapped_root(abs_path: &str, maps: &[FolderMapping]) -> String {
    let full = fs::canonicalize(abs_path)
        .unwrap_or_else(|_| PathBuf::from(abs_path))
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut best = String::new();
    for f in maps {
        let root = f.local_path.trim_end_matches(['\\', '/']);
        let rl = root.to_ascii_lowercase();
        if full == rl || full.starts_with(&format!("{rl}\\")) {
            if root.len() > best.len() {
                best = f.local_path.clone();
            }
        }
    }
    best
}

fn strip_one_root(abs_path: &str, root_path: &str) -> Option<String> {
    let full = abs_path.replace('/', "\\");
    let root = root_path.trim_end_matches(['\\', '/']);
    let prefix = format!("{root}\\");
    if let Some(head) = full.get(..prefix.len()) {
        if head.eq_ignore_ascii_case(&prefix) {
            return full.get(prefix.len()..).map(|rest| rest.replace('\\', "/"));
        }
    }
    None
}

fn file_under_root(root: &str, rel: &str) -> bool {
    let p = Path::new(root).join(rel.replace('/', "\\"));
    p.is_file()
}

fn find_mapped_file(rel: &str, maps: &[FolderMapping], prefer: &str) -> String {
    let rel_win = rel.replace('/', "\\");
    let mut order: Vec<&FolderMapping> = Vec::new();
    for f in maps.iter().filter(|f| f.enabled && !f.local_path.is_empty()) {
        if f.local_path.eq_ignore_ascii_case(prefer) {
            order.insert(0, f);
        } else {
            order.push(f);
        }
    }
    for f in order {
        if Path::new(&f.local_path).join(&rel_win).is_file() {
            return f.local_path.clone();
        }
    }
    String::new()
}

fn run_reupload(state: AppHandle, jobs: HashMap<String, Vec<String>>) {
    let (cfg, rclone_path, logs_dir, main_busy) = {
        let s = state.lock().unwrap();
        (s.config.clone(), s.rclone_path.clone(), s.paths.logs_dir.clone(), s.sync.running)
    };
    let transfers = if main_busy { cfg.transfers.min(4) } else { cfg.transfers };
    let chunk_mb = if main_busy { cfg.chunk_size_mb.min(64) } else { cfg.chunk_size_mb };
    let chunk_used = affordable_chunk_mb(transfers, chunk_mb);

    for (local_root, files) in jobs {
        let Some(remote_path) = cfg
            .folders
            .iter()
            .find(|f| f.local_path.eq_ignore_ascii_case(&local_root))
            .map(|f| f.remote_path.clone())
        else {
            continue;
        };
        let list_path = logs_dir.join("retry-files.txt");
        if fs::write(&list_path, files.join("\n").as_bytes()).is_err() {
            continue;
        }
        let target = format!("{}:{}", cfg.remote, remote_path.trim_matches('/'));
        let log_file = logs_dir.join("retry_session.jsonl");
        let mut args = vec![
            "copy".into(),
            local_root.clone(),
            target.clone(),
            "--files-from-raw".into(),
            list_path.to_string_lossy().into_owned(),
        ];
        let cmp = compare_arg(&cfg.compare_mode);
        if !cmp.is_empty() {
            args.push(cmp.into());
        }
        args.push("--fast-list".into());
        args.push("--bwlimit".into());
        args.push(cfg.bwlimit_arg());
        args.extend([
            "--buffer-size".into(),
            format!("{}M", buffer_mb_for(transfers)),
            "--max-buffer-memory".into(),
            "512M".into(),
            "--retries".into(),
            "12".into(),
            "--retries-sleep".into(),
            "5s".into(),
            "--low-level-retries".into(),
            "20".into(),
            "--timeout".into(),
            "10m".into(),
            "--contimeout".into(),
            "60s".into(),
            "--transfers".into(),
            transfers.to_string(),
            "--checkers".into(),
            cfg.checkers.min(16).to_string(),
            "--drive-chunk-size".into(),
            format!("{chunk_used}M"),
            "--drive-upload-cutoff".into(),
            format!("{chunk_used}M"),
            "--drive-pacer-min-sleep".into(),
            format!("{}ms", cfg.pacer_min_sleep_ms),
            "--drive-pacer-burst".into(),
            "1000".into(),
            "--stats".into(),
            "5s".into(),
            "--log-level".into(),
            "INFO".into(),
            "--log-file".into(),
            log_file.to_string_lossy().into_owned(),
        ]);
        if cfg.tps_limit > 0 {
            args.push("--tpslimit".into());
            args.push(cfg.tps_limit.to_string());
        }

        state.lock().unwrap().add_log(
            "info",
            format!("Re-uploading {} file(s) to {target}", files.len()),
        );
        let (code, _) = run_rclone_exit(&rclone_path, &args);
        if code == 0 {
            let mut s = state.lock().unwrap();
            let maps = s.config.folders.clone();
            let uploaded_set: HashSet<String> =
                files.iter().map(|f| f.replace('\\', "/").to_ascii_lowercase()).collect();
            s.retry.done += files.len();
            s.retry.status = format!(
                "Re-uploaded {} of {} into the same Drive folder.",
                s.retry.done, s.retry.total
            );
            s.add_log("info", format!("Finished re-upload into {target}"));
            let prefix = format!("{local_root}|").to_ascii_lowercase();
            s.checkpoint.failed_files.retain(|e| {
                let lower = e.to_ascii_lowercase();
                if lower.starts_with(&prefix) {
                    let rel = normalize_rel(e, &maps).to_ascii_lowercase();
                    !uploaded_set.contains(&rel)
                } else {
                    !uploaded_set.contains(&normalize_rel(e, &maps).to_ascii_lowercase())
                }
            });
            s.sync.failed_files.retain(|e| {
                let rel = normalize_rel(e, &maps).to_ascii_lowercase();
                !uploaded_set.contains(&rel)
            });
            if s.checkpoint.failed_files.is_empty() && s.sync.failed_files.is_empty() {
                s.sync.errors = 0;
            }
            s.save_checkpoint();
        } else {
            state.lock().unwrap().add_log(
                "error",
                format!("Re-upload into {target} stopped with exit code {code}"),
            );
        }
    }

    let mut s = state.lock().unwrap();
    s.retry.running = false;
    if s.retry.done >= s.retry.total && s.retry.total > 0 {
        s.retry.status = format!(
            "Re-upload finished. {} file(s) were sent to the same Drive folder.",
            s.retry.done
        );
    } else {
        s.retry.status = format!(
            "{} of {} file(s) re-uploaded. The rest are still listed.",
            s.retry.done, s.retry.total
        );
    }
    let msg = s.retry.status.clone();
    s.add_log("info", msg.clone());
    let all = s.retry.done >= s.retry.total;
    s.push_toast("Uploaded again", msg, if all { ToastKind::Ok } else { ToastKind::Bad });
}

pub fn open_logs_folder(state: &AppHandle) {
    let dir = state.lock().unwrap().paths.logs_dir.to_string_lossy().into_owned();
    open_shell(&dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_told_apart() {
        let glob = r#"CRITICAL: Failed to initialise global options: failed to reload "filter" options: bad glob pattern "\\Video-Automation\\storage\\**" (regexp "x"): error parsing regexp"#;
        match classify_fault(glob, "", false, false) {
            Fault::Setup(m) => assert!(m.contains(r"\Video-Automation\storage\** is not valid"), "{m}"),
            other => panic!("{other:?}"),
        }
        for rule in ["[broken", "{a", "a]", "***"] {
            let how = if rule == "***" { "too many stars in" } else { "mismatched '{' and '}' in glob" };
            let line = format!("CRITICAL: Failed to initialise global options: failed to reload \"filter\" options: {how} \"{rule}\"\n");
            assert!(setup_fault(&line).unwrap().contains(&format!("rule {rule} is not valid")), "{line}");
        }
        let dns = "Get \"https://www.googleapis.com\": dial tcp: lookup www.googleapis.com: no such host";
        assert_eq!(classify_fault("", dns, false, true), Fault::Network);
        assert_eq!(classify_fault("", "invalid_grant", true, true), Fault::SignIn);
        if is_network_online() {
            assert_eq!(classify_fault("", "Failed to copy: file in use", false, true), Fault::Files);
        }
    }

    #[test]
    fn rc_port_is_read_back_from_a_command_line() {
        assert_eq!(rc_port_of("rclone mount g: G: --rc --rc-addr 127.0.0.1:51234 --x"), Some(51234));
        assert_eq!(rc_port_of("rclone mount g: G:"), None);
    }

    #[test]
    fn test_normalize_rel_and_redact() {
        let maps = vec![FolderMapping {
            enabled: true,
            local_path: r"D:\Documents".into(),
            remote_path: "LaptopSync/Documents".into(),
            archive_upload: false,
        }];
        assert_eq!(
            normalize_rel(r"D:\Documents\sub\test.rs — network dropped", &maps),
            "sub/test.rs"
        );
        assert_eq!(
            normalize_rel(r"D:\Documents|notes/todo.md", &maps),
            "notes/todo.md"
        );
        assert_eq!(normalize_rel("../outside", &maps), "");

        let raw = "type = drive\ntoken = {\"access_token\":\"secret123\"}\nclient_secret = abc";
        let red = redact_rclone_output(raw);
        assert!(!red.contains("secret123"));
        assert!(!red.contains("abc"));
        assert!(red.contains("[REDACTED]"));
    }

    #[test]
    fn test_rclone_conf_section_snapshot_and_restore() {
        let conf = "[gdrive]\ntype = drive\nclient_id = cid1\ntoken = {\"access_token\":\"tok1\"}\n\n[gdrive2]\ntype = drive\nclient_id = \n";
        let parsed = parse_rclone_conf_text(conf);
        assert!(parsed.get("gdrive").unwrap().has_token);
        assert!(parsed.get("gdrive").unwrap().has_custom_client);
        assert!(!parsed.get("gdrive2").unwrap().has_token);
        assert!(!parsed.get("gdrive2").unwrap().has_custom_client);

        let sec = extract_ini_section(conf, "gdrive").unwrap();
        assert!(sec.contains("cid1"));
        assert!(!sec.contains("gdrive2"));

        let cleaned = replace_ini_section(conf, "gdrive2", None);
        assert!(cleaned.contains("[gdrive]"));
        assert!(!cleaned.contains("[gdrive2]"));

        let restored = replace_ini_section(cleaned.as_str(), "gdrive", Some(&sec));
        assert!(restored.contains("[gdrive]"));
        assert!(restored.contains("cid1"));
    }
}
