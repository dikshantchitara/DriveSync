use super::{DriveSyncApp, Modal};
use crate::config::format_bytes_short;
use crate::review::{start_review_scan, try_begin_review_restore};
use crate::state::ToastKind;
use crate::theme::{self, body, button, icon, line, note, panel, th, wait_button, Btn, Palette};
use eframe::egui;
use egui::{Align, Layout, RichText};
use egui_extras::{Column, TableBuilder};

impl DriveSyncApp {
    pub(super) fn draw_review(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let rev = self.state.lock().unwrap().review.clone();
        let busy = rev.running || rev.deleting || rev.restoring;
        panel(ui, p, |ui| {
            theme::title_row(ui, p, "Files Drive has and this laptop does not", |ui| {
                ui.add_enabled_ui(!rev.deleting && !rev.restoring, |ui| {
                    let label = if rev.scanned { "Look again" } else { "Look for them" };
                    if wait_button(ui, p, Btn::Plain, icon::SEARCH, label, "Looking", rev.running).clicked() {
                        self.review_selected.clear();
                        self.review_dismissed.clear();
                        if let Err(e) = start_review_scan(self.state.clone()) {
                            self.toast("Could not look", e, ToastKind::Bad);
                        }
                    }
                });
                if rev.deleting || rev.restoring {
                    ui.spinner();
                }
            });
            note(ui, p, "Copying never deletes anything on Drive. Tick files here to bring them back or move them to the Drive trash.");
            let status = if rev.restoring {
                &rev.restore_status
            } else if rev.deleting {
                &rev.delete_status
            } else if !rev.error.is_empty() && !rev.running {
                &rev.error
            } else {
                &rev.status
            };
            if !status.is_empty() {
                let c = if rev.error.is_empty() { p.ink_2 } else { p.bad };
                ui.add(egui::Label::new(RichText::new(status).color(c)).wrap());
            }
            for extra in [&rev.warning, &rev.delete_errors, &rev.restore_errors] {
                if !extra.is_empty() {
                    ui.add(egui::Label::new(RichText::new(extra).font(body(13.0)).color(p.moving)).wrap());
                }
            }
        });
        if !rev.scanned || rev.items.is_empty() {
            return;
        }

        let q = self.review_query.trim().to_lowercase();
        let mut shown: Vec<_> = rev
            .items
            .iter()
            .filter(|it| !self.review_dismissed.contains(&it.path))
            .filter(|it| it.path.to_lowercase().contains(&q) || it.mapping.to_lowercase().contains(&q))
            .collect();
        shown.sort_by(|a, b| a.mapping.cmp(&b.mapping).then(a.path.cmp(&b.path)));

        ui.add_space(8.0);
        panel(ui, p, |ui| {
            let picked = self.review_selected.len();
            ui.horizontal(|ui| {
                theme::search(ui, &mut self.review_query, "Find a file", 200.0);
                if button(ui, p, Btn::Plain, "", "Tick all shown").clicked() {
                    self.review_selected.extend(shown.iter().map(|it| it.path.clone()));
                }
                ui.add_enabled_ui(picked > 0, |ui| {
                    if button(ui, p, Btn::Plain, "", "Untick all").clicked() {
                        self.review_selected.clear();
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!busy && picked > 0, |ui| {
                        if button(ui, p, Btn::Danger, icon::TRASH, "Move to trash").clicked() {
                            self.modal = Some(Modal::Trash);
                        }
                        if button(ui, p, Btn::Plain, icon::DOWNLOAD, "Bring back").clicked() {
                            let paths: Vec<String> = self.review_selected.drain().collect();
                            if let Err(e) = try_begin_review_restore(self.state.clone(), paths) {
                                self.toast("Could not bring back", e, ToastKind::Bad);
                            }
                        }
                        if button(ui, p, Btn::Plain, "", "Hide").on_hover_text("Keep on Drive and take off this list").clicked() {
                            self.review_dismissed.extend(self.review_selected.drain());
                        }
                    });
                });
            });
            note(ui, p, &format!("{} shown, {picked} ticked", shown.len()));
            ui.add_space(4.0);
            let height = (ui.ctx().screen_rect().height() - 380.0).max(220.0);
            TableBuilder::new(ui)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::exact(34.0))
                .column(Column::remainder().at_least(200.0).clip(true))
                .column(Column::exact(90.0))
                .column(Column::exact(210.0).clip(true))
                .max_scroll_height(height)
                .header(24.0, |mut h| {
                    for name in ["", "File", "Size", "From"] {
                        h.col(|ui| th(ui, p, name));
                    }
                })
                .body(|body_| {
                    body_.rows(36.0, shown.len(), |mut row| {
                        let it = shown[row.index()];
                        row.col(|ui| {
                            let mut on = self.review_selected.contains(&it.path);
                            if theme::tick(ui, p, &mut on, "").changed() {
                                if on {
                                    self.review_selected.insert(it.path.clone());
                                } else {
                                    self.review_selected.remove(&it.path);
                                }
                            }
                        });
                        row.col(|ui| {
                            line(ui, &it.relative, body(14.0), p.ink);
                        });
                        row.col(|ui| {
                            let size = if it.is_dir { "Folder".into() } else { format_bytes_short(it.size as f64) };
                            ui.label(RichText::new(size).color(p.ink_2));
                        });
                        row.col(|ui| {
                            line(ui, &it.mapping, body(13.0), p.muted);
                        });
                    });
                });
        });
    }
}
