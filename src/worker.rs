//! Slow work off the UI thread: one thread runs `ddcutil` and the `sunsetr` CLI, one follows
//! sunsetr's event socket.
use crate::run::run;
use crate::sunsetr::{self, State};
use crate::{ddc, pause};
use eframe::egui;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::Path;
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

enum In {
    Cmd(Cmd),
    Night(Option<State>),
}

fn serve(inbox: Receiver<In>, out: impl Fn(Msg)) {
    let dir = pause::dir();
    out(Msg::Pause(pause::enabled(&dir)));
    let config = || std::fs::read_to_string(sunsetr::config_path()).unwrap_or_default();
    out(Msg::Warmth(sunsetr::clamp_warmth(sunsetr::toml_number(&config(), "night_temp").unwrap_or(3300.0))));
    // Last (current, max) the monitor reported.
    let mut vcp = ddc::read().ok();
    out(Msg::Brightness(vcp.map(|(c, m)| ddc::percent(c, m)).ok_or_else(|| NO_MONITOR.to_string())));
    // The active preset; None while sunsetr is not reachable, and then no `sunsetr` call is made.
    let mut active: Option<String> = None;
    let mut synced = false;
    while let Ok(first) = inbox.recv() {
        let mut cmds = Vec::new();
        for item in std::iter::once(first).chain(inbox.try_iter()) {
            match item {
                In::Cmd(c) => cmds.push(c),
                In::Night(s) => active = s.map(|s| s.preset),
            }
        }
        if active.is_some() && !synced {
            // shortcut: the place is synced only when the panel opens, move this to weatherd if that is too rare
            synced = true;
            let place = std::fs::read_to_string(sunsetr::place_path()).unwrap_or_default();
            if let Some(argv) = location_argv(&place, &config())
                && let Err(e) = sunsetr_call(&argv)
            {
                out(Msg::Error(e));
            }
        }
        for cmd in coalesce(cmds) {
            match &cmd {
                Cmd::Brightness(pct) => {
                    vcp = vcp.or_else(|| ddc::read().ok());
                    let written = match vcp {
                        Some((_, max)) => ddc::write(ddc::raw_for(*pct, max)).and_then(|_| ddc::read()),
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
                Cmd::Pause(on) => {
                    if let Err(e) = pause::set_enabled(&dir, *on) {
                        out(Msg::Error(format!("fullscreen toggle: {e}")));
                    }
                    out(Msg::Pause(pause::enabled(&dir)));
                    // Unticked during a pause: bring the night light back now.
                    if let (false, Some(now)) = (*on, &active)
                        && let Some(saved) = pause::take_restore(&dir, now)
                    {
                        match sunsetr_call(&strings(&["sunsetr", "preset", &saved])) {
                            Ok(_) => active = Some(saved),
                            Err(e) => out(Msg::Error(e)),
                        }
                    }
                }
                Cmd::Mode(_) | Cmd::Warmth(_) => {
                    let Some(now) = active.clone() else { continue };
                    match argvs(&cmd, &now).iter().try_for_each(|a| sunsetr_call(a).map(drop)) {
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
    }
}

/// Starts the worker. Every `Msg` is followed by a repaint request.
pub fn spawn(ctx: egui::Context) -> (Sender<Cmd>, Receiver<Msg>) {
    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let (msg_tx, msg_rx) = channel::<Msg>();
    let (in_tx, in_rx) = channel::<In>();
    // Events go straight to the UI as well, so the night light shows while a slow DDC call runs.
    let (events, ui, repaint) = (in_tx.clone(), msg_tx.clone(), ctx.clone());
    std::thread::spawn(move || {
        follow(&sunsetr::socket_path(), |s| {
            let _ = events.send(In::Night(s.clone()));
            let _ = ui.send(Msg::Night(s));
            repaint.request_repaint();
        })
    });
    std::thread::spawn(move || {
        for c in cmd_rx {
            if in_tx.send(In::Cmd(c)).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        serve(in_rx, |m| {
            let _ = msg_tx.send(m);
            ctx.request_repaint();
        })
    });
    (cmd_tx, msg_rx)
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn follow_reports_loss_when_nothing_listens() {
        let mut seen = Vec::new();
        follow(&sock("absent"), |s| seen.push(s));
        assert_eq!(seen, vec![None]);
    }
}
