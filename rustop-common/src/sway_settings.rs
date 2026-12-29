//! More of sway's settings that it takes over IPC, for system-settings' Windows page: the table
//! of them, the file of rustop's own that keeps the ones that were set there, and the commands
//! that put them into a running sway. As with `windows`, nothing is written to sway's config:
//! the page sends a change as it is made, and `themed` sends what is saved when it starts.
//!
//! A setting that was never touched on the page is not saved and never sent: sway's config
//! stands for it. The exceptions: the borders' colours come from the theme unless
//! `theme_borders` was switched off (then one can still be picked as a place in the theme, and
//! follows it), and smart corners, inset borders, the accent line, the
//! accent edge and the shadows' colours have defaults of the page's own. To offer another setting, add a row to
//! `SETTINGS`.
use crate::Palette;
use std::path::{Path, PathBuf};

pub enum Kind {
    /// On or off: 1 or 0.
    Switch,
    Range { min: u32, max: u32, step: u32, unit: &'static str },
    /// 0xRRGGBBAA.
    Colour,
}

pub struct Setting {
    /// Its command in sway's config, and its line in the saved file.
    pub key: &'static str,
    pub label: &'static str,
    /// The heading it is shown under.
    pub group: &'static str,
    pub kind: Kind,
    /// sway's own value, where its config does not set one.
    pub default: u32,
    /// Which word after the command holds it in sway's config: the first, but for the colours
    /// of `client.*`, where the window's border is the fifth.
    word: usize,
    /// A value as sway's config has it (`no`, `0.25`, `#285577`) to the number kept here.
    read: fn(&str) -> Option<u32>,
    /// The messages that set it, given sway's config for what the command needs beside it. One
    /// command each: joined, sway would split them at commas and run the tail on whichever
    /// window has the focus.
    send: fn(u32, &str) -> Vec<String>,
}

fn switch(word: &str) -> Option<u32> {
    match word {
        "yes" | "enable" | "enabled" | "on" | "true" | "always" | "1" => Some(1),
        "no" | "disable" | "disabled" | "off" | "false" | "0" => Some(0),
        _ => None,
    }
}

fn whole(word: &str) -> Option<u32> {
    word.parse::<f32>().ok().map(|v| v.round() as u32)
}

/// sway has 0.25 where the page has 25 %.
fn fraction(word: &str) -> Option<u32> {
    word.parse::<f32>().ok().map(|v| (v * 100.0).round() as u32)
}

/// `#rrggbb` or `#rrggbbaa`.
fn colour(word: &str) -> Option<u32> {
    let hex = word.strip_prefix('#')?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(v << 8 | 0xff),
        8 => Some(v),
        _ => None,
    }
}

/// A colour of the theme as it is saved, `base0Dff`: its place there and its alpha.
fn theme_colour(word: &str) -> Option<(u8, u32)> {
    let v = word.strip_prefix("base").filter(|hex| hex.len() == 4).and_then(|hex| u16::from_str_radix(hex, 16).ok())?;
    let [place, alpha] = v.to_be_bytes();
    (place < 16).then_some((place, alpha.into()))
}

/// The colour at `place` in the theme, as see-through as `v`.
pub fn theme_value(t: &Palette, place: u8, v: u32) -> u32 {
    let c = t.base[place as usize];
    u32::from_be_bytes([c.r(), c.g(), c.b(), v as u8])
}

/// `client.<class>` with the window's border in `border`. The command takes five colours and
/// has none to set one alone: the other four are the ones in sway's config, or sway's own
/// (`stock`) where its config has no such line.
/// shortcut: a config line with fewer than four colours gets sway's own for all four; read
/// what sway derives for the missing ones when a config is written that way.
fn client(class: &str, stock: [&str; 4], border: u32, config: &str) -> String {
    let line = config.lines().rfind(|l| l.split_whitespace().next() == Some(class));
    let theirs: Vec<&str> = line.map(|l| l.split_whitespace().skip(1).take(4).collect()).unwrap_or_default();
    let four = if theirs.len() == 4 && theirs.iter().all(|c| colour(c).is_some()) { theirs } else { stock.to_vec() };
    format!("{class} {} #{border:08x}", four.join(" "))
}

/// The accent line's control points along the edge, (position, opacity): what `border_line` is
/// sent with, and what `line_alpha` draws.
const LINE_POINTS: [(f32, f32); 4] = [(0.1, 0.0), (0.4, 1.0), (0.6, 1.0), (0.9, 0.0)];

/// How opaque the accent line is at `x` along the straight part of the edge, both 0 to 1: the
/// fork's `gaussian` curve (`border_line_alpha` in its `sway/border_line.c`) through
/// `LINE_POINTS`, for a program that draws the frame of a window itself.
pub fn line_alpha(x: f32) -> f32 {
    // Half a normal curve from 0 at t = 0, which is 3σ from its peak, to 1 at t = 1.
    let bell = |t: f32| ((-4.5 * (1.0 - t) * (1.0 - t)).exp() - (-4.5f32).exp()) / (1.0 - (-4.5f32).exp());
    let Some(i) = LINE_POINTS.iter().position(|p| x <= p.0) else { return LINE_POINTS[LINE_POINTS.len() - 1].1 };
    if i == 0 {
        return LINE_POINTS[0].1;
    }
    let ((x0, a0), (x1, a1)) = (LINE_POINTS[i - 1], LINE_POINTS[i]);
    let t = (x - x0) / (x1 - x0);
    a0 + (a1 - a0) * if a1 >= a0 { bell(t) } else { 1.0 - bell(1.0 - t) }
}

fn able(on: u32) -> &'static str {
    if on > 0 { "enable" } else { "disable" }
}

/// `divider_hint`, `border_inset`, `border_line`, `border_line_hover` and `border_offset` are Matt's swayfx fork's; another sway refuses them, unseen. The fork also makes
/// `shadows` and `blur` reach every open window; stock swayfx sets only the focused one.
pub static SETTINGS: [Setting; 18] = [
    // On, swayfx rounds no corner on a workspace without a gap at the top.
    Setting { key: "smart_corner_radius", label: "Smart corners", group: "Layout", kind: Kind::Switch, default: 0, word: 1, read: switch, send: |v, _| vec![format!("smart_corner_radius {}", able(v))] },
    // The fork's: the border is drawn over the focused window's edges, and only there.
    Setting { key: "border_inset", label: "Inset borders", group: "Borders", kind: Kind::Switch, default: 1, word: 1, read: switch, send: |v, _| vec![format!("border_inset {}", able(v))] },
    // The fork's `border_line`: in place of the ring, a line along the top that is opaque in the
    // middle fifth and has faded to nothing, along half a normal curve, a tenth from either side.
    // With it `border_line_hover`: half as long and at most 60% opaque, on the window under the
    // pointer that a click would focus.
    Setting {
        key: "border_line",
        label: "Accent line on top",
        group: "Borders",
        kind: Kind::Switch,
        default: 1,
        word: 1,
        read: |word| Some((word != "none").into()),
        send: |v, _| match v {
            0 => vec!["border_line none".into(), "border_line_hover none".into()],
            _ => vec![format!("border_line top gaussian{}", LINE_POINTS.map(|(x, a)| format!(" {x} {a}")).concat()), "border_line_hover top gaussian 0.3 0 0.45 0.6 0.55 0.6 0.7 0".into()],
        },
    },
    // The fork's `border_offset`: the window's own shape in the accent, this many pixels above it.
    // While there is one it takes the place of the ring and the line. 0 is none.
    Setting { key: "border_offset", label: "Accent edge on top", group: "Borders", kind: Kind::Range { min: 0, max: 6, step: 1, unit: " px" }, default: 3, word: 1, read: whole, send: |v, _| vec![match v {
        0 => "border_offset none".into(),
        _ => format!("border_offset 0 -{v}"),
    }] },
    // Not a sway setting, so it sends nothing itself: see `with_theme`.
    Setting { key: "theme_borders", label: "Use theme colors for borders", group: "Borders", kind: Kind::Switch, default: 1, word: 1, read: switch, send: |_, _| Vec::new() },
    Setting {
        key: "client.focused",
        label: "Border of the focused window",
        group: "Borders",
        kind: Kind::Colour,
        default: 0x285577ff,
        word: 5,
        read: colour,
        send: |v, config| vec![client("client.focused", ["#4c7899", "#285577", "#ffffff", "#2e9ef4"], v, config)],
    },
    // A window that is not focused, and the one that was last focused in a container that is not.
    Setting {
        key: "client.unfocused",
        label: "Border of the other windows",
        group: "Borders",
        kind: Kind::Colour,
        default: 0x222222ff,
        word: 5,
        read: colour,
        send: |v, config| vec![client("client.unfocused", ["#333333", "#222222", "#888888", "#292d2e"], v, config), client("client.focused_inactive", ["#333333", "#5f676a", "#ffffff", "#484e50"], v, config)],
    },
    // shortcut: `hide_edge_borders --i3 both` reads as sway's own (shown); read past the flag
    // when a config has it.
    Setting {
        key: "hide_edge_borders",
        label: "Borders at the screen's edges",
        group: "Borders",
        kind: Kind::Switch,
        default: 1,
        word: 1,
        read: |word| match word {
            "none" => Some(1),
            "vertical" | "horizontal" | "both" | "smart" | "smart_no_gaps" => Some(0),
            _ => None,
        },
        send: |v, _| vec![format!("hide_edge_borders {}", if v > 0 { "none" } else { "both" })],
    },
    Setting { key: "divider_hint", label: "Dividers shown under the pointer", group: "Pointer", kind: Kind::Switch, default: 1, word: 1, read: switch, send: |v, _| vec![format!("divider_hint {}", able(v))] },
    Setting { key: "focus_follows_mouse", label: "Focus follows the pointer", group: "Pointer", kind: Kind::Switch, default: 1, word: 1, read: switch, send: |v, _| vec![format!("focus_follows_mouse {}", if v > 0 { "yes" } else { "no" })] },
    Setting { key: "shadows", label: "Shadows", group: "Effects", kind: Kind::Switch, default: 0, word: 1, read: switch, send: |v, _| vec![format!("shadows {}", able(v))] },
    Setting { key: "shadow_blur_radius", label: "Shadow size", group: "Effects", kind: Kind::Range { min: 0, max: 60, step: 2, unit: " px" }, default: 20, word: 1, read: whole, send: |v, _| vec![format!("shadow_blur_radius {v}")] },
    Setting { key: "shadow_color", label: "Shadow colour", group: "Effects", kind: Kind::Colour, default: 0x000000a6, word: 1, read: colour, send: |v, _| vec![format!("shadow_color #{v:08x}")] },
    // 40 % to the focused window's 65 %; sway's own has both at 50 %. After `shadow_color`,
    // which sets this one too while the two are equal.
    // shortcut: so with equal colours picked, a new `shadow_color` moves both and the page shows
    // the old one here until the next login; send this one again too if that bothers anyone.
    Setting { key: "shadow_inactive_color", label: "Shadow colour of unfocused windows", group: "Effects", kind: Kind::Colour, default: 0x00000066, word: 1, read: colour, send: |v, _| vec![format!("shadow_inactive_color #{v:08x}")] },
    Setting { key: "blur", label: "Blur behind see-through windows", group: "Effects", kind: Kind::Switch, default: 0, word: 1, read: switch, send: |v, _| vec![format!("blur {}", able(v))] },
    Setting { key: "blur_radius", label: "Blur strength", group: "Effects", kind: Kind::Range { min: 0, max: 10, step: 1, unit: "" }, default: 5, word: 1, read: whole, send: |v, _| vec![format!("blur_radius {v}")] },
    // The first is for windows opened from now on, the second for the ones already open.
    Setting {
        key: "default_dim_inactive",
        label: "Dimming of unfocused windows",
        group: "Effects",
        kind: Kind::Range { min: 0, max: 50, step: 5, unit: " %" },
        default: 0,
        word: 1,
        read: fraction,
        send: |v, _| vec![format!("default_dim_inactive {:.2}", v as f32 / 100.0), format!("[all] dim_inactive {:.2}", v as f32 / 100.0)],
    },
    Setting { key: "animation_duration_ms", label: "Animation length", group: "Effects", kind: Kind::Range { min: 0, max: 500, step: 25, unit: " ms" }, default: 0, word: 1, read: whole, send: |v, _| vec![format!("animation_duration_ms {v}")] },
];

impl Setting {
    /// Whether its default is the page's own, sent to sway even if it was never touched.
    fn ours(&self) -> bool {
        matches!(self.key, "smart_corner_radius" | "border_inset" | "border_line" | "border_offset" | "shadow_color" | "shadow_inactive_color")
    }

    /// Holds a value to what the page can show.
    fn fit(&self, v: u32) -> u32 {
        match self.kind {
            Kind::Switch => v.min(1),
            Kind::Range { min, max, .. } => v.clamp(min, max),
            Kind::Colour => v,
        }
    }
}

/// A value for each of `SETTINGS`, in its order; `None` where none is known. Then, for a colour
/// that was picked from the theme, its place there (13 for base0D): of the value itself only the
/// alpha counts then, and `with_theme` puts in the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Values(pub [Option<u32>; SETTINGS.len()], pub [Option<u8>; SETTINGS.len()]);

/// `$XDG_CONFIG_HOME/rustop/sway-settings`: a line for each setting that was set, `shadows 1`,
/// `shadow_color #0000007f`, `client.focused base0Dff` (a colour of the theme, opaque).
pub fn file() -> PathBuf {
    crate::config_dir().join("rustop/sway-settings")
}

/// The saved settings; none if the file is not there or cannot be read.
pub fn load(path: &Path) -> Values {
    std::fs::read_to_string(path).map(|text| Values::from_saved(&text)).unwrap_or_default()
}

pub fn save(path: &Path, v: Values) -> std::io::Result<()> {
    crate::write_atomic(path, v.to_saved())
}

/// The `word`th word after `key` on the last line that starts with it.
fn last<'a>(text: &'a str, key: &str, word: usize) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(key)).then(|| words.nth(word - 1)).flatten()
        })
        .next_back()
}

impl Values {
    fn from_saved(text: &str) -> Values {
        let mut all = Values::default();
        for (i, s) in SETTINGS.iter().enumerate() {
            let Some(word) = last(text, s.key, 1) else { continue };
            if let (Kind::Colour, Some((place, alpha))) = (&s.kind, theme_colour(word)) {
                (all.0[i], all.1[i]) = (Some(alpha), Some(place));
            } else {
                all.0[i] = colour(word).or_else(|| word.parse().ok()).map(|v| s.fit(v));
            }
        }
        all
    }

    fn to_saved(self) -> String {
        SETTINGS
            .iter()
            .zip(self.0.into_iter().zip(self.1))
            .filter_map(|(s, (v, place))| {
                let v = v?;
                Some(match (&s.kind, place) {
                    (Kind::Colour, Some(place)) => format!("{} base{place:02X}{:02x}\n", s.key, v & 0xff),
                    (Kind::Colour, None) => format!("{} #{v:08x}\n", s.key),
                    _ => format!("{} {v}\n", s.key),
                })
            })
            .collect()
    }

    /// What sway's config sets, and sway's own value for what it does not: a value for each.
    pub fn from_sway_config(config: &str) -> Values {
        Values(std::array::from_fn(|i| {
            let s = &SETTINGS[i];
            Some(s.fit(last(config, s.key, s.word).filter(|_| !s.ours()).and_then(s.read).unwrap_or(s.default)))
        }), Default::default())
    }

    /// These values, and `base`'s where there is none.
    pub fn or(self, base: Values) -> Values {
        Values(std::array::from_fn(|i| self.0[i].or(base.0[i])), std::array::from_fn(|i| if self.0[i].is_some() { self.1[i] } else { base.1[i] }))
    }

    /// Values for the settings whose default is the page's own, whatever sway's config says.
    pub fn defaults() -> Values {
        Values(std::array::from_fn(|i| SETTINGS[i].ours().then_some(SETTINGS[i].default)), Default::default())
    }

    /// Whether the borders' colours come from the theme: unless that was switched off.
    pub fn theme_borders(self) -> bool {
        self.not_off("theme_borders")
    }

    /// The value of the setting with this `key`.
    pub fn get(self, key: &str) -> Option<u32> {
        SETTINGS.iter().zip(self.0).find(|(s, _)| s.key == key)?.1
    }

    /// For the switches that are on until they are switched off.
    fn not_off(self, key: &str) -> bool {
        SETTINGS.iter().zip(self.0).all(|(s, v)| s.key != key || v != Some(0))
    }

    /// Whether `s` has an effect with these values, so that the page shows it: not a border's
    /// colour while the theme gives it, nor the other windows' while borders are inset, nor the
    /// edge while they are not, nor the line then or while there is an edge.
    pub fn offers(self, s: &Setting) -> bool {
        match s.key {
            "client.focused" => !self.theme_borders(),
            "client.unfocused" => !self.theme_borders() && !self.not_off("border_inset"),
            "border_line" => self.not_off("border_inset") && self.get("border_offset") == Some(0),
            "border_offset" => self.not_off("border_inset"),
            _ => true,
        }
    }

    /// The colours that change with the theme, and nothing else.
    pub fn of_theme(self, t: &Palette) -> Values {
        let mut v = Values::default();
        for (i, s) in SETTINGS.iter().enumerate() {
            v.0[i] = match s.key {
                "client.focused" if self.theme_borders() => Some(u32::from_be_bytes(t.accent.to_array())),
                "client.unfocused" if self.theme_borders() => Some(u32::from_be_bytes(t.raised.to_array())),
                _ => self.1[i].zip(self.0[i]).map(|(place, v)| theme_value(t, place, v)),
            };
        }
        v
    }

    /// What sway is to have: these values, with the theme's colours where they come from it.
    /// What was picked stays in what is saved, for when `theme_borders` is turned off again.
    pub fn with_theme(self, t: &Palette) -> Values {
        self.of_theme(t).or(self)
    }

    /// The messages that take a running sway from `before` to these values: only what changed,
    /// and nothing for a setting without a value. With `None`, where sway's state is not known
    /// (a start), every setting that has a value. `config` is sway's config's text.
    pub fn commands(self, before: Option<Values>, config: &str) -> Vec<String> {
        SETTINGS
            .iter()
            .enumerate()
            .filter_map(|(i, s)| self.0[i].filter(|&v| before.is_none_or(|b| b.0[i] != Some(v))).map(|v| (s.send)(v, config)))
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(key: &str) -> usize {
        SETTINGS.iter().position(|s| s.key == key).unwrap()
    }

    fn with(pairs: &[(&str, u32)]) -> Values {
        let mut v = Values::default();
        for (key, value) in pairs {
            v.0[at(key)] = Some(*value);
        }
        v
    }

    /// The colours in Matt's config: black borders, which pass for gaps.
    const MATTS: &str = "client.focused          #45475a   #45475a    #ffffff   #000000   #000000\nclient.focused_inactive #45475a   #45475a    #cdd6f4   #000000   #000000\nclient.unfocused        #313244   #1e1e2e    #6c7086   #000000   #000000\n";

    fn get(v: Values, key: &str) -> Option<u32> {
        v.0[at(key)]
    }

    #[test]
    fn reads_sways_config_and_sways_own_values() {
        // Matt's config says these; the rest is as sway starts.
        let v = Values::from_sway_config(&format!("{MATTS}# shadows disable\nshadows enable\nfocus_follows_mouse no\nshadow_blur_radius 24\nshadow_color #0000007f\n"));
        assert!(v.0.iter().all(Option::is_some));
        assert_eq!((get(v, "shadows"), get(v, "focus_follows_mouse"), get(v, "shadow_blur_radius"), get(v, "shadow_color")), (Some(1), Some(0), Some(24), Some(0xa6)));
        assert_eq!((get(v, "client.focused"), get(v, "client.unfocused")), (Some(0xff), Some(0xff)));
        // The switch says whether the borders at the screen's edges are shown.
        assert_eq!(get(Values::from_sway_config("hide_edge_borders both"), "hide_edge_borders"), Some(0));
        assert_eq!(get(Values::from_sway_config("hide_edge_borders both\nhide_edge_borders none"), "hide_edge_borders"), Some(1));
        let own = Values::from_sway_config("");
        assert_eq!(get(own, "hide_edge_borders"), Some(1));
        assert_eq!((get(own, "divider_hint"), get(own, "blur"), get(own, "blur_radius"), get(own, "default_dim_inactive"), get(own, "animation_duration_ms")), (Some(1), Some(0), Some(5), Some(0), Some(0)));
        assert_eq!((get(own, "client.focused"), get(own, "client.unfocused"), get(own, "shadow_color")), (Some(0x285577ff), Some(0x222222ff), Some(0xa6)));
        // sway's fractions and floats; the last line counts; out of the page's range is held to it.
        let v = Values::from_sway_config("default_dim_inactive 0.1\ndefault_dim_inactive 0.25\nanimation_duration_ms 150.0\nblur enable\ndivider_hint disable");
        assert_eq!((get(v, "default_dim_inactive"), get(v, "animation_duration_ms"), get(v, "blur"), get(v, "divider_hint")), (Some(25), Some(150), Some(1), Some(0)));
        let v = Values::from_sway_config("default_dim_inactive 0.9\nanimation_duration_ms 4000\nshadows $s\nblur\nfocus_follows_mouse always\nshadow_color red\nclient.focused #111111 #222222 #333333");
        assert_eq!((get(v, "default_dim_inactive"), get(v, "animation_duration_ms"), get(v, "shadows"), get(v, "blur"), get(v, "focus_follows_mouse")), (Some(50), Some(500), Some(0), Some(0), Some(1)));
        assert_eq!((get(v, "shadow_color"), get(v, "client.focused")), (Some(0xa6), Some(0x285577ff)));
    }

    #[test]
    fn only_what_was_set_is_saved() {
        let dir = std::env::temp_dir().join(format!("rustop-sway-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rustop/sway-settings");
        assert_eq!(load(&path), Values::default()); // nothing saved: nothing is known
        let v = with(&[("shadows", 0), ("default_dim_inactive", 20), ("client.focused", 0x88c0d0ff), ("shadow_color", 0x10203040)]);
        save(&path, v).unwrap(); // makes the folder
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "client.focused #88c0d0ff\nshadows 0\nshadow_color #10203040\ndefault_dim_inactive 20\n");
        assert_eq!(load(&path), v);
        // A damaged file gives what it still says, in range, and never a panic.
        std::fs::write(&path, "shadows 7\nblur maybe\nanimation_duration_ms 9000\nclient.focused #12345\nclient.unfocused #abcdef\nnoise\n\n").unwrap();
        assert_eq!(load(&path), with(&[("shadows", 1), ("animation_duration_ms", 500), ("client.unfocused", 0xabcdefff)]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn untouched_settings_show_what_sway_has() {
        let sway = Values::from_sway_config("shadows enable\nfocus_follows_mouse no");
        let shown = with(&[("shadows", 0)]).or(sway);
        assert_eq!((get(shown, "shadows"), get(shown, "focus_follows_mouse"), get(shown, "divider_hint")), (Some(0), Some(0), Some(1)));
    }

    #[test]
    fn commands_cover_only_what_is_set_and_changed() {
        // A start: what is saved goes, and nothing else, so sway's config stands for the rest.
        assert!(Values::default().commands(None, "").is_empty());
        assert_eq!(with(&[("focus_follows_mouse", 0), ("divider_hint", 1)]).commands(None, ""), ["divider_hint enable", "focus_follows_mouse no"]);
        // A change on the page: that setting only.
        let was = Values::from_sway_config("");
        assert!(was.commands(Some(was), "").is_empty());
        let mut now = was;
        now.0[at("shadows")] = Some(1);
        assert_eq!(now.commands(Some(was), ""), ["shadows enable"]);
        now.0[at("blur")] = Some(1);
        assert_eq!(now.commands(Some(was), ""), ["shadows enable", "blur enable"]);
        // Dimming: windows opened later, and the ones open now.
        assert_eq!(with(&[("default_dim_inactive", 25)]).commands(None, ""), ["default_dim_inactive 0.25", "[all] dim_inactive 0.25"]);
        assert_eq!(with(&[("animation_duration_ms", 150), ("shadow_blur_radius", 30), ("blur_radius", 3)]).commands(Some(was), ""), ["shadow_blur_radius 30", "blur_radius 3", "animation_duration_ms 150"]);
        assert_eq!(with(&[("shadow_color", 0x10203040)]).commands(None, ""), ["shadow_color #10203040"]);
        assert_eq!(with(&[("hide_edge_borders", 0)]).commands(None, ""), ["hide_edge_borders both"]);
        assert_eq!(with(&[("hide_edge_borders", 1)]).commands(None, ""), ["hide_edge_borders none"]);
        // No message holds two commands: dimming and the accent line send two messages each.
        let all = Values(std::array::from_fn(|i| Some(SETTINGS[i].fit(1))), Default::default()).commands(None, MATTS);
        assert!(all.len() == SETTINGS.len() + 2 && all.iter().all(|c| !c.contains([',', ';'])));
    }

    #[test]
    fn a_border_colour_keeps_the_other_four_of_its_line() {
        // sway sets five colours at once: the title bar's stay as the config has them. A border
        // can be see-through.
        assert_eq!(with(&[("client.focused", 0x88c0d080)]).commands(None, MATTS), ["client.focused #45475a #45475a #ffffff #000000 #88c0d080"]);
        assert_eq!(with(&[("client.unfocused", 0x112233ff)]).commands(None, MATTS), ["client.unfocused #313244 #1e1e2e #6c7086 #000000 #112233ff", "client.focused_inactive #45475a #45475a #cdd6f4 #000000 #112233ff"]);
        // A config without the line, or with one sway could not have taken whole: sway's own.
        for config in ["", "client.focused #111111 #222222 #333333", "client.focused a b c d e"] {
            assert_eq!(with(&[("client.focused", 0x88c0d0ff)]).commands(None, config), ["client.focused #4c7899 #285577 #ffffff #2e9ef4 #88c0d0ff"], "{config:?}");
        }
    }

    #[test]
    fn some_settings_have_the_pages_defaults() {
        // Not sway's config's, which may say otherwise: they are sent even if never touched.
        let config = "smart_corner_radius enable\nborder_inset disable\n";
        assert_eq!(Values::defaults().commands(None, config), ["smart_corner_radius disable", "border_inset enable", LINE, HOVER, "border_offset 0 -3", "shadow_color #000000a6", "shadow_inactive_color #00000066"]);
        let shown = Values::from_sway_config(config);
        assert_eq!((get(shown, "smart_corner_radius"), get(shown, "border_inset")), (Some(0), Some(1)));
        // What was set on the page goes before them.
        let set = with(&[("smart_corner_radius", 1), ("border_inset", 0)]).or(Values::defaults());
        assert_eq!(set.commands(None, config), ["smart_corner_radius enable", "border_inset disable", LINE, HOVER, "border_offset 0 -3", "shadow_color #000000a6", "shadow_inactive_color #00000066"]);
    }

    /// The line the page's switch stands for: opaque in the middle fifth, gone a tenth from the sides.
    const LINE: &str = "border_line top gaussian 0.1 0 0.4 1 0.6 1 0.9 0";
    /// And the one of the window under the pointer: half as long, and at most 60% opaque.
    const HOVER: &str = "border_line_hover top gaussian 0.3 0 0.45 0.6 0.55 0.6 0.7 0";

    #[test]
    fn the_line_is_drawn_as_sway_draws_it() {
        // Nothing a tenth from the sides, opaque in the middle fifth, and the same on both sides.
        for (x, a) in [(0.0, 0.0), (0.1, 0.0), (0.4, 1.0), (0.5, 1.0), (0.6, 1.0), (0.9, 0.0), (1.0, 0.0)] {
            assert_eq!(line_alpha(x), a, "{x}");
        }
        // Measured on a window: 31% a quarter of the way along.
        assert!((line_alpha(0.25) - 0.317).abs() < 0.001 && (line_alpha(0.75) - 0.317).abs() < 0.001);
    }

    #[test]
    fn the_accent_line_is_a_shape_of_the_inset_border() {
        assert_eq!(with(&[("border_line", 1)]).commands(None, ""), [LINE, HOVER]);
        assert_eq!(with(&[("border_line", 0)]).commands(None, ""), ["border_line none", "border_line_hover none"]);
        // The page's default, whatever sway's config says.
        assert_eq!(get(Values::from_sway_config("border_line none"), "border_line"), Some(1));
        // Without inset borders there is no line to switch.
        let line = &SETTINGS[at("border_line")];
        assert!(with(&[("border_offset", 0)]).offers(line) && !with(&[("border_offset", 0), ("border_inset", 0)]).offers(line));
    }

    #[test]
    fn the_accent_edge_takes_the_lines_place() {
        assert_eq!(with(&[("border_offset", 3)]).commands(None, ""), ["border_offset 0 -3"]);
        assert_eq!(with(&[("border_offset", 0)]).commands(None, ""), ["border_offset none"]);
        // The edge needs inset borders; the line shows only where there is no edge.
        let (edge, line) = (&SETTINGS[at("border_offset")], &SETTINGS[at("border_line")]);
        assert!(Values::default().offers(edge) && !with(&[("border_inset", 0)]).offers(edge));
        assert!(with(&[("border_offset", 0)]).offers(line));
        assert!(!Values::default().offers(line) && !with(&[("border_offset", 3)]).offers(line));
        assert_eq!(Values::from_saved("border_offset 9\n").get("border_offset"), Some(6));
    }

    #[test]
    fn a_border_colour_is_offered_only_where_it_shows() {
        let offered = |pairs: &[(&str, u32)]| ["client.focused", "client.unfocused"].map(|key| with(pairs).offers(&SETTINGS[at(key)]));
        // By default the theme gives them.
        assert_eq!(offered(&[]), [false, false]);
        assert_eq!(offered(&[("border_inset", 0)]), [false, false]);
        // An inset border has no colour for the other windows.
        assert_eq!(offered(&[("theme_borders", 0)]), [true, false]);
        assert_eq!(offered(&[("theme_borders", 0), ("border_inset", 0)]), [true, true]);
        assert!(Values::default().offers(&SETTINGS[at("shadow_color")]) && Values::default().offers(&SETTINGS[at("border_inset")]));
    }

    #[test]
    fn a_colour_picked_from_the_theme_follows_it() {
        let user = Path::new("/nonexistent/rustop-common");
        let [dark, light] = ["twilight", "gruvbox-light-medium"].map(|id| Palette::from_scheme(&crate::schemes_in(user).into_iter().find(|s| s.id == id).unwrap()));
        assert_ne!(dark.base[8], light.base[8]);
        // Saved by its place in the theme, with how see-through it is.
        let text = "theme_borders 0\nclient.focused base0880\nclient.unfocused #112233ff\n";
        let v = Values::from_saved(text);
        assert_eq!(v.to_saved(), text);
        assert_eq!(v.1[at("client.focused")], Some(8));
        for t in [dark, light] {
            let c = t.base[8];
            let picked = u32::from_be_bytes([c.r(), c.g(), c.b(), 0x80]);
            assert_eq!(v.with_theme(&t).get("client.focused"), Some(picked));
            // A new theme changes this colour and not the fixed one.
            assert_eq!(v.of_theme(&t), with(&[("client.focused", picked)]));
        }
        // Another base's place never lands on a value it does not belong to.
        let sway = Values::from_sway_config("");
        assert_eq!(v.or(sway).1, v.1);
        assert_eq!(with(&[("client.focused", 0x445566ff)]).or(v).1[at("client.focused")], None);
        // Under the switch the theme's own choice of colours goes first; the pick stays saved.
        let on = Values::from_saved("client.focused base08ff\n");
        assert_eq!(on.with_theme(&dark).get("client.focused"), Some(u32::from_be_bytes(dark.accent.to_array())));
        assert_eq!(on.to_saved(), "client.focused base08ff\n");
        // Not a place in a theme, not a colour's line, not whole.
        for bad in ["client.focused base10ff", "client.focused base08", "client.focused base0é80", "shadows base01ff"] {
            assert_eq!(Values::from_saved(bad), Values::default(), "{bad}");
        }
    }

    #[test]
    fn borders_take_the_themes_colours_unless_switched_off() {
        let t = crate::cur();
        let hex = |c: egui::Color32| format!("#{:02x}{:02x}{:02x}ff", c.r(), c.g(), c.b());
        let line = |cmds: &[String], i: usize| cmds[i].split_whitespace().last().unwrap().to_owned();
        // By default, also over a picked colour, which stays saved.
        let picked = with(&[("client.focused", 0xcc8a8a80)]);
        for v in [Values::default(), picked] {
            assert!(v.theme_borders());
            let cmds = v.with_theme(&t).commands(None, MATTS);
            assert_eq!(cmds.len(), 3);
            assert_eq!([line(&cmds, 0), line(&cmds, 1), line(&cmds, 2)], [hex(t.accent), hex(t.raised), hex(t.raised)]);
        }
        // Switched off: the picked colour, and nothing for one that was not picked.
        let mut off = picked;
        off.0[at("theme_borders")] = Some(0);
        assert!(!off.theme_borders());
        assert_eq!(off.with_theme(&t), off);
        assert_eq!(off.with_theme(&t).commands(None, MATTS), ["client.focused #45475a #45475a #ffffff #000000 #cc8a8a80"]);
        // The switch alone changes the colours.
        let sway = Values::from_sway_config(MATTS);
        assert!(sway.theme_borders());
        let cmds = off.or(sway).with_theme(&t).commands(Some(picked.or(sway).with_theme(&t)), MATTS);
        assert_eq!([line(&cmds, 0), line(&cmds, 1), line(&cmds, 2)], ["#cc8a8a80", "#000000ff", "#000000ff"]);
    }
}
