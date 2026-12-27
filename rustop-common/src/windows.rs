//! How the windows are set up, as system-settings' Windows page has it: the settings, the file
//! of rustop's own that keeps them, and the commands that put them into a running sway. Nothing
//! is written to sway's config: the page sends a change to sway as it is made, and `themed`
//! sends the saved settings when it starts, which a sway session has it do.
//!
//! The space between windows is sway's inner gap, which Matt's swayfx fork lets the pointer
//! drag to resize. sway puts that gap at the screen's edges too; an outer gap as wide the other
//! way takes it away again there, on every side but, with the space under the bar, the top.
use std::path::{Path, PathBuf};

/// The settings: pixels, but for the delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Windows {
    /// Between two tiled windows.
    pub between: u32,
    /// Around each tiled window.
    pub border: u32,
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
        Windows { between: 0, border: 1, radius: 8, bar_gap: false, drag_delay: DRAG_DELAY_DEFAULT }
    }
}

/// The empty workspace the radius is set from (see `commands`); it is gone again at once.
const RADIUS_WORKSPACE: &str = "__system-settings";

pub const BETWEEN_MAX: u32 = 40;
pub const BORDER_MAX: u32 = 4;
pub const RADIUS_MAX: u32 = 24;
pub const DRAG_DELAY_MIN: u32 = 200;
pub const DRAG_DELAY_MAX: u32 = 800;
/// The fork's own default.
pub const DRAG_DELAY_DEFAULT: u32 = 400;

/// `$XDG_CONFIG_HOME/rustop/windows`: five lines, `between 8`, `border 2`, `radius 8`, `bar_gap on`,
/// `drag_delay 400`.
pub fn file() -> PathBuf {
    crate::config_dir().join("rustop/windows")
}

/// The saved settings; `None` if none were saved (or the file cannot be read): sway's own
/// config then stands, but for the border and the radius (see `start_commands`).
pub fn load(path: &Path) -> Option<Windows> {
    Some(Windows::from_saved(&std::fs::read_to_string(path).ok()?))
}

pub fn save(path: &Path, w: Windows) -> std::io::Result<()> {
    crate::write_atomic(path, w.to_saved())
}

/// What a sway that has just started is sent. With nothing saved that is the default border and
/// radius, whatever its config says; the rest stays as the config has it.
pub fn start_commands(saved: Option<Windows>) -> Vec<String> {
    let default = Windows::default();
    match saved {
        Some(w) => w.commands(None),
        None => default.commands(Some(Windows { border: u32::MAX, radius: u32::MAX, ..default })),
    }
}

impl Windows {
    fn clamped(self) -> Windows {
        Windows { between: self.between.min(BETWEEN_MAX), border: self.border.min(BORDER_MAX), radius: self.radius.min(RADIUS_MAX), drag_delay: self.drag_delay.clamp(DRAG_DELAY_MIN, DRAG_DELAY_MAX), ..self }
    }

    /// Reads the file's lines; one that is missing or not understood leaves its setting at 0 or
    /// off, the delay at its default.
    fn from_saved(text: &str) -> Windows {
        let value = |key: &str| text.lines().filter_map(|l| l.trim().strip_prefix(key)?.split_whitespace().next()).next_back();
        let pixels = |key: &str| value(key).and_then(|v| v.parse().ok()).unwrap_or(0);
        let drag_delay = value("drag_delay ").and_then(|v| v.parse().ok()).unwrap_or(DRAG_DELAY_DEFAULT);
        Windows { between: pixels("between "), border: pixels("border "), radius: pixels("radius "), bar_gap: value("bar_gap ") == Some("on"), drag_delay }.clamped()
    }

    fn to_saved(self) -> String {
        format!("between {}\nborder {}\nradius {}\nbar_gap {}\ndrag_delay {}\n", self.between, self.border, self.radius, if self.bar_gap { "on" } else { "off" }, self.drag_delay)
    }

    /// What sway's config sets, for a start when nothing is saved yet: `gaps inner N`,
    /// `gaps top N` and `tiling_drag_delay N`, the last of each, as sway takes them. What the text
    /// does not set is 0, the delay its default. The border and the radius are not read: `themed`
    /// has sent sway the defaults over them (see `start_commands`).
    /// shortcut: `gaps outer` and `gaps vertical` set the top too and are not read; read them
    /// when a config sets the top that way.
    pub fn from_sway_config(config: &str) -> Windows {
        fn last<T: std::str::FromStr>(config: &str, words: &[&str]) -> Option<T> {
            config.lines().filter_map(|line| {
                let mut w = line.split_whitespace();
                words.iter().all(|word| w.next() == Some(*word)).then(|| w.next()?.parse().ok()).flatten()
            }).next_back()
        }
        let between: u32 = last(config, &["gaps", "inner"]).unwrap_or(0);
        Windows {
            between,
            bar_gap: i64::from(between) + last::<i64>(config, &["gaps", "top"]).unwrap_or(0) > 0,
            drag_delay: last(config, &["tiling_drag_delay"]).unwrap_or(DRAG_DELAY_DEFAULT),
            ..Windows::default()
        }
        .clamped()
    }

    /// sway's outer gap at the top: none, which leaves the inner one there, or what takes it away.
    fn top_gap(self) -> i64 {
        if self.bar_gap { 0 } else { -i64::from(self.between) }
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
        // Each gap twice: for the workspaces opened from now on, and for the ones already open.
        let mut gap = |side: &str, px: i64| cmds.extend([format!("gaps {side} {px}"), format!("gaps {side} all set {px}")]);
        if changed(|w| w.between) {
            // In this order: sway holds an outer gap to the inner one, and `outer` sets the top too.
            gap("inner", self.between.into());
            gap("outer", -i64::from(self.between));
            gap("top", self.top_gap());
        } else if before.is_none_or(|b| b.top_gap() != self.top_gap()) {
            gap("top", self.top_gap());
        }
        if changed(|w| w.border) {
            cmds.push(format!("default_border pixel {}", self.border)); // windows opened from now on
            cmds.push(format!("[tiling] border pixel {}", self.border)); // the tiled ones already open
            // Our own that float: they opened with the default too. Another's may be meant to have none.
            cmds.push(format!("[floating app_id=\"^me.olenik\"] border pixel {}", self.border));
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

    fn w(between: u32, border: u32, radius: u32, bar_gap: bool) -> Windows {
        Windows { between, border, radius, bar_gap, drag_delay: 400 }
    }

    #[test]
    fn reads_todays_look_from_sways_config() {
        // The border and the radius are never the config's: a start sends the defaults over them.
        assert_eq!(Windows::from_sway_config("default_border pixel 4\ncorner_radius 20\ngaps inner 0"), w(0, 1, 8, false));
        assert_eq!(Windows::default(), w(0, 1, 8, false));
        assert_eq!(Windows::from_sway_config(""), Windows::default());
        assert_eq!(Windows::default().drag_delay, 400);
        assert_eq!(Windows::from_sway_config("tiling_drag_delay 300\ntiling_drag_delay 650").drag_delay, 650);
        // sway puts its inner gap at the screen's edges too, so under the bar, unless the gap at
        // the top takes it away again.
        assert_eq!(Windows::from_sway_config("gaps inner 6\ngaps inner 12"), w(12, 1, 8, true));
        assert_eq!(Windows::from_sway_config("gaps inner 12\ngaps top -12"), w(12, 1, 8, false));
        assert_eq!(Windows::from_sway_config("gaps top 3"), w(0, 1, 8, true));
        // Nothing here is a number of pixels: left at 0, never a panic.
        assert_eq!(Windows::from_sway_config("gaps top\ngaps inner lots\ngaps inner -3\n"), Windows::default());
        // Out of the page's range: held to it.
        assert_eq!(Windows::from_sway_config("gaps inner 4000000000\ngaps inner 500"), w(BETWEEN_MAX, 1, 8, true));
    }

    #[test]
    fn saved_settings_read_back() {
        let dir = std::env::temp_dir().join(format!("rustop-windows-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rustop/windows");
        assert_eq!(load(&path), None); // nothing saved: sway's config stands
        for w in [w(12, 0, 0, true), w(0, 4, 24, false), w(8, 2, 8, true)] {
            save(&path, w).unwrap(); // makes the folder
            assert_eq!(load(&path), Some(w));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "between 8\nborder 2\nradius 8\nbar_gap on\ndrag_delay 400\n");
        // Saved before there was a border or a delay: none, and the default. The space was made
        // of borders then; it is as wide now.
        std::fs::write(&path, "between 8\nradius 8\nbar_gap on\n").unwrap();
        assert_eq!(load(&path), Some(w(8, 0, 8, true)));
        // Out of the page's range: held to it.
        for (saved, held) in [("drag_delay 650", 650), ("drag_delay 5000", DRAG_DELAY_MAX), ("drag_delay 10", DRAG_DELAY_MIN), ("drag_delay soon", DRAG_DELAY_DEFAULT)] {
            std::fs::write(&path, saved).unwrap();
            assert_eq!(load(&path).unwrap().drag_delay, held, "{saved}");
        }
        // A damaged file gives what it still says, in range, and never a panic.
        std::fs::write(&path, "radius 900\nbetween lots\nborder 77\nbar_gap maybe\nnoise\n").unwrap();
        assert_eq!(load(&path), Some(w(0, 4, RADIUS_MAX, false)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_cover_only_what_changed() {
        let was = w(8, 0, 8, false);
        assert!(was.commands(Some(was)).is_empty());
        // The space between windows: sway's inner gap, taken away again at the screen's edges,
        // for the workspaces opened from now on and for the ones open. The inner gap goes first:
        // sway holds an outer gap to it. No commas: sway would run what follows one on the
        // focused window.
        let cmds = Windows { between: 12, ..was }.commands(Some(was));
        assert_eq!(cmds, ["gaps inner 12", "gaps inner all set 12", "gaps outer -12", "gaps outer all set -12", "gaps top -12", "gaps top all set -12"]);
        assert!(cmds.iter().all(|c| !c.contains([',', ';'])));
        assert_eq!(Windows { between: 0, ..was }.commands(Some(was))[2..], ["gaps outer 0", "gaps outer all set 0", "gaps top 0", "gaps top all set 0"]);
        // The space under the bar is the inner gap left in place at the top.
        let on = Windows { bar_gap: true, ..was };
        assert_eq!(on.commands(Some(was)), ["gaps top 0", "gaps top all set 0"]);
        assert_eq!(Windows { between: 12, ..on }.commands(Some(on))[2..], ["gaps outer -12", "gaps outer all set -12", "gaps top 0", "gaps top all set 0"]);
        assert_eq!(was.commands(Some(on)), ["gaps top -8", "gaps top all set -8"]);
        // The border: of new and of open windows.
        assert_eq!(Windows { border: 3, ..was }.commands(Some(was)), ["default_border pixel 3", "[tiling] border pixel 3", "[floating app_id=\"^me.olenik\"] border pixel 3"]);
        // The rest before a dragged window moves in: one command, which only the swayfx fork knows.
        assert_eq!(Windows { drag_delay: 600, ..was }.commands(Some(was)), ["tiling_drag_delay 600"]);
        // The radius: one message, set from an empty workspace so that open windows take it.
        assert_eq!(Windows { radius: 6, ..was }.commands(Some(was)), ["workspace __system-settings; corner_radius 6; workspace back_and_forth"]);
    }

    #[test]
    fn a_start_with_nothing_saved_sends_the_default_border_and_radius() {
        // The gaps and the delay stay as sway's config has them.
        assert_eq!(
            start_commands(None),
            ["default_border pixel 1", "[tiling] border pixel 1", "[floating app_id=\"^me.olenik\"] border pixel 1", "workspace __system-settings; corner_radius 8; workspace back_and_forth"]
        );
        assert_eq!(start_commands(Some(w(8, 0, 0, true))), w(8, 0, 0, true).commands(None));
    }

    #[test]
    fn a_start_sends_everything() {
        // themed does not know what sway has: every setting goes, the radius last.
        let cmds = w(8, 2, 8, true).commands(None);
        assert_eq!(
            cmds,
            ["gaps inner 8", "gaps inner all set 8", "gaps outer -8", "gaps outer all set -8", "gaps top 0", "gaps top all set 0", "default_border pixel 2", "[tiling] border pixel 2", "[floating app_id=\"^me.olenik\"] border pixel 2", "tiling_drag_delay 400", "workspace __system-settings; corner_radius 8; workspace back_and_forth"]
        );
    }
}
