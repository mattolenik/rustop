//! How the windows are set up, as system-settings' Windows page has it: the settings, the file
//! of rustop's own that keeps them, and the commands that put them into a running sway. Nothing
//! is written to sway's config: the page sends a change to sway as it is made, and `themed`
//! sends the saved settings when it starts, which a sway session has it do.
//!
//! The space between windows is not a sway gap. Matt's sway draws a border on each tiled window
//! in the colour of the background, hidden at the screen's edges: an invisible frame that is
//! easy to grab and drag to resize. Two neighbours are two borders apart, so the space is twice
//! the border. Only the space under the bar is a gap (`gaps top`).
use std::path::{Path, PathBuf};

/// The settings: pixels, but for the delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Windows {
    /// Between two tiled windows: each has an invisible border half as wide.
    pub between: u32,
    /// Of the windows' corners (swayfx).
    pub radius: u32,
    /// A space as wide as `between` under the bar.
    pub bar_gap: bool,
    /// How long, in ms, the pointer rests on a target before a dragged window moves in there
    /// (`tiling_drag_delay`, which only Matt's swayfx fork has: another sway refuses it, unseen).
    pub drag_delay: u32,
}

impl Default for Windows {
    fn default() -> Windows {
        Windows { between: 0, radius: 0, bar_gap: false, drag_delay: DRAG_DELAY_DEFAULT }
    }
}

/// The empty workspace the radius is set from (see `commands`); it is gone again at once.
const RADIUS_WORKSPACE: &str = "__system-settings";

pub const BETWEEN_MAX: u32 = 40;
pub const RADIUS_MAX: u32 = 24;
pub const DRAG_DELAY_MIN: u32 = 200;
pub const DRAG_DELAY_MAX: u32 = 800;
/// The fork's own default.
pub const DRAG_DELAY_DEFAULT: u32 = 400;

/// `$XDG_CONFIG_HOME/rustop/windows`: four lines, `between 8`, `radius 8`, `bar_gap on`, `drag_delay 400`.
pub fn file() -> PathBuf {
    crate::config_dir().join("rustop/windows")
}

/// The saved settings; `None` if none were saved (or the file cannot be read): sway's own
/// config then stands.
pub fn load(path: &Path) -> Option<Windows> {
    Some(Windows::from_saved(&std::fs::read_to_string(path).ok()?))
}

pub fn save(path: &Path, w: Windows) -> std::io::Result<()> {
    crate::write_atomic(path, w.to_saved())
}

impl Windows {
    fn clamped(self) -> Windows {
        Windows { between: self.between.min(BETWEEN_MAX), radius: self.radius.min(RADIUS_MAX), drag_delay: self.drag_delay.clamp(DRAG_DELAY_MIN, DRAG_DELAY_MAX), ..self }
    }

    /// Reads the file's lines; one that is missing or not understood leaves its setting at 0 or
    /// off, the delay at its default.
    fn from_saved(text: &str) -> Windows {
        let value = |key: &str| text.lines().filter_map(|l| l.trim().strip_prefix(key)?.split_whitespace().next()).next_back();
        let pixels = |key: &str| value(key).and_then(|v| v.parse().ok()).unwrap_or(0);
        let drag_delay = value("drag_delay ").and_then(|v| v.parse().ok()).unwrap_or(DRAG_DELAY_DEFAULT);
        Windows { between: pixels("between "), radius: pixels("radius "), bar_gap: value("bar_gap ") == Some("on"), drag_delay }.clamped()
    }

    fn to_saved(self) -> String {
        format!("between {}\nradius {}\nbar_gap {}\ndrag_delay {}\n", self.between, self.radius, if self.bar_gap { "on" } else { "off" }, self.drag_delay)
    }

    /// What sway's config sets, for a start when nothing is saved yet: `default_border pixel N`,
    /// `gaps top N`, `corner_radius N` and `tiling_drag_delay N`, the last of each, as sway takes
    /// them. What the text does not set is 0 or off, the delay its default.
    pub fn from_sway_config(config: &str) -> Windows {
        let last = |words: &[&str]| -> Option<u32> {
            config.lines().filter_map(|line| {
                let mut w = line.split_whitespace();
                words.iter().all(|word| w.next() == Some(*word)).then(|| w.next()?.parse().ok()).flatten()
            }).next_back()
        };
        Windows {
            between: 2 * last(&["default_border", "pixel"]).unwrap_or(0).min(BETWEEN_MAX),
            radius: last(&["corner_radius"]).unwrap_or(0),
            bar_gap: last(&["gaps", "top"]).unwrap_or(0) > 0,
            drag_delay: last(&["tiling_drag_delay"]).unwrap_or(DRAG_DELAY_DEFAULT),
        }
        .clamped()
    }

    /// Each window's border.
    fn border(self) -> u32 {
        self.between / 2
    }

    fn top_gap(self) -> u32 {
        if self.bar_gap { 2 * self.border() } else { 0 }
    }

    /// The messages that take a running sway from `before` to these settings: only what
    /// changed, so moving one control does not disturb the rest. With `None`, where sway's state
    /// is not known (a start), all of them.
    ///
    /// Each is one message. All but the radius's hold one command each: joined, sway would split
    /// them at commas and run the tail on whichever window has the focus.
    ///
    /// The radius is three commands in one message, on purpose. swayfx gives a new
    /// `corner_radius` to the windows that are open only when the command runs with no window in
    /// focus, as on a reload (its source: "TODO: handle setting per container"); with one in
    /// focus only windows opened later get it. So the message steps to an empty workspace,
    /// sets the radius there, and steps back. sway shows nothing in between, since it draws once
    /// per message, but it does announce the workspace and the focus changes to its listeners.
    pub fn commands(self, before: Option<Windows>) -> Vec<String> {
        let changed = |of: fn(Windows) -> u32| before.is_none_or(|b| of(b) != of(self));
        let mut cmds = Vec::new();
        if changed(Windows::border) {
            cmds.push(format!("default_border pixel {}", self.border())); // windows opened from now on
            cmds.push(format!("[tiling] border pixel {}", self.border())); // the tiled ones already open
        }
        if changed(Windows::top_gap) {
            cmds.push(format!("gaps top all set {}", self.top_gap()));
        }
        if changed(|w| w.drag_delay) {
            cmds.push(format!("tiling_drag_delay {}", self.drag_delay));
        }
        if changed(|w| w.radius) {
            cmds.push(format!("workspace {RADIUS_WORKSPACE}; corner_radius {}; workspace back_and_forth", self.radius));
        }
        cmds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MATTS: &str = "default_border pixel 4\ndefault_floating_border none\nhide_edge_borders both\ngaps inner 0\n# corner_radius 99\ncorner_radius 8\nsmart_corner_radius disable\n";

    #[test]
    fn reads_todays_look_from_sways_config() {
        assert_eq!(Windows::from_sway_config(MATTS), Windows { between: 8, radius: 8, bar_gap: false, drag_delay: 400 });
        assert_eq!(Windows::from_sway_config(""), Windows::default());
        assert_eq!(Windows::default().drag_delay, 400);
        assert_eq!(Windows::from_sway_config("tiling_drag_delay 300\ntiling_drag_delay 650").drag_delay, 650);
        // Nothing here is a number of pixels: left at 0, never a panic.
        assert_eq!(Windows::from_sway_config("default_border normal\ncorner_radius $r\ngaps top\ndefault_border pixel -3\n"), Windows::default());
        // Out of the page's range: held to it.
        assert_eq!(Windows::from_sway_config("default_border pixel 4000000000\ncorner_radius 500\ngaps top 3"), Windows { between: BETWEEN_MAX, radius: RADIUS_MAX, bar_gap: true, drag_delay: 400 });
    }

    #[test]
    fn saved_settings_read_back() {
        let dir = std::env::temp_dir().join(format!("rustop-windows-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rustop/windows");
        assert_eq!(load(&path), None); // nothing saved: sway's config stands
        for w in [Windows { between: 12, radius: 0, bar_gap: true, drag_delay: 400 }, Windows { between: 0, radius: 24, bar_gap: false, drag_delay: 400 }, Windows { between: 8, radius: 8, bar_gap: true, drag_delay: 400 }] {
            save(&path, w).unwrap(); // makes the folder
            assert_eq!(load(&path), Some(w));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "between 8\nradius 8\nbar_gap on\ndrag_delay 400\n");
        // Saved before there was a delay: the default. Out of the page's range: held to it.
        std::fs::write(&path, "between 8\nradius 8\nbar_gap on\n").unwrap();
        assert_eq!(load(&path).unwrap().drag_delay, DRAG_DELAY_DEFAULT);
        for (saved, held) in [("drag_delay 650", 650), ("drag_delay 5000", DRAG_DELAY_MAX), ("drag_delay 10", DRAG_DELAY_MIN), ("drag_delay soon", DRAG_DELAY_DEFAULT)] {
            std::fs::write(&path, saved).unwrap();
            assert_eq!(load(&path).unwrap().drag_delay, held, "{saved}");
        }
        // A damaged file gives what it still says, in range, and never a panic.
        std::fs::write(&path, "radius 900\nbetween lots\nbar_gap maybe\nnoise\n").unwrap();
        assert_eq!(load(&path), Some(Windows { between: 0, radius: RADIUS_MAX, bar_gap: false, drag_delay: 400 }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_cover_only_what_changed() {
        let was = Windows { between: 8, radius: 8, bar_gap: false, drag_delay: 400 };
        assert!(was.commands(Some(was)).is_empty());
        // The space between windows: the border of new and of open windows. No commas: sway
        // would run what follows one on the focused window.
        let cmds = Windows { between: 12, ..was }.commands(Some(was));
        assert_eq!(cmds, ["default_border pixel 6", "[tiling] border pixel 6"]);
        assert!(cmds.iter().all(|c| !c.contains([',', ';'])));
        // The space under the bar follows its switch, and the space between windows while it is on.
        assert_eq!(Windows { bar_gap: true, ..was }.commands(Some(was)), ["gaps top all set 8"]);
        let on = Windows { bar_gap: true, ..was };
        assert_eq!(Windows { between: 12, ..on }.commands(Some(on)), ["default_border pixel 6", "[tiling] border pixel 6", "gaps top all set 12"]);
        assert_eq!(was.commands(Some(on)), ["gaps top all set 0"]);
        // The rest before a dragged window moves in: one command, which only the swayfx fork knows.
        assert_eq!(Windows { drag_delay: 600, ..was }.commands(Some(was)), ["tiling_drag_delay 600"]);
        // The radius: one message, set from an empty workspace so that open windows take it.
        assert_eq!(Windows { radius: 6, ..was }.commands(Some(was)), ["workspace __system-settings; corner_radius 6; workspace back_and_forth"]);
    }

    #[test]
    fn a_start_sends_everything() {
        // themed does not know what sway has: every setting goes, the radius last.
        let cmds = Windows { between: 8, radius: 8, bar_gap: true, drag_delay: 400 }.commands(None);
        assert_eq!(cmds, ["default_border pixel 4", "[tiling] border pixel 4", "gaps top all set 8", "tiling_drag_delay 400", "workspace __system-settings; corner_radius 8; workspace back_and_forth"]);
    }
}
