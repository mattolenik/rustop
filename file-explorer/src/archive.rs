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

/// The endings an archive can be made with. `bsdtar` knows them in small letters only, and makes a plain tar for any other.
pub const FORMATS: [&str; 8] = [".zip", ".7z", ".tar", ".tar.gz", ".tgz", ".tar.zst", ".tar.xz", ".tar.bz2"];

/// Which of `FORMATS` a name ends in, in letters of any size: the longest, so that `a.tar.gz` is not another's, and
/// `a.tar.zip`, a zip of a tar, is a zip.
pub fn format(name: &OsStr) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    let ends = |format: &&str| name.len() > format.len() && name.as_bytes().ends_with(format.as_bytes());
    FORMATS.into_iter().filter(ends).max_by_key(|format| format.len())
}

/// Packs the sources, in the format that the archive's name ends in, one of `FORMATS`. None when they are not all in one folder.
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

/// Unpacks it into a folder that is there. Nothing gets outside of that: without `-P` `bsdtar` refuses a name
/// with `..`, takes the `/` off an absolute one, and writes nothing by way of a link that the archive made.
pub fn extract(archive: &Path, into: &Path) -> Vec<OsString> {
    ["bsdtar".as_ref(), "-xf".as_ref(), archive.as_os_str(), "-C".as_ref(), into.as_os_str()].map(OsStr::to_owned).into()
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
        assert_eq!(extract(zip, "/e".as_ref()), ["bsdtar", "-xf", "/d/x.zip", "-C", "/e"]);
    }

    #[test]
    fn formats() {
        for (name, ending) in [("a.zip", Some(".zip")), ("a.b.TAR.Gz", Some(".tar.gz")), ("A.7Z", Some(".7z")), ("backup.tar.zip", Some(".zip")), ("backup.tar.7z", Some(".7z")), ("a.tar.gz", Some(".tar.gz")), ("a.tar", Some(".tar")), ("a.txt", None), ("a.gz", None), ("a", None), (".zip", None)] {
            assert_eq!(format(name.as_ref()), ending, "{name}");
        }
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
    fn folder_names() {
        for (archive, folder) in [("a.tar.gz", "a"), ("A.TAR.GZ", "A"), ("a.zip", "a"), ("a.b.7z", "a.b"), ("a", "a"), (".zip", ".zip")] {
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
