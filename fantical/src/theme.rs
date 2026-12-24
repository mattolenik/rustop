//! Calendar colours and fonts.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use rustop_common::{Palette, contrast};
use std::sync::Arc;

const MESLO_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";
const NOTO_PATH: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const NOTO_BOLD_PATH: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";

/// Family for bold text (always defined by `fonts`).
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Readable text colour on a coloured background.
pub fn on_color(t: &Palette, bg: Color32) -> Color32 {
    if contrast(t.bg, bg) > contrast(t.text, bg) { t.bg } else { t.text }
}

/// A calendar's colour, or blue when it has none.
pub fn cal_color(t: &Palette, c: Option<[u8; 3]>) -> Color32 {
    c.map_or(t.blue, |[r, g, b]| Color32::from_rgb(r, g, b))
}

/// Larger text and, where present, the Noto and MesloLGM Nerd fonts. Call once.
pub fn fonts(ctx: &egui::Context) {
    // Matt asked for all text 1.5 px larger; this covers labels without an explicit size.
    ctx.all_styles_mut(|s| s.text_styles.values_mut().for_each(|f| f.size += 1.5));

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
    use rustop_common::{BUILTIN, parse};

    #[test]
    fn on_color_contrast() {
        let (id, yaml) = BUILTIN.iter().find(|b| b.0 == "gruvbox-dark-medium").unwrap();
        let t = Palette::from_scheme(&parse(id, yaml).unwrap());
        assert_eq!(on_color(&t, Color32::from_rgb(0xa6, 0xe3, 0xa1)), t.bg);
        assert_eq!(on_color(&t, Color32::from_rgb(0x71, 0x1a, 0x76)), t.text);
        assert_eq!(on_color(&t, t.blue), t.bg);
        assert_eq!(on_color(&t, t.bg), t.text);
    }
}
