//! Everything that talks to the BlueFerry daemon, off the UI thread: one thread calls
//! its session D-Bus API through `busctl`, another turns its change signals
//! (`gdbus monitor`) into refreshes.

use crate::wire::{self, Status, Thread};
use eframe::egui;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};

const DEST: &str = "io.weirdware.BlueFerry";
const PATH: &str = "/io/weirdware/BlueFerry";
const MESSAGES: &str = "io.weirdware.BlueFerry.Messages1";

// BlueFerry's own client timeouts, in seconds (protocol.py).
const STATUS_TIMEOUT: u32 = 10;
const SNAPSHOT_TIMEOUT: u32 = 20;
const SEND_TIMEOUT: u32 = 240;

#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Refresh,
    /// Mark a conversation read, here and on the iPhone.
    MarkRead(String),
    Send { key: String, body: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Err: the daemon can't be reached.
    Snapshot(Result<Snapshot, String>),
    Sent(Result<(), String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub status: Status,
    /// Err while the daemon can't list them (history locked, for one).
    pub threads: Result<Vec<Thread>, String>,
}

pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = std::sync::mpsc::channel::<Req>();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    monitor(req_tx.clone());
    std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            // Every action runs, in order; a burst of refreshes becomes the one at the end.
            let reqs: Vec<Req> = std::iter::once(first).chain(req_rx.try_iter()).collect();
            let mut replies = Vec::new();
            for req in reqs {
                match req {
                    Req::Refresh => {}
                    // A failure leaves the conversation unread, which the list then shows.
                    Req::MarkRead(key) => drop(call(SNAPSHOT_TIMEOUT, "MarkThreadRead", &["s", &key])),
                    Req::Send { key, body } => {
                        replies.push(Reply::Sent(send(&key, &body)));
                    }
                }
            }
            replies.push(Reply::Snapshot(snapshot()));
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

/// One `Messages1` call; Ok(busctl's JSON reply), Err(a line to show).
fn call(timeout: u32, method: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("busctl")
        // `--` keeps a message that starts with a dash from being read as an option.
        .args(["--user", "--json=short", &format!("--timeout={timeout}"), "call", "--", DEST, PATH, MESSAGES, method])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("busctl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(wire::call_error(&String::from_utf8_lossy(&out.stderr)))
    }
}

fn send(key: &str, body: &str) -> Result<(), String> {
    // One-to-one replies only (see wire::Thread::can_reply): no group confirmation, no token.
    call(SEND_TIMEOUT, "SendToThreadChecked", &["ssbs", key, body, "false", ""]).map(drop).map_err(|e| {
        if e.contains("timed out") {
            "No answer from BlueFerry: check Messages on the iPhone before sending again".into()
        } else {
            e
        }
    })
}

fn snapshot() -> Result<Snapshot, String> {
    let status = wire::parse_status(&wire::reply_string(&call(STATUS_TIMEOUT, "GetStatus", &[])?)?)?;
    // shortcut: the newest 50 conversations with the message tails the daemon sends;
    // page or search (Messages1.Search) if older ones are wanted.
    let threads = call(SNAPSHOT_TIMEOUT, "ListThreads", &["u", "50"])
        .and_then(|out| wire::parse_threads(&wire::reply_string(&out)?));
    Ok(Snapshot { status, threads })
}

/// Asks for a refresh whenever the daemon says its history or status changed, or it
/// starts or stops. Without `gdbus` the panel still refreshes on focus.
fn monitor(tx: Sender<Req>) {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    std::thread::spawn(move || {
        let mut cmd = Command::new("gdbus");
        cmd.args(["monitor", "--session", "--dest", DEST, "--object-path", PATH])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: prctl is async-signal-safe. The child gets SIGTERM when this thread
        // ends, which is when the panel exits: the thread reads until the child is gone.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let Ok(mut child) = cmd.spawn() else { return };
        let Some(out) = child.stdout.take() else { return };
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if wire::wants_refresh(&line) && tx.send(Req::Refresh).is_err() {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}
