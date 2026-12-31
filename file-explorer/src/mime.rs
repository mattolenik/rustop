//! What type a file is, by its name or its first bytes; the type's icon names and its description.

use std::collections::{HashMap, HashSet};
use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock, RwLock};

use crate::entry::{Entry, Kind};
use crate::order::by_extension;

/// The type of a file whose name tells nothing.
pub const UNKNOWN: &str = "application/octet-stream";

/// A pattern's weight and type.
type Weighed = (u32, String);

/// The patterns that tell capitals from small letters in the second, the others in the first and in small letters.
type ByCase<T> = [T; 2];

/// The shared MIME database, as far as names and icons go.
#[derive(Default)]
pub struct Db {
    /// Patterns without a wildcard.
    literals: ByCase<HashMap<String, Weighed>>,
    /// Those that are `*` and an ending with a dot in front, by the ending: nearly all.
    endings: ByCase<HashMap<String, Weighed>>,
    others: ByCase<Vec<(CString, Weighed)>>,
    /// The generic icon of a type.
    generic: HashMap<String, String>,
}

/// The user's folder of the database first, then the system's: every one that programs put their types in.
fn folders() -> Vec<PathBuf> {
    rustop_common::icons::data_dirs("mime")
}

impl Db {
    /// Of the texts of `globs2` and `generic-icons`. Of two lines that say the same of different types the first counts.
    pub fn parse(globs2: &str, generic_icons: &str) -> Db {
        let mut db = Db::default();
        for line in globs2.lines().filter(|line| !line.starts_with('#')) {
            let mut parts = line.splitn(4, ':');
            let (Some(Ok(weight)), Some(mime), Some(pattern)) = (parts.next().map(str::parse::<u32>), parts.next(), parts.next()) else { continue };
            let case = parts.next().is_some_and(|flags| flags.split(',').any(|flag| flag == "cs"));
            let pattern = if case { pattern.to_owned() } else { pattern.to_lowercase() };
            let wild = |text: &str| text.contains(['*', '?', '[']);
            let case = usize::from(case);
            let map = match pattern.strip_prefix('*') {
                Some(ending) if ending.starts_with('.') && !wild(ending) => (&mut db.endings[case], ending.to_owned()),
                _ if !wild(&pattern) => (&mut db.literals[case], pattern),
                _ => {
                    db.others[case].extend(CString::new(pattern).ok().map(|pattern| (pattern, (weight, mime.into()))));
                    continue;
                }
            };
            let (map, key) = map;
            let known = map.entry(key).or_insert_with(|| (weight, mime.into()));
            if weight > known.0 {
                *known = (weight, mime.into());
            }
        }
        for (mime, icon) in generic_icons.lines().filter_map(|line| line.split_once(':')) {
            db.generic.entry(mime.into()).or_insert_with(|| icon.into());
        }
        db
    }

    /// The system's, read once. The worker is the first to ask for it, before it answers with a listing.
    pub fn system() -> &'static Db {
        static DB: OnceLock<Db> = OnceLock::new();
        DB.get_or_init(|| {
            let read = |name: &str| folders().iter().map(|folder| std::fs::read(folder.join(name)).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default()).collect::<Vec<_>>().join("\n");
            Db::parse(&read("globs2"), &read("generic-icons"))
        })
    }

    /// The type a name tells: a pattern that is the whole name comes first, then the heaviest, then
    /// the longest, then one that tells capitals from small letters.
    pub fn of_name(&self, name: &OsStr) -> Option<&str> {
        let name = name.to_string_lossy();
        let names = [name.to_lowercase(), name.into_owned()];
        let literal = [0, 1].into_iter().filter_map(|case| self.literals[case].get(&names[case])).max_by_key(|(weight, _)| *weight);
        if let Some((_, mime)) = literal {
            return Some(mime);
        }
        // Of equals the first one counts.
        let mut best: Option<((u32, usize, usize), &str)> = None;
        let mut take = |rank: (u32, usize, usize), mime| {
            if best.is_none_or(|(other, _)| rank > other) {
                best = Some((rank, mime));
            }
        };
        for case in [0, 1] {
            let name = &names[case];
            for (dot, _) in name.match_indices('.') {
                if let Some((weight, mime)) = self.endings[case].get(&name[dot..]) {
                    take((*weight, name.len() - dot + 1, case), mime);
                }
            }
            let Ok(name) = CString::new(name.as_str()) else { continue };
            for (pattern, (weight, mime)) in &self.others[case] {
                // SAFETY: two C strings that outlive the call.
                if unsafe { libc::fnmatch(pattern.as_ptr(), name.as_ptr(), 0) } == 0 {
                    take((*weight, pattern.as_bytes().len(), case), mime);
                }
            }
        }
        best.map(|(_, mime)| mime)
    }

    /// The names an icon theme may have for a type, the best first.
    pub fn icons(&self, mime: &str) -> Vec<String> {
        let media = mime.split('/').next().unwrap_or_default();
        let mut names = vec![mime.replace('/', "-")];
        names.extend(self.generic.get(mime).cloned());
        names.extend([format!("{media}-x-generic"), "unknown".into()]);
        names.dedup();
        names
    }
}

/// The type of a file by its first bytes: a few signatures, else text or not.
pub fn sniff(head: &[u8]) -> &'static str {
    const SIGNATURES: [(&[u8], &str); 8] = [
        // (As the MIME database calls it; `application/x-shellscript` is only another name of it there.)
        (b"#!", "text/x-shellscript"),
        (b"\x7fELF", "application/x-executable"),
        (b"%PDF-", "application/pdf"),
        (b"PK\x03\x04", "application/zip"),
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
    ];
    if head.is_empty() {
        return "application/x-zerosize";
    }
    let known = SIGNATURES.iter().find(|(start, _)| head.starts_with(start)).map(|(_, mime)| *mime);
    let text = || !head.iter().any(|b| b.is_ascii_control() && !b"\t\n\r\x0c\x1b".contains(b));
    known.unwrap_or_else(|| if text() { "text/plain" } else { UNKNOWN })
}

/// The type of an entry by its name; what it holds is not looked at.
pub fn of(e: &Entry) -> String {
    match e.kind {
        Kind::Folder => "inode/directory".into(),
        Kind::File => Db::system().of_name(&e.name).unwrap_or(UNKNOWN).into(),
        Kind::Special => UNKNOWN.into(),
    }
}

/// The type to open a file by: what its name tells, else its first bytes. It blocks: for a thread.
pub fn to_open(path: &Path) -> Result<String, String> {
    let name = path.file_name().unwrap_or_default();
    let failed = |e: std::io::Error| format!("“{}” can't be opened: {e}", name.display());
    let meta = path.metadata().map_err(failed)?;
    if meta.is_dir() {
        return Ok("inode/directory".into());
    }
    // Reading a pipe or a device could go on for ever.
    if !meta.is_file() {
        return Err(format!("“{}” is no file that can be opened", name.display()));
    }
    if let Some(mime) = Db::system().of_name(name) {
        return Ok(mime.into());
    }
    let mut head = Vec::new();
    File::open(path).and_then(|file| file.take(512).read_to_end(&mut head)).map_err(failed)?;
    // One with nothing in it, as New file makes, is there to be written in.
    Ok(if head.is_empty() { "text/plain" } else { sniff(&head) }.into())
}

/// The description in a type's file of the database: the comment in no language.
pub fn description(xml: &str) -> Option<String> {
    let (_, rest) = xml.split_once("<comment>")?;
    let (text, _) = rest.split_once("</comment>")?;
    let marks = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")];
    let text = marks.iter().fold(text.trim().to_owned(), |text, (mark, is)| text.replace(mark, is));
    Some(text).filter(|text| !text.is_empty())
}

/// Reads a type's description. It blocks: for a worker.
pub fn describe(mime: &str) -> Option<String> {
    folders().iter().find_map(|folder| description(&std::fs::read_to_string(folder.join(format!("{mime}.xml"))).ok()?))
}

/// The descriptions read so far, for `kind`, which can be given nothing but the entry.
static DESCRIBED: LazyLock<RwLock<HashMap<String, String>>> = LazyLock::new(Default::default);

/// From now on `kind` says this of the type.
pub fn described(mime: String, text: String) {
    DESCRIBED.write().unwrap_or_else(|e| e.into_inner()).insert(mime, text);
}

/// Reads the descriptions of these entries' types that are not known yet: before they are put in the order of their
/// kinds. It blocks: for a thread.
pub fn learn(entries: &[Entry]) {
    let types: HashSet<String> = entries.iter().map(of).collect();
    for mime in types {
        let known = DESCRIBED.read().unwrap_or_else(|e| e.into_inner()).contains_key(&mime);
        if let Some(text) = (!known).then(|| describe(&mime)).flatten() {
            described(mime, text);
        }
    }
}

/// What kind of thing an entry is, in words: its type's description, or the type itself until that
/// has been read; by the extension if there is no such type.
pub fn kind(e: &Entry) -> String {
    kind_as(e, of(e))
}

/// The same of one whose type is known better than by its name.
pub fn kind_as(e: &Entry, mime: String) -> String {
    let what = if e.kind == Kind::File && mime != UNKNOWN {
        DESCRIBED.read().unwrap_or_else(|e| e.into_inner()).get(&mime).cloned().unwrap_or(mime)
    } else {
        by_extension(e)
    };
    match (&e.link, e.broken) {
        (Some(_), true) => "Broken link".into(),
        (Some(_), false) => format!("Link to {what}"),
        (None, _) => what,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of_name(globs: &str, name: &str) -> Option<String> {
        Db::parse(globs, "").of_name(name.as_ref()).map(str::to_owned)
    }

    fn is(globs: &str, name: &str, want: &str) {
        assert_eq!(of_name(globs, name).as_deref(), Some(want), "{name}");
    }

    #[test]
    fn the_heaviest_then_the_longest_glob() {
        is("50:text/x-a:*.a\n60:text/x-b:*.a", "f.a", "text/x-b");
        is("60:text/x-b:*.a\n50:text/x-a:*.a", "f.a", "text/x-b");
        is("50:text/x-a:*.a\n50:text/x-b:*.a", "f.a", "text/x-a"); // the first
        let tar = "# a comment\n50:application/gzip:*.gz\n50:application/x-compressed-tar:*.tar.gz\n10:text/x-readme:readme*\n50:text/x-man:*.[1-9]\nnonsense\n50:x";
        is(tar, "a.tar.gz", "application/x-compressed-tar");
        is(tar, "a.b.gz", "application/gzip");
        is(tar, ".gz", "application/gzip");
        is(tar, "README.gz", "application/gzip");
        is(tar, "README.now", "text/x-readme");
        is(tar, "ls.1", "text/x-man");
        for name in ["gz", "a.gz.old", "", "ls.x", "a\nb"] {
            assert_eq!(of_name(tar, name), None, "{name}");
        }
        // A name that is not UTF-8 still has its ending.
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(Db::parse(tar, "").of_name(OsStr::from_bytes(b"\xff.gz")), Some("application/gzip"));
    }

    #[test]
    fn a_literal_name() {
        let globs = "50:text/x-makefile:Makefile\n90:text/x-any:make*\n50:text/x-cmake:CMakeLists.txt\n50:text/plain:*.txt";
        is(globs, "Makefile", "text/x-makefile");
        is(globs, "makefile", "text/x-makefile");
        is(globs, "CMakeLists.txt", "text/x-cmake");
        is(globs, "Makefile.am", "text/x-any");
    }

    #[test]
    fn case() {
        let globs = "50:text/plain:*.txt\n50:text/x-csrc:*.c\n50:text/x-csrc:*.c:cs\n50:text/x-c++src:*.C:cs\n50:application/x-core:core:cs";
        is(globs, "README.TXT", "text/plain");
        is(globs, "a.c", "text/x-csrc");
        is(globs, "a.C", "text/x-c++src");
        is(globs, "core", "application/x-core");
        assert_eq!(of_name(globs, "Core"), None);
        assert_eq!(of_name("50:text/x-c++src:*.C:cs", "a.c"), None);
    }

    #[test]
    fn icons_fall_back() {
        let db = Db::parse("", "text/x-rust:text-x-script\napplication/toml:text-x-generic\ntext/x-rust:later");
        assert_eq!(db.icons("text/x-rust"), ["text-x-rust", "text-x-script", "text-x-generic", "unknown"]);
        assert_eq!(db.icons("application/toml"), ["application-toml", "text-x-generic", "application-x-generic", "unknown"]);
        assert_eq!(db.icons("text/x-lua"), ["text-x-lua", "text-x-generic", "unknown"]);
    }

    #[test]
    fn sniffs() {
        for (head, want) in [
            (&b"#!/bin/sh\n"[..], "text/x-shellscript"),
            (b"\x7fELF\x02\x01", "application/x-executable"),
            (b"%PDF-1.7", "application/pdf"),
            (b"PK\x03\x04\x14\0", "application/zip"),
            (b"\x89PNG\r\n\x1a\n\0\0", "image/png"),
            (b"\xff\xd8\xff\xe0", "image/jpeg"),
            (b"GIF89a\x01", "image/gif"),
            (b"GIF87a\x01", "image/gif"),
            ("Grüße,\r\n\tM".as_bytes(), "text/plain"),
            (b"a\0b", "application/octet-stream"),
            (b"", "application/x-zerosize"),
        ] {
            assert_eq!(sniff(head), want, "{head:?}");
        }
    }

    #[test]
    fn the_type_to_open_a_file_by() {
        let dir = std::env::temp_dir().join(format!("file-explorer-to-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder.txt")).unwrap();
        // The name first, whatever is in it; without one that tells, the first bytes; a link by what it leads to.
        for (name, head, want) in [("a.txt", &b"%PDF-"[..], "text/plain"), ("bytes", b"%PDF-1.7", "application/pdf"), ("script", b"#!/bin/sh", "text/x-shellscript"), ("empty", b"", "text/plain"), ("other", b"a\0b", UNKNOWN)] {
            std::fs::write(dir.join(name), head).unwrap();
            assert_eq!(to_open(&dir.join(name)).as_deref(), Ok(want), "{name}");
        }
        std::os::unix::fs::symlink("bytes", dir.join("link")).unwrap();
        std::os::unix::fs::symlink("nowhere", dir.join("broken")).unwrap();
        assert_eq!(to_open(&dir.join("link")).as_deref(), Ok("application/pdf"));
        assert_eq!(to_open(&dir.join("folder.txt")).as_deref(), Ok("inode/directory"));
        assert!(to_open(&dir.join("broken")).unwrap_err().contains("broken"));
        assert!(to_open("/dev/null".as_ref()).unwrap_err().contains("null"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn description_is_the_plain_comment() {
        let xml = "<mime-type type=\"text/x\">\n  <!--made-->\n  <comment xml:lang=\"de\">Quelltext</comment>\n  <comment>C &amp; C++ &lt;source&gt;</comment>\n  <comment xml:lang=\"fr\">x</comment></mime-type>";
        assert_eq!(description(xml).as_deref(), Some("C & C++ <source>"));
        for none in ["", "<comment xml:lang=\"de\">x</comment>", "<comment>cut", "<comment></comment>"] {
            assert_eq!(description(none), None, "{none}");
        }
    }

    #[test]
    fn kinds() {
        let file = |name: &str| Entry::bare(format!("/d/{name}").into(), Kind::File);
        // By the extension where there is no type, whatever this system's database has.
        assert_eq!([kind(&file("a.no-such-type")), kind(&file("a.")), kind(&Entry::bare("/d/x.txt".into(), Kind::Folder))], ["NO-SUCH-TYPE file", "File", "Folder"]);
        assert_eq!(kind(&Entry { link: Some("x".into()), ..Entry::bare("/d/l".into(), Kind::Folder) }), "Link to Folder");
        assert_eq!(kind(&Entry { link: Some("x".into()), broken: true, ..file("l") }), "Broken link");
        assert_eq!(kind(&Entry::bare("/d/pipe.txt".into(), Kind::Special)), "Special file");
    }

    #[test]
    #[ignore = "asks this system's database and xdg-mime"]
    fn as_xdg_mime_says() {
        let dir = std::env::temp_dir().join(format!("file-explorer-mime-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // With something in them: of an empty file only that is said. On a desktop it does not know
        // xdg-mime asks `file`, which has no such database.
        for (name, head) in [("Cargo.toml", &b"[package]\n"[..]), ("a.png", b"\x89PNG\r\n\x1a\n"), ("a.tar.gz", b"\x1f\x8b\x08")] {
            let path = dir.join(name);
            std::fs::write(&path, head).unwrap();
            let out = std::process::Command::new("xdg-mime").env("XDG_CURRENT_DESKTOP", "GNOME").args(["query", "filetype"]).arg(&path).output().unwrap();
            let ours = of(&Entry::bare(path, Kind::File));
            assert_eq!(ours, String::from_utf8_lossy(&out.stdout).trim(), "{name}");
            assert!(describe(&ours).is_some());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
