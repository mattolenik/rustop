//! Bluetooth state: the rfkill block (the switch), `bluetoothctl show` (the adapter),
//! and the one status line they add up to. No egui and no subprocesses here.

use std::path::Path;
use std::time::Duration;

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

#[derive(Debug, Clone, PartialEq)]
pub struct Adapter {
    pub alias: String,
    pub powered: bool,
    pub power_state: String,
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
    Some(Adapter {
        alias: field("Alias").or(field("Name")).unwrap_or_default().to_owned(),
        powered: field("Powered") == Some("yes"),
        power_state: field("PowerState").unwrap_or_default().to_owned(),
        le_adv: instances > 0,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bluez {
    NotRunning,
    /// bluetoothd is active but `bluetoothctl show` failed or timed out.
    NotResponding,
    NoController,
    Adapter(Adapter),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub rfkill: Option<Rfkill>,
    pub bluez: Bluez,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Switch {
    Hidden,
    Disabled,
    Off,
    On,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone {
    Dim,
    Text,
    Warn,
    Bad,
    Good,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub switch: Switch,
    pub line: String,
    pub tone: Tone,
    pub power_button: bool,
}

/// How long after an unblock "not powered" still reads as "Turning on…".
const POWER_UP: Duration = Duration::from_secs(3);

/// The spec's status table, first match wins.
pub fn status(s: &Snapshot, since_unblock: Option<Duration>) -> Status {
    let st = |switch, line: &str, tone| Status { switch, line: line.to_owned(), tone, power_button: false };
    let Some(rf) = s.rfkill else {
        return st(Switch::Hidden, "No Bluetooth adapter", Tone::Bad);
    };
    if rf.hard {
        return st(Switch::Disabled, "Blocked by a hardware switch", Tone::Text);
    }
    if rf.soft {
        return st(Switch::Off, "Off", Tone::Dim);
    }
    match &s.bluez {
        Bluez::NotRunning => st(
            Switch::On,
            "Bluetooth service isn't running: sudo systemctl enable --now bluetooth",
            Tone::Warn,
        ),
        Bluez::NotResponding => st(Switch::On, "Bluetooth service isn't responding", Tone::Warn),
        Bluez::NoController => st(Switch::On, "No Bluetooth adapter", Tone::Bad),
        Bluez::Adapter(a) if !a.powered => match since_unblock {
            Some(t) if t < POWER_UP => st(Switch::On, "Turning on…", Tone::Text),
            _ => Status { power_button: true, ..st(Switch::On, "Adapter is off", Tone::Warn) },
        },
        Bluez::Adapter(a) if !a.le_adv => st(
            Switch::On,
            "This adapter can't advertise; AirDrop sends won't wake receivers",
            Tone::Warn,
        ),
        Bluez::Adapter(_) => st(Switch::On, "● Ready for AirDrop", Tone::Good),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn adapter(powered: bool, le_adv: bool) -> Bluez {
        Bluez::Adapter(Adapter { alias: "host".into(), powered, power_state: String::new(), le_adv })
    }
    fn snap(soft: bool, hard: bool, bluez: Bluez) -> Snapshot {
        Snapshot { rfkill: Some(Rfkill { soft, hard }), bluez }
    }
    fn secs(n: u64) -> Option<Duration> {
        Some(Duration::from_secs(n))
    }

    /// A fake `/sys/class/rfkill`: (dir name, type, soft, hard).
    fn fake_sysfs(name: &str, entries: &[(&str, &str, &str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("bt-panel-test-{}-{name}", std::process::id()));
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
        assert_eq!(
            (a.alias.as_str(), a.powered, a.power_state.as_str(), a.le_adv),
            ("cachyos-x8664", true, "on", true)
        );
    }

    #[test]
    fn show_blocked_parses() {
        let a = parse_show(include_str!("testdata/show_blocked.txt")).unwrap();
        assert_eq!((a.powered, a.power_state.as_str()), (false, "off-blocked"));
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
        let s = status(&none, None);
        assert_eq!((s.switch, s.line.as_str(), s.tone), (Switch::Hidden, "No Bluetooth adapter", Tone::Bad));

        let s = status(&snap(false, true, Bluez::NotRunning), None);
        assert_eq!((s.switch, s.line.as_str()), (Switch::Disabled, "Blocked by a hardware switch"));

        let s = status(&snap(true, false, Bluez::NotRunning), None);
        assert_eq!((s.switch, s.line.as_str(), s.tone), (Switch::Off, "Off", Tone::Dim));

        let s = status(&snap(false, false, Bluez::NotRunning), None);
        assert_eq!((s.switch, s.tone), (Switch::On, Tone::Warn));
        assert!(s.line.contains("sudo systemctl enable --now bluetooth"), "{}", s.line);

        let s = status(&snap(false, false, Bluez::NotResponding), None);
        assert_eq!((s.switch, s.line.as_str(), s.tone), (Switch::On, "Bluetooth service isn't responding", Tone::Warn));

        let s = status(&snap(false, false, Bluez::NoController), None);
        assert_eq!((s.switch, s.line.as_str(), s.tone), (Switch::On, "No Bluetooth adapter", Tone::Bad));

        let s = status(&snap(false, false, adapter(false, true)), secs(1));
        assert_eq!((s.switch, s.line.as_str(), s.power_button), (Switch::On, "Turning on…", false));

        let s = status(&snap(false, false, adapter(false, true)), secs(5));
        assert_eq!((s.switch, s.line.as_str(), s.power_button), (Switch::On, "Adapter is off", true));

        let s = status(&snap(false, false, adapter(false, true)), None);
        assert_eq!((s.line.as_str(), s.power_button), ("Adapter is off", true));

        let s = status(&snap(false, false, adapter(true, false)), None);
        assert_eq!((s.switch, s.tone), (Switch::On, Tone::Warn));
        assert!(s.line.contains("can't advertise"), "{}", s.line);

        let s = status(&snap(false, false, adapter(true, true)), None);
        assert_eq!((s.switch, s.line.as_str(), s.tone), (Switch::On, "● Ready for AirDrop", Tone::Good));
    }

    #[test]
    fn soft_block_wins_over_bluez_state() {
        let s = status(&snap(true, false, adapter(true, true)), None);
        assert_eq!((s.switch, s.line.as_str()), (Switch::Off, "Off"));
    }

    #[test]
    fn hard_block_wins_over_soft() {
        assert_eq!(status(&snap(true, true, Bluez::NotRunning), None).switch, Switch::Disabled);
    }
}
