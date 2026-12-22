//! Catppuccin Mocha palette (matches yambar), egui visuals and MesloLGM Nerd Font.

use egui::{Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const TEXT: Color32 = Color32::from_rgb(0xcd, 0xd6, 0xf4);
pub const DIM: Color32 = Color32::from_rgb(0x6c, 0x70, 0x86);
pub const ACCENT: Color32 = Color32::from_rgb(0x89, 0xb4, 0xfa);
pub const WARN: Color32 = Color32::from_rgb(0xf9, 0xe2, 0xaf);
pub const LINE: Color32 = Color32::from_rgb(0x45, 0x47, 0x5a);
pub const URGENT: Color32 = Color32::from_rgb(0xf3, 0x8b, 0xa8);
/// Catppuccin base: dark text on highlighted backgrounds, and the widgets' window fill.
pub const DARK: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
/// Catppuccin surface0: the widgets' separators.
pub const SURFACE0: Color32 = Color32::from_rgb(0x31, 0x32, 0x44);
pub const BG: Color32 = Color32::BLACK;

/// Bar text size; matched by eye to yambar's `MesloLGM Nerd Font:size=19` (see task 11 report).
pub const FONT_SIZE: f32 = 19.0;

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";

/// Applies the dark palette and, if present, the MesloLGM Nerd Font.
pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.panel_fill = BG;
    v.window_fill = BG;
    ctx.set_visuals(v);

    if let Ok(data) = std::fs::read(FONT_PATH) {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("meslo".into(), Arc::new(FontData::from_owned(data)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "meslo".into());
        }
        ctx.set_fonts(fonts);
    }
}
