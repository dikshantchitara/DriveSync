//! DriveSync's look. Everything the app does moves one way, from this laptop to
//! Google Drive, so colour says where a file is: plum is the night it runs in,
//! marigold is on the move, sea-glass has arrived. Bahnschrift, the road-sign face
//! Windows ships, carries headings and figures. All colours live in `Palette`.
use std::time::{Duration, Instant};
use crate::config::format_bytes_short;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    vec2, Align, Align2, Color32, FontFamily, FontId, Frame, Galley, Id, Layout, Margin, Mesh,
    Painter, Pos2, Rect, Response, RichText, Rounding, Sense, Shadow, Shape, Stroke, TextStyle, Ui,
    UiBuilder, Vec2, Visuals, WidgetInfo, WidgetType,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeKind {
    Night,
    Day,
}

impl ThemeKind {
    /// Older configs hold names such as `glass-light` or `aurora`.
    pub fn from_str(s: &str) -> Self {
        let s = s.trim().to_ascii_lowercase();
        if s == "day" || s.contains("light") || s.contains("crystal") {
            Self::Day
        } else {
            Self::Night
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Night => "night",
            Self::Day => "day",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub kind: ThemeKind,
    pub rail: Color32,
    pub ground: Color32,
    pub panel: Color32,
    pub raise: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub ink: Color32,
    pub ink_2: Color32,
    pub muted: Color32,
    /// On its way to Drive.
    pub moving: Color32,
    /// Fill of the one main action.
    pub go: Color32,
    pub go_hover: Color32,
    pub go_ink: Color32,
    /// Safely on Drive.
    pub arrived: Color32,
    pub bad: Color32,
    pub bad_fill: Color32,
    pub bad_ink: Color32,
    pub shade: Color32,
}

impl Palette {
    pub fn build(kind: ThemeKind) -> Self {
        let c = Color32::from_rgb;
        match kind {
            ThemeKind::Night => Self {
                kind,
                rail: c(33, 19, 36),
                ground: c(42, 26, 45),
                panel: c(54, 36, 57),
                raise: c(71, 50, 75),
                line: c(82, 60, 86),
                edge: c(143, 118, 147),
                ink: c(250, 244, 249),
                ink_2: c(217, 204, 219),
                muted: c(186, 168, 189),
                moving: c(255, 184, 58),
                go: c(255, 184, 58),
                go_hover: c(255, 203, 107),
                go_ink: c(46, 25, 6),
                arrived: c(140, 217, 192),
                bad: c(255, 147, 133),
                bad_fill: c(184, 48, 40),
                bad_ink: c(255, 246, 244),
                shade: Color32::from_rgba_premultiplied(12, 5, 14, 170),
            },
            ThemeKind::Day => Self {
                kind,
                rail: c(228, 219, 230),
                ground: c(241, 236, 242),
                panel: c(253, 252, 253),
                raise: c(233, 225, 235),
                line: c(218, 207, 221),
                edge: c(138, 114, 142),
                ink: c(43, 24, 46),
                ink_2: c(78, 58, 82),
                muted: c(104, 84, 108),
                moving: c(158, 86, 0),
                go: c(250, 178, 48),
                go_hover: c(255, 196, 92),
                go_ink: c(46, 25, 6),
                arrived: c(0, 108, 84),
                bad: c(174, 36, 28),
                bad_fill: c(174, 36, 28),
                bad_ink: c(255, 246, 244),
                shade: Color32::from_rgba_premultiplied(24, 12, 26, 110),
            },
        }
    }

    pub fn is_dark(&self) -> bool {
        self.kind == ThemeKind::Night
    }

    pub fn apply_to_ctx(&self, ctx: &egui::Context, motion: bool) {
        let mut v = if self.is_dark() { Visuals::dark() } else { Visuals::light() };
        v.panel_fill = self.ground;
        v.window_fill = self.panel;
        v.window_stroke = Stroke::new(1.0_f32, self.line);
        v.window_rounding = Rounding::same(12.0);
        v.menu_rounding = Rounding::same(10.0);
        let shadow = Shadow { offset: vec2(0.0, 10.0), blur: 30.0, spread: 0.0, color: self.shade.gamma_multiply(0.7) };
        v.window_shadow = shadow;
        v.popup_shadow = shadow;
        v.extreme_bg_color = self.ground;
        v.faint_bg_color = self.ground;
        v.code_bg_color = self.ground;
        v.hyperlink_color = self.moving;
        v.striped = false;
        let round = Rounding::same(8.0);
        for (w, fill, edge) in [
            (&mut v.widgets.noninteractive, self.panel, self.line),
            (&mut v.widgets.inactive, self.ground, self.edge),
            (&mut v.widgets.hovered, self.raise, self.ink_2),
            (&mut v.widgets.active, self.raise, self.moving),
            (&mut v.widgets.open, self.raise, self.moving),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0_f32, edge);
            w.fg_stroke = Stroke::new(1.5_f32, self.ink);
            w.rounding = round;
            w.expansion = 0.0;
        }
        v.selection.bg_fill = self.moving.gamma_multiply(0.32);
        v.selection.stroke = Stroke::new(2.0_f32, self.moving);
        ctx.set_visuals(v);

        let mut style = (*ctx.style()).clone();
        // Zero when Windows animation effects are off; every helper below reads it.
        style.animation_time = if motion { 0.14 } else { 0.0 };
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 7.0);
        style.spacing.interact_size.y = 34.0;
        style.spacing.icon_width = 18.0;
        style.spacing.icon_width_inner = 10.0;
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.text_styles = [
            (TextStyle::Heading, display(20.0)),
            (TextStyle::Body, body(14.0)),
            (TextStyle::Button, body(14.0)),
            (TextStyle::Small, body(12.5)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        ctx.set_style(style);
    }
}

// --- Type

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Windows' own icon font (Segoe Fluent Icons, or MDL2 on Windows 10).
pub mod icon {
    pub const HOME: &str = "\u{E80F}";
    pub const LAPTOP: &str = "\u{E7F8}";
    pub const CLOUD: &str = "\u{E753}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const OPEN: &str = "\u{E838}";
    pub const FILE: &str = "\u{E8A5}";
    pub const DRIVE: &str = "\u{E8CE}";
    pub const LIST: &str = "\u{E8FD}";
    pub const PERSON: &str = "\u{E77B}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SEARCH: &str = "\u{E721}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const EYE: &str = "\u{E7B3}";
    pub const UPLOAD: &str = "\u{E898}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const CHECK: &str = "\u{E73E}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const INFO: &str = "\u{E946}";
    pub const TRASH: &str = "\u{E74D}";
    pub const UP: &str = "\u{E70E}";
    pub const DOWN: &str = "\u{E70D}";
    pub const CLOSE: &str = "\u{E711}";
    pub const ADD: &str = "\u{E710}";
    pub const COPY: &str = "\u{E8C8}";
    pub const SAVE: &str = "\u{E74E}";
    pub const LINK: &str = "\u{E71B}";
}

/// One line of text cut with an ellipsis at `width`.
pub fn clipped(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
    ui.fonts(|f| f.layout_job(job))
}

/// A row laid out from the right edge, for actions with a label on their left.
pub fn row_from_right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), 38.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add).inner
}

/// Section heading with its actions at the right edge.
pub fn title_row(ui: &mut Ui, p: &Palette, text: &str, actions: impl FnOnce(&mut Ui)) {
    row_from_right(ui, |ui| {
        actions(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| line(ui, text, display(19.0), p.ink));
    });
}

/// `1 file`, `3 files`.
pub fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

pub fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).font(display(19.0)).color(p.ink));
}

/// Supporting text. Wraps at a readable measure.
pub fn note(ui: &mut Ui, p: &Palette, text: &str) {
    let w = ui.available_width().min(620.0);
    ui.allocate_ui(vec2(w, 0.0), |ui| {
        ui.add(egui::Label::new(RichText::new(text).font(body(13.0)).color(p.muted)).wrap());
    });
}

/// One-line label that truncates and shows the rest on hover.
pub fn line(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(RichText::new(text).font(font).color(color)).truncate())
}

// --- Motion

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Moves a value toward its target, fast then settling, and can be interrupted at any
/// point. Jumps straight there when Windows animation effects are off.
pub fn glide(ctx: &egui::Context, id: Id, target: f32) -> f32 {
    ease_to(ctx, id, target, ctx.input(|i| i.stable_dt), Duration::ZERO)
}

/// `glide` for figures that change with the copy. Several of them are always on the
/// move, so they ease at 30 frames a second to keep the processor free for rclone.
/// (egui takes one 17 ms frame off any delay it is given.)
pub fn drift(ctx: &egui::Context, id: Id, target: f32) -> f32 {
    ease_to(ctx, id, target, ctx.input(|i| i.unstable_dt), Duration::from_millis(50))
}

/// A highlight moving between two places: the edge in front goes first and the one
/// behind catches up, so it stretches on the way.
pub fn stretch(ctx: &egui::Context, id: Id, a: f32, b: f32) -> (f32, f32) {
    let ahead = ctx.data(|d| d.get_temp::<f32>(id.with("a"))).is_some_and(|now| a > now);
    let (slow, fast) = (11.0, 24.0);
    let dt = ctx.input(|i| i.stable_dt);
    let (ra, rb) = if ahead { (slow, fast) } else { (fast, slow) };
    (ease_at(ctx, id.with("a"), a, dt, Duration::ZERO, ra), ease_at(ctx, id.with("b"), b, dt, Duration::ZERO, rb))
}

/// Eases out a touch past the end and comes back.
pub fn settle(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.2 * u.powi(3) + 1.2 * u.powi(2)
}

/// Starts the count of panels, so each can arrive a moment after the one above it.
pub fn start_page(ctx: &egui::Context, since: f32, distance: f32) {
    ctx.data_mut(|d| d.insert_temp(Id::new("page"), (since, distance, 0u32)));
}

/// Brings one block of the page into place, in its turn.
pub fn arrive<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (since, distance, turn) = ui.data_mut(|d| {
        let page = d.get_temp_mut_or(Id::new("page"), (f32::INFINITY, 0.0_f32, 0u32));
        page.2 += 1;
        *page
    });
    rise(ui, ((since - (turn - 1).min(6) as f32 * 0.045) / 0.3).clamp(0.0, 1.0), distance, add)
}

fn ease_to(ctx: &egui::Context, id: Id, target: f32, dt: f32, next: Duration) -> f32 {
    ease_at(ctx, id, target, dt, next, 14.0)
}

fn ease_at(ctx: &egui::Context, id: Id, target: f32, dt: f32, next: Duration, rate: f32) -> f32 {
    let from = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(target);
    let mut now = from + (target - from) * (1.0 - (-dt.min(0.05) * rate).exp());
    let close = (target.abs() * 0.002).max(0.0005);
    if ctx.style().animation_time <= 0.0 || (target - now).abs() <= close {
        now = target;
    } else {
        ctx.request_repaint_after(next);
    }
    ctx.data_mut(|d| d.insert_temp(id, now));
    now
}

/// Shows its content rising into place. `t` runs from 0 to 1.
pub fn rise<R>(ui: &mut Ui, t: f32, distance: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    if t >= 1.0 {
        return add(ui);
    }
    let e = ease_out(t);
    ui.ctx().request_repaint();
    let shift = egui::emath::TSTransform::from_translation(vec2(0.0, (1.0 - e) * distance));
    ui.with_visual_transform(shift, |ui| {
        ui.multiply_opacity(e);
        add(ui)
    })
    .inner
}

fn hover_t(ui: &Ui, r: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(r.id, r.hovered(), ui.style().animation_time)
}

fn focus_ring(ui: &Ui, p: &Palette, r: &Response, round: f32) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(3.0), Rounding::same(round + 3.0), Stroke::new(2.0_f32, p.ink));
    }
}

// --- Surfaces

/// The one raised surface. Panels are never put inside panels.
pub fn panel<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    arrive(ui, |ui| panel_frame(ui, p, add))
}

fn panel_frame<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::none()
        .fill(p.panel)
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(22.0, 18.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Two panels side by side with matching heights; stacked when the window is narrow.
pub fn pair<A>(ui: &mut Ui, p: &Palette, app: &mut A, id: &str, left: impl FnOnce(&mut A, &mut Ui), right: impl FnOnce(&mut A, &mut Ui)) {
    const GAP: f32 = 16.0;
    let full = ui.available_width();
    if full < 820.0 {
        panel(ui, p, |ui| left(app, ui));
        ui.add_space(GAP - 8.0);
        panel(ui, p, |ui| right(app, ui));
        return;
    }
    let id = Id::new(("pair", id));
    arrive(ui, |ui| side_by_side(ui, p, app, id, GAP, left, right));
}

fn side_by_side<A>(ui: &mut Ui, p: &Palette, app: &mut A, id: Id, gap: f32, left: impl FnOnce(&mut A, &mut Ui), right: impl FnOnce(&mut A, &mut Ui)) {
    let full = ui.available_width();
    let w = (full - gap) / 2.0;
    let last = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let top = ui.cursor().min;
    let mut tallest = 0.0_f32;
    let mut side = |ui: &mut Ui, x: f32, add: &mut dyn FnMut(&mut Ui)| {
        let rect = Rect::from_min_size(Pos2::new(x, top.y), vec2(w, last));
        ui.painter().rect_filled(rect, Rounding::same(14.0), p.panel);
        let inner = Rect::from_min_size(rect.min + vec2(22.0, 18.0), vec2(w - 44.0, f32::INFINITY));
        let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
        child.set_width(w - 44.0);
        add(&mut child);
        tallest = tallest.max(child.min_rect().height() + 36.0);
    };
    let (mut left, mut right) = (Some(left), Some(right));
    side(ui, top.x, &mut |ui| left.take().unwrap()(app, ui));
    side(ui, top.x + w + gap, &mut |ui| right.take().unwrap()(app, ui));
    if (tallest - last).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, tallest));
        ui.ctx().request_repaint();
    }
    ui.allocate_space(vec2(full, tallest));
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone {
    Plain,
    Moving,
    Arrived,
    Bad,
}

impl Tone {
    pub fn ink(self, p: &Palette) -> Color32 {
        match self {
            Tone::Plain => p.ink_2,
            Tone::Moving => p.moving,
            Tone::Arrived => p.arrived,
            Tone::Bad => p.bad,
        }
    }
}

/// Something the user should act on, with its action beside it.
pub fn notice(ui: &mut Ui, p: &Palette, tone: Tone, title: &str, detail: &str, actions: impl FnOnce(&mut Ui)) {
    let ink = tone.ink(p);
    let icon = if tone == Tone::Arrived { icon::CHECK } else if tone == Tone::Plain { icon::INFO } else { icon::WARNING };
    arrive(ui, |ui| Frame::none()
        .fill(mix(p.panel, ink, 0.12))
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(20.0, 14.0))
        .show(ui, |ui| {
            row_from_right(ui, |ui| {
                actions(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(icon).font(icon_font(20.0)).color(ink));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(title).font(semibold(14.5)).color(p.ink));
                        if !detail.is_empty() {
                            ui.add(egui::Label::new(RichText::new(detail).font(body(13.0)).color(p.ink_2)).wrap());
                        }
                    });
                });
            });
        }));
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

/// Icon and word in the colour of its state. No box around it.
pub fn state_word(ui: &mut Ui, p: &Palette, icon: &str, text: &str, tone: Tone) {
    let c = tone.ink(p);
    let part = |font| egui::TextFormat { font_id: font, color: c, valign: Align::Center, ..Default::default() };
    let mut job = LayoutJob::default();
    job.append(icon, 0.0, part(icon_font(13.0)));
    job.append(text, 6.0, part(semibold(13.0)));
    ui.label(job);
}

pub fn glyph(ui: &mut Ui, icon: &str, size: f32, color: Color32) {
    ui.label(RichText::new(icon).font(icon_font(size)).color(color));
}

/// A figure and what it counts.
pub fn figure(ui: &mut Ui, p: &Palette, value: &str, label: &str, tone: Tone) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let c = if tone == Tone::Plain { p.ink } else { tone.ink(p) };
        line(ui, value, display(25.0), c);
        line(ui, label, body(13.0), p.muted);
    });
}

// --- Controls

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Btn {
    Go,
    Plain,
    Danger,
}

pub fn button(ui: &mut Ui, p: &Palette, kind: Btn, icon: &str, text: &str) -> Response {
    wait_button(ui, p, kind, icon, text, "", false)
}

/// A button for work that takes a moment. While `busy` it turns a ring, says `doing` and
/// takes no clicks. It keeps one width, so nothing beside it jumps.
pub fn wait_button(ui: &mut Ui, p: &Palette, kind: Btn, icon: &str, text: &str, doing: &str, busy: bool) -> Response {
    let (base, over, fg) = match kind {
        Btn::Go => (p.go, p.go_hover, p.go_ink),
        Btn::Plain => (p.raise, mix(p.raise, p.ink, 0.12), p.ink),
        Btn::Danger => (p.bad_fill, mix(p.bad_fill, p.bad_ink, 0.14), p.bad_ink),
    };
    let measure = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), semibold(14.0), fg);
    let (idle, wait) = (measure(text), measure(doing));
    let mark = |shown: bool| if shown { 24.0 } else { 0.0 };
    let (idle_w, wait_w) = (idle.size().x + mark(!icon.is_empty()), wait.size().x + mark(!doing.is_empty()));
    let size = vec2(idle_w.max(wait_w) + 30.0, 38.0);
    let (rect, resp) = ui.allocate_exact_size(size, if busy { Sense::hover() } else { Sense::click() });
    let (label, text) = if busy { (wait, doing) } else { (idle, text) };
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled() && !busy, text));
    if ui.is_rect_visible(rect) {
        let press = ui.ctx().animate_bool_with_time(resp.id.with("press"), resp.is_pointer_button_down_on(), ui.style().animation_time * 0.6);
        let r = rect.shrink(ease_out(press) * 2.0);
        ui.painter().rect_filled(r, Rounding::same(9.0), mix(base, over, if busy { 0.0 } else { hover_t(ui, &resp) }));
        let left = rect.center().x - if busy { wait_w } else { idle_w } / 2.0;
        if busy {
            turning_ring(ui, Pos2::new(left + 7.0, rect.center().y), 6.5, fg);
        } else if !icon.is_empty() {
            ui.painter().text(Pos2::new(left - 1.0, rect.center().y), Align2::LEFT_CENTER, icon, icon_font(15.0), fg);
        }
        let at = Pos2::new(left + mark(busy || !icon.is_empty()), rect.center().y - label.size().y / 2.0);
        ui.painter().galley(at, label, fg);
        focus_ring(ui, p, &resp, 9.0);
    }
    resp
}

/// Three quarters of a ring, turning while work goes on; still when motion is off.
fn turning_ring(ui: &Ui, c: Pos2, r: f32, color: Color32) {
    let mut from = 0.0;
    if ui.style().animation_time > 0.0 {
        from = (ui.input(|i| i.time) * 5.5 % std::f64::consts::TAU) as f32;
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    let points = (0..=20).map(|i| c + Vec2::angled(from + i as f32 / 20.0 * 4.7) * r).collect();
    ui.painter().add(egui::Shape::line(points, Stroke::new(2.0_f32, color)));
}

/// A named thing with a cross to take it away. True when the cross is pressed.
pub fn tag(ui: &mut Ui, p: &Palette, text: &str, tip: &str, remove: &str) -> bool {
    let label = clipped(ui, text, body(14.0), p.ink, 300.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(label.size().x + 50.0, 36.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(9.0), p.raise);
    ui.painter().galley(Pos2::new(rect.min.x + 14.0, rect.center().y - label.size().y / 2.0), label, p.ink);
    let cross = Rect::from_min_max(Pos2::new(rect.max.x - 34.0, rect.min.y), rect.max);
    let hit = ui.interact(cross, resp.id.with("cross"), Sense::click());
    hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), remove));
    let t = hover_t(ui, &hit);
    ui.painter().rect_filled(cross.shrink(4.0), Rounding::same(6.0), p.bad.gamma_multiply(t * 0.25));
    ui.painter().text(cross.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(10.0), mix(p.ink_2, p.ink, t));
    focus_ring(ui, p, &hit, 6.0);
    resp.on_hover_text(tip);
    hit.on_hover_text(remove).clicked()
}

/// Icon-only button; the label is its tooltip and accessible name.
pub fn icon_button(ui: &mut Ui, p: &Palette, icon: &str, label: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let t = hover_t(ui, &resp);
    ui.painter().rect_filled(rect, Rounding::same(8.0), p.raise.gamma_multiply(t));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, icon_font(15.0), mix(p.ink_2, p.ink, t));
    focus_ring(ui, p, &resp, 8.0);
    resp.on_hover_text(label)
}

/// A choice between a few options; the highlight slides to the picked one.
pub fn segments<T: PartialEq + Copy>(ui: &mut Ui, p: &Palette, id: &str, options: &[(T, &str)], value: &mut T) -> bool {
    let labels: Vec<_> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap((*l).to_owned(), semibold(13.0), Color32::PLACEHOLDER))
        .collect();
    let widths: Vec<f32> = labels.iter().map(|g| g.size().x + 26.0).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, 38.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(10.0), p.ground);
    let picked = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    let base = Id::new(("segments", id));
    let offset: f32 = widths[..picked].iter().sum();
    let (a, b) = stretch(ui.ctx(), base, offset, offset + widths[picked]);
    let at = rect.min + Vec2::splat(3.0);
    let thumb = Rect::from_min_max(at + vec2(a, 0.0), at + vec2(b, 32.0));
    ui.painter().rect_filled(thumb, Rounding::same(8.0), p.raise);
    let mut changed = false;
    let mut left = rect.min.x + 3.0;
    for (i, ((v, name), label)) in options.iter().zip(labels).enumerate() {
        let r = Rect::from_min_size(Pos2::new(left, rect.min.y + 3.0), vec2(widths[i], 32.0));
        left += widths[i];
        let resp = ui.interact(r, base.with(i), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), i == picked, *name));
        let c = if i == picked || resp.hovered() { p.ink } else { p.muted };
        let at = r.center() - label.size() / 2.0;
        ui.painter().galley_with_override_text_color(at, label, c);
        focus_ring(ui, p, &resp, 8.0);
        if resp.clicked() && *v != *value {
            *value = *v;
            changed = true;
        }
    }
    changed
}

pub fn switch(ui: &mut Ui, p: &Palette, on: &mut bool, label: &str) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(46.0, 34.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, label));
    let t = ease_out(ui.ctx().animate_bool_with_time(resp.id, *on, ui.style().animation_time));
    let track = Rect::from_center_size(rect.center(), vec2(42.0, 24.0));
    ui.painter().rect(track, Rounding::same(12.0), mix(p.ground, p.go, t), Stroke::new(1.5_f32, mix(p.edge, p.go, t)));
    let x = egui::lerp(track.min.x + 12.0..=track.max.x - 12.0, t);
    // The knob is widest half way across, as if it were pulled.
    let wide = 15.0 + 7.0 * (t * std::f32::consts::PI).sin();
    let knob = Rect::from_center_size(Pos2::new(x, track.center().y), vec2(wide, 15.0));
    ui.painter().rect_filled(knob, Rounding::same(7.5), mix(p.ink_2, p.go_ink, t));
    focus_ring(ui, p, &resp, 12.0);
    resp
}

/// Tick box with its label; the whole of it can be clicked.
pub fn tick(ui: &mut Ui, p: &Palette, on: &mut bool, label: &str) -> Response {
    let text = clipped(ui, label, body(14.0), p.ink, ui.available_width() - 30.0);
    let gap = if label.is_empty() { 0.0 } else { 9.0 };
    let (rect, mut resp) = ui.allocate_exact_size(vec2(20.0 + gap + text.size().x, 32.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, label));
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, ui.style().animation_time);
    let square = Rect::from_center_size(Pos2::new(rect.min.x + 10.0, rect.center().y), Vec2::splat(18.0));
    let edge = mix(if resp.hovered() { p.ink } else { p.edge }, p.go, t);
    ui.painter().rect(square, Rounding::same(5.0), mix(p.ground, p.go, t), Stroke::new(1.5_f32, edge));
    if t > 0.0 {
        ui.painter().text(square.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(12.0), p.go_ink.gamma_multiply(t));
    }
    let at = Pos2::new(rect.min.x + 20.0 + gap, rect.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, p.ink);
    focus_ring(ui, p, &resp, 5.0);
    resp
}

/// Label and help on the left, control on the right.
pub fn setting(ui: &mut Ui, p: &Palette, label: &str, help: &str, control: impl FnOnce(&mut Ui)) {
    row_from_right(ui, |ui| {
        control(ui);
        ui.add_space(16.0);
        let name = egui::Label::new(RichText::new(label).font(body(14.0)).color(p.ink)).wrap();
        if help.is_empty() {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(name));
            return;
        }
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(name);
            ui.add(egui::Label::new(RichText::new(help).font(body(12.5)).color(p.muted)).wrap());
        });
    });
    ui.add_space(6.0);
}

/// Labelled text field: label above, full-width field below.
pub fn field(ui: &mut Ui, p: &Palette, label: &str, edit: egui::TextEdit<'_>) -> Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let name = ui.label(RichText::new(label).font(body(13.0)).color(p.ink_2));
        ui.add(edit.margin(Margin::symmetric(11.0, 9.0))).labelled_by(name.id)
    })
    .inner
}

pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(Margin::symmetric(11.0, 9.0)))
}

/// Table header cell.
pub fn th(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).font(body(12.5)).color(p.muted));
}

/// One place in the side rail. Its highlight is drawn by the rail, so it can slide.
pub fn nav_item(ui: &mut Ui, p: &Palette, icon: &str, label: &str, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, active, label));
    let t = hover_t(ui, &resp);
    if !active {
        ui.painter().rect_filled(rect, Rounding::same(10.0), p.panel.gamma_multiply(t * 0.7));
    }
    let on = ui.ctx().animate_bool_with_time(resp.id.with("on"), active, ui.style().animation_time);
    let text = mix(p.ink_2, p.ink, on.max(t));
    ui.painter().text(Pos2::new(rect.min.x + 14.0, rect.center().y), Align2::LEFT_CENTER, icon, icon_font(16.0), mix(text, p.moving, on));
    let font = if active { semibold(14.0) } else { body(14.0) };
    ui.painter().text(Pos2::new(rect.min.x + 42.0, rect.center().y), Align2::LEFT_CENTER, label, font, text);
    focus_ring(ui, p, &resp, 10.0);
    resp
}

pub fn progress_bar(ui: &mut Ui, p: &Palette, id: &str, fraction: f32, tone: Tone, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(40.0), height), Sense::hover());
    let round = Rounding::same(height / 2.0);
    ui.painter().rect_filled(rect, round, p.line);
    let f = drift(ui.ctx(), Id::new(("bar", id)), fraction.clamp(0.0, 1.0));
    if f > 0.001 {
        let fill = Rect::from_min_size(rect.min, vec2((rect.width() * f).max(height), height));
        ui.painter().rect_filled(fill, round, tone.ink(p));
    }
}

// --- The crossing: one lane per folder, this laptop on the left, Drive on the right

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lane {
    /// Switched off by the user.
    Off,
    /// Not copied yet.
    Waiting,
    /// On its way, with the share that has crossed.
    Moving(f32),
    /// Stopped part way.
    Held,
    Arrived,
    Trouble,
}

pub struct LaneRow<'a> {
    pub id: Id,
    pub name: &'a str,
    pub path: &'a str,
    pub drive: &'a str,
    pub state: &'a str,
    pub lane: Lane,
    /// Seconds of drift for the direction marks; stands still when motion is off.
    pub flow: f32,
    /// 0 to 1 while the lane draws itself on launch.
    pub reveal: f32,
}

pub const LANE_ACTIONS: f32 = 76.0;

/// The bank widths every row shares, so the lanes line up.
pub fn banks(width: f32) -> (f32, f32) {
    let bank = (width * 0.25).clamp(150.0, 270.0);
    (bank, bank)
}

pub fn lane_row(ui: &mut Ui, p: &Palette, row: LaneRow<'_>, actions: impl FnOnce(&mut Ui)) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let (l, r) = banks(rect.width() - LANE_ACTIONS);
    let y = rect.center().y;
    let off = row.lane == Lane::Off;
    let ink = if off { p.muted } else { p.ink };

    let name = clipped(ui, row.name, semibold(15.0), ink, l);
    let path = clipped(ui, row.path, body(12.5), p.muted, l);
    ui.painter().galley(Pos2::new(rect.min.x, y - 19.0), name, ink);
    ui.painter().galley(Pos2::new(rect.min.x, y + 2.0), path, p.muted);

    let right = rect.max.x - LANE_ACTIONS - r;
    let tone = match row.lane {
        Lane::Moving(_) | Lane::Held => p.moving,
        Lane::Arrived => p.arrived,
        Lane::Trouble => p.bad,
        Lane::Off | Lane::Waiting => p.muted,
    };
    let drive = clipped(ui, row.drive, body(13.5), if off { p.muted } else { p.ink_2 }, r);
    let state = clipped(ui, row.state, semibold(12.5), tone, r);
    ui.painter().galley(Pos2::new(right, y - 19.0), drive, p.ink_2);
    ui.painter().galley(Pos2::new(right, y + 2.0), state, tone);

    let (x0, x1) = (rect.min.x + l + 18.0, right - 22.0);
    track(ui, p, row.id, x0, x1, y, row.lane, row.flow, row.reveal);

    let act = Rect::from_min_max(Pos2::new(rect.max.x - LANE_ACTIONS, rect.min.y), rect.max);
    let mut child = ui.new_child(UiBuilder::new().max_rect(act).layout(Layout::right_to_left(Align::Center)));
    child.spacing_mut().item_spacing.x = 2.0;
    actions(&mut child);
    resp.on_hover_ui(|ui| {
        ui.label(row.path);
        ui.label(RichText::new(row.drive).color(p.ink_2));
    });
}

fn track(ui: &Ui, p: &Palette, id: Id, x0: f32, x1: f32, y: f32, lane: Lane, flow: f32, reveal: f32) {
    let painter = ui.painter();
    let end = egui::lerp(x0..=x1, ease_out(reveal));
    let at = |x: f32| Pos2::new(x, y);
    let dashes = |a: f32, b: f32, c: Color32| {
        if b > a {
            painter.extend(Shape::dashed_line(&[at(a), at(b)], Stroke::new(2.0_f32, c), 3.0, 8.0));
        }
    };
    // One ring spreads when a folder arrives. The first frame never animates, so folders
    // that were finished before the window opened stay calm.
    let landed = ui.ctx().animate_bool_with_time(id.with("landed"), lane == Lane::Arrived, ui.style().animation_time * 6.0);
    match lane {
        Lane::Off => {}
        Lane::Waiting => dashes(x0, end, p.edge),
        Lane::Held => {
            dashes(x0, end, p.edge);
            painter.circle_filled(at(x0), 9.0, p.moving);
            painter.text(at(x0), Align2::CENTER_CENTER, icon::PAUSE, icon_font(9.0), p.go_ink);
        }
        Lane::Trouble => {
            painter.line_segment([at(x0), at(end)], Stroke::new(3.0_f32, p.bad));
            painter.circle_filled(at(end), 9.0, p.bad);
            painter.text(at(end), Align2::CENTER_CENTER, "!", display(13.0), p.panel);
        }
        Lane::Arrived => {
            painter.line_segment([at(x0), at(end)], Stroke::new(3.0_f32, mix(p.moving, p.arrived, landed * 2.0)));
            if landed < 1.0 {
                let ring = Stroke::new(2.5_f32, p.arrived.gamma_multiply(1.0 - landed));
                painter.circle_stroke(at(end), 9.0 + 18.0 * ease_out(landed), ring);
            }
            painter.circle_filled(at(end), 9.0 * settle(landed * 2.0), p.arrived);
            painter.text(at(end), Align2::CENTER_CENTER, icon::CHECK, icon_font(10.0), p.panel);
        }
        Lane::Moving(f) => {
            let f = drift(ui.ctx(), id, f.clamp(0.0, 1.0));
            let head = egui::lerp(x0..=x1, f).min(end);
            arrows(painter, head + 16.0, end, y, flow, p.moving);
            painter.line_segment([at(x0), at(head)], Stroke::new(4.0_f32, p.moving));
            painter.circle_filled(at(head), 11.0, p.moving.gamma_multiply(0.25));
            painter.circle_filled(at(head), 6.0, p.moving);
        }
    }
}

/// Direction marks drifting toward Drive over the stretch still to cross.
fn arrows(painter: &Painter, a: f32, b: f32, y: f32, flow: f32, color: Color32) {
    const STEP: f32 = 22.0;
    let mut x = a + (flow * 26.0).rem_euclid(STEP);
    while x < b - 4.0 {
        let edge = ((x - a) / 24.0).min((b - x) / 24.0).clamp(0.0, 1.0);
        let s = Stroke::new(2.0_f32, color.gamma_multiply(0.55 * edge));
        painter.line_segment([Pos2::new(x, y - 4.0), Pos2::new(x + 4.0, y)], s);
        painter.line_segment([Pos2::new(x + 4.0, y), Pos2::new(x, y + 4.0)], s);
        x += STEP;
    }
}

/// A file on its way that is kept on screen while it comes in and while it leaves.
pub struct Thread {
    pub name: String,
    since: Instant,
    shown: f32,
    done: f32,
    detail: String,
    gone: Option<Instant>,
}

/// Rows for the files moving now. A file that reached Drive turns green, then folds away.
pub fn threads(ui: &mut Ui, p: &Palette, rows: &mut Vec<Thread>, now: &[(String, f32, String)], room: usize) {
    const IN: f32 = 0.22;
    const OUT: f32 = 0.75;
    let still = ui.style().animation_time <= 0.0;
    for row in rows.iter_mut() {
        match now.iter().find(|(n, ..)| *n == row.name) {
            Some((_, done, detail)) => {
                (row.done, row.gone) = (*done, None);
                row.detail.clone_from(detail);
            }
            None => {
                row.gone.get_or_insert_with(Instant::now);
            }
        }
    }
    rows.retain(|r| r.gone.map_or(true, |t| !still && t.elapsed().as_secs_f32() < OUT));
    for (name, done, detail) in now {
        if rows.iter().filter(|r| r.gone.is_none()).count() >= room {
            break;
        }
        if !rows.iter().any(|r| r.name == *name) {
            rows.push(Thread { name: name.clone(), since: Instant::now(), shown: *done, done: *done, detail: detail.clone(), gone: None });
        }
    }
    // Fewer rows asked for: the last ones fold away.
    let mut live = 0;
    for row in rows.iter_mut().filter(|r| r.gone.is_none()) {
        live += 1;
        if live > room {
            row.gone = Some(Instant::now());
        }
    }
    let dt = ui.input(|i| i.unstable_dt).min(0.05);
    let mut moving = false;
    for row in rows.iter_mut() {
        let left = row.gone.map(|t| t.elapsed().as_secs_f32());
        let target = if left.is_some() { 1.0 } else { row.done };
        row.shown = if still { target } else { row.shown + (target - row.shown) * (1.0 - (-dt * 12.0).exp()) };
        let enter = if still { 1.0 } else { ease_out(row.since.elapsed().as_secs_f32() / IN) };
        let fold = left.map_or(1.0, |t| 1.0 - ease_out((t - OUT + IN) / IN));
        moving |= enter < 1.0 || left.is_some() || (target - row.shown).abs() > 0.002;
        let arrived = left.map_or(0.0, |t| ease_out(t / 0.2));
        thread_row(ui, p, &row.name, Some(row.shown), if left.is_some() { "On Drive" } else { &row.detail }, enter * fold, arrived);
    }
    if moving {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
}

/// One file on its way, drawn on the same banks as the folder lanes.
pub fn file_thread(ui: &mut Ui, p: &Palette, id: Id, name: &str, fraction: Option<f32>, detail: &str) {
    let share = fraction.map(|f| drift(ui.ctx(), id, f.clamp(0.0, 1.0)));
    thread_row(ui, p, name, share, detail, 1.0, 0.0);
}

fn thread_row(ui: &mut Ui, p: &Palette, name: &str, share: Option<f32>, detail: &str, open: f32, arrived: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0 * open), Sense::hover());
    let (l, r) = banks(rect.width() - LANE_ACTIONS);
    let y = rect.center().y;
    let ink = p.ink_2.gamma_multiply(open);
    let color = mix(p.moving, p.arrived, arrived);
    let label = clipped(ui, name, body(13.0), ink, l);
    let label_y = y - label.size().y / 2.0;
    ui.painter().galley(Pos2::new(rect.min.x, label_y), label, ink);
    let right = rect.max.x - LANE_ACTIONS - r;
    let tint = if arrived > 0.0 { color.gamma_multiply(open) } else { ink };
    let info = clipped(ui, detail, body(13.0), tint, r + LANE_ACTIONS);
    ui.painter().galley(Pos2::new(right, label_y), info, tint);
    let (x0, x1) = (rect.min.x + l + 18.0, right - 22.0);
    ui.painter().line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], Stroke::new(2.0_f32, p.line.gamma_multiply(open)));
    if let Some(f) = share {
        let head = egui::lerp(x0..=x1, f);
        let c = color.gamma_multiply(open);
        ui.painter().line_segment([Pos2::new(x0, y), Pos2::new(head, y)], Stroke::new(2.0_f32, c));
        ui.painter().circle_filled(Pos2::new(head, y), 4.0 + 2.0 * (arrived * std::f32::consts::PI).sin(), c);
    }
    resp.on_hover_text(name);
}

/// The last minute of upload speed, newest on the right.
pub fn speed_chart(ui: &mut Ui, p: &Palette, history: &[f64], height: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect.expand(6.0));
    let peak = history.iter().copied().fold(0.0_f64, f64::max);
    let top = drift(ui.ctx(), Id::new("chart_top"), (peak * 1.1).max(1024.0) as f32);
    let plot = Rect::from_min_max(rect.min, Pos2::new(rect.max.x - 84.0, rect.max.y - 2.0));
    for (frac, value) in [(0.0_f32, top), (0.5, top / 2.0), (1.0, 0.0)] {
        let y = egui::lerp(plot.min.y + 6.0..=plot.max.y, frac);
        painter.line_segment([Pos2::new(plot.min.x, y), Pos2::new(plot.max.x, y)], Stroke::new(1.0_f32, p.line));
        painter.text(Pos2::new(rect.max.x, y), Align2::RIGHT_CENTER, format!("{}/s", format_bytes_short(value as f64)), body(12.0), p.muted);
    }
    if history.len() < 2 {
        return;
    }
    let step = plot.width() / (history.len() - 1) as f32;
    let pts: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let f = (*v as f32 / top).clamp(0.0, 1.0);
            Pos2::new(plot.min.x + i as f32 * step, egui::lerp(plot.max.y..=plot.min.y + 6.0, f))
        })
        .collect();
    // Rounded between samples, and the newest one eases in instead of jumping.
    let newest = drift(ui.ctx(), Id::new("chart_last"), pts[pts.len() - 1].y);
    let mut curve = Vec::with_capacity(pts.len() * 4);
    let steps = if step > 5.0 { 4 } else { 1 };
    for (i, pair) in pts.windows(2).enumerate() {
        let to = if i + 2 == pts.len() { newest } else { pair[1].y };
        for k in 0..steps {
            let f = k as f32 / steps as f32;
            curve.push(Pos2::new(pair[0].x + step * f, egui::lerp(pair[0].y..=to, f * f * (3.0 - 2.0 * f))));
        }
    }
    curve.push(Pos2::new(plot.max.x, newest));
    let mut mesh = Mesh::default();
    for (i, pt) in curve.iter().enumerate() {
        mesh.colored_vertex(*pt, p.moving.gamma_multiply(0.30));
        mesh.colored_vertex(Pos2::new(pt.x, plot.max.y), p.moving.gamma_multiply(0.02));
        if i > 0 {
            let n = (i * 2) as u32;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n + 1, n);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(curve, Stroke::new(2.0_f32, p.moving)));
    let picked = resp.hover_pos().map(|h| (((h.x - plot.min.x) / step).round().max(0.0) as usize).min(pts.len() - 1));
    if let Some(i) = picked {
        painter.line_segment([Pos2::new(pts[i].x, plot.min.y), Pos2::new(pts[i].x, plot.max.y)], Stroke::new(1.0_f32, p.edge));
        resp.on_hover_text_at_pointer(format!("{}/s", format_bytes_short(history[i])));
    }
    let mark = picked.map_or(Pos2::new(plot.max.x, newest), |i| pts[i]);
    painter.circle_filled(mark, 4.5, p.moving);
}
