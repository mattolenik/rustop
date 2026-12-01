//! Parsing of `iw dev <if> link` output.
#![allow(dead_code)] // consumed by later tasks

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LinkInfo {
    pub dbm: Option<i32>,
    pub rx: Option<String>,
    pub tx: Option<String>,
}

/// Keep only the number and unit of a bitrate, e.g. `130.0 MBit/s`.
fn bitrate(v: &str) -> Option<String> {
    let mut it = v.split_whitespace();
    let n = it.next()?;
    let unit = it.next()?;
    n.parse::<f64>().ok()?;
    Some(format!("{n} {unit}"))
}

pub fn parse_link(out: &str) -> LinkInfo {
    let mut info = LinkInfo::default();
    for line in out.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("signal:") {
            info.dbm = v.split_whitespace().next().and_then(|n| n.parse().ok());
        } else if let Some(v) = line.strip_prefix("rx bitrate:") {
            info.rx = bitrate(v);
        } else if let Some(v) = line.strip_prefix("tx bitrate:") {
            info.tx = bitrate(v);
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_fields() {
        let l = parse_link(include_str!("testdata/iw_link.txt"));
        assert!(l.dbm.unwrap() < 0);
        assert!(l.rx.unwrap().ends_with("/s"));
        assert!(l.tx.unwrap().ends_with("/s"));
        let n = parse_link(include_str!("testdata/iw_not_connected.txt"));
        assert_eq!(n, LinkInfo::default());
    }
}
