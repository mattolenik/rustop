//! The background thread that runs every nmcli/iw command, and the
//! `nmcli monitor` watcher that triggers debounced refreshes.
//!
//! The UI only sends [`Req`]s and renders [`Reply`]s, so it never blocks.
//! Every action ends with a [`Reply::Snapshot`]; a [`Reply::Busy`] status
//! lasts until the next reply that isn't `Busy`.

use crate::cmd::{self, NmCmd};
use crate::connect::{self, Attempt, Plan};
use crate::model::{self, Details, Network, Snapshot};
use crate::nm::{self, SavedProfile};
use crate::{iw, terse};
use eframe::egui;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Busy text while Wi-Fi comes up after the radio is switched on.
pub const LOOKING: &str = "Looking for networks…";

#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Refresh,
    Rescan,
    Connect { ssid: String },
    Password { ssid: String, password: String },
    Disconnect,
    Forget { uuid: String },
    Radio(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Snapshot(Snapshot),
    /// Status text while an action runs.
    Busy(String),
    Done(Result<String, String>),
    NeedPassword {
        ssid: String,
        retry_saved: bool,
        error: Option<String>,
    },
    Unsupported {
        ssid: String,
    },
}

pub struct Handle {
    tx: Sender<Req>,
    pub rx: Receiver<Reply>,
    pub join: JoinHandle<()>,
    pub monitor: Option<Child>,
    /// Switch-offs sent that the worker hasn't started yet: while there are
    /// any, it gives up scanning and waiting for the device.
    off: Arc<AtomicUsize>,
}

/// The worker thread still finishing after the window closed.
static EXITING: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

impl Handle {
    /// Queues a request. The worker runs one command at a time and a scan
    /// takes seconds, so a switch-off also stops the scan in its way.
    pub fn send(&self, req: Req) {
        if req == Req::Radio(false) {
            self.off.fetch_add(1, Ordering::Relaxed);
        }
        let _ = self.tx.send(req);
    }

    /// Stops the monitor and tells the worker to stop, without waiting:
    /// called from `on_exit`, before eframe destroys the window, so the
    /// window disappears at once. [`wait_for_exit`] waits for the worker.
    pub fn shutdown(self) {
        let Handle {
            tx,
            rx,
            join,
            monitor,
            off,
        } = self;
        // Stops a running scan too, so the process (and its lock) goes at once.
        off.fetch_add(1, Ordering::Relaxed);
        if let Some(mut child) = monitor {
            // Its stdout closes, so the monitor threads end and drop their senders.
            let _ = child.kill();
            let _ = child.wait();
        }
        drop(tx);
        // The worker's next send fails, so it stops after the running command.
        drop(rx);
        if let Ok(mut slot) = EXITING.lock() {
            *slot = Some(join);
        }
    }
}

/// Waits for a worker stopped by [`Handle::shutdown`] to finish its action,
/// including any cleanup (e.g. deleting a half-made profile). Called after
/// the window is gone.
pub fn wait_for_exit() {
    let join = EXITING.lock().ok().and_then(|mut slot| slot.take());
    if let Some(join) = join {
        let _ = join.join();
    }
}

/// Starts the worker (which takes a snapshot, then rescans, on its own) and
/// the `nmcli monitor` watcher.
pub fn spawn(ctx: egui::Context) -> Handle {
    let (tx, req_rx) = mpsc::channel::<Req>();
    let (rep_tx, rx) = mpsc::channel::<Reply>();
    let off = Arc::new(AtomicUsize::new(0));
    let pending = off.clone();
    let join = thread::spawn(move || {
        let mut send = |r: Reply| {
            rep_tx.send(r).map_err(|_| Gone)?;
            ctx.request_repaint();
            Ok(())
        };
        let p = pending.clone();
        let stop = move || p.load(Ordering::Relaxed) > 0;
        let s = stop.clone();
        let mut core = Core::new(move |c: &NmCmd| {
            // Only the scan can be killed: it changes nothing.
            let scan = *c == cmd::wifi_list(true);
            cmd::run_unless(c, scan.then_some(&s))
        });
        core.stop = Box::new(stop);
        if core.open(&mut send).is_err() {
            return;
        }
        while let Ok(first) = req_rx.recv() {
            let reqs: Vec<Req> = std::iter::once(first).chain(req_rx.try_iter()).collect();
            // A switch-off stops counting as pending when its turn comes.
            let reqs = reqs.into_iter().inspect(|r| {
                if *r == Req::Radio(false) {
                    pending.fetch_sub(1, Ordering::Relaxed);
                }
            });
            if core.batch(reqs, &mut send).is_err() {
                return;
            }
        }
    });
    let monitor = start_monitor(tx.clone());
    Handle {
        tx,
        rx,
        join,
        monitor,
        off,
    }
}

// --- monitor ---

const DEBOUNCE: Duration = Duration::from_millis(300);

/// Trailing-edge debounce: due once [`DEBOUNCE`] after the last hit.
#[derive(Debug, Default)]
pub struct Debounce {
    last_hit: Option<Instant>,
}

impl Debounce {
    pub fn hit(&mut self, now: Instant) {
        self.last_hit = Some(now);
    }

    pub fn take_due(&mut self, now: Instant) -> bool {
        match self.last_hit {
            Some(t) if now.saturating_duration_since(t) >= DEBOUNCE => {
                self.last_hit = None;
                true
            }
            _ => false,
        }
    }

    /// How long until a pending refresh is due; `None` when nothing is pending.
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.last_hit
            .map(|t| DEBOUNCE.saturating_sub(now.saturating_duration_since(t)))
    }
}

/// Spawns `nmcli monitor`: a reader thread forwards each output line, and a
/// debounce thread sends `Refresh` to the worker. Both end when the child's
/// stdout closes (EOF or kill); there is no restart.
fn start_monitor(tx: Sender<Req>) -> Option<Child> {
    let mut monitor = Command::new("nmcli");
    monitor
        .arg("monitor")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd::english_messages(&mut monitor, std::env::var_os("LC_ALL"));
    let mut child = monitor.spawn().ok()?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let (line_tx, line_rx) = mpsc::channel::<()>();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        // Bytes, not `lines()`: an SSID needn't be UTF-8.
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if line_tx.send(()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    thread::spawn(move || debounce_loop(&line_rx, &tx));
    Some(child)
}

fn debounce_loop(lines: &Receiver<()>, tx: &Sender<Req>) {
    let mut d = Debounce::default();
    loop {
        // Idle: block until a line arrives; pending: wait only until it's due.
        let got = match d.wait(Instant::now()) {
            None => lines.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(w) => lines.recv_timeout(w),
        };
        match got {
            Ok(()) => d.hit(Instant::now()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if d.take_due(Instant::now()) && tx.send(Req::Refresh).is_err() {
            return;
        }
    }
}

// --- snapshot ---

/// Reads the current state: devices → radio → cached wifi list (`--rescan no`) →
/// connections → each profile's SSID → device details and link for the
/// current network. Only the live test uses it; the worker passes its runner.
#[cfg(test)]
pub fn snapshot() -> Snapshot {
    snapshot_with(&cmd::run)
}

/// `-g` output of one value: line ending removed, `\:` and `\\` undone.
fn single_value(out: &str) -> String {
    let line = out.strip_suffix('\n').unwrap_or(out);
    terse::split(line).join(":")
}

fn snapshot_with(run: &dyn Fn(&NmCmd) -> Result<String, String>) -> Snapshot {
    scan_snapshot(run, false).0
}

/// A snapshot; with `rescan`, the wifi list is read with `--rescan yes`,
/// which waits for a fresh scan. A failed scan falls back to the cached
/// list and its error is returned alongside.
fn scan_snapshot(
    run: &dyn Fn(&NmCmd) -> Result<String, String>,
    rescan: bool,
) -> (Snapshot, Option<String>) {
    let mut scan_err = None;
    let snap = build_snapshot(run, rescan, &mut scan_err);
    (snap, scan_err)
}

fn build_snapshot(
    run: &dyn Fn(&NmCmd) -> Result<String, String>,
    rescan: bool,
    scan_err: &mut Option<String>,
) -> Snapshot {
    let failed = |e: String| Snapshot {
        error: Some(e),
        ..Default::default()
    };
    let device = match run(&cmd::devices()) {
        Ok(out) => nm::wifi_device(&out),
        Err(e) => return failed(e),
    };
    let radio = match run(&cmd::radio()) {
        Ok(out) => nm::parse_radio(&out),
        Err(e) => return failed(e),
    };
    let Some(wifi) = device else {
        return Snapshot {
            radio,
            ..Default::default()
        };
    };
    let dev = wifi.name.clone();
    let list = if rescan {
        run(&cmd::wifi_list(true)).or_else(|e| {
            // A scan stopped for a switch-off is not a failure to report or retry.
            if e != cmd::STOPPED {
                *scan_err = Some(e);
            }
            run(&cmd::wifi_list(false))
        })
    } else {
        run(&cmd::wifi_list(false))
    };
    let aps = list.map(|o| nm::parse_wifi_list(&o)).unwrap_or_default();
    let saved: Vec<SavedProfile> = run(&cmd::connections())
        .map(|o| nm::parse_connections(&o))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(name, uuid, timestamp)| {
            let ssid = single_value(&run(&cmd::profile_ssid(&uuid)).ok()?);
            Some(SavedProfile {
                name,
                uuid,
                timestamp,
                ssid,
            })
        })
        .collect();
    let networks = model::networks(&aps, &saved, wifi.connected());
    let details = networks.iter().any(|n| n.current).then(|| Details {
        info: run(&cmd::device_show(&dev))
            .map(|o| nm::parse_device_show(&o))
            .unwrap_or_default(),
        link: run(&cmd::iw_link(&dev))
            .map(|o| iw::parse_link(&o))
            .unwrap_or_default(),
    });
    Snapshot {
        device: Some(dev),
        radio,
        networks,
        details,
        error: None,
    }
}

// --- worker core ---

/// After switching the radio on: poll the device every `RADIO_POLL`, at most
/// `RADIO_POLLS` times (10 s), until it leaves `unavailable`.
const RADIO_POLL: Duration = Duration::from_millis(500);
const RADIO_POLLS: usize = 20;

/// The UI has gone away (its receiver was dropped): stop quietly.
#[derive(Debug)]
struct Gone;

type Sent = Result<(), Gone>;

/// Runs requests with a command runner (`cmd::run`, or a fake in tests).
struct Core<R> {
    run: R,
    snap: Snapshot,
    /// `thread::sleep`; tests record the pauses instead.
    pause: Box<dyn Fn(Duration)>,
    /// A switch-off is queued: don't wait for the device to come up.
    stop: Box<dyn Fn() -> bool>,
}

impl<R> Core<R>
where
    R: Fn(&NmCmd) -> Result<String, String> + Clone + 'static,
{
    fn new(run: R) -> Self {
        Core {
            run,
            snap: Snapshot::default(),
            pause: Box::new(thread::sleep),
            stop: Box::new(|| false),
        }
    }

    /// On open: the cached list first, then a fresh scan. (A batch would fold
    /// the first refresh into the rescan's.)
    fn open(&mut self, send: &mut dyn FnMut(Reply) -> Sent) -> Sent {
        self.refresh(send)?;
        self.batch([Req::Rescan], send)
    }

    /// Queued requests: actions run in order, each followed by a refresh,
    /// which also covers any queued `Refresh`; otherwise those coalesce into one.
    fn batch(
        &mut self,
        reqs: impl IntoIterator<Item = Req>,
        send: &mut dyn FnMut(Reply) -> Sent,
    ) -> Sent {
        let mut refresh = false;
        let mut acted = false;
        for req in reqs {
            match req {
                Req::Refresh => refresh = true,
                action => {
                    acted = true;
                    if self.act(action, send)? {
                        self.refresh(send)?;
                    }
                }
            }
        }
        if refresh && !acted {
            self.refresh(send)?;
        }
        Ok(())
    }

    fn refresh(&mut self, send: &mut dyn FnMut(Reply) -> Sent) -> Sent {
        self.snap = snapshot_with(&self.run);
        send(Reply::Snapshot(self.snap.clone()))
    }

    fn sh(&self, c: &NmCmd) -> Result<String, String> {
        (self.run)(c)
    }

    fn device(&self) -> Result<String, String> {
        self.snap
            .device
            .clone()
            .ok_or_else(|| "No Wi-Fi device".to_string())
    }

    fn network(&self, ssid: &str) -> Option<Network> {
        self.snap.networks.iter().find(|n| n.ssid == ssid).cloned()
    }

    /// Runs one action and sends its result; returns whether a refresh should
    /// follow (false when nothing ran, or the action sent its own snapshot).
    fn act(&mut self, req: Req, send: &mut dyn FnMut(Reply) -> Sent) -> Result<bool, Gone> {
        let reply = match req {
            Req::Refresh => return Ok(true),
            Req::Rescan => {
                // Nothing to scan with: the refresh shows why.
                if self.snap.device.is_none() || self.snap.radio == Some(false) {
                    return Ok(true);
                }
                // The scan is the refresh: `--rescan yes` waits for results
                // (`device wifi rescan` returns before the scan finishes).
                send(Reply::Busy("Scanning…".into()))?;
                let (snap, scan_err) = scan_snapshot(&self.run, true);
                self.snap = snap;
                if let Some(e) = scan_err {
                    send(Reply::Done(Err(e)))?;
                }
                send(Reply::Snapshot(self.snap.clone()))?;
                return Ok(false);
            }
            Req::Disconnect => Some(Reply::Done(
                self.device()
                    .and_then(|dev| self.sh(&cmd::disconnect(&dev)))
                    .map(|_| "Disconnected".to_string()),
            )),
            Req::Forget { uuid } => Some(Reply::Done(
                self.sh(&cmd::delete(&uuid))
                    .map(|_| "Network forgotten".to_string()),
            )),
            Req::Radio(on) => match self.sh(&cmd::set_radio(on)) {
                Ok(_) if on => return self.radio_on(send),
                r => Some(Reply::Done(r.map(|_| "Wi-Fi off".to_string()))),
            },
            Req::Connect { ssid } => Some(self.connect(ssid, send)?),
            Req::Password { ssid, password } => {
                // Refused before anything runs, so there's nothing to refresh.
                if let Err(e) = cmd::set_psk("", &password) {
                    let retry_saved = self.network(&ssid).is_some_and(|n| n.saved.is_some());
                    send(Reply::NeedPassword {
                        ssid,
                        retry_saved,
                        error: Some(e),
                    })?;
                    return Ok(false);
                }
                Some(self.password(ssid, &password, send)?)
            }
        };
        if let Some(r) = reply {
            send(r)?;
        }
        Ok(true)
    }

    /// Right after the user switched the radio on: the device is
    /// `unavailable` for a moment and `nmcli monitor` won't report the scan
    /// results, so wait (bounded) for the device, then scan, retrying a
    /// refused scan once. Runs only after that action, never while idle.
    fn radio_on(&mut self, send: &mut dyn FnMut(Reply) -> Sent) -> Result<bool, Gone> {
        // Shows the radio as on; the busy line replaces "Wi-Fi is off".
        self.refresh(send)?;
        if self.snap.device.is_none() || self.snap.error.is_some() {
            send(Reply::Done(Ok("Wi-Fi on".into())))?;
            return Ok(true);
        }
        send(Reply::Busy(LOOKING.into()))?;
        for _ in 0..RADIO_POLLS {
            let state = self
                .sh(&cmd::devices())
                .ok()
                .and_then(|o| nm::wifi_device(&o))
                .map(|d| d.state);
            if state.as_deref() != Some("unavailable") || (self.stop)() {
                break;
            }
            (self.pause)(RADIO_POLL);
        }
        let (mut snap, mut scan_err) = scan_snapshot(&self.run, true);
        if scan_err.is_some() {
            (self.pause)(RADIO_POLL);
            (snap, scan_err) = scan_snapshot(&self.run, true);
        }
        self.snap = snap;
        send(Reply::Done(scan_err.map_or(Ok("Wi-Fi on".into()), Err)))?;
        send(Reply::Snapshot(self.snap.clone()))?;
        Ok(false)
    }

    fn connect(
        &mut self,
        ssid: String,
        send: &mut dyn FnMut(Reply) -> Sent,
    ) -> Result<Reply, Gone> {
        let Some(net) = self.network(&ssid) else {
            return Ok(Reply::Done(Err(format!("{ssid} is no longer in range"))));
        };
        let dev = match self.device() {
            Ok(d) => d,
            Err(e) => return Ok(Reply::Done(Err(e))),
        };
        let connected = Reply::Done(Ok(format!("Connected to {ssid}")));
        Ok(match connect::plan(&net) {
            Plan::Unsupported => Reply::Unsupported { ssid },
            Plan::AskPassword { .. } => Reply::NeedPassword {
                ssid,
                retry_saved: false,
                error: None,
            },
            Plan::Up { uuid } => {
                send(Reply::Busy(format!("Connecting to {ssid}…")))?;
                match self.sh(&cmd::up(&uuid)) {
                    Ok(_) => connected,
                    // Only a PSK/SAE profile can take a password here;
                    // enterprise, WEP and the rest need Network settings.
                    Err(e) if connect::is_secret_failure(&e) => {
                        if self.takes_password(&uuid) {
                            Reply::NeedPassword {
                                ssid,
                                retry_saved: true,
                                error: Some(e),
                            }
                        } else {
                            Reply::Unsupported { ssid }
                        }
                    }
                    Err(e) => Reply::Done(Err(e)),
                }
            }
            Plan::ConnectOpen => {
                send(Reply::Busy(format!("Connecting to {ssid}…")))?;
                let before = self.wifi_uuids();
                match self.sh(&cmd::connect_open(&dev, &ssid)) {
                    Ok(_) => connected,
                    Err(e) => {
                        if let Some(before) = before {
                            self.delete_created(&before, &ssid);
                        }
                        Reply::Done(Err(e))
                    }
                }
            }
        })
    }

    /// Whether a saved profile authenticates with a PSK (`wpa-psk`/`sae`),
    /// read from the profile itself; unreadable counts as no.
    fn takes_password(&self, uuid: &str) -> bool {
        self.sh(&cmd::profile_key_mgmt(uuid))
            .is_ok_and(|o| matches!(single_value(&o).as_str(), "wpa-psk" | "sae"))
    }

    fn wifi_uuids(&self) -> Option<Vec<String>> {
        let out = self.sh(&cmd::connections()).ok()?;
        Some(
            nm::parse_connections(&out)
                .into_iter()
                .map(|(_, uuid, _)| uuid)
                .collect(),
        )
    }

    /// The one Wi-Fi profile for `ssid` that isn't in `before`; `None` when
    /// there is none, or more than one (ambiguous).
    fn created_profile(&self, before: &[String], ssid: &str) -> Option<String> {
        let after = self.wifi_uuids()?;
        let created: Vec<String> = after
            .into_iter()
            .filter(|u| !before.contains(u))
            .filter(|u| {
                self.sh(&cmd::profile_ssid(u))
                    .is_ok_and(|o| single_value(&o) == ssid)
            })
            .collect();
        match <[String; 1]>::try_from(created) {
            Ok([uuid]) => Some(uuid),
            Err(_) => None,
        }
    }

    /// Deletes the profile a failed `connect_open` left behind. Anything
    /// ambiguous is left alone.
    fn delete_created(&self, before: &[String], ssid: &str) {
        if let Some(uuid) = self.created_profile(before, ssid) {
            let _ = self.sh(&cmd::delete(&uuid));
        }
    }

    fn password(
        &mut self,
        ssid: String,
        password: &str,
        send: &mut dyn FnMut(Reply) -> Sent,
    ) -> Result<Reply, Gone> {
        let Some(net) = self.network(&ssid) else {
            return Ok(Reply::Done(Err(format!("{ssid} is no longer in range"))));
        };
        let dev = match self.device() {
            Ok(d) => d,
            Err(e) => return Ok(Reply::Done(Err(e))),
        };
        let retry_saved = net.saved.is_some();
        if let Some(p) = &net.saved
            && !self.takes_password(&p.uuid)
        {
            // A PSK written into an enterprise/WEP profile would be ignored.
            return Ok(Reply::Unsupported { ssid });
        }
        let key_mgmt = connect::key_mgmt_for_security(&net.security).nm_value();
        send(Reply::Busy(format!("Connecting to {ssid}…")))?;
        let result = match (&net.saved, key_mgmt) {
            (Some(p), _) => self.retry_saved(&p.uuid, password).map(|()| None),
            (None, Some(km)) => self.add_new(&dev, &ssid, km, password),
            (None, None) => return Ok(Reply::Unsupported { ssid }),
        };
        Ok(match result {
            Ok(None) => Reply::Done(Ok(format!("Connected to {ssid}"))),
            Ok(Some(note)) => Reply::Done(Ok(format!("Connected to {ssid} ({note})"))),
            Err(e) => Reply::NeedPassword {
                ssid,
                retry_saved,
                error: Some(e),
            },
        })
    }

    /// New secured network; a failure deletes the profile created here.
    /// Once connected, a failure to turn on auto-connect only adds a note.
    fn add_new(
        &self,
        dev: &str,
        ssid: &str,
        key_mgmt: &str,
        pw: &str,
    ) -> Result<Option<String>, String> {
        let before = self.wifi_uuids();
        let out = self.sh(&cmd::add_profile(dev, ssid, key_mgmt))?;
        // Unreadable output: find the profile that appeared, so it's guarded.
        let uuid = cmd::parse_added_uuid(&out)
            .or_else(|| self.created_profile(before.as_deref()?, ssid))
            .ok_or_else(|| "Couldn't read the new profile's UUID".to_string())?;
        let guard = Attempt::new_profile(&uuid).with_runner(self.run.clone());
        self.sh(&cmd::set_psk(&uuid, pw)?)?;
        self.sh(&cmd::up(&uuid))?;
        // Connected with the right password: keep the profile regardless.
        guard.succeed();
        Ok(self
            .sh(&cmd::set_autoconnect(&uuid, true))
            .err()
            .map(|e| format!("couldn't turn on auto-connect: {e}")))
    }

    /// Saved network with a new password; a failure restores the old secret.
    fn retry_saved(&self, uuid: &str, pw: &str) -> Result<(), String> {
        let old = connect::old_psk_from_output(&self.sh(&cmd::get_psk(uuid))?);
        let guard = Attempt::update(uuid, old).with_runner(self.run.clone());
        self.sh(&cmd::set_psk(uuid, pw)?)?;
        self.sh(&cmd::up(uuid))?;
        guard.succeed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::{self, NmCmd};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    #[test]
    fn shutdown_returns_at_once_and_exit_waits_for_the_worker() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let done = Arc::new(AtomicBool::new(false));
        let d = done.clone();
        let (tx, _req_rx) = mpsc::channel::<Req>();
        let (_rep_tx, rx) = mpsc::channel::<Reply>();
        // A worker in the middle of a slow action (and its cleanup).
        let join = thread::spawn(move || {
            thread::sleep(Duration::from_millis(400));
            d.store(true, Ordering::SeqCst);
        });
        let h = Handle {
            tx,
            rx,
            join,
            monitor: None,
            off: Arc::default(),
        };
        let t = Instant::now();
        h.shutdown();
        // The window can go away now: nothing waited for the worker.
        assert!(
            t.elapsed() < Duration::from_millis(200),
            "{:?}",
            t.elapsed()
        );
        assert!(!done.load(Ordering::SeqCst));
        wait_for_exit();
        assert!(done.load(Ordering::SeqCst));
    }

    #[test]
    fn debounce_coalesces() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut d = Debounce::default();
        for n in [0, 50, 100, 250] {
            d.hit(ms(n));
        }
        assert!(!d.take_due(ms(540)));
        assert!(d.take_due(ms(550)));
        assert!(!d.take_due(ms(600)));

        let mut idle = Debounce::default();
        for n in [0, 300, 1000, 10_000] {
            assert!(!idle.take_due(ms(n)));
        }
    }

    const NEW_UUID: &str = "11111111-2222-3333-4444-555555555555";

    type Log = Rc<RefCell<Vec<NmCmd>>>;
    type Answer = Option<Result<String, String>>;

    fn line(c: &NmCmd) -> String {
        format!("{} {}", c.program, c.args.join(" "))
    }

    /// A fake system: `over` answers first, then canned read outputs.
    fn fake(
        log: &Log,
        over: impl Fn(&NmCmd) -> Answer + 'static,
    ) -> impl Fn(&NmCmd) -> Result<String, String> + Clone + 'static {
        let log = log.clone();
        let over = Rc::new(over);
        move |c: &NmCmd| {
            log.borrow_mut().push(c.clone());
            if let Some(r) = over(c) {
                return r;
            }
            let l = line(c);
            let out = if c == &cmd::devices() {
                "lo:loopback:connected (externally)\nwlan0:wifi:connected\n"
            } else if c == &cmd::radio() {
                "enabled\n"
            } else if c == &cmd::wifi_list(false) || c == &cmd::wifi_list(true) {
                "*:Home:AA\\:BB\\:CC\\:DD\\:EE\\:01:2412 MHz:1:70:WPA2\n\
                 :Cafe:AA\\:BB\\:CC\\:DD\\:EE\\:02:5180 MHz:36:50:\n\
                 :Work:AA\\:BB\\:CC\\:DD\\:EE\\:03:5200 MHz:40:40:WPA2 802.1X\n\
                 :New:AA\\:BB\\:CC\\:DD\\:EE\\:04:2437 MHz:6:30:WPA2\n"
            } else if c == &cmd::connections() {
                "Home:u-home:802-11-wireless:100\nlo:u-lo:loopback:0\n"
            } else if c == &cmd::profile_ssid("u-home") {
                "Home\n"
            } else if c == &cmd::profile_key_mgmt("u-home") {
                "wpa-psk\n"
            } else if c == &cmd::device_show("wlan0") {
                "GENERAL.DEVICE:wlan0\nIP4.ADDRESS[1]:10.0.0.2/24\n"
            } else if c == &cmd::iw_link("wlan0") {
                "Connected to aa:bb\n\tsignal: -50 dBm\n"
            } else if l.contains("connection add") {
                return Ok(format!(
                    "Connection 'New' ({NEW_UUID}) successfully added.\n"
                ));
            } else {
                ""
            };
            Ok(out.to_string())
        }
    }

    /// A core that has taken its first snapshot, with the log cleared.
    fn core<R: Fn(&NmCmd) -> Result<String, String> + Clone + 'static>(
        run: R,
        log: &Log,
    ) -> Core<R> {
        let mut c = Core::new(run);
        let replies = drive(&mut c, vec![Req::Refresh]);
        assert!(matches!(replies.as_slice(), [Reply::Snapshot(_)]));
        log.borrow_mut().clear();
        c
    }

    fn drive<R: Fn(&NmCmd) -> Result<String, String> + Clone + 'static>(
        c: &mut Core<R>,
        reqs: Vec<Req>,
    ) -> Vec<Reply> {
        let mut out = Vec::new();
        let mut send = |r: Reply| {
            out.push(r);
            Ok(())
        };
        c.batch(reqs, &mut send).expect("send never fails here");
        out
    }

    fn non_snapshot(replies: &[Reply]) -> Vec<Reply> {
        replies
            .iter()
            .filter(|r| !matches!(r, Reply::Snapshot(_)))
            .cloned()
            .collect()
    }

    /// Commands other than the read-only snapshot ones.
    fn actions(log: &Log) -> Vec<NmCmd> {
        let reads = [
            cmd::devices(),
            cmd::radio(),
            cmd::wifi_list(false),
            cmd::wifi_list(true),
            cmd::connections(),
            cmd::device_show("wlan0"),
            cmd::iw_link("wlan0"),
        ];
        log.borrow()
            .iter()
            .filter(|c| {
                let l = line(c);
                !reads.contains(c)
                    && !l.contains("802-11-wireless.ssid")
                    && !l.contains("-g 802-11-wireless-security.key-mgmt")
            })
            .cloned()
            .collect()
    }

    fn deletes(log: &Log) -> Vec<NmCmd> {
        log.borrow()
            .iter()
            .filter(|c| line(c).contains("connection delete"))
            .cloned()
            .collect()
    }

    fn fail_on(pat: &'static str, err: &'static str) -> impl Fn(&NmCmd) -> Answer + 'static {
        move |c| line(c).contains(pat).then(|| Err(err.to_string()))
    }

    #[test]
    fn snapshot_from_commands() {
        let log: Log = Rc::default();
        let s = snapshot_with(&fake(&log, |_| None));
        assert_eq!(s.error, None);
        assert_eq!(s.device.as_deref(), Some("wlan0"));
        assert_eq!(s.radio, Some(true));
        let names: Vec<_> = s.networks.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Cafe", "Work", "New"]);
        assert!(s.networks[0].current);
        assert_eq!(s.networks[0].saved.as_ref().unwrap().uuid, "u-home");
        assert!(s.networks[1].saved.is_none());
        let d = s.details.as_ref().expect("details when connected");
        assert_eq!(d.link.dbm, Some(-50));
        assert_eq!(d.info.ipv4.as_deref(), Some("10.0.0.2/24"));
        assert!(log.borrow().contains(&cmd::wifi_list(false)));
        assert!(!log.borrow().contains(&cmd::wifi_list(true)));
    }

    #[test]
    fn snapshot_while_connecting_marks_nothing_current() {
        let log: Log = Rc::default();
        let s = snapshot_with(&fake(&log, |c| {
            (c == &cmd::devices()).then(|| Ok("wlan0:wifi:connecting (configuring)\n".to_string()))
        }));
        assert_eq!(s.device.as_deref(), Some("wlan0"));
        assert!(s.networks.iter().all(|n| !n.current), "{:?}", s.networks);
        assert_eq!(s.details, None);
    }

    #[test]
    fn snapshot_reports_networkmanager_down() {
        let log: Log = Rc::default();
        let s = snapshot_with(&fake(
            &log,
            fail_on("DEVICE,TYPE", "NetworkManager isn't running"),
        ));
        assert_eq!(
            s,
            Snapshot {
                error: Some("NetworkManager isn't running".into()),
                ..Default::default()
            }
        );
    }

    #[test]
    fn snapshot_without_wifi_device() {
        let log: Log = Rc::default();
        let s = snapshot_with(&fake(&log, |c| {
            (c == &cmd::devices()).then(|| Ok("lo:loopback:connected (externally)\n".to_string()))
        }));
        assert_eq!(s.device, None);
        assert_eq!(s.error, None);
        assert!(s.networks.is_empty());
    }

    #[test]
    fn refreshes_coalesce() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(&mut c, vec![Req::Refresh, Req::Refresh, Req::Refresh]);
        assert_eq!(r.len(), 1);
        assert!(matches!(r[0], Reply::Snapshot(_)));

        // An action's own refresh covers queued ones.
        let r = drive(&mut c, vec![Req::Refresh, Req::Disconnect, Req::Refresh]);
        let snaps = r.iter().filter(|x| matches!(x, Reply::Snapshot(_))).count();
        assert_eq!(snaps, 1);
        assert!(matches!(r.last(), Some(Reply::Snapshot(_))));
    }

    #[test]
    fn open_shows_cached_list_then_rescans() {
        let log: Log = Rc::default();
        let mut c = Core::new(fake(&log, |_| None));
        let mut out = Vec::new();
        c.open(&mut |r| {
            out.push(r);
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            out.as_slice(),
            [Reply::Snapshot(_), Reply::Busy(_), Reply::Snapshot(_)]
        ));
        // The cached list first, then the waiting scan.
        let lists: Vec<NmCmd> = log
            .borrow()
            .iter()
            .filter(|c| line(c).contains("wifi list"))
            .cloned()
            .collect();
        assert_eq!(lists, vec![cmd::wifi_list(false), cmd::wifi_list(true)]);
        assert!(actions(&log).is_empty());
    }

    #[test]
    fn rescan_reports_busy_then_snapshot() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(&mut c, vec![Req::Rescan]);
        assert_eq!(r[0], Reply::Busy("Scanning…".into()));
        let Some(Reply::Snapshot(snap)) = r.last() else {
            panic!("no snapshot after rescan: {r:?}");
        };
        assert_eq!(snap.networks.len(), 4);
        // The list read waits for the scan; no fire-and-forget rescan.
        let lines: Vec<String> = log.borrow().iter().map(line).collect();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("wifi list") && l.ends_with("--rescan yes"))
        );
        assert!(lines.iter().all(|l| !l.contains("device wifi rescan")));
        assert!(!log.borrow().contains(&cmd::wifi_list(false)));
        assert!(actions(&log).is_empty());
    }

    #[test]
    fn rescan_failure_reports_error_and_keeps_cached_list() {
        let log: Log = Rc::default();
        let run = fake(&log, |c| {
            (c == &cmd::wifi_list(true)).then(|| Err("Scanning not allowed".to_string()))
        });
        let mut c = core(run, &log);
        let r = drive(&mut c, vec![Req::Rescan]);
        assert_eq!(
            non_snapshot(&r),
            vec![
                Reply::Busy("Scanning…".into()),
                Reply::Done(Err("Scanning not allowed".into()))
            ]
        );
        let Some(Reply::Snapshot(snap)) = r.last() else {
            panic!("no snapshot after rescan: {r:?}");
        };
        assert_eq!(snap.networks.len(), 4);
    }

    #[test]
    fn a_stopped_scan_is_not_an_error() {
        let log: Log = Rc::default();
        let run = fake(&log, |c| {
            (c == &cmd::wifi_list(true)).then(|| Err(cmd::STOPPED.to_string()))
        });
        let mut c = core(run, &log);
        let r = drive(&mut c, vec![Req::Rescan]);
        assert_eq!(non_snapshot(&r), vec![Reply::Busy("Scanning…".into())]);
        // Radio on doesn't retry it either.
        log.borrow_mut().clear();
        record_pauses(&mut c);
        let r = drive(&mut c, vec![Req::Radio(true)]);
        assert!(non_snapshot(&r).contains(&Reply::Done(Ok("Wi-Fi on".into()))));
        let scans = log
            .borrow()
            .iter()
            .filter(|x| *x == &cmd::wifi_list(true))
            .count();
        assert_eq!(scans, 1);
    }

    #[test]
    fn radio_on_stops_waiting_when_a_switch_off_is_queued() {
        let log: Log = Rc::default();
        let mut c = core(radio_coming_up(&log, usize::MAX, 0), &log);
        let pauses = record_pauses(&mut c);
        c.stop = Box::new(|| true);
        drive(&mut c, vec![Req::Radio(true)]);
        assert!(pauses.borrow().is_empty());
    }

    #[test]
    fn a_switch_off_is_counted_until_sent_on() {
        let (tx, req_rx) = mpsc::channel::<Req>();
        let (_rep_tx, rx) = mpsc::channel::<Reply>();
        let h = Handle {
            tx,
            rx,
            join: thread::spawn(|| {}),
            monitor: None,
            off: Arc::default(),
        };
        h.send(Req::Radio(true));
        h.send(Req::Rescan);
        assert_eq!(h.off.load(Ordering::Relaxed), 0);
        h.send(Req::Radio(false));
        assert_eq!(h.off.load(Ordering::Relaxed), 1);
        assert_eq!(req_rx.try_iter().count(), 3);
    }

    #[test]
    fn rescan_skipped_when_radio_off() {
        let log: Log = Rc::default();
        let run = fake(&log, |c| {
            (c == &cmd::radio()).then(|| Ok("disabled\n".to_string()))
        });
        let mut c = core(run, &log);
        let r = drive(&mut c, vec![Req::Rescan]);
        assert!(matches!(r.as_slice(), [Reply::Snapshot(_)]));
        assert!(!log.borrow().contains(&cmd::wifi_list(true)));
    }

    #[test]
    fn simple_actions_run_their_command() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        drive(
            &mut c,
            vec![
                Req::Disconnect,
                Req::Forget {
                    uuid: "u-home".into(),
                },
                Req::Radio(false),
            ],
        );
        assert_eq!(
            actions(&log),
            vec![
                cmd::disconnect("wlan0"),
                cmd::delete("u-home"),
                cmd::set_radio(false)
            ]
        );
    }

    /// A system whose Wi-Fi device stays `unavailable` for the first
    /// `unavailable_reads` device reads after the radio is switched on, and
    /// whose `--rescan yes` list read fails `scan_failures` times.
    fn radio_coming_up(
        log: &Log,
        unavailable_reads: usize,
        scan_failures: usize,
    ) -> impl Fn(&NmCmd) -> Result<String, String> + Clone + 'static {
        let on = Rc::new(Cell::new(false));
        let reads = Rc::new(Cell::new(0));
        let scans = Rc::new(Cell::new(0));
        fake(log, move |c| {
            if c == &cmd::set_radio(true) {
                on.set(true);
                return Some(Ok(String::new()));
            }
            if !on.get() {
                return (c == &cmd::radio()).then(|| Ok("disabled\n".into()));
            }
            if c == &cmd::devices() {
                reads.set(reads.get() + 1);
                let state = if reads.get() <= unavailable_reads {
                    "unavailable"
                } else {
                    "disconnected"
                };
                return Some(Ok(format!(
                    "lo:loopback:connected (externally)\nwlan0:wifi:{state}\n"
                )));
            }
            if c == &cmd::wifi_list(true) && scans.get() < scan_failures {
                scans.set(scans.get() + 1);
                return Some(Err("Scanning not allowed while unavailable".into()));
            }
            None
        })
    }

    /// Pauses the core would have slept, recorded instead.
    fn record_pauses<R>(c: &mut Core<R>) -> Rc<RefCell<Vec<Duration>>> {
        let pauses: Rc<RefCell<Vec<Duration>>> = Rc::default();
        let p = pauses.clone();
        c.pause = Box::new(move |d| p.borrow_mut().push(d));
        pauses
    }

    fn device_reads_before_first_scan(log: &Log) -> usize {
        log.borrow()
            .iter()
            .take_while(|c| *c != &cmd::wifi_list(true))
            .filter(|c| *c == &cmd::devices())
            .count()
    }

    #[test]
    fn radio_on_waits_for_device_then_rescans() {
        let log: Log = Rc::default();
        let mut c = core(radio_coming_up(&log, 4, 0), &log);
        let pauses = record_pauses(&mut c);
        let r = drive(&mut c, vec![Req::Radio(true)]);
        assert_eq!(
            non_snapshot(&r),
            vec![
                Reply::Busy(LOOKING.into()),
                Reply::Done(Ok("Wi-Fi on".into()))
            ]
        );
        let Some(Reply::Snapshot(snap)) = r.last() else {
            panic!("no snapshot last: {r:?}");
        };
        assert_eq!(snap.networks.len(), 4);
        // Polled at 500 ms until the device left `unavailable`, then scanned.
        assert!(!pauses.borrow().is_empty());
        assert!(
            pauses
                .borrow()
                .iter()
                .all(|d| *d == Duration::from_millis(500))
        );
        assert!(device_reads_before_first_scan(&log) >= 5);
        assert_eq!(
            log.borrow()
                .iter()
                .filter(|x| *x == &cmd::wifi_list(true))
                .count(),
            1
        );
    }

    #[test]
    fn radio_on_wait_is_bounded() {
        let log: Log = Rc::default();
        let mut c = core(radio_coming_up(&log, usize::MAX, 0), &log);
        let pauses = record_pauses(&mut c);
        let r = drive(&mut c, vec![Req::Radio(true)]);
        let total: Duration = pauses.borrow().iter().sum();
        assert!(total <= Duration::from_secs(10), "{total:?}");
        assert!(total >= Duration::from_secs(9), "{total:?}");
        assert!(matches!(r.last(), Some(Reply::Snapshot(_))));
    }

    #[test]
    fn radio_on_retries_a_refused_scan_once() {
        let log: Log = Rc::default();
        let mut c = core(radio_coming_up(&log, 0, 1), &log);
        record_pauses(&mut c);
        let r = drive(&mut c, vec![Req::Radio(true)]);
        assert!(
            non_snapshot(&r).contains(&Reply::Done(Ok("Wi-Fi on".into()))),
            "{r:?}"
        );
        let scans = |log: &Log| {
            log.borrow()
                .iter()
                .filter(|x| *x == &cmd::wifi_list(true))
                .count()
        };
        assert_eq!(scans(&log), 2);

        let log: Log = Rc::default();
        let mut c = core(radio_coming_up(&log, 0, usize::MAX), &log);
        record_pauses(&mut c);
        let r = drive(&mut c, vec![Req::Radio(true)]);
        assert_eq!(scans(&log), 2);
        assert!(
            non_snapshot(&r).contains(&Reply::Done(Err(
                "Scanning not allowed while unavailable".into()
            ))),
            "{r:?}"
        );
        assert!(matches!(r.last(), Some(Reply::Snapshot(_))));
    }

    #[test]
    fn radio_off_does_not_wait_or_scan() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let pauses = record_pauses(&mut c);
        let r = drive(&mut c, vec![Req::Radio(false)]);
        assert_eq!(non_snapshot(&r), vec![Reply::Done(Ok("Wi-Fi off".into()))]);
        assert!(pauses.borrow().is_empty());
        assert!(!log.borrow().contains(&cmd::wifi_list(true)));
    }

    #[test]
    fn action_errors_become_done_err() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, fail_on("disconnect", "boom")), &log);
        let r = drive(&mut c, vec![Req::Disconnect]);
        assert_eq!(non_snapshot(&r), vec![Reply::Done(Err("boom".into()))]);
        assert!(matches!(r.last(), Some(Reply::Snapshot(_))));
    }

    #[test]
    fn connect_saved_runs_up() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Home".into(),
            }],
        );
        assert_eq!(
            non_snapshot(&r),
            vec![
                Reply::Busy("Connecting to Home…".into()),
                Reply::Done(Ok("Connected to Home".into()))
            ]
        );
        assert_eq!(actions(&log), vec![cmd::up("u-home")]);
    }

    #[test]
    fn connect_saved_secret_failure_asks_for_password() {
        let log: Log = Rc::default();
        let err = "Connection activation failed: Secrets were required, but not provided";
        let mut c = core(fake(&log, fail_on("connection up", err)), &log);
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Home".into(),
            }],
        );
        assert_eq!(
            non_snapshot(&r)[1..],
            [Reply::NeedPassword {
                ssid: "Home".into(),
                retry_saved: true,
                error: Some(err.into())
            }]
        );
        assert!(deletes(&log).is_empty());

        let log: Log = Rc::default();
        let mut c = core(fake(&log, fail_on("connection up", "timeout")), &log);
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Home".into(),
            }],
        );
        assert_eq!(non_snapshot(&r)[1..], [Reply::Done(Err("timeout".into()))]);
        assert!(deletes(&log).is_empty());
    }

    /// Home's saved profile uses `key_mgmt` and its `up` needs secrets.
    fn saved_with_key_mgmt(
        log: &Log,
        key_mgmt: Result<&'static str, &'static str>,
    ) -> impl Fn(&NmCmd) -> Result<String, String> + Clone + 'static {
        fake(log, move |c| {
            if c == &cmd::profile_key_mgmt("u-home") {
                return Some(key_mgmt.map(String::from).map_err(String::from));
            }
            line(c)
                .contains("connection up")
                .then(|| Err("Secrets were required, but not provided".to_string()))
        })
    }

    #[test]
    fn saved_psk_or_sae_secret_failure_asks_for_password() {
        for km in ["wpa-psk\n", "sae\n"] {
            let log: Log = Rc::default();
            let mut c = core(saved_with_key_mgmt(&log, Ok(km)), &log);
            let r = drive(
                &mut c,
                vec![Req::Connect {
                    ssid: "Home".into(),
                }],
            );
            assert!(
                non_snapshot(&r).iter().any(|x| matches!(
                    x,
                    Reply::NeedPassword {
                        retry_saved: true,
                        ..
                    }
                )),
                "{km}: {r:?}"
            );
        }
    }

    #[test]
    fn saved_non_psk_secret_failure_is_unsupported() {
        // Enterprise, WEP (`none`), OWE, or a key-mgmt that can't be read.
        for km in [
            Ok("wpa-eap\n"),
            Ok("none\n"),
            Ok("owe\n"),
            Ok(""),
            Err("boom"),
        ] {
            let log: Log = Rc::default();
            let mut c = core(saved_with_key_mgmt(&log, km), &log);
            let r = drive(
                &mut c,
                vec![Req::Connect {
                    ssid: "Home".into(),
                }],
            );
            assert_eq!(
                non_snapshot(&r)[1..],
                [Reply::Unsupported {
                    ssid: "Home".into()
                }],
                "{km:?}"
            );
            assert_eq!(actions(&log), vec![cmd::up("u-home")], "{km:?}");
        }
    }

    #[test]
    fn saved_non_psk_password_writes_nothing() {
        // A password sent for such a profile anyway never becomes a stray PSK.
        let log: Log = Rc::default();
        let mut c = core(saved_with_key_mgmt(&log, Ok("wpa-eap\n")), &log);
        let r = drive(&mut c, vec![password("Home", "password1")]);
        assert!(
            non_snapshot(&r).contains(&Reply::Unsupported {
                ssid: "Home".into()
            }),
            "{r:?}"
        );
        assert!(actions(&log).is_empty(), "{:?}", actions(&log));
    }

    #[test]
    fn connect_new_secured_asks_for_password() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(&mut c, vec![Req::Connect { ssid: "New".into() }]);
        assert!(non_snapshot(&r).contains(&Reply::NeedPassword {
            ssid: "New".into(),
            retry_saved: false,
            error: None
        }));
        assert!(actions(&log).is_empty());
    }

    #[test]
    fn connect_unsupported_and_unknown() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Work".into(),
            }],
        );
        assert!(non_snapshot(&r).contains(&Reply::Unsupported {
            ssid: "Work".into()
        }));
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Gone".into(),
            }],
        );
        assert!(
            non_snapshot(&r)
                .iter()
                .any(|x| matches!(x, Reply::Done(Err(_))))
        );
        assert!(actions(&log).is_empty());
    }

    #[test]
    fn connect_open_failure_deletes_only_the_created_profile() {
        let log: Log = Rc::default();
        let tried = Rc::new(Cell::new(false));
        let t = tried.clone();
        let run = fake(&log, move |c| {
            let l = line(c);
            if l.contains("device wifi connect") {
                t.set(true);
                return Some(Err("No network with SSID 'Cafe' found.".into()));
            }
            if t.get() && c == &cmd::connections() {
                return Some(Ok("Home:u-home:802-11-wireless:100\n\
                     Cafe:u-cafe:802-11-wireless:0\n"
                    .into()));
            }
            (c == &cmd::profile_ssid("u-cafe")).then(|| Ok("Cafe\n".into()))
        });
        let mut c = core(run, &log);
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Cafe".into(),
            }],
        );
        assert!(tried.get());
        assert_eq!(deletes(&log), vec![cmd::delete("u-cafe")]);
        assert!(
            non_snapshot(&r)
                .iter()
                .any(|x| matches!(x, Reply::Done(Err(_))))
        );
    }

    #[test]
    fn connect_open_success() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(
            &mut c,
            vec![Req::Connect {
                ssid: "Cafe".into(),
            }],
        );
        assert!(non_snapshot(&r).contains(&Reply::Done(Ok("Connected to Cafe".into()))));
        assert!(actions(&log).contains(&cmd::connect_open("wlan0", "Cafe")));
        assert!(deletes(&log).is_empty());
    }

    fn password(ssid: &str, pw: &str) -> Req {
        Req::Password {
            ssid: ssid.into(),
            password: pw.into(),
        }
    }

    #[test]
    fn new_network_password_success() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(&mut c, vec![password("New", "password1")]);
        assert!(non_snapshot(&r).contains(&Reply::Done(Ok("Connected to New".into()))));
        assert_eq!(
            actions(&log),
            vec![
                cmd::add_profile("wlan0", "New", "wpa-psk"),
                cmd::set_psk(NEW_UUID, "password1").unwrap(),
                cmd::up(NEW_UUID),
                cmd::set_autoconnect(NEW_UUID, true),
            ]
        );
    }

    #[test]
    fn autoconnect_failure_after_connecting_keeps_profile() {
        let log: Log = Rc::default();
        let run = fake(&log, fail_on("connection.autoconnect yes", "boom"));
        let mut c = core(run, &log);
        let r = drive(&mut c, vec![password("New", "password1")]);
        assert!(
            non_snapshot(&r).contains(&Reply::Done(Ok(
                "Connected to New (couldn't turn on auto-connect: boom)".into()
            ))),
            "{r:?}"
        );
        assert!(deletes(&log).is_empty());
    }

    #[test]
    fn new_network_password_failure_deletes_only_new_profile() {
        let log: Log = Rc::default();
        let err = "Secrets were required, but not provided";
        let mut c = core(fake(&log, fail_on("connection up", err)), &log);
        let r = drive(&mut c, vec![password("New", "password1")]);
        assert!(non_snapshot(&r).contains(&Reply::NeedPassword {
            ssid: "New".into(),
            retry_saved: false,
            error: Some(err.into())
        }));
        assert_eq!(deletes(&log), vec![cmd::delete(NEW_UUID)]);
        assert!(!actions(&log).contains(&cmd::set_autoconnect(NEW_UUID, true)));
    }

    /// `connection add` prints something unparseable; with `lists_new`, the
    /// connection list then shows the new profile `u-new` for "New".
    fn add_without_uuid(
        log: &Log,
        lists_new: bool,
    ) -> impl Fn(&NmCmd) -> Result<String, String> + Clone + 'static {
        let added = Rc::new(Cell::new(false));
        fake(log, move |c| {
            let l = line(c);
            if l.contains("connection add") {
                added.set(true);
                return Some(Ok("Verbindung hinzugefügt\n".into()));
            }
            if added.get() && lists_new && c == &cmd::connections() {
                return Some(Ok(
                    "Home:u-home:802-11-wireless:100\nNew:u-new:802-11-wireless:0\n".into(),
                ));
            }
            if c == &cmd::profile_ssid("u-new") {
                return Some(Ok("New\n".into()));
            }
            l.contains("connection up")
                .then(|| Err("Secrets were required, but not provided".into()))
        })
    }

    #[test]
    fn new_profile_found_by_diff_when_add_output_unreadable() {
        let log: Log = Rc::default();
        let mut c = core(add_without_uuid(&log, true), &log);
        drive(&mut c, vec![password("New", "password1")]);
        assert!(actions(&log).contains(&cmd::set_psk("u-new", "password1").unwrap()));
        // The failed attempt still deletes the profile it created.
        assert_eq!(deletes(&log), vec![cmd::delete("u-new")]);
    }

    #[test]
    fn new_profile_not_found_reports_error() {
        let log: Log = Rc::default();
        let mut c = core(add_without_uuid(&log, false), &log);
        let r = drive(&mut c, vec![password("New", "password1")]);
        assert!(
            non_snapshot(&r).contains(&Reply::NeedPassword {
                ssid: "New".into(),
                retry_saved: false,
                error: Some("Couldn't read the new profile's UUID".into())
            }),
            "{r:?}"
        );
        assert!(deletes(&log).is_empty());
        assert!(
            !log.borrow()
                .iter()
                .any(|c| line(c).contains("connection up"))
        );
    }

    #[test]
    fn saved_retry_failure_restores_old_secret() {
        let log: Log = Rc::default();
        let err = "Secrets were required, but not provided";
        let run = fake(&log, move |c| {
            if c == &cmd::get_psk("u-home") {
                return Some(Ok("oldpass1\n".into()));
            }
            line(c)
                .contains("connection up")
                .then(|| Err(err.to_string()))
        });
        let mut c = core(run, &log);
        let r = drive(&mut c, vec![password("Home", "newpass12")]);
        assert!(non_snapshot(&r).contains(&Reply::NeedPassword {
            ssid: "Home".into(),
            retry_saved: true,
            error: Some(err.into())
        }));
        assert_eq!(
            actions(&log),
            vec![
                cmd::get_psk("u-home"),
                cmd::set_psk("u-home", "newpass12").unwrap(),
                cmd::up("u-home"),
                cmd::set_psk("u-home", "oldpass1").unwrap(),
            ]
        );
        assert!(deletes(&log).is_empty());
    }

    #[test]
    fn saved_retry_success_keeps_new_secret() {
        let log: Log = Rc::default();
        let run = fake(&log, |c| {
            (c == &cmd::get_psk("u-home")).then(|| Ok("oldpass1\n".into()))
        });
        let mut c = core(run, &log);
        let r = drive(&mut c, vec![password("Home", "newpass12")]);
        assert!(non_snapshot(&r).contains(&Reply::Done(Ok("Connected to Home".into()))));
        assert_eq!(
            actions(&log),
            vec![
                cmd::get_psk("u-home"),
                cmd::set_psk("u-home", "newpass12").unwrap(),
                cmd::up("u-home"),
            ]
        );
    }

    #[test]
    fn invalid_password_runs_nothing() {
        let log: Log = Rc::default();
        let mut c = core(fake(&log, |_| None), &log);
        let r = drive(&mut c, vec![password("New", "short")]);
        assert_eq!(
            r,
            vec![Reply::NeedPassword {
                ssid: "New".into(),
                retry_saved: false,
                error: Some("The password must be 8 to 63 characters".into())
            }]
        );
        assert!(log.borrow().is_empty());
    }

    /// Live, read-only: compares with nmcli's own cached list.
    #[test]
    #[ignore]
    fn live_snapshot_matches_nmcli() {
        let s = snapshot();
        assert_eq!(s.error, None);
        let out = cmd::run(&NmCmd {
            program: "nmcli",
            args: [
                "-t", "-f", "SSID", "device", "wifi", "list", "--rescan", "no",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            stdin: None,
        })
        .expect("nmcli wifi list");
        let mut want: Vec<String> = out
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        want.sort();
        want.dedup();
        let mut got: Vec<String> = s.networks.iter().map(|n| n.ssid.clone()).collect();
        let n = got.len();
        got.sort();
        got.dedup();
        assert_eq!(n, got.len(), "snapshot networks not deduped");
        assert!(!got.is_empty());
        assert_eq!(got, want);
        if s.networks.iter().any(|n| n.current) {
            let d = s.details.as_ref().expect("details when connected");
            assert!(d.link.dbm.is_some(), "{d:?}");
        }
        eprintln!("live snapshot: {s:#?}");
    }
}
