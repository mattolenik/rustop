//! One listed item, and reading a folder. Everything here blocks: call it on a worker thread.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use rustop_common::users::Users;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Folder,
    File,
    /// A device, a socket or a pipe.
    Special,
}

impl Kind {
    fn of(t: fs::FileType) -> Kind {
        if t.is_dir() {
            Kind::Folder
        } else if t.is_file() || t.is_symlink() {
            Kind::File
        } else {
            Kind::Special
        }
    }
}

/// Of a link, `kind` is its target's; the size, times and permissions are the link's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: OsString,
    pub kind: Kind,
    /// Where a link points, as it is written in the link.
    pub link: Option<PathBuf>,
    /// A link that leads nowhere; its kind is `File`.
    pub broken: bool,
    /// A name with a dot in front, or one in the folder's `.hidden` file.
    pub hidden: bool,
    /// Of a folder, its own and not what is in it: how many entries it has is counted later, and a pane keeps that.
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    /// In the Trash: where it was.
    pub origin: Option<PathBuf>,
    /// When it came to be in the place that lists it: in the Trash, when it was deleted; in Recent, when it was last used.
    pub deleted: Option<SystemTime>,
    /// In the Trash: which record it had when it was listed (`trash::Item::record`).
    pub record: Option<crate::trash::RecordId>,
}

impl Entry {
    /// Only what a name and a kind tell.
    pub fn bare(path: PathBuf, kind: Kind) -> Entry {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_owned();
        Entry {
            hidden: name.as_bytes().starts_with(b"."),
            path,
            name,
            kind,
            link: None,
            broken: false,
            size: 0,
            modified: None,
            created: None,
            accessed: None,
            mode: 0,
            uid: 0,
            gid: 0,
            origin: None,
            deleted: None,
            record: None,
        }
    }
}

/// The entries of `dir`, in no order; its sub-folders are not read.
pub fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let found = fs::read_dir(dir)?;
    users(); // read here, before anybody asks whose an entry is
    let hidden = hidden_names(dir);
    let mut entries = Vec::new();
    for item in found {
        let item = item?;
        match entry(item.path(), &hidden) {
            Ok(e) => entries.push(e),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {} // gone since it was found
            // Such as a folder that may be read but not entered: the name is still there.
            Err(_) => entries.push(Entry::bare(item.path(), item.file_type().map_or(Kind::File, Kind::of))),
        }
    }
    Ok(entries)
}

/// One entry, as `list` has it.
pub fn read(path: &Path) -> io::Result<Entry> {
    users(); // as in `list`
    entry(path.into(), &path.parent().map(hidden_names).unwrap_or_default())
}

/// The same without the folder's `.hidden` file, which is not read for each of many: `hidden` goes by the dot alone.
pub fn read_itself(path: &Path) -> io::Result<Entry> {
    users();
    entry(path.into(), &HashSet::new())
}

fn users() -> &'static Users {
    static USERS: OnceLock<Users> = OnceLock::new();
    USERS.get_or_init(Users::load)
}

/// The name of a user, or the number if there is none.
pub fn owner(uid: u32) -> String {
    users().name(uid)
}

/// The same of a group.
pub fn group(gid: u32) -> String {
    groups().name(gid)
}

fn groups() -> &'static Users {
    static GROUPS: OnceLock<Users> = OnceLock::new();
    GROUPS.get_or_init(Users::groups)
}

/// As `ls` writes them: `rwxr-xr-x`.
pub fn permissions(mode: u32) -> String {
    let mut text: Vec<char> = (0..9).map(|i| if mode & 0o400 >> i != 0 { ['r', 'w', 'x'][i % 3] } else { '-' }).collect();
    for (bit, at, with_x, without) in [(0o4000, 2, 's', 'S'), (0o2000, 5, 's', 'S'), (0o1000, 8, 't', 'T')] {
        if mode & bit != 0 {
            text[at] = if text[at] == 'x' { with_x } else { without };
        }
    }
    text.into_iter().collect()
}

/// How many entries a folder has.
pub fn count(dir: &Path) -> Option<u64> {
    Some(fs::read_dir(dir).ok()?.count() as u64)
}

fn entry(path: PathBuf, hidden: &HashSet<OsString>) -> io::Result<Entry> {
    let meta = path.symlink_metadata()?;
    let mut e = Entry::bare(path, Kind::of(meta.file_type()));
    if meta.is_symlink() {
        e.link = fs::read_link(&e.path).ok();
        match fs::metadata(&e.path) {
            Ok(target) => e.kind = Kind::of(target.file_type()),
            Err(_) => e.broken = true,
        }
    }
    e.hidden |= hidden.contains(&e.name);
    e.size = meta.len();
    (e.modified, e.created, e.accessed) = (meta.modified().ok(), meta.created().ok(), meta.accessed().ok());
    (e.mode, e.uid, e.gid) = (meta.mode(), meta.uid(), meta.gid());
    Ok(e)
}

/// The names in the folder's `.hidden` file, one a line.
fn hidden_names(dir: &Path) -> HashSet<OsString> {
    let file = dir.join(".hidden");
    // Only a plain file of a sane size: reading a pipe would wait for ever.
    if !fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() < 1 << 20) {
        return HashSet::new();
    }
    let text = fs::read(&file).unwrap_or_default();
    text.split(|&b| b == b'\n').filter(|line| !line.is_empty()).map(|line| OsStr::from_bytes(line).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// An empty folder, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("file-explorer-entry-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fifo(path: &Path) {
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: a C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }

    #[test]
    fn permissions_as_ls_has_them() {
        for (mode, want) in [(0o100644, "rw-r--r--"), (0o040755, "rwxr-xr-x"), (0o104755, "rwsr-xr-x"), (0o102640, "rw-r-S---"), (0o041777, "rwxrwxrwt"), (0, "---------")] {
            assert_eq!(permissions(mode), want, "{mode:o}");
        }
        assert_eq!(owner(0), "root");
    }

    #[test]
    fn lists_what_is_there() {
        let t = Dir::new("kinds");
        let dir = &t.0;
        fs::write(dir.join("file"), "12345").unwrap();
        fs::set_permissions(dir.join("file"), fs::Permissions::from_mode(0o640)).unwrap();
        fs::create_dir_all(dir.join("folder/inner")).unwrap();
        symlink("file", dir.join("to-file")).unwrap();
        symlink("folder", dir.join("to-folder")).unwrap();
        symlink("gone", dir.join("broken")).unwrap();
        symlink("loop", dir.join("loop")).unwrap();
        fifo(&dir.join("fifo"));

        let all = list(dir).unwrap();
        assert_eq!(all.len(), 7);
        let is = |name: &str, kind: Kind, link: Option<&str>, broken: bool| {
            let e = all.iter().find(|e| e.name == name).unwrap();
            assert_eq!((e.kind, e.link.as_deref(), e.broken), (kind, link.map(Path::new), broken), "{name}");
            assert_eq!((e.path.clone(), e.hidden), (dir.join(name), false), "{name}");
            assert_eq!(*e, read(&dir.join(name)).unwrap());
        };
        is("file", Kind::File, None, false);
        is("folder", Kind::Folder, None, false);
        is("to-file", Kind::File, Some("file"), false);
        is("to-folder", Kind::Folder, Some("folder"), false);
        is("broken", Kind::File, Some("gone"), true);
        is("loop", Kind::File, Some("loop"), true);
        is("fifo", Kind::Special, None, false);

        let file = all.iter().find(|e| e.name == "file").unwrap();
        assert_eq!((file.size, file.mode & 0o7777), (5, 0o640));
        assert!(file.modified.is_some() && file.accessed.is_some());
        // SAFETY: only reads the process's own id.
        assert_eq!(file.uid, unsafe { libc::geteuid() });
        // The link's own size, not its target's.
        assert_eq!(all.iter().find(|e| e.name == "to-file").unwrap().size, 4);
    }

    #[test]
    fn hidden_by_dot_and_by_the_hidden_file() {
        let t = Dir::new("hidden");
        for name in [".a", "named", "shown"] {
            fs::write(t.0.join(name), "").unwrap();
        }
        fs::write(t.0.join(".hidden"), "named\nnot there\n").unwrap();
        let mut hidden: Vec<_> = list(&t.0).unwrap().into_iter().filter(|e| e.hidden).map(|e| e.name).collect();
        hidden.sort();
        assert_eq!(hidden, [".a", ".hidden", "named"]);
        assert!(read(&t.0.join("named")).unwrap().hidden);
    }

    #[test]
    fn a_hidden_file_that_is_a_pipe_is_not_waited_for() {
        let t = Dir::new("pipe");
        fifo(&t.0.join(".hidden"));
        assert_eq!(list(&t.0).unwrap().len(), 1);
    }

    #[test]
    fn names_that_are_not_text() {
        let t = Dir::new("bytes");
        let long = "x".repeat(255);
        for name in [&b"\xff\n%-x"[..], b"-rf", long.as_bytes()] {
            let name = OsStr::from_bytes(name);
            fs::write(t.0.join(name), "").unwrap();
            let all = list(&t.0).unwrap();
            let e = all.iter().find(|e| e.name == name).unwrap();
            assert_eq!(e.path, t.0.join(name));
        }
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_an_error() {
        let t = Dir::new("closed");
        assert!(list(&t.0.join("missing")).is_err());
        // SAFETY: only reads the process's own id.
        if unsafe { libc::geteuid() } == 0 {
            return; // root reads everything
        }
        fs::write(t.0.join("a"), "").unwrap();
        fs::set_permissions(&t.0, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(list(&t.0).is_err());
        assert_eq!(count(&t.0), None);
        // Names without facts, when the folder may be read but not entered.
        fs::set_permissions(&t.0, fs::Permissions::from_mode(0o400)).unwrap();
        let all = list(&t.0).unwrap();
        assert_eq!((all.len(), all[0].kind, all[0].modified), (1, Kind::File, None));
    }

    #[test]
    fn count_is_the_entries() {
        let t = Dir::new("count");
        assert_eq!(count(&t.0), Some(0));
        fs::write(t.0.join(".a"), "").unwrap();
        fs::create_dir_all(t.0.join("b/c")).unwrap();
        assert_eq!(count(&t.0), Some(2));
        assert_eq!(count(&t.0.join(".a")), None);
    }
}
