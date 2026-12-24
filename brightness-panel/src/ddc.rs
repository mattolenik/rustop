//! Monitor backlight over DDC/CI (`ddcutil`, VCP feature 0x10).
use rustop_common::run;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(10);

/// `(current, max)` from `ddcutil getvcp 10 --brief`, e.g. "VCP 10 C 100 100".
pub fn parse_vcp(s: &str) -> Option<(u32, u32)> {
    let mut w = s.split_whitespace();
    if (w.next(), w.next(), w.next()) != (Some("VCP"), Some("10"), Some("C")) {
        return None;
    }
    let cur = w.next()?.parse().ok()?;
    let max: u32 = w.next()?.parse().ok()?;
    (max > 0).then_some((cur, max))
}

pub fn percent(cur: u32, max: u32) -> u32 {
    cur * 100 / max
}

/// Raw VCP value for a percent, clamped to 100 %.
pub fn raw_for(pct: u32, max: u32) -> u32 {
    pct.min(100) * max / 100
}

pub fn read() -> Result<(u32, u32), String> {
    let out = run(&["ddcutil", "getvcp", "10", "--brief"], LIMIT)?;
    parse_vcp(&out).ok_or_else(|| "unexpected ddcutil output".to_string())
}

pub fn write(raw: u32) -> Result<(), String> {
    run(&["ddcutil", "setvcp", "10", &raw.to_string()], LIMIT).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_brief_output() {
        assert_eq!(parse_vcp("VCP 10 C 37 80"), Some((37, 80)));
        assert_eq!(parse_vcp("VCP 10 ERR"), None);
        assert_eq!(parse_vcp("VCP 10 C 5 0"), None);
    }

    #[test]
    fn percent_and_raw() {
        assert_eq!(percent(40, 80), 50);
        assert_eq!(raw_for(50, 80), 40);
        assert_eq!(raw_for(100, 100), 100);
        assert_eq!(raw_for(250, 100), 100); // clamped
        assert_eq!(raw_for(0, 100), 0);
    }
}
