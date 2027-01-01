//! The sidebar's places, bookmarks and devices, MIME types' patterns, and `file://` URIs.
//! Text in, values out: reading and writing the files is the caller's.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

/// The folder's own last component; "/" has none.
fn named(path: PathBuf) -> Place {
    Place { name: path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(), path }
}

/// One of the XDG user folders (`key`: `DOWNLOAD`, `TEMPLATES`, …) as `user_dirs` names it (the text of
/// ~/.config/user-dirs.dirs), if it is there. Home itself is none: that is how the file says "there is no such folder".
pub fn user_dir(home: &Path, user_dirs: &str, key: &str) -> Option<PathBuf> {
    let value = user_dirs.lines().rev().find_map(|line| line.trim().strip_prefix("XDG_")?.strip_prefix(key)?.strip_prefix("_DIR="))?;
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.strip_prefix('/').unwrap_or(rest)),
        None => Some(PathBuf::from(value)).filter(|p| p.is_absolute())?,
    };
    (path != home && path.is_dir()).then_some(path)
}

/// Home, then the XDG user folders that exist, from `user_dirs` (the text of ~/.config/user-dirs.dirs).
pub fn places(home: &Path, user_dirs: &str) -> Vec<Place> {
    let first = Place { name: "Home".into(), path: home.into() };
    let folders = ["DESKTOP", "DOCUMENTS", "DOWNLOAD", "MUSIC", "PICTURES", "VIDEOS"];
    std::iter::once(first).chain(folders.into_iter().filter_map(|key| user_dir(home, user_dirs, key)).map(named)).collect()
}

/// A bookmark line's folder and label; None for what is not a local folder.
fn bookmark(line: &str) -> Option<(PathBuf, &str)> {
    let line = line.trim_end_matches(['\n', '\r']);
    let (uri, label) = line.split_once(' ').unwrap_or((line, ""));
    Some((from_uri(uri)?, label.trim()))
}

/// GTK's bookmarks file: `file:///path optional label` per line.
pub fn bookmarks(text: &str) -> Vec<Place> {
    let place = |(path, label): (PathBuf, &str)| if label.is_empty() { named(path) } else { Place { name: label.into(), path } };
    text.lines().filter_map(bookmark).map(place).collect()
}

/// The file with `path` bookmarked; unchanged if it already is.
pub fn add_bookmark(text: &str, path: &Path) -> String {
    if text.lines().filter_map(bookmark).any(|(p, _)| p == path) {
        return text.into();
    }
    let newline = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    format!("{text}{newline}{}\n", to_uri(path))
}

/// The file without `path`'s line; every other line stays as it was.
pub fn remove_bookmark(text: &str, path: &Path) -> String {
    text.split_inclusive('\n').filter(|line| bookmark(line).is_none_or(|(p, _)| p != path)).collect()
}

/// The file with `path`'s bookmark named `label`; an empty one takes the name away, and it is the folder's again.
pub fn rename_bookmark(text: &str, path: &Path, label: &str) -> String {
    let label = label.replace(char::is_control, " "); // a line break would end the bookmark
    let rename = |line: &str| {
        if bookmark(line).is_none_or(|(p, _)| p != path) {
            return line.to_owned();
        }
        let end = &line[line.trim_end_matches(['\n', '\r']).len()..];
        let uri = line.trim_end_matches(['\n', '\r']).split(' ').next().unwrap_or_default();
        format!("{} {}", uri, label.trim()).trim_end().to_owned() + end
    };
    text.split_inclusive('\n').map(rename).collect()
}

/// The file with bookmark `from` in place `to`, counted as `bookmarks` lists them; the lines that
/// are no local folders stay where they are.
pub fn move_bookmark(text: &str, from: usize, to: usize) -> String {
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let slots: Vec<usize> = (0..lines.len()).filter(|&i| bookmark(lines[i]).is_some()).collect();
    if from == to || from.max(to) >= slots.len() {
        return text.into();
    }
    let mut moved: Vec<&str> = slots.iter().map(|&i| lines[i]).collect();
    let line = moved.remove(from);
    moved.insert(to, line);
    slots.into_iter().zip(moved).for_each(|(i, line)| lines[i] = line);
    // The last line may have had no end, and be another one now.
    let last = lines.len() - 1;
    lines.iter().enumerate().map(|(i, line)| if i < last && !line.ends_with('\n') { format!("{line}\n") } else { line.to_string() }).collect()
}

/// mountinfo writes space, tab, newline and backslash as `\` and three octal digits.
fn unescape(field: &str) -> PathBuf {
    let mut bytes = Vec::with_capacity(field.len());
    let mut rest = field.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let octal = (first == b'\\').then(|| after.get(..3)).flatten();
        match octal.and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[3..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    OsString::from_vec(bytes).into()
}

/// Every mount point and its file system's type, from the text of /proc/self/mountinfo.
pub fn mounts(mountinfo: &str) -> impl Iterator<Item = (PathBuf, &str)> {
    mountinfo.lines().filter_map(|line| {
        let (mount, fs) = line.split_once(" - ")?;
        Some((unescape(mount.split(' ').nth(4)?), fs.split(' ').next()?))
    })
}

/// The types of file systems that are another computer's.
pub const NETWORK: [&str; 10] = ["cifs", "smb3", "nfs", "nfs4", "sshfs", "fuse.sshfs", "fuse.rclone", "davfs", "9p", "ceph"];

/// Mounted volumes a user expects to see, from the text of /proc/self/mountinfo:
/// mount points under /run/media, /media and /mnt, and file systems of another computer (`NETWORK`).
pub fn devices(mountinfo: &str) -> Vec<Place> {
    const PSEUDO: [&str; 8] = ["autofs", "proc", "sysfs", "tmpfs", "devtmpfs", "devpts", "ramfs", "overlay"];
    let mut found: Vec<Place> = Vec::new();
    for (path, kind) in mounts(mountinfo) {
        let removable = is_removable(&path);
        let system = path == Path::new("/") || path == Path::new("/home") || path.starts_with("/boot");
        if !system && !PSEUDO.contains(&kind) && (removable || NETWORK.contains(&kind)) && !found.iter().any(|p| p.path == path) {
            found.push(named(path));
        }
    }
    found
}

/// Whether a mount point is where a person's volumes are mounted, not a part of the system.
pub fn is_removable(mount: &Path) -> bool {
    ["/run/media", "/media", "/mnt"].iter().any(|base| mount.starts_with(base) && mount != Path::new(base))
}

/// The patterns of a MIME type, from the text of /usr/share/mime/globs2 (`weight:type:glob`); `image/*` works.
pub fn mime_globs(globs2: &str, mime: &str) -> Vec<String> {
    let group = mime.strip_suffix('*').filter(|g| g.ends_with('/'));
    let mut seen = std::collections::HashSet::new();
    globs2
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split(':').skip(1);
            let (kind, glob) = (fields.next()?, fields.next()?);
            let wanted = group.map_or(kind == mime, |g| kind.starts_with(g));
            (wanted && glob != "__NOGLOBS__" && seen.insert(glob)).then(|| glob.to_string())
        })
        .collect()
}

/// A `file://` URI, percent-encoding every byte outside unreserved characters and '/'.
pub fn to_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// The path of a local `file://` URI; None for another scheme, another host or a broken escape.
pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let mut parts = rest.as_bytes().split(|&b| b == b'%');
    let mut bytes = parts.next()?.to_vec();
    for part in parts {
        let hex = part.get(..2).filter(|h| h.iter().all(u8::is_ascii_hexdigit))?;
        let byte = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
        // No path holds a NUL.
        if byte == 0 {
            return None;
        }
        bytes.push(byte);
        bytes.extend_from_slice(&part[2..]);
    }
    Some(OsString::from_vec(bytes).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_bookmarks_devices_globs_uris() {
        let home = std::env::temp_dir().join(format!("rustop-common-places-{}", std::process::id()));
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        let p = places(&home, "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_PICTURES_DIR=\"$HOME/nope\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n# c\n");
        assert_eq!(p.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Home", "Downloads"]);
        std::fs::remove_dir_all(&home).unwrap();

        let b = bookmarks("file:///home/m/my%20docs\nfile:///srv/x Work\nsftp://host/x Far\n");
        assert_eq!(b, [Place { name: "my docs".into(), path: "/home/m/my docs".into() }, Place { name: "Work".into(), path: "/srv/x".into() }]);
        assert_eq!(add_bookmark("file:///a\n", "/b c".as_ref()), "file:///a\nfile:///b%20c\n");
        assert_eq!(add_bookmark("file:///a", "/b".as_ref()), "file:///a\nfile:///b\n");
        assert_eq!(add_bookmark("file:///a\n", "/a".as_ref()), "file:///a\n");
        assert_eq!(remove_bookmark("file:///a\nfile:///b x\n", "/b".as_ref()), "file:///a\n");
        assert_eq!(remove_bookmark("sftp://h/ x\nfile:///b\n", "/b".as_ref()), "sftp://h/ x\n");

        assert_eq!(rename_bookmark("file:///a\n", "/a".as_ref(), "Work"), "file:///a Work\n");
        assert_eq!(rename_bookmark("sftp://h/ x\r\nfile:///a%20b Old name\r\nfile:///b", "/a b".as_ref(), " New\nname "), "sftp://h/ x\r\nfile:///a%20b New name\r\nfile:///b");
        assert_eq!(rename_bookmark("file:///b\nfile:///a Work", "/a".as_ref(), " "), "file:///b\nfile:///a");
        assert_eq!(rename_bookmark("file:///b\n", "/a".as_ref(), "x"), "file:///b\n");

        let marks = "file:///a\nsftp://h/ x\nfile:///b B\n\nfile:///c";
        assert_eq!(move_bookmark(marks, 0, 2), "file:///b B\nsftp://h/ x\nfile:///c\n\nfile:///a\n");
        assert_eq!(move_bookmark(marks, 2, 1), "file:///a\nsftp://h/ x\nfile:///c\n\nfile:///b B\n");
        for (from, to) in [(1, 1), (0, 3), (3, 0)] {
            assert_eq!(move_bookmark(marks, from, to), marks);
        }
        assert_eq!(move_bookmark("", 0, 1), "");

        let d = devices(concat!(
            "36 28 0:31 / /run/media/m/backup rw shared:1 - ext4 /dev/sdb1 rw\n",
            "22 1 0:20 / / rw - btrfs /dev/dm-0 rw\n",
            "40 28 0:40 / /home/m/nas rw - cifs //nas/x rw\n",
            "41 28 0:41 / /boot rw - vfat /dev/sda1 rw\n",
            "42 28 0:42 / /home rw - nfs4 nas:/home rw\n",
            "43 28 0:43 / /mnt/ram rw - tmpfs tmpfs rw\n",
            "44 28 0:44 / /media/My\\040Disk rw - exfat /dev/sdc1 rw\n",
            "45 28 0:45 / /home/m/cloud rw - fuse.rclone remote: rw\n",
            "46 28 0:46 / /srv/share rw - smb3 //nas/y rw\n",
        ));
        assert_eq!(d.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["backup", "nas", "My Disk", "cloud", "share"]);
        assert_eq!(d[2].path, std::path::Path::new("/media/My Disk"));

        let g = "# c\n50:image/png:*.png\n50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:text/plain:*.txt\n40:image/png:*.png:cs\n";
        assert_eq!(mime_globs(g, "image/jpeg"), ["*.jpg", "*.jpeg"]);
        assert_eq!(mime_globs(g, "image/*"), ["*.png", "*.jpg", "*.jpeg"]);

        assert_eq!(to_uri("/a b/ü#.txt".as_ref()), "file:///a%20b/%C3%BC%23.txt");
        assert_eq!(from_uri("file:///a%20b/%C3%BC%23.txt"), Some("/a b/ü#.txt".into()));
        assert_eq!(from_uri("file://localhost/x"), Some("/x".into()));
        for bad in ["http://x/y", "file://host/x", "file:///%zz", "file:///%00", "file:///%2"] {
            assert_eq!(from_uri(bad), None, "{bad}");
        }
        let odd = std::path::PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"/\xff%".to_vec()));
        assert_eq!(from_uri(&to_uri(&odd)), Some(odd));
    }
}
