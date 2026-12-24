//! Bluetooth as the system reports it: the rfkill block (the switch) and BlueZ's adapter.
//! Each panel reads the fields it needs from `bluetoothctl show` into its own adapter type
//! `A`, and words its own status line.

use std::path::Path;
use std::time::Duration;

/// `bluetoothctl` hangs when bluetoothd is down.
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rfkill {
    pub soft: bool,
    pub hard: bool,
}

/// The first `type == bluetooth` entry under `root` (`/sys/class/rfkill`), by name.
pub fn read_rfkill(root: &Path) -> Option<Rfkill> {
    let read = |d: &Path, f: &str| std::fs::read_to_string(d.join(f)).ok().map(|s| s.trim().to_owned());
    let mut dirs: Vec<_> = std::fs::read_dir(root).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
    dirs.sort();
    dirs.iter().find(|d| read(d, "type").as_deref() == Some("bluetooth")).and_then(|d| {
        Some(Rfkill { soft: read(d, "soft")? == "1", hard: read(d, "hard")? == "1" })
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bluez<A> {
    NotRunning,
    /// bluetoothd is active but `bluetoothctl show` failed or timed out.
    NotResponding,
    NoController,
    Adapter(A),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot<A> {
    pub rfkill: Option<Rfkill>,
    pub bluez: Bluez<A>,
}

/// `bluetoothctl show`'s result as BlueZ's state, bluetoothd being active. `parse` reads the
/// adapter from its output, `None` if there is no controller in it.
pub fn bluez_from_show<A>(res: Result<String, String>, parse: impl Fn(&str) -> Option<A>) -> Bluez<A> {
    match res {
        Ok(out) => parse(&out).map_or(Bluez::NoController, Bluez::Adapter),
        Err(e) if e.contains("No default controller") => Bluez::NoController,
        Err(_) => Bluez::NotResponding,
    }
}

/// Reads the state now: runs `systemctl` and `bluetoothctl`, so not on the UI thread.
pub fn snapshot<A>(parse: impl Fn(&str) -> Option<A>) -> Snapshot<A> {
    let rfkill = read_rfkill(Path::new("/sys/class/rfkill"));
    let bluez = if crate::run(&["systemctl", "is-active", "--quiet", "bluetooth"], TIMEOUT).is_err() {
        Bluez::NotRunning
    } else {
        bluez_from_show(crate::run(&["bluetoothctl", "show"], TIMEOUT), parse)
    };
    Snapshot { rfkill, bluez }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A fake `/sys/class/rfkill`: (dir name, type, soft, hard).
    fn fake_sysfs(name: &str, entries: &[(&str, &str, &str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rustop-common-bt-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, ty, soft, hard) in entries {
            let d = root.join(dir);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("type"), format!("{ty}\n")).unwrap();
            std::fs::write(d.join("soft"), format!("{soft}\n")).unwrap();
            std::fs::write(d.join("hard"), format!("{hard}\n")).unwrap();
        }
        root
    }

    #[test]
    fn rfkill_found_by_type() {
        let root = fake_sysfs("found", &[("rfkill0", "wlan", "0", "0"), ("rfkill3", "bluetooth", "1", "0")]);
        assert_eq!(read_rfkill(&root), Some(Rfkill { soft: true, hard: false }));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rfkill_missing() {
        let root = fake_sysfs("missing", &[("rfkill0", "wlan", "0", "0")]);
        assert_eq!(read_rfkill(&root), None);
        assert_eq!(read_rfkill(&root.join("nope")), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn show_failure_is_not_responding_unless_no_controller() {
        let parse = |out: &str| out.starts_with("Controller ").then_some(());
        let from = |res| bluez_from_show(res, parse);
        assert_eq!(from(Ok("Controller 00:11:22:33:44:55 (public)\n".into())), Bluez::Adapter(()));
        assert_eq!(from(Ok(String::new())), Bluez::NoController);
        assert_eq!(from(Ok("No default controller available\n".into())), Bluez::NoController);
        assert_eq!(from(Err("No default controller available".into())), Bluez::NoController);
        assert_eq!(from(Err("timed out".into())), Bluez::NotResponding);
        assert_eq!(from(Err("bluetoothctl failed".into())), Bluez::NotResponding);
    }
}
