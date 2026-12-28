//! What the originals do to text: backslash escapes and date patterns.

use chrono::{Datelike, FixedOffset, Local, NaiveDate, Offset, TimeZone};
use std::fmt::Write;

/// GLib's g_strcompress: \n \t \r \b \f \v, octal \NNN, any other \x → x.
pub fn compress(s: &str) -> String {
    let mut out = Vec::new();
    let mut rest = s.as_bytes();
    while let [byte, after @ ..] = rest {
        rest = after;
        if *byte != b'\\' {
            out.push(*byte);
            continue;
        }
        let [escaped, after @ ..] = rest else { break };
        rest = after;
        out.push(match escaped {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'b' => 8,
            b'f' => 12,
            b'v' => 11,
            b'0'..=b'7' => {
                let mut n = escaped - b'0';
                for _ in 0..2 {
                    let [digit @ b'0'..=b'7', after @ ..] = rest else { break };
                    n = n.wrapping_mul(8).wrapping_add(digit - b'0');
                    rest = after;
                }
                n
            }
            other => *other,
        });
    }
    // To the originals an escaped NUL is the end of the string.
    let end = out.iter().position(|b| *b == 0).unwrap_or(out.len());
    String::from_utf8_lossy(&out[..end]).into_owned()
}

/// strftime patterns through chrono; an invalid pattern gives the pattern itself.
pub fn strftime(pattern: &str, year: i32, month: u32, day: u32) -> String {
    let Some(midnight) = NaiveDate::from_ymd_opt(year, month, day).and_then(|d| d.and_hms_opt(0, 0, 0)) else { return pattern.into() };
    // A clock change can skip midnight.
    let offset = Local.offset_from_local_datetime(&midnight).earliest().map_or(FixedOffset::east_opt(0), |o| Some(o.fix()));
    let Some(time) = offset.and_then(|o| o.from_local_datetime(&midnight).single()) else { return pattern.into() };

    // Where GLib (in en_US) and chrono differ.
    let mut translated = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            translated.push(c);
            continue;
        }
        match chars.next() {
            Some('x') => translated.push_str("%m/%d/%Y"),
            Some('X') => translated.push_str("%r"),
            Some('c') => translated.push_str("%a %d %b %Y %r %Z"),
            Some('e') => translated.push_str(&format!("{day:\u{2007}>2}")),
            Some('k') => translated.push_str("\u{2007}0"),
            other => {
                translated.push('%');
                translated.extend(other);
            }
        }
    }
    let mut out = String::new();
    match write!(out, "{}", time.format(&translated)) {
        Ok(()) => out,
        Err(_) => pattern.into(),
    }
}

/// Qt date patterns: d dd ddd dddd M MM MMM MMMM yy yyyy, text in single quotes literal.
pub fn qt_date(pattern: &str, year: i32, month: u32, day: u32) -> String {
    let Some(date) = NaiveDate::from_ymd_opt(year, month, day) else { return pattern.into() };
    let mut out = String::new();
    let mut rest = pattern;
    let mut quoted = false;
    while let Some(c) = rest.chars().next() {
        if c == '\'' {
            let double = rest.starts_with("''");
            if double {
                out.push('\'');
            } else {
                quoted = !quoted;
            }
            rest = &rest[1 + usize::from(double)..];
            continue;
        }
        let run = rest.chars().take(4).take_while(|x| *x == c).count();
        let (used, text) = match (c, run) {
            _ if quoted => (1, c.to_string()),
            ('d', 1) => (1, date.day().to_string()),
            ('d', 2) => (2, date.format("%d").to_string()),
            ('d', 3) => (3, date.format("%a").to_string()),
            ('d', _) => (4, date.format("%A").to_string()),
            ('M', 1) => (1, date.month().to_string()),
            ('M', 2) => (2, date.format("%m").to_string()),
            ('M', 3) => (3, date.format("%b").to_string()),
            ('M', _) => (4, date.format("%B").to_string()),
            ('y', 4) => (4, date.format("%Y").to_string()),
            ('y', 2 | 3) => (2, date.format("%y").to_string()),
            _ => (1, c.to_string()),
        };
        out.push_str(&text);
        rest = &rest[used * c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        assert_eq!(compress(r"a\nb\tc\\d\101\q"), "a\nb\tc\\dAq");
        assert_eq!(compress("trailing\\"), "trailing");
        // As GLib answers them.
        for (s, want) in [(r"\303\251", "é"), (r"\8", "8"), (r"\1013", "A3"), (r"a\0b", "a"), (r"\b\f\v\r", "\x08\x0c\x0b\r"), ("é\\é", "éé"), ("", "")] {
            assert_eq!(compress(s), want, "{s:?}");
        }
        assert_eq!(compress(r"\377"), "\u{fffd}");
    }
    #[test]
    fn dates() {
        assert_eq!(strftime("%Y-%m-%d", 2026, 12, 28), "2026-12-28");
        assert_eq!(strftime("%m/%d/%Y", 2024, 2, 3), "02/03/2024");
        assert_eq!(qt_date("yyyy-MM-dd", 2026, 12, 28), "2026-12-28");
        assert_eq!(qt_date("ddd MMM d yyyy", 2026, 12, 28), "Mon Dec 28 2026");
        assert_eq!(qt_date("d 'of' MMMM yy", 2026, 3, 5), "5 of March 26");
    }
    #[test]
    fn strftime_answers_as_glib() {
        // GLib pads %e with a figure space, and takes %x and %X from the locale.
        for (pattern, want) in [
            ("%e.%m.", "\u{2007}3.02."),
            ("%-d/%-m", "3/2"),
            ("%x", "02/03/2024"),
            ("%X", "12:00:00 AM"),
            ("%H:%M %k", "00:00 \u{2007}0"),
            ("%A %B %j %y", "Saturday February 034 24"),
            ("100%% é%d", "100% é03"),
            ("%%x", "%x"),
            ("no pattern", "no pattern"),
            ("", ""),
        ] {
            assert_eq!(strftime(pattern, 2024, 2, 3), want, "{pattern:?}");
        }
        assert_eq!(strftime("%e", 2024, 2, 13), "13");
        // Local midnight, whatever the time zone.
        let epoch: i64 = strftime("%s", 2024, 2, 3).parse().unwrap();
        assert!((epoch - 1_706_918_400).abs() <= 14 * 3600);
        for bad in ["%Q", "a%", "%"] {
            assert_eq!(strftime(bad, 2024, 2, 3), bad);
        }
        assert_eq!(strftime("%Y", 2024, 2, 31), "%Y");
    }
    #[test]
    fn qt_patterns() {
        for (pattern, want) in [
            ("dddd, MMMM d", "Saturday, February 3"),
            ("dd.MM.yy", "03.02.24"),
            ("'d''d' d", "d'd 3"),
            ("d 'open", "3 open"),
            ("''", "'"),
            ("y yyy", "y 24y"),
            ("ddddd", "Saturday3"),
            ("é/M", "é/2"),
        ] {
            assert_eq!(qt_date(pattern, 2024, 2, 3), want, "{pattern:?}");
        }
        assert_eq!(qt_date("yyyy", 2024, 2, 31), "yyyy");
    }
}
