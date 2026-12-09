//! Audio worker: runs pactl commands off the UI thread and publishes snapshots.
use crate::pa::{parse_snapshot, Snapshot};
use eframe::egui;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    SinkVolume(String, u8), SinkMute(String, bool),
    SourceVolume(String, u8), SourceMute(String, bool),
    StreamVolume(u32, u8), StreamMute(u32, bool), MoveStream(u32, String),
    DefaultSink(String),      // also moves every stream
    DefaultSource(String),    // also moves every recording
    Profile(String, String),  // card, profile
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status { Loading, Ready(Snapshot), Unreachable }

fn v(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }

pub fn argvs(cmd: &Cmd, snap: &Snapshot) -> Vec<Vec<String>> {
    let b = |m: bool| if m { "1" } else { "0" };
    let out = |a: Vec<String>| vec![a];
    match cmd {
        Cmd::SinkVolume(n, p) => out(v(&["pactl", "set-sink-volume", n, &format!("{p}%")])),
        Cmd::SinkMute(n, m) => out(v(&["pactl", "set-sink-mute", n, b(*m)])),
        Cmd::SourceVolume(n, p) => out(v(&["pactl", "set-source-volume", n, &format!("{p}%")])),
        Cmd::SourceMute(n, m) => out(v(&["pactl", "set-source-mute", n, b(*m)])),
        Cmd::StreamVolume(i, p) => out(v(&["pactl", "set-sink-input-volume", &i.to_string(), &format!("{p}%")])),
        Cmd::StreamMute(i, m) => out(v(&["pactl", "set-sink-input-mute", &i.to_string(), b(*m)])),
        Cmd::MoveStream(i, s) => out(v(&["pactl", "move-sink-input", &i.to_string(), s])),
        Cmd::DefaultSink(s) => std::iter::once(v(&["pactl", "set-default-sink", s]))
            .chain(snap.streams.iter().map(|x| v(&["pactl", "move-sink-input", &x.index.to_string(), s])))
            .collect(),
        Cmd::DefaultSource(s) => std::iter::once(v(&["pactl", "set-default-source", s]))
            .chain(snap.recordings.iter().map(|i| v(&["pactl", "move-source-output", &i.to_string(), s])))
            .collect(),
        Cmd::Profile(c, p) => out(v(&["pactl", "set-card-profile", c, p])),
    }
}

/// Volume commands are keyed by target; the last value wins at the first one's position.
fn vol_key(c: &Cmd) -> Option<(u8, String)> {
    match c {
        Cmd::SinkVolume(n, _) => Some((0, n.clone())),
        Cmd::SourceVolume(n, _) => Some((1, n.clone())),
        Cmd::StreamVolume(i, _) => Some((2, i.to_string())),
        _ => None,
    }
}

pub fn coalesce(cmds: Vec<Cmd>) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = Vec::new();
    for c in cmds {
        match vol_key(&c).and_then(|k| out.iter().position(|o| vol_key(o).as_ref() == Some(&k))) {
            Some(i) => out[i] = c,
            None => out.push(c),
        }
    }
    out
}

/// After a profile switch renames the active sink, pick a sink on the same card.
pub fn default_after_profile(before: &Snapshot, after: &Snapshot, card: &str) -> Option<String> {
    let was = before.sinks.iter().find(|s| s.name == before.default_sink)?;
    if was.card.as_deref() != Some(card) || after.sinks.iter().any(|s| s.name == before.default_sink) {
        return None;
    }
    after.sinks.iter().find(|s| s.card.as_deref() == Some(card)).map(|s| s.name.clone())
}

pub fn is_relevant(l: &str) -> bool {
    ["sink ", "sink-input ", "source ", "source-output ", "card ", "server"]
        .iter()
        .any(|k| l.contains(&format!(" on {k}")))
}

fn pactl() -> Command {
    let mut c = Command::new("pactl");
    c.env("LC_MESSAGES", "C").env("LANGUAGE", "C");
    c
}

fn run(argvs: &[Vec<String>]) {
    for a in argvs {
        let _ = Command::new(&a[0]).args(&a[1..]).env("LC_MESSAGES", "C")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .status();
    }
}

fn out(args: &[&str]) -> Option<String> {
    let o = pactl().args(["-f", "json"]).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn refresh() -> Option<Snapshot> {
    let l = |k| out(&["list", k]);
    parse_snapshot(&out(&["info"])?, &l("sinks")?, &l("sources")?, &l("sink-inputs")?, &l("source-outputs")?, &l("cards")?).ok()
}

enum Msg { Cmd(Cmd), Event, Down }

struct Child(std::process::Child);
impl Drop for Child {
    fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}

fn subscribe(tx: Sender<Msg>) {
    std::thread::spawn(move || loop {
        let mut cmd = pactl();
        cmd.arg("subscribe").stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: prctl is async-signal-safe; the child dies with the panel.
        unsafe {
            cmd.pre_exec(|| { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM); Ok(()) });
        }
        if let Ok(mut child) = cmd.spawn() {
            let o = child.stdout.take();
            let _g = Child(child);
            if tx.send(Msg::Event).is_err() { return; } // resync after (re)connect
            for line in BufReader::new(o.unwrap()).lines().map_while(Result::ok) {
                if is_relevant(&line) && tx.send(Msg::Event).is_err() { return; }
            }
        }
        if tx.send(Msg::Down).is_err() { return; }
        std::thread::sleep(Duration::from_secs(5));
    });
}

pub fn spawn(ctx: egui::Context) -> (Sender<Cmd>, Receiver<Status>) {
    let (ctx_tx, cmd_rx) = channel::<Cmd>();
    let (st_tx, st_rx) = channel::<Status>();
    let (msg_tx, msg_rx) = channel::<Msg>();
    let fwd = msg_tx.clone();
    std::thread::spawn(move || {
        for c in cmd_rx { if fwd.send(Msg::Cmd(c)).is_err() { return; } }
    });
    subscribe(msg_tx);
    std::thread::spawn(move || {
        let publish = |s: Option<Snapshot>, last: &mut Snapshot| {
            let r = match s { Some(s) => { *last = s.clone(); Status::Ready(s) } None => Status::Unreachable };
            let ok = st_tx.send(r).is_ok();
            ctx.request_repaint();
            ok
        };
        let mut snap = Snapshot::default();
        let _ = st_tx.send(Status::Loading);
        if !publish(refresh(), &mut snap) { return; }
        while let Ok(first) = msg_rx.recv() {
            let msgs: Vec<Msg> = std::iter::once(first).chain(msg_rx.try_iter()).collect();
            let down = matches!(msgs.last(), Some(Msg::Down));
            let cmds = coalesce(msgs.into_iter().filter_map(|m| if let Msg::Cmd(c) = m { Some(c) } else { None }).collect());
            for c in &cmds { run(&argvs(c, &snap)); }
            let before = snap.clone();
            let fresh = if down { None } else { refresh() };
            let card = cmds.iter().rev().find_map(|c| if let Cmd::Profile(c, _) = c { Some(c) } else { None });
            let fix = fresh.as_ref().zip(card).and_then(|(f, c)| default_after_profile(&before, f, c));
            if let (Some(d), Some(f)) = (fix, &fresh) {
                run(&argvs(&Cmd::DefaultSink(d), f));
                if !publish(refresh(), &mut snap) { return; }
                continue;
            }
            if !publish(fresh, &mut snap) { return; }
        }
    });
    (ctx_tx, st_rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pa::{Device, Stream};

    fn stream(i: u32) -> Stream { Stream { index: i, label: String::new(), icon_key: String::new(), volume: 0, mute: false, sink: 0 } }
    fn dev(n: &str, card: &str) -> Device { Device { name: n.into(), card: Some(card.into()), ..Default::default() } }

    #[test] fn argv_table() {
        let s = Snapshot { streams: vec![stream(5), stream(9)], recordings: vec![3], ..Default::default() };
        assert_eq!(argvs(&Cmd::SinkVolume("A".into(), 57), &s), vec![v(&["pactl","set-sink-volume","A","57%"])]);
        assert_eq!(argvs(&Cmd::SinkMute("A".into(), true), &s), vec![v(&["pactl","set-sink-mute","A","1"])]);
        assert_eq!(argvs(&Cmd::SourceVolume("A".into(), 5), &s), vec![v(&["pactl","set-source-volume","A","5%"])]);
        assert_eq!(argvs(&Cmd::SourceMute("A".into(), false), &s), vec![v(&["pactl","set-source-mute","A","0"])]);
        assert_eq!(argvs(&Cmd::StreamVolume(5, 40), &s), vec![v(&["pactl","set-sink-input-volume","5","40%"])]);
        assert_eq!(argvs(&Cmd::StreamMute(5, true), &s), vec![v(&["pactl","set-sink-input-mute","5","1"])]);
        assert_eq!(argvs(&Cmd::MoveStream(5, "B".into()), &s), vec![v(&["pactl","move-sink-input","5","B"])]);
        assert_eq!(argvs(&Cmd::DefaultSink("B".into()), &s), vec![
            v(&["pactl","set-default-sink","B"]), v(&["pactl","move-sink-input","5","B"]), v(&["pactl","move-sink-input","9","B"])]);
        assert_eq!(argvs(&Cmd::DefaultSource("M".into()), &s), vec![
            v(&["pactl","set-default-source","M"]), v(&["pactl","move-source-output","3","M"])]);
        assert_eq!(argvs(&Cmd::Profile("C".into(), "p".into()), &s), vec![v(&["pactl","set-card-profile","C","p"])]);
    }
    #[test] fn coalesce_keeps_last_volume_per_target() {
        let c = coalesce(vec![Cmd::SinkVolume("A".into(),10), Cmd::StreamVolume(5,1), Cmd::SinkVolume("A".into(),30), Cmd::SinkMute("A".into(),true), Cmd::StreamVolume(5,2)]);
        assert_eq!(c, vec![Cmd::SinkVolume("A".into(),30), Cmd::StreamVolume(5,2), Cmd::SinkMute("A".into(),true)]);
    }
    #[test] fn profile_rename_reselects_default() {
        let before = Snapshot { default_sink: "x.analog".into(), sinks: vec![dev("x.analog", "C")], ..Default::default() };
        let after = Snapshot { default_sink: "other".into(), sinks: vec![dev("x.iec958", "C")], ..Default::default() };
        assert_eq!(default_after_profile(&before, &after, "C"), Some("x.iec958".into()));
        let off = Snapshot { default_sink: "o".into(), sinks: vec![dev("o", "D")], ..Default::default() };
        assert_eq!(default_after_profile(&off, &after, "C"), None);
        let same = Snapshot { default_sink: "x.analog".into(), sinks: vec![dev("x.analog", "C")], ..Default::default() };
        assert_eq!(default_after_profile(&before, &same, "C"), None);
    }
    #[test] fn relevant_events() {
        for l in ["Event 'change' on sink #68", "Event 'new' on sink-input #9", "Event 'remove' on source #3",
                  "Event 'new' on source-output #4", "Event 'change' on card #53", "Event 'change' on server #-1"] { assert!(is_relevant(l)); }
        assert!(!is_relevant("Event 'new' on client #9541"));
    }
    #[test] fn run_ignores_failed_command() { run(&[v(&["pactl","set-sink-volume","no-such-sink","5%"])]); }
    #[test] #[ignore] fn live_refresh() {
        let s = refresh().expect("pactl reachable");
        assert!(s.sinks.iter().any(|d| d.name == s.default_sink));
    }
}
