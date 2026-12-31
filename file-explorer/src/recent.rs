//! The files used lately, from `recently-used.xbel`, which the applications that open files write.

use std::cmp::Reverse;
use std::path::PathBuf;

use rustop_common::dialog::files::places::from_uri;
use rustop_common::dialog::markup;

const MAX: usize = 200;

/// The local files and when each was used last, in seconds, newest first. Whether they still exist is not looked at.
pub fn parse(xbel: &str) -> Vec<(PathBuf, i64)> {
    let mut files: Vec<_> = xbel.split("<bookmark").skip(1).filter_map(bookmark).collect();
    files.sort_by_key(|&(_, modified)| Reverse(modified));
    files.truncate(MAX);
    files
}

/// Reads the attributes that follow `<bookmark`. Another element, as `<bookmark:application`, has no space there.
fn bookmark(mut rest: &str) -> Option<(PathBuf, i64)> {
    let (mut path, mut modified) = (None, None);
    while path.is_none() || modified.is_none() {
        let (name, after) = rest.strip_prefix(|c: char| c.is_ascii_whitespace())?.split_once('=')?;
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = after[1..].split_once(quote)?;
        match name.trim() {
            "href" => path = Some(from_uri(&markup::decode(value, true)?)?),
            "modified" => modified = Some(seconds(value)?),
            _ => {}
        }
        rest = after;
    }
    path.zip(modified)
}

/// Of a time as `2026-03-20T02:53:59.338176Z`; it is always written in UTC.
fn seconds(time: &str) -> Option<i64> {
    let (date, time) = time.split_once('T')?;
    let numbers = |text: &str, between: char| text.split(between).map(|n| n.parse::<u16>().ok().map(i32::from)).collect::<Option<Vec<_>>>();
    let (date, time) = (numbers(date, '-')?, numbers(time.get(..8)?, ':')?);
    let (&[year, month, day], &[hour, minute, second]) = (&date[..], &time[..]) else { return None };
    // SAFETY: numbers, and a pointer that may be null.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec) = (year - 1900, month - 1, day, hour, minute, second);
    // SAFETY: a valid `tm` of this function's own.
    Some(unsafe { libc::timegm(&mut tm) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_parses() {
        // As GLib writes it.
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks">
  <bookmark href="sftp://host/a" added="2026-03-20T02:53:59.333872Z" modified="2026-03-20T02:53:59.338176Z" visited="2026-03-20T02:53:59.333873Z">
  </bookmark>
  <bookmark href="file:///home/m/this%20&amp;%20that" added="2026-03-20T02:53:59.333872Z" modified="2026-03-20T02:53:59.338176Z" visited="2026-03-20T02:53:59.333873Z">
    <info>
      <metadata owner="http://freedesktop.org">
        <mime:mime-type type="text/plain"/>
        <bookmark:applications>
          <bookmark:application name="x" exec="&apos;x %u&apos;" modified="2026-04-20T02:53:59.333873Z" count="1"/>
        </bookmark:applications>
      </metadata>
    </info>
  </bookmark>
</xbel>"#;
        assert_eq!(parse(text), [(PathBuf::from("/home/m/this & that"), 1_773_975_239)]);
    }

    #[test]
    fn the_newest_two_hundred() {
        let text: String = (0..250).map(|i| format!("<bookmark modified='2026-01-01T00:{:02}:{:02}Z' href='file:///{i}'/>", i / 60, i % 60)).collect();
        let files = parse(&text);
        assert_eq!((files.len(), &files[0].0, &files[199].0), (200, &PathBuf::from("/249"), &PathBuf::from("/50")));
    }

    #[test]
    fn recent_survives_nonsense() {
        let good = r#"<bookmark href="file:///a" modified="1970-01-01T00:00:01Z">"#;
        for bad in [
            "",
            "<bookmark",
            "<bookmark ",
            "<bookmark href",
            "<bookmark href=",
            "<bookmark href=é",
            "<bookmark href=\"file:///b",
            "<bookmark href=\"file:///b\"modified=\"1970-01-01T00:00:01Z\">",
            "<bookmark href=\"file:///b\" modified=\"\">",
            "<bookmark href=\"file:///b\" modified=\"T\">",
            "<bookmark href=\"file:///b\" modified=\"1970-01-01T00:00:é1Z\">",
            "<bookmark href=\"file:///b\" modified=\"99999-01-01T00:00:01Z\">",
            "<bookmark href=\"file:///b%\" modified=\"1970-01-01T00:00:01Z\">",
            "<bookmark modified=\"1970-01-01T00:00:01Z\">",
            "\0<<>>&&\"'",
        ] {
            assert_eq!(parse(bad), [], "{bad}");
            assert_eq!(parse(&format!("{bad}{good}")).last(), Some(&("/a".into(), 1)), "{bad}");
        }
    }
}
