//! The launcher's text size and fonts; colours come from `rustop-theme`.

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

/// Default text size.
pub const FONT_SIZE: f32 = 19.0;

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";
const BOLD_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Bold.ttf";
/// Font family for match highlights; always registered (falls back to the regular fonts).
pub const BOLD: &str = "bold";

/// Uses the MesloLGM Nerd Font (regular and bold), if present.
pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut bold = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (name, path) in [("meslo", FONT_PATH), ("meslo-bold", BOLD_PATH)] {
        let Ok(data) = std::fs::read(path) else { continue };
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        if name == "meslo" {
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().insert(0, name.into());
            }
        }
        bold.insert(0, name.into());
    }
    fonts.families.insert(FontFamily::Name(BOLD.into()), bold);
    ctx.set_fonts(fonts);
}
