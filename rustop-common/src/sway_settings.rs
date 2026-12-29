//! More of sway's settings that it takes over IPC, for system-settings' Windows page: the table
//! of them, the file of rustop's own that keeps the ones that were set there, and the commands
//! that put them into a running sway. As with `windows`, nothing is written to sway's config:
//! the page sends a change as it is made, and `themed` sends what is saved when it starts.
//!
//! A setting that was never touched on the page is not saved and never sent: sway's config
//! stands for it. The exceptions: smart corners and the shadows' colours have defaults of the
//! page's own. To offer another setting, add a row to `SETTINGS`.
//!
//! A colour can be picked as a place in the theme (`base0D`), and then follows it.
//!
//! The windows' border is no setting: `border_commands` is the one look they have.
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
    /// A value as sway's config has it (`no`, `0.25`, `#285577`) to the number kept here.
    read: fn(&str) -> Option<u32>,
    /// The messages that set it. One command each: joined, sway would split them at commas and
    /// run the tail on whichever window has the focus.
    send: fn(u32) -> Vec<String>,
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

/// sway's own four colours (border, background, text, indicator) of each class.
const FOCUSED: [&str; 4] = ["#4c7899", "#285577", "#ffffff", "#2e9ef4"];
const FOCUSED_INACTIVE: [&str; 4] = ["#333333", "#5f676a", "#ffffff", "#484e50"];
const UNFOCUSED: [&str; 4] = ["#333333", "#222222", "#888888", "#292d2e"];

/// `client.<class>` with the window's border in `border`. The command takes five colours and has
/// none to set one alone: the other four are the ones of the `from` line in sway's config
/// (`config` is its text), or sway's own (`stock`) where its config has no such line.
/// shortcut: a config line with fewer than four colours gets sway's own for all four; read
/// what sway derives for the missing ones when a config is written that way. And `config` is the
/// main file alone: a line for `client.unfocused`, `client.focused_inactive` or `client.hovered`
/// in an included file (`sway.d`) loses its effect at every start of themed; read the included
/// files too when someone sets those colours there.
fn client(class: &str, from: &str, stock: [&str; 4], border: u32, config: &str) -> String {
    let line = config.lines().rfind(|l| l.split_whitespace().next() == Some(from));
    let theirs: Vec<&str> = line.map(|l| l.split_whitespace().skip(1).take(4).collect()).unwrap_or_default();
    let four = if theirs.len() == 4 && theirs.iter().all(|c| colour(c).is_some()) { theirs } else { stock.to_vec() };
    format!("{class} {} #{border:08x}", four.join(" "))
}

/// The border in the theme's accent: on the focused window, and at half strength on the one under
/// the pointer, which otherwise has the colours of an unfocused one.
pub fn accent_commands(t: &Palette, config: &str) -> Vec<String> {
    let accent = u32::from_be_bytes(t.accent.to_array()) & !0xff;
    vec![
        client("client.focused", "client.focused", FOCUSED, accent | 0xff, config),
        client("client.hovered", "client.unfocused", UNFOCUSED, accent | 0x80, config),
    ]
}

/// The one look of the windows' borders, for a sway that has just started: the accent edge, a real
/// border on top of the focused window and, half as strong, of the one under the pointer. Every
/// other window has the border too, fully see-through, so none changes size with the focus.
/// `border_*` and `client.hovered` are Matt's swayfx fork's; another sway refuses them, unseen.
pub fn border_commands(t: &Palette, config: &str) -> Vec<String> {
    let px = crate::ACCENT_EDGE;
    let mut cmds = vec![
        "border_sides top".into(),
        "border_inset disable".into(),
        "hide_edge_borders none".into(), // or the windows at the top would lose it
        "border_line none".into(),
        "border_line_hover none".into(),
        format!("default_border pixel {px}"), // windows opened from now on
        format!("default_floating_border pixel {px}"), // and the ones that float themselves
        format!("[tiling] border pixel {px}"), // the tiled ones already open
        // Our own that float: they opened with the config's. Another's may be meant to have none.
        format!("[floating app_id=\"^me.olenik\"] border pixel {px}"),
        client("client.unfocused", "client.unfocused", UNFOCUSED, 0, config),
        client("client.focused_inactive", "client.focused_inactive", FOCUSED_INACTIVE, 0, config),
    ];
    cmds.extend(accent_commands(t, config));
    cmds
}

fn able(on: u32) -> &'static str {
    if on > 0 { "enable" } else { "disable" }
}

/// `divider_hint` is Matt's swayfx fork's; another sway refuses it, unseen. The fork also makes
/// `shadows` and `blur` reach every open window; stock swayfx sets only the focused one.
pub static SETTINGS: [Setting; 11] = [
    // On, swayfx rounds no corner on a workspace without a gap at the top.
    Setting { key: "smart_corner_radius", label: "Smart corners", group: "Layout", kind: Kind::Switch, default: 0, read: switch, send: |v| vec![format!("smart_corner_radius {}", able(v))] },
    Setting { key: "divider_hint", label: "Dividers shown under the pointer", group: "Pointer", kind: Kind::Switch, default: 1, read: switch, send: |v| vec![format!("divider_hint {}", able(v))] },
    Setting { key: "focus_follows_mouse", label: "Focus follows the pointer", group: "Pointer", kind: Kind::Switch, default: 1, read: switch, send: |v| vec![format!("focus_follows_mouse {}", if v > 0 { "yes" } else { "no" })] },
    Setting { key: "shadows", label: "Shadows", group: "Effects", kind: Kind::Switch, default: 0, read: switch, send: |v| vec![format!("shadows {}", able(v))] },
    Setting { key: "shadow_blur_radius", label: "Shadow size", group: "Effects", kind: Kind::Range { min: 0, max: 60, step: 2, unit: " px" }, default: 20, read: whole, send: |v| vec![format!("shadow_blur_radius {v}")] },
    Setting { key: "shadow_color", label: "Shadow colour", group: "Effects", kind: Kind::Colour, default: 0x000000a6, read: colour, send: |v| vec![format!("shadow_color #{v:08x}")] },
    // 40 % to the focused window's 65 %; sway's own has both at 50 %. After `shadow_color`,
    // which sets this one too while the two are equal.
    // shortcut: so with equal colours picked, a new `shadow_color` moves both and the page shows
    // the old one here until the next login; send this one again too if that bothers anyone.
    Setting { key: "shadow_inactive_color", label: "Shadow colour of unfocused windows", group: "Effects", kind: Kind::Colour, default: 0x00000066, read: colour, send: |v| vec![format!("shadow_inactive_color #{v:08x}")] },
    Setting { key: "blur", label: "Blur behind see-through windows", group: "Effects", kind: Kind::Switch, default: 0, read: switch, send: |v| vec![format!("blur {}", able(v))] },
    Setting { key: "blur_radius", label: "Blur strength", group: "Effects", kind: Kind::Range { min: 0, max: 10, step: 1, unit: "" }, default: 5, read: whole, send: |v| vec![format!("blur_radius {v}")] },
    // The first is for windows opened from now on, the second for the ones already open.
    Setting {
        key: "default_dim_inactive",
        label: "Dimming of unfocused windows",
        group: "Effects",
        kind: Kind::Range { min: 0, max: 50, step: 5, unit: " %" },
        default: 0,
        read: fraction,
        send: |v| vec![format!("default_dim_inactive {:.2}", v as f32 / 100.0), format!("[all] dim_inactive {:.2}", v as f32 / 100.0)],
    },
    Setting { key: "animation_duration_ms", label: "Animation length", group: "Effects", kind: Kind::Range { min: 0, max: 500, step: 25, unit: " ms" }, default: 0, read: whole, send: |v| vec![format!("animation_duration_ms {v}")] },
];

impl Setting {
    /// Whether its default is the page's own, sent to sway even if it was never touched.
    fn ours(&self) -> bool {
        matches!(self.key, "smart_corner_radius" | "shadow_color" | "shadow_inactive_color")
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
/// `shadow_color #0000007f`, `shadow_color base0Dff` (a colour of the theme, opaque).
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

/// The word after `key` on the last line that starts with it.
fn last<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(key)).then(|| words.next()).flatten()
        })
        .next_back()
}

impl Values {
    fn from_saved(text: &str) -> Values {
        let mut all = Values::default();
        for (i, s) in SETTINGS.iter().enumerate() {
            let Some(word) = last(text, s.key) else { continue };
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
            Some(s.fit(last(config, s.key).filter(|_| !s.ours()).and_then(s.read).unwrap_or(s.default)))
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

    /// The value of the setting with this `key`.
    pub fn get(self, key: &str) -> Option<u32> {
        SETTINGS.iter().zip(self.0).find(|(s, _)| s.key == key)?.1
    }

    /// The colours that change with the theme, and nothing else.
    pub fn of_theme(self, t: &Palette) -> Values {
        Values(std::array::from_fn(|i| self.1[i].zip(self.0[i]).map(|(place, v)| theme_value(t, place, v))), Default::default())
    }

    /// What sway is to have: these values, with the theme's colours where they come from it.
    pub fn with_theme(self, t: &Palette) -> Values {
        self.of_theme(t).or(self)
    }

    /// The messages that take a running sway from `before` to these values: only what changed,
    /// and nothing for a setting without a value. With `None`, where sway's state is not known
    /// (a start), every setting that has a value.
    pub fn commands(self, before: Option<Values>) -> Vec<String> {
        SETTINGS
            .iter()
            .enumerate()
            .filter_map(|(i, s)| self.0[i].filter(|&v| before.is_none_or(|b| b.0[i] != Some(v))).map(|v| (s.send)(v)))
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

    /// The colours in Matt's config.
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
        let own = Values::from_sway_config("");
        assert_eq!((get(own, "divider_hint"), get(own, "blur"), get(own, "blur_radius"), get(own, "default_dim_inactive"), get(own, "animation_duration_ms")), (Some(1), Some(0), Some(5), Some(0), Some(0)));
        assert_eq!(get(own, "shadow_color"), Some(0xa6));
        // sway's fractions and floats; the last line counts; out of the page's range is held to it.
        let v = Values::from_sway_config("default_dim_inactive 0.1\ndefault_dim_inactive 0.25\nanimation_duration_ms 150.0\nblur enable\ndivider_hint disable");
        assert_eq!((get(v, "default_dim_inactive"), get(v, "animation_duration_ms"), get(v, "blur"), get(v, "divider_hint")), (Some(25), Some(150), Some(1), Some(0)));
        let v = Values::from_sway_config("default_dim_inactive 0.9\nanimation_duration_ms 4000\nshadows $s\nblur\nfocus_follows_mouse always\nshadow_color red");
        assert_eq!((get(v, "default_dim_inactive"), get(v, "animation_duration_ms"), get(v, "shadows"), get(v, "blur"), get(v, "focus_follows_mouse")), (Some(50), Some(500), Some(0), Some(0), Some(1)));
        assert_eq!(get(v, "shadow_color"), Some(0xa6));
    }

    #[test]
    fn only_what_was_set_is_saved() {
        let dir = std::env::temp_dir().join(format!("rustop-sway-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rustop/sway-settings");
        assert_eq!(load(&path), Values::default()); // nothing saved: nothing is known
        let v = with(&[("shadows", 0), ("default_dim_inactive", 20), ("shadow_color", 0x10203040)]);
        save(&path, v).unwrap(); // makes the folder
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "shadows 0\nshadow_color #10203040\ndefault_dim_inactive 20\n");
        assert_eq!(load(&path), v);
        // A damaged file gives what it still says, in range, and never a panic.
        std::fs::write(&path, "shadows 7\nblur maybe\nanimation_duration_ms 9000\nshadow_color #12345\nshadow_inactive_color #abcdef\nnoise\n\n").unwrap();
        assert_eq!(load(&path), with(&[("shadows", 1), ("animation_duration_ms", 500), ("shadow_inactive_color", 0xabcdefff)]));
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
        assert!(Values::default().commands(None).is_empty());
        assert_eq!(with(&[("focus_follows_mouse", 0), ("divider_hint", 1)]).commands(None), ["divider_hint enable", "focus_follows_mouse no"]);
        // A change on the page: that setting only.
        let was = Values::from_sway_config("");
        assert!(was.commands(Some(was)).is_empty());
        let mut now = was;
        now.0[at("shadows")] = Some(1);
        assert_eq!(now.commands(Some(was)), ["shadows enable"]);
        now.0[at("blur")] = Some(1);
        assert_eq!(now.commands(Some(was)), ["shadows enable", "blur enable"]);
        // Dimming: windows opened later, and the ones open now.
        assert_eq!(with(&[("default_dim_inactive", 25)]).commands(None), ["default_dim_inactive 0.25", "[all] dim_inactive 0.25"]);
        assert_eq!(with(&[("animation_duration_ms", 150), ("shadow_blur_radius", 30), ("blur_radius", 3)]).commands(Some(was)), ["shadow_blur_radius 30", "blur_radius 3", "animation_duration_ms 150"]);
        assert_eq!(with(&[("shadow_color", 0x10203040)]).commands(None), ["shadow_color #10203040"]);
        // No message holds two commands: dimming sends two messages.
        let all = Values(std::array::from_fn(|i| Some(SETTINGS[i].fit(1))), Default::default()).commands(None);
        assert!(all.len() == SETTINGS.len() + 1 && all.iter().all(|c| !c.contains([',', ';'])));
    }

    #[test]
    fn the_windows_have_one_border_and_no_setting_for_it() {
        let t = crate::cur();
        let cmds = border_commands(&t, MATTS);
        let mut want: Vec<String> = [
            "border_sides top",
            "border_inset disable",
            "hide_edge_borders none",
            "border_line none",
            "border_line_hover none",
            "default_border pixel 3",
            "default_floating_border pixel 3",
            "[tiling] border pixel 3",
            "[floating app_id=\"^me.olenik\"] border pixel 3",
            "client.unfocused #313244 #1e1e2e #6c7086 #000000 #00000000",
            "client.focused_inactive #45475a #45475a #cdd6f4 #000000 #00000000",
        ]
        .map(String::from)
        .to_vec();
        want.extend(accent_commands(&t, MATTS));
        assert_eq!(cmds, want);
        assert!(cmds.iter().all(|c| !c.contains([',', ';'])));
        for key in ["border_sides", "border_inset", "border_line", "theme_borders", "client.focused", "client.unfocused", "client.hovered", "hide_edge_borders"] {
            assert!(SETTINGS.iter().all(|s| s.key != key), "{key}");
        }
        assert_eq!(SETTINGS.len(), 11);
    }

    #[test]
    fn the_accent_keeps_the_other_four_colours_of_its_line() {
        // sway sets five colours at once: the title bar's stay as the config has them.
        let t = crate::cur();
        let accent = format!("#{:02x}{:02x}{:02x}", t.accent.r(), t.accent.g(), t.accent.b());
        assert_eq!(
            accent_commands(&t, MATTS),
            [format!("client.focused #45475a #45475a #ffffff #000000 {accent}ff"), format!("client.hovered #313244 #1e1e2e #6c7086 #000000 {accent}80")]
        );
        // A config without the line, or with one sway could not have taken whole: sway's own.
        for config in ["", "client.focused #111111 #222222 #333333\nclient.unfocused #111111", "client.focused a b c d e\nclient.unfocused a b c d e"] {
            assert_eq!(
                accent_commands(&t, config),
                [format!("client.focused #4c7899 #285577 #ffffff #2e9ef4 {accent}ff"), format!("client.hovered #333333 #222222 #888888 #292d2e {accent}80")],
                "{config:?}"
            );
        }
        let cmds = border_commands(&t, "");
        let line = |class: &str| cmds.iter().find(|c| c.starts_with(class)).unwrap();
        assert_eq!(line("client.unfocused"), "client.unfocused #333333 #222222 #888888 #292d2e #00000000");
        assert_eq!(line("client.focused_inactive"), "client.focused_inactive #333333 #5f676a #ffffff #484e50 #00000000");
    }

    #[test]
    fn a_file_with_the_old_border_lines_keeps_the_rest() {
        let kept = "smart_corner_radius 0\ndivider_hint 0\nfocus_follows_mouse 0\nshadow_blur_radius 40\nshadow_color #000000cb\nshadow_inactive_color #00000074\nblur 1\nblur_radius 5\ndefault_dim_inactive 0\n";
        // Matt's file as it was saved, which is why it names a command that no longer exists.
        let old = format!("border_inset 1\nborder_line 1\nborder_offset 3\ntheme_borders 0\nclient.focused base09ff\nclient.unfocused #000000ff\nhide_edge_borders 1\n{kept}");
        let v = Values::from_saved(&old);
        let nine = [("smart_corner_radius", 0), ("divider_hint", 0), ("focus_follows_mouse", 0), ("shadow_blur_radius", 40), ("shadow_color", 0xcb), ("shadow_inactive_color", 0x74), ("blur", 1), ("blur_radius", 5), ("default_dim_inactive", 0)];
        assert_eq!(v, with(&nine));
        assert_eq!(v.to_saved(), kept);
    }

    #[test]
    fn some_settings_have_the_pages_defaults() {
        // Not sway's config's, which may say otherwise: they are sent even if never touched.
        assert_eq!(Values::defaults().commands(None), ["smart_corner_radius disable", "shadow_color #000000a6", "shadow_inactive_color #00000066"]);
        assert_eq!(get(Values::from_sway_config("smart_corner_radius enable"), "smart_corner_radius"), Some(0));
        // What was set on the page goes before them.
        let set = with(&[("smart_corner_radius", 1)]).or(Values::defaults());
        assert_eq!(set.commands(None), ["smart_corner_radius enable", "shadow_color #000000a6", "shadow_inactive_color #00000066"]);
    }

    #[test]
    fn a_colour_picked_from_the_theme_follows_it() {
        let user = Path::new("/nonexistent/rustop-common");
        let [dark, light] = ["twilight", "gruvbox-light-medium"].map(|id| Palette::from_scheme(&crate::schemes_in(user).into_iter().find(|s| s.id == id).unwrap()));
        assert_ne!(dark.base[8], light.base[8]);
        // Saved by its place in the theme, with how see-through it is.
        let text = "shadow_color base0880\nshadow_inactive_color #112233ff\n";
        let v = Values::from_saved(text);
        assert_eq!(v.to_saved(), text);
        assert_eq!(v.1[at("shadow_color")], Some(8));
        for t in [dark, light] {
            let c = t.base[8];
            let picked = u32::from_be_bytes([c.r(), c.g(), c.b(), 0x80]);
            assert_eq!(v.with_theme(&t).get("shadow_color"), Some(picked));
            // A new theme changes this colour and not the fixed one.
            assert_eq!(v.of_theme(&t), with(&[("shadow_color", picked)]));
        }
        // Another base's place never lands on a value it does not belong to.
        let sway = Values::from_sway_config("");
        assert_eq!(v.or(sway).1, v.1);
        assert_eq!(with(&[("shadow_color", 0x445566ff)]).or(v).1[at("shadow_color")], None);
        // Not a place in a theme, not a colour's line, not whole.
        for bad in ["shadow_color base10ff", "shadow_color base08", "shadow_color base0é80", "shadows base01ff"] {
            assert_eq!(Values::from_saved(bad), Values::default(), "{bad}");
        }
    }
}
