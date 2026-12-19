//! The one thread that runs `rfkill`, `systemctl` and `bluetoothctl`, so the UI never waits.

use crate::bt::{self, Bluez, Snapshot};
use eframe::egui;
use std::path::Path;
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
                Some(Req::Set(on)) => run(&["rfkill", if on { "unblock" } else { "block" }, "bluetooth"], TIMEOUT).err(),
                Some(Req::PowerOn) => run(&["bluetoothctl", "power", "on"], TIMEOUT).err(),
                Some(Req::Refresh) | None => None,
            };
            let replies = failed.map(Reply::Failed).into_iter().chain([Reply::Snapshot(snapshot())]);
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

/// Of a burst of requests, only one is worth running: the last action, else a refresh.
fn coalesce(reqs: Vec<Req>) -> Option<Req> {
    let last = reqs.last().copied();
    reqs.into_iter().rfind(|r| *r != Req::Refresh).or(last)
}

/// Runs `argv` with C-locale messages, killing it after `timeout` (bluetoothctl hangs
/// when bluetoothd is down). Ok(stdout) on exit 0, else Err naming the command.
fn run(argv: &[&str], timeout: Duration) -> Result<String, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let cmd = argv.join(" ");
    let mut child = Command::new(argv[0])
        .args(&argv[1..])
        .env("LC_MESSAGES", "C")
        .env("LANGUAGE", "C")
        .env_remove("LC_ALL")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: {e}"))?;
    // shortcut: output is read after exit, so a command printing more than a pipe buffer
    // (64 KiB) would block until the timeout; these print ~2 KiB at most.
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| format!("{cmd}: {e}"))? {
            Some(st) => break st,
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{cmd}: timed out"));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    child.stdout.take().map(|mut s| s.read_to_string(&mut out));
    child.stderr.take().map(|mut s| s.read_to_string(&mut err));
    if status.success() {
        Ok(out)
    } else if err.trim().is_empty() {
        Err(format!("{cmd}: {status}"))
    } else {
        Err(format!("{cmd}: {}", err.trim()))
    }
}

/// `bluetoothctl show`'s result as BlueZ's state, bluetoothd being active.
fn bluez_from_show(res: Result<String, String>) -> Bluez {
    match res {
        Ok(out) => bt::parse_show(&out).map_or(Bluez::NoController, Bluez::Adapter),
        Err(e) if e.contains("No default controller") => Bluez::NoController,
        Err(_) => Bluez::NotResponding,
    }
}

fn snapshot() -> Snapshot {
    let rfkill = bt::read_rfkill(Path::new("/sys/class/rfkill"));
    let bluez = if run(&["systemctl", "is-active", "--quiet", "bluetooth"], TIMEOUT).is_err() {
        Bluez::NotRunning
    } else {
        bluez_from_show(run(&["bluetoothctl", "show"], TIMEOUT))
    };
    Snapshot { rfkill, bluez }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use Req::*;

    #[test]
    fn run_ok() {
        assert_eq!(run(&["echo", "hi"], Duration::from_secs(1)).unwrap(), "hi\n");
    }

    #[test]
    fn run_fails_with_stderr() {
        let e = run(&["sh", "-c", "echo boom >&2; exit 3"], Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("boom"), "{e}");
    }

    #[test]
    fn run_fails_with_exit_code_when_silent() {
        let e = run(&["sh", "-c", "exit 3"], Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("exit") && e.contains('3'), "{e}");
    }

    #[test]
    fn run_times_out() {
        let t = Instant::now();
        let e = run(&["sleep", "10"], Duration::from_millis(200)).unwrap_err();
        assert!(e.contains("timed out"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn run_missing_binary() {
        assert!(run(&["no-such-binary-xyz"], Duration::from_secs(1)).is_err());
    }

    #[test]
    fn run_uses_c_messages() {
        let out = run(&["sh", "-c", "echo $LC_MESSAGES"], Duration::from_secs(1)).unwrap();
        assert_eq!(out, "C\n");
    }

    #[test]
    fn run_drops_lc_all() {
        // LC_ALL would override LC_MESSAGES=C; the test process may well have it set.
        let out = run(&["sh", "-c", "echo \"[$LC_ALL]\""], Duration::from_secs(1)).unwrap();
        assert_eq!(out, "[]\n");
    }

    #[test]
    fn show_failure_is_not_responding_unless_no_controller() {
        let on = include_str!("testdata/show_on.txt").to_owned();
        assert!(matches!(bluez_from_show(Ok(on)), Bluez::Adapter(_)));
        assert_eq!(bluez_from_show(Ok(String::new())), Bluez::NoController);
        assert_eq!(bluez_from_show(Ok("No default controller available\n".into())), Bluez::NoController);
        assert_eq!(bluez_from_show(Err("bluetoothctl show: No default controller available".into())), Bluez::NoController);
        assert_eq!(bluez_from_show(Err("bluetoothctl show: timed out".into())), Bluez::NotResponding);
        assert_eq!(bluez_from_show(Err("bluetoothctl show: exit status: 1".into())), Bluez::NotResponding);
    }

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
        let s = snapshot();
        let rf = run(&["rfkill", "list", "bluetooth"], TIMEOUT).unwrap();
        let soft = rf.contains("Soft blocked: yes");
        assert_eq!(s.rfkill.map(|r| r.soft), Some(soft), "{rf}");
        if !soft {
            let show = run(&["bluetoothctl", "show"], TIMEOUT).unwrap();
            let powered = show.contains("Powered: yes");
            match s.bluez {
                Bluez::Adapter(a) => assert_eq!(a.powered, powered),
                other => panic!("expected an adapter, got {other:?}"),
            }
        }
    }
}
