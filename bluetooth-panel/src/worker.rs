//! The one thread that runs `rfkill`, `systemctl` and `bluetoothctl`, so the UI never waits.

use crate::bt::{self, Snapshot};
use eframe::egui;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Req {
    Refresh,
    /// Unblock (true) or block (false) Bluetooth.
    Set(bool),
    PowerOn,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Snapshot(Snapshot),
    /// A command that failed: its argv and stderr, or that it timed out.
    Failed(String),
}

pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = std::sync::mpsc::channel::<Req>();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            let mut reqs = vec![first];
            reqs.extend(req_rx.try_iter());
            let failed = match coalesce(reqs) {
                Some(Req::Set(on)) => run(&["rfkill", if on { "unblock" } else { "block" }, "bluetooth"]).err(),
                Some(Req::PowerOn) => run(&["bluetoothctl", "power", "on"]).err(),
                Some(Req::Refresh) | None => None,
            };
            let replies = failed.map(Reply::Failed).into_iter().chain([Reply::Snapshot(rustop_common::bt::snapshot(bt::parse_show))]);
            for r in replies {
                if reply_tx.send(r).is_err() {
                    return;
                }
            }
            ctx.request_repaint();
        }
    });
    (req_tx, reply_rx)
}

/// Runs a command; its error names the command, since the panel shows it.
fn run(argv: &[&str]) -> Result<String, String> {
    rustop_common::run(argv, TIMEOUT).map_err(|e| format!("{}: {e}", argv.join(" ")))
}

/// Of a burst of requests, only one is worth running: the last action, else a refresh.
fn coalesce(reqs: Vec<Req>) -> Option<Req> {
    let last = reqs.last().copied();
    reqs.into_iter().rfind(|r| *r != Req::Refresh).or(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bt::Bluez;
    use Req::*;

    #[test]
    fn coalesce_keeps_last_action() {
        assert_eq!(coalesce(vec![Set(true), Refresh, Set(false)]), Some(Set(false)));
        assert_eq!(coalesce(vec![Refresh, Refresh]), Some(Refresh));
        assert_eq!(coalesce(vec![PowerOn, Refresh]), Some(PowerOn));
        assert_eq!(coalesce(vec![]), None);
    }

    /// Run by hand: compares the snapshot with the tools on this machine.
    #[test]
    #[ignore]
    fn live_snapshot_matches_tools() {
        let s = rustop_common::bt::snapshot(bt::parse_show);
        let rf = run(&["rfkill", "list", "bluetooth"]).unwrap();
        let soft = rf.contains("Soft blocked: yes");
        assert_eq!(s.rfkill.map(|r| r.soft), Some(soft), "{rf}");
        if !soft {
            let show = run(&["bluetoothctl", "show"]).unwrap();
            let powered = show.contains("Powered: yes");
            match s.bluez {
                Bluez::Adapter(a) => assert_eq!(a.powered, powered),
                other => panic!("expected an adapter, got {other:?}"),
            }
        }
    }
}
