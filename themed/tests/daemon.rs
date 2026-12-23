use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use themed::proto::{Reply, Request, State, request_at};

/// A scratch directory, a fake systemd notify socket and every daemon started in it.
struct Rig {
    dir: PathBuf,
    notify: UnixDatagram,
    children: Vec<Child>,
}

impl Rig {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ti-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        // The real `gsettings` must never be reached: this one only records its arguments.
        let stub = dir.join("bin/gsettings");
        let log = dir.join("gsettings.log");
        let script = format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display());
        std::fs::write(&stub, script).unwrap();
        chmod(&stub, 0o755).unwrap();
        let notify = UnixDatagram::bind(dir.join("notify")).unwrap();
        notify
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        Self {
            dir,
            notify,
            children: Vec::new(),
        }
    }

    fn start(&mut self) -> &mut Child {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(self.dir.join("bin")).chain(std::env::split_paths(&inherited));
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.log())
            .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_themed"))
            .env_clear()
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("XDG_STATE_HOME", self.dir.join("state"))
            .env("XDG_CONFIG_HOME", self.dir.join("config"))
            .env("HOME", self.dir.join("home"))
            .env("NOTIFY_SOCKET", self.dir.join("notify"))
            .stderr(log)
            .spawn()
            .unwrap();
        self.children.push(child);
        self.children.last_mut().unwrap()
    }

    /// What the daemons wrote to stderr.
    fn log(&self) -> PathBuf {
        self.dir.join("stderr.log")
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

    /// The saved-choice file's text and inode; an atomic rewrite changes the inode.
    fn saved(&self) -> (String, u64) {
        let path = self.dir.join("state/rustop/theme");
        let inode = std::fs::metadata(&path).unwrap().ino();
        (std::fs::read_to_string(path).unwrap(), inode)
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
    let state = std::fs::read_to_string(rig.dir.join("state/rustop/theme")).unwrap();
    assert_eq!(state, "gruvbox-dark-medium\n");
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
    let second = rig.start();
    let end = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = second.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < end, "second instance still running");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success(), "{status}");
    rig.assert_answers();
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
    };
    assert_eq!(got, want);
}

#[test]
fn choose_each_key_and_all() {
    let rig = started("choose");
    let got = rig.current(choose(None, None, Some("light")));
    assert_eq!((got.id.as_str(), got.dark), ("gruvbox-light-medium", false));
    assert_eq!(rig.saved().0, "gruvbox-light-medium\n");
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
    assert_eq!(rig.saved().0, "twilight\n");

    let got = rig.current(choose(None, None, Some("auto")));
    let day = got.day.expect("day in auto");
    assert_eq!(got.id, if day { "solarized-light" } else { "twilight" });
    assert_eq!(rig.saved().0, format!("{}\n", got.id));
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
}
