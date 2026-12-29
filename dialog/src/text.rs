//! What the originals do to text: backslash escapes and date patterns.

use chrono::{Datelike, FixedOffset, Local, NaiveDate, Offset, TimeZone};
use std::fmt::Write;
use std::io::{self, Read};
use std::path::Path;

/// The most text a dialog takes, in bytes.
pub const MOST: usize = 64 << 20;

/// The warning for a text that is.
pub fn cut_off(path: &Path) -> String {
    format!("rustop-dialog: {}: more than 64 MiB, the rest is left out\n", path.display())
}

/// The first `most` bytes, and whether there are more.
pub fn read_most(input: impl Read, most: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    input.take(most as u64 + 1).read_to_end(&mut bytes)?;
    let cut = bytes.len() > most;
    bytes.truncate(most);
    Ok((bytes, cut))
}

/// `read_most` of whatever the name opens, also a pipe. One that never ends is waited for until
/// it has given `most`, before there is a window: so do the originals.
pub fn read_file(path: &Path, most: usize) -> io::Result<(Vec<u8>, bool)> {
    read_most(std::fs::File::open(path)?, most)
}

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

/// GTK's label without the marks of its shortcut: `_` goes, `__` is one `_`.
pub fn without_mnemonic(label: &str) -> String {
    label.split("__").map(|part| part.replace('_', "")).collect::<Vec<_>>().join("_")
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

/// A part of a Qt date pattern.
enum Part {
    /// d dd ddd dddd M MM MMM MMMM yy yyyy: the letter and how many.
    Field(char, usize),
    Literal(char),
}

/// Text in single quotes is literal.
fn qt_parts(pattern: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rest = pattern;
    let mut quoted = false;
    while let Some(c) = rest.chars().next() {
        if c == '\'' {
            let double = rest.starts_with("''");
            if double {
                parts.push(Part::Literal('\''));
            } else {
                quoted = !quoted;
            }
            rest = &rest[1 + usize::from(double)..];
            continue;
        }
        let run = rest.chars().take(4).take_while(|x| *x == c).count();
        let field = match (c, run) {
            _ if quoted => None,
            ('d' | 'M', _) | ('y', 4) => Some(run),
            ('y', 2 | 3) => Some(2),
            _ => None,
        };
        parts.push(field.map_or(Part::Literal(c), |n| Part::Field(c, n)));
        rest = &rest[field.unwrap_or(1) * c.len_utf8()..];
    }
    parts
}

/// The date in a Qt date pattern.
pub fn qt_date(pattern: &str, year: i32, month: u32, day: u32) -> String {
    let Some(date) = NaiveDate::from_ymd_opt(year, month, day) else { return pattern.into() };
    let part = |part| match part {
        Part::Literal(c) => c.to_string(),
        Part::Field('d', 1) => date.day().to_string(),
        Part::Field('d', 2) => date.format("%d").to_string(),
        Part::Field('d', 3) => date.format("%a").to_string(),
        Part::Field('d', _) => date.format("%A").to_string(),
        Part::Field('M', 1) => date.month().to_string(),
        Part::Field('M', 2) => date.format("%m").to_string(),
        Part::Field('M', 3) => date.format("%b").to_string(),
        Part::Field('M', _) => date.format("%B").to_string(),
        Part::Field(_, 4) => date.format("%Y").to_string(),
        Part::Field(..) => date.format("%y").to_string(),
    };
    qt_parts(pattern).into_iter().map(part).collect()
}

/// The year, month and day of `text`, which is in a Qt date pattern. As for QDate, what the
/// pattern leaves out is 1900, January or 1, and a year of two digits is in the 1900s.
pub fn qt_parse(pattern: &str, text: &str) -> Option<(i32, u32, u32)> {
    let (mut year, mut month, mut day, mut weekday) = (1900, 1, 1, None);
    let mut rest = text;
    for part in qt_parts(pattern) {
        match part {
            Part::Literal(c) => rest = rest.strip_prefix(c)?,
            Part::Field(c @ ('d' | 'M'), n @ 3..) => {
                // The first week of January 2001 starts on a Monday.
                let name = |i: u32| {
                    let date = if c == 'd' { NaiveDate::from_ymd_opt(2001, 1, i) } else { NaiveDate::from_ymd_opt(2001, i, 1) };
                    date.map(|date| date.format(if c == 'd' { ["%a", "%A"] } else { ["%b", "%B"] }[n - 3]).to_string())
                };
                let starts = |name: &str| rest.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name));
                let (i, name) = (1..=if c == 'd' { 7 } else { 12 }).filter_map(|i| Some((i, name(i)?))).find(|(_, name)| starts(name))?;
                rest = &rest[name.len()..];
                if c == 'd' {
                    weekday = Some(i);
                } else {
                    month = i;
                }
            }
            Part::Field(c, n) => {
                let digits = rest.bytes().take(n.max(2)).take_while(u8::is_ascii_digit).count();
                if digits < n {
                    return None;
                }
                let number: u32 = rest[..digits].parse().ok()?;
                rest = &rest[digits..];
                match c {
                    'd' => day = number,
                    'M' => month = number,
                    _ => year = i32::try_from(number).ok()? + if n == 2 { 1900 } else { 0 },
                }
            }
        }
    }
    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    let fits = weekday.is_none_or(|w| w == date.weekday().number_from_monday());
    (rest.is_empty() && year > 0 && fits).then_some((year, month, day))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatever_opens_is_read_up_to_a_limit() {
        let dir = std::env::temp_dir().join(format!("rustop-dialog-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        // A named pipe, whose writer comes later.
        let pipe = dir.join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let to = pipe.clone();
        let writer = std::thread::spawn(move || std::fs::write(to, "a\nb\n"));
        assert_eq!(read_file(&pipe, 10).unwrap(), (b"a\nb\n".to_vec(), false));
        writer.join().unwrap().unwrap();
        // What a shell makes of `<(command)`.
        let (reader, mut writer) = io::pipe().unwrap();
        io::Write::write_all(&mut writer, b"short").unwrap();
        drop(writer);
        let fd = std::os::fd::AsRawFd::as_raw_fd(&reader);
        assert_eq!(read_file(Path::new(&format!("/dev/fd/{fd}")), 10).unwrap(), (b"short".to_vec(), false));

        std::fs::write(dir.join("a"), b"0123\xff").unwrap();
        for (most, want) in [(6, (&b"0123\xff"[..], false)), (5, (b"0123\xff", false)), (4, (b"0123", true))] {
            assert_eq!(read_file(&dir.join("a"), most).unwrap(), (want.0.to_vec(), want.1), "{most}");
        }
        assert_eq!(read_file(Path::new("/dev/zero"), 7).unwrap(), (vec![0; 7], true));
        assert_eq!(read_file(&dir, 10).unwrap_err().kind(), io::ErrorKind::IsADirectory);
        assert_eq!(read_file(&dir.join("missing"), 10).unwrap_err().kind(), io::ErrorKind::NotFound);
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
    #[test]
    fn dates_are_read_as_qdate_reads_them() {
        for (text, pattern, want) in [
            ("Mon Dec 28 2026", "ddd MMM d yyyy", Some((2026, 12, 28))),
            ("monday, december 28 2026", "dddd, MMMM d yyyy", Some((2026, 12, 28))),
            ("Tue Dec 28 2026", "ddd MMM d yyyy", None),
            ("28.12.26", "dd.MM.yy", Some((1926, 12, 28))),
            ("05/3/2026", "d/M/yyyy", Some((2026, 3, 5))),
            ("5", "d", Some((1900, 1, 5))),
            ("12/2026", "MM/yyyy", Some((2026, 12, 1))),
            ("20261228", "yyyyMMdd", Some((2026, 12, 28))),
            ("5 of March 26", "d 'of' MMMM yy", Some((1926, 3, 5))),
            ("2026-1-02", "yyyy-MM-dd", None),
            (" 2026-01-02 ", "yyyy-MM-dd", None),
            ("2026-02-30", "yyyy-MM-dd", None),
            ("0000-01-01", "yyyy-MM-dd", None),
            ("é", "MMM", None),
            ("", "d", None),
        ] {
            assert_eq!(qt_parse(pattern, text), want, "{text:?}");
        }
    }
}
