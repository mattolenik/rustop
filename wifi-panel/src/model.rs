//! Network model built from scan results and saved profiles.

use crate::iw::LinkInfo;
use crate::nm::{Ap, DeviceInfo, SavedProfile};

#[derive(Debug, Clone, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub freq_mhz: u32,
    pub chan: u32,
    pub current: bool,
    pub saved: Option<SavedProfile>,
}

impl Network {
    pub fn secured(&self) -> bool {
        !self.security.is_empty() && self.security != "--"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub info: DeviceInfo,
    pub link: LinkInfo,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub device: Option<String>,
    pub radio: Option<bool>,
    pub networks: Vec<Network>,
    pub details: Option<Details>,
    /// Devices or radio couldn't be read (e.g. NetworkManager not running);
    /// every other field is then empty.
    pub error: Option<String>,
}

pub fn pick_saved(saved: &[SavedProfile], ssid: &str) -> Option<SavedProfile> {
    saved
        .iter()
        .filter(|p| p.ssid == ssid)
        .max_by_key(|p| p.timestamp)
        .cloned()
}

/// `connected`: the Wi-Fi device's state is `connected`; only then is the
/// in-use AP's network current.
pub fn networks(aps: &[Ap], saved: &[SavedProfile], connected: bool) -> Vec<Network> {
    let mut chosen: Vec<&Ap> = Vec::new();
    for ap in aps {
        match chosen.iter_mut().find(|c| c.ssid == ap.ssid) {
            None => chosen.push(ap),
            Some(c) => {
                // An in-use AP always wins; otherwise the strongest does.
                let better = if c.in_use {
                    false
                } else {
                    ap.in_use || ap.signal > c.signal
                };
                if better {
                    *c = ap;
                }
            }
        }
    }
    let mut out: Vec<Network> = chosen
        .into_iter()
        .map(|ap| Network {
            ssid: ap.ssid.clone(),
            signal: ap.signal,
            security: ap.security.clone(),
            freq_mhz: ap.freq_mhz,
            chan: ap.chan,
            current: connected && ap.in_use,
            saved: pick_saved(saved, &ap.ssid),
        })
        .collect();
    out.sort_by(|a, b| {
        b.current
            .cmp(&a.current)
            .then(b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    out
}

pub fn signal_icon(signal: u8) -> &'static str {
    match signal {
        75.. => "\u{F0928}",
        50..=74 => "\u{F0925}",
        25..=49 => "\u{F0922}",
        _ => "\u{F091F}",
    }
}

pub fn band(freq_mhz: u32) -> &'static str {
    if freq_mhz < 3000 {
        "2.4 GHz"
    } else if freq_mhz < 5925 {
        "5 GHz"
    } else {
        "6 GHz"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ap(ssid: &str, freq: u32, signal: u8, in_use: bool) -> Ap {
        Ap {
            ssid: ssid.into(),
            freq_mhz: freq,
            signal,
            in_use,
            security: "WPA2".into(),
            ..Default::default()
        }
    }

    fn prof(ssid: &str, ts: u64) -> SavedProfile {
        SavedProfile {
            name: format!("{ssid}-{ts}"),
            uuid: format!("u{ts}"),
            timestamp: ts,
            ssid: ssid.into(),
        }
    }

    #[test]
    fn current_uses_in_use_ap() {
        let n = networks(
            &[
                ap("Lakeside", 2452, 70, false),
                ap("Lakeside", 5220, 45, true),
            ],
            &[],
            true,
        );
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].signal, 45);
        assert_eq!(n[0].freq_mhz, 5220);
        assert!(n[0].current);
    }

    #[test]
    fn in_use_is_not_current_until_device_connected() {
        let aps = [ap("Weak", 2412, 10, true), ap("Strong", 2412, 90, false)];
        let n = networks(&aps, &[], false);
        assert!(n.iter().all(|x| !x.current), "{n:?}");
        let names: Vec<_> = n.iter().map(|x| x.ssid.as_str()).collect();
        assert_eq!(names, ["Strong", "Weak"]);
    }

    #[test]
    fn others_use_strongest() {
        let n = networks(
            &[ap("A", 2412, 30, false), ap("A", 5180, 60, false)],
            &[],
            true,
        );
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].signal, 60);
        assert_eq!(n[0].freq_mhz, 5180);
    }

    #[test]
    fn sort_order() {
        let n = networks(
            &[
                ap("Strong", 2412, 90, false),
                ap("Cur", 2412, 10, true),
                ap("Mid", 2412, 50, false),
            ],
            &[],
            true,
        );
        let names: Vec<_> = n.iter().map(|x| x.ssid.as_str()).collect();
        assert_eq!(names, ["Cur", "Strong", "Mid"]);
    }

    #[test]
    fn pick_saved_latest() {
        let s = [prof("A", 10), prof("B", 99), prof("A", 20)];
        assert_eq!(pick_saved(&s, "A").unwrap().timestamp, 20);
        assert!(pick_saved(&s, "Z").is_none());
    }

    #[test]
    fn networks_attach_picked_profile() {
        let s = [prof("A", 10), prof("A", 20)];
        let n = networks(
            &[ap("A", 2412, 50, false), ap("B", 2412, 40, false)],
            &s,
            true,
        );
        assert_eq!(n[0].saved.as_ref().unwrap().timestamp, 20);
        assert!(n[1].saved.is_none());
    }

    #[test]
    fn secured_flag() {
        let mut n = networks(&[ap("A", 2412, 50, false)], &[], true).remove(0);
        assert!(n.secured());
        n.security = "--".into();
        assert!(!n.secured());
        n.security.clear();
        assert!(!n.secured());
    }

    #[test]
    fn icons_and_bands() {
        assert_eq!(signal_icon(75), "\u{F0928}");
        assert_eq!(signal_icon(74), "\u{F0925}");
        assert_eq!(signal_icon(25), "\u{F0922}");
        assert_eq!(signal_icon(0), "\u{F091F}");
        assert_eq!(band(2452), "2.4 GHz");
        assert_eq!(band(5220), "5 GHz");
        assert_eq!(band(5955), "6 GHz");
    }
}
