//! The bar's text size and font; colours come from `rustop-common`.

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

/// Bar text size; matched by eye to yambar's `MesloLGM Nerd Font:size=19` (see task 11 report).
pub const FONT_SIZE: f32 = 19.0;

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";

/// Uses the MesloLGM Nerd Font, if present.
pub fn fonts(ctx: &egui::Context) {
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
