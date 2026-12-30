use crate::logo::{render_rgba, LogoStatus};
use crate::state::AppHandle;
use crate::win::{open_shell, show_and_focus_hwnd};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct TrayController {
    tray: TrayIcon,
    start_item: MenuItem,
    last_status: LogoStatus,
    last_tooltip: String,
    last_resumable: bool,
}

fn wake_window(state: &AppHandle, ctx_wakeup: &Arc<Mutex<Option<egui::Context>>>) {
    let hwnd = if let Ok(mut s) = state.lock() {
        s.request_focus = true;
        s.main_hwnd
    } else {
        0
    };
    show_and_focus_hwnd(hwnd);
    if let Some(c) = ctx_wakeup.lock().ok().and_then(|g| g.clone()) {
        c.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        c.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        c.send_viewport_cmd(egui::ViewportCommand::Focus);
        c.request_repaint();
    }
}

fn request_repaint(ctx_wakeup: &Arc<Mutex<Option<egui::Context>>>) {
    if let Some(c) = ctx_wakeup.lock().ok().and_then(|g| g.clone()) {
        c.request_repaint();
    }
}

impl TrayController {
    pub fn new(
        state: AppHandle,
        ctx_wakeup: Arc<Mutex<Option<egui::Context>>>,
    ) -> Result<Self, String> {
        let menu = Menu::new();
        let open_item = MenuItem::new("Open DriveSync Console", true, None);
        let start_item = MenuItem::new("Start sync", true, None);
        let fresh_item = MenuItem::new("Start over", true, None);
        let pause_item = MenuItem::new("Pause sync", true, None);
        let logs_item = MenuItem::new("Open Logs Folder", true, None);
        let exit_item = MenuItem::new("Exit DriveSync", true, None);

        let _ = menu.append(&open_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&start_item);
        let _ = menu.append(&fresh_item);
        let _ = menu.append(&pause_item);
        let _ = menu.append(&logs_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&exit_item);

        let rgba = render_rgba(32, LogoStatus::Idle);
        let icon = Icon::from_rgba(rgba, 32, 32).map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("DriveSync: Idle")
            .with_icon(icon)
            .build()
            .map_err(|e| e.to_string())?;

        // Register immediate event handlers so tray actions work even when the window is hidden
        let st_icon = state.clone();
        let cw_icon = ctx_wakeup.clone();
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if matches!(
                ev,
                TrayIconEvent::DoubleClick { .. }
                    | TrayIconEvent::Click {
                        button: tray_icon::MouseButton::Left,
                        ..
                    }
            ) {
                wake_window(&st_icon, &cw_icon);
            }
        }));

        let open_id: MenuId = open_item.id().clone();
        let start_id: MenuId = start_item.id().clone();
        let fresh_id: MenuId = fresh_item.id().clone();
        let pause_id: MenuId = pause_item.id().clone();
        let logs_id: MenuId = logs_item.id().clone();
        let exit_id: MenuId = exit_item.id().clone();

        let st_menu = state;
        let cw_menu = ctx_wakeup;
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            if ev.id == open_id {
                wake_window(&st_menu, &cw_menu);
            } else if ev.id == start_id || ev.id == fresh_id {
                let fresh = ev.id == fresh_id;
                let st = st_menu.clone();
                let cw = cw_menu.clone();
                let connected = st.lock().map(|s| s.is_connected()).unwrap_or(false);
                if !connected {
                    wake_window(&st, &cw);
                }
                thread::spawn(move || {
                    crate::rclone::start_sync(st, false, fresh, true);
                    request_repaint(&cw);
                });
            } else if ev.id == pause_id {
                let st = st_menu.clone();
                let cw = cw_menu.clone();
                thread::spawn(move || {
                    crate::rclone::stop_sync(&st);
                    request_repaint(&cw);
                });
            } else if ev.id == logs_id {
                if let Ok(s) = st_menu.lock() {
                    open_shell(&s.paths.logs_dir.to_string_lossy());
                }
            } else if ev.id == exit_id {
                let st = st_menu.clone();
                let cw = cw_menu.clone();
                thread::spawn(move || {
                    crate::rclone::shutdown_app(&st);
                    if let Some(c) = cw.lock().ok().and_then(|g| g.clone()) {
                        c.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        c.send_viewport_cmd(egui::ViewportCommand::Close);
                        c.request_repaint();
                    }
                    thread::sleep(Duration::from_millis(280));
                    std::process::exit(0);
                });
            }
        }));

        Ok(Self {
            tray,
            start_item,
            last_status: LogoStatus::Idle,
            last_tooltip: "DriveSync: Idle".into(),
            last_resumable: false,
        })
    }

    pub fn sync_visuals(&mut self, state: &AppHandle) {
        let (status, tooltip, resumable) = if let Ok(s) = state.lock() {
            let st = LogoStatus::of(&s);
            let tip = if s.sync.running {
                let pct = if s.sync.total_bytes > 0 {
                    ((s.sync.bytes as f64 * 100.0) / s.sync.total_bytes as f64).min(100.0)
                } else {
                    0.0
                };
                let spd = if s.sync.current_speed > 0.0 {
                    s.sync.current_speed
                } else {
                    s.sync.speed
                };
                format!(
                    "DriveSync: {:.1}% ({}/s)",
                    pct,
                    crate::config::format_bytes_short(spd)
                )
            } else if s.is_sending() {
                format!("DriveSync: sending ({}/s)", crate::config::format_bytes_short(s.upload_speed()))
            } else if s.sync.waiting_network {
                "DriveSync: Waiting for network".into()
            } else if s.checkpoint.resumable || s.user_hold {
                "DriveSync: Paused".into()
            } else {
                "DriveSync: Idle".into()
            };
            (st, tip, s.checkpoint.resumable && !s.sync.running)
        } else {
            return;
        };

        if status != self.last_status {
            self.last_status = status;
            let rgba = render_rgba(32, status);
            if let Ok(icon) = Icon::from_rgba(rgba, 32, 32) {
                let _ = self.tray.set_icon(Some(icon));
            }
        }

        if tooltip != self.last_tooltip {
            self.last_tooltip = tooltip.clone();
            let truncated: String = tooltip.chars().take(63).collect();
            let _ = self.tray.set_tooltip(Some(&truncated));
        }

        if resumable != self.last_resumable {
            self.last_resumable = resumable;
            self.start_item
                .set_text(if resumable { "Resume sync" } else { "Start sync" });
        }
    }
}
