use super::dashboard::draw_pending;
use super::{leaf, pick, DriveSyncApp, Modal};
use crate::config::format_bytes_short;
use crate::library::{
    begin_drive_list, cancel_backup, clear_vfs_cache, start_backup, start_file_download,
    try_start_mount, try_stop_mount,
};
use crate::state::ToastKind;
use crate::theme::{
    self, body, button, field, glyph, heading, icon, icon_button, line, note, pair, panel, setting,
    state_word, switch, Btn, Palette, Tone,
};
use crate::win::open_shell;
use eframe::egui;
use egui::{vec2, Align, Layout, RichText, TextEdit};
use std::thread;

impl DriveSyncApp {
    pub(super) fn draw_drive(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mount = self.state.lock().unwrap().mount.clone();
        if !mount.pending.is_empty() {
            panel(ui, p, |ui| draw_pending(ui, p, &mount));
            ui.add_space(8.0);
        }
        pair(ui, p, self, "drive", |a, ui| a.draw_letter(ui, p), |a, ui| a.draw_download(ui, p));
        ui.add_space(8.0);
        panel(ui, p, |ui| self.draw_browser(ui, p));
    }

    fn draw_letter(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (connected, m, mut at_launch) = {
            let s = self.state.lock().unwrap();
            (s.is_connected(), s.mount.clone(), s.config.mount_on_launch)
        };
        theme::title_row(ui, p, "Google Drive as a disk", |ui| {
            if m.running {
                state_word(ui, p, icon::CHECK, &format!("On as {}:", m.letter), Tone::Arrived);
            } else if !m.winfsp_installed {
                state_word(ui, p, icon::WARNING, "Needs a one-time setup", Tone::Bad);
            }
        });
        note(ui, p, "Anything you paste into this disk is uploaded to Drive in the background.");
        ui.add_space(4.0);
        ui.add_enabled_ui(!m.running, |ui| {
            ui.horizontal_top(|ui| {
                ui.allocate_ui(vec2(72.0, 60.0), |ui| {
                    let edit = TextEdit::singleline(&mut self.mount_letter).char_limit(1).desired_width(50.0);
                    if field(ui, p, "Letter", edit).changed() {
                        self.mount_letter = self.mount_letter.to_uppercase();
                        self.mount_dirty = true;
                    }
                });
                let edit = TextEdit::singleline(&mut self.mount_remote).hint_text("Blank shows all of My Drive").desired_width(f32::INFINITY);
                if field(ui, p, "Drive folder", edit).changed() {
                    self.mount_dirty = true;
                }
            });
        });
        ui.add_space(6.0);
        setting(ui, p, "Turn on when DriveSync starts", "", |ui| {
            if switch(ui, p, &mut at_launch, "Turn on when DriveSync starts").changed() {
                let mut s = self.state.lock().unwrap();
                s.config.mount_on_launch = at_launch;
                s.config.mount_letter = self.mount_letter.clone();
                s.config.mount_remote = self.mount_remote.clone();
                s.save_config();
                self.mount_dirty = false;
            }
        });
        if !m.status.is_empty() {
            let c = if m.error { p.bad } else { p.ink_2 };
            ui.add(egui::Label::new(RichText::new(&m.status).font(body(13.0)).color(c)).wrap());
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if m.running {
                if button(ui, p, Btn::Plain, icon::OPEN, &format!("Open {}:", m.letter)).clicked() {
                    open_shell(&format!("{}:\\", m.letter));
                }
                if button(ui, p, Btn::Plain, "", "Turn off").clicked() {
                    if m.pending.is_empty() {
                        try_stop_mount(&self.state);
                    } else {
                        self.modal = Some(Modal::DriveOff);
                    }
                }
                return;
            }
            ui.add_enabled_ui(connected && m.winfsp_installed, |ui| {
                if button(ui, p, Btn::Plain, icon::DRIVE, "Turn on").clicked() {
                    match try_start_mount(self.state.clone(), &self.mount_letter, &self.mount_remote) {
                        Ok(_) => self.mount_dirty = false,
                        Err(e) => self.toast("Could not turn on the disk", e, ToastKind::Bad),
                    }
                }
            });
            if !m.winfsp_installed && button(ui, p, Btn::Plain, icon::DOWNLOAD, "Set up")
                .on_hover_text("Installs WinFsp, the free driver that lets Windows show Drive as a disk")
                .clicked()
            {
                self.toast("Setting up the disk driver", "Windows will ask for permission.", ToastKind::Info);
                let st = self.state.clone();
                thread::spawn(move || {
                    let done = crate::win::install_winfsp();
                    let mut s = st.lock().unwrap();
                    if done {
                        s.push_toast("Ready", "You can turn the drive letter on now.", ToastKind::Ok);
                    } else {
                        s.push_toast("Not installed", "The download page is open instead. Run the installer from there.", ToastKind::Bad);
                        open_shell("https://winfsp.dev/rel/");
                    }
                });
            }
            let clear = format!("Clear cache ({})", format_bytes_short(m.cache_bytes as f64));
            if m.cache_bytes > 0 && button(ui, p, Btn::Plain, icon::TRASH, &clear).clicked() {
                if let Err(e) = clear_vfs_cache(&self.state) {
                    self.toast("Cache kept", e, ToastKind::Bad);
                }
            }
        });
    }

    fn draw_download(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (connected, folders, b) = {
            let s = self.state.lock().unwrap();
            (s.is_connected(), s.config.folders.clone(), s.backup.clone())
        };
        heading(ui, p, "Bring a folder back");
        note(ui, p, "Downloads a Drive folder to this laptop. The copy on Drive stays.");
        ui.add_space(4.0);
        let before = (self.bak_remote.clone(), self.bak_local.clone());
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("known_folders").selected_text("Pick one of yours").width(180.0).show_ui(ui, |ui| {
                for f in folders.iter().filter(|f| !f.remote_path.is_empty()) {
                    if ui.selectable_label(self.bak_remote == f.remote_path, &f.remote_path).clicked() {
                        self.bak_remote = f.remote_path.clone();
                        if self.bak_local.trim().is_empty() {
                            self.bak_local = format!("D:\\DriveBackup\\{}", leaf(&f.remote_path));
                        }
                    }
                }
            });
        });
        let a = field(ui, p, "Drive folder", TextEdit::singleline(&mut self.bak_remote).hint_text("LaptopSync/Documents").desired_width(f32::INFINITY));
        let b2 = ui
            .horizontal(|ui| {
                let w = ui.available_width() - 60.0;
                let r = ui
                    .allocate_ui(vec2(w, 60.0), |ui| {
                        field(ui, p, "Save it in", TextEdit::singleline(&mut self.bak_local).hint_text("D:\\DriveBackup").desired_width(w - 24.0))
                    })
                    .inner;
                if icon_button(ui, p, icon::OPEN, "Choose where to save").clicked() {
                    pick(ui.ctx(), &self.picked_folder, || {
                        rfd::FileDialog::new().pick_folder().map(|d| (false, d.to_string_lossy().into_owned()))
                    });
                }
                r
            })
            .inner;
        if before != (self.bak_remote.clone(), self.bak_local.clone()) {
            self.library_dirty = true;
        }
        if self.library_dirty && !a.has_focus() && !b2.has_focus() {
            self.flush_dirty_to_state();
        }
        if b.running && b.total_bytes > 0 {
            theme::progress_bar(ui, p, "download", b.bytes as f32 / b.total_bytes as f32, Tone::Moving, 6.0);
        }
        let status = if b.running && b.total_bytes > 0 {
            format!("{} of {} at {}/s", format_bytes_short(b.bytes as f64), format_bytes_short(b.total_bytes as f64), format_bytes_short(b.speed))
        } else {
            b.status.clone()
        };
        if !status.is_empty() {
            let c = if b.error { p.bad } else { p.ink_2 };
            ui.add(egui::Label::new(RichText::new(status).font(body(13.0)).color(c)).wrap());
        }
        ui.add_space(4.0);
        if b.running {
            if button(ui, p, Btn::Plain, "", "Cancel download").clicked() {
                let st = self.state.clone();
                thread::spawn(move || cancel_backup(&st));
            }
        } else {
            ui.add_enabled_ui(connected, |ui| {
                if button(ui, p, Btn::Plain, icon::DOWNLOAD, "Download").clicked() {
                    if let Err(e) = start_backup(self.state.clone(), &self.bak_remote, &self.bak_local) {
                        self.toast("Could not download", e, ToastKind::Bad);
                    }
                }
            });
        }
    }

    fn draw_browser(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let b = self.state.lock().unwrap().drive_browser.clone();
        ui.horizontal(|ui| {
            heading(ui, p, if b.path.is_empty() { "My Drive" } else { &b.path });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, p, icon::REFRESH, "Load this Drive folder").clicked() {
                    begin_drive_list(self.state.clone(), &b.path);
                }
                ui.add_enabled_ui(!b.path.is_empty(), |ui| {
                    if icon_button(ui, p, icon::UP, "Go up one folder").clicked() {
                        let parent = b.path.rsplit_once('/').map(|(up, _)| up).unwrap_or("");
                        begin_drive_list(self.state.clone(), parent);
                    }
                });
                theme::search(ui, &mut self.drive_search, "Find in this folder", 180.0);
                if !b.path.is_empty() {
                    if button(ui, p, Btn::Plain, icon::DOWNLOAD, "Download this").clicked() {
                        self.bak_remote = b.path.clone();
                        self.library_dirty = true;
                    }
                }
            });
        });
        ui.add_space(4.0);
        if b.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading").color(p.muted));
            });
            return;
        }
        if !b.error.is_empty() {
            ui.label(RichText::new(&b.error).color(p.bad));
            return;
        }
        if b.items.is_empty() {
            note(ui, p, "Look through Drive without leaving the app.");
            if button(ui, p, Btn::Plain, icon::CLOUD, "Show my Drive").clicked() {
                begin_drive_list(self.state.clone(), &b.path);
            }
            return;
        }
        let q = self.drive_search.trim().to_lowercase();
        egui::ScrollArea::vertical().id_salt("browser").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
            for it in b.items.iter().filter(|it| it.name.to_lowercase().contains(&q)) {
                let full = if b.path.is_empty() || it.path.contains('/') { it.path.clone() } else { format!("{}/{}", b.path, it.name) };
                ui.horizontal(|ui| {
                    glyph(ui, if it.is_dir { icon::FOLDER } else { icon::FILE }, 15.0, if it.is_dir { p.moving } else { p.muted });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if it.is_dir {
                            ui.add_space(36.0);
                        } else if icon_button(ui, p, icon::DOWNLOAD, "Download this file").clicked() {
                            if let Err(e) = start_file_download(self.state.clone(), &full, &self.bak_local) {
                                self.toast("Could not download", e, ToastKind::Bad);
                            }
                        }
                        if !it.is_dir {
                            ui.label(RichText::new(format_bytes_short(it.size as f64)).font(body(13.0)).color(p.muted));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            if !it.is_dir {
                                line(ui, &it.name, body(14.0), p.ink_2);
                            } else if ui.add(egui::Label::new(RichText::new(&it.name).color(p.ink)).truncate().sense(egui::Sense::click())).clicked() {
                                begin_drive_list(self.state.clone(), &full);
                            }
                        });
                    });
                });
            }
        });
    }
}
