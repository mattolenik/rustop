//! Night light (sunsetr) goes neutral while a window is fullscreen, when the brightness panel's
//! "Off while an app is fullscreen" box is ticked. The panel owns the toggle file; the bar does
//! the watching because it already follows sway's window events.

use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(5);

/// Where things are; tests point it at a stub.
pub struct Env {
    pub sunsetr: PathBuf,
    /// sunsetr's event socket: no call is made unless something listens there.
    pub socket: PathBuf,
    /// `$XDG_STATE_HOME/brightness-panel`, shared with the panel: `pause-fullscreen` exists when
    /// the box is ticked; `paused` holds the preset to go back to while the bar holds the light off.
    pub state: PathBuf,
    /// This bar runs under a headless sway (the VNC desktop shares the runtime dir with the live
    /// one, and its windows must not steer the live screen).
    pub headless: bool,
}

impl Env {
    pub fn real() -> Env {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").unwrap_or_default();
        // sway's PATH has no ~/.local/bin, where sunsetr is installed.
        let sunsetr = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .chain([home.join(".local/bin")])
            .map(|d| d.join("sunsetr"))
            .find(|p| p.is_file())
            .unwrap_or_else(|| "sunsetr".into());
        Env {
            sunsetr,
            socket: var("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into()).join("sunsetr-events.sock"),
            state: var("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state")).join("brightness-panel"),
            headless: std::env::var_os("WLR_BACKENDS").is_some_and(|v| v == "headless"),
        }
    }
}

/// A name that is safe to hand to `sunsetr preset`.
fn valid(preset: &str) -> bool {
    (1..=64).contains(&preset.len()) && preset.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A window went fullscreen: the preset to remember, when the light is to be turned off.
pub fn enter(enabled: bool, active: &str) -> Option<&str> {
    (enabled && active != "day" && valid(active)).then_some(active)
}

/// Fullscreen ended: the preset to go back to, unless the mode was changed meanwhile.
pub fn restore<'a>(saved: &'a str, active: &str) -> Option<&'a str> {
    (active == "day" && saved != "day" && valid(saved)).then_some(saved)
}

/// The newest queued value, so a burst of fullscreen changes is acted on once.
pub fn latest(first: bool, rx: &mpsc::Receiver<bool>) -> bool {
    rx.try_iter().last().unwrap_or(first)
}

/// Runs `sunsetr args…`; stdout on success, None on failure or after 5 s.
// shortcut: reads stdout after exit, fine for sunsetr's few lines (below the pipe buffer).
fn call(env: &Env, args: &[&str]) -> Option<String> {
    let mut child =
        Command::new(&env.sunsetr).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let deadline = Instant::now() + LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Acts on a change of "a window is fullscreen" from `was` (None: first report) to `now`.
pub fn step(env: &Env, was: Option<bool>, now: bool) {
    let paused = env.state.join("paused");
    let entering = was == Some(false) && now;
    // Also at bar start, when a pause is on record and nothing is fullscreen any more.
    let leaving = !now && (was == Some(true) || (was.is_none() && paused.exists()));
    if !(entering || leaving) || env.headless || UnixStream::connect(&env.socket).is_err() {
        return;
    }
    let Some(out) = call(env, &["preset", "active"]) else { return };
    let active = out.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    if entering {
        let Some(save) = enter(env.state.join("pause-fullscreen").exists(), active) else { return };
        let tmp = env.state.join("paused.tmp");
        if std::fs::write(&tmp, save).and_then(|_| std::fs::rename(&tmp, &paused)).is_ok() {
            call(env, &["preset", "day"]);
        }
    } else if let Ok(saved) = std::fs::read_to_string(&paused) {
        let _ = std::fs::remove_file(&paused);
        if let Some(preset) = restore(saved.trim(), active) {
            // Never `preset X` when X is active (it would toggle back): `restore` requires "day" active.
            call(env, &["preset", preset]);
        }
    }
}

/// A restore is on record with nothing fullscreen: it could not be done yet (sunsetr was not up).
pub fn owed(env: &Env, now: bool) -> bool {
    !now && !env.headless && env.state.join("paused").exists()
}

/// The worker loop. An owed restore is retried every `poll` until sunsetr answers: at login sway
/// starts the bar and sunsetr together, and the bar's first report usually comes first.
// shortcut: with a `paused` file and no sunsetr at all this tries a socket connect every `poll`, forever; cap it if that ever shows up.
pub fn run(env: &Env, rx: mpsc::Receiver<bool>, poll: Duration) {
    let mut was = None;
    loop {
        let first = if was.is_some_and(|w| owed(env, w)) {
            match rx.recv_timeout(poll) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    step(env, None, false);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(v) => v,
                Err(_) => return,
            }
        };
        let now = latest(first, &rx);
        if was != Some(now) {
            step(env, was, now);
            was = Some(now);
        }
    }
}

/// Returns the sender for "a window on a visible workspace is fullscreen".
pub fn spawn_worker() -> mpsc::Sender<bool> {
    let (tx, rx) = mpsc::channel::<bool>();
    std::thread::spawn(move || run(&Env::real(), rx, Duration::from_secs(2)));
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    #[test]
    fn enter_saves_only_when_it_will_change_something() {
        assert_eq!(enter(true, "default"), Some("default"));
        assert_eq!(enter(true, "warm"), Some("warm"));
        assert_eq!(enter(true, "day"), None); // already neutral
        assert_eq!(enter(false, "warm"), None); // box not ticked
        assert_eq!(enter(true, ""), None);
    }

    #[test]
    fn restore_rejects_garbage() {
        assert_eq!(restore("warm", "day"), Some("warm"));
        assert_eq!(restore("default", "day"), Some("default"));
        assert_eq!(restore("warm", "default"), None); // the mode was changed meanwhile
        assert_eq!(restore("day", "day"), None);
        assert_eq!(restore("", "day"), None);
        assert_eq!(restore("x; rm -rf ~", "day"), None);
    }

    #[test]
    fn latest_wins() {
        let (tx, rx) = mpsc::channel();
        for b in [false, true, false] {
            tx.send(b).unwrap();
        }
        assert!(!latest(true, &rx)); // enter, leave, enter, leave: acts once, on "not fullscreen"
        assert!(latest(true, &rx)); // nothing queued: the first value stands
    }

    /// A directory with a stub `sunsetr` (logs its arguments, prints the `active` file for
    /// `preset active`), a listening event socket, and a state dir with the box ticked.
    struct Fixture {
        dir: PathBuf,
        env: Env,
        _socket: UnixListener,
    }

    impl Fixture {
        fn new(name: &str) -> Fixture {
            let dir = std::env::temp_dir().join(format!("statusbar-nightlight-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let state = dir.join("state");
            std::fs::create_dir_all(&state).unwrap();
            std::fs::write(state.join("pause-fullscreen"), "").unwrap();
            let stub = dir.join("sunsetr");
            let script = "#!/bin/sh\nd=$(dirname \"$0\")\necho \"$*\" >> \"$d/log\"\n[ \"$1 ${2:-}\" = 'preset active' ] && cat \"$d/active\"\nexit 0\n";
            std::fs::write(&stub, script).unwrap();
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Another test thread forking right now can hold the script open for writing (ETXTBSY).
            for _ in 0..100 {
                if Command::new(&stub).arg("warm-up").output().is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = std::fs::remove_file(dir.join("log"));
            let socket = UnixListener::bind(dir.join("sock")).unwrap();
            let env = Env { sunsetr: stub, socket: dir.join("sock"), state, headless: false };
            Fixture { dir, env, _socket: socket }
        }
        fn active(&self, preset: &str) {
            std::fs::write(self.dir.join("active"), format!("{preset}\n")).unwrap();
        }
        fn log(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.join("log")).unwrap_or_default().lines().map(str::to_string).collect()
        }
        fn paused(&self) -> Option<String> {
            std::fs::read_to_string(self.env.state.join("paused")).ok()
        }
    }

    #[test]
    fn step_pauses_and_restores_through_the_cli() {
        let f = Fixture::new("cycle");
        f.active("warm");
        step(&f.env, Some(false), true);
        assert_eq!(f.log().last().map(String::as_str), Some("preset day"));
        assert_eq!(f.paused().as_deref(), Some("warm"));

        f.active("day");
        step(&f.env, Some(true), false);
        assert_eq!(f.log().last().map(String::as_str), Some("preset warm"));
        assert_eq!(f.paused(), None);

        // The bar starts after a crash mid-pause.
        std::fs::write(f.env.state.join("paused"), "default").unwrap();
        step(&f.env, None, false);
        assert_eq!(f.log().last().map(String::as_str), Some("preset default"));
        assert_eq!(f.paused(), None);

        // The mode was changed by hand during the pause: it stands.
        f.active("default");
        std::fs::write(f.env.state.join("paused"), "warm").unwrap();
        let before = f.log().iter().filter(|l| *l != "preset active").count();
        step(&f.env, Some(true), false);
        assert_eq!(f.log().iter().filter(|l| *l != "preset active").count(), before);
        assert_eq!(f.paused(), None);
    }

    #[test]
    fn step_does_nothing_when_it_must_not() {
        // sunsetr is not running: no call at all.
        let f = Fixture::new("quiet");
        f.active("warm");
        let silent = Env { socket: f.dir.join("no-such-sock"), ..clone(&f.env) };
        step(&silent, Some(false), true);
        assert!(f.log().is_empty());
        assert_eq!(f.paused(), None);

        // The VNC sway's bar shares the runtime dir with the live one and must not steer it.
        let headless = Env { headless: true, ..clone(&f.env) };
        step(&headless, Some(false), true);
        assert!(f.log().is_empty());

        // Box not ticked: entering changes nothing.
        std::fs::remove_file(f.env.state.join("pause-fullscreen")).unwrap();
        step(&f.env, Some(false), true);
        assert!(!f.log().iter().any(|l| l == "preset day"));
        assert_eq!(f.paused(), None);

        // Nothing changed, or the first report with no pause on record.
        step(&f.env, None, true);
        step(&f.env, None, false);
        assert!(!f.log().iter().any(|l| l.starts_with("preset d")));
    }

    #[test]
    fn a_restore_owed_while_sunsetr_is_down_happens_when_it_comes_up() {
        // Login after a crash mid-pause: sway starts the bar and sunsetr together, and the bar's
        // first report can come before sunsetr listens.
        let f = Fixture::new("late");
        f.active("day");
        std::fs::write(f.env.state.join("paused"), "default").unwrap();
        let late = f.dir.join("late-sock");
        let env = Env { socket: late.clone(), ..clone(&f.env) };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run(&env, rx, Duration::from_millis(30)));
        tx.send(false).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert!(f.log().is_empty(), "no call while sunsetr is down");
        assert_eq!(f.paused().as_deref(), Some("default"), "the restore is still owed");
        let _listening = UnixListener::bind(&late).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(f.log().last().map(String::as_str), Some("preset default"));
        assert_eq!(f.paused(), None);
    }

    #[test]
    fn nothing_is_owed_without_a_pause_on_record_or_under_headless() {
        let f = Fixture::new("owed");
        assert!(!owed(&f.env, false));
        std::fs::write(f.env.state.join("paused"), "warm").unwrap();
        assert!(owed(&f.env, false));
        assert!(!owed(&f.env, true)); // still fullscreen
        assert!(!owed(&Env { headless: true, ..clone(&f.env) }, false));
    }

    fn clone(e: &Env) -> Env {
        Env { sunsetr: e.sunsetr.clone(), socket: e.socket.clone(), state: e.state.clone(), headless: e.headless }
    }
}
