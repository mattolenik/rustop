//! Whether a floating popup should close when it loses focus ([`Focus`]). Only when sway moves
//! focus on click alone: with focus-follows-mouse, merely moving the pointer onto
//! another window takes focus, so closing then would close on mouse-out.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Starts reading sway's config off the UI thread; the flag turns true once it
/// says focus moves only on click.
fn click_to_focus() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let f = Arc::clone(&flag);
    std::thread::spawn(move || {
        if let Ok(out) = std::process::Command::new("swaymsg")
            .args(["-r", "-t", "get_config"])
            .output()
        {
            f.store(
                follows_click(&String::from_utf8_lossy(&out.stdout)),
                Ordering::Relaxed,
            );
        }
    });
    flag
}

/// True if the last `focus_follows_mouse` line in sway's config (plain, or JSON with
/// escaped newlines) is `no`; sway's default is `yes`.
// shortcut: reads the config only, so a runtime `swaymsg focus_follows_mouse …` is missed
// until the popup is reopened after a reload; query a live setting if sway ever exposes one.
fn follows_click(config: &str) -> bool {
    config
        .split("\\n")
        .flat_map(str::lines)
        .map(str::trim)
        .filter_map(|l| l.strip_prefix("focus_follows_mouse "))
        .filter_map(|rest| rest.split_whitespace().next())
        .last()
        == Some("no")
}

/// How long focus must stay lost before a popup closes: rides out blips such as sway
/// re-sending keyboard focus when a window changes state or an input device appears.
const BLUR_GRACE: Duration = Duration::from_millis(150);

/// Close now: focus moves only on click, the window is still a floating popup (not
/// detached), and it has been without focus for `unfocused_for` (None while focused).
fn closes_on_blur(
    click_to_focus: bool,
    detached: bool,
    unfocused_for: Option<Duration>,
) -> bool {
    click_to_focus && !detached && unfocused_for.is_some_and(|d| d >= BLUR_GRACE)
}

/// When focus was lost, carried across frames: set on a loss after having had focus,
/// cleared when focus returns.
fn blur_since(
    prev: Option<Instant>,
    was_focused: bool,
    focused: bool,
    now: Instant,
) -> Option<Instant> {
    match (focused, prev) {
        (true, _) => None,
        (false, Some(t)) => Some(t),
        (false, None) => was_focused.then_some(now),
    }
}

/// A popup's keyboard focus across frames: closes the window once focus has been gone for
/// [`BLUR_GRACE`], if sway focuses on click.
pub struct Focus {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
}

impl Default for Focus {
    fn default() -> Self {
        Self::new()
    }
}

impl Focus {
    /// Starts reading sway's config (see [`click_to_focus`]).
    pub fn new() -> Self {
        Focus { focused: false, click_to_focus: click_to_focus(), blurred: None }
    }

    /// Whether the window had focus at the last [`Focus::tick`].
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Call once a frame. `keep` is true while the window must stay open without focus: it
    /// is detached, or holds something that closing would lose. True on the frame focus
    /// comes back, the moment to refresh what the window shows.
    pub fn tick(&mut self, ctx: &egui::Context, keep: bool) -> bool {
        let focused = ctx.input(|i| i.focused);
        self.blurred = blur_since(self.blurred, self.focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            if closes_on_blur(click_to_focus, keep, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !keep {
                ctx.request_repaint_after(BLUR_GRACE.saturating_sub(gone));
            }
        }
        let regained = focused && !self.focused;
        self.focused = focused;
        regained
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_click_reads_the_last_setting() {
        assert!(!follows_click(""), "sway's default is yes");
        assert!(follows_click("focus_follows_mouse no"));
        assert!(!follows_click("focus_follows_mouse yes"));
        assert!(!follows_click("focus_follows_mouse always"));
        assert!(!follows_click("# focus_follows_mouse no"));
        assert!(!follows_click(
            "focus_follows_mouse no\nfocus_follows_mouse yes"
        ));
        assert!(follows_click(
            r#"{"config": "set $mod Mod4\n  focus_follows_mouse no\nbar {}"}"#
        ));
    }

    #[test]
    fn closes_after_the_grace_on_a_floating_popup_with_click_to_focus() {
        let long = Some(BLUR_GRACE);
        assert!(closes_on_blur(true, false, long));
        assert!(!closes_on_blur(true, false, Some(BLUR_GRACE / 2)), "a blip");
        assert!(!closes_on_blur(true, false, None), "focused");
        assert!(
            !closes_on_blur(false, false, long),
            "focus follows the pointer"
        );
        assert!(!closes_on_blur(true, true, long), "detached");
    }

    #[test]
    fn blur_since_tracks_one_loss() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(50);
        assert_eq!(
            blur_since(None, false, false, t0),
            None,
            "never had focus yet"
        );
        assert_eq!(blur_since(None, true, false, t0), Some(t0));
        assert_eq!(
            blur_since(Some(t0), false, false, t1),
            Some(t0),
            "keeps the first loss"
        );
        assert_eq!(
            blur_since(Some(t0), false, true, t1),
            None,
            "focus came back"
        );
    }
}
