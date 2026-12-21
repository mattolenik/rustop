//! Slow work off the UI thread: one thread for `ddcutil`, one for the `sunsetr` CLI, one following
//! sunsetr's event socket.
use crate::run::run;
use crate::sunsetr::{self, State};
use crate::{ddc, pause};
use eframe::egui;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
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

/// Only the last `Brightness` and the last `Warmth` survive, each at its first position.
pub fn coalesce(cmds: Vec<Cmd>) -> Vec<Cmd> {
    let slider = |c: &Cmd| match c {
        Cmd::Brightness(_) => 1,
        Cmd::Warmth(_) => 2,
        _ => 0,
    };
    let mut out: Vec<Cmd> = Vec::new();
    for c in cmds {
        match out.iter().position(|o| slider(&c) != 0 && slider(o) == slider(&c)) {
            Some(i) => out[i] = c,
            None => out.push(c),
        }
    }
    out
}

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// The `sunsetr` calls for a command, given the active preset.
pub fn argvs(cmd: &Cmd, active: &str) -> Vec<Vec<String>> {
    match cmd {
        // `sunsetr preset X` when X is already active switches back to default.
        Cmd::Mode(m) if m.preset() != active => vec![strings(&["sunsetr", "preset", m.preset()])],
        // Always with -t: a bare `set` asks a question on the terminal when a preset is active.
        Cmd::Warmth(k) => vec![
            strings(&["sunsetr", "set", "-t", "default", &format!("night_temp={k}")]),
            strings(&["sunsetr", "set", "-t", "warm", &format!("static_temp={k}")]),
        ],
        _ => vec![],
    }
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

fn sunsetr_call(argv: &[String]) -> Result<String, String> {
    run(&argv.iter().map(String::as_str).collect::<Vec<_>>(), SUNSETR_LIMIT)
}

/// The backlight thread: reads once, then writes the newest value asked for. `None` in the inbox
/// is "quit": what was queued before it is still written.
fn serve_ddc(
    inbox: Receiver<Option<u32>>,
    out: &dyn Fn(Msg),
    read: &dyn Fn() -> Result<(u32, u32), String>,
    write: &dyn Fn(u32) -> Result<(), String>,
) {
    // Last (current, max) the monitor reported.
    let mut vcp = read().ok();
    out(Msg::Brightness(vcp.map(|(c, m)| ddc::percent(c, m)).ok_or_else(|| NO_MONITOR.to_string())));
    while let Ok(first) = inbox.recv() {
        let batch: Vec<Option<u32>> = std::iter::once(first).chain(inbox.try_iter()).collect();
        if let Some(pct) = batch.iter().rev().flatten().next() {
            vcp = vcp.or_else(|| read().ok());
            let written = match vcp {
                Some((_, max)) => write(ddc::raw_for(*pct, max)).and_then(|_| read()),
                None => Err(String::new()),
            };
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

enum In {
    Cmd(Cmd),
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
/// thread so a slow monitor never holds up the night light. After `In::Quit` it finishes the batch
/// and returns.
fn serve_night(inbox: Receiver<In>, out: &dyn Fn(Msg), n: &Night) {
    out(Msg::Pause(pause::enabled(&n.state)));
    let config = || std::fs::read_to_string(&n.config).unwrap_or_default();
    out(Msg::Warmth(sunsetr::clamp_warmth(sunsetr::toml_number(&config(), "night_temp").unwrap_or(3300.0))));
    // The active preset; None while sunsetr is not reachable, and then no `sunsetr` call is made.
    let mut active: Option<String> = None;
    let mut synced = false;
    while let Ok(first) = inbox.recv() {
        let (mut cmds, mut quit) = (Vec::new(), false);
        for item in std::iter::once(first).chain(inbox.try_iter()) {
            match item {
                In::Cmd(c) => cmds.push(c),
                In::Night(s) => active = s.map(|s| s.preset),
                In::Quit => quit = true,
            }
        }
        if active.is_some() && !synced {
            // shortcut: the place is synced only when the panel opens, move this to weatherd if that is too rare
            synced = true;
            let place = std::fs::read_to_string(&n.place).unwrap_or_default();
            if let Some(argv) = location_argv(&place, &config())
                && let Err(e) = (n.sunsetr)(&argv)
            {
                out(Msg::Error(e));
            }
        }
        for cmd in coalesce(cmds) {
            match &cmd {
                Cmd::Brightness(_) => {} // the backlight thread's
                Cmd::Pause(on) => {
                    if let Err(e) = pause::set_enabled(&n.state, *on) {
                        out(Msg::Error(format!("fullscreen toggle: {e}")));
                    }
                    out(Msg::Pause(pause::enabled(&n.state)));
                    // Unticked during a pause: bring the night light back now. While sunsetr is
                    // unreachable `paused` stays, and the bar restores when it can.
                    if let (false, Some(now)) = (*on, &active)
                        && let Some(saved) = pause::take_restore(&n.state, now)
                    {
                        match (n.sunsetr)(&strings(&["sunsetr", "preset", &saved])) {
                            Ok(_) => active = Some(saved),
                            Err(e) => out(Msg::Error(e)),
                        }
                    }
                }
                Cmd::Mode(_) | Cmd::Warmth(_) => {
                    let Some(now) = active.clone() else { continue };
                    match argvs(&cmd, &now).iter().try_for_each(|a| (n.sunsetr)(a).map(drop)) {
                        // Until the event arrives: a second click must not toggle the preset back.
                        Ok(()) => {
                            if let Cmd::Mode(m) = cmd {
                                active = Some(m.preset().into());
                            }
                        }
                        Err(e) => out(Msg::Error(e)),
                    }
                }
            }
        }
        if quit {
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
            other => self.night.send(In::Cmd(other)).map_err(drop),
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
    use std::cell::{Cell, RefCell};
    use std::io::Write;
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    const NIGHT: &str = include_str!("../dev/events/night.jsonl");

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn coalesce_keeps_latest_slider_values() {
        use Cmd::*;
        assert_eq!(
            coalesce(vec![Brightness(10), Warmth(3000), Brightness(20), Mode(sunsetr::Mode::On), Warmth(3100), Brightness(30)]),
            vec![Brightness(30), Warmth(3100), Mode(sunsetr::Mode::On)]
        );
        assert_eq!(coalesce(vec![Pause(true), Pause(false)]), vec![Pause(true), Pause(false)]);
    }

    #[test]
    fn argv_table() {
        use sunsetr::Mode::*;
        assert_eq!(argvs(&Cmd::Mode(On), "default"), vec![v(&["sunsetr", "preset", "warm"])]);
        assert_eq!(argvs(&Cmd::Mode(Auto), "day"), vec![v(&["sunsetr", "preset", "default"])]);
        assert!(argvs(&Cmd::Mode(On), "warm").is_empty()); // would toggle back to default
        assert!(argvs(&Cmd::Mode(Auto), "default").is_empty());
        assert_eq!(
            argvs(&Cmd::Warmth(3500), "day"),
            vec![
                v(&["sunsetr", "set", "-t", "default", "night_temp=3500"]),
                v(&["sunsetr", "set", "-t", "warm", "static_temp=3500"])
            ]
        );
        assert!(argvs(&Cmd::Brightness(50), "default").is_empty());
        assert!(argvs(&Cmd::Pause(true), "default").is_empty());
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

    fn sock(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("brightness-panel-test-{}-{name}.sock", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn follow_reports_state_then_loss() {
        let path = sock("follow");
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
        let _ = std::fs::remove_file(&path);
    }

    /// Runs `serve_ddc` over a queued inbox with a fake monitor at 75/100; returns (calls, messages).
    fn ddc_run(inbox: Vec<Option<u32>>, write_ok: bool) -> (Vec<String>, Vec<Msg>) {
        let (tx, rx) = channel();
        inbox.into_iter().for_each(|i| tx.send(i).unwrap());
        let (calls, msgs, level) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()), Cell::new(75));
        serve_ddc(
            rx,
            &|m| msgs.borrow_mut().push(m),
            &|| {
                calls.borrow_mut().push("read".to_string());
                Ok((level.get(), 100))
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
        let (calls, msgs) = ddc_run(vec![Some(10), Some(40), None], true);
        assert_eq!(calls, ["read", "write 40", "read"]);
        assert_eq!(msgs, [Msg::Brightness(Ok(75)), Msg::Brightness(Ok(40))]);
    }

    #[test]
    fn ddc_failed_write_reports_then_shows_the_last_value_read() {
        let (_, msgs) = ddc_run(vec![Some(40), None], false);
        assert_eq!(msgs, [Msg::Brightness(Ok(75)), Msg::Brightness(Err(NO_MONITOR.into())), Msg::Brightness(Ok(75))]);
    }

    /// Runs `serve_night` over a queued inbox in an empty temp dir; returns (sunsetr calls, state dir).
    fn night_run(name: &str, paused: Option<&str>, inbox: Vec<In>) -> (Vec<String>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("brightness-panel-test-{}-night-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(p) = paused {
            std::fs::write(dir.join("paused"), p).unwrap();
        }
        let (tx, rx) = channel();
        inbox.into_iter().for_each(|i| tx.send(i).unwrap());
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
        (calls.into_inner(), dir)
    }

    fn state(preset: &str) -> In {
        In::Night(Some(State { preset: preset.into(), ..sunsetr::parse_event(NIGHT).unwrap() }))
    }

    #[test]
    fn night_makes_no_call_while_sunsetr_is_unreachable() {
        use sunsetr::Mode::On;
        let (calls, _) = night_run("down", Some("warm"), vec![
            In::Cmd(Cmd::Mode(On)),
            In::Cmd(Cmd::Warmth(3000)),
            In::Cmd(Cmd::Pause(false)),
            In::Quit,
        ]);
        assert!(calls.is_empty(), "{calls:?}");
    }

    #[test]
    fn night_double_click_does_not_toggle_back() {
        use sunsetr::Mode::On;
        let (calls, _) = night_run("twice", None, vec![state("default"), In::Cmd(Cmd::Mode(On)), In::Cmd(Cmd::Mode(On)), In::Quit]);
        assert_eq!(calls, ["sunsetr preset warm"]);
    }

    #[test]
    fn night_quit_still_sets_the_newest_warmth() {
        let (calls, _) = night_run("flush", None, vec![state("default"), In::Cmd(Cmd::Warmth(3000)), In::Cmd(Cmd::Warmth(3500)), In::Quit]);
        assert_eq!(calls, ["sunsetr set -t default night_temp=3500", "sunsetr set -t warm static_temp=3500"]);
    }

    #[test]
    fn night_unticking_during_a_pause_restores_at_once() {
        let (calls, dir) = night_run("untick", Some("warm"), vec![state("day"), In::Cmd(Cmd::Pause(false)), In::Quit]);
        assert_eq!(calls, ["sunsetr preset warm"]);
        assert!(!dir.join("paused").exists());
    }

    #[test]
    fn follow_reports_loss_when_nothing_listens() {
        let mut seen = Vec::new();
        follow(&sock("absent"), |s| seen.push(s));
        assert_eq!(seen, vec![None]);
    }
}
