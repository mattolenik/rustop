//! Value-to-colour scales.

use eframe::egui::Color32;
use rustop_theme::Palette;

/// Background for a CPU% cell: red, transparent at 0% and opaque at 100%+.
pub fn cpu_fill(t: &Palette, pct: f32) -> Color32 {
    let a = ((pct / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(t.red.r(), t.red.g(), t.red.b(), a)
}

/// Text colour that stays readable on top of [`cpu_fill`].
pub fn cpu_text(t: &Palette, pct: f32) -> Color32 {
    if pct > 50.0 { t.bg } else { t.text }
}

/// Pressure-stall colour: warning from 10%, error from 40%.
pub fn psi_color(t: &Palette, pct: f32) -> Color32 {
    if pct >= 40.0 {
        t.error
    } else if pct >= 10.0 {
        t.warn
    } else {
        t.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustop_theme::{BUILTIN, parse};

    #[test]
    fn cpu_scale() {
        let (id, yaml) = BUILTIN.iter().find(|b| b.0 == "gruvbox-dark-medium").unwrap();
        let t = Palette::from_scheme(&parse(id, yaml).unwrap());
        assert_eq!(cpu_fill(&t, 0.0).a(), 0);
        assert_eq!(cpu_fill(&t, 100.0), t.red);
        assert_eq!(cpu_fill(&t, 250.0).a(), 255); // clamped
        assert!((cpu_fill(&t, 50.0).a() as i32 - 128).abs() <= 1);
        assert_eq!(cpu_text(&t, 80.0), t.bg);
        assert_eq!(cpu_text(&t, 20.0), t.text);
        assert_eq!(psi_color(&t, 9.9), t.text);
        assert_eq!(psi_color(&t, 10.0), t.warn);
        assert_eq!(psi_color(&t, 40.0), t.error);
    }
}
