//! The colour files that make other toolkits' apps follow the scheme.

use egui::Color32;
use rustop_common::{Palette, contrast};

/// A list of `name => colour` pairs, as `NAMES` and `css`, so the two cannot drift apart.
macro_rules! define_colors {
    ($p:ident, $($name:literal => $colour:expr,)*) => {
        pub const NAMES: &[&str] = &[$($name),*];

        pub fn css($p: &Palette) -> String {
            let colours: [Color32; NAMES.len()] = [$($colour),*];
            crate::export::lines(NAMES, &colours)
        }
    };
}

pub mod adw;
pub mod breeze;
#[cfg(test)]
pub(crate) mod fake;
pub mod files;
pub mod herdr;
pub mod kde;
pub mod update;

/// Where the export writes, and what it runs.
pub struct Export {
    pub paths: files::Paths,
    pub tools: Box<dyn update::Tools>,
}

/// The colours all three files give the same meaning.
pub struct Surfaces {
    pub window: Color32,
    pub view: Color32,
    pub header: Color32,
    pub selection: Color32,
    pub text: Color32,
}

pub fn surfaces(p: &Palette) -> Surfaces {
    Surfaces {
        window: p.bg,
        view: p.bg,
        header: p.surface,
        selection: p.accent,
        text: p.text,
    }
}

/// The text colour for `fill`.
pub fn on_fill(p: &Palette, fill: Color32) -> Color32 {
    if [p.bg, p.surface, p.raised].contains(&fill) {
        p.on(fill, p.text)
    } else if contrast(p.bg, fill) >= contrast(p.strong, fill) {
        p.bg
    } else {
        p.strong
    }
}

/// The dimmer text of unfocused things, on `bg`, `surface`, `raised` or a fill close to them.
fn muted(p: &Palette, fill: Color32) -> Color32 {
    p.on(fill, p.subtle)
}

/// The text of disabled things, on the same fills.
fn disabled(p: &Palette, fill: Color32) -> Color32 {
    p.on(fill, p.dim)
}

fn lines(names: &[&str], colours: &[Color32]) -> String {
    names
        .iter()
        .zip(colours)
        .map(|(name, c)| {
            let (r, g, b) = (c.r(), c.g(), c.b());
            format!("@define-color {name} #{r:02x}{g:02x}{b:02x};\n")
        })
        .collect()
}

#[cfg(test)]
mod testing {
    use egui::Color32;
    use rustop_common::{BUILTIN, Palette, parse};

    pub fn builtins() -> Vec<(&'static str, Palette)> {
        BUILTIN
            .iter()
            .map(|(id, y)| (*id, Palette::from_scheme(&parse(id, y).unwrap())))
            .collect()
    }

    /// The families the thresholds that are not the floor were measured on. A scheme from
    /// elsewhere can miss them by its own colours: a `base01` equal to its `base02`, say.
    pub fn tuned() -> Vec<(&'static str, Palette)> {
        let families = ["gruvbox-", "atelier-", "tomorrow", "solarized-", "twilight"];
        let mut all = builtins();
        all.retain(|(id, _)| families.iter().any(|f| id.starts_with(f)));
        all
    }

    /// Every line must be `@define-color NAME #rrggbb;`.
    pub fn define_colors(css: &str) -> Vec<(String, Color32)> {
        css.lines()
            .map(|line| {
                let rest = line.strip_prefix("@define-color ").expect(line);
                let rest = rest.strip_suffix(';').expect(line);
                let (name, hex) = rest.split_once(" #").expect(line);
                assert_eq!(hex.len(), 6, "{line}");
                let [_, r, g, b] = u32::from_str_radix(hex, 16).expect(line).to_be_bytes();
                (name.to_string(), Color32::from_rgb(r, g, b))
            })
            .collect()
    }

    pub type Group = (String, Vec<(String, String)>);

    /// The `Key=value` lines under each `[Group]` header.
    pub fn groups(ini: &str) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for line in ini.lines().filter(|l| !l.is_empty()) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                groups.push((name.to_string(), Vec::new()));
            } else {
                let (key, value) = line.split_once('=').expect(line);
                let entry = (key.to_string(), value.to_string());
                groups.last_mut().expect(line).1.push(entry);
            }
        }
        groups
    }

    /// `r,g,b` in decimal.
    pub fn rgb(value: &str) -> Color32 {
        let c: Vec<u8> = value.split(',').map(|v| v.parse().expect(value)).collect();
        assert_eq!(c.len(), 3, "{value}");
        Color32::from_rgb(c[0], c[1], c[2])
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{builtins, define_colors, groups, rgb, tuned};
    use super::*;
    use rustop_common::{FLOOR, contrast};
    use std::collections::HashMap;

    struct Files {
        kde: HashMap<String, HashMap<String, String>>,
        breeze: HashMap<String, Color32>,
        adw: HashMap<String, Color32>,
    }

    impl Files {
        fn of(p: &Palette) -> Files {
            Files {
                kde: groups(&kde::colors(p, kde::IDS[0]))
                    .into_iter()
                    .map(|(g, e)| (g, e.into_iter().collect()))
                    .collect(),
                breeze: define_colors(&breeze::css(p)).into_iter().collect(),
                adw: define_colors(&adw::css(p)).into_iter().collect(),
            }
        }

        fn kde(&self, group: &str, key: &str) -> Color32 {
            rgb(&self.kde[group][key])
        }

        fn breeze(&self, name: &str) -> Color32 {
            self.breeze[&format!("{name}_breeze")]
        }
    }

    #[test]
    fn the_three_files_agree() {
        for (id, p) in builtins() {
            let s = surfaces(&p);
            assert_eq!(
                (s.window, s.text, s.selection),
                (p.bg, p.text, p.accent),
                "{id}"
            );
            let f = Files::of(&p);
            let expected = [s.window, s.view, s.header, s.selection, s.text];
            let kde = [
                f.kde("Colors:Window", "BackgroundNormal"),
                f.kde("Colors:View", "BackgroundNormal"),
                f.kde("Colors:Header", "BackgroundNormal"),
                f.kde("Colors:Selection", "BackgroundNormal"),
                f.kde("Colors:Window", "ForegroundNormal"),
            ];
            let breeze = [
                "theme_bg_color",
                "theme_base_color",
                "theme_header_background",
                "theme_selected_bg_color",
                "theme_fg_color",
            ]
            .map(|n| f.breeze(n));
            let adw = [
                "window_bg_color",
                "view_bg_color",
                "headerbar_bg_color",
                "accent_bg_color",
                "window_fg_color",
            ]
            .map(|n| f.adw[n]);
            assert_eq!(kde, expected, "{id}: KDE");
            assert_eq!(breeze, expected, "{id}: Breeze");
            assert_eq!(adw, expected, "{id}: libadwaita");
        }
    }

    #[test]
    fn text_is_readable_on_every_fill() {
        for (id, p) in builtins() {
            let f = Files::of(&p);
            let readable = |fg: Color32, bg: Color32, what: &str| {
                assert!(contrast(fg, bg) >= FLOOR, "{id}: {what}");
            };
            for (name, &bg) in &f.adw {
                if let Some(x) = name.strip_suffix("_bg_color") {
                    readable(f.adw[&format!("{x}_fg_color")], bg, name);
                }
            }
            for (fg, bg) in [
                ("theme_fg_color", "theme_bg_color"),
                ("theme_text_color", "theme_base_color"),
                ("theme_selected_fg_color", "theme_selected_bg_color"),
                (
                    "theme_button_foreground_normal",
                    "theme_button_background_normal",
                ),
                ("theme_titlebar_foreground", "theme_titlebar_background"),
                ("tooltip_text", "tooltip_background"),
                (
                    "theme_button_foreground_active",
                    "theme_button_decoration_focus",
                ),
                ("theme_fg_color", "theme_hovering_selected_bg_color"),
                ("theme_unfocused_fg_color", "print_paper_backdrop"),
                // Disabled rows stay on the focused or unfocused selection fill.
                ("insensitive_selected_fg_color", "theme_selected_bg_color"),
                (
                    "insensitive_unfocused_selected_fg_color",
                    "theme_unfocused_selected_bg_color",
                ),
                // Links in unfocused windows are written in this "background".
                ("theme_unfocused_selected_bg_color", "theme_bg_color"),
                // Tree views keep the focused text colour on it.
                (
                    "theme_selected_fg_color",
                    "theme_unfocused_selected_bg_color",
                ),
                // List rows: labels keep the unfocused text colour, icons take the selected one.
                (
                    "theme_unfocused_fg_color",
                    "theme_unfocused_selected_bg_color_alt",
                ),
                (
                    "theme_unfocused_text_color",
                    "theme_unfocused_selected_bg_color_alt",
                ),
                (
                    "theme_unfocused_selected_fg_color",
                    "theme_unfocused_selected_bg_color_alt",
                ),
                ("theme_unfocused_fg_color", "theme_unfocused_bg_color"),
                ("theme_unfocused_text_color", "theme_unfocused_base_color"),
            ] {
                readable(f.breeze(fg), f.breeze(bg), fg);
            }
            for group in f.kde.keys().filter(|g| g.starts_with("Colors:")) {
                let fg = f.kde(group, "ForegroundNormal");
                readable(fg, f.kde(group, "BackgroundNormal"), group);
            }
        }
    }

    /// Breeze writes it on the accent in entries and spin buttons. It must also be readable on the
    /// row fill, and in some schemes no colour is both.
    #[test]
    fn unfocused_selected_text_on_the_accent_is_better_than_before() {
        let on_accent = tuned().into_iter().map(|(id, p)| {
            let f = Files::of(&p);
            let text = f.breeze("theme_unfocused_selected_fg_color");
            (id, contrast(text, f.breeze("theme_selected_bg_color")))
        });
        let on_accent = Vec::from_iter(on_accent);
        for (id, contrast) in &on_accent {
            assert!(*contrast >= 1.75, "{id}: {contrast}");
        }
        let readable = on_accent.iter().filter(|(_, c)| *c >= FLOOR).count();
        assert!(readable >= 24, "{readable}");
    }

    #[test]
    fn an_unfocused_selection_is_still_visible() {
        for (id, p) in tuned() {
            let f = Files::of(&p);
            let view = f.breeze("theme_unfocused_view_bg_color");
            for name in [
                "theme_unfocused_selected_bg_color",
                "theme_unfocused_selected_bg_color_alt",
            ] {
                let apart = contrast(f.breeze(name), view);
                assert!(apart >= 1.15, "{id}: {name}: {apart}");
            }
        }
    }

    #[test]
    fn disabled_text_reads_as_disabled() {
        let tuned = Vec::from_iter(tuned().into_iter().map(|(id, _)| id));
        for (id, p) in builtins() {
            let f = Files::of(&p);
            let disabled = f.breeze("insensitive_fg_color");
            let apart = contrast(disabled, f.breeze("theme_fg_color"));
            // `dim` sits close to `text` in some schemes; 1.38 is what all the tuned ones reach.
            assert!(apart >= 1.38 || !tuned.contains(&id), "{id}: {apart}");
            assert!(
                contrast(disabled, f.breeze("theme_bg_color")) >= FLOOR,
                "{id}"
            );
        }
    }

    #[test]
    fn on_fill_is_readable_on_the_four_hue_fills() {
        for (id, p) in builtins() {
            for (name, fill) in [
                ("accent", p.accent),
                ("error", p.error),
                ("warn", p.warn),
                ("ok", p.ok),
            ] {
                assert!(contrast(on_fill(&p, fill), fill) >= FLOOR, "{id}: {name}");
            }
        }
    }
}
