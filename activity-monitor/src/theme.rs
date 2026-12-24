//! Value-to-colour scales.

use eframe::egui::Color32;
use rustop_common::{FLOOR, Palette, contrast};

/// `pct` as a share of 255.
fn share(pct: f32) -> u8 {
    ((pct / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `red` over `row`, `a` of 255 opaque.
fn mix(t: &Palette, row: Color32, a: u8) -> Color32 {
    row.blend(Color32::from_rgba_unmultiplied(t.red.r(), t.red.g(), t.red.b(), a))
}

/// A CPU% cell on a row painted `row`: its opaque fill (none at 0%, `red` at 100%+, a mix of
/// the two between) and its ink, `bg` or `text`, whichever reads better on the plain mix. The
/// fill moves toward the end that ink reads on until it reaches [`FLOOR`]. A dying row uses
/// this ink too: a dimmed one would be lost on `red`.
pub fn cpu_cell(t: &Palette, row: Color32, pct: f32) -> (Option<Color32>, Color32) {
    let mut a = share(pct);
    let plain = mix(t, row, a);
    let ink = if contrast(t.bg, plain) > contrast(t.text, plain) { t.bg } else { t.text };
    if a == 0 {
        return (None, ink);
    }
    while contrast(ink, mix(t, row, a)) < FLOOR && a > 0 && a < 255 {
        a = if ink == t.text { a - 1 } else { a + 1 };
    }
    (Some(mix(t, row, a)), ink)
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
    use rustop_common::{BUILTIN, parse};

    fn palette(id: &str) -> Palette {
        let (id, yaml) = BUILTIN.iter().find(|b| b.0 == id).unwrap();
        Palette::from_scheme(&parse(id, yaml).unwrap())
    }

    /// Resting and dying rows alike: the cell takes no row state but the row's fill.
    #[test]
    fn cpu_ink_reaches_the_floor_on_every_row_state() {
        let mut low = Vec::new();
        for (id, _) in BUILTIN {
            let t = palette(id);
            for (name, row) in [("bg", t.bg), ("surface", t.surface), ("raised", t.raised)] {
                for pct in (0..=100).map(|p| p as f32) {
                    let (fill, ink) = cpu_cell(&t, row, pct);
                    assert_eq!(fill.is_none(), pct == 0.0, "{id} {name} {pct}%");
                    let got = contrast(ink, fill.unwrap_or(row));
                    if got < FLOOR {
                        low.push(format!("{id} on {name}, {pct}%: {got:.2}"));
                    }
                    let plain = mix(&t, row, share(pct));
                    let other = if ink == t.text { t.bg } else { t.text };
                    assert!(contrast(ink, plain) >= contrast(other, plain), "{id} {name} {pct}%: the worse ink");
                    let moved = fill.is_some_and(|f| f != plain);
                    assert!(!moved || contrast(ink, plain) < FLOOR, "{id} {name} {pct}%: moved without need");
                }
                assert_eq!(cpu_cell(&t, row, 100.0).0, Some(t.red), "{id} {name}");
            }
        }
        assert!(low.is_empty(), "{} below the floor, such as {:#?}", low.len(), &low[..low.len().min(6)]);
    }

    #[test]
    fn cpu_scale() {
        let t = palette("gruvbox-dark-medium");
        let cell = |pct| cpu_cell(&t, t.bg, pct);
        assert_eq!(cell(250.0), (Some(t.red), t.bg)); // clamped
        assert_eq!(cell(50.0), (Some(mix(&t, t.bg, 128)), t.text));
        assert_eq!(cell(80.0).1, t.bg);
        assert_eq!(cell(20.0).1, t.text);
        assert_eq!(psi_color(&t, 9.9), t.text);
        assert_eq!(psi_color(&t, 10.0), t.warn);
        assert_eq!(psi_color(&t, 40.0), t.error);
    }
}
