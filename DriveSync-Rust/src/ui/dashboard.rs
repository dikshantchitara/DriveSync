use super::{leaf, ActivityTab, DriveSyncApp, Tab};
use crate::config::{format_bytes_short, format_eta, FolderMapping};
use crate::library::pending_note;
use crate::rclone::{start_one_folder, start_reupload};
use crate::state::{MountState, SharedState, SyncCheckpoint, SyncStatus, ToastKind};
use crate::theme::{
    self, body, button, file_thread, glyph, heading, icon, icon_button, lane_row, line,
    note, notice, panel, semibold, Btn, Lane, LaneRow, Palette, Tone,
};
use crate::win::open_shell;
use eframe::egui;
use egui::{vec2, Align, Id, Layout, RichText};
use std::mem::take;

const FILES_SHOWN: usize = 5;
const ACTIVITY_SHOWN: usize = 200;

/// What the dashboard needs, copied out so the lock is held only briefly.
struct View {
    connected: bool,
    auth_error: String,
    stopped_why: String,
    remote: String,
    sync: SyncStatus,
    folders: Vec<(FolderMapping, Lane, String)>,
    failed: Vec<String>,
    retry: crate::state::RetryState,
    mount: MountState,
    /// Edited files being sent, waiting, and sent since the app opened.
    edits: (usize, usize, usize),
}

impl View {
    fn read(s: &mut SharedState) -> Self {
        // The name lists can hold hundreds of entries and this runs every frame.
        let (skipped, uploaded) = (take(&mut s.sync.skipped_files), take(&mut s.sync.uploaded_files));
        let sync = s.sync.clone();
        (s.sync.skipped_files, s.sync.uploaded_files) = (skipped, uploaded);
        let mut failed = s.checkpoint.failed_files.clone();
        for f in &s.sync.failed_files {
            if !f.is_empty() && !failed.iter().any(|k| k == f || k.ends_with(&format!("|{f}"))) {
                failed.push(f.clone());
            }
        }
        // The next folder is copied early, beside the current one.
        let early = if s.side_rclone_pid.is_some() { s.side_folder_key.clone() } else { String::new() };
        let folders = s
            .config
            .folders
            .iter()
            .map(|f| {
                let (lane, text) = lane_of(f, &sync, &s.checkpoint, &failed, &early);
                (f.clone(), lane, text)
            })
            .collect();
        View {
            connected: s.is_connected(),
            auth_error: s.auth_error.clone(),
            stopped_why: stopped_why(s),
            remote: s.config.remote.clone(),
            folders,
            failed,
            retry: s.retry.clone(),
            mount: s.mount.clone(),
            edits: (s.changes.sending, s.changes.waiting(), s.changes.sent.len()),
            sync,
        }
    }
}

fn lane_of(f: &FolderMapping, sync: &SyncStatus, cp: &SyncCheckpoint, failed: &[String], early: &str) -> (Lane, String) {
    if !f.enabled {
        return (Lane::Off, "Switched off".into());
    }
    let here = sync.current_local.eq_ignore_ascii_case(&f.local_path);
    if sync.running && here && !cp.done_contains(&f.key()) {
        let sent = if sync.folder_total_bytes > 0 {
            sync.folder_bytes as f32 / sync.folder_total_bytes as f32
        } else {
            0.0
        };
        let text = if sync.waiting_network {
            "Waiting for the connection".into()
        } else if sync.folder_total_bytes > 0 {
            format!("{} of {}", format_bytes_short(sync.folder_bytes as f64), format_bytes_short(sync.folder_total_bytes as f64))
        } else {
            "Comparing with Drive".into()
        };
        return (Lane::Moving(sent), text);
    }
    if sync.running && early.eq_ignore_ascii_case(&f.key()) && !cp.done_contains(early) {
        return (Lane::Moving(0.0), "Being copied".into());
    }
    let prefix = format!("{}|", f.local_path).to_ascii_lowercase();
    let lost = failed.iter().filter(|k| k.to_ascii_lowercase().starts_with(&prefix)).count();
    if lost > 0 {
        return (Lane::Trouble, format!("{} did not upload", theme::count(lost, "file")));
    }
    if cp.done_contains(&f.key()) || (sync.last_completed && !sync.running && !cp.resumable) {
        return (Lane::Arrived, "On Drive".into());
    }
    if cp.resumable && !sync.running && cp.current_local.eq_ignore_ascii_case(&f.local_path) {
        return (Lane::Held, "Paused here".into());
    }
    (Lane::Waiting, "Not copied yet".into())
}

impl DriveSyncApp {
    pub(super) fn draw_dashboard(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let v = View::read(&mut self.state.lock().unwrap());

        if !v.connected || !v.auth_error.is_empty() {
            let detail = if v.auth_error.is_empty() { "DriveSync needs a Google account to copy to." } else { &v.auth_error };
            notice(ui, p, Tone::Bad, "Google Drive is not connected", detail, |ui| {
                if button(ui, p, Btn::Plain, icon::PERSON, "Open Account").clicked() {
                    self.go(Tab::Account);
                }
            });
            ui.add_space(8.0);
        }

        if !v.stopped_why.is_empty() {
            notice(ui, p, Tone::Bad, "Copying stopped", &v.stopped_why, |ui| {
                if v.stopped_why.contains("exclude rule") && button(ui, p, Btn::Plain, icon::FOLDER, "Fix the rule").clicked() {
                    self.go(Tab::Folders);
                }
            });
            ui.add_space(8.0);
        }
        panel(ui, p, |ui| self.draw_crossing(ui, p, &v));
        if v.sync.running || v.sync.elapsed_time > 0.0 {
            ui.add_space(8.0);
            theme::arrive(ui, |ui| self.draw_figures(ui, p, &v.sync));
        }

        if !v.mount.pending.is_empty() {
            ui.add_space(8.0);
            panel(ui, p, |ui| draw_pending(ui, p, &v.mount));
        }
        if !v.failed.is_empty() {
            ui.add_space(8.0);
            panel(ui, p, |ui| self.draw_failed(ui, p, &v));
        }
        if v.sync.speed_history.len() > 1 {
            ui.add_space(8.0);
            panel(ui, p, |ui| {
                heading(ui, p, "Upload speed");
                ui.add_space(6.0);
                theme::speed_chart(ui, p, &v.sync.speed_history, 120.0);
            });
        }
        ui.add_space(8.0);
        panel(ui, p, |ui| self.draw_activity(ui, p, &v.sync, v.edits.2));
    }

    fn draw_crossing(&mut self, ui: &mut egui::Ui, p: &Palette, v: &View) {
        let width = ui.available_width();
        let (l, r) = theme::banks(width - theme::LANE_ACTIONS);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (w, mark, text) in [
                (width - theme::LANE_ACTIONS - r, icon::LAPTOP, "This laptop".to_string()),
                (r + theme::LANE_ACTIONS, icon::CLOUD, if v.connected { format!("Google Drive ({})", v.remote) } else { "Google Drive".into() }),
            ] {
                ui.allocate_ui_with_layout(vec2(w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(w);
                    glyph(ui, mark, 17.0, p.moving);
                    ui.add_space(10.0);
                    line(ui, &text, semibold(14.0), p.ink);
                });
            }
        });
        let _ = l;
        ui.add_space(4.0);
        if v.folders.is_empty() {
            ui.add_space(8.0);
            note(ui, p, "No folders yet. Add the first one you want kept safe on Drive.");
            ui.add_space(4.0);
            if button(ui, p, Btn::Plain, icon::FOLDER, "Choose folders").clicked() {
                self.go(Tab::Folders);
            }
            return;
        }
        let since = self.start_instant.elapsed().as_secs_f32();
        let flow = if self.motion && v.sync.running { since } else { 0.0 };
        for (i, (f, lane, text)) in v.folders.iter().enumerate() {
            // The lanes draw themselves once, when the app opens.
            let reveal = if self.motion { (since - 0.15 - i as f32 * 0.06) / 0.5 } else { 1.0 };
            if reveal < 1.0 {
                ui.ctx().request_repaint();
            }
            let row = LaneRow {
                id: Id::new(("lane", &f.local_path)),
                name: leaf(&f.local_path),
                path: &f.local_path,
                drive: &f.remote_path,
                state: text,
                lane: *lane,
                flow,
                reveal: reveal.clamp(0.0, 1.0),
            };
            lane_row(ui, p, row, |ui| {
                if icon_button(ui, p, icon::OPEN, "Open this folder").clicked() {
                    open_shell(&f.local_path);
                }
                ui.add_enabled_ui(!v.sync.running, |ui| {
                    if icon_button(ui, p, icon::PLAY, "Copy only this folder now").clicked() {
                        if let Err(e) = start_one_folder(self.state.clone(), &f.local_path) {
                            self.toast("Could not start", e, ToastKind::Bad);
                        }
                    }
                });
            });
            if v.sync.current_local.eq_ignore_ascii_case(&f.local_path) && matches!(lane, Lane::Moving(_)) {
                self.draw_files(ui, p, &v.sync);
            }
        }
        if !v.sync.running {
            self.threads.clear();
        }
        let (sending, waiting, _) = v.edits;
        let open = ui.ctx().animate_bool_with_time(Id::new("edits"), sending + waiting > 0, ui.style().animation_time);
        if open > 0.0 {
            let text = match (sending, waiting) {
                (0, 0) => "Edited files are on Drive".into(),
                (0, n) => format!("{} waiting for a quiet moment", theme::count(n, "edited file")),
                (n, _) => format!("Replacing {} on Drive", theme::count(n, "edited file")),
            };
            ui.add_space(8.0 * open);
            ui.scope(|ui| {
                ui.multiply_opacity(open);
                ui.horizontal(|ui| theme::state_word(ui, p, icon::UPLOAD, &text, if sending + waiting > 0 { Tone::Moving } else { Tone::Arrived }));
            });
        }
    }

    fn draw_files(&mut self, ui: &mut egui::Ui, p: &Palette, s: &SyncStatus) {
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 2.0;
        let all = s.transferring.len();
        let shown = if self.show_all_files { all } else { all.min(FILES_SHOWN) };
        let now: Vec<_> = s
            .transferring
            .iter()
            .map(|t| {
                let done = if t.size > 0 { t.bytes as f32 / t.size as f32 } else { t.percentage as f32 / 100.0 };
                let detail = format!("{} of {}", format_bytes_short(t.bytes as f64), format_bytes_short(t.size as f64));
                (t.name.clone(), done.clamp(0.0, 1.0), detail)
            })
            .collect();
        theme::threads(ui, p, &mut self.threads, &now, shown);
        if all > FILES_SHOWN {
            let text = if self.show_all_files { "Show fewer files".to_string() } else { format!("Show {} more files on the way", all - shown) };
            if ui.link(RichText::new(text).font(body(13.0)).color(p.moving)).clicked() {
                self.show_all_files = !self.show_all_files;
            }
        } else if all == 0 {
            for name in s.checking.iter().take(3) {
                file_thread(ui, p, Id::new(("check", name)), name, None, "Comparing");
            }
        }
        ui.spacing_mut().item_spacing.y = spacing;
        ui.add_space(8.0);
    }

    fn draw_figures(&self, ui: &mut egui::Ui, p: &Palette, s: &SyncStatus) {
        let time = if s.elapsed_time > 0.0 { format_eta(Some(s.elapsed_time)) } else { "0s".into() };
        // Counts run up to their new value instead of jumping to it.
        let run = |name: &str, n: i64| theme::drift(ui.ctx(), Id::new(("figure", name)), n as f32).round() as i64;
        let cells = [
            (format_bytes_short(run("bytes", s.bytes) as f64), "sent in this run", Tone::Plain),
            (run("sent", s.transfers).to_string(), "files uploaded", Tone::Plain),
            (run("there", s.checks).to_string(), "already on Drive", Tone::Plain),
            (s.errors.to_string(), "did not upload", if s.errors > 0 { Tone::Bad } else { Tone::Plain }),
            (time, "time taken", Tone::Plain),
        ];
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(22.0);
            let w = (ui.available_width() - 22.0) / cells.len() as f32;
            for (value, label, tone) in cells {
                ui.allocate_ui(vec2(w, 50.0), |ui| {
                    ui.set_width(w - 12.0);
                    theme::figure(ui, p, &value, label, tone);
                });
                ui.add_space(12.0);
            }
        });
        ui.add_space(6.0);
    }

    fn draw_failed(&mut self, ui: &mut egui::Ui, p: &Palette, v: &View) {
        theme::title_row(ui, p, &format!("{} did not upload", theme::count(v.failed.len(), "file")), |ui| {
            let busy = v.retry.running || v.sync.running;
            ui.add_enabled_ui(!busy, |ui| {
                let label = if v.retry.running { "Uploading again…" } else { "Upload ticked files again" };
                if button(ui, p, Btn::Plain, icon::UPLOAD, label).clicked() {
                    let picked = v.failed.iter().filter(|k| *self.drop_selected.get(*k).unwrap_or(&true)).cloned().collect();
                    if let Err(e) = start_reupload(self.state.clone(), Some(picked)) {
                        self.toast("Could not retry", e, ToastKind::Bad);
                    }
                }
            });
            if button(ui, p, Btn::Plain, "", "Clear list").clicked() {
                let mut s = self.state.lock().unwrap();
                s.checkpoint.failed_files.clear();
                s.sync.failed_files.clear();
                s.sync.errors = 0;
                s.save_checkpoint();
            }
        });
        if !v.retry.status.is_empty() {
            note(ui, p, &v.retry.status);
        }
        egui::ScrollArea::vertical().id_salt("failed").max_height(150.0).show(ui, |ui| {
            for f in &v.failed {
                let on = self.drop_selected.entry(f.clone()).or_insert(true);
                theme::tick(ui, p, on, &f.replacen('|', "\\", 1));
            }
        });
    }

    fn draw_activity(&mut self, ui: &mut egui::Ui, p: &Palette, s: &SyncStatus, edits: usize) {
        theme::title_row(ui, p, "Activity", |ui| {
            theme::search(ui, &mut self.activity_query, "Find a file", 180.0);
            let edited = format!("Edits {edits}");
            let (up, skip) = (format!("Uploaded {}", s.uploaded_listed), format!("Already there {}", s.skipped_listed));
            theme::segments(
                ui,
                p,
                "activity",
                &[(ActivityTab::History, "Runs"), (ActivityTab::Edits, &edited), (ActivityTab::Uploaded, &up), (ActivityTab::Skipped, &skip)],
                &mut self.activity_tab,
            );
        });
        ui.add_space(6.0);
        let q = self.activity_query.trim().to_lowercase();
        let hit = |t: &str| q.is_empty() || t.to_lowercase().contains(&q);
        let rows: Vec<(bool, String, String)> = {
            let s = self.state.lock().unwrap();
            let names = |list: &[String]| -> Vec<_> {
                list.iter().rev().filter(|f| hit(f)).take(ACTIVITY_SHOWN).map(|f| (true, String::new(), f.clone())).collect()
            };
            match self.activity_tab {
                ActivityTab::History => s
                    .history
                    .iter()
                    .filter(|h| hit(&h.text) || hit(&h.at))
                    .map(|h| (h.kind == "completed" && h.errors == 0, h.at.clone(), h.text.clone()))
                    .collect(),
                ActivityTab::Edits => s.changes.sent.iter().rev().filter(|(_, t)| hit(t)).map(|(at, t)| (true, at.clone(), t.clone())).collect(),
                ActivityTab::Uploaded => names(&s.sync.uploaded_files),
                ActivityTab::Skipped => names(&s.sync.skipped_files),
            }
        };
        if rows.is_empty() {
            note(
                ui,
                p,
                match self.activity_tab {
                    _ if !q.is_empty() => "Nothing matches that.",
                    ActivityTab::History => "Each finished or paused copy is listed here.",
                    ActivityTab::Edits => "Files you edit replace the copy on Drive by themselves, and are listed here.",
                    ActivityTab::Uploaded => "Files appear here as they reach Drive.",
                    ActivityTab::Skipped => "Files that Drive already has appear here while copying runs.",
                },
            );
            return;
        }
        egui::ScrollArea::vertical().id_salt("activity").max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            for (ok, when, text) in rows {
                ui.horizontal(|ui| {
                    if !when.is_empty() {
                        let (mark, tone) = if ok { (icon::CHECK, Tone::Arrived) } else { (icon::PAUSE, Tone::Moving) };
                        glyph(ui, mark, 13.0, tone.ink(p));
                        ui.label(RichText::new(when).color(p.muted));
                    }
                    line(ui, &text, body(14.0), p.ink_2);
                });
            }
        });
    }
}

/// The error that ended the last copy, if one did. The saved text covers a restart.
fn stopped_why(s: &SharedState) -> String {
    if s.sync.running {
        String::new()
    } else if s.pause_message.is_empty() && s.checkpoint.resumable && s.checkpoint.reason == "error" {
        s.checkpoint.status_text.clone()
    } else {
        s.pause_message.clone()
    }
}

/// The headline and the sentence under it.
pub(super) fn status_line(s: &SharedState) -> (&'static str, String) {
    let y = &s.sync;
    let paused = s.checkpoint.resumable;
    let title = if y.waiting_network {
        "Waiting for the connection"
    } else if y.running && y.dry_run {
        "Listing what would be copied"
    } else if y.running && y.uploading_now > 0 {
        "Sending to Google Drive"
    } else if y.running {
        "Comparing with Google Drive"
    } else if s.changes.sending > 0 {
        "Sending what you edited"
    } else if s.mount.running && !s.mount.pending.is_empty() {
        "Sending what you pasted"
    } else if !stopped_why(s).is_empty() {
        "Copying stopped"
    } else if paused {
        "Copying is paused"
    } else if y.last_completed && y.errors > 0 {
        "Finished, with some files left"
    } else if y.last_completed {
        "Everything is on Google Drive"
    } else {
        "Ready to copy"
    };
    let detail = if y.running {
        let total = y.folder_total.max(1);
        let left = match y.eta {
            Some(_) if y.uploading_now > 0 => format!(" About {} left.", format_eta(y.eta)),
            _ => String::new(),
        };
        format!("Folder {} of {total}.{left}", (y.folder_index + 1).min(total))
    } else if s.changes.sending > 0 {
        format!("{} going to Drive on their own, without a full copy.", theme::count(s.changes.sending, "file"))
    } else if s.mount.running && !s.mount.pending.is_empty() {
        format!("{} from {}: going to Drive.", theme::count(s.mount.pending.len(), "file"), s.mount.letter)
    } else if paused {
        "Finished folders stay finished. Press Resume to carry on.".into()
    } else if y.summary_ready && !y.summary_text.is_empty() {
        y.summary_text.clone()
    } else {
        "One way, from this laptop to Drive. Nothing on Drive is deleted.".into()
    };
    (title, detail)
}

/// Files pasted into the drive letter that Drive does not have yet.
pub(super) fn draw_pending(ui: &mut egui::Ui, p: &Palette, m: &MountState) {
    let n = m.pending.len();
    heading(ui, p, &format!("{} from {}: still on the way", theme::count(n, "file"), m.letter));
    note(ui, p, &pending_note(m));
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    for f in m.pending.iter().take(12) {
        let moving = f.speed > 0.0 || f.bytes > 0;
        let detail = if moving {
            format!("{} of {} at {}/s", format_bytes_short(f.bytes as f64), format_bytes_short(f.size as f64), format_bytes_short(f.speed))
        } else {
            format!("{} to send", format_bytes_short(f.size as f64))
        };
        let share = moving.then(|| f.bytes as f32 / f.size.max(1) as f32);
        file_thread(ui, p, Id::new(("pasted", &f.name)), &f.name, share, &detail);
    }
    if n > 12 {
        note(ui, p, &format!("And {} more.", n - 12));
    }
}
