//! Everything that talks to BlueFerry, off the UI thread: one thread calls the daemon's
//! session D-Bus API through `busctl` and runs the `blueferry pairing-*` setup helpers,
//! another turns the daemon's change signals (`gdbus monitor`) into refreshes, and a
//! third reads the pairing helper while one runs.

use crate::wire::{self, Compat, Device, PairEvent, Status, Thread};
use eframe::egui;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};

const DEST: &str = "io.weirdware.BlueFerry";
const PATH: &str = "/io/weirdware/BlueFerry";
const MESSAGES: &str = "io.weirdware.BlueFerry.Messages1";

// BlueFerry's own client timeouts, in seconds (protocol.py).
const STATUS_TIMEOUT: u32 = 10;
const SNAPSHOT_TIMEOUT: u32 = 20;
const SEND_TIMEOUT: u32 = 240;
/// The keyring may show a password prompt and wait for it.
const STORAGE_TIMEOUT: u32 = 135;

#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Refresh,
    /// Mark a conversation read, here and on the iPhone.
    MarkRead(String),
    Send { key: String, body: String },
    /// Have the desktop keyring open BlueFerry's encrypted history (it may prompt).
    Unlock,
    /// Open a link.
    Open(String),
    /// Setup: can this machine's adapter pair?
    Compat,
    /// Setup: the iPhones BlueZ knows; `scan` looks for new ones first (SCAN_SECONDS).
    Devices { adapter: String, scan: bool },
    /// Setup: pair `mac` and write BlueFerry's configuration.
    Pair { mac: String, adapter: String, compatibility_mode: bool, explicit_pairing: bool },
    /// Answers the pairing helper's last `PairEvent::Confirm`.
    PairAnswer(bool),
    PairCancel,
    /// From the reader thread: the pairing helper closed its output.
    PairExited,
}

/// How long a scan looks for devices, as in BlueFerry's Quickshell client.
pub const SCAN_SECONDS: u32 = 24;

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Err: the daemon can't be reached.
    Snapshot(Result<Snapshot, String>),
    Sent(Result<(), String>),
    Unlocked(Result<(), String>),
    /// The link is open, or why it isn't.
    Opened(Result<(), String>),
    /// The daemon can't start because no iPhone is set up yet.
    Unconfigured,
    Compat(Result<Compat, String>),
    Devices(Result<Vec<Device>, String>),
    Pair(PairEvent),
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
    let own_tx = req_tx.clone();
    std::thread::spawn(move || {
        // The pairing helper while it runs: its stdin takes the answers.
        let mut pairing: Option<Child> = None;
        while let Ok(first) = req_rx.recv() {
            // Every action runs, in order; a burst of refreshes becomes the one at the end.
            let reqs: Vec<Req> = std::iter::once(first).chain(req_rx.try_iter()).collect();
            let mut replies = Vec::new();
            let mut refresh = false;
            for req in reqs {
                match req {
                    Req::Refresh => refresh = true,
                    // A failure leaves the conversation unread, which the list then shows.
                    Req::MarkRead(key) => {
                        drop(call(SNAPSHOT_TIMEOUT, "MarkThreadRead", &["s", &key]));
                        refresh = true;
                    }
                    Req::Send { key, body } => {
                        replies.push(Reply::Sent(send(&key, &body)));
                        refresh = true;
                    }
                    Req::Unlock => {
                        replies.push(Reply::Unlocked(call(STORAGE_TIMEOUT, "UnlockStorage", &[]).map(drop)));
                        refresh = true;
                    }
                    Req::Open(url) => {
                        // On a thread of its own: the portal may ask with which program.
                        // shortcut: waits behind a message being sent; give the window the reply channel if that is felt.
                        let (replies, ctx) = (reply_tx.clone(), ctx.clone());
                        std::thread::spawn(move || {
                            let _ = replies.send(Reply::Opened(rustop_common::links::open(&url)));
                            ctx.request_repaint();
                        });
                    }
                    Req::Compat => {
                        replies.push(Reply::Compat(helper(&["pairing-compatibility-json"]).and_then(|o| wire::parse_compat(&o))));
                    }
                    Req::Devices { adapter, scan } => {
                        let secs = SCAN_SECONDS.to_string();
                        let mut args = vec!["pairing-devices-json"];
                        if scan {
                            args.extend(["--scan-seconds", &secs]);
                        }
                        if !adapter.is_empty() {
                            args.extend(["--adapter", &adapter]);
                        }
                        replies.push(Reply::Devices(helper(&args).and_then(|o| wire::parse_devices(&o))));
                    }
                    Req::Pair { mac, adapter, compatibility_mode, explicit_pairing } => {
                        match pair(&mac, &adapter, compatibility_mode, explicit_pairing) {
                            Ok((child, out)) => {
                                pairing = Some(child);
                                let (replies, reqs, ctx) = (reply_tx.clone(), own_tx.clone(), ctx.clone());
                                std::thread::spawn(move || read_pairing(out, replies, reqs, ctx));
                            }
                            Err(e) => replies.push(Reply::Pair(PairEvent::Done(Err(e)))),
                        }
                    }
                    Req::PairAnswer(yes) => {
                        use std::io::Write;
                        if let Some(stdin) = pairing.as_mut().and_then(|c| c.stdin.as_mut()) {
                            let _ = stdin.write_all(if yes { b"yes\n" } else { b"no\n" });
                            let _ = stdin.flush();
                        }
                    }
                    Req::PairCancel => {
                        if let Some(child) = pairing.as_mut() {
                            let _ = child.kill();
                        }
                    }
                    Req::PairExited => {
                        if let Some(mut child) = pairing.take() {
                            let _ = child.wait();
                        }
                    }
                }
            }
            if refresh {
                replies.push(snapshot());
            }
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

/// One `blueferry` setup helper. They print JSON on stdout, their errors included.
fn helper(args: &[&str]) -> Result<String, String> {
    let out = Command::new("blueferry").args(args).stdin(Stdio::null()).output().map_err(|e| format!("blueferry: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().last().unwrap_or("blueferry gave no answer").to_owned())
    } else {
        Ok(stdout)
    }
}

/// Starts `blueferry pairing-complete`, the helper BlueFerry's graphical clients run: it
/// pairs, writes the configuration and starts the daemon, asking for confirmations on
/// stdout and taking yes/no on stdin.
fn pair(mac: &str, adapter: &str, compatibility_mode: bool, explicit_pairing: bool) -> Result<(Child, ChildStdout), String> {
    let mut cmd = Command::new("blueferry");
    cmd.args(["pairing-complete", mac, "--interactive-agent"]);
    if !adapter.is_empty() {
        cmd.args(["--adapter", adapter]);
    }
    if compatibility_mode {
        cmd.arg("--compatibility-mode");
    }
    if explicit_pairing {
        cmd.arg("--explicit-pairing");
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("blueferry: {e}"))?;
    let out = child.stdout.take().ok_or("blueferry: no output pipe")?;
    Ok((child, out))
}

/// Passes the pairing helper's lines on until it closes its output, then has the worker reap it.
fn read_pairing(out: ChildStdout, replies: Sender<Reply>, reqs: Sender<Req>, ctx: egui::Context) {
    use std::io::{BufRead, BufReader};
    let mut done = false;
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        if let Some(ev) = wire::pair_event(&line) {
            done |= matches!(ev, PairEvent::Done(_));
            let _ = replies.send(Reply::Pair(ev));
            ctx.request_repaint();
        }
    }
    if !done {
        let _ = replies.send(Reply::Pair(PairEvent::Done(Err("Pairing stopped before it finished".into()))));
        ctx.request_repaint();
    }
    let _ = reqs.send(Req::PairExited);
}

/// The daemon's state, or that it can't run yet because nothing is set up.
fn snapshot() -> Reply {
    match daemon_snapshot() {
        Err(_) if helper(&["pairing-configuration-json", "--saved-only"]).ok().and_then(|o| wire::parse_configured(&o)) == Some(false) => {
            Reply::Unconfigured
        }
        r => Reply::Snapshot(r),
    }
}

fn daemon_snapshot() -> Result<Snapshot, String> {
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
