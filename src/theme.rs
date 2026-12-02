//! Catppuccin Mocha palette (matches yambar/rofi), egui visuals and MesloLGM Nerd Font.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const BASE: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
pub const MANTLE: Color32 = Color32::from_rgb(0x18, 0x18, 0x25);
pub const SURFACE0: Color32 = Color32::from_rgb(0x31, 0x32, 0x44);
pub const SURFACE1: Color32 = Color32::from_rgb(0x45, 0x47, 0x5a);
pub const OVERLAY0: Color32 = Color32::from_rgb(0x6c, 0x70, 0x86);
pub const TEXT: Color32 = Color32::from_rgb(0xcd, 0xd6, 0xf4);
pub const BLUE: Color32 = Color32::from_rgb(0x89, 0xb4, 0xfa);
pub const YELLOW: Color32 = Color32::from_rgb(0xf9, 0xe2, 0xaf);
pub const GREEN: Color32 = Color32::from_rgb(0xa6, 0xe3, 0xa1);
pub const PEACH: Color32 = Color32::from_rgb(0xfa, 0xb3, 0x87);
pub const MAUVE: Color32 = Color32::from_rgb(0xcb, 0xa6, 0xf7);
pub const MAROON: Color32 = Color32::from_rgb(0xeb, 0xa0, 0xac);
pub const CRUST: Color32 = Color32::from_rgb(0x11, 0x11, 0x1b);
pub const RED: Color32 = Color32::from_rgb(0xf3, 0x8b, 0xa8);

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";

/// Applies the dark palette and, if present, the MesloLGM Nerd Font.
pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.panel_fill = BASE;
    v.window_fill = BASE;
    v.extreme_bg_color = MANTLE;
    v.faint_bg_color = SURFACE0;
    v.hyperlink_color = BLUE;
    v.selection.bg_fill = SURFACE1;
    v.selection.stroke.color = BLUE;
    v.widgets.noninteractive.bg_fill = BASE;
    v.widgets.noninteractive.bg_stroke.color = SURFACE0;
    v.widgets.inactive.bg_fill = SURFACE0;
    v.widgets.inactive.weak_bg_fill = SURFACE0;
    v.widgets.hovered.bg_fill = SURFACE1;
    v.widgets.hovered.weak_bg_fill = SURFACE1;
    v.widgets.active.bg_fill = SURFACE1;
    v.widgets.active.weak_bg_fill = SURFACE1;
    v.text_cursor.blink = false; // blinking repaints twice a second while the picker has focus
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
