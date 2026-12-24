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

    /// The commands that put the settings into a running sway, one to a message: sent together,
    /// sway would split them at commas and run the tail on whichever window has the focus.
    pub fn commands(self) -> Vec<String> {
        vec![
            format!("default_border pixel {}", self.border()), // windows opened from now on
            format!("[tiling] border pixel {}", self.border()), // the tiled ones already open
            format!("gaps top all set {}", self.top_gap()),
            format!("corner_radius {}", self.radius),
        ]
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
    fn commands_go_one_to_a_message() {
        let cmds = Windows { between: 12, radius: 6, bar_gap: true }.commands();
        assert_eq!(cmds, ["default_border pixel 6", "[tiling] border pixel 6", "gaps top all set 12", "corner_radius 6"]);
        assert!(cmds.iter().all(|c| !c.contains([',', ';'])));
        assert!(Windows { between: 12, radius: 6, bar_gap: false }.commands().contains(&"gaps top all set 0".to_string()));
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
