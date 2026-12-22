use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use themed::proto::{Reply, Request, request_at};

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
        std::fs::create_dir_all(&dir).unwrap();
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
        let child = Command::new(env!("CARGO_BIN_EXE_themed"))
            .env_clear()
            .envs(std::env::var_os("PATH").map(|p| ("PATH", p)))
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("XDG_STATE_HOME", self.dir.join("state"))
            .env("XDG_CONFIG_HOME", self.dir.join("config"))
            .env("HOME", self.dir.join("home"))
            .env("NOTIFY_SOCKET", self.dir.join("notify"))
            .spawn()
            .unwrap();
        self.children.push(child);
        self.children.last_mut().unwrap()
    }

    fn wait_ready(&self) {
        let mut buf = [0; 64];
        let n = self.notify.recv(&mut buf).expect("no READY=1");
        assert_eq!(&buf[..n], b"READY=1");
    }

    fn assert_answers(&self) {
        let reply = request_at(&self.dir.join("themed.sock"), &Request::Get).unwrap();
        assert!(matches!(reply, Reply::Current(_)), "{reply:?}");
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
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
    use std::os::unix::fs::PermissionsExt;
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
