use crate::Scheme;
use egui::Color32;

/// The lowest contrast ratio text may have against what it is drawn on.
pub const FLOOR: f32 = 3.0;

/// The named colours the apps draw with, built from a [`Scheme`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub faint: Color32,
    pub dim: Color32,
    pub subtle: Color32,
    pub text: Color32,
    /// The scheme's far end from its background, for emphasis: of base05, base06 and base07 the
    /// one that stands out most there, which is base07 in nearly every scheme. Never adjusted.
    pub strong: Color32,
    pub red: Color32,
    pub orange: Color32,
    pub yellow: Color32,
    pub green: Color32,
    pub cyan: Color32,
    pub blue: Color32,
    pub purple: Color32,
    pub brown: Color32,
    pub accent: Color32,
    pub warn: Color32,
    pub error: Color32,
    pub ok: Color32,
    /// The scheme's sixteen colours as they are (base00 to base0F), for picking one by its place.
    pub base: [Color32; 16],
    pub dark: bool,
}

impl Palette {
    /// The scheme's exact colours, except those that would fall below [`FLOOR`].
    pub fn from_scheme(s: &Scheme) -> Palette {
        let bg = colour(s.base[0]);
        // base07 in a scheme that follows the spec; some stop at base05 or base06 and put
        // something else there, even the background again.
        let far = [s.base[5], s.base[6], s.base[7]]
            .into_iter()
            .max_by(|&a, &b| contrast(colour(a), bg).total_cmp(&contrast(colour(b), bg)))
            .unwrap();
        let readable = |c: [u8; 3]| toward(c, far, |c| contrast(c, bg) >= FLOOR);
        let text = readable(s.base[5]);
        let fill = |i: usize| toward(s.base[i], s.base[0], |c| contrast(text, c) >= FLOOR);
        let hue = |i: usize| readable(s.base[i]);
        let (red, yellow, green, blue) = (hue(8), hue(10), hue(11), hue(13));
        Palette {
            bg,
            surface: fill(1),
            raised: fill(2),
            faint: colour(s.base[3]),
            dim: readable(midpoint(s.base[3], s.base[4])),
            subtle: readable(s.base[4]),
            text,
            strong: colour(far),
            red,
            orange: hue(9),
            yellow,
            green,
            cyan: hue(12),
            blue,
            purple: hue(14),
            brown: hue(15),
            accent: blue,
            warn: yellow,
            error: red,
            ok: green,
            base: s.base.map(colour),
            dark: s.is_dark(),
        }
    }

    /// `colour` for text or an icon painted on `fill`: unchanged if it reaches [`FLOOR`]
    /// there, else moved toward `strong`, stopping once it does. Both must be opaque.
    ///
    /// Reaching the floor is guaranteed only on `bg`, `surface` and `raised`. On any other
    /// fill, such as a hue, the result may still miss it and can even read worse than
    /// `colour`; choose the ink differently there.
    pub fn on(&self, fill: Color32, colour: Color32) -> Color32 {
        let rgb = |c: Color32| [c.r(), c.g(), c.b()];
        toward(rgb(colour), rgb(self.strong), |c| {
            contrast(c, fill) >= FLOOR
        })
    }
}

/// WCAG 2 contrast ratio, 1.0..=21.0.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |c: Color32| {
        let linear = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn colour([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn midpoint(a: [u8; 3], b: [u8; 3]) -> [u8; 3] {
    std::array::from_fn(|i| (u16::from(a[i]) + u16::from(b[i])).div_ceil(2) as u8)
}

/// The first of `from` and the 16 even steps towards `to` that passes, else `to`.
fn toward(from: [u8; 3], to: [u8; 3], passes: impl Fn(Color32) -> bool) -> Color32 {
    (0..16)
        .map(|step| {
            colour(std::array::from_fn(|i| {
                let (a, b) = (f32::from(from[i]), f32::from(to[i]));
                (a + (b - a) * step as f32 / 16.0).round() as u8
            }))
        })
        .find(|&c| passes(c))
        .unwrap_or_else(|| colour(to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BUILTIN, Scheme, parse};

    fn builtin(id: &str) -> Scheme {
        let text = BUILTIN.iter().find(|b| b.0 == id).unwrap().1;
        parse(id, text).unwrap()
    }

    fn scheme(hex: [&str; 16]) -> Scheme {
        let yaml: String = hex
            .iter()
            .enumerate()
            .map(|(i, h)| format!("base0{i:X}: \"{h}\"\n"))
            .collect();
        parse("demo", &yaml).unwrap()
    }

    fn colour([r, g, b]: [u8; 3]) -> Color32 {
        Color32::from_rgb(r, g, b)
    }

    fn hues(p: &Palette) -> [(&'static str, Color32); 8] {
        [
            ("red", p.red),
            ("orange", p.orange),
            ("yellow", p.yellow),
            ("green", p.green),
            ("cyan", p.cyan),
            ("blue", p.blue),
            ("purple", p.purple),
            ("brown", p.brown),
        ]
    }

    #[test]
    fn contrast_known_values() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01);
    }

    #[test]
    fn slots_map_to_roles() {
        let s = scheme([
            "101010", "202020", "303030", "404040", "b0b0b0", "d0d0d0", "e0e0e0", "ffffff",
            "ff0000", "ff8000", "ffff00", "00ff00", "00ffff", "0000ff", "ff00ff", "804000",
        ]);
        let p = Palette::from_scheme(&s);
        assert_eq!(p.bg, colour(s.base[0]));
        assert_eq!(p.text, colour(s.base[5]));
        assert_eq!(p.surface, colour(s.base[1]));
        assert_eq!(p.faint, colour(s.base[3]));
        assert_eq!(
            p.dim,
            Color32::from_gray(0x78),
            "halfway from base03 to base04"
        );
        assert_eq!(p.subtle, colour(s.base[4]));
        assert_eq!(p.accent, p.blue);
        assert_eq!(p.warn, p.yellow);
        assert_eq!(p.error, p.red);
        assert_eq!(p.ok, p.green);
        assert!(p.dark);
    }

    #[test]
    fn floor_holds_for_every_builtin() {
        for (id, y) in BUILTIN {
            let p = Palette::from_scheme(&parse(id, y).unwrap());
            let on_bg = [("text", p.text), ("subtle", p.subtle), ("dim", p.dim)];
            for (n, c) in on_bg.into_iter().chain(hues(&p)) {
                assert!(contrast(c, p.bg) >= FLOOR, "{id}: {n} on bg");
            }
            assert!(
                contrast(p.text, p.surface) >= FLOOR,
                "{id}: text on surface"
            );
            assert!(contrast(p.text, p.raised) >= FLOOR, "{id}: text on raised");
        }
    }

    #[test]
    fn colours_above_the_floor_are_exact() {
        let s = builtin("gruvbox-dark-medium");
        let p = Palette::from_scheme(&s);
        for (slot, (n, c)) in (8..).zip(hues(&p)) {
            let exact = colour(s.base[slot]);
            if contrast(exact, p.bg) >= FLOOR {
                assert_eq!(c, exact, "{n}");
            }
        }
        if contrast(colour(s.base[5]), colour(s.base[2])) >= FLOOR {
            assert_eq!(p.raised, colour(s.base[2]));
        }
    }

    #[test]
    fn on_reaches_the_floor_on_every_fill() {
        for (id, y) in BUILTIN {
            let p = Palette::from_scheme(&parse(id, y).unwrap());
            let meaning = [
                ("text", p.text),
                ("subtle", p.subtle),
                ("dim", p.dim),
                ("accent", p.accent),
                ("warn", p.warn),
                ("error", p.error),
                ("ok", p.ok),
            ];
            for (f, fill) in [("bg", p.bg), ("surface", p.surface), ("raised", p.raised)] {
                for (n, c) in meaning.into_iter().chain(hues(&p)) {
                    let on = p.on(fill, c);
                    assert!(contrast(on, fill) >= FLOOR, "{id}: {n} on {f}");
                    if contrast(c, fill) >= FLOOR {
                        assert_eq!(on, c, "{id}: {n} on {f} already passes");
                    }
                }
            }
        }
    }

    #[test]
    fn strong_is_base07() {
        for (id, rgb) in [
            ("gruvbox-dark-medium", [0xfb, 0xf1, 0xc7]),
            ("solarized-light", [0x00, 0x2b, 0x36]),
        ] {
            assert_eq!(Palette::from_scheme(&builtin(id)).strong, colour(rgb));
        }
    }

    #[test]
    fn strong_is_the_far_end_where_base07_is_not() {
        // Its base07 is the background again.
        let s = builtin("sequoia-monochrome-dark");
        assert_eq!(s.base[7], s.base[0]);
        let p = Palette::from_scheme(&s);
        assert!(contrast(p.strong, p.bg) >= contrast(p.text, p.bg));
    }

    #[test]
    fn hopeless_scheme_terminates() {
        let p = Palette::from_scheme(&scheme(["808080"; 16]));
        assert_eq!(p.on(p.raised, p.accent), p.strong);
        assert_eq!(p.bg, Color32::from_rgb(0x80, 0x80, 0x80));
    }

    #[test]
    #[ignore]
    fn print_adjustments() {
        for (id, y) in BUILTIN {
            let s = parse(id, y).unwrap();
            let p = Palette::from_scheme(&s);
            let slot = |i: usize| colour(s.base[i]);
            let dim = colour(midpoint(s.base[3], s.base[4]));
            let roles = [
                ("surface", slot(1), p.surface),
                ("raised", slot(2), p.raised),
                ("dim", dim, p.dim),
                ("subtle", slot(4), p.subtle),
                ("text", slot(5), p.text),
            ];
            let hues = (8..).zip(hues(&p)).map(|(i, (n, c))| (n, slot(i), c));
            for (n, from, to) in roles.into_iter().chain(hues) {
                if from != to {
                    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
                    println!(
                        "{id}: {n} {} -> {} ({:.2} -> {:.2})",
                        hex(from),
                        hex(to),
                        ratio(n, from, &p),
                        ratio(n, to, &p),
                    );
                }
            }
        }
    }

    /// The contrast the floor checks for this role.
    fn ratio(role: &str, c: Color32, p: &Palette) -> f32 {
        match role {
            "surface" | "raised" => contrast(p.text, c),
            _ => contrast(c, p.bg),
        }
    }
}
