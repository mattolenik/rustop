//! The only writer of the choice and of the scheme in effect, served over a Unix socket.

use crate::choice::{self, Choice, Mode, choice_file, effective};
use crate::desktop::{Desktop, appearance};
use crate::export::{Export, update};
use crate::proto::{Info, Reply, Request, State};
use crate::sun::{self, Retries, Timer, Woke};
use rustop_common::{DEFAULT_ID, Palette, Scheme, point_at, read_id, scheme_file, schemes_in};
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_LINE: usize = 4096;
const NO_FOLDERS: &str = "other apps: no home or config folder";
/// Bounds how long weatherd can hold up readiness.
const WEATHERD_TIMEOUT: Duration = Duration::from_secs(2);

/// Held from reading the choice to writing it: one writer at a time, and `point_at` names its
/// temp link by pid, so concurrent writes in one process would collide.
static WRITING: Mutex<()> = Mutex::new(());

fn unix_now() -> i64 {
    // Not `libc::time`, which can still give the second before the one a timer fired at.
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The machine's offset from UTC at `now`; 0 if the time cannot be converted.
fn utc_offset(now: i64) -> i32 {
    // SAFETY: `tm` is plain data that `localtime_r` fills; both pointers outlive the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: as above. Without `tzset` a changed machine zone would go unnoticed.
    let failed = unsafe {
        libc::tzset();
        libc::localtime_r(&now, &mut tm).is_null()
    };
    if failed { 0 } else { tm.tm_gmtoff as i32 }
}

fn day_by_clock() -> bool {
    let now = unix_now();
    sun::is_day(now, sun::by_clock(now, utc_offset(now)).0)
}

/// What `c` puts into effect; its picks must name schemes in `all`, as `choice` ensures.
/// `apps_notes` stays empty: finding those out runs a command, which only a reply may wait for.
fn state_of(c: &Choice, all: &[Scheme], day: bool) -> State {
    let id = effective(c, day);
    let scheme = all.iter().find(|s| s.id == id).expect("picks are checked");
    State {
        light_id: c.light.clone(),
        dark_id: c.dark.clone(),
        mode: c.mode.as_str().into(),
        day: (c.mode == Mode::Auto).then_some(day),
        id: scheme.id.clone(),
        name: scheme.name.clone(),
        dark: scheme.is_dark(),
        apps: Some(c.apps),
        apps_notes: Vec::new(),
    }
}

/// What other toolkits' apps are to show with `scheme` in effect.
fn follow(c: &Choice, scheme: &Scheme) -> Option<Palette> {
    c.apps.then(|| Palette::from_scheme(scheme))
}

pub struct Daemon {
    /// The saved-choice file; the choice is beside it.
    saved: PathBuf,
    /// The folders of scheme files, a later one winning on id.
    dirs: Vec<PathBuf>,
    weatherd: PathBuf,
    /// The scheduler's latest answer, day or night. Changed only with `WRITING` held; `None`
    /// until auto needs one.
    day: Mutex<Option<bool>>,
    scheduler: Sender<Msg>,
    /// Set once the service is ready.
    desktop: OnceLock<Desktop>,
    /// `None` when there is no folder to export to.
    export: Option<Arc<Export>>,
}

enum Msg {
    /// Auto is about to begin: arm the timer and answer whether it is day.
    Day(Sender<bool>),
    /// The choice may have changed.
    Changed,
    /// The timer fired or the clock was set; either way everything is worked out again.
    Woke,
}

impl Daemon {
    /// Starts the scheduler, which waits `retry_every` between its questions at start-up.
    pub fn start(
        saved: PathBuf,
        dirs: Vec<PathBuf>,
        weatherd: PathBuf,
        retry_every: Duration,
        export: Option<Arc<Export>>,
    ) -> io::Result<Arc<Self>> {
        let timer = Arc::new(Timer::new()?);
        let (tx, rx) = channel();
        let daemon = Arc::new(Self {
            saved,
            dirs,
            weatherd,
            day: Mutex::new(None),
            scheduler: tx.clone(),
            desktop: OnceLock::new(),
            export,
        });
        // A channel cannot be waited on together with a timerfd, so this passes its wake-ups on.
        let waiting = timer.clone();
        std::thread::spawn(move || {
            loop {
                let (Woke::Fired | Woke::ClockChanged) = waiting.wait();
                if tx.send(Msg::Woke).is_err() {
                    return;
                }
            }
        });
        let scheduler = Scheduler {
            daemon: daemon.clone(),
            timer,
            armed: false,
            retries: Retries::new(retry_every),
            kept: None,
        };
        std::thread::spawn(move || scheduler.run(rx));
        Ok(daemon)
    }

    /// Migrates or repairs the choice and writes both files.
    pub fn ensure_valid(&self) -> Result<State, String> {
        self.apply(&schemes_in(&self.dirs), Ok)
    }

    /// Tells `desktop` the scheme the apps show now, and every later change.
    pub fn drive(&self, desktop: Desktop) {
        // Held so that no change falls between the two.
        let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let all = schemes_in(&self.dirs);
        let at = |id: &str| all.iter().find(|s| s.id == id);
        // Resolved as the apps do. It is not the scheme in effect if that could not be saved.
        let shown = read_id(&self.saved).as_deref().and_then(at);
        if let Some(scheme) = shown.or_else(|| at(DEFAULT_ID)) {
            desktop.publish(appearance(scheme), follow(&self.load(&all), scheme));
        }
        let _ = self.desktop.set(desktop);
    }

    fn day(&self) -> Option<bool> {
        *self.day.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns the day it replaced.
    fn set_day(&self, day: Option<bool>) -> Option<bool> {
        std::mem::replace(
            &mut *self.day.lock().unwrap_or_else(|e| e.into_inner()),
            day,
        )
    }

    fn load(&self, all: &[Scheme]) -> Choice {
        choice::load(&choice_file(&self.saved), &self.saved, all)
    }

    /// Saves the choice, writes the scheme in effect for the apps and tells the desktop; call
    /// with `WRITING` held. Every change goes through here.
    fn put_into_effect(&self, all: &[Scheme], c: &Choice, day: bool) -> Result<State, String> {
        let now = state_of(c, all, day);
        let failed = |path: &Path, e: io::Error| {
            let error = format!("write {}: {e}", path.display());
            eprintln!("themed: {error}");
            error
        };
        let choice_path = choice_file(&self.saved);
        choice::save(&choice_path, c).map_err(|e| failed(&choice_path, e))?;
        // Only the two compiled in can be without one, where `make install` never ran.
        let file = scheme_file(&self.dirs, &now.id).ok_or_else(|| {
            let error = format!("no file for the scheme \"{}\" in {:?}", now.id, self.dirs);
            eprintln!("themed: {error}");
            error
        })?;
        // Pointed again even when unchanged: that is how the apps and the picker hear of a change.
        point_at(&self.saved, &file).map_err(|e| failed(&self.saved, e))?;
        if let Some(desktop) = self.desktop.get()
            && let Some(scheme) = all.iter().find(|s| s.id == now.id)
        {
            desktop.publish(appearance(scheme), follow(c, scheme));
        }
        Ok(now)
    }

    /// Loads the choice, applies `change` to it and puts the result into effect.
    fn apply(
        &self,
        all: &[Scheme],
        change: impl Fn(Choice) -> Result<Choice, String>,
    ) -> Result<State, String> {
        let mut asked = None;
        let done = loop {
            let guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
            let new = match change(self.load(all)) {
                Ok(new) => new,
                Err(e) => break Err(e),
            };
            if new.mode == Mode::Auto && self.day().is_none() {
                let Some(day) = asked else {
                    // Before anything is written, so that auto never begins with the wrong scheme.
                    drop(guard);
                    asked = Some(self.ask_day());
                    continue;
                };
                self.set_day(Some(day));
            }
            let day = self.day().unwrap_or_default();
            break self.put_into_effect(all, &new, day);
        };
        // Also after a failure: the timer may have been armed for an auto that did not begin.
        let _ = self.scheduler.send(Msg::Changed);
        done
    }

    /// Waits for weatherd, for a bounded time; never call it with `WRITING` held.
    fn ask_day(&self) -> bool {
        let (tx, rx) = channel();
        let _ = self.scheduler.send(Msg::Day(tx));
        rx.recv().unwrap_or_else(|_| day_by_clock())
    }

    /// Whether the mode is auto; if not, the day is forgotten.
    fn in_auto(&self) -> bool {
        let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let auto = self.load(&schemes_in(&self.dirs)).mode == Mode::Auto;
        if !auto {
            self.set_day(None);
        }
        auto
    }

    /// Switches to the scheme for `day` if the mode is still auto and that is a change.
    fn switch(&self, day: bool) {
        let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let all = schemes_in(&self.dirs);
        let c = self.load(&all);
        if c.mode == Mode::Auto && self.set_day(Some(day)) != Some(day) {
            // A failure is logged there; the next change writes again.
            let _ = self.put_into_effect(&all, &c, day);
        }
    }
}

/// Decides day or night in auto, and sleeps until that changes. Only it talks to weatherd.
struct Scheduler {
    daemon: Arc<Daemon>,
    timer: Arc<Timer>,
    armed: bool,
    retries: Retries,
    /// Weatherd's last usable reply, for when it is away.
    kept: Option<String>,
}

impl Scheduler {
    fn run(mut self, inbox: Receiver<Msg>) {
        loop {
            let msg = match self.retries.at {
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => inbox.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match msg {
                Ok(Msg::Day(reply)) => {
                    let _ = reply.send(self.look());
                }
                Ok(Msg::Changed) if self.armed && self.daemon.in_auto() => {}
                Ok(Msg::Changed | Msg::Woke) | Err(RecvTimeoutError::Timeout) => {
                    self.evaluate();
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn evaluate(&mut self) {
        if self.daemon.in_auto() {
            let day = self.look();
            self.daemon.switch(day);
            return;
        }
        self.retries.stop();
        self.armed = false;
        if let Err(e) = self.timer.disarm() {
            eprintln!("themed: disarm the timer: {e}");
        }
    }

    /// Whether it is day, from weatherd, its last usable reply or the clock; arms the timer for
    /// the next change.
    fn look(&mut self) -> bool {
        let reply = sun::ask(&self.daemon.weatherd, WEATHERD_TIMEOUT).unwrap_or_default();
        loop {
            let now = unix_now();
            let known = sun::newest(&mut self.kept, &reply, now);
            let (today, tomorrow) = known.unwrap_or_else(|| sun::by_clock(now, utc_offset(now)));
            let armed = self.timer.arm(sun::next_change(now, today, tomorrow));
            if let Err(e) = &armed {
                if e.raw_os_error() == Some(libc::ECANCELED) {
                    // The clock was set, perhaps after `now` was read.
                    continue;
                }
                eprintln!("themed: arm the timer: {e}");
            }
            self.armed = armed.is_ok();
            self.retries.asked(known.is_some(), Instant::now());
            return sun::is_day(now, today);
        }
    }
}

pub fn serve(listener: UnixListener, daemon: Arc<Daemon>) {
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let daemon = daemon.clone();
                std::thread::spawn(move || answer(stream, &daemon));
            }
            Err(e) => {
                eprintln!("themed: accept: {e}");
                // Out of descriptors, `accept` fails at once until one is closed.
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn answer(stream: UnixStream, daemon: &Daemon) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    let read = BufReader::new(&stream)
        .take(MAX_LINE as u64 + 1)
        .read_line(&mut line);
    let reply = match read {
        Err(e) => Reply::Error(format!("bad request: {e}")),
        Ok(_) if line.trim_end_matches('\n').len() > MAX_LINE => {
            Reply::Error("request too long".into())
        }
        Ok(_) => match Request::parse(&line) {
            Ok(req) => handle(req, daemon),
            Err(e) => Reply::Error(format!("bad request: {e}")),
        },
    };
    let _ = (&stream).write_all(format!("{}\n", reply.to_value()).as_bytes());
}

fn info(s: &Scheme) -> Info {
    Info {
        id: s.id.clone(),
        name: s.name.clone(),
        dark: s.is_dark(),
    }
}

fn handle(req: Request, daemon: &Daemon) -> Reply {
    let all = schemes_in(&daemon.dirs);
    let applied = match req {
        Request::List => return Reply::Schemes(all.iter().map(info).collect()),
        Request::Get => {
            // Without an answer in auto, the choice file was edited by hand.
            let day = daemon.day().unwrap_or_else(day_by_clock);
            Ok(state_of(&daemon.load(&all), &all, day))
        }
        Request::Set(id) => daemon.apply(&all, |c| choice::from_scheme(&c, &id, &all)),
        Request::Choose {
            apps: Some(true), ..
        } if daemon.export.is_none() => Err(NO_FOLDERS.into()),
        Request::Choose {
            light,
            dark,
            mode,
            apps,
        } => daemon.apply(&all, |c| {
            let (light, dark) = (light.as_deref(), dark.as_deref());
            choice::changed(&c, light, dark, mode.as_deref(), apps, &all)
        }),
    };
    match applied {
        Ok(mut state) => {
            if state.apps == Some(true) {
                state.apps_notes = match &daemon.export {
                    Some(export) => update::unavailable(&export.paths, &*export.tools),
                    None => vec![NO_FOLDERS.into()],
                };
            }
            Reply::Current(state)
        }
        Err(e) => Reply::Error(e),
    }
}

/// Tells systemd the service is up; does nothing outside a `Type=notify` unit.
pub fn notify_ready() {
    if let Some(path) = std::env::var_os("NOTIFY_SOCKET")
        && let Err(e) = notify_ready_to(&path)
    {
        eprintln!("themed: notify: {e}");
    }
}

/// A leading `@` names an abstract socket.
fn notify_ready_to(path: &OsStr) -> io::Result<()> {
    let addr = match path.as_bytes().strip_prefix(b"@") {
        Some(name) => SocketAddr::from_abstract_name(name)?,
        None => SocketAddr::from_pathname(path)?,
    };
    UnixDatagram::unbound()?.send_to_addr(b"READY=1", &addr)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Reply, Request, request_at};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// Short, because socket paths are limited to about 107 bytes.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("td-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn state(&self) -> PathBuf {
            self.0.join("state/theme")
        }
        /// The checkout's schemes, and a user folder that is never created.
        fn dirs(&self) -> Vec<PathBuf> {
            let installed = concat!(env!("CARGO_MANIFEST_DIR"), "/../rustop-common/schemes");
            vec![installed.into(), self.0.join("no-user-schemes")]
        }
        fn daemon(&self) -> Arc<Daemon> {
            let weatherd = self.0.join("w");
            let retry_every = Duration::from_millis(100);
            Daemon::start(self.state(), self.dirs(), weatherd, retry_every, None).unwrap()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn served(name: &str) -> (Temp, PathBuf) {
        let dir = Temp::new(name);
        let sock = dir.0.join("s");
        let listener = UnixListener::bind(&sock).unwrap();
        let daemon = dir.daemon();
        daemon.ensure_valid().unwrap();
        std::thread::spawn(move || serve(listener, daemon));
        (dir, sock)
    }

    fn current(sock: &std::path::Path, req: Request) -> (String, bool) {
        match request_at(sock, &req).unwrap() {
            Reply::Current(i) => (i.id, i.dark),
            other => panic!("{other:?}"),
        }
    }

    fn raw(sock: &std::path::Path, bytes: &[u8]) -> String {
        let mut s = UnixStream::connect(sock).unwrap();
        s.write_all(bytes).unwrap();
        let mut reply = String::new();
        BufReader::new(&s).read_line(&mut reply).unwrap();
        match Reply::from_value(&serde_json::from_str(&reply).unwrap()) {
            Some(Reply::Error(e)) => e,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn repairs_missing_empty_and_unknown() {
        let dir = Temp::new("repair");
        let link = dir.state();
        let states: [fn(&Path); 3] = [
            |_| (),
            // What versions before the link left there. Written to as it is, the link would
            // pass the text on to the scheme's file.
            |link| {
                std::fs::remove_file(link).unwrap();
                std::fs::write(link, "twilight\n").unwrap();
            },
            |link| point_at(link, Path::new("/nonexistent/no-such.yaml")).unwrap(),
        ];
        for before in states {
            before(&link);
            assert_eq!(dir.daemon().ensure_valid().unwrap().id, DEFAULT_ID);
            assert_eq!(read_id(&dir.state()).as_deref(), Some(DEFAULT_ID));
        }
    }

    #[test]
    fn keeps_a_valid_saved_scheme() {
        let dir = Temp::new("valid");
        point_at(&dir.state(), &dir.dirs()[0].join("twilight.yaml")).unwrap();
        assert_eq!(dir.daemon().ensure_valid().unwrap().id, "twilight");
        assert_eq!(read_id(&dir.state()).as_deref(), Some("twilight"));
    }

    /// Sun times that make it the opposite of what the machine's clock says.
    fn against_the_clock() -> String {
        // 2026-12-22 as if it were UTC; the offset moves noon or midnight to now.
        let hour = if day_by_clock() { 0 } else { 12 };
        let day = |date: &str| {
            serde_json::json!({
                "date": date, "sunrise": format!("{date}T07:54"), "sunset": format!("{date}T16:20"),
            })
        };
        serde_json::json!({"ok": true, "forecast": {
            "utc_offset_seconds": 1_797_897_600 + hour * 3600 - unix_now(),
            "daily": [day("2026-12-22"), day("2026-12-23")],
        }})
        .to_string()
    }

    /// Weatherd has no sun times for the first `failures` requests; returns the request count.
    fn weatherd(dir: &Temp, failures: usize) -> Arc<AtomicUsize> {
        let listener = UnixListener::bind(dir.0.join("w")).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let asked = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                BufReader::new(&stream)
                    .read_line(&mut String::new())
                    .unwrap();
                let reply = if asked.fetch_add(1, Ordering::SeqCst) < failures {
                    r#"{"ok":false,"error":"restoring \"Portland\""}"#.into()
                } else {
                    against_the_clock()
                };
                let _ = writeln!(stream, "{reply}");
            }
        });
        count
    }

    fn saved_auto(dir: &Temp) {
        std::fs::create_dir_all(dir.0.join("state")).unwrap();
        std::fs::write(choice_file(&dir.state()), r#"{"mode":"auto"}"#).unwrap();
    }

    #[test]
    fn a_late_weatherd_corrects_the_clock() {
        let dir = Temp::new("late");
        saved_auto(&dir);
        let asked = weatherd(&dir, 2);
        let daemon = dir.daemon();
        let by_clock = day_by_clock();
        let first = daemon.ensure_valid().unwrap();
        assert_eq!((first.day, first.dark), (Some(by_clock), !by_clock));
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert_eq!(daemon.day(), Some(!by_clock));
        assert_ne!(read_id(&dir.state()), Some(first.id));
    }

    #[test]
    fn retries_are_bounded_and_end_with_auto() {
        let dir = Temp::new("bounded");
        saved_auto(&dir);
        let asked = weatherd(&dir, usize::MAX);
        dir.daemon().ensure_valid().unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(asked.load(Ordering::SeqCst), 6);

        let dir = Temp::new("ended");
        saved_auto(&dir);
        let asked = weatherd(&dir, usize::MAX);
        let daemon = dir.daemon();
        let dark =
            |c| choice::changed(&c, None, None, Some("dark"), None, &schemes_in(&dir.dirs()));
        daemon.ensure_valid().unwrap();
        daemon.apply(&schemes_in(&dir.dirs()), dark).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert_eq!(daemon.day(), None);
    }

    #[test]
    fn a_hand_edit_to_auto_still_reports_a_day() {
        let (dir, sock) = served("edit");
        std::fs::write(choice_file(&dir.state()), r#"{"mode":"auto"}"#).unwrap();
        let Reply::Current(got) = request_at(&sock, &Request::Get).unwrap() else {
            panic!()
        };
        assert_eq!((got.mode.as_str(), got.day), ("auto", Some(!got.dark)));
    }

    #[test]
    fn get_set_list_round_trip() {
        let (dir, sock) = served("round");
        assert_eq!(current(&sock, Request::Get), (DEFAULT_ID.into(), true));
        let light = ("solarized-light".into(), false);
        assert_eq!(
            current(&sock, Request::Set("solarized-light".into())),
            light
        );
        assert_eq!(read_id(&dir.state()).as_deref(), Some("solarized-light"));
        assert_eq!(current(&sock, Request::Get), light);
        let Reply::Schemes(all) = request_at(&sock, &Request::List).unwrap() else {
            panic!()
        };
        assert_eq!(all.len(), rustop_common::BUILTIN.len());
        assert!(all.iter().any(|i| i.id == "twilight"));
    }

    #[test]
    fn concurrent_chooses_never_mix() {
        let (dir, sock) = served("many");
        let wanted = [
            ("solarized-light", "twilight", "light", "solarized-light"),
            (
                "atelier-cave-light",
                "solarized-dark",
                "dark",
                "solarized-dark",
            ),
        ];
        for _ in 0..20 {
            std::thread::scope(|s| {
                for (light, dark, mode, effective) in wanted {
                    let sock = &sock;
                    s.spawn(move || {
                        for _ in 0..10 {
                            let req = Request::Choose {
                                light: Some(light.into()),
                                dark: Some(dark.into()),
                                mode: Some(mode.into()),
                                apps: None,
                            };
                            assert_eq!(current(sock, req).0, effective);
                        }
                    });
                }
            });
            let text = std::fs::read(choice_file(&dir.state())).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&text).unwrap();
            let saved = read_id(&dir.state()).unwrap();
            let got = (&v["light"], &v["dark"], &v["mode"], saved.as_str());
            assert!(
                wanted
                    .iter()
                    .any(|w| got == (&w.0.into(), &w.1.into(), &w.2.into(), w.3)),
                "{got:?}"
            );
        }
    }

    #[test]
    fn unknown_id_changes_nothing() {
        let (dir, sock) = served("unknown");
        assert_eq!(
            request_at(&sock, &Request::Set("nope".into())).unwrap(),
            Reply::Error("no scheme \"nope\"".into())
        );
        assert_eq!(read_id(&dir.state()).as_deref(), Some(DEFAULT_ID));
    }

    #[test]
    fn apps_cannot_be_turned_on_without_folders() {
        let (dir, sock) = served("no-folders");
        let choose = |apps| {
            let req = Request::Choose {
                light: None,
                dark: None,
                mode: Some("light".into()),
                apps: Some(apps),
            };
            request_at(&sock, &req).unwrap()
        };
        let refused = Reply::Error("other apps: no home or config folder".into());
        assert_eq!(choose(true), refused);
        assert_eq!(read_id(&dir.state()).as_deref(), Some(DEFAULT_ID));
        assert!(matches!(choose(false), Reply::Current(s) if s.apps == Some(false) && !s.dark));
    }

    #[test]
    fn bad_and_oversized_requests() {
        let (_dir, sock) = served("bad");
        assert!(raw(&sock, b"hello\n").starts_with("bad request: "));
        assert!(raw(&sock, b"{\"get\":\"current\",\"x\":1}\n").starts_with("bad request: "));
        assert_eq!(raw(&sock, &[b'a'; 5000]), "request too long");
    }

    #[test]
    fn silent_client_does_not_block_others() {
        let (_dir, sock) = served("silent");
        let _silent = UnixStream::connect(&sock).unwrap();
        let start = Instant::now();
        current(&sock, Request::Get);
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn ready_is_sent_after_bind() {
        let dir = Temp::new("ready");
        let path = dir.0.join("notify");
        let got = |socket: UnixDatagram| {
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut buf = [0; 64];
            let n = socket.recv(&mut buf).unwrap();
            buf[..n].to_vec()
        };
        let file = UnixDatagram::bind(&path).unwrap();
        notify_ready_to(path.as_os_str()).unwrap();
        assert_eq!(got(file), b"READY=1");

        use std::os::linux::net::SocketAddrExt;
        let name = format!("themed-test-{}", std::process::id());
        let addr = std::os::unix::net::SocketAddr::from_abstract_name(&name).unwrap();
        let abstract_socket = UnixDatagram::bind_addr(&addr).unwrap();
        notify_ready_to(format!("@{name}").as_ref()).unwrap();
        assert_eq!(got(abstract_socket), b"READY=1");
    }
}
