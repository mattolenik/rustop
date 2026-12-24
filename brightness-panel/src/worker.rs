//! Slow work off the UI thread: one thread for `ddcutil`, one for the `sunsetr` CLI, one following
//! sunsetr's event socket.
use rustop_common::run;
use crate::sunsetr::{self, State};
use crate::{ddc, pause};
use eframe::egui;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Backlight percent.
    Brightness(u32),
    Mode(sunsetr::Mode),
    /// Kelvin.
    Warmth(u32),
    /// The "off while an app is fullscreen" toggle.
    Pause(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Percent as read back from the monitor.
    Brightness(Result<u32, String>),
    /// `None`: sunsetr is not reachable.
    Night(Option<State>),
    Warmth(u32),
    Pause(bool),
    /// A `sunsetr` call failed.
    Error(String),
}

const SUNSETR_LIMIT: Duration = Duration::from_secs(5);
const NO_MONITOR: &str = "Monitor did not answer";
/// Pause before the one retry of the first monitor read.
const RETRY: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 500 });
/// How long Warmth must sit still before the value is written to the target that is not on screen.
const SETTLE: Duration = Duration::from_millis(if cfg!(test) { 150 } else { 300 });

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// `sunsetr preset <name>` for a mode, unless that preset is already active: naming the active
/// preset switches back to default.
pub fn mode_argv(m: sunsetr::Mode, active: &str) -> Option<Vec<String>> {
    (m.preset() != active).then(|| strings(&["sunsetr", "preset", m.preset()]))
}

/// The two writes for a Warmth value, the one that shows on screen under `active` first.
/// Always with -t: a bare `set` asks a question on the terminal when a preset is active.
pub fn warmth_argvs(k: u32, active: &str) -> [Vec<String>; 2] {
    let night = strings(&["sunsetr", "set", "-t", "default", &format!("night_temp={k}")]);
    let on = strings(&["sunsetr", "set", "-t", "warm", &format!("static_temp={k}")]);
    if active == "warm" { [on, night] } else { [night, on] }
}

/// The call that moves sunsetr to weatherd's place, when the two are more than 0.01° apart.
pub fn location_argv(place_json: &str, config_toml: &str) -> Option<Vec<String>> {
    let (lat, lon) = sunsetr::place(place_json)?;
    let now = (sunsetr::toml_number(config_toml, "latitude")?, sunsetr::toml_number(config_toml, "longitude")?);
    sunsetr::differs((lat, lon), now)
        .then(|| strings(&["sunsetr", "set", "-t", "default", &format!("latitude={lat}"), &format!("longitude={lon}")]))
}

/// Follows sunsetr's event socket: `on(Some)` per state, `on(None)` once when it is not there or goes away.
pub fn follow(path: &Path, mut on: impl FnMut(Option<State>)) {
    if let Ok(stream) = UnixStream::connect(path) {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if let Some(s) = sunsetr::parse_event(&line) {
                on(Some(s));
            }
        }
    }
    on(None);
}

/// `name` in a `path` directory, else in `~/.local/bin` (sway starts programs without it on
/// PATH, and cargo installs sunsetr there), else the bare name.
fn find_bin(name: &str, path: &OsStr, home: &Path) -> PathBuf {
    std::env::split_paths(path)
        .chain([home.join(".local/bin")])
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| name.into())
}

fn sunsetr_call(argv: &[String]) -> Result<String, String> {
    let var = |k| std::env::var_os(k).unwrap_or_default();
    let bin = find_bin(&argv[0], &var("PATH"), Path::new(&var("HOME")));
    let args = argv[1..].iter().map(String::as_str);
    run(&std::iter::once(&*bin.to_string_lossy()).chain(args).collect::<Vec<_>>(), SUNSETR_LIMIT)
}

/// The backlight thread: reads once, then writes the newest value asked for. `None` in the inbox
/// is "quit": what was queued before it is still written.
fn serve_ddc(
    inbox: Receiver<Option<u32>>,
    out: &dyn Fn(Msg),
    read: &dyn Fn() -> Result<(u32, u32), String>,
    write: &dyn Fn(u32) -> Result<(), String>,
) {
    // Last (current, max) the monitor reported. The slider stays disabled until a read succeeds,
    // so one bad read on this bus gets a second try.
    let first = read().or_else(|_| {
        std::thread::sleep(RETRY);
        read()
    });
    let mut vcp = first.ok();
    out(Msg::Brightness(vcp.map(|(c, m)| ddc::percent(c, m)).ok_or_else(|| NO_MONITOR.to_string())));
    while let Ok(first) = inbox.recv() {
        let batch: Vec<Option<u32>> = std::iter::once(first).chain(inbox.try_iter()).collect();
        if let Some(pct) = batch.iter().rev().flatten().next() {
            vcp = vcp.or_else(|| read().ok());
            let written = vcp.ok_or(String::new()).and_then(|(_, max)| {
                let raw = ddc::raw_for(*pct, max);
                // A failed read-back does not undo the write: the monitor has the value.
                write(raw).map(|_| read().unwrap_or((raw, max)))
            });
            match written {
                Ok(v) => vcp = Some(v),
                Err(_) => out(Msg::Brightness(Err(NO_MONITOR.into()))),
            }
            if let Some((c, m)) = vcp {
                out(Msg::Brightness(Ok(ddc::percent(c, m))));
            }
        }
        if batch.contains(&None) {
            return;
        }
    }
}

/// The night-light thread's inbox.
enum In {
    Mode(sunsetr::Mode),
    Warmth(u32),
    Pause(bool),
    /// From the event socket.
    Night(Option<State>),
    Quit,
}

/// What the night-light thread works with; tests swap in a recorder and a temp dir.
struct Night<'a> {
    sunsetr: &'a dyn Fn(&[String]) -> Result<String, String>,
    /// `pause::dir()`.
    state: PathBuf,
    config: PathBuf,
    place: PathBuf,
}

/// The night-light thread: `sunsetr` calls and the fullscreen toggle. Separate from the backlight
/// thread so a slow monitor never holds up the night light. No `sunsetr` call is made while
/// sunsetr is not reachable. After `In::Quit` it finishes what is queued and returns.
fn serve_night(inbox: Receiver<In>, out: &dyn Fn(Msg), n: &Night) {
    out(Msg::Pause(pause::enabled(&n.state)));
    let config = || std::fs::read_to_string(&n.config).unwrap_or_default();
    out(Msg::Warmth(sunsetr::clamp_warmth(sunsetr::toml_number(&config(), "night_temp").unwrap_or(3300.0))));
    let call = |argv: &[String]| (n.sunsetr)(argv).map(drop).unwrap_or_else(|e| out(Msg::Error(e)));
    // The active preset; None while sunsetr is not reachable.
    let mut active: Option<String> = None;
    let mut synced = false;
    // A Warmth write still owed to the target that is not on screen, made once the slider rests.
    let mut later: Option<Vec<String>> = None;
    loop {
        let first = match &later {
            None => inbox.recv().ok(),
            Some(_) => match inbox.recv_timeout(SETTLE) {
                Ok(item) => Some(item),
                Err(RecvTimeoutError::Timeout) => {
                    if let (Some(argv), true) = (later.take(), active.is_some()) {
                        call(&argv);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => None,
            },
        };
        let (mut warmth, mut quit) = (None, first.is_none());
        for item in first.into_iter().chain(inbox.try_iter()) {
            match item {
                In::Night(s) => {
                    active = s.map(|s| s.preset);
                    if active.is_some() && !synced {
                        // shortcut: the place is synced only when the panel opens, move this to weatherd if that is too rare
                        synced = true;
                        let place = std::fs::read_to_string(&n.place).unwrap_or_default();
                        if let Some(argv) = location_argv(&place, &config()) {
                            call(&argv);
                        }
                    }
                }
                In::Mode(m) => {
                    if let Some(argv) = active.as_deref().and_then(|now| mode_argv(m, now)) {
                        match (n.sunsetr)(&argv) {
                            // Until the event arrives: a second click must not toggle the preset back.
                            Ok(_) => active = Some(m.preset().into()),
                            Err(e) => out(Msg::Error(e)),
                        }
                    }
                }
                In::Pause(on) => {
                    if let Err(e) = pause::set_enabled(&n.state, on) {
                        out(Msg::Error(format!("fullscreen toggle: {e}")));
                    }
                    out(Msg::Pause(pause::enabled(&n.state)));
                    // Unticked during a pause: bring the night light back now. While sunsetr is
                    // unreachable `paused` stays, and the bar restores when it can.
                    if let (false, Some(now)) = (on, &active)
                        && let Some(saved) = pause::take_restore(&n.state, now)
                    {
                        match (n.sunsetr)(&strings(&["sunsetr", "preset", &saved])) {
                            Ok(_) => active = Some(saved),
                            Err(e) => out(Msg::Error(e)),
                        }
                    }
                }
                In::Warmth(k) => warmth = Some(k), // the newest of a burst wins
                In::Quit => quit = true,
            }
        }
        if let (Some(k), Some(now)) = (warmth, &active) {
            let [showing, other] = warmth_argvs(k, now);
            match (n.sunsetr)(&showing) {
                Ok(_) => later = Some(other),
                Err(e) => out(Msg::Error(e)),
            }
        }
        if quit {
            if let (Some(argv), true) = (later.take(), active.is_some()) {
                call(&argv);
            }
            return;
        }
    }
}

/// The UI's end of the worker threads.
pub struct Worker {
    ddc: Sender<Option<u32>>,
    night: Sender<In>,
    pub rx: Receiver<Msg>,
    /// Disconnects when both command threads have returned.
    done: Receiver<()>,
}

impl Worker {
    pub fn send(&self, cmd: Cmd) {
        let _ = match cmd {
            Cmd::Brightness(pct) => self.ddc.send(Some(pct)).map_err(drop),
            Cmd::Mode(m) => self.night.send(In::Mode(m)).map_err(drop),
            Cmd::Warmth(k) => self.night.send(In::Warmth(k)).map_err(drop),
            Cmd::Pause(on) => self.night.send(In::Pause(on)).map_err(drop),
        };
    }

    /// For exit: lets what is queued reach the monitor and sunsetr, waiting at most `limit`.
    pub fn finish(&self, limit: Duration) {
        let _ = self.ddc.send(None);
        let _ = self.night.send(In::Quit);
        let _ = self.done.recv_timeout(limit);
    }
}

/// Starts the worker threads. Every `Msg` is followed by a repaint request.
pub fn spawn(ctx: egui::Context) -> Worker {
    let (ddc_tx, ddc_rx) = channel::<Option<u32>>();
    let (night_tx, night_rx) = channel::<In>();
    let (msg_tx, msg_rx) = channel::<Msg>();
    let (done_tx, done_rx) = channel::<()>();
    let out = |tx: Sender<Msg>, ctx: egui::Context| {
        move |m| {
            let _ = tx.send(m);
            ctx.request_repaint();
        }
    };
    // Events go straight to the UI as well as to the night-light thread.
    let (events, ui) = (night_tx.clone(), out(msg_tx.clone(), ctx.clone()));
    std::thread::spawn(move || {
        follow(&sunsetr::socket_path(), |s| {
            let _ = events.send(In::Night(s.clone()));
            ui(Msg::Night(s));
        })
    });
    let (ui, done) = (out(msg_tx.clone(), ctx.clone()), done_tx.clone());
    std::thread::spawn(move || {
        serve_ddc(ddc_rx, &ui, &ddc::read, &ddc::write);
        drop(done);
    });
    let ui = out(msg_tx, ctx);
    std::thread::spawn(move || {
        let night =
            Night { sunsetr: &sunsetr_call, state: pause::dir(), config: sunsetr::config_path(), place: sunsetr::place_path() };
        serve_night(night_rx, &ui, &night);
        drop(done_tx);
    });
    Worker { ddc: ddc_tx, night: night_tx, rx: msg_rx, done: done_rx }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::Write;
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    const NIGHT: &str = include_str!("../dev/events/night.jsonl");

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// A scratch path that is unique to this test run; the caller removes it.
    fn scratch(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("brightness-panel-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn argv_table() {
        use sunsetr::Mode::*;
        assert_eq!(mode_argv(On, "default"), Some(v(&["sunsetr", "preset", "warm"])));
        assert_eq!(mode_argv(Auto, "day"), Some(v(&["sunsetr", "preset", "default"])));
        assert_eq!(mode_argv(On, "warm"), None); // would toggle back to default
        assert_eq!(mode_argv(Auto, "default"), None);
        let night = v(&["sunsetr", "set", "-t", "default", "night_temp=3500"]);
        let on = v(&["sunsetr", "set", "-t", "warm", "static_temp=3500"]);
        // The write that shows on screen comes first.
        assert_eq!(warmth_argvs(3500, "default"), [night.clone(), on.clone()]);
        assert_eq!(warmth_argvs(3500, "day"), [night.clone(), on.clone()]);
        assert_eq!(warmth_argvs(3500, "warm"), [on, night]);
    }

    #[test]
    fn location_argv_only_when_it_moved() {
        let cfg = "latitude = 47.6038321\nlongitude = -122.330062\n";
        assert_eq!(location_argv(r#"{"lat":47.6038321,"lon":-122.330062}"#, cfg), None);
        assert_eq!(
            location_argv(r#"{"lat":45.52,"lon":-122.68}"#, cfg),
            Some(v(&["sunsetr", "set", "-t", "default", "latitude=45.52", "longitude=-122.68"]))
        );
        assert_eq!(location_argv("garbage", cfg), None);
        assert_eq!(location_argv(r#"{"lat":45.52,"lon":-122.68}"#, "night_temp = 3300\n"), None); // config has no coordinates
    }

    #[test]
    fn find_bin_looks_on_path_then_in_local_bin() {
        // sway starts programs without ~/.local/bin on PATH, and that is where sunsetr is installed.
        let dir = scratch("find");
        let (a, home) = (dir.join("a"), dir.join("home"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        std::fs::write(home.join(".local/bin/sunsetr"), "").unwrap();
        let path = |dirs: &[&Path]| std::env::join_paths(dirs).unwrap();
        assert_eq!(find_bin("sunsetr", &path(&[&a]), &home), home.join(".local/bin/sunsetr"));
        std::fs::write(a.join("sunsetr"), "").unwrap();
        assert_eq!(find_bin("sunsetr", &path(&[&dir, &a]), &home), a.join("sunsetr")); // PATH wins: test stubs go there
        assert_eq!(find_bin("nosuch", &path(&[&a]), &home), PathBuf::from("nosuch"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn follow_reports_state_then_loss() {
        let path = scratch("follow.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let other = r#"{"event_type":"config_changed","target_temp":3300}"#;
            write!(s, "{}\n{other}\n", NIGHT.trim()).unwrap();
            // dropping `s` is sunsetr going away
        });
        let started = Instant::now();
        let mut seen = Vec::new();
        follow(&path, |s| seen.push(s));
        server.join().unwrap();
        assert_eq!(seen, vec![sunsetr::parse_event(NIGHT), None]);
        assert!(seen[0].is_some());
        assert!(started.elapsed() < Duration::from_secs(2));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn follow_reports_loss_when_nothing_listens() {
        let mut seen = Vec::new();
        follow(&scratch("absent.sock"), |s| seen.push(s));
        assert_eq!(seen, vec![None]);
    }

    /// Runs `serve_ddc` over a queued inbox with a fake monitor at 75/100. `reads` scripts the
    /// reads in order (false: that read fails); later ones succeed. Returns (calls, messages).
    fn ddc_run(inbox: Vec<Option<u32>>, write_ok: bool, reads: &[bool]) -> (Vec<String>, Vec<Msg>) {
        let (tx, rx) = channel();
        inbox.into_iter().for_each(|i| tx.send(i).unwrap());
        let (calls, msgs) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let (level, script) = (std::cell::Cell::new(75), RefCell::new(reads.to_vec()));
        serve_ddc(
            rx,
            &|m| msgs.borrow_mut().push(m),
            &|| {
                calls.borrow_mut().push("read".to_string());
                let mut s = script.borrow_mut();
                if s.is_empty() || s.remove(0) { Ok((level.get(), 100)) } else { Err("bus error".into()) }
            },
            &|raw| {
                calls.borrow_mut().push(format!("write {raw}"));
                if write_ok {
                    level.set(raw);
                    Ok(())
                } else {
                    Err("bus error".into())
                }
            },
        );
        (calls.into_inner(), msgs.into_inner())
    }

    #[test]
    fn ddc_quit_still_writes_the_newest_value() {
        // The panel closes right after a drag: the last value must reach the monitor.
        let (calls, msgs) = ddc_run(vec![Some(10), Some(40), None], true, &[]);
        assert_eq!(calls, ["read", "write 40", "read"]);
        assert_eq!(msgs, [Msg::Brightness(Ok(75)), Msg::Brightness(Ok(40))]);
    }

    #[test]
    fn ddc_failed_write_reports_then_shows_the_last_value_read() {
        let (_, msgs) = ddc_run(vec![Some(40), None], false, &[]);
        assert_eq!(msgs, [Msg::Brightness(Ok(75)), Msg::Brightness(Err(NO_MONITOR.into())), Msg::Brightness(Ok(75))]);
    }

    #[test]
    fn ddc_write_without_a_read_back_still_counts() {
        // The monitor took the value; only the confirming read failed.
        let (_, msgs) = ddc_run(vec![Some(40), None], true, &[true, false]);
        assert_eq!(msgs, [Msg::Brightness(Ok(75)), Msg::Brightness(Ok(40))]);
    }

    #[test]
    fn ddc_first_read_is_tried_twice() {
        // One bad read at open must not leave the slider dead until the panel is reopened.
        let (calls, msgs) = ddc_run(vec![None], true, &[false]);
        assert_eq!(calls, ["read", "read"]);
        assert_eq!(msgs, [Msg::Brightness(Ok(75))]);
        let (_, msgs) = ddc_run(vec![None], true, &[false, false]);
        assert_eq!(msgs, [Msg::Brightness(Err(NO_MONITOR.into()))]);
    }

    /// Runs `serve_night` on `rx` in a scratch dir (with a `paused` file if given); returns the
    /// sunsetr calls and whether `paused` is still there. The dir is removed.
    fn night_serve(name: &str, paused: Option<&str>, rx: Receiver<In>) -> (Vec<String>, bool) {
        let dir = scratch(name);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(p) = paused {
            std::fs::write(dir.join("paused"), p).unwrap();
        }
        let calls = RefCell::new(Vec::new());
        let night = Night {
            sunsetr: &|argv| {
                calls.borrow_mut().push(argv.join(" "));
                Ok(String::new())
            },
            state: dir.clone(),
            config: dir.join("no-config"),
            place: dir.join("no-place"),
        };
        serve_night(rx, &|_| {}, &night);
        let still_paused = dir.join("paused").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        (calls.into_inner(), still_paused)
    }

    /// `night_serve` over an inbox that is already queued (one batch).
    fn night_run(name: &str, paused: Option<&str>, inbox: Vec<In>) -> (Vec<String>, bool) {
        let (tx, rx) = channel();
        inbox.into_iter().for_each(|i| tx.send(i).unwrap());
        night_serve(name, paused, rx)
    }

    fn state(preset: &str) -> In {
        In::Night(Some(State { preset: preset.into(), ..sunsetr::parse_event(NIGHT).unwrap() }))
    }

    #[test]
    fn night_makes_no_call_while_sunsetr_is_unreachable() {
        use sunsetr::Mode::On;
        let (calls, paused) = night_run("down", Some("warm"), vec![In::Mode(On), In::Warmth(3000), In::Pause(false), In::Quit]);
        assert!(calls.is_empty(), "{calls:?}");
        assert!(paused, "the restore is left to the bar");
    }

    #[test]
    fn night_double_click_does_not_toggle_back() {
        use sunsetr::Mode::On;
        let (calls, _) = night_run("twice", None, vec![state("default"), In::Mode(On), In::Mode(On), In::Quit]);
        assert_eq!(calls, ["sunsetr preset warm"]);
    }

    #[test]
    fn night_quit_still_sets_the_newest_warmth() {
        let (calls, _) = night_run("flush", None, vec![state("default"), In::Warmth(3000), In::Warmth(3500), In::Quit]);
        assert_eq!(calls, ["sunsetr set -t default night_temp=3500", "sunsetr set -t warm static_temp=3500"]);
    }

    #[test]
    fn night_warmth_drag_writes_the_other_target_once() {
        // Each step of a drag changes the screen; the target that is not showing is written once,
        // when the drag has settled.
        let (tx, rx) = channel();
        let feeder = std::thread::spawn(move || {
            tx.send(state("warm")).unwrap();
            for k in [3000, 3100, 3200] {
                tx.send(In::Warmth(k)).unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(SETTLE * 3);
            tx.send(In::Quit).unwrap();
        });
        let (calls, _) = night_serve("drag", None, rx);
        feeder.join().unwrap();
        let (on, night): (Vec<&String>, Vec<&String>) = calls.iter().partition(|c| c.contains("-t warm"));
        assert_eq!(on.last().unwrap().as_str(), "sunsetr set -t warm static_temp=3200");
        assert_eq!(night, ["sunsetr set -t default night_temp=3200"], "{calls:?}");
        assert_eq!(calls.last().unwrap(), "sunsetr set -t default night_temp=3200");
    }

    #[test]
    fn night_unticking_during_a_pause_restores_at_once() {
        let (calls, paused) = night_run("untick", Some("warm"), vec![state("day"), In::Pause(false), In::Quit]);
        assert_eq!(calls, ["sunsetr preset warm"]);
        assert!(!paused);
    }
}
