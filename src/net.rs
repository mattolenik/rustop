//! Wi-Fi (nmcli) and wired (carrier) status.
use crate::model::{Bt, Net, Update};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

// shortcut: interface names hard-coded (wlan0, enp4s0); enumerate /sys/class/net if hardware changes
const WIFI_DEV: &str = "wlan0";
const WIRED_CARRIER: &str = "/sys/class/net/enp4s0/carrier";

/// Copied from wifi-panel/src/terse.rs `split`.
fn split(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(n) => cur.push(n),
                None => cur.push('\\'),
            },
            ':' => fields.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    fields.push(cur);
    fields
}

/// Copied from wifi-panel/src/cmd.rs `english_messages`.
fn english_messages(cmd: &mut Command, lc_all: Option<OsString>) {
    if let Some(v) = lc_all.filter(|v| !v.is_empty()) {
        cmd.env_remove("LC_ALL").env("LC_CTYPE", v);
    }
    cmd.env("LC_MESSAGES", "C").env("LANGUAGE", "C");
}

/// Active network's (ssid, signal) from `ACTIVE,SSID,SIGNAL,DEVICE` terse output.
pub fn parse_active_wifi(nmcli_out: &str, dev: &str) -> Option<(String, u8)> {
    nmcli_out.lines().find_map(|l| {
        let f = split(l);
        if f.len() != 4 || f[0] != "yes" || f[3] != dev {
            return None;
        }
        Some((f[1].clone(), f[2].parse().ok()?))
    })
}

pub fn signal_glyph(signal: u8) -> &'static str {
    match signal {
        75.. => "󰤨",
        50..=74 => "󰤥",
        25..=49 => "󰤢",
        _ => "󰤟",
    }
}

/// Copied from bluetooth-panel/src/bt.rs `read_rfkill`: the first `type == bluetooth`
/// entry under `root` (`/sys/class/rfkill`).
pub fn bt_state(root: &Path) -> Bt {
    let read = |d: &Path, f: &str| std::fs::read_to_string(d.join(f)).ok().map(|s| s.trim().to_owned());
    let Ok(entries) = std::fs::read_dir(root) else { return Bt::Hidden };
    let mut dirs: Vec<_> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    dirs.sort();
    match dirs.iter().find(|d| read(d, "type").as_deref() == Some("bluetooth")) {
        None => Bt::Hidden,
        Some(d) if read(d, "soft").as_deref() == Some("0") && read(d, "hard").as_deref() == Some("0") => Bt::On,
        Some(_) => Bt::Off,
    }
}

fn wifi_state(out: Result<String, String>) -> Net {
    match out {
        Err(_) => Net::Hidden,
        Ok(s) => match parse_active_wifi(&s, WIFI_DEV) {
            Some((ssid, signal)) => Net::Wifi { ssid, signal },
            None => Net::WifiOffline,
        },
    }
}

fn run_nmcli() -> Result<String, String> {
    let mut cmd = Command::new("nmcli");
    cmd.args(["-t", "-f", "ACTIVE,SSID,SIGNAL,DEVICE", "device", "wifi", "list", "--rescan", "no"]);
    english_messages(&mut cmd, std::env::var_os("LC_ALL"));
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

pub fn spawn_worker(tx: Sender<Update>) {
    std::thread::spawn(move || {
        let mut last: Option<Vec<Net>> = None;
        let mut last_bt: Option<Bt> = None;
        loop {
            let wired = match std::fs::read_to_string(WIRED_CARRIER) {
                Ok(s) if s.trim() == "1" => Net::Wired,
                _ => Net::Hidden,
            };
            let now = vec![wifi_state(run_nmcli()), wired];
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                if tx.send(Update::Net(now)).is_err() {
                    return;
                }
            }
            // shortcut: Bluetooth's rfkill state is polled every 5 s with the network; read
            // `rfkill event` instead if the lag after a bluetooth-panel toggle bothers Matt.
            let bt = bt_state(Path::new("/sys/class/rfkill"));
            if last_bt != Some(bt) {
                last_bt = Some(bt);
                if tx.send(Update::Bluetooth(bt)).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_line_parsed() {
        let out = "no:Other:40:wlan0\nyes:Lakeside:65:wlan0\n";
        assert_eq!(parse_active_wifi(out, "wlan0"), Some(("Lakeside".into(), 65)));
    }

    #[test]
    fn ssid_with_escaped_colon() {
        assert_eq!(parse_active_wifi(r"yes:a\:b:70:wlan0", "wlan0"), Some(("a:b".into(), 70)));
    }

    #[test]
    fn no_active_is_none() {
        assert_eq!(parse_active_wifi("no:Other:40:wlan0\n", "wlan0"), None);
        assert_eq!(parse_active_wifi("", "wlan0"), None);
    }

    #[test]
    fn glyph_thresholds() {
        assert_eq!(signal_glyph(75), "󰤨");
        assert_eq!(signal_glyph(74), "󰤥");
        assert_eq!(signal_glyph(50), "󰤥");
        assert_eq!(signal_glyph(25), "󰤢");
        assert_eq!(signal_glyph(24), "󰤟");
    }

    /// A fake `/sys/class/rfkill`: (dir name, type, soft, hard).
    fn fake_rfkill(name: &str, entries: &[(&str, &str, &str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("statusbar-rfkill-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, ty, soft, hard) in entries {
            let d = root.join(dir);
            std::fs::create_dir_all(&d).unwrap();
            for (f, v) in [("type", ty), ("soft", soft), ("hard", hard)] {
                std::fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
        }
        root
    }

    #[test]
    fn bt_state_from_rfkill() {
        let cases = [
            ("on", "0", "0", Bt::On),
            ("soft", "1", "0", Bt::Off),
            ("hard", "0", "1", Bt::Off),
        ];
        for (name, soft, hard, want) in cases {
            let root = fake_rfkill(name, &[("rfkill0", "wlan", "0", "0"), ("rfkill2", "bluetooth", soft, hard)]);
            assert_eq!(bt_state(&root), want, "{name}");
            std::fs::remove_dir_all(root).unwrap();
        }
        let root = fake_rfkill("none", &[("rfkill0", "wlan", "0", "0")]);
        assert_eq!(bt_state(&root), Bt::Hidden);
        assert_eq!(bt_state(&root.join("missing")), Bt::Hidden);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nmcli_failure_hides_wifi() {
        assert_eq!(wifi_state(Err("x".into())), Net::Hidden);
        assert_eq!(wifi_state(Ok("no:A:1:wlan0\n".into())), Net::WifiOffline);
        assert_eq!(wifi_state(Ok("yes:A:80:wlan0\n".into())), Net::Wifi { ssid: "A".into(), signal: 80 });
    }
}
