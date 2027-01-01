//! The files used lately, from `recently-used.xbel`, which the applications that open files write.

use std::cmp::Reverse;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rustop_common::dialog::files::places::from_uri;
use rustop_common::dialog::markup;

use crate::entry::{self, Entry};

const MAX: usize = 200;

/// The files used last of those that this `recently-used.xbel` names and that are still there, each with when that was. It blocks.
// shortcut: a file on a mount that hangs holds up Recent (and nothing else: `worker::Apart`), which then says that it does not answer; look at each file with a limit if that is met.
pub fn list(xbel: &Path) -> Result<Vec<Entry>, String> {
    let text = match std::fs::read(xbel) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()), // nothing was opened yet
        read => read.map_err(|e| e.to_string())?,
    };
    let used = |(path, at): (PathBuf, i64)| {
        let at = u64::try_from(at).ok().and_then(|at| UNIX_EPOCH.checked_add(Duration::from_secs(at)));
        Some(Entry { deleted: at, ..entry::read(&path).ok()? })
    };
    Ok(parse(&String::from_utf8_lossy(&text)).into_iter().filter_map(used).take(MAX).collect())
}

/// The local files and when each was used last, in seconds, newest first. Whether they still exist is not looked at.
pub fn parse(xbel: &str) -> Vec<(PathBuf, i64)> {
    let mut files: Vec<_> = xbel.split("<bookmark").skip(1).filter_map(bookmark).collect();
    files.sort_by_key(|&(_, modified)| Reverse(modified));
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
    fn those_that_are_still_there() {
        let dir = std::env::temp_dir().join(format!("file-explorer-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a folder")).unwrap();
        let xbel = dir.join("recently-used.xbel");
        assert_eq!(list(&xbel), Ok(Vec::new()), "no file, nothing recent");
        std::fs::write(dir.join("f"), "text").unwrap();
        let mark = |name: &str| format!("<bookmark href='file://{}/{name}' modified='2026-01-01T00:00:00Z'/>", dir.display());
        std::fs::write(&xbel, ["f", "gone", "a%20folder"].map(mark).concat()).unwrap();
        let found: Vec<_> = list(&xbel).unwrap().into_iter().map(|e| (e.path, e.kind, e.size > 0)).collect();
        assert_eq!(list(&xbel).unwrap()[0].deleted, Some(UNIX_EPOCH + Duration::from_secs(1_767_225_600)));
        assert_eq!((&found[0], &found[1].0, found.len()), (&(dir.join("f"), entry::Kind::File, true), &dir.join("a folder"), 2));
        std::fs::remove_file(&xbel).unwrap();
        std::fs::create_dir(&xbel).unwrap();
        assert!(list(&xbel).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_newest_two_hundred() {
        let dir = std::env::temp_dir().join(format!("file-explorer-recent-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mark = |i: u32| format!("<bookmark modified='2026-01-01T00:{:02}:{:02}Z' href='file://{}/{i}'/>", i / 60, i % 60, dir.display());
        std::fs::write(dir.join("xbel"), (0..250).map(mark).collect::<String>()).unwrap();
        // The newest thirty are gone: they take no older one's place.
        (0..220).for_each(|i| std::fs::write(dir.join(i.to_string()), "").unwrap());
        let files = list(&dir.join("xbel")).unwrap();
        assert_eq!((files.len(), &files[0].path, &files[199].path), (200, &dir.join("219"), &dir.join("20")));
        std::fs::remove_dir_all(&dir).unwrap();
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
