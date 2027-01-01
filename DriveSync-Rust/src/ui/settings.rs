use super::DriveSyncApp;
use crate::config::{buffer_mb_for, effective_chunk_mb};
use crate::state::{run_task, ToastKind};
use crate::theme::{button, heading, icon, note, pair, panel, segments, setting, switch, wait_button, Btn, Palette, ThemeKind};
use crate::{install, update};
use crate::win::create_shortcuts;
use eframe::egui;
use egui::DragValue;

impl DriveSyncApp {
    pub(super) fn draw_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        pair(ui, p, self, "settings_a", |a, ui| a.draw_rules(ui, p), |a, ui| a.draw_background(ui, p));
        ui.add_space(8.0);
        pair(ui, p, self, "settings_b", |a, ui| a.draw_speed(ui, p), |a, ui| a.draw_quiet(ui, p));
        ui.add_space(8.0);
        panel(ui, p, |ui| self.draw_app_settings(ui, p));
    }

    fn draw_rules(&mut self, ui: &mut egui::Ui, p: &Palette) {
        heading(ui, p, "Deciding what to send");
        ui.add_space(4.0);
        let mut dirty = false;
        let picked = |list: &[(&str, &'static str)], v: &str| list.iter().find(|(k, _)| *k == v).map(|(_, l)| *l).unwrap_or("Large and small together");
        let compare = [
            ("modtime", "Size and date match"),
            ("checksum", "Contents match (slower)"),
            ("size", "Size matches"),
        ];
        setting(ui, p, "Skip a file when", "Size alone misses edits that keep the size.", |ui| {
            egui::ComboBox::from_id_salt("compare").width(200.0).selected_text(picked(&compare, &self.draft_compare)).show_ui(ui, |ui| {
                for (value, label) in compare {
                    dirty |= ui.selectable_value(&mut self.draft_compare, value.into(), label).changed();
                }
            });
        });
        let order = [
            ("size,descending", "Large files first"),
            ("mixed", "Large and small together"),
            ("size,ascending", "Small files first"),
            ("none", "As found"),
        ];
        setting(ui, p, "Order", "Large and small together keeps the line full.", |ui| {
            egui::ComboBox::from_id_salt("order").width(200.0).selected_text(picked(&order, &self.draft_order_by)).show_ui(ui, |ui| {
                for (value, label) in order {
                    dirty |= ui.selectable_value(&mut self.draft_order_by, value.into(), label).changed();
                }
            });
        });
        setting(ui, p, "Leave files alone after an edit", "Avoids sending a file while it is being written.", |ui| {
            dirty |= ui.add(DragValue::new(&mut self.draft_min_age).range(0..=1440).suffix(" min")).changed();
        });
        setting(ui, p, "Send changes as they happen", "Replaces only the edited file, a few seconds after you save it.", |ui| {
            dirty |= switch(ui, p, &mut self.draft_watch, "Send changes as they happen").changed();
        });
        self.settings_dirty |= dirty;
    }

    fn draw_background(&mut self, ui: &mut egui::Ui, p: &Palette) {
        heading(ui, p, "In the background");
        ui.add_space(4.0);
        let mut dirty = false;
        for (label, help, value) in [
            ("Start with Windows", "Opens quietly beside the clock.", &mut self.draft_autostart),
            ("Carry on after a restart", "Continues a copy that was cut off.", &mut self.draft_resume),
            ("Copy every hour", "Uses Windows Task Scheduler.", &mut self.draft_hourly),
            ("Keep the laptop awake", "Only while files are on their way.", &mut self.draft_awake),
            ("Tell me when a copy ends", "", &mut self.draft_notify),
        ] {
            setting(ui, p, label, help, |ui| dirty |= switch(ui, p, value, label).changed());
        }
        self.settings_dirty |= dirty;
    }

    fn draw_speed(&mut self, ui: &mut egui::Ui, p: &Palette) {
        heading(ui, p, "Speed");
        ui.add_space(4.0);
        let mut dirty = false;
        let mut preset = (self.draft_transfers, self.draft_chunk_mb);
        let options = [((16, 64), "Balanced"), ((8, 128), "Large files"), ((48, 16), "Many small files")];
        // An empty option keeps the highlight off when the numbers match no preset.
        if options.iter().any(|(v, _)| *v == preset) {
            dirty |= segments(ui, p, "preset", &options, &mut preset);
        } else {
            let with_own = [(preset, "Yours"), options[0], options[1], options[2]];
            dirty |= segments(ui, p, "preset_own", &with_own, &mut preset);
        }
        (self.draft_transfers, self.draft_chunk_mb) = preset;
        ui.add_space(8.0);
        let chunk = effective_chunk_mb(self.draft_transfers, self.draft_chunk_mb);
        let memory = self.draft_transfers * (chunk + buffer_mb_for(self.draft_transfers));
        setting(ui, p, "Files at once", &format!("Each has its own connection to Drive. Uses up to {memory} MB of memory."), |ui| {
            dirty |= ui.add(DragValue::new(&mut self.draft_transfers).range(1..=64)).changed();
        });
        setting(ui, p, "Files compared at once", "", |ui| {
            dirty |= ui.add(DragValue::new(&mut self.draft_checkers).range(1..=64)).changed();
        });
        setting(ui, p, "Piece size for large files", "", |ui| {
            egui::ComboBox::from_id_salt("chunk").width(100.0).selected_text(format!("{} MB", self.draft_chunk_mb)).show_ui(ui, |ui| {
                for mb in [8, 16, 32, 64, 128] {
                    dirty |= ui.selectable_value(&mut self.draft_chunk_mb, mb, format!("{mb} MB")).changed();
                }
            });
        });
        setting(ui, p, "Pause between Drive requests", "", |ui| {
            dirty |= ui.add(DragValue::new(&mut self.draft_pacer_ms).range(1..=500).suffix(" ms")).changed();
        });
        setting(ui, p, "Most requests per second", "0 means no limit.", |ui| {
            dirty |= ui.add(DragValue::new(&mut self.draft_tps).range(0..=100)).changed();
        });
        setting(ui, p, "Compare the next folder early", "While the current one is still uploading.", |ui| {
            dirty |= switch(ui, p, &mut self.draft_pipeline, "Compare the next folder early").changed();
        });
        self.settings_dirty |= dirty;
    }

    fn draw_quiet(&mut self, ui: &mut egui::Ui, p: &Palette) {
        heading(ui, p, "Sharing the connection");
        ui.add_space(4.0);
        let mut dirty = false;
        setting(ui, p, "Upload limit", "0 means no limit.", |ui| {
            dirty |= ui.add(DragValue::new(&mut self.draft_bwlimit).range(0..=1024).suffix(" MB/s")).changed();
        });
        setting(ui, p, "Slow down at set hours", "", |ui| {
            dirty |= switch(ui, p, &mut self.draft_quiet_hours, "Slow down at set hours").changed();
        });
        ui.add_enabled_ui(self.draft_quiet_hours, |ui| {
            setting(ui, p, "Limit in those hours", "", |ui| {
                dirty |= ui.add(DragValue::new(&mut self.draft_quiet_cap).range(0..=1024).suffix(" MB/s")).changed();
            });
            setting(ui, p, "From, until", "", |ui| {
                dirty |= ui.add(DragValue::new(&mut self.draft_quiet_end).range(0..=23).suffix(":00")).changed();
                dirty |= ui.add(DragValue::new(&mut self.draft_quiet_start).range(0..=23).suffix(":00")).changed();
            });
        });
        setting(ui, p, "Pause on a metered network", "Such as a phone hotspot.", |ui| {
            dirty |= switch(ui, p, &mut self.draft_metered, "Pause on a metered network").changed();
        });
        self.settings_dirty |= dirty;
    }

    fn draw_app_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (app_ram, rclone_ram) = {
            let s = self.state.lock().unwrap();
            (s.app_ram_mb, s.rclone_ram_mb)
        };
        heading(ui, p, "This app");
        ui.add_space(4.0);
        let mut kind = p.kind;
        setting(ui, p, "Look", "", |ui| {
            if segments(ui, p, "look", &[(ThemeKind::Night, "Night"), (ThemeKind::Day, "Day")], &mut kind) {
                self.save_theme(kind);
            }
        });
        self.draw_update(ui, p);
        setting(ui, p, "Desktop shortcut", "", |ui| {
            if button(ui, p, Btn::Plain, icon::ADD, "Create").clicked() {
                match std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| create_shortcuts(&exe)) {
                    Ok(path) => self.toast("Shortcut created", path.to_string_lossy(), ToastKind::Ok),
                    Err(e) => self.toast("No shortcut created", e, ToastKind::Bad),
                }
            }
        });
        note(ui, p, &format!("Memory in use: {app_ram:.0} MB for this window, {rclone_ram:.0} MB for copying."));
    }

    fn draw_update(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (found, percent) = self.update.lock().unwrap().clone();
        let busy = self.state.lock().unwrap().busy.contains("update");
        let name = concat!("Version ", env!("CARGO_PKG_VERSION"));
        let Some(new) = found else {
            setting(ui, p, name, "Asks GitHub, and sends nothing about you or your files.", |ui| {
                if wait_button(ui, p, Btn::Plain, icon::REFRESH, "Check for updates", "Asking GitHub", busy).clicked() {
                    let place = self.update.clone();
                    run_task(&self.state, "update", move |_| match update::check() {
                        Ok(None) => ("This is the newest version", String::new(), ToastKind::Ok),
                        Ok(Some(new)) => {
                            let version = new.version.clone();
                            *place.lock().unwrap() = (Some(new), 0);
                            ("There is a newer version", format!("Press Update to install version {version}."), ToastKind::Ok)
                        }
                        Err(why) => ("Could not look for updates", why, ToastKind::Bad),
                    });
                }
            });
            return;
        };
        let help = format!("Version {} is ready, {} MB. DriveSync closes and opens again. Your settings stay.", new.version, new.size >> 20);
        setting(ui, p, name, &help, |ui| {
            if wait_button(ui, p, Btn::Go, icon::DOWNLOAD, "Update", &format!("Downloading {percent}%"), busy).clicked() {
                let place = self.update.clone();
                run_task(&self.state, "update", move |state| {
                    let copying = || state.lock().unwrap().sync.running;
                    let work = || {
                        let wait = "A copy is running. Update when it has ended, or pause it first.";
                        if copying() {
                            return Err(wait.to_string());
                        }
                        let setup = update::fetch(&new, |percent| place.lock().unwrap().1 = percent)?;
                        if copying() {
                            return Err(wait.to_string());
                        }
                        update::start(&setup, &new, install::is_installed())
                    };
                    match work() {
                        Ok(()) => ("The setup is running", String::new(), ToastKind::Ok),
                        Err(why) => ("Could not update", why, ToastKind::Bad),
                    }
                });
            }
        });
    }
}
