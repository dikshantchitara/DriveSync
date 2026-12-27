use crate::config::{
    effective_chunk_mb, format_bytes_short, normalize_compare, normalize_exclude_text,
    parse_google_oauth_json, sanitize_remote_name, FolderMapping,
};
use crate::logo::{paint_vector_logo, LogoStatus};
use crate::rclone::{
    apply_live_settings, check_exclude_rules, open_logs_folder, start_reupload, start_sync,
    stop_sync,
};
use crate::library::begin_preview_scan;
use crate::review::try_begin_review_delete;
use crate::state::{AppHandle, SharedState, ToastKind};
use crate::theme::{
    self, body, button, display, glide, icon, line, nav_item, note, progress_bar,
    rise, semibold, Btn, Palette, ThemeKind, Tone,
};
use crate::tray::TrayController;
use crate::watcher::WatcherHandle;
use crate::win::{animations_enabled, set_autostart, set_scheduled_task, style_window_frame};
use eframe::egui;
use egui::{vec2, Align, Align2, Id, Layout, Order, Pos2, Rect, RichText, Rounding};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

mod account;
mod dashboard;
mod drive;
mod folders;
mod logs;
mod review;
mod settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dashboard,
    Folders,
    Drive,
    Review,
    Logs,
    Account,
    Settings,
}

impl Tab {
    const ALL: [Tab; 7] = [
        Tab::Dashboard,
        Tab::Folders,
        Tab::Drive,
        Tab::Review,
        Tab::Logs,
        Tab::Account,
        Tab::Settings,
    ];

    pub fn from_name(name: &str) -> Option<Tab> {
        Self::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(name))
    }

    fn icon(self) -> &'static str {
        match self {
            Tab::Dashboard => icon::HOME,
            Tab::Folders => icon::FOLDER,
            Tab::Drive => icon::DRIVE,
            Tab::Review => icon::CLOUD,
            Tab::Logs => icon::LIST,
            Tab::Account => icon::PERSON,
            Tab::Settings => icon::SETTINGS,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Dashboard => "Dashboard",
            Tab::Folders => "Folders",
            Tab::Drive => "Drive letter",
            Tab::Review => "Only on Drive",
            Tab::Logs => "Logs",
            Tab::Account => "Account",
            Tab::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modal {
    Trash,
    StartOver,
    DriveOff,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivityTab {
    History,
    Edits,
    Uploaded,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogFilter {
    All,
    Upload,
    Skip,
    Error,
    Notice,
}

pub struct DriveSyncApp {
    state: AppHandle,
    watchers: WatcherHandle,
    tray: Option<TrayController>,
    hwnd: isize,
    styled: Option<ThemeKind>,
    /// Off when Windows' own animation effects are off.
    motion: bool,

    tab: Tab,
    tab_since: Instant,
    /// Whether the page now open is further down the rail than the one before.
    tab_down: bool,
    /// Files drawn on the way to Drive, kept while they come and go.
    threads: Vec<theme::Thread>,
    headline: (&'static str, Instant),
    show_all_files: bool,
    activity_tab: ActivityTab,
    activity_query: String,
    log_filter: LogFilter,
    log_search: String,
    cleared_before_log_id: u64,

    // Accounts draft
    draft_remote: String,
    draft_root_id: String,
    draft_client_id: String,
    draft_client_secret: String,
    auth_dirty: bool,
    client_switch_status: String,

    // Excludes draft
    draft_excludes: String,
    excludes_dirty: bool,
    excludes_error: String,
    rules_busy: bool,
    exclude_name: String,
    picked_exclude: Arc<Mutex<Option<String>>>,
    checked_rules: Arc<Mutex<Option<(String, bool, Result<String, String>)>>>,

    // Failed files selection
    drop_selected: HashMap<String, bool>,

    // Review selection & filter
    review_query: String,
    review_selected: HashSet<String>,
    review_dismissed: HashSet<String>,

    // Library drafts
    bak_remote: String,
    bak_local: String,
    library_dirty: bool,
    mount_letter: String,
    mount_remote: String,
    mount_dirty: bool,
    drive_search: String,

    // Settings draft
    draft_compare: String,
    draft_order_by: String,
    draft_min_age: i32,
    draft_watch: bool,
    draft_transfers: i32,
    draft_checkers: i32,
    draft_chunk_mb: i32,
    draft_pacer_ms: i32,
    draft_tps: i32,
    draft_bwlimit: i32,
    draft_quiet_hours: bool,
    draft_quiet_start: i32,
    draft_quiet_end: i32,
    draft_quiet_cap: i32,
    draft_metered: bool,
    draft_pipeline: bool,
    draft_hourly: bool,
    draft_autostart: bool,
    draft_resume: bool,
    draft_notify: bool,
    draft_awake: bool,
    settings_dirty: bool,

    palette_open: bool,
    palette_query: String,
    palette_index: usize,
    modal: Option<Modal>,
    /// Kept while a closing dialog fades out.
    last_modal: Modal,

    // Async native file picker handoff (prevents Win32 COM modal pumps inside eframe::update)
    picked_folder: Arc<Mutex<Option<(bool, String)>>>,
    picked_oauth_json: Arc<Mutex<Option<PathBuf>>>,

    start_instant: Instant,
    start_minimized: bool,
    applied_initial_minimize: bool,
}

impl DriveSyncApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: AppHandle,
        watchers: WatcherHandle,
        tray: Option<TrayController>,
        ctx_wakeup: Arc<Mutex<Option<egui::Context>>>,
        start_minimized: bool,
        tab: Tab,
    ) -> Self {
        *ctx_wakeup.lock().unwrap() = Some(cc.egui_ctx.clone());

        let (cfg, excludes, sched, auto) = {
            let s = state.lock().unwrap();
            (
                s.config.clone(),
                s.excludes_text.clone(),
                s.schedule_enabled,
                s.autostart_enabled,
            )
        };

        let mut app = Self {
            state,
            watchers,
            tray,
            hwnd: 0,
            styled: None,
            motion: animations_enabled(),
            tab,
            tab_since: Instant::now(),
            tab_down: true,
            threads: Vec::new(),
            headline: ("", Instant::now()),
            show_all_files: false,
            activity_tab: ActivityTab::History,
            activity_query: String::new(),
            log_filter: LogFilter::All,
            log_search: String::new(),
            cleared_before_log_id: 0,
            draft_remote: cfg.remote.clone(),
            draft_root_id: cfg.root_folder_id.clone(),
            draft_client_id: cfg.client_id.clone(),
            draft_client_secret: String::new(),
            auth_dirty: false,
            client_switch_status: String::new(),
            draft_excludes: excludes,
            excludes_dirty: false,
            excludes_error: String::new(),
            rules_busy: false,
            exclude_name: String::new(),
            picked_exclude: Arc::new(Mutex::new(None)),
            checked_rules: Arc::new(Mutex::new(None)),
            drop_selected: HashMap::new(),
            review_query: String::new(),
            review_selected: HashSet::new(),
            review_dismissed: HashSet::new(),
            bak_remote: cfg.backup_remote_path.clone(),
            bak_local: cfg.backup_local_path.clone(),
            library_dirty: false,
            mount_letter: cfg.mount_letter.clone(),
            mount_remote: cfg.mount_remote.clone(),
            mount_dirty: false,
            drive_search: String::new(),
            draft_compare: normalize_compare(&cfg.compare_mode),
            draft_order_by: cfg.order_by.clone(),
            draft_min_age: cfg.min_age_minutes,
            draft_watch: cfg.watch_folders,
            draft_transfers: cfg.transfers,
            draft_checkers: cfg.checkers,
            draft_chunk_mb: cfg.chunk_size_mb,
            draft_pacer_ms: cfg.pacer_min_sleep_ms,
            draft_tps: cfg.tps_limit,
            draft_bwlimit: cfg.bwlimit_mb,
            draft_quiet_hours: cfg.quiet_hours,
            draft_quiet_start: cfg.quiet_start_hour,
            draft_quiet_end: cfg.quiet_end_hour,
            draft_quiet_cap: cfg.quiet_bwlimit_mb,
            draft_metered: cfg.pause_on_metered,
            draft_pipeline: cfg.pipeline_folders,
            draft_hourly: sched,
            draft_autostart: auto,
            draft_resume: cfg.resume_on_launch,
            draft_notify: cfg.notify_on_complete,
            draft_awake: cfg.keep_awake,
            settings_dirty: false,
            palette_open: false,
            palette_query: String::new(),
            palette_index: 0,
            modal: None,
            last_modal: Modal::About,
            picked_folder: Arc::new(Mutex::new(None)),
            picked_oauth_json: Arc::new(Mutex::new(None)),
            start_instant: Instant::now(),
            start_minimized,
            applied_initial_minimize: false,
        };

        app.extract_hwnd(cc);
        app.style(&cc.egui_ctx, ThemeKind::from_str(&cfg.theme));
        app
    }

    fn extract_hwnd(&mut self, cc: &eframe::CreationContext<'_>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(wh) = cc.window_handle() {
            if let RawWindowHandle::Win32(h) = wh.as_raw() {
                self.hwnd = h.hwnd.get();
                if let Ok(mut s) = self.state.lock() {
                    s.main_hwnd = self.hwnd;
                }
            }
        }
    }

    fn style(&mut self, ctx: &egui::Context, kind: ThemeKind) -> Palette {
        let p = Palette::build(kind);
        if self.styled != Some(kind) {
            self.styled = Some(kind);
            p.apply_to_ctx(ctx, self.motion);
            style_window_frame(self.hwnd, p.is_dark(), p.rail, p.ink);
        }
        p
    }

    fn save_theme(&self, kind: ThemeKind) {
        let mut s = self.state.lock().unwrap();
        s.config.theme = kind.as_str().to_string();
        s.save_config();
    }

    fn go(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab_down = tab as u8 > self.tab as u8;
            self.tab = tab;
            self.tab_since = Instant::now();
        }
    }

    fn toast(&self, title: &str, detail: impl Into<String>, kind: ToastKind) {
        self.state.lock().unwrap().push_toast(title, detail, kind);
    }

    /// Checks and saves the rules away from the UI thread: starting rclone takes long
    /// enough to be felt as a stutter.
    fn check_rules(&mut self, ctx: &egui::Context, then_count: bool) {
        self.rules_busy = true;
        // Keeps the draft from being replaced by the saved text while it is checked.
        self.excludes_dirty = true;
        let (state, slot, ctx) = (self.state.clone(), self.checked_rules.clone(), ctx.clone());
        let draft = self.draft_excludes.clone();
        thread::spawn(move || {
            let result = store_rules(&state, &draft);
            *slot.lock().unwrap() = Some((draft, then_count, result));
            ctx.request_repaint();
        });
    }

    /// Adds one thing to leave out and saves it at once.
    fn leave_out(&mut self, ctx: &egui::Context, rule: &str) {
        if self.draft_excludes.lines().any(|l| l.trim().eq_ignore_ascii_case(rule)) {
            return self.toast("Already left out", crate::config::describe_rule(rule).0, ToastKind::Info);
        }
        self.draft_excludes = format!("{}\n{rule}", self.draft_excludes.trim_end());
        self.check_rules(ctx, false);
    }

    fn take_checked_rules(&mut self) {
        let Some((sent, then_count, result)) = self.checked_rules.lock().unwrap().take() else { return };
        self.rules_busy = false;
        match result {
            Err(e) => self.excludes_error = e,
            Ok(text) => {
                self.excludes_error.clear();
                // The folder watcher works by the same rules.
                self.watchers.lock().unwrap().reload(&self.state);
                if self.draft_excludes == sent {
                    self.draft_excludes = text;
                    self.excludes_dirty = false;
                }
                if then_count {
                    begin_preview_scan(self.state.clone(), "");
                } else {
                    self.toast("Saved what to leave out", "Used from the next copy.", ToastKind::Ok);
                }
            }
        }
    }

    fn write_settings(&mut self, s: &mut SharedState) {
        self.draft_chunk_mb = effective_chunk_mb(self.draft_transfers, self.draft_chunk_mb);
        let before = normalize_compare(&s.config.compare_mode);
        let after = normalize_compare(&self.draft_compare);
        if before != after {
            // Finished folders were judged by the old rule, so they are checked again.
            if s.sync.running && !s.stop_requested && !s.user_hold {
                s.watch_restart = true;
            } else if s.checkpoint.resumable {
                s.checkpoint.done.clear();
                s.save_checkpoint();
            }
        }
        s.config.compare_mode = after;
        s.config.order_by = self.draft_order_by.clone();
        s.config.min_age_minutes = self.draft_min_age;
        s.config.watch_folders = self.draft_watch;
        s.config.transfers = self.draft_transfers;
        s.config.checkers = self.draft_checkers;
        s.config.chunk_size_mb = self.draft_chunk_mb;
        s.config.pacer_min_sleep_ms = self.draft_pacer_ms;
        s.config.tps_limit = self.draft_tps;
        s.config.bwlimit_mb = self.draft_bwlimit;
        s.config.quiet_hours = self.draft_quiet_hours;
        s.config.quiet_start_hour = self.draft_quiet_start;
        s.config.quiet_end_hour = self.draft_quiet_end;
        s.config.quiet_bwlimit_mb = self.draft_quiet_cap;
        s.config.pause_on_metered = self.draft_metered;
        s.config.pipeline_folders = self.draft_pipeline;
        s.config.resume_on_launch = self.draft_resume;
        s.config.notify_on_complete = self.draft_notify;
        s.config.keep_awake = self.draft_awake;
        s.config.sanitize();
        self.settings_dirty = false;
    }

    fn save_settings(&mut self) {
        let state = self.state.clone();
        let (hourly, auto) = (self.draft_hourly, self.draft_autostart);
        {
            let mut s = state.lock().unwrap();
            self.write_settings(&mut s);
            s.save_config();
            s.schedule_enabled = hourly;
            s.autostart_enabled = auto;
            s.add_log("info", "Saved settings.");
            s.push_toast("Settings saved", "In use from now on.", ToastKind::Ok);
        }
        self.watchers.lock().unwrap().reload(&self.state);
        thread::spawn(move || {
            apply_live_settings(&state);
            set_scheduled_task(hourly);
            set_autostart(auto);
        });
    }

    fn flush_dirty_to_state(&mut self) {
        let mut any_config_change = false;
        if self.excludes_dirty {
            match store_rules(&self.state, &self.draft_excludes) {
                Ok(_) => self.excludes_dirty = false,
                Err(e) => self.state.lock().unwrap().add_log("error", e),
            }
        }

        {
            let state = self.state.clone();
            let mut s = state.lock().unwrap();
            if self.auth_dirty {
                s.config.remote = sanitize_remote_name(&self.draft_remote);
                s.config.root_folder_id = self.draft_root_id.trim().to_string();
                if !self.draft_client_id.trim().is_empty() {
                    s.config.client_id = self.draft_client_id.trim().to_string();
                }
                if !self.draft_client_secret.trim().is_empty() {
                    s.config.client_secret = self.draft_client_secret.trim().to_string();
                }
                s.config.use_custom_client = true;
                self.auth_dirty = false;
                any_config_change = true;
            }
            if self.mount_dirty {
                s.config.mount_letter = self.mount_letter.trim().trim_end_matches(':').to_uppercase();
                s.config.mount_remote = self.mount_remote.trim().to_string();
                self.mount_dirty = false;
                any_config_change = true;
            }
            if self.library_dirty {
                s.config.backup_remote_path = self.bak_remote.trim().to_string();
                s.config.backup_local_path = self.bak_local.trim().to_string();
                self.library_dirty = false;
                any_config_change = true;
            }
            if self.settings_dirty {
                self.write_settings(&mut s);
                any_config_change = true;
            }
            if any_config_change {
                s.config.sanitize();
                s.save_config();
            }
            s.save_last_summary();
            s.save_app_logs();
        }
    }

    fn pull_unsaved_drafts_if_clean(&mut self, s: &SharedState) {
        if !self.auth_dirty {
            self.draft_remote = s.config.remote.clone();
            self.draft_root_id = s.config.root_folder_id.clone();
            self.draft_client_id = s.config.client_id.clone();
        }
        if !self.excludes_dirty {
            self.draft_excludes = s.excludes_text.clone();
        }
        if !self.library_dirty {
            self.bak_remote = s.config.backup_remote_path.clone();
            self.bak_local = s.config.backup_local_path.clone();
        }
        if !self.mount_dirty {
            self.mount_letter = if s.mount.running {
                s.mount.letter.clone()
            } else {
                s.config.mount_letter.clone()
            };
            self.mount_remote = if s.mount.running {
                s.mount.remote_path.clone()
            } else {
                s.config.mount_remote.clone()
            };
        }
        if !self.settings_dirty {
            self.draft_compare = normalize_compare(&s.config.compare_mode);
            self.draft_order_by = s.config.order_by.clone();
            self.draft_min_age = s.config.min_age_minutes;
            self.draft_watch = s.config.watch_folders;
            self.draft_transfers = s.config.transfers;
            self.draft_checkers = s.config.checkers;
            self.draft_chunk_mb = s.config.chunk_size_mb;
            self.draft_pacer_ms = s.config.pacer_min_sleep_ms;
            self.draft_tps = s.config.tps_limit;
            self.draft_bwlimit = s.config.bwlimit_mb;
            self.draft_quiet_hours = s.config.quiet_hours;
            self.draft_quiet_start = s.config.quiet_start_hour;
            self.draft_quiet_end = s.config.quiet_end_hour;
            self.draft_quiet_cap = s.config.quiet_bwlimit_mb;
            self.draft_metered = s.config.pause_on_metered;
            self.draft_pipeline = s.config.pipeline_folders;
            self.draft_hourly = s.schedule_enabled;
            self.draft_autostart = s.autostart_enabled;
            self.draft_resume = s.config.resume_on_launch;
            self.draft_notify = s.config.notify_on_complete;
            self.draft_awake = s.config.keep_awake;
        }
    }
}

impl eframe::App for DriveSyncApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.take_checked_rules();
        // Waits for a save that is still going, so neither change is lost.
        let picked = if self.rules_busy { None } else { self.picked_exclude.lock().unwrap().take() };
        if let Some(path) = picked {
            let rule = crate::config::rule_for_folder(&path, &self.state.lock().unwrap().config.folders);
            match rule {
                Ok(rule) => self.leave_out(ctx, &rule),
                Err(why) => self.toast("Nothing to leave out", why, ToastKind::Info),
            }
        }
        if let Some((is_sync_folder, lp)) = self.picked_folder.lock().unwrap().take() {
            if is_sync_folder {
                let added = {
                    let mut s = self.state.lock().unwrap();
                    if !s.config.folders.iter().any(|f| f.local_path.eq_ignore_ascii_case(&lp)) {
                        let leaf = std::path::Path::new(&lp)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("DriveRoot")
                            .to_string();
                        s.config.folders.push(FolderMapping {
                            enabled: true,
                            local_path: lp,
                            remote_path: format!("LaptopSync/{leaf}"),
                            archive_upload: false,
                        });
                        s.save_config();
                        true
                    } else {
                        false
                    }
                };
                if added {
                    self.watchers.lock().unwrap().reload(&self.state);
                }
            } else {
                self.bak_local = lp.clone();
                let mut s = self.state.lock().unwrap();
                s.config.backup_local_path = lp;
                s.save_config();
                self.library_dirty = false;
            }
        }

        let picked = self.picked_oauth_json.lock().unwrap().take();
        if let Some(json_path) = picked {
            let fname = json_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("credentials.json")
                .to_string();
            match fs::read_to_string(&json_path) {
                Ok(raw) => match parse_google_oauth_json(&raw) {
                    Ok((cid, csec, warn)) => {
                        self.draft_client_id = cid.clone();
                        self.draft_client_secret.clear();
                        self.auth_dirty = false;
                        let signed_in = {
                            let mut s = self.state.lock().unwrap();
                            let same = s.remotes.iter().any(|r| {
                                r.has_token && r.client_id == cid && r.name.eq_ignore_ascii_case(&sanitize_remote_name(&self.draft_remote))
                            });
                            s.config.remote = sanitize_remote_name(&self.draft_remote);
                            s.config.root_folder_id = self.draft_root_id.trim().to_string();
                            s.config.client_id = cid;
                            if !csec.is_empty() {
                                s.config.client_secret = csec;
                            }
                            s.config.use_custom_client = true;
                            s.auth_error.clear();
                            s.save_config();
                            s.add_log(
                                "info",
                                format!("Saved the Google client from {fname}."),
                            );
                            if let Some(ref w) = warn {
                                s.add_log("notice", w.clone());
                            }
                            same
                        };
                        // The file is only good for signing in, so that comes next by itself.
                        if signed_in {
                            self.toast("Already signed in", "This file is saved, and the account still works.", ToastKind::Ok);
                        } else {
                            self.start_custom_oauth_auth();
                        }
                        if let Some(w) = warn {
                            self.client_switch_status = format!("{} {w}", self.client_switch_status);
                        }
                    }
                    Err(e) => {
                        self.client_switch_status = e.clone();
                        self.state.lock().unwrap().push_toast("That is not a Google client file", e, ToastKind::Bad);
                    }
                },
                Err(e) => {
                    let msg = format!("Could not read {fname}: {e}");
                    self.client_switch_status = msg.clone();
                    self.state.lock().unwrap().push_toast("Import failed", msg, ToastKind::Bad);
                }
            }
        }

        if self.start_minimized && !self.applied_initial_minimize {
            self.applied_initial_minimize = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        if let Some(tray) = &mut self.tray {
            tray.sync_visuals(&self.state);
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            self.flush_dirty_to_state();
            let exit_now = self.state.lock().unwrap().request_exit;
            if !exit_now && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                crate::win::trim_memory();
            }
        }

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K)) {
            self.palette_open = !self.palette_open;
            self.palette_query.clear();
            self.palette_index = 0;
        }

        let (theme_str, request_focus, sync_running) = {
            let state_arc = self.state.clone();
            let mut s = state_arc.lock().unwrap();
            let focus = s.request_focus;
            s.request_focus = false;
            self.pull_unsaved_drafts_if_clean(&s);
            (
                s.config.theme.clone(),
                focus,
                s.sync.running,
            )
        };

        if request_focus {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        let p = self.style(ctx, ThemeKind::from_str(&theme_str));

        // The direction marks only drift while someone is looking at them.
        let flowing = self.motion && sync_running && self.tab == Tab::Dashboard && ctx.input(|i| i.focused);
        let wait = if flowing { 50 } else if sync_running { 450 } else { 1000 };
        ctx.request_repaint_after(Duration::from_millis(wait));

        egui::SidePanel::left("rail")
            .exact_width(RAIL)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::none().fill(p.rail).inner_margin(egui::Margin::symmetric(12.0, 16.0)))
            .show(ctx, |ui| self.draw_rail(ui, &p));
        egui::TopBottomPanel::top("header")
            .exact_height(88.0)
            .show_separator_line(false)
            .frame(egui::Frame::none().fill(p.ground).inner_margin(egui::Margin::symmetric(gutter(ctx.screen_rect().width() - RAIL), 0.0)))
            .show(ctx, |ui| self.draw_header(ui, &p));
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.ground))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.tab.label())
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.draw_page(ui, &p));
            });

        self.draw_toasts(ctx, &p);
        self.draw_modal(ctx, &p);
        self.draw_palette(ctx, &p);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_dirty_to_state();
    }
}

/// What the palette can run.
#[derive(Clone, Copy)]
enum Command {
    Open(Tab),
    Start,
    DryRun,
    Pause,
    Logs,
    Theme(ThemeKind),
}

impl DriveSyncApp {
    fn draw_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let left = gutter(ui.available_width());
        let width = ui.available_width() - 2.0 * left;
        let since = if self.motion { self.tab_since.elapsed().as_secs_f32() } else { f32::INFINITY };
        theme::start_page(ui.ctx(), since, if self.tab_down { 18.0 } else { -18.0 });
        egui::Frame::none().inner_margin(egui::Margin { left, right: left, top: 0.0, bottom: 24.0 }).show(ui, |ui| {
            ui.set_width(width);
            match self.tab {
                Tab::Dashboard => self.draw_dashboard(ui, p),
                Tab::Folders => self.draw_folders(ui, p),
                Tab::Drive => self.draw_drive(ui, p),
                Tab::Review => self.draw_review(ui, p),
                Tab::Logs => self.draw_logs(ui, p),
                Tab::Account => self.draw_account(ui, p),
                Tab::Settings => self.draw_settings(ui, p),
            }
        });
    }

    fn draw_rail(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (status, quota, online, metered) = {
            let s = self.state.lock().unwrap();
            (LogoStatus::of(&s), s.quota.clone(), s.network_online, s.network_metered)
        };
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::hover());
            let lift = if self.motion { self.start_instant.elapsed().as_secs_f32() * 4.0 } else { 0.0 };
            paint_vector_logo(ui.painter(), rect, status, lift);
            ui.label(RichText::new("DriveSync").font(display(20.0)).color(p.ink));
        });
        ui.add_space(20.0);

        ui.spacing_mut().item_spacing.y = 4.0;
        let picked = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0) as f32;
        let (a, b) = theme::stretch(ui.ctx(), Id::new("rail_highlight"), picked * 46.0, picked * 46.0 + 42.0);
        let at = ui.cursor().min;
        let highlight = Rect::from_min_max(at + vec2(0.0, a), at + vec2(ui.available_width(), b));
        ui.painter().rect_filled(highlight, Rounding::same(10.0), p.panel);
        for tab in Tab::ALL {
            if nav_item(ui, p, tab.icon(), tab.label(), self.tab == tab).clicked() {
                self.go(tab);
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if nav_item(ui, p, icon::INFO, "About", false).clicked() {
                self.modal = Some(Modal::About);
            }
            if nav_item(ui, p, icon::SEARCH, "Find   Ctrl K", false).clicked() {
                self.open_palette();
            }
            if quota.total > 0 {
                ui.add_space(12.0);
                egui::Frame::none().inner_margin(egui::Margin::symmetric(14.0, 0.0)).show(ui, |ui| {
                    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        let used = (quota.total - quota.free).max(quota.used);
                        progress_bar(ui, p, "quota", used as f32 / quota.total as f32, Tone::Arrived, 4.0);
                        let free = format!("{} free on Drive", format_bytes_short(quota.free as f64));
                        line(ui, &free, body(12.5), p.ink_2);
                    });
                });
            }
            if !online || metered {
                egui::Frame::none().inner_margin(egui::Margin::symmetric(14.0, 6.0)).show(ui, |ui| {
                    let (text, tone) = if online { ("Metered network", Tone::Moving) } else { ("Offline", Tone::Bad) };
                    ui.horizontal(|ui| theme::state_word(ui, p, icon::WARNING, text, tone));
                });
            }
        });
    }

    fn draw_header(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (title, detail, speed, running, resumable, failed) = {
            let s = self.state.lock().unwrap();
            let (title, detail) = match self.tab {
                Tab::Dashboard => dashboard::status_line(&s),
                other => (other.label(), String::new()),
            };
            (
                title,
                detail,
                if s.sync.running && s.sync.uploading_now > 0 { s.sync.current_speed } else { 0.0 },
                s.sync.running,
                s.checkpoint.resumable && !s.sync.running,
                !s.checkpoint.failed_files.is_empty() || !s.sync.failed_files.is_empty(),
            )
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if running {
                if button(ui, p, Btn::Plain, icon::PAUSE, "Pause").clicked() {
                    self.run_command(Command::Pause);
                }
            } else {
                let label = if resumable { "Resume" } else { "Start copying" };
                if button(ui, p, Btn::Go, icon::PLAY, label).clicked() {
                    self.run_command(Command::Start);
                }
                if resumable && button(ui, p, Btn::Plain, icon::REFRESH, "Start over").clicked() {
                    self.modal = Some(Modal::StartOver);
                }
                if button(ui, p, Btn::Plain, icon::EYE, "Dry run")
                    .on_hover_text("List what would be copied, without copying it")
                    .clicked()
                {
                    self.run_command(Command::DryRun);
                }
            }
            if failed && !running && button(ui, p, Btn::Plain, icon::UPLOAD, "Retry failed").clicked() {
                if let Err(e) = start_reupload(self.state.clone(), None) {
                    self.toast("Could not retry", e, ToastKind::Bad);
                }
            }
            if self.settings_dirty && button(ui, p, Btn::Plain, icon::SAVE, "Save settings").clicked() {
                self.save_settings();
            }
            if self.tab == Tab::Dashboard && speed > 0.0 {
                let shown = theme::drift(ui.ctx(), Id::new("speed"), speed as f32);
                ui.add_space(14.0);
                ui.label(RichText::new(format!("{}/s", format_bytes_short(shown as f64))).font(display(34.0)).color(p.moving));
            }
            if self.headline.0 != title {
                self.headline = (title, Instant::now());
            }
            let t = if self.motion { self.headline.1.elapsed().as_secs_f32() / 0.26 } else { 1.0 };
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| rise(ui, t, 10.0, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add_space(if detail.is_empty() { 27.0 } else { 15.0 });
                    line(ui, title, display(30.0), p.ink);
                    if !detail.is_empty() {
                        line(ui, &detail, body(14.0), p.ink_2);
                    }
                });
            }));
        });
    }

    fn open_palette(&mut self) {
        self.palette_open = true;
        self.palette_query.clear();
        self.palette_index = 0;
    }

    fn run_command(&mut self, command: Command) {
        match command {
            Command::Open(tab) => self.go(tab),
            Command::Start => start_sync(self.state.clone(), false, false, true),
            Command::DryRun => start_sync(self.state.clone(), true, false, true),
            Command::Pause => {
                let st = self.state.clone();
                thread::spawn(move || stop_sync(&st));
            }
            Command::Logs => open_logs_folder(&self.state),
            Command::Theme(kind) => self.save_theme(kind),
        }
    }

    fn draw_toasts(&self, ctx: &egui::Context, p: &Palette) {
        const LIFE: f32 = 6.0;
        let toasts = self.state.lock().unwrap().toasts.clone();
        let mut y = -20.0;
        for t in toasts.iter().rev() {
            let age = t.created.elapsed().as_secs_f32();
            if age >= LIFE {
                continue;
            }
            let shown = if self.motion { if age < 1.0 { theme::settle(age / 0.42) } else { theme::ease_out((LIFE - age) / 0.2) } } else { 1.0 };
            let place = glide(ctx, Id::new(("toast_y", t.id)), y);
            if age < 0.42 || shown < 1.0 {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f32((LIFE - 0.2 - age).max(0.02)));
            }
            let (mark, tone) = match t.kind {
                ToastKind::Ok => (icon::CHECK, Tone::Arrived),
                ToastKind::Bad => (icon::WARNING, Tone::Bad),
                ToastKind::Info => (icon::INFO, Tone::Moving),
            };
            let area = egui::Area::new(Id::new(("toast", t.id)))
                .order(Order::Tooltip)
                .interactable(false)
                .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0 + (1.0 - shown) * 60.0, place))
                .show(ctx, |ui| {
                    ui.multiply_opacity(shown.clamp(0.0, 1.0));
                    float_frame(ui, p).inner_margin(egui::Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
                        ui.set_width(300.0);
                        ui.horizontal_top(|ui| {
                            theme::glyph(ui, mark, 16.0, tone.ink(p));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(RichText::new(&t.title).font(semibold(14.0)).color(p.ink));
                                if !t.detail.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(&t.detail).font(body(13.0)).color(p.ink_2)).wrap());
                                }
                            });
                        });
                    });
                });
            y -= area.response.rect.height() + 10.0;
        }
    }

    /// Dims the page and shows `add` above it. Escape or a click outside closes it.
    fn overlay(ctx: &egui::Context, p: &Palette, id: &str, open: bool, top: Option<f32>, width: f32, add: impl FnOnce(&mut egui::Ui)) -> bool {
        let t = ctx.animate_bool_with_time(Id::new((id, "t")), open, ctx.style().animation_time);
        if t <= 0.0 {
            return false;
        }
        let screen = ctx.screen_rect();
        let outside = egui::Area::new(Id::new((id, "shade")))
            .order(Order::Foreground)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                ui.painter().rect_filled(screen, Rounding::ZERO, p.shade.gamma_multiply(t));
                ui.allocate_rect(screen, egui::Sense::click()).clicked()
            })
            .inner;
        let drop = (1.0 - theme::ease_out(t)) * 12.0;
        let (anchor, offset) = match top {
            Some(y) => (Align2::CENTER_TOP, vec2(0.0, y + drop)),
            None => (Align2::CENTER_CENTER, vec2(0.0, drop)),
        };
        let area = egui::Area::new(Id::new((id, "box"))).order(Order::Foreground).anchor(anchor, offset).show(ctx, |ui| {
            ui.multiply_opacity(theme::ease_out(t));
            if !open {
                ui.disable();
            }
            float_frame(ui, p).inner_margin(egui::Margin::same(24.0)).show(ui, |ui| {
                ui.set_width(width);
                add(ui);
            });
        });
        ctx.move_to_top(area.response.layer_id);
        open && (outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)))
    }

    fn draw_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if let Some(m) = self.modal {
            self.last_modal = m;
        }
        let open = self.modal.is_some();
        let mut close = false;
        let dismissed = Self::overlay(ctx, p, "modal", open, None, 440.0, |ui| {
            let (title, detail, action, kind) = match self.last_modal {
                Modal::Trash => (
                    format!("Move {} to the Drive trash?", theme::count(self.review_selected.len(), "item")),
                    "You can bring them back from the trash in Google Drive.",
                    "Move to trash",
                    Btn::Danger,
                ),
                Modal::StartOver => (
                    "Start over from the first folder?".to_string(),
                    "Every folder is checked again. Files already on Drive are skipped, not sent twice.",
                    "Start over",
                    Btn::Go,
                ),
                Modal::DriveOff => (
                    "Turn off the drive letter now?".to_string(),
                    "Files you pasted into it are still uploading. They are kept on this laptop, and each one starts again from the beginning when you turn the letter back on.",
                    "Turn off anyway",
                    Btn::Danger,
                ),
                Modal::About => return close = self.draw_about(ui, p),
            };
            ui.label(RichText::new(title).font(display(21.0)).color(p.ink));
            ui.add_space(4.0);
            note(ui, p, detail);
            ui.add_space(16.0);
            theme::row_from_right(ui, |ui| {
                if button(ui, p, kind, "", action).clicked() {
                    close = true;
                    match self.last_modal {
                        Modal::Trash => {
                            let paths: Vec<String> = self.review_selected.drain().collect();
                            if let Err(e) = try_begin_review_delete(self.state.clone(), paths) {
                                self.toast("Could not move to trash", e, ToastKind::Bad);
                            }
                        }
                        Modal::StartOver => start_sync(self.state.clone(), false, true, true),
                        Modal::DriveOff => crate::library::try_stop_mount(&self.state),
                        Modal::About => {}
                    }
                }
                close |= button(ui, p, Btn::Plain, "", "Cancel").clicked();
            });
        });
        if close || dismissed {
            self.modal = None;
        }
    }

    fn draw_about(&self, ui: &mut egui::Ui, p: &Palette) -> bool {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), egui::Sense::hover());
            paint_vector_logo(ui.painter(), r, LogoStatus::Idle, 0.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("DriveSync 2.0").font(display(23.0)).color(p.ink));
                ui.label(RichText::new("Made by Dikshant Chitara (~DC27)").color(p.ink_2));
            });
        });
        ui.add_space(8.0);
        note(ui, p, "Copies your folders to Google Drive, one way. It never deletes a Drive file unless you pick it yourself.");
        ui.add_space(4.0);
        note(ui, p, "Copyright 2026 DC27. Free for anyone to use. It may not be copied, changed, sold or passed off as someone else's work.");
        ui.add_space(4.0);
        ui.hyperlink_to("Source code on GitHub", "https://github.com/dikshantchitara/DriveSync");
        if ui.link("Software by others in this app, and its licenses").clicked() {
            let file = self.state.lock().unwrap().paths.base_dir.join("THIRD-PARTY.txt");
            if fs::write(&file, include_str!("../../THIRD-PARTY.txt")).is_ok() {
                crate::win::open_shell(&file.to_string_lossy());
            }
        }
        ui.add_space(12.0);
        theme::row_from_right(ui, |ui| button(ui, p, Btn::Plain, "", "Close").clicked())
    }

    fn draw_palette(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut all: Vec<(&str, String, Command)> =
            Tab::ALL.into_iter().map(|t| (t.icon(), t.label().to_string(), Command::Open(t))).collect();
        all.extend([
            (icon::PLAY, "Start or resume copying".to_string(), Command::Start),
            (icon::PAUSE, "Pause copying".to_string(), Command::Pause),
            (icon::EYE, "Dry run".to_string(), Command::DryRun),
            (icon::OPEN, "Open the logs folder".to_string(), Command::Logs),
            (icon::SETTINGS, "Night look".to_string(), Command::Theme(ThemeKind::Night)),
            (icon::SETTINGS, "Day look".to_string(), Command::Theme(ThemeKind::Day)),
        ]);
        let q = self.palette_query.trim().to_lowercase();
        all.retain(|(_, label, _)| label.to_lowercase().contains(&q));
        let open = self.palette_open;
        let mut chosen = None;
        let dismissed = Self::overlay(ctx, p, "palette", open, Some(96.0), 460.0, |ui| {
            // Taken before the text field, which would use the arrows to move its cursor.
            let (up, down, enter) = ui.input_mut(|i| {
                let none = egui::Modifiers::NONE;
                (
                    i.consume_key(none, egui::Key::ArrowUp),
                    i.consume_key(none, egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Enter),
                )
            });
            let last = all.len().saturating_sub(1);
            if down {
                self.palette_index += 1;
            }
            if up {
                self.palette_index = self.palette_index.saturating_sub(1);
            }
            self.palette_index = self.palette_index.min(last);
            let box_ = theme::search(ui, &mut self.palette_query, "Find a page or an action", f32::INFINITY);
            if box_.changed() {
                self.palette_index = 0;
            }
            if open {
                box_.request_focus();
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, (mark, label, command)) in all.iter().enumerate() {
                    let picked = i == self.palette_index;
                    if picked {
                        let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 42.0));
                        ui.painter().rect_filled(row, Rounding::same(10.0), p.raise);
                    }
                    let row = nav_item(ui, p, mark, label, picked);
                    if picked && (up || down) {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() || (picked && enter && open) {
                        chosen = Some(*command);
                    }
                }
                if all.is_empty() {
                    note(ui, p, "Nothing matches that.");
                }
            });
        });
        if dismissed || chosen.is_some() {
            self.palette_open = false;
        }
        if let Some(command) = chosen {
            self.run_command(command);
        }
    }
}

const RAIL: f32 = 216.0;

/// Side margin that keeps the page and its header on one centred column.
fn gutter(full: f32) -> f32 {
    ((full - 1180.0) / 2.0).max(28.0)
}

fn float_frame(ui: &egui::Ui, p: &Palette) -> egui::Frame {
    egui::Frame::none()
        .fill(p.panel)
        .stroke(egui::Stroke::new(1.0_f32, p.line))
        .rounding(Rounding::same(16.0))
        .shadow(ui.visuals().window_shadow)
}

/// Saves the exclude rules only if rclone accepts them. A rule it rejects would stop
/// every copy from starting, so the old file stays and the reason comes back.
fn store_rules(state: &AppHandle, draft: &str) -> Result<String, String> {
    let text = normalize_exclude_text(draft);
    let (path, rclone) = {
        let s = state.lock().unwrap();
        (s.paths.exclude_path.clone(), s.rclone_path.clone())
    };
    let trial = path.with_extension("checking");
    let failed = |e| format!("Could not save the exclude rules: {e}");
    let saved = fs::write(&trial, text.as_bytes())
        .map_err(failed)
        .and_then(|_| check_exclude_rules(&rclone, &trial))
        .and_then(|_| fs::rename(&trial, &path).map_err(failed));
    if let Err(e) = saved {
        let _ = fs::remove_file(&trial);
        return Err(e);
    }
    state.lock().unwrap().excludes_text = text.clone();
    Ok(text)
}

/// Opens a Windows file dialog off the UI thread and hands the answer back.
fn pick<T: Send + 'static>(ctx: &egui::Context, slot: &Arc<Mutex<Option<T>>>, ask: impl FnOnce() -> Option<T> + Send + 'static) {
    let (slot, ctx) = (slot.clone(), ctx.clone());
    thread::spawn(move || {
        if let Some(found) = ask() {
            *slot.lock().unwrap() = Some(found);
            ctx.request_repaint();
        }
    });
}

/// `D:\\Work\\site` becomes `site`.
fn leaf(path: &str) -> &str {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path)
}
