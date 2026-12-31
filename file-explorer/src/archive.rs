//! Archives: which files are ones, and `bsdtar`'s commands for them.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::names;

/// Whether `bsdtar` unpacks it, by its type or, where that tells nothing, by its name.
pub fn is_archive(mime: &str, name: &OsStr) -> bool {
    let kind = mime.strip_prefix("application/").unwrap_or_default();
    // `x-tar`, and `x-compressed-tar`, `x-xz-compressed-tar`, … for the compressed ones.
    let known = ["zip", "x-tar", "x-tarz", "x-7z-compressed", "vnd.rar", "x-rar", "x-rar-compressed", "x-cd-image", "x-iso9660-image", "vnd.efi.iso"];
    let ext = names::split(name).1.to_ascii_lowercase();
    let ext = ext.as_bytes();
    let named: [&[u8]; 9] = [b".zip", b".tar", b".7z", b".rar", b".iso", b".tgz", b".tbz2", b".txz", b".tzst"];
    known.contains(&kind) || kind.ends_with("-compressed-tar") || ext.starts_with(b".tar.") || named.contains(&ext)
}

/// Packs the sources, in the format that the archive's name ends in. None when they are not all in one folder.
// shortcut: the names are arguments, which the system limits to 2 MB together, about 30 000 names; pass them by `--null -T -` if anyone selects more.
pub fn compress(sources: &[PathBuf], archive: &Path) -> Option<Vec<OsString>> {
    let folder = sources.first()?.parent()?;
    let mut argv: Vec<OsString> = ["bsdtar".as_ref(), "-a".as_ref(), "-cf".as_ref(), archive.as_os_str(), "-C".as_ref(), folder.as_os_str(), "--".as_ref()].map(OsStr::to_owned).into();
    for source in sources {
        let name = source.file_name().filter(|_| source.parent() == Some(folder))?;
        // After the `--` too `bsdtar` takes `-C` for the option, and `@name` for an archive to add the contents of.
        let odd = matches!(name.as_bytes().first(), Some(b'-' | b'@'));
        argv.push(if odd { Path::new(".").join(name).into() } else { name.into() });
    }
    Some(argv)
}

/// Prints the names in it, one a line. No `--`: `-f` would take it for the archive.
pub fn list(archive: &Path) -> Vec<OsString> {
    ["bsdtar".as_ref(), "-tf".as_ref(), archive.as_os_str()].map(OsStr::to_owned).into()
}

/// Unpacks it into a folder that is there. Nothing gets outside of that: without `-P` `bsdtar` refuses a name
/// with `..`, takes the `/` off an absolute one, and writes nothing by way of a link that the archive made.
pub fn extract(archive: &Path, into: &Path) -> Vec<OsString> {
    ["bsdtar".as_ref(), "-xf".as_ref(), archive.as_os_str(), "-C".as_ref(), into.as_os_str()].map(OsStr::to_owned).into()
}

/// The one name at the top that everything in a listing is under.
pub fn single_top(listing: &str) -> Option<String> {
    let mut tops = listing.lines().filter_map(|line| line.split('/').find(|part| !matches!(*part, "" | ".")));
    let top = tops.next()?;
    tops.all(|other| other == top).then(|| top.into())
}

/// The folder an archive is unpacked into: `a.tar.gz` into `a`.
pub fn folder_name(archive: &OsStr) -> OsString {
    names::split(archive).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commands() {
        let (a, b, zip) = (PathBuf::from("/d/a"), PathBuf::from("/d/b c"), Path::new("/d/x.zip"));
        assert_eq!(compress(&[a.clone(), b], zip).unwrap(), ["bsdtar", "-a", "-cf", "/d/x.zip", "-C", "/d", "--", "a", "b c"]);
        assert_eq!(compress(&[a, "/e/a".into()], zip), None);
        assert_eq!((compress(&[], zip), compress(&["/".into()], zip)), (None, None));
        assert_eq!(list(zip), ["bsdtar", "-tf", "/d/x.zip"]);
        assert_eq!(extract(zip, "/e".as_ref()), ["bsdtar", "-xf", "/d/x.zip", "-C", "/e"]);
    }

    #[test]
    fn odd_names_stay_one_argument() {
        let names: [&[u8]; 5] = [b"-C", b"@x", b"\xff\n%", b" a  b ", b"--"];
        let sources = names.map(|name| Path::new("/d").join(OsStr::from_bytes(name)));
        let argv = compress(&sources, "/d/-x.zip".as_ref()).unwrap();
        let expected: [&[u8]; 5] = [b"./-C", b"./@x", b"\xff\n%", b" a  b ", b"./--"];
        assert_eq!((&argv[3], &argv[7..]), (&"/d/-x.zip".into(), &expected.map(|name| OsStr::from_bytes(name).to_owned())[..]));
    }

    #[test]
    fn single_tops() {
        for (listing, top) in [("a/\na/b\na/c/d\n", Some("a")), ("a\nb\n", None), ("./a/x\n", Some("a")), ("./\n./a/\n./a/x\n", Some("a")), ("a\n", Some("a")), ("a/x\nab/x\n", None), ("", None), ("./\n", None)] {
            assert_eq!(single_top(listing).as_deref(), top, "{listing:?}");
        }
    }

    #[test]
    fn folder_names() {
        for (archive, folder) in [("a.tar.gz", "a"), ("a.zip", "a"), ("a.b.7z", "a.b"), ("a", "a"), (".zip", ".zip")] {
            assert_eq!(folder_name(archive.as_ref()), folder);
        }
        assert_eq!(folder_name(OsStr::from_bytes(b"\xff.zip")).as_bytes(), b"\xff");
    }

    #[test]
    fn archives() {
        for mime in ["zip", "x-tar", "x-compressed-tar", "x-zstd-compressed-tar", "x-7z-compressed", "vnd.rar", "x-cd-image"] {
            assert!(is_archive(&format!("application/{mime}"), "a".as_ref()), "{mime}");
        }
        for name in ["a.zip", "A.ZIP", "a.tar", "a.tar.gz", "a.tar.zst", "a.tgz", "a.7z", "a.rar", "a.iso"] {
            assert!(is_archive("application/octet-stream", name.as_ref()), "{name}");
        }
        for (mime, name) in [("text/plain", "zip"), ("application/gzip", "a.gz"), ("application/vnd.oasis.opendocument.text", "a.odt"), ("", "a.targz"), ("", ".zip")] {
            assert!(!is_archive(mime, name.as_ref()), "{name}");
        }
    }
}
