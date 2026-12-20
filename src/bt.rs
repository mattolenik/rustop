//! Whether owly can use Bluetooth for AirDrop: the rfkill block, `bluetoothctl show`
//! (the adapter), and the one status line they add up to. No egui and no subprocesses here.
//! `read_rfkill` and `parse_show` are copied from bluetooth-panel/src/bt.rs.

use std::path::Path;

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
pub struct Adapter {
    pub powered: bool,
    /// The controller has LE advertising instances, which owly's wake advert needs.
    pub le_adv: bool,
}

pub fn parse_show(out: &str) -> Option<Adapter> {
    if !out.lines().any(|l| l.starts_with("Controller ")) {
        return None;
    }
    let field = |key: &str| {
        out.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix(':').map(str::trim))
    };
    // "SupportedInstances: 0x06 (6)": the decimal in parentheses.
    let instances = field("SupportedInstances")
        .and_then(|v| v.rsplit_once('(')?.1.strip_suffix(')')?.parse::<u32>().ok())
        .unwrap_or(0);
    Some(Adapter { powered: field("Powered") == Some("yes"), le_adv: instances > 0 })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bluez {
    NotRunning,
    /// bluetoothd is active but `bluetoothctl show` failed or timed out.
    NotResponding,
    NoController,
    Adapter(Adapter),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot {
    pub rfkill: Option<Rfkill>,
    pub bluez: Bluez,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone {
    Warn,
    Bad,
    Good,
}

/// Why owly's BLE wake advert can't go out and what to do about it, first match wins;
/// else ready. Turning Bluetooth on is bluetooth-panel's job.
pub fn status(s: &Snapshot) -> (&'static str, Tone) {
    let Some(rf) = s.rfkill else {
        return ("No Bluetooth adapter", Tone::Bad);
    };
    if rf.hard {
        return ("Bluetooth is blocked by a hardware switch", Tone::Warn);
    }
    if rf.soft {
        return ("Bluetooth is off: switch it on in the Bluetooth panel", Tone::Warn);
    }
    match s.bluez {
        Bluez::NotRunning => {
            ("Bluetooth service isn't running: sudo systemctl enable --now bluetooth", Tone::Warn)
        }
        Bluez::NotResponding => ("Bluetooth service isn't responding", Tone::Warn),
        Bluez::NoController => ("No Bluetooth adapter", Tone::Bad),
        Bluez::Adapter(a) if !a.powered => {
            ("Bluetooth adapter is off: power it on in the Bluetooth panel", Tone::Warn)
        }
        Bluez::Adapter(a) if !a.le_adv => {
            ("This adapter can't advertise; AirDrop sends won't wake receivers", Tone::Warn)
        }
        Bluez::Adapter(_) => ("● Ready for AirDrop", Tone::Good),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn adapter(powered: bool, le_adv: bool) -> Bluez {
        Bluez::Adapter(Adapter { powered, le_adv })
    }
    fn snap(soft: bool, hard: bool, bluez: Bluez) -> Snapshot {
        Snapshot { rfkill: Some(Rfkill { soft, hard }), bluez }
    }

    /// A fake `/sys/class/rfkill`: (dir name, type, soft, hard).
    fn fake_sysfs(name: &str, entries: &[(&str, &str, &str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("airdrop-panel-test-{}-{name}", std::process::id()));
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
    fn show_on_parses() {
        let a = parse_show(include_str!("testdata/show_on.txt")).unwrap();
        assert_eq!(a, Adapter { powered: true, le_adv: true });
    }

    #[test]
    fn show_blocked_parses() {
        assert!(!parse_show(include_str!("testdata/show_blocked.txt")).unwrap().powered);
    }

    #[test]
    fn show_garbage_is_none() {
        assert!(parse_show("").is_none());
        assert!(parse_show("No default controller available\n").is_none());
    }

    #[test]
    fn show_without_advertising_section_has_no_le_adv() {
        let a = parse_show("Controller 00:11:22:33:44:55 (public)\n\tAlias: x\n\tPowered: yes\n").unwrap();
        assert!(!a.le_adv);
        let zero = "Controller 00:11:22:33:44:55 (public)\n\tPowered: yes\nAdvertising Features:\n\tSupportedInstances: 0x00 (0)\n";
        assert!(!parse_show(zero).unwrap().le_adv);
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
    fn status_table() {
        let none = Snapshot { rfkill: None, bluez: Bluez::NotRunning };
        assert_eq!(status(&none), ("No Bluetooth adapter", Tone::Bad));

        let (line, tone) = status(&snap(false, true, Bluez::NotRunning));
        assert!(line.contains("hardware switch") && tone == Tone::Warn, "{line}");

        let (line, tone) = status(&snap(true, false, Bluez::NotRunning));
        assert!(line.starts_with("Bluetooth is off") && tone == Tone::Warn, "{line}");

        let (line, tone) = status(&snap(false, false, Bluez::NotRunning));
        assert!(line.contains("sudo systemctl enable --now bluetooth") && tone == Tone::Warn, "{line}");

        assert_eq!(status(&snap(false, false, Bluez::NotResponding)), ("Bluetooth service isn't responding", Tone::Warn));
        assert_eq!(status(&snap(false, false, Bluez::NoController)), ("No Bluetooth adapter", Tone::Bad));

        let (line, tone) = status(&snap(false, false, adapter(false, true)));
        assert!(line.starts_with("Bluetooth adapter is off") && tone == Tone::Warn, "{line}");

        let (line, tone) = status(&snap(false, false, adapter(true, false)));
        assert!(line.contains("can't advertise") && tone == Tone::Warn, "{line}");

        assert_eq!(status(&snap(false, false, adapter(true, true))), ("● Ready for AirDrop", Tone::Good));
    }

    #[test]
    fn never_ready_while_blocked() {
        for (soft, hard) in [(true, false), (false, true), (true, true)] {
            assert_ne!(status(&snap(soft, hard, adapter(true, true))).1, Tone::Good);
        }
    }
}
