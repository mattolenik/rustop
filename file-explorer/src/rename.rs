//! The rules of renaming several at once: the new names, what is wrong with them, and an order to rename in.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::names;

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    /// `case`: capitals and small letters are told apart.
    Replace { find: String, with: String, case: bool },
    /// Before the name, or after it and before its extension.
    Add { text: String, before: bool },
    /// A new name and a number of at least `digits` digits, counted up from `start`; the extension stays.
    Number { name: String, start: u64, digits: usize },
}

/// The new names, in the order given; `folders` says of each name whether it is a folder's, which has no extension.
/// Any of them can be one that nothing can have: ask `clashes`.
pub fn apply(rule: &Rule, names: &[OsString], folders: &[bool]) -> Vec<OsString> {
    let each = names.iter().zip(folders).enumerate();
    each.map(|(i, (name, &folder))| match rule {
        Rule::Replace { find, .. } if find.is_empty() => name.clone(),
        Rule::Replace { find, with, case } => replace(name, find, with, *case),
        Rule::Add { text, before: true } => [OsStr::new(text), name].into_iter().collect(),
        Rule::Add { text, before: false } => names::insert(name, text, folder, usize::MAX),
        Rule::Number { name: new, start, digits } => {
            let ext = if folder { OsString::new() } else { names::split(name).1 };
            let space = if new.is_empty() { "" } else { " " };
            // More digits than a name can have would make `format!` panic.
            let mut name = OsString::from(format!("{new}{space}{:0digits$}", start.saturating_add(i as u64), digits = (*digits).min(names::MAX)));
            name.push(ext);
            name
        }
    })
    .collect()
}

/// `find` is not empty. Bytes that are no text are kept.
fn replace(name: &OsStr, find: &str, with: &str, case: bool) -> OsString {
    let find_small: String = find.chars().flat_map(char::to_lowercase).collect();
    let mut out = Vec::new();
    for chunk in name.as_bytes().utf8_chunks() {
        let mut rest = chunk.valid();
        if case {
            out.extend_from_slice(rest.replace(find, with).as_bytes());
            rest = "";
        }
        while let Some(letter) = rest.chars().next() {
            let found = prefix(rest, &find_small);
            let len = found.unwrap_or(letter.len_utf8());
            out.extend_from_slice(if found.is_some() { with } else { &rest[..len] }.as_bytes());
            rest = &rest[len..];
        }
        out.extend_from_slice(chunk.invalid());
    }
    OsString::from_vec(out)
}

/// How much of the start of `text` is `small`, which is in small letters, but for the case. In bytes of `text`,
/// whose letters can be longer or shorter than their small ones.
fn prefix(text: &str, mut small: &str) -> Option<usize> {
    for (at, letter) in text.char_indices() {
        if small.is_empty() {
            return Some(at);
        }
        for letter in letter.to_lowercase() {
            small = small.strip_prefix(letter)?;
        }
    }
    small.is_empty().then_some(text.len())
}

/// What is wrong with each new name, if anything. `there` says whether something has a path now, a broken link too.
pub fn clashes(old: &[PathBuf], new: &[OsString], there: &dyn Fn(&Path) -> bool) -> Vec<Option<&'static str>> {
    let targets: Vec<PathBuf> = old.iter().zip(new).map(|(old, new)| old.with_file_name(new)).collect();
    let mut wanted: HashMap<&Path, usize> = HashMap::new();
    for target in &targets {
        *wanted.entry(target).or_default() += 1;
    }
    let old: HashSet<&PathBuf> = old.iter().collect();
    let each = targets.iter().zip(new);
    each.map(|(target, new)| {
        names::problem(new).or_else(|| {
            if wanted[target.as_path()] > 1 {
                Some("Two items would have this name")
            } else if !old.contains(target) && there(target) {
                Some("Something else has this name")
            } else {
                None
            }
        })
    })
    .collect()
}

/// Whether what is at `to` is the thing at `from` itself, by a name that only has other capitals: some file systems
/// (FAT, exFAT) take both for one name. Looks at the disk.
pub fn itself(from: &Path, to: &Path) -> bool {
    let small = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let file = |path: &Path| path.symlink_metadata().map(|m| (m.dev(), m.ino())).ok();
    small(from) == small(to) && file(from).is_some_and(|from| Some(from) == file(to))
}

/// The items that these pairs rename, as they are called before it: one that goes on from where an earlier pair put it is the same item.
pub fn items(pairs: &[(PathBuf, PathBuf)]) -> Vec<&PathBuf> {
    let mut put = HashSet::new();
    let each = pairs.iter().filter_map(|(from, to)| {
        put.insert(to);
        (!put.contains(from)).then_some(from)
    });
    each.collect()
}

/// The pairs (from, to) in an order in which no name is still taken when its turn comes, if there are no clashes;
/// backwards too, which undoes them. Those that change nothing are left out. A ring (a to b, b to a) goes through
/// a temporary name, which is looked for on the disk: call it off the UI thread.
pub fn order(mut pairs: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)> {
    pairs.retain(|(from, to)| from != to);
    // What is in a folder before the folder, whose new name would make its path another.
    pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.components().count()));
    let targets: HashSet<PathBuf> = pairs.iter().map(|(_, to)| to.clone()).collect();
    let mut left: HashMap<PathBuf, PathBuf> = pairs.iter().cloned().collect();
    let mut ordered = Vec::new();
    for (from, _) in pairs {
        // This one, the one that has the name it is to get, the one that has that one's, …
        let mut chain: Vec<(PathBuf, PathBuf)> = left.remove_entry(&from).into_iter().collect();
        while let Some(next) = chain.last().and_then(|(_, to)| left.remove_entry(to)) {
            chain.push(next);
        }
        if chain.last().is_some_and(|(_, to)| *to == from) {
            let temporary = temporary(&from, &targets);
            chain[0].0 = temporary.clone();
            ordered.push((from, temporary));
        }
        ordered.extend(chain.into_iter().rev());
    }
    ordered
}

/// `a 2.txt` for `a.txt`, `a.b 2` for a folder `a.b`, or the next that is free and that nothing is to get.
fn temporary(path: &Path, targets: &HashSet<PathBuf>) -> PathBuf {
    let folder = path.parent().unwrap_or(path);
    let is_folder = path.symlink_metadata().is_ok_and(|m| m.is_dir());
    let candidates = || (2..).map(|n| names::both(path.file_name().unwrap_or_default(), n, is_folder)).filter(|name| !targets.contains(&folder.join(name)));
    names::free(folder, |n| candidates().nth(n as usize - 1).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trash::rename_new;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    /// The rule on files with these names.
    fn files(rule: Rule, names: &[&str]) -> Vec<OsString> {
        apply(&rule, &names.iter().map(OsString::from).collect::<Vec<_>>(), &vec![false; names.len()])
    }

    fn replaced(find: &str, with: &str, case: bool, names: &[&str]) -> Vec<OsString> {
        files(Rule::Replace { find: find.into(), with: with.into(), case }, names)
    }

    fn pairs(dir: &Path, names: &[(&str, &str)]) -> Vec<(PathBuf, PathBuf)> {
        names.iter().map(|(from, to)| (dir.join(from), dir.join(to))).collect()
    }

    /// The clashes of renaming these in `/d`, where `others` are too.
    fn clash(names: &[(&str, &str)], others: &[&str]) -> Vec<Option<&'static str>> {
        let old: Vec<PathBuf> = names.iter().map(|(old, _)| Path::new("/d").join(old)).collect();
        let new: Vec<OsString> = names.iter().map(|(_, new)| new.into()).collect();
        clashes(&old, &new, &|path| old.iter().any(|old| old == path) || others.iter().any(|other| Path::new("/d").join(other) == path))
    }

    #[test]
    fn replace() {
        assert_eq!(replaced("IMG", "Trip", true, &["IMG_1.IMG", "img_2.jpg"]), ["Trip_1.Trip", "img_2.jpg"]);
        assert_eq!(replaced("IMG", "Trip", false, &["IMG_1.jpg", "img_2.Img", "x"]), ["Trip_1.jpg", "Trip_2.Trip", "x"]);
        assert_eq!(replaced("é", "e", false, &["ÉtÉ", "İé"]), ["ete", "İe"]);
        assert_eq!(replaced("aab", "x", false, &["AaAb", "aa"]), ["Ax", "aa"]);
        // Nothing to find changes nothing.
        assert_eq!(replaced("", "x", true, &["a"]), ["a"]);
        assert_eq!(replaced("", "x", false, &["a"]), ["a"]);
        // Bytes that are no text stay.
        for case in [true, false] {
            let rule = Rule::Replace { find: "a\n".into(), with: "b".into(), case };
            assert_eq!(apply(&rule, &[OsString::from_vec(b"\xffa\n\xfe%".into())], &[false]), [OsStr::from_bytes(b"\xffb\xfe%")]);
        }
    }

    #[test]
    fn add_before_and_after() {
        let add = |before| Rule::Add { text: "-x".into(), before };
        assert_eq!(files(add(false), &["a.txt", "b.tar.gz", ".rc"]), ["a-x.txt", "b-x.tar.gz", ".rc-x"]);
        assert_eq!(files(add(true), &["a.txt"]), ["-xa.txt"]);
        assert_eq!(apply(&add(false), &["v1.2".into()], &[true]), ["v1.2-x"]);
        // Too long is said, not cut.
        assert_eq!(files(add(false), &[&"n".repeat(254)])[0].len(), 256);
    }

    #[test]
    fn number() {
        let rule = |name: &str, start, digits| Rule::Number { name: name.into(), start, digits };
        assert_eq!(files(rule("Trip", 9, 3), &["b.jpg", "a.png"]), ["Trip 009.jpg", "Trip 010.png"]);
        assert_eq!(files(rule("", 1, 0), &["b.jpg"]), ["1.jpg"]);
        assert_eq!(apply(&rule("v", 1, 1), &["v1.2".into()], &[true]), ["v 1"]);
        // Numbers nobody means still give names, which `clashes` refuses.
        let far = files(rule("v", u64::MAX, usize::MAX), &["a", "b"]);
        assert!(far[0] == far[1] && far[0].len() > 255);
    }

    #[test]
    fn clash_two_into_one() {
        let two = clash(&[("a", "x"), ("b", "x"), ("c", "y")], &[]);
        assert!(two[0].is_some() && two[1].is_some() && two[2].is_none(), "{two:?}");
        // Into one that keeps its name.
        assert!(clash(&[("a", "b"), ("b", "b")], &[])[0].is_some());
        // The same name in two folders is no clash.
        assert_eq!(clashes(&["/d/a".into(), "/e/a".into()], &["x".into(), "x".into()], &|_| false), [None, None]);
    }

    #[test]
    fn clash_with_a_bystander() {
        let taken = clash(&[("a", "x"), ("b", "y")], &["x"]);
        assert!(taken[0].is_some() && taken[1].is_none(), "{taken:?}");
        assert_eq!(clash(&[("a", ""), ("b", "x/y")], &[]), ["", "x/y"].map(|name| crate::names::problem(name.as_ref())));
    }

    #[test]
    fn no_clash_when_the_holder_moves_away() {
        assert_eq!(clash(&[("a", "b"), ("b", "c")], &[]), [None, None]);
        assert_eq!(clash(&[("a", "b"), ("b", "a"), ("c", "c")], &[]), [None, None, None]);
    }

    #[test]
    fn order_handles_a_chain_and_a_swap() {
        let dir = std::env::temp_dir().join(format!("file-explorer-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("in")).unwrap();
        // First one that takes the name a temporary one would have; a chain; a swap; a ring of three; a folder and what is in it.
        let named = [("z", "s 2.txt"), ("a", "b"), ("b", "c"), ("c", "d"), ("s.txt", "t.txt"), ("t.txt", "s.txt"), ("1", "2"), ("2", "3"), ("3", "1"), ("in", "out"), ("in/x", "in/y"), ("in/y", "in/x")];
        for (from, _) in named.iter().filter(|(from, _)| *from != "in") {
            fs::write(dir.join(from), from).unwrap();
        }
        let ordered = order(pairs(&dir, &named));
        for (from, to) in &ordered {
            rename_new(from, to).unwrap_or_else(|e| panic!("{from:?} to {to:?}: {e}"));
        }
        for (from, to) in named.iter().filter(|(from, _)| *from != "in") {
            assert_eq!(fs::read_to_string(dir.join(to.replace("in/", "out/"))).unwrap(), *from);
        }
        assert_eq!((fs::read_dir(&dir).unwrap().count(), fs::read_dir(dir.join("out")).unwrap().count()), (10, 2));
        // As undoing does.
        for (from, to) in ordered.iter().rev() {
            rename_new(to, from).unwrap_or_else(|e| panic!("{to:?} back to {from:?}: {e}"));
        }
        for (from, _) in named.iter().filter(|(from, _)| *from != "in") {
            assert_eq!(fs::read_to_string(dir.join(from)).unwrap(), *from);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_in_a_ring_has_no_extension() {
        let dir = std::env::temp_dir().join(format!("file-explorer-rename-ring-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for name in ["photos.2024", "photos.2025"] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        let ordered = order(pairs(&dir, &[("photos.2024", "photos.2025"), ("photos.2025", "photos.2024")]));
        assert_eq!(ordered[0].1, dir.join("photos.2024 2"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unchanged_names_are_left_out() {
        let dir = Path::new("/d");
        assert_eq!(order(pairs(dir, &[("a", "a"), ("b", "c")])), pairs(dir, &[("b", "c")]));
    }
}
