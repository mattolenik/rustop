//! In what order entries are shown, under which headings, and which of them pass the filter.

use std::cmp::{Ordering, Reverse};
use std::ffi::OsStr;
use std::path::Path;
use std::time::SystemTime;

use rustop_common::dialog::files::{local_time, matches, unix_seconds};
use rustop_common::natural;

use crate::entry::{self, Entry, Kind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Created,
    Kind,
    /// The folder it is in; in the Trash, the one it was in.
    Location,
    /// In the Trash, when it was deleted; in Recent, when it was last used.
    Deleted,
    Permissions,
    Owner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
    pub folders_first: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroupBy {
    None,
    Kind,
    Modified,
    Size,
}

/// All that a pane asks of an order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub sort: Sort,
    pub group: GroupBy,
}

impl Order {
    /// Whether it goes by the kinds, so that it changes with what they are called.
    pub fn by_kind(self) -> bool {
        self.sort.key == SortKey::Kind || self.group == GroupBy::Kind
    }
}

/// How entries were put in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Ordered {
    /// None: they are in none.
    pub by: Option<Order>,
    /// When: the groups go by it until the next time. By a later day's they would be in another order.
    pub at: SystemTime,
    /// The headings, each with the place of the first entry under it.
    pub heads: Vec<(usize, String)>,
}

/// Puts entries in an order, and says where the headings go.
pub fn arrange(entries: &mut [Entry], by: Order, kind: KindOf) -> Ordered {
    let at = SystemTime::now();
    sort(entries, by.sort, kind);
    if by.group != GroupBy::None {
        entries.sort_by_cached_key(|e| group(e, by.group, at, kind));
    }
    Ordered { by: Some(by), at, heads: heads(entries, by.group, at, kind) }
}

/// The headings of entries that are in order: one wherever the group is another than before.
pub fn heads(entries: &[Entry], by: GroupBy, at: SystemTime, kind: KindOf) -> Vec<(usize, String)> {
    let mut heads = Vec::new();
    if by == GroupBy::None {
        return heads;
    }
    let mut last = None;
    for (i, e) in entries.iter().enumerate() {
        let now = group(e, by, at, kind);
        if last.as_ref() != Some(&now) {
            heads.push((i, now.1.clone()));
            last = Some(now);
        }
    }
    heads
}

/// What kind of thing an entry is, in words.
pub type KindOf = fn(&Entry) -> String;

/// By the name's extension: what `mime::kind` says too where the type is not known.
pub fn by_extension(e: &Entry) -> String {
    // A name that ends in a dot has an empty one, which is none.
    match (e.kind, Path::new(&e.name).extension().filter(|ext| !ext.is_empty())) {
        (Kind::Folder, _) => "Folder".into(),
        (Kind::Special, _) => "Special file".into(),
        (Kind::File, Some(ext)) => format!("{} file", ext.to_string_lossy().to_uppercase()),
        (Kind::File, None) => "File".into(),
    }
}

/// Entries that are equal by the key are in the order of their names, whatever the direction.
pub fn sort(entries: &mut [Entry], by: Sort, kind: KindOf) {
    // Every sort here is stable, so each keeps the order of the one before among equals.
    entries.sort_by(by_name);
    match by.key {
        SortKey::Name if by.descending => entries.reverse(),
        SortKey::Name => {}
        // A folder's size is a count that comes later, so among themselves folders stay by name.
        SortKey::Size => by_key(entries, by.descending, |e| (e.kind != Kind::Folder).then_some(e.size)),
        SortKey::Modified => by_key(entries, by.descending, |e| e.modified),
        SortKey::Created => by_key(entries, by.descending, |e| e.created),
        SortKey::Deleted => by_key(entries, by.descending, |e| e.deleted),
        SortKey::Kind => by_key(entries, by.descending, |e| kind(e).to_lowercase()),
        SortKey::Permissions => by_key(entries, by.descending, |e| e.mode & 0o7777),
        SortKey::Owner => by_key(entries, by.descending, |e| entry::owner(e.uid)),
        SortKey::Location => by_key(entries, by.descending, |e| e.origin.as_ref().unwrap_or(&e.path).parent().map(Path::to_owned)),
    }
    if by.folders_first {
        entries.sort_by_key(|e| e.kind != Kind::Folder);
    }
}

fn by_key<K: Ord>(entries: &mut [Entry], descending: bool, key: impl Fn(&Entry) -> K) {
    if descending {
        entries.sort_by_cached_key(|e| Reverse(key(e)));
    } else {
        entries.sort_by_cached_key(key);
    }
}

/// Names that look the same (not UTF-8, or from two folders) still have a fixed order.
fn by_name(a: &Entry, b: &Entry) -> Ordering {
    natural(&a.name.to_string_lossy(), &b.name.to_string_lossy()).then_with(|| a.path.cmp(&b.path))
}

/// The heading an entry goes under, with its rank among the headings.
pub fn group(e: &Entry, by: GroupBy, now: SystemTime, kind: KindOf) -> (u8, String) {
    let folder = e.kind == Kind::Folder;
    let (rank, title) = match by {
        GroupBy::None => (0, ""),
        // (Under the one heading that the other groupings have for them, a link to one too.)
        GroupBy::Kind if folder => (0, "Folders"),
        GroupBy::Kind => return (1, kind(e)),
        GroupBy::Modified => e.modified.and_then(|t| age(t, now)).unwrap_or((4, "Earlier")),
        GroupBy::Size if folder => (0, "Folders"),
        GroupBy::Size => match e.size {
            0 => (1, "Empty"),
            1..1_000_000 => (2, "Small"),
            1_000_000..100_000_000 => (3, "Medium"),
            _ => (4, "Large"),
        },
    };
    (rank, title.into())
}

/// By the local calendar; weeks start on Sunday. A time still to come counts as today.
fn age(t: SystemTime, now: SystemTime) -> Option<(u8, &'static str)> {
    let (then, today) = (local_time(unix_seconds(t))?, local_time(unix_seconds(now))?);
    let days = day(today) - day(then);
    Some(match days {
        ..=0 => (0, "Today"),
        1 => (1, "Yesterday"),
        _ if days <= i64::from(today.tm_wday) => (2, "This week"),
        _ if (then.tm_year, then.tm_mon) == (today.tm_year, today.tm_mon) => (3, "This month"),
        _ => (4, "Earlier"),
    })
}

/// The number of a local date's day, one more for each day whatever the clocks did.
fn day(date: libc::tm) -> i64 {
    let mut midnight = libc::tm { tm_hour: 0, tm_min: 0, tm_sec: 0, tm_isdst: 0, ..date };
    // SAFETY: reads and normalises the `tm` it is given.
    unsafe { libc::timegm(&mut midnight) }.div_euclid(24 * 3600)
}

/// Whether a name contains the text, in any case; with `*` or `?`, whether it matches the pattern.
pub fn passes(filter: &str, name: &OsStr) -> bool {
    // (Every name of a huge folder is asked about.)
    if filter.is_empty() {
        true
    } else if filter.contains(['*', '?']) {
        matches(&[filter.into()], name)
    } else {
        name.to_string_lossy().to_lowercase().contains(&filter.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn file(name: &str, size: u64) -> Entry {
        Entry { size, ..Entry::bare(name.into(), Kind::File) }
    }

    fn folder(name: &str) -> Entry {
        Entry::bare(name.into(), Kind::Folder)
    }

    fn sorted(mut all: Vec<Entry>, key: SortKey, descending: bool, folders_first: bool) -> Vec<String> {
        sort(&mut all, Sort { key, descending, folders_first }, by_extension);
        all.iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn folders_first_for_every_key_and_direction() {
        use SortKey::*;
        for key in [Name, Size, Modified, Created, Kind, Location, Deleted, Permissions, Owner] {
            for descending in [false, true] {
                let names = sorted(vec![file("a", 0), folder("m"), file("z", 9), folder("b")], key, descending, true);
                assert!(names[..2].contains(&"m".into()) && names[..2].contains(&"b".into()), "{key:?} {descending} {names:?}");
            }
        }
        assert_eq!(sorted(vec![folder("m"), file("a", 0)], Name, false, false), ["a", "m"]);
    }

    #[test]
    fn names_in_natural_order() {
        let all = || ["b", "A", "img10", "img2"].map(|n| file(n, 0)).to_vec();
        assert_eq!(sorted(all(), SortKey::Name, false, true), ["A", "b", "img2", "img10"]);
        assert_eq!(sorted(all(), SortKey::Name, true, true), ["img10", "img2", "b", "A"]);
    }

    #[test]
    fn ties_by_name() {
        let all = || vec![file("c10", 1), file("b", 5), file("c2", 1), file("a", 1)];
        assert_eq!(sorted(all(), SortKey::Size, false, true), ["a", "c2", "c10", "b"]);
        assert_eq!(sorted(all(), SortKey::Size, true, true), ["b", "a", "c2", "c10"]);
        // A folder's size is a count that comes later: folders stay in the order of their names.
        let folders = vec![Entry { size: 9, ..folder("a") }, Entry { size: 1, ..folder("b") }];
        assert_eq!(sorted(folders, SortKey::Size, false, true), ["a", "b"]);
    }

    #[test]
    fn a_dot_at_the_end_is_no_extension() {
        let kinds = ["a.", "a", ".x", "a.tar.gz"].map(|name| by_extension(&file(name, 0)));
        assert_eq!(kinds, ["File", "File", "File", "GZ file"]);
    }

    #[test]
    fn by_kind_and_by_place() {
        let all = vec![file("/b/x.txt", 0), file("/a/y.txt", 0), file("/c/w.md", 0)];
        assert_eq!(sorted(all.clone(), SortKey::Kind, false, true), ["w.md", "x.txt", "y.txt"]);
        assert_eq!(sorted(all.clone(), SortKey::Location, false, true), ["y.txt", "x.txt", "w.md"]);
        // In the Trash the place is where it was.
        let mut trashed = all;
        trashed[1].origin = Some("/z/y.txt".into());
        assert_eq!(sorted(trashed, SortKey::Location, false, true), ["x.txt", "w.md", "y.txt"]);
    }

    #[test]
    fn groups() {
        // Noon of a local Wednesday, 2026-07-15.
        // SAFETY: all zeros is a `tm`; `mktime` reads and fixes up the one it is given.
        let noon = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_isdst) = (126, 6, 15, 12, -1);
            libc::mktime(&mut tm)
        };
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(noon as u64);
        let ago = |hours: u64| {
            let e = Entry { modified: Some(now - Duration::from_secs(hours * 3600)), ..file("f", 0) };
            group(&e, GroupBy::Modified, now, by_extension).1
        };
        let days = |days: u64| ago(days * 24);
        assert_eq!([ago(0), ago(11), ago(13), days(1)], ["Today", "Today", "Yesterday", "Yesterday"]);
        // Weeks start on Sunday, the 12th.
        assert_eq!([days(3), days(4), days(14), days(15), days(40)], ["This week", "This month", "This month", "Earlier", "Earlier"]);
        let ahead = Entry { modified: Some(now + Duration::from_secs(90_000)), ..file("f", 0) };
        assert_eq!(group(&ahead, GroupBy::Modified, now, by_extension).1, "Today");
        assert_eq!(group(&file("f", 0), GroupBy::Modified, now, by_extension).1, "Earlier");

        let size = |e: Entry| group(&e, GroupBy::Size, now, by_extension);
        let sizes = [size(folder("d")), size(file("f", 0)), size(file("f", 500_000)), size(file("f", 5_000_000)), size(file("f", 500_000_000))];
        assert!(sizes.is_sorted_by(|a, b| a.0 < b.0));
        assert_eq!(sizes.map(|s| s.1), ["Folders", "Empty", "Small", "Medium", "Large"]);

        let kind = |e: Entry| group(&e, GroupBy::Kind, now, by_extension);
        assert!(kind(folder("d")) < kind(file("a.c", 0)));
        assert_eq!(kind(file("a.c", 0)).1, "C file");
    }

    #[test]
    fn filter() {
        for (filter, name, want) in [
            ("", "x", true),
            ("rea", "README.md", true),
            ("*.MD", "README.md", true),
            ("a?c", "abc", true),
            ("a?c", "abbc", false),
            ("x", "README.md", false),
            ("[a]", "b[A]", true), // no wildcard: brackets are themselves
        ] {
            assert_eq!(passes(filter, name.as_ref()), want, "{filter} {name}");
        }
    }
}
