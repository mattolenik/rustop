//! Civil dates and place-local time without chrono.
use std::time::{SystemTime, UNIX_EPOCH};

/// Days since 1970-01-01 (Hinnant).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    (y, m, d)
}

/// Parses `YYYY-MM-DD`, ignoring anything after (e.g. `THH:MM`).
pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let b = s.as_bytes().get(..10)?;
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let p = &b[r];
        p.iter()
            .all(u8::is_ascii_digit)
            .then(|| p.iter().fold(0, |a, c| a * 10 + u32::from(c - b'0')))
    };
    let (y, m, d) = (num(0..4)? as i32, num(5..7)?, num(8..10)?);
    // Round-trip rejects Feb 30, month 13, day 0.
    (civil_from_days(days_from_civil(y, m.clamp(1, 12), d.max(1))) == (y, m, d)
        && (1..=12).contains(&m)
        && d >= 1)
        .then_some((y, m, d))
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocalNow {
    pub date: String,
    pub hour: u8,
    pub minute: u8,
}

pub fn local_now(utc_secs: i64, offset_secs: i32) -> LocalNow {
    let t = utc_secs + i64::from(offset_secs);
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    LocalNow {
        date: format!("{y:04}-{m:02}-{d:02}"),
        hour: (s / 3600) as u8,
        minute: (s % 3600 / 60) as u8,
    }
}

/// 0 = Sunday.
pub fn weekday(date: &str) -> Option<usize> {
    let (y, m, d) = parse_date(date)?;
    Some((days_from_civil(y, m, d) + 4).rem_euclid(7) as usize)
}

pub fn short_weekday(date: &str) -> &'static str {
    const N: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    weekday(date).map_or("?", |i| N[i])
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 2)), (2026, 12, 2));
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }
    #[test]
    fn local_now_applies_offset() {
        let t = days_from_civil(2026, 12, 2) * 86400 + 7 * 3600 + 30 * 60;
        assert_eq!(
            local_now(t, -8 * 3600),
            LocalNow {
                date: "2026-12-01".into(),
                hour: 23,
                minute: 30
            }
        );
    }
    #[test]
    fn weekdays() {
        assert_eq!(weekday("2026-12-02"), Some(3));
        assert_eq!(short_weekday("2026-12-06"), "Sun");
        assert_eq!(short_weekday("junk"), "?");
    }
    #[test]
    fn parse_date_accepts_datetime() {
        assert_eq!(parse_date("2026-12-02T14:00"), Some((2026, 12, 2)));
        assert_eq!(parse_date("2026-13-02"), None);
    }
    #[test]
    fn parse_date_rejects_bad() {
        for s in [
            "2026-02-30",
            "2026-00-10",
            "2026-12-00",
            "é026-12-02",
            "2026",
            "",
            "2026-1a-02",
        ] {
            assert_eq!(parse_date(s), None, "{s}");
        }
    }
}
