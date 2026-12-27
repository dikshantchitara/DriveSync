use super::{leaf, pick, DriveSyncApp};
use crate::config::{describe_rule, format_bytes_short, rule_for_name, CODE_CACHES};
use crate::theme::{self, 
    body, button, icon, icon_button, line, note, panel, semibold, switch, th, wait_button, Btn,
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
        let counting = self.state.lock().unwrap().preview.running;
        theme::title_row(ui, p, "What to leave out", |ui| {
            ui.add_enabled_ui(!self.rules_busy, |ui| {
                if button(ui, p, Btn::Plain, icon::FOLDER, "Choose a folder").clicked() {
                    let start = self.state.lock().unwrap().config.folders.first().map(|f| f.local_path.clone()).unwrap_or_default();
                    pick(ui.ctx(), &self.picked_exclude, move || {
                        rfd::FileDialog::new().set_directory(start).pick_folder().map(|d| d.to_string_lossy().into_owned())
                    });
                }
                if wait_button(ui, p, Btn::Plain, icon::EYE, "Count what is left", "Counting", counting)
                    .on_hover_text("Counts the files that would be copied")
                    .clicked()
                {
                    self.check_rules(ui.ctx(), true);
                }
            });
            if self.rules_busy {
                ui.spinner();
            }
        });
        note(ui, p, "These are never copied. What is already on Drive stays there.");
        ui.add_space(6.0);
        ui.add_enabled_ui(!self.rules_busy, |ui| {
            if let Some(rule) = name_box(ui, p, &mut self.exclude_name) {
                self.leave_out(ui.ctx(), &rule);
            }
            ui.add_space(6.0);
            let is_cache = |l: &str| CODE_CACHES.iter().any(|c| c.eq_ignore_ascii_case(l));
            let rules: Vec<String> =
                self.draft_excludes.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
            let had = CODE_CACHES.iter().all(|c| rules.iter().any(|r| r.eq_ignore_ascii_case(c)));
            let mut all = had;
            let tip = "node_modules, .git, .venv, .next, __pycache__ and other folders that tools make again by themselves";
            if theme::tick(ui, p, &mut all, "All code caches, such as node_modules").on_hover_text(tip).changed() {
                let mut lines: Vec<&str> = self.draft_excludes.lines().filter(|l| !is_cache(l.trim())).collect();
                if all {
                    lines.extend(CODE_CACHES);
                }
                self.draft_excludes = lines.join("\n");
                self.check_rules(ui.ctx(), false);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                // The tick above already stands for the caches.
                for rule in rules.iter().filter(|r| !(had && is_cache(r))) {
                    let (name, covers) = describe_rule(rule);
                    if theme::tag(ui, p, &name, covers, &format!("Copy {name} again")) {
                        self.draft_excludes = self.draft_excludes.lines().filter(|l| l.trim() != rule).collect::<Vec<_>>().join("\n");
                        self.check_rules(ui.ctx(), false);
                    }
                }
            });
        });
        if !self.excludes_error.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(&self.excludes_error).color(p.bad)).wrap());
        }
        ui.add_space(6.0);
        // A rule that was refused, or typed and not saved, must stay in sight.
        let force = (!self.rules_busy && (self.excludes_dirty || !self.excludes_error.is_empty())).then_some(true);
        egui::CollapsingHeader::new(RichText::new("Edit as text").font(body(13.0)).color(p.ink_2)).id_salt("rules_text").open(force).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("rules").max_height(210.0).show(ui, |ui| {
                let edit = TextEdit::multiline(&mut self.draft_excludes)
                    .desired_rows(9)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::same(12.0))
                    .font(egui::TextStyle::Monospace);
                if ui.add(edit).changed() {
                    self.excludes_dirty = true;
                }
            });
            ui.add_enabled_ui(self.excludes_dirty && !self.rules_busy, |ui| {
                if button(ui, p, Btn::Plain, icon::SAVE, "Save text").clicked() {
                    self.check_rules(ui.ctx(), false);
                }
            });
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

/// Takes a typed name, by button or Enter, and gives back its rule.
fn name_box(ui: &mut egui::Ui, p: &Palette, name: &mut String) -> Option<String> {
    ui.horizontal(|ui| {
        let field = theme::search(ui, name, "Folder name, like dist", 240.0);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let add = button(ui, p, Btn::Plain, icon::ADD, "Leave out").on_hover_text("Leaves out every folder with this name. *.log leaves out a kind of file.");
        let rule = if enter || add.clicked() { rule_for_name(name) } else { String::new() };
        (!rule.is_empty()).then(|| {
            name.clear();
            rule
        })
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Event, Key, Modifiers, PointerButton, Pos2, RawInput};

    #[test]
    fn a_typed_name_is_left_out_by_enter_or_by_the_button() {
        let ctx = egui::Context::default();
        crate::fonts::install_windows_fonts(&ctx);
        let p = Palette::build(theme::ThemeKind::Night);
        let mut name = String::new();
        let mut frame = |events: Vec<Event>| {
            let mut got = None;
            let _ = ctx.run(RawInput { events, focused: true, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| got = name_box(ui, &p, &mut name));
            });
            got
        };
        let press = |pos: Pos2, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let field = pos2(60.0, 18.0);
        let add = pos2(320.0, 18.0);
        frame(vec![]);
        for (typed, by_enter) in [("videos", true), ("old stuff", false)] {
            frame(vec![Event::PointerMoved(field)]);
            frame(vec![press(field, true)]);
            frame(vec![press(field, false)]);
            assert_eq!(frame(vec![Event::Text(typed.into())]), None);
            let got = if by_enter {
                frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }])
            } else {
                frame(vec![Event::PointerMoved(add)]);
                frame(vec![press(add, true)]);
                frame(vec![press(add, false)])
            };
            assert_eq!(got, Some(format!("{typed}/**")));
        }
    }
}
