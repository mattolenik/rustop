//! Catppuccin Mocha palette (matches yambar), egui visuals and MesloLGM Nerd Font.

use egui::{Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const TEXT: Color32 = Color32::from_rgb(0xcd, 0xd6, 0xf4);
pub const DIM: Color32 = Color32::from_rgb(0x6c, 0x70, 0x86);
pub const ACCENT: Color32 = Color32::from_rgb(0x89, 0xb4, 0xfa);
pub const WARN: Color32 = Color32::from_rgb(0xf9, 0xe2, 0xaf);
pub const LINE: Color32 = Color32::from_rgb(0x45, 0x47, 0x5a);
/// Dark text on highlighted backgrounds.
pub const DARK: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
pub const BG: Color32 = Color32::BLACK;

/// Default text size.
pub const FONT_SIZE: f32 = 19.0;

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";
const BOLD_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Bold.ttf";
/// Font family for match highlights; always registered (falls back to the regular fonts).
pub const BOLD: &str = "bold";

/// Applies the dark palette and, if present, the MesloLGM Nerd Font (regular and bold).
pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.panel_fill = BG;
    v.window_fill = BG;
    // A blinking cursor would repaint twice a second while the launcher sits open.
    v.text_cursor.blink = false;
    ctx.set_visuals(v);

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
