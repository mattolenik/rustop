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

/// A file mapped read-only for the life of the process: a 3 MB font then sits in the shared
/// page cache, not on our heap. Like any mapped font, truncating the file in place would crash
/// us; package upgrades replace the file instead.
fn map_file(path: &str) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path).ok()?;
    let len = usize::try_from(f.metadata().ok()?.len()).ok().filter(|&n| n > 0)?;
    // SAFETY: a fresh private read-only mapping of `len` bytes that is never unmapped.
    unsafe {
        let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        (p != libc::MAP_FAILED).then(|| std::slice::from_raw_parts(p.cast(), len))
    }
}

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
        let Some(data) = map_file(path) else { continue };
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_file_reads_the_bytes() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(map_file(exe.to_str().unwrap()).unwrap(), std::fs::read(&exe).unwrap());
        assert!(map_file("/nonexistent").is_none());
        assert!(map_file("/dev/null").is_none(), "empty file");
    }
}
