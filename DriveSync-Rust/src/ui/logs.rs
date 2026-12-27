use super::{DriveSyncApp, LogFilter};
use crate::rclone::{open_logs_folder, shorten_user_log};
use crate::state::ToastKind;
use crate::theme::{self, button, icon, note, panel, Btn, Palette, Tone};
use eframe::egui;
use egui::{Align, Layout, RichText, TextWrapMode};

impl DriveSyncApp {
    pub(super) fn draw_logs(&mut self, ui: &mut egui::Ui, p: &Palette) {
        panel(ui, p, |ui| {
            ui.horizontal(|ui| {
                theme::segments(
                    ui,
                    p,
                    "logs",
                    &[
                        (LogFilter::All, "All"),
                        (LogFilter::Upload, "Uploaded"),
                        (LogFilter::Skip, "Already there"),
                        (LogFilter::Error, "Errors"),
                        (LogFilter::Notice, "Notices"),
                    ],
                    &mut self.log_filter,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::search(ui, &mut self.log_search, "Find in the log", 180.0);
                });
            });
            let q = self.log_search.trim().to_lowercase();
            let (rows, last_id) = {
                let s = self.state.lock().unwrap();
                let rows: Vec<(String, String, String)> = s
                    .logs
                    .iter()
                    .filter(|r| r.id > self.cleared_before_log_id)
                    .filter(|r| match self.log_filter {
                        LogFilter::All => true,
                        LogFilter::Upload => r.level == "upload",
                        LogFilter::Skip => r.level == "skip",
                        LogFilter::Error => r.level == "error",
                        LogFilter::Notice => r.level == "notice",
                    })
                    .filter(|r| q.is_empty() || r.text.to_lowercase().contains(&q))
                    .map(|r| (r.time.clone(), r.level.clone(), shorten_user_log(&r.text)))
                    .collect();
                (rows, s.logs.last().map(|l| l.id).unwrap_or(0))
            };
            ui.add_space(6.0);
            let height = (ui.ctx().screen_rect().height() - 290.0).max(240.0);
            egui::ScrollArea::vertical()
                .id_salt("log_lines")
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .min_scrolled_height(height)
                .max_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    if rows.is_empty() {
                        note(ui, p, "No lines to show.");
                    }
                    for (time, level, text) in rows.iter().skip(rows.len().saturating_sub(350)) {
                        let tone = match level.as_str() {
                            "error" => Tone::Bad,
                            "upload" => Tone::Arrived,
                            "notice" => Tone::Moving,
                            _ => Tone::Plain,
                        };
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new(time).monospace().color(p.muted));
                            ui.label(RichText::new(format!("{level:<6}")).monospace().color(tone.ink(p)));
                            ui.add(egui::Label::new(RichText::new(text).monospace().color(p.ink)).wrap_mode(TextWrapMode::Wrap));
                        });
                    }
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if button(ui, p, Btn::Plain, icon::COPY, "Copy these lines").clicked() {
                    let text: Vec<String> = rows.iter().map(|(t, l, m)| format!("{t}  [{l}]  {m}")).collect();
                    ui.ctx().copy_text(text.join("\n"));
                    self.toast("Lines copied", theme::count(text.len(), "line"), ToastKind::Ok);
                }
                if button(ui, p, Btn::Plain, "", "Clear view").clicked() {
                    self.cleared_before_log_id = last_id;
                }
                if button(ui, p, Btn::Plain, icon::OPEN, "Open logs folder").clicked() {
                    open_logs_folder(&self.state);
                }
            });
        });
    }
}
