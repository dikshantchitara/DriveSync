use super::{pick, DriveSyncApp};
use crate::config::{format_bytes_short, sanitize_remote_name};
use crate::rclone::{
    check_storage, disconnect_remote, kill_active_auth_proc, run_rclone_auth_flow,
    select_remote,
};
use crate::state::{run_task, ToastKind};
use crate::theme::{self, 
    body, button, display, field, heading, icon, line, note, notice, pair, panel, progress_bar, setting,
    semibold, state_word, wait_button, Btn, Palette, Tone,
};
use crate::win::open_shell;
use eframe::egui;
use egui::{Align, Layout, RichText, TextEdit};
use std::thread;

impl DriveSyncApp {
    pub(super) fn start_custom_oauth_auth(&mut self) {
        let name = sanitize_remote_name(&self.draft_remote);
        let root_id = self.draft_root_id.trim().to_string();
        let draft_cid = self.draft_client_id.trim().to_string();
        let draft_csec = self.draft_client_secret.trim().to_string();

        let (cid, csec) = {
            let mut s = self.state.lock().unwrap();
            let final_cid = if !draft_cid.is_empty() {
                draft_cid
            } else {
                s.config.client_id.trim().to_string()
            };
            let final_csec = if !draft_csec.is_empty() {
                draft_csec
            } else {
                s.config.client_secret.trim().to_string()
            };
            if final_cid.is_empty() || final_csec.is_empty() {
                let msg = "Follow the steps on this page first. They end with a file from Google that DriveSync needs to sign in.";
                s.auth_error = msg.into();
                self.client_switch_status = msg.into();
                return;
            }
            if s.copy_blocks_sign_in(&name, &final_cid) {
                let msg = "The running copy uses another account or client. Press Pause, then Sign in.";
                s.auth_error = msg.into();
                s.push_toast("Pause the copy first", msg, ToastKind::Bad);
                return;
            }
            s.config.remote = name.clone();
            s.config.root_folder_id = root_id.clone();
            s.config.client_id = final_cid.clone();
            s.config.client_secret = final_csec.clone();
            s.config.use_custom_client = true;
            s.auth_error.clear();
            s.save_config();
            (final_cid, final_csec)
        };

        self.draft_client_id = cid.clone();
        self.draft_client_secret.clear();
        self.auth_dirty = false;
        self.client_switch_status.clear();
        self.toast("Opening Google in your browser", "Pick your account there and allow access.", ToastKind::Ok);
        let st = self.state.clone();
        thread::spawn(move || run_rclone_auth_flow(st, name, true, cid, csec, root_id));
    }

    pub(super) fn draw_account(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (url, error) = {
            let s = self.state.lock().unwrap();
            (s.pending_auth_url.clone(), s.auth_error.clone())
        };
        if !url.is_empty() {
            notice(ui, p, Tone::Moving, "Finish signing in to Google in your browser", "", |ui| {
                if button(ui, p, Btn::Plain, "", "Cancel").clicked() {
                    kill_active_auth_proc(&self.state);
                    let mut s = self.state.lock().unwrap();
                    s.pending_auth_url.clear();
                    s.auth_error = "Sign-in was cancelled.".into();
                }
                if button(ui, p, Btn::Plain, icon::COPY, "Copy link").clicked() {
                    ui.ctx().copy_text(url.clone());
                    self.toast("Link copied", "Paste it into any browser on this laptop.", ToastKind::Ok);
                }
                if button(ui, p, Btn::Plain, icon::LINK, "Open sign-in page").clicked() {
                    open_shell(&url);
                }
            });
            ui.add_space(8.0);
        } else if !error.is_empty() {
            notice(ui, p, Tone::Bad, "Google sign-in needs attention", &error, |_| {});
            ui.add_space(8.0);
        }
        if self.state.lock().unwrap().config.client_id.trim().is_empty() {
            panel(ui, p, |ui| self.draw_first_steps(ui, p));
            ui.add_space(8.0);
        }
        pair(ui, p, self, "account", |a, ui| a.draw_current(ui, p), |a, ui| a.draw_storage(ui, p));
        ui.add_space(8.0);
        panel(ui, p, |ui| self.draw_remotes(ui, p));
        ui.add_space(8.0);
        panel(ui, p, |ui| self.draw_client(ui, p));
    }

    /// Google only lets an app into a Drive through a client, and rclone's public one is
    /// being shut down. Each person makes their own, once.
    fn draw_first_steps(&mut self, ui: &mut egui::Ui, p: &Palette) {
        heading(ui, p, "Connect your Google Drive");
        note(ui, p, "Google asks for this once. It takes about ten minutes, costs nothing, and keeps your files between you and Google.");
        ui.add_space(8.0);
        const STEPS: [(&str, &str, &str, &str); 4] = [
            ("Make a project", "Any name will do, such as DriveSync.", "Open", "https://console.cloud.google.com/projectcreate"),
            ("Turn on the Drive API", "Press Enable on the page that opens.", "Open", "https://console.cloud.google.com/apis/library/drive.googleapis.com"),
            (
                "Set up the sign-in page",
                "Pick External and fill in the names it asks for. Then open Audience and press Publish app, or Google signs you out every 7 days.",
                "Open",
                "https://console.cloud.google.com/auth/overview",
            ),
            ("Make the client", "Pick Desktop app as the type, press Create, then Download JSON.", "Open", "https://console.cloud.google.com/auth/clients/create"),
        ];
        for (i, (title, help, open, url)) in STEPS.iter().enumerate() {
            setting(ui, p, &format!("{}. {title}", i + 1), help, |ui| {
                if button(ui, p, Btn::Plain, icon::LINK, open).clicked() {
                    open_shell(url);
                }
            });
        }
        setting(ui, p, "5. Upload that file", "It is saved, and Google's sign-in opens. If Google says the app is not verified, press Advanced and go on: it is your own. You stay signed in from then on.", |ui| {
            if button(ui, p, Btn::Go, icon::OPEN, "Upload JSON file").clicked() {
                self.pick_client_file(ui.ctx());
            }
        });
    }

    fn pick_client_file(&self, ctx: &egui::Context) {
        pick(ctx, &self.picked_oauth_json, || {
            rfd::FileDialog::new().add_filter("Google client JSON", &["json"]).pick_file()
        });
    }

    fn draw_current(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (connected, active, own_client, signed_in_at, needed, waiting) = {
            let s = self.state.lock().unwrap();
            let r = s.remotes.iter().find(|r| r.name.eq_ignore_ascii_case(&s.config.remote));
            (s.is_connected(), s.config.remote.clone(), r.map(|r| r.has_custom_client).unwrap_or(false), s.config.signed_in_at.clone(), s.needs_sign_in(), s.active_auth_pid.is_some())
        };
        // "Add another" has a new account waiting in the fields below.
        let needed = needed || self.auth_dirty;
        let last = if signed_in_at.is_empty() { String::new() } else { format!(" Last signed in on {signed_in_at}.") };
        heading(ui, p, "Copying to");
        line(ui, if connected { &active } else { "No account yet" }, display(30.0), p.ink);
        note(
            ui,
            p,
            if !connected {
                "Sign in once. DriveSync keeps the access on this laptop.".to_string()
            } else if own_client && needed {
                "Sign in to carry on with this account.".to_string()
            } else if own_client {
                format!("Connected. You stay signed in on this laptop.{last}")
            } else {
                "Signed in with rclone's shared client, which stops working during 2026. Add your own below and sign in again.".to_string()
            }
            .as_str(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if needed && wait_button(ui, p, Btn::Go, icon::PERSON, "Sign in", "Waiting for Google", waiting).clicked() {
                self.start_custom_oauth_auth();
            }
            if button(ui, p, Btn::Plain, icon::CLOUD, "Open Drive").clicked() {
                open_shell("https://drive.google.com/drive/my-drive");
            }
        });
        if !self.client_switch_status.is_empty() {
            note(ui, p, &self.client_switch_status);
        }
    }

    fn draw_storage(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (q, at, busy) = {
            let s = self.state.lock().unwrap();
            (s.quota.clone(), s.quota_at.clone(), s.busy.contains("storage"))
        };
        heading(ui, p, "Drive storage");
        if q.total <= 0 {
            note(ui, p, "Google has not reported the storage yet.");
        } else {
            let used = (q.total - q.free).max(q.used);
            line(ui, &format!("{} free", format_bytes_short(q.free as f64)), display(30.0), p.ink);
            note(ui, p, &format!(
                "{} used of {}, with {} in the trash.",
                format_bytes_short(used as f64),
                format_bytes_short(q.total as f64),
                format_bytes_short(q.trashed as f64)
            ));
            ui.add_space(4.0);
            progress_bar(ui, p, "account_quota", used as f32 / q.total as f32, Tone::Arrived, 8.0);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.set_min_height(38.0);
            if wait_button(ui, p, Btn::Plain, icon::REFRESH, "Check again", "Checking", busy).clicked() {
                run_task(&self.state, "storage", check_storage);
            }
            if !at.is_empty() {
                ui.label(RichText::new(format!("Checked at {at}")).font(body(13.0)).color(p.muted));
            }
        });
    }

    fn draw_remotes(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (remotes, active, busy) = {
            let s = self.state.lock().unwrap();
            (s.remotes.clone(), s.config.remote.clone(), s.busy.clone())
        };
        theme::title_row(ui, p, "Accounts on this laptop", |ui| {
            if button(ui, p, Btn::Plain, icon::ADD, "Add another").clicked() {
                let free = (2..).map(|n| format!("gdrive{n}")).find(|n| !remotes.iter().any(|r| r.name.eq_ignore_ascii_case(n)));
                self.draft_remote = free.unwrap_or_default();
                self.auth_dirty = true;
                self.client_switch_status = format!("Press Sign in to connect '{}'.", self.draft_remote);
            }
        });
        if remotes.is_empty() {
            note(ui, p, "None yet.");
        }
        for r in &remotes {
            let current = r.name.eq_ignore_ascii_case(&active);
            ui.horizontal(|ui| {
                ui.set_min_height(44.0);
                ui.label(RichText::new(&r.name).font(semibold(14.5)).color(p.ink));
                ui.add_space(12.0);
                if !r.has_token {
                    state_word(ui, p, icon::WARNING, "Needs sign-in", Tone::Bad);
                } else if current {
                    state_word(ui, p, icon::CHECK, "In use", Tone::Arrived);
                }
                ui.label(RichText::new(if r.has_custom_client { "Own client" } else { "Shared client" }).font(body(13.0)).color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (off, swap) = (format!("disconnect {}", r.name), format!("use {}", r.name));
                    if wait_button(ui, p, Btn::Plain, "", "Disconnect", "Disconnecting", busy.contains(&off)).clicked() {
                        let name = r.name.clone();
                        run_task(&self.state, &off, move |st| disconnect_remote(st, &name));
                    }
                    if (!current || busy.contains(&swap)) && wait_button(ui, p, Btn::Plain, "", "Use this one", "Changing", busy.contains(&swap)).clicked() {
                        self.draft_remote = r.name.clone();
                        self.draft_root_id = r.root_folder_id.clone();
                        if !r.client_id.is_empty() {
                            self.draft_client_id = r.client_id.clone();
                        }
                        self.draft_client_secret.clear();
                        self.auth_dirty = false;
                        let name = r.name.clone();
                        run_task(&self.state, &swap, move |st| select_remote(st, &name));
                    }
                });
            });
        }
    }

    fn draw_client(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let has_secret = !self.state.lock().unwrap().config.client_secret.is_empty();
        theme::title_row(ui, p, "Your Google client", |ui| {
            if button(ui, p, Btn::Plain, icon::OPEN, "Upload JSON file").clicked() {
                self.pick_client_file(ui.ctx());
            }
        });
        note(ui, p, "Upload the file from Google to sign in, or type the values. They are saved on this laptop, so you sign in only once.");
        ui.add_space(4.0);
        let secret_hint = if has_secret { "Saved. Type to replace it." } else { "Client secret" };
        let mut touched = false;
        let mut left_field = false;
        ui.columns(2, |cols| {
            let fields: [(usize, &str, &mut String, &str, bool); 4] = [
                (0, "Client id", &mut self.draft_client_id, "apps.googleusercontent.com", false),
                (1, "Client secret", &mut self.draft_client_secret, secret_hint, true),
                (0, "Account name", &mut self.draft_remote, "gdrive", false),
                (1, "Drive folder id", &mut self.draft_root_id, "Blank uses My Drive", false),
            ];
            for (col, label, value, hint, hidden) in fields {
                let edit = TextEdit::singleline(value).hint_text(hint).password(hidden).desired_width(f32::INFINITY);
                let r = field(&mut cols[col], p, label, edit);
                touched |= r.changed();
                left_field |= r.lost_focus();
            }
        });
        self.auth_dirty |= touched;
        if left_field && self.auth_dirty {
            self.flush_dirty_to_state();
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if button(ui, p, Btn::Plain, icon::SAVE, "Save client").clicked() {
                self.draft_remote = sanitize_remote_name(&self.draft_remote);
                self.auth_dirty = true;
                self.flush_dirty_to_state();
                self.draft_client_secret.clear();
                self.toast("Client saved", "Kept in config.json on this laptop.", ToastKind::Ok);
            }
            if button(ui, p, Btn::Plain, icon::LINK, "Google Cloud Console").clicked() {
                open_shell("https://console.cloud.google.com/apis/credentials");
            }
            if button(ui, p, Btn::Plain, icon::LINK, "How to make one").clicked() {
                open_shell("https://rclone.org/drive/#making-your-own-client-id");
            }
        });
    }
}
