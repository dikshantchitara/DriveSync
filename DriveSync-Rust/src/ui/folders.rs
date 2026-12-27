use super::{leaf, pick, DriveSyncApp};
use crate::config::format_bytes_short;
use crate::theme::{self, 
    body, button, icon, icon_button, line, note, panel, semibold, switch, th, Btn,
    Palette,
};
use crate::win::open_shell;
use eframe::egui;
use egui::{vec2, Align, Layout, Margin, RichText, TextEdit};

impl DriveSyncApp {
    pub(super) fn draw_folders(&mut self, ui: &mut egui::Ui, p: &Palette) {
        panel(ui, p, |ui| self.draw_folder_list(ui, p));
        ui.add_space(8.0);
        panel(ui, p, |ui| self.draw_excludes(ui, p));
    }

    fn draw_folder_list(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mut folders = self.state.lock().unwrap().config.folders.clone();
        let before = folders.clone();
        theme::title_row(ui, p, "Folders to copy", |ui| {
            if button(ui, p, Btn::Plain, icon::ADD, "Add folder").clicked() {
                pick(ui.ctx(), &self.picked_folder, || {
                    rfd::FileDialog::new().pick_folder().map(|d| (true, d.to_string_lossy().into_owned()))
                });
            }
        });
        note(ui, p, "They are copied from top to bottom.");
        if folders.is_empty() {
            return;
        }
        ui.add_space(6.0);

        const ACTIONS: f32 = 150.0;
        const ZIP: f32 = 82.0;
        let gap = ui.spacing().item_spacing.x;
        let rest = ui.available_width() - 46.0 - ZIP - ACTIONS - gap * 4.0;
        let (name_w, drive_w) = (rest * 0.52, rest * 0.48);
        let cell = |ui: &mut egui::Ui, w: f32, h: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(w);
                add(ui);
            });
        };
        ui.horizontal(|ui| {
            cell(ui, 46.0, 20.0, &mut |ui| th(ui, p, "Copy"));
            cell(ui, name_w, 20.0, &mut |ui| th(ui, p, "On this laptop"));
            cell(ui, drive_w, 20.0, &mut |ui| th(ui, p, "On Drive"));
            cell(ui, ZIP, 20.0, &mut |ui| th(ui, p, "As one zip"));
        });
        let (mut remove, mut swap) = (None, None);
        let len = folders.len();
        for (i, f) in folders.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                cell(ui, 46.0, 54.0, &mut |ui| {
                    switch(ui, p, &mut f.enabled, &format!("Copy {}", f.local_path));
                });
                cell(ui, name_w, 54.0, &mut |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add_space(7.0);
                        line(ui, leaf(&f.local_path), semibold(14.5), if f.enabled { p.ink } else { p.muted });
                        line(ui, &f.local_path, body(12.5), p.muted);
                    });
                });
                cell(ui, drive_w, 54.0, &mut |ui| {
                    ui.add(TextEdit::singleline(&mut f.remote_path).desired_width(drive_w - 24.0).margin(Margin::symmetric(11.0, 9.0)));
                });
                cell(ui, ZIP, 54.0, &mut |ui| {
                    switch(ui, p, &mut f.archive_upload, "Upload as one zip file")
                        .on_hover_text("Packs the folder into a single zip. Faster for thousands of tiny files.");
                });
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_enabled_ui(i > 0, |ui| {
                    if icon_button(ui, p, icon::UP, "Copy earlier").clicked() {
                        swap = Some((i, i - 1));
                    }
                });
                ui.add_enabled_ui(i + 1 < len, |ui| {
                    if icon_button(ui, p, icon::DOWN, "Copy later").clicked() {
                        swap = Some((i, i + 1));
                    }
                });
                if icon_button(ui, p, icon::OPEN, "Open this folder").clicked() {
                    open_shell(&f.local_path);
                }
                if icon_button(ui, p, icon::TRASH, "Stop copying this folder. Its files stay where they are.").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some((a, b)) = swap {
            folders.swap(a, b);
        }
        if let Some(i) = remove {
            folders.remove(i);
        }
        if folders != before {
            let paths_changed = folders.iter().map(|f| (&f.local_path, f.enabled)).ne(before.iter().map(|f| (&f.local_path, f.enabled)));
            {
                let mut s = self.state.lock().unwrap();
                s.config.folders = folders;
                s.save_config();
            }
            if paths_changed {
                self.watchers.lock().unwrap().reload(&self.state);
            }
        }
    }

    fn draw_excludes(&mut self, ui: &mut egui::Ui, p: &Palette) {
        theme::title_row(ui, p, "What to leave out", |ui| {
            ui.add_enabled_ui(self.excludes_dirty && !self.rules_busy, |ui| {
                if button(ui, p, Btn::Plain, icon::SAVE, "Save rules").clicked() {
                    self.check_rules(ui.ctx(), false);
                }
            });
            ui.add_enabled_ui(!self.rules_busy, |ui| {
                if button(ui, p, Btn::Plain, icon::EYE, "Count what is left")
                    .on_hover_text("Counts the files that would be copied with these rules")
                    .clicked()
                {
                    self.check_rules(ui.ctx(), true);
                }
            });
        });
        note(ui, p, "One rule per line. **/name/** leaves out every folder called name.");
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (label, rule) in [
                ("dist", "**/dist/**"),
                ("build", "**/build/**"),
                ("cache", "**/cache/**"),
                ("log files", "**/*.log"),
                ("tmp files", "*.tmp"),
                ("coverage", "**/coverage/**"),
                (".turbo", "**/.turbo/**"),
                ("target", "**/target/**"),
            ] {
                let mut on = self.draft_excludes.lines().any(|l| l.trim().eq_ignore_ascii_case(rule));
                if theme::tick(ui, p, &mut on, label).changed() {
                    let mut lines: Vec<&str> = self.draft_excludes.lines().filter(|l| !l.trim().eq_ignore_ascii_case(rule)).collect();
                    if on {
                        lines.push(rule);
                    }
                    self.draft_excludes = lines.join("\n");
                    self.excludes_dirty = true;
                }
                ui.add_space(8.0);
            }
        });
        ui.add_space(4.0);
        if !self.excludes_error.is_empty() {
            ui.add(egui::Label::new(RichText::new(&self.excludes_error).color(p.bad)).wrap());
        }
        egui::ScrollArea::vertical().id_salt("rules").min_scrolled_height(210.0).max_height(210.0).show(ui, |ui| {
            let edit = TextEdit::multiline(&mut self.draft_excludes)
                .desired_rows(9)
                .desired_width(f32::INFINITY)
                .margin(Margin::same(12.0))
                .font(egui::TextStyle::Monospace);
            if ui.add(edit).changed() {
                self.excludes_dirty = true;
            }
        });

        let pv = self.state.lock().unwrap().preview.clone();
        if pv.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Counting files").color(p.muted));
            });
        } else if !pv.error.is_empty() {
            ui.label(RichText::new(&pv.error).color(p.bad));
        } else if !pv.per_folder.is_empty() {
            ui.add_space(6.0);
            let more = if pv.capped { " Counting stopped at 250,000 files." } else { "" };
            ui.label(RichText::new(format!("{} files, {}.{more}", pv.files, format_bytes_short(pv.bytes as f64))).font(semibold(14.0)));
            for (folder, files, bytes) in &pv.per_folder {
                line(ui, &format!("{folder}: {files} files, {}", format_bytes_short(*bytes as f64)), body(13.0), p.ink_2);
            }
            if !pv.largest.is_empty() {
                ui.add_space(4.0);
                th(ui, p, "Largest folders inside");
                for (name, bytes) in &pv.largest {
                    line(ui, &format!("{name}: {}", format_bytes_short(*bytes as f64)), body(13.0), p.ink_2);
                }
            }
            if !pv.busiest.is_empty() {
                ui.add_space(4.0);
                th(ui, p, "Folders with the most files");
                for (name, count) in &pv.busiest {
                    line(ui, &format!("{name}: {count} files"), body(13.0), p.ink_2);
                }
            }
        }
    }
}
