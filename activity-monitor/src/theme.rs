//! Value-to-colour scales.

use eframe::egui::Color32;
use rustop_theme::{Palette, contrast};

/// Background for a CPU% cell: red, transparent at 0% and opaque at 100%+.
pub fn cpu_fill(t: &Palette, pct: f32) -> Color32 {
    let a = ((pct / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(t.red.r(), t.red.g(), t.red.b(), a)
}

/// What [`cpu_fill`] looks like once painted over a row's background.
fn under_text(t: &Palette, pct: f32) -> Color32 {
    t.bg.blend(cpu_fill(t, pct))
}

/// Whichever of `bg` and `text` contrasts more with [`cpu_fill`] over `bg`.
pub fn cpu_text(t: &Palette, pct: f32) -> Color32 {
    let under = under_text(t, pct);
    if contrast(t.bg, under) > contrast(t.text, under) { t.bg } else { t.text }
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

    fn palette(id: &str) -> Palette {
        let (id, yaml) = BUILTIN.iter().find(|b| b.0 == id).unwrap();
        Palette::from_scheme(&parse(id, yaml).unwrap())
    }

    #[test]
    fn cpu_text_is_the_more_readable_ink() {
        for id in ["gruvbox-dark-medium", "tomorrow"] {
            let t = palette(id);
            for pct in [0.0, 20.0, 40.0, 51.0, 55.0, 60.0, 75.0, 80.0, 100.0] {
                let under = under_text(&t, pct);
                let (bg, text) = (contrast(t.bg, under), contrast(t.text, under));
                let best = if bg > text { t.bg } else { t.text };
                assert_eq!(cpu_text(&t, pct), best, "{id} {pct}%: bg {bg:.2}, text {text:.2}");
                println!("{id} {pct}%: {:.2}", bg.max(text));
            }
        }
    }

    #[test]
    fn cpu_scale() {
        let t = palette("gruvbox-dark-medium");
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
