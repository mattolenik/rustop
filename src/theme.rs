//! Catppuccin Mocha palette, calendar colours, egui visuals and font.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const BASE: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
pub const MANTLE: Color32 = Color32::from_rgb(0x18, 0x18, 0x25);
pub const SURFACE0: Color32 = Color32::from_rgb(0x31, 0x32, 0x44);
pub const SURFACE1: Color32 = Color32::from_rgb(0x45, 0x47, 0x5a);
pub const SURFACE2: Color32 = Color32::from_rgb(0x58, 0x5b, 0x70);
pub const OVERLAY0: Color32 = Color32::from_rgb(0x6c, 0x70, 0x86);
pub const TEXT: Color32 = Color32::from_rgb(0xcd, 0xd6, 0xf4);
pub const BLUE: Color32 = Color32::from_rgb(0x89, 0xb4, 0xfa);
pub const YELLOW: Color32 = Color32::from_rgb(0xf9, 0xe2, 0xaf);
pub const GREEN: Color32 = Color32::from_rgb(0xa6, 0xe3, 0xa1);
pub const MAUVE: Color32 = Color32::from_rgb(0xcb, 0xa6, 0xf7);
pub const PEACH: Color32 = Color32::from_rgb(0xfa, 0xb3, 0x87);
pub const RED: Color32 = Color32::from_rgb(0xf3, 0x8b, 0xa8);

const MESLO_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";
const NOTO_PATH: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const NOTO_BOLD_PATH: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";

/// Family for bold text (always defined by `apply`).
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Readable text colour on a coloured background.
pub fn on_color(bg: Color32) -> Color32 {
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * lin(bg.r()) + 0.7152 * lin(bg.g()) + 0.0722 * lin(bg.b());
    if l > 0.4 { BASE } else { TEXT }
}

/// A calendar's colour, or blue when it has none.
pub fn cal_color(c: Option<[u8; 3]>) -> Color32 {
    c.map_or(BLUE, |[r, g, b]| Color32::from_rgb(r, g, b))
}

/// Applies the dark palette and, if present, the MesloLGM Nerd Font.
pub fn apply(ctx: &egui::Context) {
    // Matt asked for all text 1.5 px larger; this covers labels without an explicit size.
    ctx.all_styles_mut(|s| s.text_styles.values_mut().for_each(|f| f.size += 1.5));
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
    ctx.set_visuals(v);

    // Missing files are skipped; egui's built-in fonts remain as the last fallback.
    let mut fonts = FontDefinitions::default();
    let mut load = |name: &str, path: &str| {
        let data = std::fs::read(path).ok()?;
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        Some(name.to_string())
    };
    let (noto, noto_bold, meslo) = (load("noto", NOTO_PATH), load("noto-bold", NOTO_BOLD_PATH), load("meslo", MESLO_PATH));
    let chain = |first: &Option<String>, rest: Vec<String>| -> Vec<String> {
        first.iter().cloned().chain(meslo.iter().cloned()).chain(rest).collect()
    };
    let prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let bold_list = if noto_bold.is_some() { chain(&noto_bold, prop.clone()) } else { chain(&noto, prop.clone()) };
    fonts.families.insert(FontFamily::Proportional, chain(&noto, prop));
    fonts.families.insert(FontFamily::Monospace, meslo.iter().cloned().chain(mono).collect());
    fonts.families.insert(bold(), bold_list);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn on_color_contrast() {
        assert_eq!(on_color(Color32::from_rgb(0xa6, 0xe3, 0xa1)), BASE);
        assert_eq!(on_color(Color32::from_rgb(0x71, 0x1a, 0x76)), TEXT);
        assert_eq!(on_color(BLUE), BASE);
        assert_eq!(on_color(BASE), TEXT);
    }
}
