use egui::{Color32, Pos2, Rect, Stroke, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogoStatus {
    Idle,
    Syncing,
    Paused,
    Error,
}

impl LogoStatus {
    pub fn of(s: &crate::state::SharedState) -> Self {
        if s.sync.running {
            Self::Syncing
        } else if s.sync.errors > 0 || !s.auth_error.is_empty() {
            Self::Error
        } else if s.checkpoint.resumable || s.user_hold {
            Self::Paused
        } else {
            Self::Idle
        }
    }
}

/// Evaluates the DriveSync geometric logo at normalized coordinates (0..1, 0..1).
/// Matches the icon generated in build.rs for consistent brand identity across
/// Windows Explorer, System Tray, and the in-app header.
pub fn sample_logo_pixel(nx: f32, ny: f32, status: LogoStatus) -> [u8; 4] {
    let cx = nx - 0.5;
    let cy = ny - 0.5;

    let r = 0.44_f32;
    let d_squircle = (cx.abs().powi(4) + cy.abs().powi(4)).powf(0.25) - r;
    if d_squircle > 0.015 {
        return [0, 0, 0, 0];
    }
    let aa_outer = (1.0 - (d_squircle / 0.015).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    let t = (nx * 0.45 + ny * 0.55).clamp(0.0, 1.0);
    let mut r_c = 48.0 + 34.0 * (1.0 - t);
    let mut g_c = 26.0 + 20.0 * (1.0 - t);
    let mut b_c = 52.0 + 36.0 * (1.0 - t);

    // Specular rim highlight
    if d_squircle > -0.025 {
        let rim = 1.0 - ((d_squircle + 0.012).abs() / 0.014).clamp(0.0, 1.0);
        let top_bias = (1.0 - ny * 0.85).clamp(0.2, 1.0);
        r_c += rim * top_bias * 90.0;
        g_c += rim * top_bias * 70.0;
        b_c += rim * top_bias * 92.0;
    }

    // Sea-glass tray
    let tray_y = 0.72;
    let in_tray = nx >= 0.23 && nx <= 0.77 && ny >= tray_y - 0.045 && ny <= tray_y + 0.045;
    let left_post = nx >= 0.23 && nx <= 0.305 && ny >= 0.56 && ny <= tray_y + 0.045;
    let right_post = nx >= 0.695 && nx <= 0.77 && ny >= 0.56 && ny <= tray_y + 0.045;
    if in_tray || left_post || right_post {
        r_c = 140.0;
        g_c = 217.0;
        b_c = 192.0;
    }

    // Marigold arrow
    let dx = (nx - 0.5).abs();
    let shaft = dx <= 0.045 && ny >= 0.26 && ny <= 0.59;
    let wing_dist = ((ny - 0.21) - dx).abs();
    let wing = ny >= 0.21 && ny <= 0.42 && dx <= 0.20 && wing_dist <= 0.055;
    if shaft || wing {
        let gy = ((ny - 0.21) / 0.38).clamp(0.0, 1.0);
        r_c = 255.0;
        g_c = 196.0 - gy * 24.0;
        b_c = 78.0 - gy * 40.0;
    }

    // Optional live status beacon in top-right corner for tray clarity
    if status != LogoStatus::Idle {
        let bx = nx - 0.80;
        let by = ny - 0.20;
        let dist = (bx * bx + by * by).sqrt();
        if dist < 0.145 {
            if dist > 0.105 {
                r_c = 12.0;
                g_c = 16.0;
                b_c = 24.0;
            } else {
                match status {
                    LogoStatus::Syncing => {
                        r_c = 56.0;
                        g_c = 217.0;
                        b_c = 169.0;
                    }
                    LogoStatus::Paused => {
                        r_c = 245.0;
                        g_c = 179.0;
                        b_c = 66.0;
                    }
                    LogoStatus::Error => {
                        r_c = 244.0;
                        g_c = 96.0;
                        b_c = 96.0;
                    }
                    LogoStatus::Idle => {}
                }
            }
        }
    }

    [
        r_c.clamp(0.0, 255.0) as u8,
        g_c.clamp(0.0, 255.0) as u8,
        b_c.clamp(0.0, 255.0) as u8,
        (aa_outer * 255.0) as u8,
    ]
}

pub fn render_rgba(size: u32, status: LogoStatus) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let denom = (size as f32 - 1.0).max(1.0);
    for y in 0..size {
        let ny = y as f32 / denom;
        for x in 0..size {
            let nx = x as f32 / denom;
            out.extend_from_slice(&sample_logo_pixel(nx, ny, status));
        }
    }
    out
}

pub fn egui_icon_data() -> egui::IconData {
    let size = 64u32;
    egui::IconData {
        rgba: render_rgba(size, LogoStatus::Idle),
        width: size,
        height: size,
    }
}

/// Draws a crisp, hardware-accelerated vector DriveSync logo at the given rect in egui.
pub fn paint_vector_logo(painter: &egui::Painter, rect: Rect, status: LogoStatus, pulse: f32) {
    let s = rect.width().min(rect.height());
    let center = rect.center();
    let box_rect = Rect::from_center_size(center, Vec2::splat(s));

    painter.rect_filled(box_rect, s * 0.24, Color32::from_rgb(82, 46, 88));

    let p = |nx: f32, ny: f32| -> Pos2 {
        Pos2::new(box_rect.min.x + nx * s, box_rect.min.y + ny * s)
    };

    let tray_stroke = Stroke::new((s * 0.085).max(1.8), Color32::from_rgb(140, 217, 192));
    let tray_pts = vec![p(0.25, 0.58), p(0.25, 0.74), p(0.75, 0.74), p(0.75, 0.58)];
    painter.line_segment([tray_pts[0], tray_pts[1]], tray_stroke);
    painter.line_segment([tray_pts[1], tray_pts[2]], tray_stroke);
    painter.line_segment([tray_pts[2], tray_pts[3]], tray_stroke);
    for pt in &tray_pts {
        painter.circle_filled(*pt, tray_stroke.width * 0.45, tray_stroke.color);
    }

    // Animated subtle lift when syncing
    let lift = if status == LogoStatus::Syncing {
        -s * 0.025 * pulse.sin().abs()
    } else {
        0.0
    };
    let arrow_color = Color32::from_rgb(255, 184, 58);
    let arrow_stroke = Stroke::new((s * 0.095).max(2.0), arrow_color);

    let top = p(0.50, 0.22) + Vec2::new(0.0, lift);
    let bot = p(0.50, 0.60) + Vec2::new(0.0, lift);
    let left_w = p(0.32, 0.40) + Vec2::new(0.0, lift);
    let right_w = p(0.68, 0.40) + Vec2::new(0.0, lift);

    painter.line_segment([bot, top], arrow_stroke);
    painter.line_segment([left_w, top], arrow_stroke);
    painter.line_segment([right_w, top], arrow_stroke);
    painter.circle_filled(top, arrow_stroke.width * 0.48, arrow_color);
    painter.circle_filled(bot, arrow_stroke.width * 0.45, arrow_color);
    painter.circle_filled(left_w, arrow_stroke.width * 0.45, arrow_color);
    painter.circle_filled(right_w, arrow_stroke.width * 0.45, arrow_color);

    // Live status dot
    if status != LogoStatus::Idle {
        let dot_pos = p(0.84, 0.16);
        let dot_color = match status {
            LogoStatus::Syncing => Color32::from_rgb(56, 217, 169),
            LogoStatus::Paused => Color32::from_rgb(245, 179, 66),
            LogoStatus::Error => Color32::from_rgb(244, 96, 96),
            LogoStatus::Idle => Color32::TRANSPARENT,
        };
        painter.circle_filled(dot_pos, s * 0.13, Color32::from_rgb(14, 18, 26));
        painter.circle_filled(dot_pos, s * 0.09, dot_color);
    }
}
