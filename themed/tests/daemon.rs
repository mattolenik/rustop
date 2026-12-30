mod bus;

use bus::Bus;
use rustop_common::sway_settings::{Values, accent_commands, border_commands};
use rustop_common::{BUILTIN, DEFAULT_ID, parse, windows};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use themed::desktop::appearance;
use themed::proto::{Reply, Request, State, request_at};
use zbus::blocking::connection::{Builder, Connection};
use zbus::zvariant::{OwnedValue, Value};

const COLOR_SCHEME: &str = "gsettings set org.gnome.desktop.interface color-scheme";
/// Answers what the export reads, in GVariant text.
const GSETTINGS: &str = r#"case "$*" in
"get org.gnome.desktop.interface gtk-theme") echo "'Materia'" ;;
"get org.gnome.desktop.interface icon-theme") echo "'breeze'" ;;
"get org.gnome.desktop.interface font-name") echo "'Noto Sans  10'" ;;
"get org.gnome.desktop.a11y.interface high-contrast") echo false ;;
esac
"#;
/// As the real tool: names the scheme in `kdeglobals`.
const PLASMA_APPLY: &str = r#"/bin/mkdir -p "$XDG_CONFIG_HOME"
printf '[General]\nColorScheme=%s\n' "$1" > "$XDG_CONFIG_HOME/kdeglobals"
"#;

/// A scratch directory, a fake systemd notify socket and every daemon started in it.
struct Rig {
    dir: PathBuf,
    notify: UnixDatagram,
    children: Vec<Child>,
    /// `TZ` for the daemons; the machine's zone when `None`.
    tz: Option<String>,
    /// The session bus for the daemons: a private one, or by default none.
    bus: String,
    /// `SWAYSOCK` for the daemons, as in a sway session.
    sway: Option<PathBuf>,
}

impl Rig {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ti-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let sha1sum = std::env::split_paths(&inherited)
            .map(|folder| folder.join("sha1sum"))
            .find(|file| file.exists())
            .expect("these tests need `sha1sum` on PATH");
        std::os::unix::fs::symlink(sha1sum, dir.join("bin/sha1sum")).unwrap();
        // The schemes, where `make install` puts them.
        let schemes = concat!(env!("CARGO_MANIFEST_DIR"), "/../rustop-common/schemes");
        std::fs::create_dir_all(dir.join("data/rustop")).unwrap();
        std::os::unix::fs::symlink(schemes, dir.join("data/rustop/themes")).unwrap();
        let notify = UnixDatagram::bind(dir.join("notify")).unwrap();
        notify
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let rig = Self {
            dir,
            notify,
            children: Vec::new(),
            tz: None,
            bus: "unix:path=/nonexistent".into(),
            sway: None,
        };
        rig.stub("gsettings", GSETTINGS);
        // Without a `SWAYSOCK` line the desktop's name alone makes it a sway session.
        rig.stub("systemctl", "echo XDG_CURRENT_DESKTOP=sway\n");
        rig.stub("plasma-apply-colorscheme", PLASMA_APPLY);
        rig
    }

    /// Puts a script named `program` where the daemons look for programs. It records its name
    /// and arguments, then does `body`.
    fn stub(&self, program: &str, body: &str) {
        let file = self.dir.join("bin").join(program);
        let log = self.dir.join("commands.log");
        let script = format!(
            "#!/bin/sh\necho \"{program} $*\" >> '{}'\n{body}",
            log.display()
        );
        std::fs::write(&file, script).unwrap();
        chmod(&file, 0o755).unwrap();
    }

    /// Every command the daemons ran, a line each.
    fn commands(&self) -> String {
        std::fs::read_to_string(self.dir.join("commands.log")).unwrap_or_default()
    }

    /// A Breeze GTK theme for the daemons, whatever this machine has.
    fn install_breeze(&self) {
        std::fs::create_dir_all(self.dir.join("data/themes/Breeze/gtk-3.0")).unwrap();
    }

    fn save_choice(&self, json: &str) {
        std::fs::create_dir_all(self.dir.join("state/rustop")).unwrap();
        std::fs::write(self.dir.join("state/rustop/choice"), json).unwrap();
    }

    fn config(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join("config").join(file)).unwrap_or_default()
    }

    fn start(&mut self) -> &mut Child {
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.log())
            .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_themed"))
            .env_clear()
            // Only the stubs: the real tools would change the live desktop.
            .env("PATH", self.dir.join("bin"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus)
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("XDG_STATE_HOME", self.dir.join("state"))
            .env("XDG_CONFIG_HOME", self.dir.join("config"))
            .env("XDG_DATA_HOME", self.dir.join("data"))
            .env("XDG_CACHE_HOME", self.dir.join("cache"))
            .env("HOME", self.dir.join("home"))
            .env("NOTIFY_SOCKET", self.dir.join("notify"))
            .envs(self.tz.iter().map(|tz| ("TZ", tz)))
            .envs(self.sway.iter().map(|socket| ("SWAYSOCK", socket)))
            .stderr(log)
            .spawn()
            .unwrap();
        self.children.push(child);
        self.children.last_mut().unwrap()
    }

    /// Starts `themed` once more, with the same scratch environment, and waits for its end.
    fn start_again(&mut self) -> ExitStatus {
        let second = self.start();
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = second.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < end, "second instance still running");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// What the daemons wrote to stderr.
    fn log(&self) -> PathBuf {
        self.dir.join("stderr.log")
    }

    /// Waits until the daemons have set `color-scheme` to exactly these values, in order, and
    /// run no other command.
    fn gsettings_ran(&self, values: &[&str]) {
        let line = |v| format!("{COLOR_SCHEME} {v}\n");
        let want: String = values.iter().map(line).collect();
        eventually(Duration::from_secs(2), &want, || self.commands() == want);
    }

    /// A fake weatherd that answers every request with the current text of what it returns.
    fn weatherd(&self, reply: String) -> Arc<Mutex<String>> {
        let listener = UnixListener::bind(self.dir.join("weatherd.sock")).unwrap();
        let reply = Arc::new(Mutex::new(reply));
        let current = reply.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                assert_eq!(line, "{\"get\":\"watched\"}\n");
                let _ = writeln!(stream, "{}", current.lock().unwrap());
            }
        });
        reply
    }

    /// Seconds until the daemon's one timer fires, from the kernel; `None` when it is disarmed.
    fn timer_left(&self) -> Option<i64> {
        self.timer_on(libc::CLOCK_REALTIME)
    }

    /// The same for the one timer on `clock`; zbus's event loop has one on `CLOCK_MONOTONIC`.
    fn timer_on(&self, clock: i32) -> Option<i64> {
        let dir = format!("/proc/{}/fdinfo", self.children[0].id());
        let timers: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|f| std::fs::read_to_string(f.unwrap().path()).ok())
            .filter(|info| info.contains(&format!("clockid: {clock}\n")))
            .collect();
        assert_eq!(timers.len(), 1);
        let (_, left) = timers[0].split_once("it_value: (").unwrap();
        let left = left.split_once(')').unwrap().0;
        (left != "0, 0").then(|| left.split_once(',').unwrap().0.parse().unwrap())
    }

    fn timer_armed(&self) -> bool {
        self.timer_left().is_some()
    }

    /// Nanoseconds of CPU used by each of the daemon's threads.
    fn cpu(&self) -> BTreeMap<String, String> {
        std::fs::read_dir(format!("/proc/{}/task", self.children[0].id()))
            .unwrap()
            .map(|task| {
                let path = task.unwrap().path().join("schedstat");
                let used = std::fs::read_to_string(&path).unwrap();
                let used = used.split(' ').next().unwrap().to_owned();
                (path.display().to_string(), used)
            })
            .collect()
    }

    fn wait_ready(&self) {
        let mut buf = [0; 64];
        let n = self.notify.recv(&mut buf).expect("no READY=1");
        assert_eq!(&buf[..n], b"READY=1");
    }

    fn assert_answers(&self) {
        self.current(Request::Get);
    }

    fn request(&self, req: Request) -> Reply {
        request_at(&self.dir.join("themed.sock"), &req).unwrap()
    }

    fn current(&self, req: Request) -> State {
        match self.request(req) {
            Reply::Current(state) => state,
            other => panic!("{other:?}"),
        }
    }

    /// The id of the scheme the theme link names, and the link's inode: pointing it again
    /// changes the inode.
    fn saved(&self) -> (String, u64) {
        let path = self.dir.join("state/rustop/theme");
        let inode = std::fs::symlink_metadata(&path).unwrap().ino();
        (rustop_common::read_id(&path).unwrap(), inode)
    }
}

fn chmod(path: &Path, mode: u32) -> std::io::Result<()> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

impl Drop for Rig {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        if std::thread::panicking() {
            eprint!(
                "{}",
                std::fs::read_to_string(self.log()).unwrap_or_default()
            );
        }
        let _ = chmod(&self.dir.join("state/rustop"), 0o755);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn starts_ready_and_valid() {
    let mut rig = Rig::new("ready");
    rig.start();
    rig.wait_ready();
    let link = std::fs::read_link(rig.dir.join("state/rustop/theme")).unwrap();
    let file = rig.dir.join("data/rustop/themes/gruvbox-dark-medium.yaml");
    assert_eq!(link, file);
    rig.assert_answers();
    let mode = std::fs::metadata(rig.dir.join("themed.sock")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
}

#[test]
fn stale_socket_is_replaced() {
    let mut rig = Rig::new("stale");
    std::fs::write(rig.dir.join("themed.sock"), "").unwrap();
    assert!(UnixStream::connect(rig.dir.join("themed.sock")).is_err());
    rig.start();
    rig.wait_ready();
    rig.assert_answers();
}

#[test]
fn second_instance_exits_zero() {
    let mut rig = Rig::new("second");
    rig.start();
    rig.wait_ready();
    let status = rig.start_again();
    assert!(status.success(), "{status}");
    rig.assert_answers();
}

#[test]
fn a_second_start_asks_the_running_one_to_publish_again() {
    let mut rig = Rig::new("again");
    rig.install_breeze();
    // As at a login: systemd learns of the session only after it has started `themed`.
    let marker = rig.dir.join("session-is-up");
    let body = format!(
        "if [ -e '{}' ]; then echo XDG_CURRENT_DESKTOP=sway; fi\n",
        marker.display()
    );
    rig.stub("systemctl", &body);
    rig.save_choice(r#"{"apps":true}"#);
    rig.start();
    rig.wait_ready();
    std::thread::sleep(Duration::from_secs(1));
    assert!(rig.commands().contains("systemctl "));
    assert!(!rig.dir.join("config/gtk-3.0/colors.css").exists());

    std::fs::write(marker, "").unwrap();
    let status = rig.start_again();
    assert!(status.success(), "{status}");
    eventually(Duration::from_secs(3), "exported", || {
        rig.dir.join("config/gtk-3.0/colors.css").exists()
            && rig.commands().contains("gtk-theme Breeze\n")
    });
    assert!(rig.children[0].try_wait().unwrap().is_none());
    rig.assert_answers();
}

#[test]
fn a_second_start_changes_no_choice() {
    let mut rig = started("again-same");
    // Not the defaults, and a switch that is on.
    rig.current(choose(
        Some("solarized-light"),
        Some("twilight"),
        Some("light"),
    ));
    rig.current(apps(true));
    let file = rig.dir.join("state/rustop/choice");
    let before = (
        rig.current(Request::Get),
        rig.saved().0,
        std::fs::read(&file).unwrap(),
    );
    let status = rig.start_again();
    assert!(status.success(), "{status}");
    let after = (
        rig.current(Request::Get),
        rig.saved().0,
        std::fs::read(&file).unwrap(),
    );
    assert_eq!(after, before);
}

#[test]
fn a_second_start_fails_when_the_running_one_does_not_answer() {
    let mut rig = Rig::new("again-deaf");
    // Holds the lock as a `themed` does that has not made its socket yet.
    let _lock = rustop_common::lock::acquire(&rig.dir.join("themed.lock"))
        .unwrap()
        .unwrap();
    assert_eq!(rig.start_again().code(), Some(1));
    let log = std::fs::read_to_string(rig.log()).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.starts_with("themed: ask the running one"), "{log}");
}

fn started(name: &str) -> Rig {
    let mut rig = Rig::new(name);
    rig.start();
    rig.wait_ready();
    rig
}

fn choose(light: Option<&str>, dark: Option<&str>, mode: Option<&str>) -> Request {
    Request::Choose {
        light: light.map(Into::into),
        dark: dark.map(Into::into),
        mode: mode.map(Into::into),
        apps: None,
    }
}

fn apps(on: bool) -> Request {
    Request::Choose {
        light: None,
        dark: None,
        mode: None,
        apps: Some(on),
    }
}

#[test]
fn get_reports_picks_and_mode() {
    let rig = started("get");
    let got = rig.current(Request::Get);
    let want = State {
        light_id: "gruvbox-light-medium".into(),
        dark_id: "gruvbox-dark-medium".into(),
        mode: "dark".into(),
        day: None,
        id: "gruvbox-dark-medium".into(),
        name: "Gruvbox dark, medium".into(),
        dark: true,
        apps: Some(false),
        apps_notes: Vec::new(),
    };
    assert_eq!(got, want);
}

#[test]
fn choose_each_key_and_all() {
    let rig = started("choose");
    let got = rig.current(choose(None, None, Some("light")));
    assert_eq!((got.id.as_str(), got.dark), ("gruvbox-light-medium", false));
    assert_eq!(rig.saved().0, "gruvbox-light-medium");
    let got = rig.current(choose(None, Some("twilight"), None));
    assert_eq!(got.id, "gruvbox-light-medium");
    assert_eq!(got.dark_id, "twilight");
    let got = rig.current(choose(
        Some("solarized-light"),
        Some("twilight"),
        Some("dark"),
    ));
    assert_eq!(got.id, "twilight");
    assert_eq!(got.light_id, "solarized-light");
    assert_eq!(rig.saved().0, "twilight");

    let got = rig.current(choose(None, None, Some("auto")));
    let day = got.day.expect("day in auto");
    assert_eq!(got.id, if day { "solarized-light" } else { "twilight" });
    assert_eq!(rig.saved().0, got.id);
}

#[test]
fn refused_choose_changes_nothing() {
    let rig = started("refused");
    let choice = rig.dir.join("state/rustop/choice");
    let choice = || {
        let inode = std::fs::metadata(&choice).unwrap().ino();
        (std::fs::read(&choice).unwrap(), inode)
    };
    let before = (rig.current(Request::Get), rig.saved(), choice());
    for (req, error) in [
        (
            choose(Some("twilight"), None, Some("light")),
            "\"Twilight\" is a dark scheme",
        ),
        (Request::Set("nope".into()), "no scheme \"nope\""),
    ] {
        assert_eq!(rig.request(req), Reply::Error(error.into()));
    }
    assert_eq!((rig.current(Request::Get), rig.saved(), choice()), before);
}

#[test]
fn every_accepted_request_rewrites_the_saved_file() {
    let rig = started("rewrite");
    for req in [
        choose(Some("solarized-light"), None, None),
        choose(None, None, None),
        Request::Set("gruvbox-dark-medium".into()),
    ] {
        let before = rig.saved();
        rig.current(req);
        let after = rig.saved();
        assert_eq!(after.0, before.0);
        assert_ne!(after.1, before.1);
    }
}

#[test]
fn set_still_means_one_scheme() {
    let rig = started("set");
    rig.current(choose(Some("solarized-light"), None, Some("light")));
    let got = rig.current(Request::Set("atelier-cave".into()));
    assert_eq!(got.id, "atelier-cave");
    assert_eq!(got.mode, "dark");
    assert_eq!(got.dark_id, "atelier-cave");
    assert_eq!(got.light_id, "solarized-light");
}

#[test]
fn choice_survives_a_restart() {
    let mut rig = started("restart");
    let before = rig.current(choose(
        Some("solarized-light"),
        Some("twilight"),
        Some("light"),
    ));
    let child = &mut rig.children[0];
    child.kill().unwrap();
    child.wait().unwrap();
    rig.start();
    rig.wait_ready();
    assert_eq!(rig.current(Request::Get), before);
}

#[test]
fn starts_with_a_read_only_state_folder() {
    let mut rig = Rig::new("read-only");
    let folder = rig.dir.join("state/rustop");
    std::fs::create_dir_all(&folder).unwrap();
    chmod(&folder, 0o555).unwrap();
    rig.start();
    rig.wait_ready();
    assert_eq!(rig.current(Request::Get).id, "gruvbox-dark-medium");
    let log = std::fs::read_to_string(rig.log()).unwrap();
    assert_eq!(log.matches("write ").count(), 1, "{log}");
    match rig.request(choose(None, None, Some("light"))) {
        Reply::Error(e) => assert!(e.starts_with("write "), "{e}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(rig.current(Request::Get).mode, "dark");
    rig.gsettings_ran(&["prefer-dark"]);
}

fn unix_now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_secs() as i64
}

fn eventually(within: Duration, what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + within;
    while !done() {
        assert!(Instant::now() < end, "not within {within:?}: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A place where the sun rose at 07:54 and sets at `sunset`, in unix seconds.
fn sun_until(sunset: i64) -> String {
    // 2026-12-22T16:20 as if it were UTC; the offset absorbs the rest, seconds included.
    let offset = 1_797_956_400 - sunset;
    let day = |date: &str| {
        serde_json::json!({
            "date": date, "sunrise": format!("{date}T07:54"), "sunset": format!("{date}T16:20"),
        })
    };
    serde_json::json!({"ok": true, "watched": true, "forecast": {
        "utc_offset_seconds": offset,
        "daily": [day("2026-12-21"), day("2026-12-22"), day("2026-12-23")],
    }})
    .to_string()
}

#[test]
fn auto_switches_at_sunset() {
    let mut rig = Rig::new("sunset");
    // Local midnight, so that the clock alone would say night.
    rig.tz = Some(zone_where_it_is(0));
    let sunset = unix_now() + 3;
    let _weatherd = rig.weatherd(sun_until(sunset));
    rig.start();
    rig.wait_ready();
    let got = rig.current(choose(None, None, Some("auto")));
    assert_eq!((got.day, got.dark), (Some(true), false));
    assert_eq!(rig.current(Request::Get), got);
    assert_eq!(rig.saved().0, "gruvbox-light-medium");
    assert!(unix_now() < sunset, "too slow to see the day");
    assert!(rig.timer_armed());

    eventually(Duration::from_secs(6), "dark after sunset", || {
        rig.saved().0 == "gruvbox-dark-medium"
    });
    assert!(unix_now() >= sunset);
    let got = rig.current(Request::Get);
    assert_eq!((got.mode.as_str(), got.day), ("auto", Some(false)));
    assert_eq!(got.id, "gruvbox-dark-medium");
    eventually(Duration::from_secs(1), "armed for sunrise", || {
        rig.timer_armed()
    });
    rig.gsettings_ran(&["prefer-dark", "prefer-light", "prefer-dark"]);
}

#[test]
fn a_sunset_is_kept_when_weatherd_goes_away() {
    let mut rig = Rig::new("away");
    // Local noon, so that the clock alone would stay with day until 19:00.
    rig.tz = Some(zone_where_it_is(12));
    let sunset = unix_now() + 3;
    let _weatherd = rig.weatherd(sun_until(sunset));
    rig.start();
    rig.wait_ready();
    let got = rig.current(choose(None, None, Some("auto")));
    assert_eq!(got.day, Some(true));
    std::fs::remove_file(rig.dir.join("weatherd.sock")).unwrap();
    assert!(unix_now() < sunset, "too slow to see the day");

    eventually(Duration::from_secs(6), "dark after sunset", || {
        rig.saved().0 == "gruvbox-dark-medium"
    });
    assert_eq!(rig.current(Request::Get).day, Some(false));
    // From 16:20 to 07:54 the next day.
    let sunrise = sunset + 56_040;
    let at = unix_now() + rig.timer_left().expect("armed for sunrise");
    assert!((sunrise - 2..=sunrise + 1).contains(&at), "{at} {sunrise}");
}

/// A `TZ` value for a zone where the hour is now `hour`.
fn zone_where_it_is(hour: i64) -> String {
    // POSIX counts west as positive.
    format!("TEST{:+}", unix_now() / 3600 % 24 - hour)
}

#[test]
fn auto_without_weatherd_uses_the_clock() {
    for (hour, day) in [(12, true), (0, false)] {
        let mut rig = Rig::new(&format!("clock-{hour}"));
        rig.tz = Some(zone_where_it_is(hour));
        let start = Instant::now();
        rig.start();
        rig.wait_ready();
        assert!(start.elapsed() < Duration::from_secs(3));
        let got = rig.current(choose(None, None, Some("auto")));
        assert_eq!((got.day, got.dark), (Some(day), !day), "{:?}", rig.tz);
        assert!(rig.timer_armed());
    }
}

#[test]
fn ready_in_auto_though_weatherd_never_answers() {
    let mut rig = Rig::new("hung");
    rig.tz = Some(zone_where_it_is(12));
    let _hung = UnixListener::bind(rig.dir.join("weatherd.sock")).unwrap();
    std::fs::create_dir_all(rig.dir.join("state/rustop")).unwrap();
    std::fs::write(rig.dir.join("state/rustop/choice"), r#"{"mode":"auto"}"#).unwrap();
    let start = Instant::now();
    rig.start();
    rig.wait_ready();
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(1900), "{took:?}");
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert_eq!(rig.saved().0, "gruvbox-light-medium");
    let start = Instant::now();
    assert_eq!(rig.current(Request::Get).day, Some(true));
    assert!(start.elapsed() < Duration::from_millis(500));
    rig.gsettings_ran(&["prefer-light"]);
}

#[test]
fn no_timer_outside_auto() {
    let bus = Bus::new("idle");
    let mut rig = Rig::new("idle");
    rig.bus = bus.address.clone();
    rig.start();
    rig.wait_ready();
    assert!(!rig.timer_armed());
    rig.current(choose(None, None, Some("auto")));
    assert!(rig.timer_armed());
    let got = rig.current(choose(None, None, Some("dark")));
    assert_eq!(got.day, None);
    eventually(Duration::from_secs(1), "disarmed", || !rig.timer_armed());

    // Let the threads that answered finish.
    std::thread::sleep(Duration::from_millis(200));
    let before = (rig.cpu(), rig.saved());
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!((rig.cpu(), rig.saved()), before);
    assert_eq!(rig.timer_on(libc::CLOCK_MONOTONIC), None);
}

#[test]
fn ready_without_a_bus() {
    let mut rig = Rig::new("no-bus");
    let start = Instant::now();
    rig.start();
    rig.wait_ready();
    assert!(start.elapsed() < Duration::from_secs(3));
    rig.assert_answers();
    rig.gsettings_ran(&["prefer-dark"]);
}

/// What `client` reads from the portal backend.
#[test]
fn a_failing_gsettings_is_tried_again_and_logged_once() {
    let mut rig = Rig::new("failing");
    rig.stub("gsettings", "exit 1\n");
    rig.start();
    rig.wait_ready();
    rig.gsettings_ran(&["prefer-dark"]);
    // A run starts only after the one before it has been logged, so the third proves the second.
    for runs in [2, 3] {
        rig.current(choose(None, None, None));
        rig.gsettings_ran(&vec!["prefer-dark"; runs]);
    }
    let log = std::fs::read_to_string(rig.log()).unwrap();
    assert_eq!(log.matches("themed: gsettings: ").count(), 1, "{log}");
}

fn portal_value(client: &Connection, key: &str) -> Option<OwnedValue> {
    let reply = client.call_method(
        Some("org.freedesktop.impl.portal.desktop.rustop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.impl.portal.Settings"),
        "Read",
        &("org.freedesktop.appearance", key),
    );
    reply.ok()?.body().deserialize().ok()
}

fn color_scheme(client: &Connection) -> Option<u32> {
    portal_value(client, "color-scheme")?.try_into().ok()
}

fn client_of(bus: &Bus) -> Connection {
    let builder = Builder::address(bus.address.as_str()).unwrap();
    builder.build().unwrap()
}

/// The apps read only the saved-choice file, so the desktop must not be told of a scheme that
/// never got there.
#[test]
fn a_failed_start_tells_the_desktop_what_the_apps_show() {
    for (saved, shown) in [("twilight", "twilight"), ("no-such", DEFAULT_ID)] {
        let bus = Bus::new(&format!("failed-{saved}"));
        let client = client_of(&bus);
        let mut rig = Rig::new(&format!("failed-{saved}"));
        rig.bus = bus.address.clone();
        let folder = rig.dir.join("state/rustop");
        std::fs::create_dir_all(&folder).unwrap();
        let file = rig.dir.join(format!("data/rustop/themes/{saved}.yaml"));
        std::os::unix::fs::symlink(file, folder.join("theme")).unwrap();
        std::fs::write(folder.join("choice"), r#"{"mode":"light"}"#).unwrap();
        // `Rig` makes it writable again when dropped.
        chmod(&folder, 0o555).unwrap();
        rig.start();
        rig.wait_ready();
        assert_eq!(rig.current(Request::Get).mode, "light");
        assert_eq!(rig.saved().0, saved);

        eventually(Duration::from_secs(2), "served", || {
            color_scheme(&client).is_some()
        });
        assert_eq!(color_scheme(&client), Some(1));
        let text = BUILTIN.iter().find(|b| b.0 == shown).unwrap().1;
        let [r, g, b] = appearance(&parse(shown, text).unwrap()).accent;
        let accent = portal_value(&client, "accent-color").unwrap();
        assert_eq!(*accent, Value::from((r, g, b)));
        rig.gsettings_ran(&["prefer-dark"]);
    }
}

#[test]
fn the_desktop_follows_until_its_bus_goes() {
    let bus = Bus::new("follows");
    let client = client_of(&bus);
    let mut rig = Rig::new("follows");
    rig.bus = bus.address.clone();
    rig.start();
    rig.wait_ready();
    for (mode, value) in [("light", 2), ("dark", 1)] {
        rig.current(choose(None, None, Some(mode)));
        eventually(Duration::from_secs(2), mode, || {
            color_scheme(&client) == Some(value)
        });
    }
    rig.gsettings_ran(&["prefer-dark", "prefer-light", "prefer-dark"]);

    drop(bus);
    rig.current(choose(None, None, Some("light")));
    rig.current(choose(None, None, Some("dark")));
    let mut ran = vec!["prefer-dark", "prefer-light", "prefer-dark"];
    ran.extend(["prefer-light", "prefer-dark"]);
    rig.gsettings_ran(&ran);
    eventually(Duration::from_secs(2), "one line about the bus", || {
        let log = std::fs::read_to_string(rig.log()).unwrap();
        log.matches("themed: portal: ").count() == 1
    });
}

/// The names in a folder; none if it does not exist.
fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten();
    let mut names: Vec<_> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn apps_off_by_default_and_nothing_is_written() {
    let mut rig = started("apps-off");
    let got = rig.current(Request::Get);
    assert_eq!((got.apps, got.apps_notes), (Some(false), Vec::new()));
    rig.current(Request::Set("twilight".into()));
    rig.current(choose(Some("solarized-light"), Some("atelier-cave"), None));
    let got = rig.current(apps(false));
    assert_eq!((got.apps, got.apps_notes), (Some(false), Vec::new()));
    let status = rig.start_again();
    assert!(status.success(), "{status}");
    // Time for the export thread to do what it must not.
    std::thread::sleep(Duration::from_millis(500));

    assert_eq!(rig.commands(), format!("{COLOR_SCHEME} prefer-dark\n"));
    for folder in ["config", "cache", "home"] {
        assert_eq!(names(&rig.dir.join(folder)), [""; 0], "{folder}");
    }
    // The schemes, which `Rig` put there.
    assert_eq!(names(&rig.dir.join("data")), ["rustop"]);
    assert_eq!(names(&rig.dir.join("state")), ["rustop"]);
    assert_eq!(names(&rig.dir.join("state/rustop")), ["choice", "theme"]);
    let ours = [
        "bin",
        "commands.log",
        "data",
        "notify",
        "state",
        "stderr.log",
        "themed.lock",
        "themed.sock",
    ];
    assert_eq!(names(&rig.dir), ours);
}

#[test]
fn turning_apps_on_writes_the_files_and_says_so() {
    let mut rig = Rig::new("apps-on");
    rig.install_breeze();
    rig.start();
    rig.wait_ready();
    assert_eq!(rig.current(apps(true)).apps, Some(true));
    let theme = "gsettings set org.gnome.desktop.interface gtk-theme";
    eventually(Duration::from_secs(3), "exported", || {
        rig.config("gtk-3.0/colors.css").contains("_breeze #")
            && rig.commands().contains(&format!("{theme} Breeze\n"))
    });

    // Requests that do not name the switch, as an older picker sends, leave it on.
    let before = rig.config("gtk-3.0/colors.css");
    let got = rig.current(Request::Set("twilight".into()));
    assert_eq!(got.apps, Some(true));
    assert_eq!(rig.current(choose(None, None, None)).apps, Some(true));
    assert_eq!(rig.current(Request::Get).apps, Some(true));
    eventually(Duration::from_secs(3), "the new scheme exported", || {
        rig.config("gtk-3.0/colors.css") != before
    });

    let got = rig.current(apps(false));
    assert_eq!((got.apps, got.apps_notes), (Some(false), Vec::new()));
    eventually(Duration::from_secs(5), "put back", || {
        names(&rig.dir.join("state/rustop")) == ["choice", "theme"]
    });
    assert!(rig.commands().contains(&format!("{theme} Materia\n")));
    // Left empty, not removed: `gtk.css` still imports it.
    let left = std::fs::read_to_string(rig.dir.join("config/gtk-3.0/colors.css"));
    assert_eq!(left.unwrap(), "");
}

#[test]
fn ready_does_not_wait_for_the_export() {
    let mut rig = Rig::new("apps-slow");
    rig.install_breeze();
    rig.stub("gsettings", &format!("/bin/sleep 3\n{GSETTINGS}"));
    rig.save_choice(r#"{"apps":true}"#);
    let start = Instant::now();
    rig.start();
    rig.wait_ready();
    assert_eq!(rig.current(Request::Get).apps, Some(true));
    assert!(start.elapsed() < Duration::from_secs(1));
    // Already on, so it exports without being asked.
    eventually(Duration::from_secs(2), "the export began", || {
        rig.commands().contains("gsettings get ")
    });
    let start = Instant::now();
    rig.current(Request::Set("twilight".into()));
    assert_eq!(rig.saved().0, "twilight");
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(rig.config("gtk-3.0/colors.css"), "");
}

#[test]
fn apps_on_outside_sway_writes_nothing() {
    let mut rig = Rig::new("apps-kde");
    rig.stub("systemctl", "echo XDG_CURRENT_DESKTOP=KDE\n");
    rig.start();
    rig.wait_ready();
    let got = rig.current(apps(true));
    assert_eq!(got.apps, Some(true));
    let note = "not a sway session".to_owned();
    assert!(got.apps_notes.contains(&note), "{:?}", got.apps_notes);
    // The reply's check and the update's.
    let checks = || rig.commands().matches("systemctl ").count();
    eventually(Duration::from_secs(3), "the update ran", || checks() == 2);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(names(&rig.dir.join("config")), [""; 0]);
    assert_eq!(names(&rig.dir.join("data")), ["rustop"]);
    assert!(!rig.commands().contains("gtk-theme"));
}

#[test]
fn a_reply_does_not_wait_for_a_hung_session_check() {
    let mut rig = Rig::new("apps-hung");
    let stub = "/bin/sleep 3\necho XDG_CURRENT_DESKTOP=sway\n";
    rig.stub("systemctl", stub);
    rig.save_choice(r#"{"apps":true}"#);
    rig.start();
    rig.wait_ready();
    let start = Instant::now();
    let got = rig.current(Request::Get);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
    let note = "not a sway session".to_owned();
    assert!(got.apps_notes.contains(&note), "{:?}", got.apps_notes);
}

#[test]
fn a_restore_cut_short_is_finished_at_start() {
    let mut rig = Rig::new("apps-cut");
    rig.save_choice("{}");
    let saved = rig.dir.join("state/rustop/apps-saved");
    std::fs::write(&saved, r#"{"gtk_theme":"Materia"}"#).unwrap();
    rig.start();
    rig.wait_ready();
    eventually(Duration::from_secs(3), "restored", || !saved.exists());
    let theme = "gsettings set org.gnome.desktop.interface gtk-theme Materia\n";
    assert!(rig.commands().contains(theme));
}

#[test]
fn a_note_is_logged_once() {
    let mut rig = Rig::new("apps-note");
    std::fs::remove_file(rig.dir.join("bin/plasma-apply-colorscheme")).unwrap();
    rig.start();
    rig.wait_ready();
    let got = rig.current(apps(true));
    let note = "Qt: plasma-apply-colorscheme not installed".to_owned();
    assert!(got.apps_notes.contains(&note), "{:?}", got.apps_notes);
    // An update begins only after the one before it has been logged, so the third proves the
    // second.
    let mut before = String::new();
    for id in ["twilight", "solarized-dark", "atelier-cave"] {
        rig.current(Request::Set(id.into()));
        eventually(Duration::from_secs(5), id, || {
            let now = rig.config("gtk-4.0/rustop.css");
            !now.is_empty() && now != before
        });
        before = rig.config("gtk-4.0/rustop.css");
    }
    let log = std::fs::read_to_string(rig.log()).unwrap();
    let line = "themed: apps: plasma-apply-colorscheme: not installed, Qt skipped\n";
    assert_eq!(log.matches(line).count(), 1, "{log}");
}

/// A stand-in for sway at `path`: passes the commands on, and refuses the ones that a sway without
/// `border_sides` and `client.hovered` does.
fn fake_sway(path: &Path) -> std::sync::mpsc::Receiver<String> {
    use std::io::{Read, Write};
    let listener = std::os::unix::net::UnixListener::bind(path).unwrap();
    let (tx, commands) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut c in listener.incoming().flatten() {
            let mut head = [0; 14];
            while c.read_exact(&mut head).is_ok() {
                let mut body = vec![0; u32::from_le_bytes(head[6..10].try_into().unwrap()) as usize];
                c.read_exact(&mut body).unwrap();
                let cmd = String::from_utf8(body).unwrap();
                let answer: &[u8] = if cmd == "border_sides top" || cmd.starts_with("client.hovered ") { br#"[{"success":false,"parse_error":true,"error":"Unknown/invalid command"}]"# } else { br#"[{"success":true}]"# };
                let _ = tx.send(cmd);
                c.write_all(&rustop_common::sway::encode(0, answer)).unwrap();
            }
        }
    });
    commands
}

/// The one line of sway's config that the daemons read.
const SWAY_CONFIG: &str = "client.focused #45475a #45475a #ffffff #000000 #000000";

fn palette(id: &str) -> rustop_common::Palette {
    let schemes = concat!(env!("CARGO_MANIFEST_DIR"), "/../rustop-common/schemes");
    let all = rustop_common::schemes_in(&[schemes.into()]);
    rustop_common::Palette::from_scheme(all.iter().find(|s| s.id == id).unwrap())
}

#[test]
fn a_start_sends_sway_the_windows_settings_then_the_border() {
    let mut rig = Rig::new("sway-start");
    rig.stub("swaymsg", &format!("echo '{SWAY_CONFIG}'\n"));
    // Not named as sway's own are, so that a change of scheme does not reach it.
    let socket = rig.dir.join("session.sock");
    let commands = fake_sway(&socket);
    rig.sway = Some(socket);
    rig.start();
    rig.wait_ready();
    let mut want = windows::start_commands(None);
    want.extend(border_commands(&palette(DEFAULT_ID), SWAY_CONFIG));
    want.extend(Values::defaults().commands(None));
    // All of it, the commands after the refused ones too.
    assert_eq!(commands.try_iter().collect::<Vec<_>>(), want);
}

#[test]
fn a_change_of_scheme_gives_every_running_sway_the_new_accent() {
    let rig = started("borders");
    rig.stub("swaymsg", &format!("echo '{SWAY_CONFIG}'\n"));
    let sways = [1, 2].map(|n| fake_sway(&rig.dir.join(format!("sway-ipc.1000.{n}.sock"))));
    // The start's own write of the scheme may be heard late.
    let settle = || for commands in &sways {
        while commands.recv_timeout(Duration::from_millis(500)).is_ok() {}
    };
    let gets = |want: &[String]| for commands in &sways {
        for cmd in want {
            assert_eq!(&commands.recv_timeout(Duration::from_secs(3)).unwrap(), cmd);
        }
        assert!(commands.recv_timeout(Duration::from_millis(700)).is_err());
    };
    settle();
    rig.current(Request::Set("twilight".into()));
    gets(&accent_commands(&palette("twilight"), SWAY_CONFIG));

    // Whatever an old file says of the border; a shadow's colour that is a place in the theme follows it too.
    let folder = rig.dir.join("config/rustop");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("sway-settings"), "theme_borders 0\nclient.focused base0980\nshadow_color base08cb\nshadow_inactive_color #112233ff\n").unwrap();
    rig.current(Request::Set("gruvbox-dark-medium".into()));
    let p = palette("gruvbox-dark-medium");
    let c = p.base[8];
    let mut want = accent_commands(&p, SWAY_CONFIG);
    want.push(format!("shadow_color #{:02x}{:02x}{:02x}cb", c.r(), c.g(), c.b()));
    gets(&want);
}
