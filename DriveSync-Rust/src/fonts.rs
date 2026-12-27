use egui::{FontData, FontDefinitions, FontFamily};
use std::fs;

/// Uses the faces Windows already has: Bahnschrift for headings and figures, Segoe UI
/// for text, Consolas for the log, and the system icon font. A missing file falls back
/// to egui's own face, so the app still opens.
pub fn install_windows_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut load = |name: &str, files: &[&str]| -> Vec<String> {
        for f in files {
            if let Ok(bytes) = fs::read(format!(r"C:\Windows\Fonts\{f}")) {
                fonts.font_data.insert(name.into(), FontData::from_owned(bytes));
                return vec![name.into()];
            }
        }
        Vec::new()
    };
    let text = load("text", &["segoeui.ttf"]);
    let symbols = load("symbols", &["seguisym.ttf"]);
    let semibold = load("semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let display = load("display", &["bahnschrift.ttf"]);
    let icons = load("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let mono = load("mono", &["consola.ttf"]);

    let base = fonts.families[&FontFamily::Proportional].clone();
    let body = [text, symbols, base].concat();
    let strong = [semibold, body.clone()].concat();
    let log = [mono, fonts.families[&FontFamily::Monospace].clone()].concat();
    for (family, list) in [
        (FontFamily::Name("display".into()), [display, strong.clone()].concat()),
        (FontFamily::Name("semibold".into()), strong),
        (FontFamily::Name("icons".into()), [icons, body.clone()].concat()),
        (FontFamily::Proportional, body),
        (FontFamily::Monospace, log),
    ] {
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
}
