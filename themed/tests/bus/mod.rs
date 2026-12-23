use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// A private D-Bus bus, stopped when dropped.
pub struct Bus {
    pub address: String,
    child: Child,
    dir: PathBuf,
}

impl Bus {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tb-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../blueferry-panel/scripts/test-bus.conf"
        );
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={config}"))
            .args(["--nofork", "--print-address"])
            .env_clear()
            .env("XDG_RUNTIME_DIR", &dir)
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need `dbus-daemon` on PATH");
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            address,
            child,
            dir,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // Not `Child::kill`, after which the bus would leave its socket behind.
        // SAFETY: the child has not been waited for, so the pid is still its own.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
