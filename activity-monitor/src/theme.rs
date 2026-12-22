//! Value-to-colour scales.

use eframe::egui::Color32;
use rustop_theme::{FLOOR, Palette, contrast};

/// `pct` as a share of 255.
fn share(pct: f32) -> u8 {
    ((pct / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `red` over `bg`, `a` of 255 opaque.
fn mix(t: &Palette, a: u8) -> Color32 {
    t.bg.blend(Color32::from_rgba_unmultiplied(t.red.r(), t.red.g(), t.red.b(), a))
}

/// Opaque background for a CPU% cell: none at 0%, `red` at 100%+, a mix with `bg` between,
/// moved toward whichever end [`cpu_text`] is readable on when it isn't on the mix itself.
pub fn cpu_fill(t: &Palette, pct: f32) -> Option<Color32> {
    let mut a = share(pct);
    if a == 0 {
        return None;
    }
    let ink = cpu_text(t, pct);
    while contrast(ink, mix(t, a)) < FLOOR && a > 0 && a < 255 {
        a = if ink == t.text { a - 1 } else { a + 1 };
    }
    Some(mix(t, a))
}

/// Whichever of `bg` and `text` contrasts more with the plain mix for `pct`.
pub fn cpu_text(t: &Palette, pct: f32) -> Color32 {
    let under = mix(t, share(pct));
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
                let under = mix(&t, share(pct));
                let (bg, text) = (contrast(t.bg, under), contrast(t.text, under));
                let best = if bg > text { t.bg } else { t.text };
                assert_eq!(cpu_text(&t, pct), best, "{id} {pct}%: bg {bg:.2}, text {text:.2}");
            }
        }
    }

    #[test]
    fn cpu_text_reaches_the_floor_on_the_painted_fill() {
        for (id, _) in BUILTIN {
            let t = palette(id);
            for pct in 0..=100 {
                let (ink, pct) = (cpu_text(&t, pct as f32), pct as f32);
                let Some(fill) = cpu_fill(&t, pct) else {
                    assert_eq!(pct, 0.0, "{id}");
                    for row in [t.bg, t.surface, t.raised] {
                        assert!(contrast(ink, row) >= FLOOR, "{id} 0%");
                    }
                    continue;
                };
                assert!(fill.is_opaque() && contrast(ink, fill) >= FLOOR, "{id} {pct}%: {:.2}", contrast(ink, fill));
                let plain = mix(&t, share(pct));
                assert!(fill == plain || contrast(ink, plain) < FLOOR, "{id} {pct}%: moved without need");
            }
            assert_eq!(cpu_fill(&t, 100.0), Some(t.red), "{id}");
        }
    }

    #[test]
    fn cpu_scale() {
        let t = palette("gruvbox-dark-medium");
        assert_eq!(cpu_fill(&t, 0.0), None);
        assert_eq!(cpu_fill(&t, 250.0), Some(t.red)); // clamped
        assert_eq!(cpu_fill(&t, 50.0), Some(mix(&t, 128)));
        assert_eq!(cpu_text(&t, 80.0), t.bg);
        assert_eq!(cpu_text(&t, 20.0), t.text);
        assert_eq!(psi_color(&t, 9.9), t.text);
        assert_eq!(psi_color(&t, 10.0), t.warn);
        assert_eq!(psi_color(&t, 40.0), t.error);
    }
}
