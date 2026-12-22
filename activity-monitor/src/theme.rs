//! Catppuccin Mocha palette, value-to-colour scales, egui visuals and font.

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
pub const RED: Color32 = Color32::from_rgb(0xf3, 0x8b, 0xa8);

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";

/// Background for a CPU% cell: red, transparent at 0% and opaque at 100%+.
pub fn cpu_fill(pct: f32) -> Color32 {
    let a = ((pct / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(RED.r(), RED.g(), RED.b(), a)
}

/// Text colour that stays readable on top of [`cpu_fill`].
pub fn cpu_text(pct: f32) -> Color32 {
    if pct > 50.0 { BASE } else { TEXT }
}

/// Pressure-stall colour: yellow from 10%, red from 40%.
pub fn psi_color(pct: f32) -> Color32 {
    if pct >= 40.0 {
        RED
    } else if pct >= 10.0 {
        YELLOW
    } else {
        TEXT
    }
}

/// Applies the dark palette and, if present, the MesloLGM Nerd Font.
pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.panel_fill = BASE;
    v.window_fill = BASE;
    v.extreme_bg_color = MANTLE;
    v.faint_bg_color = SURFACE0;
    v.hyperlink_color = BLUE;
    v.text_cursor.blink = false; // blinking repaints twice a second while the filter has focus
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_scale() {
        assert_eq!(cpu_fill(0.0).a(), 0);
        assert_eq!(cpu_fill(100.0).a(), 255);
        assert_eq!(cpu_fill(250.0).a(), 255); // clamped
        assert!((cpu_fill(50.0).a() as i32 - 128).abs() <= 1);
        assert_eq!(cpu_text(80.0), BASE);
        assert_eq!(cpu_text(20.0), TEXT);
        assert_eq!(psi_color(9.9), TEXT);
        assert_eq!(psi_color(10.0), YELLOW);
        assert_eq!(psi_color(40.0), RED);
    }
}
