//! Pure parsers for `nmcli -t` output.

use crate::terse::split;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ap {
    pub ssid: String,
    pub bssid: String,
    pub freq_mhz: u32,
    pub chan: u32,
    pub signal: u8,
    pub security: String,
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SavedProfile {
    pub name: String,
    pub uuid: String,
    pub timestamp: u64,
    pub ssid: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceInfo {
    pub ipv4: Option<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub ipv6: Vec<String>,
}

fn parse_ap(line: &str) -> Option<Ap> {
    let f = split(line);
    if f.len() != 7 || f[1].is_empty() {
        return None;
    }
    let freq_mhz = f[3].trim_end_matches("MHz").trim().parse().ok()?;
    Some(Ap {
        in_use: f[0] == "*",
        ssid: f[1].clone(),
        bssid: f[2].clone(),
        freq_mhz,
        chan: f[4].parse().ok()?,
        signal: f[5].parse().ok()?,
        security: f[6].clone(),
    })
}

/// Fields `IN-USE,SSID,BSSID,FREQ,CHAN,SIGNAL,SECURITY`.
pub fn parse_wifi_list(out: &str) -> Vec<Ap> {
    out.lines().filter_map(parse_ap).collect()
}

/// Fields `NAME,UUID,TYPE,TIMESTAMP`; only Wi-Fi profiles are kept.
pub fn parse_connections(out: &str) -> Vec<(String, String, u64)> {
    out.lines()
        .filter_map(|line| {
            let f = split(line);
            if f.len() != 4 || f[2] != "802-11-wireless" {
                return None;
            }
            Some((f[0].clone(), f[1].clone(), f[3].parse().unwrap_or(0)))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WifiDevice {
    pub name: String,
    pub state: String,
}

impl WifiDevice {
    /// Fully connected; NM marks the AP in use while still activating
    /// (`connecting (…)`), which doesn't count.
    pub fn connected(&self) -> bool {
        self.state == "connected" || self.state.starts_with("connected (")
    }
}

/// Fields `DEVICE,TYPE,STATE`: the first device of type `wifi`.
pub fn wifi_device(out: &str) -> Option<WifiDevice> {
    out.lines().find_map(|line| {
        let f = split(line);
        (f.len() == 3 && f[1] == "wifi" && !f[0].is_empty()).then(|| WifiDevice {
            name: f[0].clone(),
            state: f[2].clone(),
        })
    })
}

pub fn parse_radio(out: &str) -> Option<bool> {
    match out.trim() {
        "enabled" => Some(true),
        "disabled" => Some(false),
        _ => None,
    }
}

/// `nmcli -t device show <dev>` output.
pub fn parse_device_show(out: &str) -> DeviceInfo {
    let mut info = DeviceInfo::default();
    for line in out.lines() {
        let Some((key, _)) = line.split_once(':') else {
            continue;
        };
        let f = split(line);
        let value = f[1..].join(":");
        if value.is_empty() {
            continue;
        }
        if key == "IP4.ADDRESS[1]" {
            info.ipv4 = Some(value);
        } else if key == "IP4.GATEWAY" {
            info.gateway = Some(value);
        } else if key.starts_with("IP4.DNS[") {
            info.dns.push(value);
        } else if key.starts_with("IP6.ADDRESS[") && !value.starts_with("fe80::") {
            info.ipv6.push(value);
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = include_str!("testdata/wifi_list.txt");
    const ESC: &str = include_str!("testdata/wifi_list_escapes.txt");
    const CONNS: &str = include_str!("testdata/connections.txt");
    const SHOW: &str = include_str!("testdata/device_show.txt");

    #[test]
    fn parses_live_list() {
        let aps = parse_wifi_list(LIST);
        assert!(!aps.is_empty());
        assert_eq!(aps.iter().filter(|a| a.in_use).count(), 1);
        assert!(aps.iter().all(|a| a.freq_mhz > 2000));
    }

    #[test]
    fn ssid_with_escapes() {
        let ssids: Vec<_> = parse_wifi_list(ESC).into_iter().map(|a| a.ssid).collect();
        assert_eq!(ssids, ["a:b", "back\\slash", "café net"]);
    }

    #[test]
    fn connections_keep_wifi_only() {
        let c = parse_connections(CONNS);
        assert!(
            c.iter()
                .all(|(n, _, _)| n != "lo" && !n.starts_with("Wired"))
        );
        assert!(c.iter().any(|(n, _, _)| n == "Lakeside"));
    }

    #[test]
    fn device_show_fields() {
        let d = parse_device_show(SHOW);
        assert!(d.ipv4.is_some());
        assert!(d.gateway.is_some());
        assert!(!d.dns.is_empty());
        assert!(d.ipv6.iter().all(|a| !a.starts_with("fe80::")));
    }

    #[test]
    fn snapshot_without_device() {
        assert_eq!(
            wifi_device("lo:loopback:connected (externally)\nenp4s0:ethernet:unavailable\n"),
            None
        );
        let d = wifi_device(include_str!("testdata/devices.txt")).unwrap();
        assert_eq!(d.name, "wlan0");
        assert_eq!(d.state, "connected");
        assert!(d.connected());
    }

    #[test]
    fn device_states() {
        let dev =
            |state: &str| wifi_device(&format!("lo:loopback:x\nwlan0:wifi:{state}\n")).unwrap();
        for s in ["connected", "connected (externally)"] {
            assert!(dev(s).connected(), "{s}");
        }
        for s in [
            "connecting (configuring)",
            "connecting (need authentication)",
            "connecting (getting IP configuration)",
            "disconnected",
            "deactivating",
            "unavailable",
        ] {
            let d = dev(s);
            assert_eq!(d.state, s);
            assert!(!d.connected(), "{s}");
        }
    }

    #[test]
    fn radio_states() {
        assert_eq!(parse_radio("enabled\n"), Some(true));
        assert_eq!(parse_radio("disabled\n"), Some(false));
        assert_eq!(parse_radio(""), None);
    }
}
