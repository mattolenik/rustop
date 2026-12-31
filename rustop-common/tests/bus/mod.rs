//! A private D-Bus bus for the tests of a portal's client, here and in file-explorer.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;

/// A private bus with no service files, so nothing installed can be started on it.
pub struct Bus(Child, pub String);

impl Bus {
    pub fn new() -> Bus {
        let config = concat!(env!("CARGO_MANIFEST_DIR"), "/../blueferry-panel/scripts/test-bus.conf");
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={config}"))
            .args(["--nofork", "--print-address"])
            .env_clear()
            .stdout(Stdio::piped())
            .spawn()
            .expect("this test needs `dbus-daemon` on PATH");
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
        Bus(child, address.trim().to_owned())
    }

    pub fn connect(&self) -> Connection {
        Builder::address(self.1.as_str()).unwrap().build().unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // Not `Child::kill`, after which the bus would leave its socket behind.
        // SAFETY: the child has not been waited for, so the pid is still its own.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}
