//! Names for copies, links and new items. Bytes throughout: a name need not be text.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The longest name Linux's file systems take, in bytes.
pub const MAX: usize = 255;

/// The stem, and the extension with its dot; `.tar.gz` and its like are one extension.
/// A folder's name has no extension: do not ask.
pub fn split(name: &OsStr) -> (OsString, OsString) {
    let bytes = name.as_bytes();
    let mut at = match bytes.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 && dot + 1 < bytes.len() => dot,
        _ => bytes.len(),
    };
    if at < bytes.len() && at > 4 && bytes[at - 4..at].eq_ignore_ascii_case(b".tar") {
        at -= 4;
    }
    (OsStr::from_bytes(&bytes[..at]).into(), OsStr::from_bytes(&bytes[at..]).into())
}

/// `name` with `insert` before its extension, in at most `max` bytes: the stem is cut where it must be.
pub fn insert(name: &OsStr, insert: &str, folder: bool, max: usize) -> OsString {
    let (mut stem, mut ext) = if folder { (name.into(), OsString::new()) } else { split(name) };
    if ext.len() + insert.len() >= max {
        (stem, ext) = (name.into(), OsString::new());
    }
    let mut bytes = stem.into_vec();
    let room = max.saturating_sub(insert.len() + ext.len());
    if bytes.len() > room {
        // Not inside a UTF-8 letter, which has at most three bytes after its first.
        let cut = (room.saturating_sub(3)..=room).rev().find(|&i| bytes[i] & 0xC0 != 0x80);
        bytes.truncate(cut.unwrap_or(room));
    }
    bytes.extend_from_slice(insert.as_bytes());
    bytes.extend_from_slice(ext.as_bytes());
    OsString::from_vec(bytes)
}

/// Nothing for the first, then ` 2`, ` 3`, …
pub fn number(n: u32) -> String {
    if n > 1 { format!(" {n}") } else { String::new() }
}

/// `a copy.txt`, `a copy 2.txt`, …
pub fn copy(name: &OsStr, n: u32, folder: bool) -> OsString {
    insert(name, &format!(" copy{}", number(n)), folder, MAX)
}

/// The name itself, then `a 2.txt`, …: for keeping both of two.
pub fn both(name: &OsStr, n: u32, folder: bool) -> OsString {
    insert(name, &number(n), folder, MAX)
}

/// `a link.txt`, `a link 2.txt`, …
pub fn link(name: &OsStr, n: u32, folder: bool) -> OsString {
    insert(name, &format!(" link{}", number(n)), folder, MAX)
}

/// `New folder`, `New folder 2`, …
pub fn fresh(base: &str, n: u32) -> OsString {
    format!("{base}{}", number(n)).into()
}

/// The first of `name(1)`, `name(2)`, … that nothing in `dir` has, not even a broken link.
/// Another program can take it before it is used: make the file so that it fails then.
pub fn free(dir: &Path, name: impl Fn(u32) -> OsString) -> PathBuf {
    let mut n = 1;
    loop {
        let path = dir.join(name(n));
        if path.symlink_metadata().is_err() {
            return path;
        }
        n += 1;
    }
}

/// A name on one line, whatever is in it, to be shown.
pub fn one_line(name: &OsStr) -> String {
    name.to_string_lossy().chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// The name of what is at a path, to be shown; the path of what has none.
pub fn shown(path: &Path) -> String {
    one_line(path.file_name().unwrap_or(path.as_os_str()))
}

/// What the system or a command said went wrong, without the number that the system puts after it: "Permission denied
/// (os error 13)" is "Permission denied". Everything that is shown of an error goes through here.
pub fn plain(error: &str) -> String {
    let mut plain = String::new();
    let mut rest = error;
    while let Some(at) = rest.find(" (os error ") {
        let after = &rest[at + 11..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        // (Anything else in brackets is the command's own, and stays.)
        let number = digits > 0 && after[digits..].starts_with(')');
        plain.push_str(&rest[..if number { at } else { at + 11 }]);
        rest = &after[if number { digits + 1 } else { 0 }..];
    }
    plain + rest
}

/// The same as a sentence goes on with it after a colon: "“locked” can't be read: permission denied".
pub fn reason(error: &str) -> String {
    let plain = plain(error);
    let mut letters = plain.chars();
    match (letters.next(), letters.next()) {
        // (Not what begins with a name in capitals.)
        (Some(first), Some(second)) if first.is_uppercase() && (second.is_lowercase() || second == ' ') => first.to_lowercase().chain([second]).chain(letters).collect(),
        _ => plain,
    }
}

/// Why nothing can have this name.
pub fn problem(name: &OsStr) -> Option<&'static str> {
    let bytes = name.as_bytes();
    match bytes {
        b"" => Some("A name can't be empty"),
        b"." | b".." => Some("“.” and “..” are taken by the system"),
        _ if bytes.contains(&b'/') => Some("A name can't have a “/” in it"),
        _ if bytes.contains(&0) => Some("A name can't have a NUL character in it"),
        _ if bytes.len() > MAX => Some("The name is too long"),
        _ => None,
    }
}

/// A count as it is written: from ten thousand up with its digits in threes, as en_US has them ("9999", "12,345").
/// Every count that can get large is said with this.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    if n < 10_000 {
        return digits;
    }
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// "1 item", "12 items", "12,345 items".
pub fn items(n: u64) -> String {
    if n == 1 { "1 item".into() } else { format!("{} items", count(n)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(name: &str) -> &OsStr {
        name.as_ref()
    }

    #[test]
    fn a_stem_and_its_extension() {
        let is = |name: &str, stem: &str, ext: &str| assert_eq!(split(os(name)), (stem.into(), ext.into()), "{name}");
        is("a.txt", "a", ".txt");
        is("x.tar.gz", "x", ".tar.gz");
        is("x.tar.zst", "x", ".tar.zst");
        is("x.TAR.Gz", "x", ".TAR.Gz");
        is("x.tar", "x", ".tar");
        is(".tar.gz", ".tar", ".gz");
        is(".bashrc", ".bashrc", "");
        is("a.", "a.", "");
        is("a.b.c", "a.b", ".c");
        is("a", "a", "");
        is("", "", "");
    }

    #[test]
    fn names_of_copies_links_and_new_items() {
        assert_eq!([copy(os("a.txt"), 1, false), copy(os("a.txt"), 2, false)], ["a copy.txt", "a copy 2.txt"]);
        assert_eq!([both(os("a.txt"), 1, false), both(os("a.txt"), 2, false)], ["a.txt", "a 2.txt"]);
        assert_eq!([link(os("a.txt"), 1, false), link(os("a.txt"), 2, false)], ["a link.txt", "a link 2.txt"]);
        assert_eq!([fresh("New folder", 1), fresh("New folder", 2)], ["New folder", "New folder 2"]);
        assert_eq!(copy(os("v1.2"), 1, true), "v1.2 copy");
        assert_eq!(copy(OsStr::from_bytes(b"\xff\n%.x"), 1, false).as_bytes(), b"\xff\n% copy.x");
    }

    #[test]
    fn a_long_name_is_cut_to_fit() {
        let name = format!("{}.txt", "x".repeat(251));
        assert_eq!(copy(os(&name), 2, false), *format!("{} copy 2.txt", "x".repeat(244)));
        // Between two letters, not inside one: 125 of the two-byte letters fit.
        assert_eq!(copy(os(&"é".repeat(127)), 1, true), *format!("{} copy", "é".repeat(125)));
        // An "extension" that leaves no room is part of the name.
        assert_eq!(copy(os(&format!("a.{}", "x".repeat(253))), 1, false), *format!("a.{} copy", "x".repeat(248)));
        assert_eq!(copy(OsStr::from_bytes(&[0x80; 255]), 1, false).len(), 255);
        assert_eq!(both(os(&name), 1, false), *name);
    }

    #[test]
    fn free_skips_what_is_there() {
        let dir = std::env::temp_dir().join(format!("file-explorer-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let free = || free(&dir, |n| copy(os("a.txt"), n, false));
        assert_eq!(free(), dir.join("a copy.txt"));
        std::fs::write(dir.join("a copy.txt"), "").unwrap();
        std::os::unix::fs::symlink("gone", dir.join("a copy 2.txt")).unwrap();
        assert_eq!(free(), dir.join("a copy 3.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_error_is_said_without_its_number() {
        for (error, want, after_a_colon) in [
            ("Permission denied (os error 13)", "Permission denied", "permission denied"),
            ("rg: /a/b: Permission denied (os error 13)\nrg: /c: No such file (os error 2)", "rg: /a/b: Permission denied\nrg: /c: No such file", "rg: /a/b: Permission denied\nrg: /c: No such file"),
            ("UDisks2 says no", "UDisks2 says no", "UDisks2 says no"),
            ("I/O error (os error 5)", "I/O error", "I/O error"),
            ("A name (os error x) stays (os error 12", "A name (os error x) stays (os error 12", "a name (os error x) stays (os error 12"),
            ("Ünlesbar (os error 1)", "Ünlesbar", "ünlesbar"),
            ("", "", ""),
        ] {
            assert_eq!((plain(error).as_str(), reason(error).as_str()), (want, after_a_colon));
        }
    }

    #[test]
    fn problems() {
        for bad in ["", ".", "..", "a/b", "/", "a\0b", &"x".repeat(256)] {
            assert!(problem(os(bad)).is_some(), "{bad:?}");
        }
        for good in ["a", "...", ".a", "-rf", "a\nb", "%", " ", &"x".repeat(255)] {
            assert_eq!(problem(os(good)), None, "{good:?}");
        }
        assert_eq!(problem(OsStr::from_bytes(b"\xff")), None);
    }

    #[test]
    fn a_large_count_has_its_digits_in_threes() {
        for (n, want) in [(0, "0"), (999, "999"), (9_999, "9999"), (10_000, "10,000"), (115_109, "115,109"), (200_000, "200,000"), (1_234_567, "1,234,567"), (u64::MAX, "18,446,744,073,709,551,615")] {
            assert_eq!(count(n), want);
        }
        assert_eq!([items(0), items(1), items(21_573)], ["0 items", "1 item", "21,573 items"]);
    }
}
