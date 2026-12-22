//! External-monitor brightness over DDC/CI (`ddcutil`, VCP feature 0x10).
//! One thread owns the I²C bus so wheel bursts never race each other.
use crate::model::Update;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// `(current, max)` from `ddcutil getvcp 10 --brief`, e.g. "VCP 10 C 100 100".
pub fn parse_vcp(s: &str) -> Option<(u32, u32)> {
    let mut w = s.split_whitespace();
    if (w.next(), w.next(), w.next()) != (Some("VCP"), Some("10"), Some("C")) {
        return None;
    }
    let cur = w.next()?.parse().ok()?;
    let max: u32 = w.next()?.parse().ok()?;
    (max > 0).then_some((cur, max))
}

/// Raw value after moving `cur` by `delta_pct` percent of `max`, clamped to 0..=max.
pub fn step(cur: u32, max: u32, delta_pct: i32) -> u32 {
    (cur as i64 + delta_pct as i64 * max as i64 / 100).clamp(0, max as i64) as u32
}

pub fn percent(cur: u32, max: u32) -> u32 {
    cur * 100 / max
}

fn ddcutil(args: &[&str]) -> Option<String> {
    let out = Command::new("ddcutil").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read() -> Option<(u32, u32)> {
    parse_vcp(&ddcutil(&["getvcp", "10", "--brief"])?)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Msg {
    /// Brightness step in percent, positive = brighter.
    Step(i32),
    /// The brightness-panel popup opened or closed; it writes DDC too.
    Panel(bool),
}

/// One batch of messages: the summed step, and whether to read the monitor again first.
/// A step taken while the panel is open, or the panel closing, must not use the cached value.
pub fn plan(msgs: &[Msg], panel: &mut bool) -> (i32, bool) {
    let (mut delta, mut reread) = (0, false);
    for m in msgs {
        match *m {
            Msg::Step(d) => {
                delta += d;
                reread |= *panel;
            }
            Msg::Panel(open) => {
                reread |= *panel && !open;
                *panel = open;
            }
        }
    }
    (delta, reread)
}

/// Returns the sender for brightness steps and panel open/close notices.
// shortcut: reads at start, after each write and around the panel, so changes made with the monitor's own buttons show only after the next scroll; poll if that matters.
pub fn spawn_worker(tx: Sender<Update>) -> mpsc::Sender<Msg> {
    let (steps, rx) = mpsc::channel::<Msg>();
    std::thread::spawn(move || {
        let mut state = read();
        if tx.send(Update::Brightness(state.map(|(c, m)| percent(c, m)))).is_err() {
            return;
        }
        let mut panel = false;
        while let Ok(first) = rx.recv() {
            let batch: Vec<Msg> = std::iter::once(first).chain(rx.try_iter()).collect(); // coalesce a wheel burst
            let (delta, reread) = plan(&batch, &mut panel);
            if reread {
                state = read();
                if tx.send(Update::Brightness(state.map(|(c, m)| percent(c, m)))).is_err() {
                    return;
                }
            }
            if delta == 0 {
                continue;
            }
            let Some((cur, max)) = state.or_else(read) else { continue };
            let target = step(cur, max, delta);
            if target == cur {
                state = Some((cur, max));
                continue;
            }
            // Show it now; the DDC write takes a while.
            let _ = tx.send(Update::Brightness(Some(percent(target, max))));
            state = match ddcutil(&["setvcp", "10", &target.to_string()]) {
                Some(_) => Some((target, max)),
                None => read(),
            };
            if tx.send(Update::Brightness(state.map(|(c, m)| percent(c, m)))).is_err() {
                return;
            }
        }
    });
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_brief_output() {
        assert_eq!(parse_vcp("VCP 10 C 100 100\n"), Some((100, 100)));
        assert_eq!(parse_vcp("VCP 10 C 37 80"), Some((37, 80)));
        assert_eq!(parse_vcp(""), None);
        assert_eq!(parse_vcp("VCP 10 ERR"), None);
        assert_eq!(parse_vcp("VCP 10 C 5 0"), None);
    }

    #[test]
    fn plan_rereads_around_the_panel() {
        use Msg::*;
        let mut open = false;
        assert_eq!(plan(&[Step(5), Step(5)], &mut open), (10, false)); // plain wheel burst
        assert_eq!(plan(&[Panel(true)], &mut open), (0, false));
        assert!(open);
        assert_eq!(plan(&[Step(5)], &mut open), (5, true)); // panel open: never step from a stale value
        assert_eq!(plan(&[Panel(false)], &mut open), (0, true)); // panel closed: show what it left
        assert!(!open);
        assert_eq!(plan(&[Step(-5)], &mut open), (-5, false));
    }

    #[test]
    fn step_clamps_and_scales() {
        assert_eq!(step(50, 100, 5), 55);
        assert_eq!(step(98, 100, 5), 100);
        assert_eq!(step(3, 100, -5), 0);
        assert_eq!(step(40, 80, 10), 48);
        assert_eq!(percent(40, 80), 50);
    }
}
