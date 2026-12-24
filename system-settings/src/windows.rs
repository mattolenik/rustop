//! The Windows page's settings: what they are in sway's words, the file that keeps them, and
//! the commands that put them into a running sway.
//!
//! The space between windows is not a sway gap. Matt's config draws a border on each tiled
//! window in the colour of the background, hidden at the screen's edges, so two neighbours are
//! two borders apart and the borders can be dragged to resize. The page keeps that: the space is
//! twice `default_border`. Only the space under the bar is a gap (`gaps top`).

/// The settings, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Windows {
    /// Between two tiled windows: each has a border half as wide.
    pub between: u32,
    /// Of the windows' corners (swayfx).
    pub radius: u32,
    /// A space as wide as `between` under the bar.
    pub bar_gap: bool,
}

/// The empty workspace the radius is set from (see `commands`); it is gone again at once.
const RADIUS_WORKSPACE: &str = "__system-settings";

pub const BETWEEN_MAX: u32 = 40;
pub const RADIUS_MAX: u32 = 24;

impl Windows {
    /// Reads the settings out of sway config text: `default_border pixel N`, `gaps top N` and
    /// `corner_radius N`, the last of each, as sway takes them. What the text does not set is 0
    /// or off. Give it the main config followed by the file the page writes.
    pub fn parse(config: &str) -> Windows {
        let last = |words: &[&str]| -> Option<u32> {
            config.lines().filter_map(|line| {
                let mut w = line.split_whitespace();
                words.iter().all(|word| w.next() == Some(*word)).then(|| w.next()?.parse().ok()).flatten()
            }).next_back()
        };
        Windows {
            between: (2 * last(&["default_border", "pixel"]).unwrap_or(0)).min(BETWEEN_MAX),
            radius: last(&["corner_radius"]).unwrap_or(0).min(RADIUS_MAX),
            bar_gap: last(&["gaps", "top"]).unwrap_or(0) > 0,
        }
    }

    /// Each window's border.
    fn border(self) -> u32 {
        self.between / 2
    }

    fn top_gap(self) -> u32 {
        if self.bar_gap { 2 * self.border() } else { 0 }
    }

    /// The file sway includes: the settings as config lines.
    pub fn conf(self) -> String {
        format!(
            "# Written by system-settings (its Windows page), which replaces the whole file.\n\
             # Include it from sway's config, after that config's own lines for these.\n\
             default_border pixel {}\ngaps top {}\ncorner_radius {}\n",
            self.border(),
            self.top_gap(),
            self.radius
        )
    }

    /// The messages that take a running sway from `before` to these settings: only what
    /// changed, so moving one control does not disturb the rest.
    ///
    /// Each is one message. The first three hold one command each: joined, sway would split
    /// them at commas and run the tail on whichever window has the focus.
    ///
    /// The radius is three commands in one message, on purpose. swayfx gives a new
    /// `corner_radius` to the windows that are open only when the command runs with no window in
    /// focus, as on a reload (its source: "TODO: handle setting per container"); with one in
    /// focus only windows opened later get it. So the message steps to an empty workspace,
    /// sets the radius there, and steps back. sway shows nothing in between, since it draws once
    /// per message, but it does announce the workspace and the focus changes to its listeners.
    pub fn commands(self, before: Windows) -> Vec<String> {
        let mut cmds = Vec::new();
        if self.border() != before.border() {
            cmds.push(format!("default_border pixel {}", self.border())); // windows opened from now on
            cmds.push(format!("[tiling] border pixel {}", self.border())); // the tiled ones already open
        }
        if self.top_gap() != before.top_gap() {
            cmds.push(format!("gaps top all set {}", self.top_gap()));
        }
        if self.radius != before.radius {
            cmds.push(format!("workspace {RADIUS_WORKSPACE}; corner_radius {}; workspace back_and_forth", self.radius));
        }
        cmds
    }
}

/// Whether sway's main config includes the page's file, so the settings outlast a reload.
pub fn included(config: &str, file: &std::path::Path) -> bool {
    let Some(name) = file.file_name().and_then(|n| n.to_str()) else { return false };
    let folder = file.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or_default();
    config.lines().map(str::trim).any(|l| l.starts_with("include ") && l.contains(folder) && (l.ends_with(name) || l.ends_with("*.conf") || l.ends_with("/*")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MATTS: &str = "default_border pixel 4\ndefault_floating_border none\nhide_edge_borders both\ngaps inner 0\n# corner_radius 99\ncorner_radius 8\nsmart_corner_radius disable\n";

    #[test]
    fn reads_todays_look_from_the_config() {
        assert_eq!(Windows::parse(MATTS), Windows { between: 8, radius: 8, bar_gap: false });
        assert_eq!(Windows::parse(""), Windows::default());
        // Nothing here is a number of pixels: left at 0, never a panic.
        assert_eq!(Windows::parse("default_border normal\ncorner_radius $r\ngaps top\ndefault_border pixel -3\n"), Windows::default());
        // Out of the page's range: held to it.
        assert_eq!(Windows::parse("default_border pixel 500\ncorner_radius 500"), Windows { between: BETWEEN_MAX, radius: RADIUS_MAX, bar_gap: false });
    }

    #[test]
    fn the_file_wins_over_the_config_and_reads_back() {
        for w in [Windows { between: 12, radius: 0, bar_gap: true }, Windows { between: 0, radius: 24, bar_gap: false }, Windows { between: 8, radius: 8, bar_gap: true }] {
            let read = Windows::parse(&format!("{MATTS}\n{}", w.conf()));
            // With no space between windows there is none under the bar either.
            assert_eq!(read, Windows { bar_gap: w.bar_gap && w.between > 0, ..w });
        }
        assert!(Windows { between: 12, radius: 6, bar_gap: true }.conf().ends_with("default_border pixel 6\ngaps top 12\ncorner_radius 6\n"));
    }

    #[test]
    fn commands_cover_only_what_changed() {
        let was = Windows { between: 8, radius: 8, bar_gap: false };
        assert!(was.commands(was).is_empty());
        // The space between windows: the border of new and of open windows. No commas: sway
        // would run what follows one on the focused window.
        let cmds = Windows { between: 12, ..was }.commands(was);
        assert_eq!(cmds, ["default_border pixel 6", "[tiling] border pixel 6"]);
        assert!(cmds.iter().all(|c| !c.contains([',', ';'])));
        // The space under the bar follows its switch, and the space between windows while it is on.
        assert_eq!(Windows { bar_gap: true, ..was }.commands(was), ["gaps top all set 8"]);
        let on = Windows { bar_gap: true, ..was };
        assert_eq!(Windows { between: 12, ..on }.commands(on), ["default_border pixel 6", "[tiling] border pixel 6", "gaps top all set 12"]);
        assert_eq!(was.commands(on), ["gaps top all set 0"]);
        // The radius: one message, set from an empty workspace so that open windows take it.
        assert_eq!(Windows { radius: 6, ..was }.commands(was), ["workspace __system-settings; corner_radius 6; workspace back_and_forth"]);
    }

    #[test]
    fn sees_whether_the_config_includes_the_file() {
        let file = std::path::Path::new("/home/matt/.config/system-settings/windows.conf");
        assert!(included("gaps inner 0\ninclude ~/.config/system-settings/windows.conf\n", file));
        assert!(included("  include /home/matt/.config/system-settings/*.conf", file));
        assert!(!included("# include ~/.config/system-settings/windows.conf\ninclude /etc/sway/config.d/*\n", file));
        assert!(!included("", file));
    }
}
