use crate::config::{compare_label, effective_chunk_mb, AppConfig, AppPaths, FolderMapping};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteInfo {
    pub name: String,
    pub has_custom_client: bool,
    pub has_token: bool,
    pub client_id: String,
    pub root_folder_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct QuotaInfo {
    pub total: i64,
    pub used: i64,
    pub free: i64,
    pub trashed: i64,
    pub other: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TransferItem {
    pub name: String,
    pub size: i64,
    pub bytes: i64,
    pub percentage: f64,
    pub speed: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncStatus {
    pub running: bool,
    pub dry_run: bool,
    pub folder_index: usize,
    pub folder_total: usize,
    pub current_local: String,
    pub current_remote: String,
    pub bytes: i64,
    pub total_bytes: i64,
    pub transfers: i64,
    pub total_transfers: i64,
    pub checks: i64,
    pub total_checks: i64,
    pub speed: f64,
    pub eta: Option<f64>,
    pub elapsed_time: f64,
    pub errors: i64,
    pub skipped: i64,
    pub skipped_bytes: i64,
    pub skipped_listed: i64,
    pub uploading_now: usize,
    pub current_speed: f64,
    pub average_speed: f64,
    pub speed_history: Vec<f64>,
    pub skipped_files: Vec<String>,
    pub uploaded_files: Vec<String>,
    pub uploaded_listed: i64,
    pub summary_ready: bool,
    pub summary_stopped: bool,
    pub summary_uploaded: i64,
    pub summary_skipped: i64,
    pub summary_errors: i64,
    pub summary_bytes: i64,
    pub summary_skipped_bytes: i64,
    pub summary_text: String,
    pub parallelism: i32,
    pub effective_chunk_mb: i32,
    pub compare: String,
    pub upload_verb: String,
    pub last_status: String,
    pub last_completed: bool,
    pub waiting_network: bool,
    pub resumed_run: bool,
    pub failed_files: Vec<String>,
    pub transferring: Vec<TransferItem>,
    pub checking: Vec<String>,
    /// Progress of the current folder alone.
    pub folder_bytes: i64,
    pub folder_total_bytes: i64,
}

impl Default for SyncStatus {
    fn default() -> Self {
        Self {
            running: false,
            dry_run: false,
            folder_index: 0,
            folder_total: 0,
            current_local: String::new(),
            current_remote: String::new(),
            bytes: 0,
            total_bytes: 0,
            transfers: 0,
            total_transfers: 0,
            checks: 0,
            total_checks: 0,
            speed: 0.0,
            eta: None,
            elapsed_time: 0.0,
            errors: 0,
            skipped: 0,
            skipped_bytes: 0,
            skipped_listed: 0,
            uploading_now: 0,
            current_speed: 0.0,
            average_speed: 0.0,
            speed_history: Vec::new(),
            skipped_files: Vec::new(),
            uploaded_files: Vec::new(),
            uploaded_listed: 0,
            summary_ready: false,
            summary_stopped: false,
            summary_uploaded: 0,
            summary_skipped: 0,
            summary_errors: 0,
            summary_bytes: 0,
            summary_skipped_bytes: 0,
            summary_text: String::new(),
            parallelism: 16,
            effective_chunk_mb: 128,
            compare: "size+modtime".into(),
            upload_verb: "copy".into(),
            last_status: "Ready to sync".into(),
            last_completed: false,
            waiting_network: false,
            resumed_run: false,
            failed_files: Vec::new(),
            transferring: Vec::new(),
            checking: Vec::new(),
            folder_bytes: 0,
            folder_total_bytes: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncCheckpoint {
    /// Unix seconds: every edit before this is on Drive.
    pub since: i64,
    pub resumable: bool,
    pub user_hold: bool,
    pub dry_run: bool,
    pub phase: String,
    pub reason: String,
    pub folder_index: usize,
    pub folder_total: usize,
    pub current_local: String,
    pub current_remote: String,
    pub order: Vec<String>,
    pub done: Vec<String>,
    pub bytes: i64,
    pub transfers: i64,
    pub checks: i64,
    pub errors: i64,
    pub skipped_bytes: i64,
    pub skipped_listed: i64,
    pub skipped_files: Vec<String>,
    pub failed_files: Vec<String>,
    pub uploaded_listed: i64,
    pub uploaded_files: Vec<String>,
    pub updated_at: String,
    pub status_text: String,
}

impl SyncCheckpoint {
    pub fn done_contains(&self, key: &str) -> bool {
        self.done.iter().any(|d| d.eq_ignore_ascii_case(key))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RunRecord {
    pub at: String,
    pub kind: String,
    pub text: String,
    pub uploaded: i64,
    pub skipped: i64,
    pub errors: i64,
    pub bytes: i64,
    pub resumed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ReviewItem {
    pub path: String,
    pub relative: String,
    pub mapping: String,
    pub local_root: String,
    pub size: i64,
    pub is_dir: bool,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct ReviewSnapshot {
    pub running: bool,
    pub deleting: bool,
    pub restoring: bool,
    pub scanned: bool,
    pub truncated: bool,
    pub error: String,
    pub status: String,
    pub warning: String,
    pub scanned_at: String,
    pub delete_status: String,
    pub delete_errors: String,
    pub trashed: usize,
    pub restore_status: String,
    pub restore_errors: String,
    pub restored: usize,
    pub items: Vec<ReviewItem>,
    pub active_pid: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LogEntry {
    pub id: u64,
    pub time: String,
    pub level: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct PreviewSnapshot {
    pub running: bool,
    pub files: i64,
    pub bytes: i64,
    pub capped: bool,
    pub error: String,
    pub largest: Vec<(String, i64)>,
    pub busiest: Vec<(String, i64)>,
    pub per_folder: Vec<(String, i64, i64)>,
}

#[derive(Debug, Clone, Default)]
pub struct DriveBrowserItem {
    pub name: String,
    pub path: String,
    pub size: i64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DriveBrowserState {
    pub busy: bool,
    pub path: String,
    pub error: String,
    pub items: Vec<DriveBrowserItem>,
    pub loaded_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct BackupState {
    pub running: bool,
    pub status: String,
    pub remote_path: String,
    pub local_path: String,
    pub error: bool,
    pub bytes: i64,
    pub total_bytes: i64,
    pub speed: f64,
    pub active_pid: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct MountState {
    pub running: bool,
    pub letter: String,
    pub remote_path: String,
    pub status: String,
    pub error: bool,
    pub winfsp_installed: bool,
    pub cache_bytes: u64,
    pub pid: Option<u32>,
    pub rc_port: Option<u16>,
    /// Files pasted into the drive letter that are not on Drive yet.
    pub pending: Vec<PendingUpload>,
    /// All bytes that this rclone has moved, when it was asked last.
    pub rc_total: Option<i64>,
    pub meter: Meter,
}

/// Turns bytes that are counted now and then into a steady speed.
#[derive(Debug, Clone, Default)]
pub struct Meter {
    at: Option<Instant>,
    pub speed: f64,
}

impl Meter {
    pub fn add(&mut self, bytes: i64) {
        let past = self.at.replace(Instant::now()).map_or(0.0, |t| t.elapsed().as_secs_f64());
        if past > 0.0 {
            self.speed = (self.speed + bytes.max(0) as f64 / past) / 2.0;
            // Halving never ends.
            if bytes == 0 && self.speed < 16_384.0 {
                self.speed = 0.0;
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingUpload {
    pub name: String,
    /// Where it is in the cache, with `/`. Two folders can hold the same name.
    pub path: String,
    pub size: i64,
    pub bytes: i64,
    pub speed: f64,
}

impl Default for MountState {
    fn default() -> Self {
        Self {
            running: false,
            letter: "G".into(),
            remote_path: String::new(),
            status: String::new(),
            error: false,
            winfsp_installed: false,
            cache_bytes: 0,
            pid: None,
            rc_port: None,
            pending: Vec::new(),
            rc_total: None,
            meter: Meter::default(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RetryState {
    pub running: bool,
    pub status: String,
    pub total: usize,
    pub done: usize,
}

#[derive(Debug, Clone)]
pub enum ToastKind {
    Info,
    Ok,
    Bad,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub id: u64,
    pub title: String,
    pub detail: String,
    pub kind: ToastKind,
    pub created: Instant,
}

pub struct SharedState {
    pub paths: AppPaths,
    pub rclone_path: String,
    pub config: AppConfig,
    pub excludes_text: String,
    pub sync: SyncStatus,
    pub checkpoint: SyncCheckpoint,
    pub history: Vec<RunRecord>,
    pub remotes: Vec<RemoteInfo>,
    pub quota: QuotaInfo,
    /// When Google last answered.
    pub quota_at: String,
    /// Buttons whose work is still going on.
    pub busy: std::collections::HashSet<String>,
    pub pending_auth_url: String,
    pub auth_error: String,
    pub active_auth_pid: Option<u32>,
    pub logs: Vec<LogEntry>,
    pub next_log_id: u64,
    pub review: ReviewSnapshot,
    pub preview: PreviewSnapshot,
    pub drive_browser: DriveBrowserState,
    pub backup: BackupState,
    pub mount: MountState,
    pub retry: RetryState,
    pub network_online: bool,
    pub network_metered: bool,
    pub schedule_enabled: bool,
    pub autostart_enabled: bool,
    pub app_ram_mb: f64,
    pub rclone_ram_mb: f64,
    pub toasts: Vec<ToastMessage>,
    pub next_toast_id: u64,

    /// `--preview-ui`: look, but leave the real mount and copies alone.
    pub preview_ui: bool,

    // Sync coordination
    pub rc_port: u16,
    /// Why the copy stopped, in words the user can act on.
    pub pause_message: String,
    pub last_rclone_error: String,
    pub changes: crate::changes::Changes,
    pub shutting_down: bool,
    pub stop_requested: bool,
    pub user_hold: bool,
    pub hold_noted: bool,
    pub fatal_copy_fault: bool,
    pub halt_for_error: bool,
    pub pause_reason: String,
    pub announce_resume: bool,
    pub watch_restart: bool,
    pub resume_this_run: bool,
    pub track_checkpoint: bool,
    pub active_folder_index: usize,
    pub network_announced: bool,
    pub active_rclone_pid: Option<u32>,
    pub side_rclone_pid: Option<u32>,
    pub side_folder_key: String,
    pub one_folder: Option<Vec<FolderMapping>>,

    // Cumulative counters for pipeline/side folder & rate
    pub side_done_bytes: i64,
    pub side_done_total_bytes: i64,
    pub side_done_transfers: i64,
    pub side_done_total_transfers: i64,
    pub side_done_checks: i64,
    pub side_done_total_checks: i64,
    pub side_done_errors: i64,

    pub log_folder_bytes: i64,
    pub log_folder_total_bytes: i64,
    pub log_folder_transfers: i64,
    pub log_folder_total_transfers: i64,
    pub log_folder_checks: i64,
    pub log_folder_total_checks: i64,
    pub log_folder_errors: i64,
    pub log_folder_speed: f64,
    pub log_folder_elapsed: f64,

    pub rate_bytes: i64,
    pub rate_at: Option<Instant>,
    pub last_current_speed: f64,
    charting: bool,
    pub last_skip_log_at: Option<Instant>,
    pub last_progress_log_checks: i64,
    pub last_progress_log_transfers: i64,

    // UI wake / focus
    pub main_hwnd: isize,
    pub request_focus: bool,
    pub request_exit: bool,
}

pub type AppHandle = Arc<Mutex<SharedState>>;

/// What a button's work came to: title, detail, kind.
pub type Outcome = (&'static str, String, ToastKind);

/// Runs a button's work off the UI thread. `busy` holds `key` until it ends, for at least
/// half a second so a quick answer is still seen, and a toast then says what came of it.
/// A second press while it runs does nothing.
pub fn run_task(state: &AppHandle, key: &str, work: impl FnOnce(&AppHandle) -> Outcome + Send + 'static) {
    if !state.lock().unwrap().busy.insert(key.into()) {
        return;
    }
    let (state, key) = (state.clone(), key.to_string());
    std::thread::spawn(move || {
        let began = Instant::now();
        let (title, detail, kind) = work(&state);
        std::thread::sleep(std::time::Duration::from_millis(500).saturating_sub(began.elapsed()));
        let mut s = state.lock().unwrap();
        s.busy.remove(&key);
        s.push_toast(title, detail, kind);
    });
}

impl SharedState {
    pub fn new(paths: AppPaths, rclone_path: String, config: AppConfig) -> Self {
        let excludes_text = fs::read_to_string(&paths.exclude_path).unwrap_or_default();
        let mut sync = SyncStatus::default();
        sync.parallelism = config.transfers;
        sync.effective_chunk_mb = effective_chunk_mb(config.transfers, config.chunk_size_mb);
        sync.compare = compare_label(&config.compare_mode).into();

        Self {
            paths,
            rclone_path,
            config,
            excludes_text,
            sync,
            checkpoint: SyncCheckpoint::default(),
            history: Vec::new(),
            remotes: Vec::new(),
            quota: QuotaInfo::default(),
            quota_at: String::new(),
            busy: Default::default(),
            pending_auth_url: String::new(),
            auth_error: String::new(),
            active_auth_pid: None,
            logs: Vec::new(),
            next_log_id: 1,
            review: ReviewSnapshot::default(),
            preview: PreviewSnapshot::default(),
            drive_browser: DriveBrowserState::default(),
            backup: BackupState::default(),
            mount: MountState::default(),
            retry: RetryState::default(),
            network_online: true,
            network_metered: false,
            schedule_enabled: false,
            autostart_enabled: false,
            app_ram_mb: 0.0,
            rclone_ram_mb: 0.0,
            toasts: Vec::new(),
            next_toast_id: 1,
            preview_ui: false,
            rc_port: 0,
            pause_message: String::new(),
            last_rclone_error: String::new(),
            changes: Default::default(),
            shutting_down: false,
            stop_requested: false,
            user_hold: false,
            hold_noted: false,
            fatal_copy_fault: false,
            halt_for_error: false,
            pause_reason: String::new(),
            announce_resume: false,
            watch_restart: false,
            resume_this_run: false,
            track_checkpoint: false,
            active_folder_index: 0,
            network_announced: false,
            active_rclone_pid: None,
            side_rclone_pid: None,
            side_folder_key: String::new(),
            one_folder: None,
            side_done_bytes: 0,
            side_done_total_bytes: 0,
            side_done_transfers: 0,
            side_done_total_transfers: 0,
            side_done_checks: 0,
            side_done_total_checks: 0,
            side_done_errors: 0,
            log_folder_bytes: 0,
            log_folder_total_bytes: 0,
            log_folder_transfers: 0,
            log_folder_total_transfers: 0,
            log_folder_checks: 0,
            log_folder_total_checks: 0,
            log_folder_errors: 0,
            log_folder_speed: 0.0,
            log_folder_elapsed: 0.0,
            rate_bytes: -1,
            rate_at: None,
            last_current_speed: 0.0,
            charting: false,
            last_skip_log_at: None,
            last_progress_log_checks: -1,
            last_progress_log_transfers: -1,
            main_hwnd: 0,
            request_focus: false,
            request_exit: false,
        }
    }

    pub fn add_log(&mut self, level: &str, text: impl Into<String>) {
        let entry = LogEntry {
            id: self.next_log_id,
            time: Local::now().format("%H:%M:%S").to_string(),
            level: level.to_string(),
            text: text.into(),
        };
        self.next_log_id += 1;
        self.logs.push(entry);
        if self.logs.len() > 2000 {
            let drain = self.logs.len() - 1500;
            self.logs.drain(0..drain);
        }
    }

    pub fn push_toast(&mut self, title: impl Into<String>, detail: impl Into<String>, kind: ToastKind) {
        let toast = ToastMessage {
            id: self.next_toast_id,
            title: title.into(),
            detail: detail.into(),
            kind,
            created: Instant::now(),
        };
        self.next_toast_id += 1;
        // The newest answer to the same button takes the place of the last one.
        self.toasts.retain(|t| t.title != toast.title);
        self.toasts.push(toast);
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn is_connected(&self) -> bool {
        self.remotes
            .iter()
            .any(|r| r.name.eq_ignore_ascii_case(&self.config.remote) && r.has_token)
    }

    /// Whether signing in would change anything: there is no working account, or the saved
    /// Google client is not the one the account was signed in with.
    pub fn needs_sign_in(&self) -> bool {
        let client = self.config.client_id.trim();
        let ready = |r: &RemoteInfo| {
            r.name.eq_ignore_ascii_case(&self.config.remote) && r.has_token && r.has_custom_client && (client.is_empty() || r.client_id == client)
        };
        !self.auth_error.is_empty() || !self.remotes.iter().any(ready)
    }

    /// A running copy keeps its client in memory but reads new tokens from rclone's file,
    /// so a token made for another client would stop it. The same client is safe.
    pub fn copy_blocks_sign_in(&self, name: &str, client_id: &str) -> bool {
        let same = |r: &RemoteInfo| r.name.eq_ignore_ascii_case(name) && r.client_id == client_id;
        self.sync.running && !(self.config.remote.eq_ignore_ascii_case(name) && self.remotes.iter().any(same))
    }

    pub fn auto_start_blocked(&self) -> bool {
        if self.shutting_down || self.user_hold {
            return true;
        }
        if self.checkpoint.user_hold {
            return true;
        }
        if !self.checkpoint.resumable {
            return false;
        }
        self.checkpoint.reason.eq_ignore_ascii_case("user")
            || self.checkpoint.reason.eq_ignore_ascii_case("error")
    }

    pub fn save_config(&self) {
        let _ = self.config.save(&self.paths.config_path);
    }

    pub fn save_checkpoint(&mut self) {
        self.checkpoint.updated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let _ = fs::create_dir_all(&self.paths.logs_dir);
        if let Ok(json) = serde_json::to_string(&self.checkpoint) {
            let tmp = self.paths.checkpoint_path.with_extension("json.tmp");
            if fs::write(&tmp, json.as_bytes()).is_ok() {
                if fs::rename(&tmp, &self.paths.checkpoint_path).is_err() {
                    let _ = fs::remove_file(&tmp);
                    let _ = fs::write(&self.paths.checkpoint_path, json.as_bytes());
                }
            }
        }
    }

    pub fn load_app_logs(&mut self) {
        let Ok(raw) = fs::read_to_string(&self.paths.app_logs_path) else {
            return;
        };
        let Ok(mut entries) = serde_json::from_str::<Vec<LogEntry>>(raw.trim_start_matches('\u{feff}')) else {
            return;
        };
        if entries.len() > 300 {
            let drain = entries.len() - 300;
            entries.drain(0..drain);
        }
        let max_id = entries.iter().map(|e| e.id).max().unwrap_or(0);
        self.logs = entries;
        self.next_log_id = max_id + 1;
    }

    pub fn save_app_logs(&self) {
        let _ = fs::create_dir_all(&self.paths.logs_dir);
        let start = self.logs.len().saturating_sub(300);
        if let Ok(json) = serde_json::to_string(&self.logs[start..]) {
            let _ = fs::write(&self.paths.app_logs_path, json.as_bytes());
        }
    }

    pub fn load_checkpoint(&mut self) {
        let Ok(raw) = fs::read_to_string(&self.paths.checkpoint_path) else {
            return;
        };
        let Ok(mut c) = serde_json::from_str::<SyncCheckpoint>(raw.trim_start_matches('\u{feff}')) else {
            return;
        };
        if c.phase == "running" {
            c.phase = "interrupted".into();
            if c.reason.is_empty() {
                c.reason = "shutdown".into();
            }
            c.resumable = true;
            if c.status_text.is_empty() {
                c.status_text = format!(
                    "The laptop stopped during the copy. Resume continues at {}.",
                    c.current_local
                );
            }
        }
        if c.phase == "paused" || c.phase == "interrupted" {
            c.resumable = true;
        }
        if c.phase == "complete" {
            c.resumable = false;
        }
        self.user_hold = c.user_hold
            || c.reason.eq_ignore_ascii_case("user")
            || c.reason.eq_ignore_ascii_case("error");

        if c.resumable {
            let status = if self.user_hold {
                let place = if c.current_local.is_empty() {
                    "the last folder"
                } else {
                    &c.current_local
                };
                format!("Paused at {place}. It stays paused until you press Resume.")
            } else if c.status_text.is_empty() {
                format!("Paused at {}. Resume continues here.", c.current_local)
            } else {
                c.status_text.clone()
            };
            self.sync.last_status = status.clone();
            self.sync.summary_ready = true;
            self.sync.summary_stopped = true;
            self.sync.summary_text = status.clone();
            self.sync.bytes = c.bytes;
            self.sync.transfers = c.transfers;
            self.sync.checks = c.checks;
            self.sync.skipped = c.checks;
            self.sync.errors = c.errors;
            self.sync.skipped_bytes = c.skipped_bytes;
            self.sync.skipped_listed = c.skipped_listed;
            self.sync.skipped_files = c.skipped_files.clone();
            self.sync.failed_files = c.failed_files.clone();
            self.sync.folder_index = c.folder_index;
            self.sync.folder_total = c.folder_total;
            self.sync.current_local = c.current_local.clone();
            self.sync.current_remote = c.current_remote.clone();
            self.add_log("notice", status);
        }
        self.checkpoint = c;
    }

    pub fn load_history(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.paths.history_path) {
            if let Ok(list) = serde_json::from_str::<Vec<RunRecord>>(raw.trim_start_matches('\u{feff}')) {
                self.history = list;
            }
        }
    }

    pub fn push_history(&mut self, kind: &str, text: &str, resumed: bool) {
        self.history.insert(
            0,
            RunRecord {
                at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
                kind: kind.to_string(),
                text: text.to_string(),
                uploaded: self.sync.transfers,
                skipped: self.sync.checks,
                errors: self.sync.errors,
                bytes: self.sync.bytes,
                resumed,
            },
        );
        self.history.truncate(20);
        if let Ok(json) = serde_json::to_string(&self.history) {
            let _ = fs::write(&self.paths.history_path, json.as_bytes());
        }
    }

    pub fn load_last_summary(&mut self) {
        let Ok(raw) = fs::read_to_string(&self.paths.summary_path) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) else {
            return;
        };
        let Some(obj) = v.as_object() else { return };
        let get_bool = |k: &str| obj.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        let get_i64 = |k: &str| obj.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
        let get_str = |k: &str| obj.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();

        self.sync.summary_ready = get_bool("summaryReady");
        self.sync.summary_stopped = get_bool("summaryStopped");
        self.sync.summary_uploaded = get_i64("summaryUploaded");
        self.sync.summary_skipped = get_i64("summarySkipped");
        self.sync.summary_errors = get_i64("summaryErrors");
        self.sync.summary_bytes = get_i64("summaryBytes");
        self.sync.summary_skipped_bytes = get_i64("summarySkippedBytes");
        self.sync.summary_text = get_str("summaryText");
        let ls = get_str("lastStatus");
        if !ls.is_empty() {
            self.sync.last_status = ls;
        }
        self.sync.transfers = get_i64("transfers");
        self.sync.checks = get_i64("checks");
        self.sync.skipped = get_i64("skipped");
        self.sync.skipped_bytes = get_i64("skippedBytes");
        self.sync.bytes = get_i64("bytes");
        self.sync.errors = get_i64("errors");
        self.sync.skipped_listed = get_i64("skippedListed");
        self.sync.uploaded_listed = get_i64("uploadedListed");
        if let Some(p) = obj.get("parallelism").and_then(|x| x.as_i64()) {
            self.sync.parallelism = p as i32;
        }
        if let Some(c) = obj.get("effectiveChunkMb").and_then(|x| x.as_i64()) {
            self.sync.effective_chunk_mb = c as i32;
        }
        if let Some(arr) = obj.get("speedHistory").and_then(|x| x.as_array()) {
            self.sync.speed_history = arr.iter().filter_map(|x| x.as_f64()).collect();
        }
        if let Some(arr) = obj.get("skippedFiles").and_then(|x| x.as_array()) {
            self.sync.skipped_files = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
        }
        if let Some(arr) = obj.get("uploadedFiles").and_then(|x| x.as_array()) {
            self.sync.uploaded_files = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
        }
        self.sync.last_completed = self.sync.summary_ready && !self.sync.summary_stopped;
    }

    pub fn save_last_summary(&self) {
        let s = &self.sync;
        let payload = serde_json::json!({
            "summaryReady": s.summary_ready,
            "summaryStopped": s.summary_stopped,
            "summaryUploaded": s.summary_uploaded,
            "summarySkipped": s.summary_skipped,
            "summaryErrors": s.summary_errors,
            "summaryBytes": s.summary_bytes,
            "summarySkippedBytes": s.summary_skipped_bytes,
            "summaryText": s.summary_text,
            "lastStatus": s.last_status,
            "transfers": s.transfers,
            "checks": s.checks,
            "skipped": s.skipped,
            "skippedBytes": s.skipped_bytes,
            "bytes": s.bytes,
            "errors": s.errors,
            "speedHistory": s.speed_history,
            "skippedFiles": s.skipped_files,
            "skippedListed": s.skipped_listed,
            "uploadedFiles": s.uploaded_files,
            "uploadedListed": s.uploaded_listed,
            "parallelism": s.parallelism,
            "effectiveChunkMb": s.effective_chunk_mb,
        });
        if let Ok(json) = serde_json::to_string(&payload) {
            let _ = fs::write(&self.paths.summary_path, json.as_bytes());
        }
    }

    /// Whether anything is on its way to Drive: a copy, edited files, or files from the drive letter.
    pub fn is_sending(&self) -> bool {
        self.sync.running || self.changes.sending > 0 || !self.mount.pending.is_empty()
    }

    /// The speed of all of them together.
    pub fn upload_speed(&self) -> f64 {
        let copy = if self.sync.running { self.sync.current_speed } else { 0.0 };
        copy + self.changes.meter.speed + self.mount.meter.speed
    }

    /// Adds a point to the speed chart. It shows one stretch of sending, and ends at zero.
    pub fn chart_speed(&mut self) {
        let (speed, sending) = (self.upload_speed(), self.is_sending());
        if sending && !std::mem::replace(&mut self.charting, true) {
            self.sync.speed_history.clear();
        }
        if !self.charting {
            return;
        }
        self.charting = sending || speed > 0.0;
        self.sync.speed_history.push(speed);
        let extra = self.sync.speed_history.len().saturating_sub(60);
        self.sync.speed_history.drain(..extra);
    }

    pub fn update_current_speed(&mut self, session_bytes: i64, live_tr_speed: f64) -> f64 {
        let now = Instant::now();
        let clean_live = if live_tr_speed.is_finite() && live_tr_speed > 0.0 {
            live_tr_speed
        } else {
            0.0
        };
        let Some(prev) = self.rate_at else {
            self.rate_bytes = session_bytes;
            self.rate_at = Some(now);
            self.last_current_speed = clean_live;
            return clean_live;
        };
        if self.rate_bytes < 0 {
            self.rate_bytes = session_bytes;
            self.rate_at = Some(now);
            self.last_current_speed = if clean_live > 0.0 { clean_live } else { self.last_current_speed * 0.5 };
            return self.last_current_speed;
        }
        let dt = now.duration_since(prev).as_secs_f64();
        if dt < 0.4 {
            return if clean_live > 0.0 {
                (self.last_current_speed * 0.65) + (clean_live * 0.35)
            } else {
                self.last_current_speed
            };
        }
        let db = (session_bytes - self.rate_bytes).max(0) as f64;
        self.rate_bytes = session_bytes;
        self.rate_at = Some(now);

        // Prefer sum of active transfer rates reported by rclone to avoid artificial spikes when chunked
        // buffers commit simultaneously; fall back to smoothed byte-delta rate only when needed.
        let sample = if clean_live > 0.0 {
            clean_live
        } else if dt <= 4.0 {
            let delta_rate = db / dt;
            let cap = self.sync.average_speed.max(self.last_current_speed).max(25.0 * 1024.0 * 1024.0) * 3.0;
            delta_rate.min(cap)
        } else {
            0.0
        };
        self.last_current_speed = if self.last_current_speed > 0.0 {
            self.last_current_speed * 0.45 + sample * 0.55
        } else {
            sample
        };
        self.last_current_speed
    }
}

pub fn rotate_logs(logs_dir: &Path, session_log: &Path) {
    let _ = fs::create_dir_all(logs_dir);
    trim_log(session_log, 32 * 1024 * 1024);
    trim_log(&logs_dir.join("backup_session.log"), 8 * 1024 * 1024);
    if let Ok(entries) = fs::read_dir(logs_dir) {
        let mut old: Vec<_> = entries
            .filter_map(|e| e.ok())
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                name.starts_with("rclone_") && name.ends_with(".jsonl")
            })
            .collect();
        old.sort_by_key(|e| e.file_name());
        let len = old.len();
        for (i, entry) in old.into_iter().enumerate() {
            if let Ok(meta) = entry.metadata() {
                let huge = meta.len() > 32 * 1024 * 1024;
                let aged = meta
                    .modified()
                    .ok()
                    .and_then(|m| m.elapsed().ok())
                    .map(|d| d.as_secs() > 3 * 86400)
                    .unwrap_or(false);
                if aged || huge || i + 2 < len {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

pub fn trim_log(path: &Path, max_bytes: u64) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= max_bytes {
            let prev = PathBuf::from(format!("{}.prev", path.display()));
            let _ = fs::remove_file(&prev);
            let _ = fs::rename(path, prev);
        }
    }
}
