#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod changes;
mod config;
mod fonts;
mod install;
mod ipc;
mod library;
mod logo;
mod rclone;
mod review;
mod state;
#[cfg(test)]
mod sync_tests;
mod theme;
mod tray;
mod ui;
mod update;
mod watcher;
mod win;

use crate::config::{ensure_exclude_file, AppConfig, AppPaths};
use crate::library::{refresh_mount_state, try_auto_mount_on_launch};
use crate::rclone::{adopt_live_copy, refresh_accounts_and_quota, start_sync};
use crate::state::{rotate_logs, AppHandle, SharedState};
use crate::tray::TrayController;
use crate::ui::DriveSyncApp;
use crate::watcher::FolderWatcherManager;
use crate::win::{
    current_ram_mb, is_autostart_enabled, is_metered_connection, is_network_online,
    is_scheduled_task_enabled, rclone_processes_ram_and_pids, resolve_rclone_path,
    SingleInstanceGuard,
};
use chrono::Local;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

fn install_panic_hook(crash_log: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&crash_log) {
            let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
            let bt = std::backtrace::Backtrace::force_capture();
            let _ = writeln!(f, "[{ts}] PANIC: {info}\n{bt}\n");
        }
        prev(info);
    }));
}

fn start_telemetry_thread(state: AppHandle) {
    let mut awake = false;
    thread::spawn(move || loop {
        let app_ram = current_ram_mb();
        let (rclone_ram, _) = rclone_processes_ram_and_pids();
        let online = is_network_online();
        let metered = online && is_metered_connection();
        refresh_mount_state(&state, false);
        changes::measure(&state);
        let busy;

        {
            let mut s = state.lock().unwrap();
            if s.shutting_down {
                break;
            }
            {
                s.app_ram_mb = app_ram;
                s.rclone_ram_mb = rclone_ram;
                s.network_online = online;
                s.network_metered = metered;
                s.toasts
                    .retain(|t| t.created.elapsed() < Duration::from_secs(6));
                s.chart_speed();
                busy = s.is_sending();
                if awake != (busy && s.config.keep_awake) {
                    awake = !awake;
                    win::keep_awake(awake);
                }
            }
        }
        thread::sleep(Duration::from_secs(if busy { 1 } else { 2 }));
    });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let headless = args.iter().any(|a| a.eq_ignore_ascii_case("--headless"));
    let minimized = args.iter().any(|a| a.eq_ignore_ascii_case("--minimized"));
    let sync_now = args.iter().any(|a| a.eq_ignore_ascii_case("--sync-now"));
    let preview_ui = args.iter().any(|a| a.eq_ignore_ascii_case("--preview-ui"));

    if install::is_setup() {
        return install::set_up();
    }
    if args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall")) {
        return install::uninstall();
    }

    let _mutex_guard = if preview_ui {
        None
    } else {
        match SingleInstanceGuard::acquire("Local\\DriveSync_v2_Mutex") {
            Some(g) => Some(g),
            None => {
                if sync_now {
                    ipc::post_local("/api/sync/start", r#"{"dryRun":false,"automatic":true}"#);
                } else if !headless && !minimized {
                    ipc::post_local("/api/focus", "{}");
                }
                return;
            }
        }
    };

    let paths = AppPaths::resolve();
    let crash_log = paths.logs_dir.join("rust_crash.log");
    install_panic_hook(crash_log.clone());

    rclone::init_rc_password(&paths.logs_dir);
    let rclone_path = resolve_rclone_path(&paths);
    let cfg = AppConfig::load(&paths.config_path);
    ensure_exclude_file(&paths.exclude_path);
    rotate_logs(&paths.logs_dir, &paths.session_log_path);

    let mut shared = SharedState::new(paths, rclone_path.clone(), cfg);
    shared.preview_ui = preview_ui;
    shared.load_app_logs();
    shared.load_last_summary();
    shared.load_history();
    shared.load_checkpoint();
    shared.schedule_enabled = is_scheduled_task_enabled();
    shared.autostart_enabled = is_autostart_enabled();
    shared.add_log(
        "info",
        format!("DriveSync Rust host started (rclone: {rclone_path})"),
    );

    let state = Arc::new(Mutex::new(shared));
    let watchers = Arc::new(Mutex::new(FolderWatcherManager::new()));
    watchers.lock().unwrap().reload(&state);

    let edited = state.clone();
    thread::spawn(move || changes::catch_up(&edited));

    start_telemetry_thread(state.clone());

    let ctx_wakeup: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    if !preview_ui {
        ipc::start_ipc_server(state.clone(), ctx_wakeup.clone());

        let st_acc = state.clone();
        thread::spawn(move || refresh_accounts_and_quota(st_acc));

        let st_mnt = state.clone();
        thread::spawn(move || {
            refresh_mount_state(&st_mnt, true);
            try_auto_mount_on_launch(st_mnt);
        });

        let st_adopt = state.clone();
        thread::spawn(move || {
            if adopt_live_copy(st_adopt.clone()) {
                return;
            }
            let (blocked, should_auto, current_local, is_sync_now) = {
                let mut s = st_adopt.lock().unwrap();
                let b = s.auto_start_blocked();
                if b && !s.hold_noted {
                    s.hold_noted = true;
                    s.add_log("info", "Staying paused until you press Resume.");
                }
                let auto = !b
                    && (sync_now
                        || (s.config.resume_on_launch
                            && s.checkpoint.resumable
                            && !s.checkpoint.dry_run));
                (b, auto, s.checkpoint.current_local.clone(), sync_now)
            };
            if !blocked && should_auto {
                thread::sleep(Duration::from_millis(if is_sync_now { 500 } else { 1500 }));
                if st_adopt.lock().unwrap().auto_start_blocked() {
                    return;
                }
                if !is_sync_now {
                    let place = if current_local.is_empty() {
                        "the last folder"
                    } else {
                        &current_local
                    };
                    st_adopt.lock().unwrap().add_log(
                        "info",
                        format!("Continuing the unfinished copy from {place}."),
                    );
                }
                start_sync(st_adopt, false, false, false);
            }
        });
    }

    if preview_ui && sync_now {
        let st = state.clone();
        thread::spawn(move || {
            refresh_accounts_and_quota(st.clone());
            start_sync(st, false, true, true);
        });
    }

    let tray = if preview_ui {
        None
    } else {
        TrayController::new(state.clone(), ctx_wakeup.clone()).ok()
    };

    if headless {
        run_headless_loop(state, tray);
        return;
    }

    let start_minimized = (minimized || sync_now) && !preview_ui;
    let first_tab = args
        .iter()
        .position(|a| a == "--tab")
        .and_then(|i| ui::Tab::from_name(args.get(i + 1)?))
        .unwrap_or(ui::Tab::Dashboard);
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DriveSync")
            .with_inner_size([1280.0, 840.0])
            .with_min_inner_size([960.0, 640.0])
            .with_icon(logo::egui_icon_data()),
        ..Default::default()
    };

    let st_ui = state.clone();
    let wt_ui = watchers.clone();
    let cw_ui = ctx_wakeup.clone();
    if let Err(err) = eframe::run_native(
        "DriveSync",
        native_options,
        Box::new(move |cc| {
            fonts::install_windows_fonts(&cc.egui_ctx);
            Ok(Box::new(DriveSyncApp::new(
                cc,
                st_ui,
                wt_ui,
                tray,
                cw_ui,
                start_minimized,
                first_tab,
            )))
        }),
    ) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&crash_log) {
            let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(f, "[{ts}] eframe error: {err}");
        }
    }
}

fn run_headless_loop(state: Arc<Mutex<SharedState>>, mut tray: Option<TrayController>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
    loop {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if let Some(t) = &mut tray {
            t.sync_visuals(&state);
        }
        if state.lock().unwrap().request_exit {
            break;
        }
        thread::sleep(Duration::from_millis(120));
    }
}
