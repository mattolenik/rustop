//! The Herdr desktop app's theme file. The app rejects a file with an unknown top-level key.

use crate::export::on_fill;
use egui::Color32;
use rustop_common::{Palette, contrast};
use serde_json::json;

/// Relative to the config folder. Its folder is the app's; only the file is ours.
pub const FILE: &str = "herdr-app/themes/rustop.json";

/// The file's text. Keys come out sorted, so the same palette always gives the same bytes.
pub fn json(p: &Palette) -> String {
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let hues = [p.red, p.green, p.yellow, p.blue, p.purple, p.cyan];
    // Shells and agents print real secondary text in bright black, so it has to be readable.
    let bright_black = p.on(p.bg, p.faint);
    let ansi: Vec<String> = [p.bg]
        .into_iter()
        .chain(hues)
        .chain([p.text, bright_black])
        .chain(hues)
        .chain([p.strong])
        .map(hex)
        .collect();
    let on_solid = if contrast(p.bg, p.text) >= contrast(p.strong, p.text) {
        p.bg
    } else {
        p.strong
    };
    // The app paints secondary text on the focused agent row, so these are computed against its
    // fill, then against the sidebar's, which a few schemes make the harder of the two.
    let selected = p.surface.lerp_to_gamma(p.raised, 0.35);
    let on_rows = |c| p.on(p.surface, p.on(selected, c));
    let muted = on_rows(p.subtle);
    // `dim` moves in its own steps and can end up stronger than `muted`.
    let dim = Some(on_rows(p.dim))
        .filter(|&d| contrast(d, p.bg) <= contrast(muted, p.bg))
        .unwrap_or(muted);
    let (muted, dim) = (hex(muted), hex(dim));
    // The sidebar writes its section labels in the status colours, on `chrome`.
    let label = |c| hex(p.on(p.surface, c));
    let theme = json!({
        "background": hex(p.bg),
        "foreground": hex(p.text),
        "cursor": hex(p.text),
        "selection": hex(p.raised),
        "ansi": ansi,
        "colors": {
            "foreground": hex(p.text),
            "solid": hex(p.text),
            "solid_foreground": hex(on_solid),
            "surface": hex(p.bg),
            "canvas": hex(p.bg),
            "chrome": hex(p.surface),
            "popover": hex(p.surface),
            "raised": hex(p.raised),
            "selected": hex(selected),
            "border": hex(p.raised),
            "input": hex(p.faint),
            "accent": hex(p.accent),
            "ring": hex(p.accent),
            "done": label(p.accent),
            "accent_foreground": hex(on_fill(p, p.accent)),
            "working": label(p.warn),
            "blocked": label(p.error),
            "muted": muted,
            "dim": dim,
            "idle": dim,
            "unknown": dim,
        },
    });
    format!("{theme:#}\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::testing::{builtins, tuned};
    use egui::Color32;
    use rustop_common::{FLOOR, contrast};
    use serde_json::Value;

    fn theme(p: &Palette) -> Value {
        serde_json::from_str(&json(p)).unwrap()
    }

    fn keys(v: &Value) -> Vec<&str> {
        v.as_object().unwrap().keys().map(String::as_str).collect()
    }

    fn colour(v: &Value) -> Color32 {
        let text = v.as_str().unwrap();
        let hex = text.strip_prefix('#').expect(text);
        let lower = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        assert!(hex.len() == 6 && hex.bytes().all(lower), "{text}");
        let [_, r, g, b] = u32::from_str_radix(hex, 16).unwrap().to_be_bytes();
        Color32::from_rgb(r, g, b)
    }

    #[test]
    fn has_exactly_the_keys_the_app_accepts() {
        for (id, p) in builtins() {
            let t = theme(&p);
            let top = [
                "ansi",
                "background",
                "colors",
                "cursor",
                "foreground",
                "selection",
            ];
            assert_eq!(keys(&t), top, "{id}");
            let colors = [
                "accent",
                "accent_foreground",
                "blocked",
                "border",
                "canvas",
                "chrome",
                "dim",
                "done",
                "foreground",
                "idle",
                "input",
                "muted",
                "popover",
                "raised",
                "ring",
                "selected",
                "solid",
                "solid_foreground",
                "surface",
                "unknown",
                "working",
            ];
            assert_eq!(keys(&t["colors"]), colors, "{id}");
            let ansi = t["ansi"].as_array().unwrap();
            assert_eq!(ansi.len(), 16, "{id}");
            ansi.iter()
                .chain(t["colors"].as_object().unwrap().values())
                .for_each(|v| {
                    colour(v);
                });
            for key in ["background", "cursor", "foreground", "selection"] {
                colour(&t[key]);
            }
        }
    }

    #[test]
    fn takes_the_palette_s_roles() {
        for dark in [true, false] {
            let (id, p) = builtins()
                .into_iter()
                .find(|(_, p)| p.dark == dark)
                .unwrap();
            let t = theme(&p);
            let top = |key: &str| colour(&t[key]);
            let ui = |key: &str| colour(&t["colors"][key]);
            let ansi = Vec::from_iter(t["ansi"].as_array().unwrap().iter().map(colour));
            assert_eq!(top("background"), p.bg, "{id}");
            assert_eq!([top("foreground"), top("cursor")], [p.text; 2], "{id}");
            assert_eq!(top("selection"), p.raised, "{id}");
            let first = [
                p.bg, p.red, p.green, p.yellow, p.blue, p.purple, p.cyan, p.text,
            ];
            assert_eq!(ansi[..8], first, "{id}");
            assert_eq!(ansi[9..15], ansi[1..7], "{id}");
            assert_eq!(ansi[15], p.strong, "{id}");
            assert_eq!(ui("accent"), p.accent, "{id}");
            assert_eq!(ui("chrome"), p.surface, "{id}");
            assert_eq!([ui("surface"), ui("canvas")], [p.bg; 2], "{id}");
            assert_eq!([ui("raised"), ui("border")], [p.raised; 2], "{id}");
            let selected = p.surface.lerp_to_gamma(p.raised, 0.35);
            assert_eq!(ui("selected"), selected, "{id}");
            assert_eq!(ui("popover"), p.surface, "{id}");
            assert_eq!(ui("input"), p.faint, "{id}");
            let status = [ui("working"), ui("blocked"), ui("done")];
            let hues = [p.warn, p.error, p.accent].map(|c| p.on(p.surface, c));
            assert_eq!(status, hues, "{id}");
        }
    }

    #[test]
    fn text_is_readable() {
        for (id, p) in builtins() {
            let t = theme(&p);
            let ui = |key: &str| colour(&t["colors"][key]);
            let readable = |fg: Color32, bg: Color32, what: &str| {
                let c = contrast(fg, bg);
                assert!(c >= FLOOR, "{id}: {what}: {c}");
            };
            let background = colour(&t["background"]);
            readable(colour(&t["foreground"]), background, "foreground");
            for (fg, bg) in [
                ("foreground", "chrome"),
                ("muted", "surface"),
                ("muted", "chrome"),
                ("dim", "surface"),
                ("dim", "chrome"),
                ("accent_foreground", "accent"),
                ("solid_foreground", "solid"),
                ("dim", "selected"),
                ("muted", "selected"),
                ("working", "chrome"),
                ("blocked", "chrome"),
                ("done", "chrome"),
            ] {
                readable(ui(fg), ui(bg), &format!("{fg} on {bg}"));
            }
            for n in 1..=6 {
                readable(colour(&t["ansi"][n]), background, &format!("ansi {n}"));
            }
        }
    }

    #[test]
    fn secondary_text_stays_below_the_main_text() {
        for (id, p) in tuned() {
            let t = theme(&p);
            let on_bg = |key: &str| {
                let bg = colour(&t["background"]);
                contrast(colour(&t["colors"][key]), bg)
            };
            let [text, muted, dim] = ["foreground", "muted", "dim"].map(on_bg);
            assert!(text / dim >= 1.15, "{id}: {}", text / dim);
            assert!(dim <= muted && muted <= text, "{id}: {dim} {muted} {text}");
        }
    }

    #[test]
    fn the_selected_row_can_be_seen() {
        for (id, p) in tuned() {
            let t = theme(&p);
            let ui = |key: &str| colour(&t["colors"][key]);
            let c = contrast(ui("selected"), ui("chrome"));
            // Gruvbox light allows 1.0796 at most while the text keeps its 1.15.
            assert!(c >= 1.079, "{id}: {c}");
            assert_ne!(ui("selected"), ui("chrome"), "{id}");
        }
    }

    #[test]
    fn bright_black_can_be_seen() {
        let tuned = Vec::from_iter(tuned().into_iter().map(|(id, _)| id));
        for (id, p) in builtins() {
            let t = theme(&p);
            let black = colour(&t["ansi"][8]);
            let background = colour(&t["background"]);
            let c = contrast(black, background);
            assert!(c >= FLOOR, "{id}: {c}");
            let white = contrast(colour(&t["ansi"][7]), background);
            // Some schemes have a base03 brighter than their text.
            assert!(c <= white || !tuned.contains(&id), "{id}: {c} over {white}");
            assert_ne!(black, colour(&t["ansi"][0]), "{id}");
        }
    }

    #[test]
    fn is_deterministic_and_ends_with_a_newline() {
        for (id, p) in builtins() {
            assert_eq!(json(&p), json(&p), "{id}");
            assert!(json(&p).ends_with("}\n"), "{id}");
        }
    }
}
