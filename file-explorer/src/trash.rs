//! The Trash, by the freedesktop Trash specification 1.0: the home trash, and one on each other
//! file system. A trash is a folder with `files` (what was deleted) and `info` (for each, where it
//! was and when it was deleted). Everything here blocks: call it on a worker thread.

use std::collections::HashSet;
use std::ffi::{CStr, CString, OsStr};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustop_common::dialog::files::places::{from_uri, mounts, to_uri};
use rustop_common::dialog::files::{local_time, unix_seconds};

use crate::entry::{self, Entry};
use crate::names;
use crate::volumes;

const INFO: &str = ".trashinfo";

/// Where the trashes are.
pub struct Roots {
    /// The home trash, `$XDG_DATA_HOME/Trash`.
    pub home: PathBuf,
    /// The text of `volumes::mount_table`.
    pub mountinfo: String,
    pub uid: u32,
}

impl Roots {
    pub fn system() -> Roots {
        Roots {
            home: rustop_common::data_dir().join("Trash"),
            mountinfo: volumes::mount_table(),
            // SAFETY: only reads the process's own id.
            uid: unsafe { libc::getuid() },
        }
    }

    /// Where the trashes of a window with these folders are now.
    #[cfg(not(test))]
    pub fn of(_: &rustop_common::dialog::files::Roots) -> Roots {
        Roots::system()
    }

    /// In a test build one beside the window's own folders, for whatever file system the files are on: never the real
    /// one, nor one at a mount's top.
    #[cfg(test)]
    pub fn of(own: &rustop_common::dialog::files::Roots) -> Roots {
        // SAFETY: only reads the process's own id.
        Roots { home: own.state.with_file_name("Trash"), mountinfo: String::new(), uid: unsafe { libc::geteuid() } }
    }
}

/// Something in a trash.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub info: PathBuf,
    /// The thing itself.
    pub file: PathBuf,
    /// Where it was.
    pub original: PathBuf,
    /// To the second.
    pub deleted: Option<SystemTime>,
}

impl Item {
    /// The item that the Trash lists as `e`.
    pub fn of(e: &Entry) -> Option<Item> {
        Some(Item { info: info_of(&e.path)?, file: e.path.clone(), original: e.origin.clone()?, deleted: e.deleted })
    }

    /// As it is listed: by the name it had, and nothing hidden, or it would be missed. None if it is gone.
    pub fn entry(&self) -> Option<Entry> {
        let e = match entry::read(&self.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            read => read.unwrap_or_else(|_| Entry::bare(self.file.clone(), entry::Kind::File)),
        };
        let name = self.original.file_name().map_or_else(|| e.name.clone(), OsStr::to_owned);
        Some(Entry { name, hidden: false, origin: Some(self.original.clone()), deleted: self.deleted, ..e })
    }
}

/// The info file of what is at `file`, in a trash's `files`.
fn info_of(file: &Path) -> Option<PathBuf> {
    let mut name = file.file_name()?.to_owned();
    name.push(INFO);
    Some(file.parent()?.with_file_name("info").join(name))
}

/// The other way round.
fn file_of(info: &Path) -> Option<PathBuf> {
    let name = info.file_name()?.as_bytes().strip_suffix(INFO.as_bytes())?;
    Some(info.parent()?.with_file_name("files").join(OsStr::from_bytes(name)))
}

/// Whether a path is in a trash, `home` being the home trash. By the path alone: the disk is not asked.
// shortcut: a way in by a link is not noticed; ask the worker for the real path if that is ever met.
pub fn holds(home: &Path, path: &Path) -> bool {
    // SAFETY: only reads the process's own id.
    let uid = unsafe { libc::geteuid() };
    let (own, shared) = (format!(".Trash-{uid}"), format!(".Trash/{uid}"));
    path.starts_with(home) || path.ancestors().any(|above| above.ends_with(&own) || above.ends_with(&shared))
}

fn encode(path: &Path) -> String {
    to_uri(path).split_off("file://".len())
}

fn decode(text: &str) -> Option<PathBuf> {
    if text.starts_with('/') {
        return from_uri(&format!("file://{text}"));
    }
    Some(from_uri(&format!("file:///{text}"))?.strip_prefix("/").ok()?.into())
}

/// The text of an info file. The path is absolute in the home trash, and from the mount point on in a mount's.
pub fn info_text(original_as_stored: &Path, deleted: &libc::tm) -> String {
    let t = deleted;
    let (year, month) = (i64::from(t.tm_year) + 1900, t.tm_mon + 1);
    let date = format!("{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}", t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec);
    format!("[Trash Info]\nPath={}\nDeletionDate={date}\n", encode(original_as_stored))
}

/// The path as it is stored, and the date's text, empty if there is none.
/// None without a path, or with one that climbs out by `..`, which the specification forbids.
pub fn parse_info(text: &str) -> Option<(PathBuf, String)> {
    let rest = text.strip_prefix("[Trash Info]")?;
    let first = |key: &str| rest.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
    let path = decode(first("Path")?)?;
    let sound = path != Path::new("") && !path.components().any(|c| c == Component::ParentDir);
    sound.then(|| (path, first("DeletionDate").unwrap_or_default().into()))
}

/// The time of a `DeletionDate`, which is local.
fn time(date: &str) -> Option<SystemTime> {
    let mut parts = date.get(..19)?.split(['-', 'T', ':']).map(|part| part.parse::<i32>().ok());
    let mut next = || parts.next().flatten();
    // SAFETY: all zeros is a `tm`; `mktime` reads and corrects the one it is given.
    let seconds = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = next()?.checked_sub(1900)?;
        tm.tm_mon = next()?.checked_sub(1)?;
        (tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec) = (next()?, next()?, next()?, next()?);
        tm.tm_isdst = -1; // the system finds out whether it was summer time
        libc::mktime(&mut tm)
    };
    UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(seconds).ok()?))
}

/// The mount points; not autofs's, where a look can mount something.
fn mount_points(roots: &Roots) -> Vec<PathBuf> {
    mounts(&roots.mountinfo).filter(|(_, kind)| *kind != "autofs").map(|(point, _)| point).collect()
}

/// The trashes a mount can have, the better first: in a `.Trash` that everybody shares (a real folder
/// with the sticky bit, or somebody could have put it there to get at others' files), and the user's own.
fn trashes_of(top: &Path, uid: u32) -> Vec<PathBuf> {
    let shared = top.join(".Trash");
    let sound = shared.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & libc::S_ISVTX != 0);
    sound.then(|| shared.join(uid.to_string())).into_iter().chain([top.join(format!(".Trash-{uid}"))]).collect()
}

/// Whether it is a real folder of the user's: on a shared volume another could have made it.
fn is_own(trash: &Path, uid: u32) -> bool {
    trash.symlink_metadata().is_ok_and(|m| m.is_dir() && m.uid() == uid)
}

/// Fails unless what a trash keeps things in, its `files` and its `info`, are folders of its own: real ones of the
/// user's, on the mount that the trash is on. By a link, or with something mounted there, they could be any folder, whose
/// contents would be deleted as if they had been thrown away, or which would get what is.
fn own_folders(trash: &Path) -> io::Result<()> {
    ["files", "info"].iter().try_for_each(|sub| own_folder(trash, sub))
}

fn own_folder(trash: &Path, sub: &str) -> io::Result<()> {
    let dir = trash.join(sub);
    // SAFETY: only reads the process's own id.
    if is_own(&dir, unsafe { libc::geteuid() }) && mount_at(&dir)? == mount_of(trash)? {
        return Ok(());
    }
    dir.symlink_metadata()?; // if it is not there, that is what is wrong
    Err(io::Error::other(format!("{} is a link, a mount or somebody else's, so this Trash is left alone", dir.display())))
}

/// The same of the trash that an item is in, looked at again: it may be another by now.
pub fn in_own_trash(item: &Item) -> io::Result<()> {
    own_folders(item.info.parent().and_then(Path::parent).unwrap_or(Path::new("/")))
}

fn make_private(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// The user's trash on a mount, made if need be. None where the user can have none; what else fails,
/// such as a full disk, is the error.
fn own_trash(top: &Path, uid: u32) -> io::Result<Option<PathBuf>> {
    use io::ErrorKind::{AlreadyExists, PermissionDenied, ReadOnlyFilesystem};
    for trash in trashes_of(top, uid) {
        match make_private(&trash) {
            // `AlreadyExists`: a file has the name.
            Err(e) if !matches!(e.kind(), PermissionDenied | ReadOnlyFilesystem | AlreadyExists) => return Err(e),
            // (What is not there yet is made by `place`.)
            _ if is_own(&trash, uid) && ["files", "info"].iter().all(|sub| own_folder(&trash, sub).map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |()| true)) => return Ok(Some(trash)),
            _ => {}
        }
    }
    Ok(None)
}

/// Moves `path` to the Trash: a link itself, never its target. Nothing is ever copied: what is on a file
/// system without a trash that can be used is refused with `ErrorKind::CrossesDevices`, and stays.
pub fn put(path: &Path, roots: &Roots, now: SystemTime) -> io::Result<Item> {
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidInput, why);
    let absolute = std::path::absolute(path)?;
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(invalid("this can't be moved to the Trash"));
    };
    let real = fs::canonicalize(parent)?;
    // Past a link, `..` is not what its text says.
    let climbs = parent.components().any(|c| c == Component::ParentDir);
    // Joined anew, without a slash at the end, which would have the system follow a link.
    let path = if climbs { real.join(name) } else { parent.join(name) };
    path.symlink_metadata()?;
    // The system would move the mount along with the folder, and emptying the Trash delete what is on it.
    // Compared as the table was read: a path that is not text matches more than itself, never less.
    let lossy = PathBuf::from(real.join(name).to_string_lossy().into_owned());
    if mounts(&roots.mountinfo).any(|(point, _)| point.starts_with(&lossy)) {
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, "something is mounted in it"));
    }

    // shortcut: what is in a btrfs subvolume that is not mounted by itself counts as its mount's, whose trash refuses it (`CrossesDevices`); when that matters, look for a trash at the subvolume's top.
    let points = mount_points(roots);
    let mount = |path: &Path| points.iter().filter(|p| path.starts_with(p)).max_by_key(|p| p.components().count());
    let home = roots.home.ancestors().find_map(|p| fs::canonicalize(p).ok()).unwrap_or_default();
    let top = mount(&real);
    let (trash, stored) = if top == mount(&home) {
        make_private(&roots.home)?;
        (roots.home.clone(), path.clone())
    } else {
        let own = top.map(|top| own_trash(top, roots.uid)).transpose()?.flatten();
        let trash = own.ok_or_else(|| io::Error::new(io::ErrorKind::CrossesDevices, "its file system has no Trash that can be used"))?;
        let inside = top.and_then(|top| real.strip_prefix(top).ok()).unwrap_or(&real);
        (trash, inside.join(name))
    };
    let at = fs::canonicalize(&trash)?;
    if real.starts_with(&at) {
        return Err(invalid("it is in the Trash already"));
    }
    if at.starts_with(real.join(name)) {
        return Err(invalid("the Trash is in it"));
    }
    let tm = local_time(unix_seconds(now)).ok_or_else(|| invalid("the clock is wrong"))?;
    place(&path, &trash, &info_text(&stored, &tm))
}

/// Moves `path` into `trash` under a name that is free there, its info file first: that takes the name.
fn place(path: &Path, trash: &Path, text: &str) -> io::Result<Item> {
    let (files, infos) = (trash.join("files"), trash.join("info"));
    make_private(&files)?;
    make_private(&infos)?;
    own_folders(trash)?;
    let folder = path.symlink_metadata()?.is_dir();
    let name = path.file_name().unwrap_or_default();
    let mut n = 0;
    loop {
        n += 1;
        let name = names::insert(name, &names::number(n), folder, names::MAX - INFO.len());
        let mut info = infos.join(&name).into_os_string();
        info.push(INFO);
        let (info, file) = (PathBuf::from(info), files.join(&name));
        let mut out = match fs::OpenOptions::new().write(true).create_new(true).open(&info) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            out => out?,
        };
        match out.write_all(text.as_bytes()).and_then(|()| rename_new(path, &file)) {
            Ok(()) => {}
            Err(e) => {
                let _ = fs::remove_file(&info);
                if e.kind() == io::ErrorKind::AlreadyExists {
                    continue; // a file there without its info
                }
                return Err(e);
            }
        }
        if folder {
            let made = info.symlink_metadata().map_or(0, |m| m.mtime());
            record_size(trash, &name, Some(format!("{} {made} {}", disk_size(&file), encode(name.as_ref()))));
        }
        let deleted = parse_info(text).and_then(|(_, date)| time(&date));
        return Ok(Item { info, file, original: path.into(), deleted });
    }
}

/// Renames, but never over something: `ErrorKind::AlreadyExists` then.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let (old, new) = (CString::new(from.as_os_str().as_bytes())?, CString::new(to.as_os_str().as_bytes())?);
    // SAFETY: two C strings that outlive the call.
    if unsafe { libc::renameat2(libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
        return Err(error);
    }
    // shortcut: a file system without that flag (NFS, some FUSE) can lose what another program puts there between these two; nothing better exists there.
    if to.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// What a folder takes on the disk, as `du -B1` counts: that is what `directorysizes` holds. Links are not followed.
fn disk_size(dir: &Path) -> u64 {
    let (mut total, mut seen, mut todo) = (0, HashSet::new(), vec![dir.to_owned()]);
    while let Some(path) = todo.pop() {
        let Ok(meta) = path.symlink_metadata() else { continue };
        if meta.is_dir() {
            todo.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
        } else if meta.nlink() > 1 && !seen.insert((meta.dev(), meta.ino())) {
            continue; // another name of a file already counted
        }
        total += meta.blocks() * 512;
    }
    total
}

/// Replaces the line of the folder `name` in the trash's `directorysizes`, or takes it out.
/// The file is only a cache for other programs, so failing to write it is no error.
fn record_size(trash: &Path, name: &OsStr, line: Option<String>) {
    // Two jobs at once must not lose each other's lines.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _held = ONE_AT_A_TIME.lock();
    let path = trash.join("directorysizes");
    // By a link it could be anything, also something that is never read to its end.
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return;
    }
    let old = match fs::read(&path) {
        Ok(old) => String::from_utf8_lossy(&old).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let other = |line: &&str| line.splitn(3, ' ').nth(2).and_then(decode).is_none_or(|n| n.as_os_str() != name);
    let new: String = old.lines().filter(other).chain(line.as_deref()).flat_map(|line| [line, "\n"]).collect();
    if new != old {
        let _ = rustop_common::write_atomic(&path, new);
    }
}

/// Every trash there is that has folders of its own (`own_folders`), each with what a relative path in it starts from.
fn trashes(roots: &Roots) -> Vec<(PathBuf, PathBuf)> {
    let mut all = vec![(roots.home.clone(), roots.home.parent().unwrap_or(&roots.home).to_owned())];
    for top in mount_points(roots) {
        all.extend(trashes_of(&top, roots.uid).into_iter().filter(|trash| is_own(trash, roots.uid)).map(|trash| (trash, top.clone())));
    }
    // A file system can be mounted at two places.
    let mut seen = HashSet::new();
    all.retain(|(trash, _)| own_folders(trash).is_ok() && fs::metadata(trash).is_ok_and(|m| seen.insert((m.dev(), m.ino()))));
    all
}

/// What is in every trash, in no order. An info file without its file, and a file without its info, are left out.
pub fn list(roots: &Roots) -> Vec<Item> {
    let infos = |trash: &Path| fs::read_dir(trash.join("info")).into_iter().flatten().flatten();
    trashes(roots).iter().flat_map(|(trash, base)| infos(trash).filter_map(|info| item(&info, trash, base)).collect::<Vec<_>>()).collect()
}

/// What every trash has beside those `listed`, which can only be deleted: a file whose info is missing or broken, and
/// an info file without its file, which is an item whose `file` is that info file itself.
pub fn leftovers(roots: &Roots, listed: &[Item]) -> Vec<Item> {
    let known: HashSet<&Path> = listed.iter().map(|item| item.file.as_path()).collect();
    let mut left = Vec::new();
    for (trash, _) in trashes(roots) {
        let [files, infos] = ["files", "info"].map(|sub| fs::read_dir(trash.join(sub)).into_iter().flatten().flatten().map(|e| e.path()));
        left.extend(files.filter(|file| !known.contains(file.as_path())).filter_map(|file| Some(Item { info: info_of(&file)?, original: file.clone(), file, deleted: None })));
        let alone = |info: &PathBuf| file_of(info).is_some_and(|file| file.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
        left.extend(infos.filter(alone).map(|info| Item { file: info.clone(), original: info.clone(), info, deleted: None }));
    }
    left
}

/// All that Empty Trash deletes.
pub fn everything(roots: &Roots) -> Vec<Item> {
    let mut all = list(roots);
    all.extend(leftovers(roots, &all));
    all
}

/// The item of an info file. `base` is what a relative path in it starts from.
fn item(info: &fs::DirEntry, trash: &Path, base: &Path) -> Option<Item> {
    let file_name = info.file_name();
    let name = file_name.as_bytes().strip_suffix(INFO.as_bytes())?;
    let file = trash.join("files").join(OsStr::from_bytes(name));
    file.symlink_metadata().ok()?;
    // Only a plain file of a sane size: reading a pipe would wait for ever.
    info.metadata().ok().filter(|m| m.is_file() && m.len() < 1 << 20)?;
    let (stored, date) = parse_info(&fs::read_to_string(info.path()).ok()?)?;
    Some(Item { info: info.path(), file, original: base.join(stored), deleted: time(&date) })
}

/// Makes the folder `to` is to be in, then runs `put`. When either fails, the folders made are taken away again.
/// `ErrorKind::NotADirectory` when a file is where a folder would be.
pub fn with_parents<T>(to: &Path, put: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let parent = to.parent().unwrap_or(to);
    // The deepest first.
    let missing: Vec<&Path> = parent.ancestors().take_while(|dir| dir.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound)).collect();
    let made = fs::create_dir_all(parent).map_err(|e| match e.kind() {
        // Nothing is at `to`, so it is no conflict to ask about.
        io::ErrorKind::AlreadyExists => io::Error::new(io::ErrorKind::NotADirectory, format!("{} is not a folder", parent.display())),
        _ => e,
    });
    made.and_then(|()| put()).inspect_err(|_| {
        for dir in &missing {
            let _ = fs::remove_dir(dir); // only an empty one goes
        }
    })
}

/// Puts an item back, at `to`, whose folder is made if it is gone. `ErrorKind::AlreadyExists` when
/// something is there: nothing is touched then, and the caller asks.
pub fn restore(item: &Item, to: &Path) -> io::Result<()> {
    in_own_trash(item)?;
    item.file.symlink_metadata()?;
    with_parents(to, || rename_new(&item.file, to))?;
    forget(item);
    Ok(())
}

/// Opens the folder at `path`, never by a link. None: it is on another mount than `mount`, and is left alone. If it is
/// the user's own and its owner lacks any of these `rights`, it is given them first.
fn enter(path: &Path, mount: u64, rights: u32) -> io::Result<Option<fs::File>> {
    let open = |path: &Path, flags| fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | flags).open(path);
    // Only held: that needs no right to the folder, and what is done next is done to this very one.
    let held = open(path, libc::O_PATH | libc::O_NOFOLLOW)?;
    if mount_id(held.as_raw_fd(), c"", libc::AT_EMPTY_PATH)? != mount {
        return Ok(None);
    }
    let (at, meta) = (PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd())), held.metadata()?);
    // SAFETY: only reads the process's own id.
    if meta.mode() & rights != rights && meta.uid() == unsafe { libc::geteuid() } {
        // If it fails, what needs the right says so.
        let _ = fs::set_permissions(&at, fs::Permissions::from_mode(meta.mode() & 0o7777 | rights));
    }
    open(&at, 0).map(Some)
}

/// The system's number for the mount something is on: `path` as looked up from the open folder `dir`. It tells
/// a mount point from a folder even where both are of one file system (a folder mounted a second time), and a
/// btrfs subvolume, which has a device of its own and is no mount, from one.
fn mount_id(dir: libc::c_int, path: &CStr, flags: libc::c_int) -> io::Result<u64> {
    // SAFETY: all zeros is a `statx`, which the call fills in; the C string outlives the call.
    let found = unsafe {
        let mut found: libc::statx = std::mem::zeroed();
        if libc::statx(dir, path.as_ptr(), flags | libc::AT_NO_AUTOMOUNT, libc::STATX_MNT_ID, &mut found) != 0 {
            return Err(io::Error::last_os_error());
        }
        found
    };
    // shortcut: a kernel before 5.8 has no such number, and the device stands in for it, which misses a folder mounted a second time; nothing rustop runs on is that old.
    Ok(if found.stx_mask & libc::STATX_MNT_ID != 0 { found.stx_mnt_id } else { libc::makedev(found.stx_dev_major, found.stx_dev_minor) })
}

/// The mount `path` is on; for a link, the link's own.
pub fn mount_at(path: &Path) -> io::Result<u64> {
    mount_id(libc::AT_FDCWD, &CString::new(path.as_os_str().as_bytes())?, libc::AT_SYMLINK_NOFOLLOW)
}

/// The mount of the folder that `path` leads to.
fn mount_of(path: &Path) -> io::Result<u64> {
    mount_id(libc::AT_FDCWD, &CString::new(path.as_os_str().as_bytes())?, 0)
}

/// Goes through the folder open as `dir`, and deletes what is in it if asked. `ErrorKind::ResourceBusy` at a
/// folder on another mount than `mount`. Never by a link, and by way of /proc, so that no path is too long
/// for the system. `rights` as in `enter`. `shown` is the folder's path, for the error.
fn walk(dir: &fs::File, mount: u64, delete: bool, rights: u32, shown: &Path, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    let at = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    // Read whole, so that only one folder a level is open.
    let entries = fs::read_dir(&at)?.map(|entry| entry.and_then(|e| Ok((e.file_name(), e.file_type()?.is_dir())))).collect::<io::Result<Vec<_>>>()?;
    for (name, folder) in entries {
        let (path, shown) = (at.join(&name), shown.join(&name));
        if !go_on(&shown) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if folder {
            let sub = enter(&path, mount, rights)?.ok_or_else(|| io::Error::new(io::ErrorKind::ResourceBusy, format!("something is mounted in it, at {}", shown.display())))?;
            walk(&sub, mount, delete, rights, &shown, go_on)?;
            if delete {
                fs::remove_dir(&path)?;
            }
        } else if delete {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Looks through a folder, then deletes it if asked. Anything else is deleted as the one thing it is. `unlock`: the
/// user's own folders in it are made readable to look through them, and writable once they are to be emptied.
fn tree(path: &Path, delete: bool, unlock: bool, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    let absolute = std::path::absolute(path)?;
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "this can't be deleted"));
    };
    // Joined anew, without a slash at the end, which would have the system follow a link.
    let path = parent.join(name);
    if !path.symlink_metadata()?.is_dir() {
        return if delete { fs::remove_file(path) } else { Ok(()) };
    }
    // The folder it is in, whatever links lead there, tells whether something is mounted on the folder itself.
    let mount = mount_of(parent)?;
    let (look, empty) = if unlock { (0o500, 0o700) } else { (0, 0) };
    let open = |rights| enter(&path, mount, rights)?.ok_or_else(|| io::Error::new(io::ErrorKind::ResourceBusy, "something is mounted on it"));
    walk(&open(look)?, mount, false, look, &path, go_on)?;
    if delete {
        walk(&open(empty)?, mount, true, empty, &path, go_on)?;
        fs::remove_dir(&path)?;
    }
    Ok(())
}

/// `ErrorKind::ResourceBusy` if something is mounted on the folder or anywhere in it. `go_on` is asked as in `delete`.
pub fn no_mounts(path: &Path, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    tree(path, false, false, go_on)
}

/// Deletes for good: a link itself, never what it leads to, and never what is mounted.
/// With something mounted on a folder or in it (`ErrorKind::ResourceBusy`) nothing is deleted.
/// `go_on` is asked at each thing in a folder, with its path, while the folder is looked through and again as
/// it is deleted: false stops there (`ErrorKind::Interrupted`), and what is deleted by then stays deleted.
pub fn delete(path: &Path, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    tree(path, true, false, go_on)
}

/// Deletes an item for good, as `delete` does, also with folders of the user's in it that may not be written to.
/// What fails or is stopped halfway stays in the Trash; what is gone already is no failure.
pub fn remove(item: &Item, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    in_own_trash(item)?;
    // An info file that was alone when it was listed: the file comes after it, and may have come by now.
    if item.file == item.info && file_of(&item.info).is_some_and(|file| file.symlink_metadata().is_ok()) {
        return Ok(());
    }
    // The info file last: until then what is left can be restored. (It can be a folder, or a link, if it is broken.)
    for path in [&item.file, &item.info] {
        match tree(path, true, true, go_on) {
            // `InvalidFilename`: with `INFO` after it the name of a file without one can be too long to be there.
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidFilename) && path.symlink_metadata().is_err() => {}
            done => done?,
        }
    }
    forget(item);
    Ok(())
}

/// Takes out the info file and the size of an item whose file is gone. Failing is no error: an info file without its file is not listed.
pub fn forget(item: &Item) {
    let _ = fs::remove_file(&item.info);
    if let (Some(trash), Some(file)) = (item.info.parent().and_then(Path::parent), file_of(&item.info)) {
        record_size(trash, file.file_name().unwrap_or_default(), None);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn remove(item: &Item) -> io::Result<()> {
        super::remove(item, &mut |_| true)
    }

    fn delete(path: &Path) -> io::Result<()> {
        super::delete(path, &mut |_| true)
    }

    /// A folder with a home trash of its own, removed on drop. Never the real Trash.
    struct Dir(PathBuf, Roots);

    impl Dir {
        fn new(tag: &str) -> Dir {
            Dir::under(&std::env::temp_dir(), tag)
        }

        fn under(base: &Path, tag: &str) -> Dir {
            let dir = base.join(format!("file-explorer-trash-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let dir = fs::canonicalize(dir).unwrap();
            // SAFETY: only reads the process's own id.
            let roots = Roots { home: dir.join("Trash"), mountinfo: String::new(), uid: unsafe { libc::geteuid() } };
            Dir(dir, roots)
        }

        fn file(&self, name: impl AsRef<Path>, text: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, text).unwrap();
            path
        }

        fn put(&self, path: &Path) -> Item {
            put(path, &self.1, SystemTime::now()).unwrap()
        }

        /// How many names the home trash's `files` and `info` have.
        fn held(&self) -> (usize, usize) {
            let count = |sub: &str| fs::read_dir(self.1.home.join(sub)).unwrap().count();
            (count("files"), count("info"))
        }

        fn sizes(&self) -> String {
            fs::read_to_string(self.1.home.join("directorysizes")).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn there(path: &Path) -> bool {
        path.symlink_metadata().is_ok()
    }

    #[test]
    fn the_info_file() {
        // SAFETY: all zeros is a `tm`.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec) = (126, 11, 31, 14, 5, 9);
        assert_eq!(info_text("/home/m/a b.txt".as_ref(), &tm), "[Trash Info]\nPath=/home/m/a%20b.txt\nDeletionDate=2026-12-31T14:05:09\n");
        assert_eq!(info_text("docs/ü".as_ref(), &tm), "[Trash Info]\nPath=docs/%C3%BC\nDeletionDate=2026-12-31T14:05:09\n");
    }

    #[test]
    fn parse_ignores_unknown_lines_and_takes_the_first_of_a_key() {
        let text = "[Trash Info]\nX-Other=1\nnonsense\nPath=/a%20b\nDeletionDate=2026-12-31T14:05:09\nPath=/c\nDeletionDate=1999-01-01T00:00:00\n";
        assert_eq!(parse_info(text), Some(("/a b".into(), "2026-12-31T14:05:09".into())));
        assert_eq!(parse_info("[Trash Info]\nPath=localhost/b\n"), Some(("localhost/b".into(), String::new())));
        for bad in ["", "Path=/a\n", "[Other]\nPath=/a\n", "[Trash Info]\n", "[Trash Info]\nPath=\n", "[Trash Info]\nPath=/%zz\n", "[Trash Info]\nPath=../a\n"] {
            assert_eq!(parse_info(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn put_then_list_then_restore() {
        let t = Dir::new("restore");
        fs::create_dir(t.0.join("sub")).unwrap();
        let path = t.file("sub/a.txt", "hello");
        let now = SystemTime::now();
        let item = put(&path, &t.1, now).unwrap();
        assert!(!there(&path));
        assert_eq!((&item.original, item.file.file_name(), t.held()), (&path, Some("a.txt".as_ref()), (1, 1)));
        assert_eq!(unix_seconds(item.deleted.unwrap()), unix_seconds(now));
        assert_eq!(fs::metadata(&t.1.home).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(list(&t.1), std::slice::from_ref(&item));

        // The folder it was in is made again.
        fs::remove_dir(t.0.join("sub")).unwrap();
        restore(&item, &item.original).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello");
        assert_eq!((t.held(), list(&t.1)), ((0, 0), vec![]));
    }

    #[test]
    fn two_of_one_name() {
        let t = Dir::new("two");
        let path = t.0.join("a.txt");
        let items = ["first", "second"].map(|text| t.put(&t.file("a.txt", text)));
        assert_ne!(items[0].file, items[1].file);
        assert_eq!((t.held(), list(&t.1).len()), ((2, 2), 2));
        for (item, text) in items.iter().zip(["first", "second"]) {
            assert_eq!(item.original, path);
            restore(item, &path).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn a_file_without_its_info_is_not_overwritten() {
        let t = Dir::new("stray");
        remove(&t.put(&t.file("a", ""))).unwrap();
        t.file("Trash/files/a", "stray");
        let item = t.put(&t.file("a", "new"));
        assert_eq!((fs::read_to_string(t.1.home.join("files/a")).unwrap(), fs::read_to_string(&item.file).unwrap()), ("stray".into(), "new".into()));
        assert_eq!(t.held(), (2, 1));
    }

    #[test]
    fn a_link_is_trashed_not_its_target() {
        let t = Dir::new("link");
        fs::create_dir(t.0.join("folder")).unwrap();
        t.file("folder/kept", "kept");
        for (name, target) in [("to-folder", "folder"), ("broken", "gone"), ("loop", "loop")] {
            let path = t.0.join(name);
            symlink(target, &path).unwrap();
            // A slash at the end would have the system follow the link.
            let item = t.put(&t.0.join(format!("{name}/")));
            assert!(!there(&path));
            assert_eq!(fs::read_link(&item.file).unwrap(), Path::new(target));
            restore(&item, &path).unwrap();
            assert_eq!(fs::read_link(&path).unwrap(), Path::new(target));
        }
        assert!(there(&t.0.join("folder/kept")));
    }

    #[test]
    fn odd_names() {
        let t = Dir::new("odd");
        let (long, letters) = ("x".repeat(255), "é".repeat(127));
        for name in [&b"\xff\n%-x"[..], b"-rf", b"localhost", long.as_bytes(), letters.as_bytes()] {
            let path = t.file(OsStr::from_bytes(name), "odd");
            let item = t.put(&path);
            assert!(!there(&path));
            assert_eq!(list(&t.1), std::slice::from_ref(&item));
            assert_eq!(item.original, path);
            restore(&item, &item.original).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "odd");
        }
        assert_eq!(t.held(), (0, 0));
    }

    #[test]
    fn restore_onto_something_fails_and_loses_nothing() {
        let t = Dir::new("onto");
        let path = t.file("a", "old");
        let item = t.put(&path);
        t.file("a", "new");
        assert_eq!(restore(&item, &path).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!((fs::read_to_string(&path).unwrap(), fs::read_to_string(&item.file).unwrap()), ("new".into(), "old".into()));
        // A broken link is something too.
        fs::remove_file(&path).unwrap();
        symlink("gone", &path).unwrap();
        assert_eq!(restore(&item, &path).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(list(&t.1), [item]);
    }

    #[test]
    fn restore_where_the_folder_is_now_a_file_is_no_conflict() {
        let t = Dir::new("parent");
        fs::create_dir(t.0.join("sub")).unwrap();
        let item = t.put(&t.file("sub/a", "kept"));
        fs::remove_dir(t.0.join("sub")).unwrap();
        t.file("sub", "a file");
        let error = restore(&item, &item.original).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
        assert!(error.to_string().contains(t.0.join("sub").to_str().unwrap()));
        assert_eq!(list(&t.1), [item]);
    }

    #[test]
    fn a_folder_with_a_mount_in_it_is_refused() {
        let mut t = Dir::new("mounted");
        fs::create_dir_all(t.0.join("tree/in")).unwrap();
        for kind in ["ext4", "autofs"] {
            t.1.mountinfo = format!("2 1 0:2 / {}/tree/in rw - {kind} /dev/y rw\n", t.0.display());
            for name in ["tree", "tree/in"] {
                assert_eq!(put(&t.0.join(name), &t.1, SystemTime::now()).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
            }
        }
        assert!(there(&t.0.join("tree/in")) && !there(&t.1.home));
        fs::create_dir(t.0.join("tree/in 2")).unwrap();
        t.put(&t.0.join("tree/in 2"));
    }

    /// Whether this is the test `name` run again in a mount namespace of its own, where it can mount. If not,
    /// it is run so here, and has passed if this returns: the caller has nothing left to do.
    pub(crate) fn namespace(name: &str) -> bool {
        const INSIDE: &str = "FILE_EXPLORER_TEST_NAMESPACE";
        if std::env::var_os(INSIDE).is_some() {
            return true;
        }
        let unshare = |args: &[&OsStr]| std::process::Command::new("unshare").args(["--user", "--map-root-user", "--mount"]).args(args).env(INSIDE, "1").output();
        if !unshare(&["true".as_ref()]).is_ok_and(|out| out.status.success()) {
            eprintln!("skipped: no user namespaces here");
            return false;
        }
        let exe = std::env::current_exe().unwrap();
        let out = unshare(&[exe.as_ref(), "--exact".as_ref(), name.as_ref()]).unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
        false
    }

    /// A tmpfs at `at`. Only in `namespace`.
    pub(crate) fn mount(at: &Path, options: &str) {
        let (at, options) = (CString::new(at.as_os_str().as_bytes()).unwrap(), CString::new(options).unwrap());
        // SAFETY: C strings that outlive the call.
        let done = unsafe { libc::mount(c"tmpfs".as_ptr(), at.as_ptr(), c"tmpfs".as_ptr(), 0, options.as_ptr().cast()) };
        assert_eq!(done, 0, "{}", io::Error::last_os_error());
    }

    /// The folder `from` at `at` as well. Only in `namespace`.
    pub(crate) fn bind(from: &Path, at: &Path) {
        let (from, at) = (CString::new(from.as_os_str().as_bytes()).unwrap(), CString::new(at.as_os_str().as_bytes()).unwrap());
        // SAFETY: C strings that outlive the call.
        let done = unsafe { libc::mount(from.as_ptr(), at.as_ptr(), std::ptr::null(), libc::MS_BIND, std::ptr::null()) };
        assert_eq!(done, 0, "{}", io::Error::last_os_error());
    }

    pub(crate) fn unmount(at: &Path) {
        let at = CString::new(at.as_os_str().as_bytes()).unwrap();
        // SAFETY: a C string that outlives the call.
        assert_eq!(unsafe { libc::umount(at.as_ptr()) }, 0);
    }

    #[test]
    fn real_mounts() {
        if !namespace("trash::tests::real_mounts") {
            return;
        }
        let mut t = Dir::new("namespace");
        fs::create_dir_all(t.0.join("tree/in")).unwrap();
        t.file("tree/own", "");
        let item = t.put(&t.0.join("tree"));
        let point = item.file.join("in");
        mount(&point, "size=1m");
        fs::write(point.join("far"), "far").unwrap();
        assert_eq!(remove(&item).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        assert!(there(&point.join("far")) && there(&item.file.join("own")) && there(&item.info));
        unmount(&point);
        remove(&item).unwrap();
        assert_eq!(t.held(), (0, 0));

        // One mounted on the item itself is another file system than the Trash it is in.
        fs::create_dir(t.0.join("on")).unwrap();
        let item = t.put(&t.0.join("on"));
        mount(&item.file, "size=1m");
        fs::write(item.file.join("far"), "far").unwrap();
        assert_eq!(remove(&item).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        assert!(there(&item.file.join("far")) && there(&item.info));
        unmount(&item.file);
        remove(&item).unwrap();
        assert_eq!(t.held(), (0, 0));

        // A folder of the same file system mounted in it is a mount like any other.
        fs::create_dir_all(t.0.join("bound/in")).unwrap();
        fs::create_dir(t.0.join("near")).unwrap();
        let near = t.file("near/kept", "kept");
        let item = t.put(&t.0.join("bound"));
        bind(&t.0.join("near"), &item.file.join("in"));
        assert_eq!(remove(&item).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        assert!(there(&near) && there(&item.info));
        unmount(&item.file.join("in"));
        remove(&item).unwrap();
        assert_eq!(t.held(), (0, 0));

        // A full volume says so: it has no room for a trash, which is not the same as having none.
        let full = t.0.join("full");
        fs::create_dir(&full).unwrap();
        mount(&full, "nr_inodes=2");
        fs::write(full.join("a"), "").unwrap();
        t.1.mountinfo = Roots::system().mountinfo;
        assert_eq!(put(&full.join("a"), &t.1, SystemTime::now()).unwrap_err().kind(), io::ErrorKind::StorageFull);
        assert!(there(&full.join("a")));
        unmount(&full);
    }

    #[test]
    fn remove_deletes_a_tree_without_following_links() {
        let t = Dir::new("remove");
        fs::create_dir_all(t.0.join("kept")).unwrap();
        t.file("kept/a", "");
        fs::create_dir_all(t.0.join("tree/deep")).unwrap();
        symlink(t.0.join("kept"), t.0.join("tree/deep/link")).unwrap();
        symlink("kept", t.0.join("link")).unwrap();
        for name in ["tree", "link"] {
            remove(&t.put(&t.0.join(name))).unwrap();
        }
        assert_eq!((t.held(), t.sizes()), ((0, 0), String::new()));
        assert!(there(&t.0.join("kept/a")));
    }

    #[test]
    fn remove_reaches_past_the_longest_path() {
        let t = Dir::new("deep");
        fs::create_dir(t.0.join("deep")).unwrap();
        // 30 folders of 200 bytes: a path of 6000, and the system takes 4096. Made by way of the open folder.
        let mut dir = fs::File::open(t.0.join("deep")).unwrap();
        for _ in 0..30 {
            let next = PathBuf::from(format!("/proc/self/fd/{}/{}", dir.as_raw_fd(), "d".repeat(200)));
            fs::create_dir(&next).unwrap();
            fs::write(next.join("file"), "").unwrap();
            dir = fs::File::open(&next).unwrap();
        }
        assert_eq!(fs::metadata(format!("/proc/self/fd/{}/file", dir.as_raw_fd())).unwrap().len(), 0);
        drop(dir);
        remove(&t.put(&t.0.join("deep"))).unwrap();
        assert_eq!(t.held(), (0, 0));
    }

    #[test]
    fn delete_takes_a_link_and_not_what_it_leads_to() {
        let t = Dir::new("delete");
        fs::create_dir_all(t.0.join("kept/in")).unwrap();
        fs::create_dir_all(t.0.join("tree/deep")).unwrap();
        symlink(t.0.join("kept"), t.0.join("tree/deep/link")).unwrap();
        symlink("kept", t.0.join("link")).unwrap();
        // A slash at the end would have the system follow the link.
        for name in ["tree", "link/"] {
            delete(&t.0.join(name)).unwrap();
        }
        assert!(there(&t.0.join("kept/in")) && !there(&t.0.join("tree")) && !there(&t.0.join("link")));
        assert_eq!(delete(&t.0.join("missing")).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_mount_point_that_is_not_text_still_guards() {
        let mut t = Dir::new("lossy");
        let odd = t.0.join(OsStr::from_bytes(b"\xff"));
        fs::create_dir_all(odd.join("tree/in")).unwrap();
        // As `Roots::system` reads the table: a byte that is no text is U+FFFD there.
        t.1.mountinfo = format!("2 1 0:2 / {}/\u{fffd}/tree/in rw - ext4 /dev/y rw\n", t.0.display());
        assert_eq!(put(&odd.join("tree"), &t.1, SystemTime::now()).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        assert!(there(&odd.join("tree/in")));
    }

    #[test]
    fn a_failed_restore_leaves_no_folders_behind() {
        let shm = Path::new("/dev/shm");
        let dev = |path: &Path| fs::metadata(path).map(|m| m.dev()).ok();
        if dev(shm).is_none() || dev(shm) == dev(&std::env::temp_dir()) {
            eprintln!("skipped: /dev/shm is not another file system than the temp folder");
            return;
        }
        let (t, other) = (Dir::new("tidy"), Dir::under(shm, "tidy"));
        let item = t.put(&t.file("a", "kept"));
        fs::create_dir(other.0.join("was")).unwrap();
        assert_eq!(restore(&item, &other.0.join("was/new/deeper/a")).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert!(there(&other.0.join("was")) && !there(&other.0.join("was/new")));
        assert_eq!(list(&t.1), [item]);
    }

    #[test]
    fn a_folders_size_is_recorded() {
        let t = Dir::new("size");
        let trash = |name: &str| {
            fs::create_dir_all(t.0.join(name).join("in")).unwrap();
            t.file(format!("{name}/in/a"), &"x".repeat(100_000));
            t.put(&t.0.join(name))
        };
        let (one, two) = (trash("a b"), trash("c"));
        let line = |item: &Item, name: &str| {
            let blocks: u64 = ["", "in", "in/a"].iter().map(|p| fs::metadata(item.file.join(p)).unwrap().blocks()).sum();
            assert!(blocks * 512 >= 100_000);
            format!("{} {} {name}\n", blocks * 512, fs::metadata(&item.info).unwrap().mtime())
        };
        let (first, second) = (line(&one, "a%20b"), line(&two, "c"));
        assert_eq!(t.sizes(), format!("{first}{second}"));
        restore(&one, &one.original).unwrap();
        assert_eq!(t.sizes(), second);
        // No file left beside the two folders and the sizes.
        assert_eq!(fs::read_dir(&t.1.home).unwrap().count(), 3);
    }

    #[test]
    fn orphans_are_not_listed() {
        let t = Dir::new("orphans");
        assert_eq!(list(&t.1), []);
        let item = t.put(&t.file("a", ""));
        t.file("Trash/files/no-info", "");
        t.file("Trash/info/no-file.trashinfo", "[Trash Info]\nPath=/x\nDeletionDate=2026-12-31T14:05:09\n");
        t.file("Trash/files/bad", "");
        t.file("Trash/info/bad.trashinfo", "nonsense");
        assert_eq!(list(&t.1), [item]);
    }

    #[test]
    fn what_cannot_be_trashed_stays_where_it_is() {
        let t = Dir::new("refused");
        let kind = |path: &Path| put(path, &t.1, SystemTime::now()).unwrap_err().kind();
        assert_eq!(kind(&t.0.join("missing")), io::ErrorKind::NotFound);
        assert_eq!(kind("/".as_ref()), io::ErrorKind::InvalidInput);
        assert!(!there(&t.1.home));
        let item = t.put(&t.file("a", ""));
        // The Trash itself, a folder it is in, and what it holds already.
        for path in [&t.1.home, &t.0, &item.file, &t.1.home.join("info")] {
            assert_eq!(kind(path), io::ErrorKind::InvalidInput, "{path:?}");
        }
        assert_eq!((t.held(), list(&t.1)), ((1, 1), vec![item]));
    }

    #[test]
    fn on_another_file_system_the_mounts_own_trash_is_used() {
        let shm = Path::new("/dev/shm");
        let dev = |path: &Path| fs::metadata(path).map(|m| m.dev()).ok();
        if dev(shm).is_none() || dev(shm) == dev(&std::env::temp_dir()) {
            eprintln!("skipped: /dev/shm is not another file system than the temp folder");
            return;
        }
        let (mut t, other) = (Dir::new("home"), Dir::under(shm, "a mount"));
        let top = &other.0;
        let path = other.file("a", "far");
        let trash = |t: &Dir| put(&path, &t.1, SystemTime::now());

        // No mount is known there: refused, nothing moved, nothing left behind.
        assert_eq!(trash(&t).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert_eq!((there(&path), t.held()), (true, (0, 0)));

        let point = top.to_str().unwrap().replace(' ', "\\040");
        t.1.mountinfo = format!("1 0 0:1 / / rw - ext4 /dev/x rw\n2 1 0:2 / {point} rw - ext4 /dev/y rw\n");
        let own = top.join(format!(".Trash-{}", t.1.uid));
        let shared = top.join(".Trash");
        let round = |dir: &Path| {
            let item = trash(&t).unwrap();
            assert_eq!((&item.file, &item.original), (&dir.join("files/a"), &path));
            assert!(fs::read_to_string(&item.info).unwrap().starts_with("[Trash Info]\nPath=a\n"));
            assert_eq!(fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(list(&t.1), std::slice::from_ref(&item));
            restore(&item, &item.original).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "far");
        };
        round(&own);
        // `.Trash` counts only as a real folder with the sticky bit.
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
        round(&own);
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
        round(&shared.join(t.1.uid.to_string()));
        fs::rename(&shared, top.join("elsewhere")).unwrap();
        symlink("elsewhere", &shared).unwrap();
        round(&own);
        // A link in place of the user's own trash could lead anywhere.
        fs::rename(&own, top.join("own")).unwrap();
        symlink("own", &own).unwrap();
        assert_eq!(trash(&t).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert!(there(&path));
    }

    #[test]
    fn what_cannot_be_listed_is_emptied_too() {
        let t = Dir::new("leftovers");
        assert_eq!(everything(&t.1), []);
        fs::create_dir(t.0.join("tree")).unwrap();
        fs::create_dir(t.0.join("kept")).unwrap();
        let kept = t.file("kept/a", "kept");
        let item = t.put(&t.0.join("tree"));
        // Files without a record, with a broken one, and records without a file; a link and a folder among them.
        t.file("Trash/files/no info", "");
        t.file("Trash/files/bad", "");
        t.file("Trash/info/bad.trashinfo", "[Trash Info]\nDeletionDate=2026-12-31T14:05:09\n");
        t.file("Trash/info/no file.trashinfo", "[Trash Info]\nPath=/x\n");
        symlink(t.0.join("kept"), t.0.join("Trash/files/link")).unwrap();
        symlink(t.0.join("kept"), t.0.join("Trash/info/record.trashinfo")).unwrap();
        fs::create_dir_all(t.0.join("Trash/files/folder/in")).unwrap();
        fs::create_dir(t.0.join("Trash/info/dir.trashinfo")).unwrap();
        // With this and `.trashinfo` a name is too long for the system.
        t.file(format!("Trash/files/{}", "x".repeat(255)), "");
        t.file("Trash/directorysizes", "4096 1 folder\n4096 1 no%20file\n4096 1 other\n");
        t.file("Trash/info/not one of them", "");
        assert_eq!(list(&t.1), std::slice::from_ref(&item));
        let all = everything(&t.1);
        assert_eq!((all.len(), all.contains(&item)), (9, true));

        // A record that was alone when it was looked at, whose file has come since: it is no rubbish.
        t.file("Trash/files/no file", "new");
        for item in &all {
            remove(item).unwrap();
        }
        assert_eq!(everything(&t.1).iter().map(|item| item.original.clone()).collect::<Vec<_>>(), [PathBuf::from("/x")]);
        assert_eq!((t.held(), t.sizes(), there(&kept)), ((1, 2), "4096 1 no%20file\n4096 1 other\n".into(), true));
        // Gone meanwhile is as good as deleted.
        remove(&item).unwrap();
    }

    /// `sub` of the home trash is `kept` by `how`, and both a record and a file named Documents are to be found there;
    /// `kept/Documents` is a folder with a locked one in it. Nothing of it may be listed, deleted, restored or added to.
    fn is_left_alone(t: &Dir, sub: &str, how: &str) {
        let kept = t.0.join("kept");
        let before = |dir: &Path| fs::read_dir(dir).unwrap().count();
        let had = before(&kept);
        let (files, infos) = (t.1.home.join("files"), t.1.home.join("info"));
        let item = Item { info: infos.join("Documents.trashinfo"), file: files.join("Documents"), original: t.0.join("was"), deleted: None };
        assert!(there(&item.info) && there(&item.file), "{sub} by {how}: the test finds what it is about");
        assert_eq!((list(&t.1), everything(&t.1)), (vec![], vec![]), "{sub} by {how}");
        // Also if it was listed before it became so.
        for done in [remove(&item), remove(&Item { file: item.info.clone(), ..item.clone() }), restore(&item, &item.original)] {
            assert!(done.unwrap_err().to_string().contains("is left alone"), "{sub} by {how}");
        }
        let new = t.file("new", "new");
        assert!(put(&new, &t.1, SystemTime::now()).unwrap_err().to_string().contains("is left alone"), "{sub} by {how}");
        assert_eq!((fs::read_to_string(&new).unwrap(), before(&kept), there(&item.original)), ("new".into(), had, false), "{sub} by {how}");
        assert!(there(&kept.join("Documents/locked/f")) && there(&kept.join("Documents.trashinfo")));
        assert_eq!(fs::metadata(kept.join("Documents/locked")).unwrap().mode() & 0o777, 0o555);
    }

    #[test]
    fn what_a_link_or_a_mount_leads_to_is_no_rubbish() {
        let t = Dir::new("elsewhere");
        let record = "[Trash Info]\nPath=/x/Documents\n";
        fs::create_dir_all(t.0.join("kept/Documents/locked")).unwrap();
        t.file("kept/Documents/locked/f", "kept");
        t.file("kept/Documents.trashinfo", record);
        let locked = |mode| fs::set_permissions(t.0.join("kept/Documents/locked"), fs::Permissions::from_mode(mode)).unwrap();
        locked(0o555);
        // Each of the two in turn is `kept`, and the other has its half of the item.
        let half = |sub: &str| {
            let _ = fs::remove_dir_all(&t.1.home);
            fs::create_dir_all(t.1.home.join(if sub == "files" { "info" } else { "files" })).unwrap();
            t.file(if sub == "files" { "Trash/info/Documents.trashinfo" } else { "Trash/files/Documents" }, record);
            t.1.home.join(sub)
        };
        for sub in ["files", "info"] {
            symlink(t.0.join("kept"), half(sub)).unwrap();
            is_left_alone(&t, sub, "a link");
        }
        if namespace("trash::tests::what_a_link_or_a_mount_leads_to_is_no_rubbish") {
            for sub in ["files", "info"] {
                let at = half(sub);
                fs::create_dir(&at).unwrap();
                bind(&t.0.join("kept"), &at);
                is_left_alone(&t, sub, "a mount");
                unmount(&at);
            }
            // Nor is what is mounted inside one that has no record.
            let _ = fs::remove_dir_all(&t.1.home);
            fs::create_dir_all(t.0.join("Trash/files/stray/in")).unwrap();
            fs::create_dir(t.0.join("Trash/info")).unwrap();
            bind(&t.0.join("kept"), &t.0.join("Trash/files/stray/in"));
            let all = everything(&t.1);
            assert_eq!((all.len(), remove(&all[0]).unwrap_err().kind()), (1, io::ErrorKind::ResourceBusy));
            assert_eq!(fs::metadata(t.0.join("kept/Documents/locked")).unwrap().mode() & 0o777, 0o555, "another mount's folder is as it was");
            unmount(&t.0.join("Trash/files/stray/in"));
        }
        locked(0o755);
    }

    #[test]
    fn a_volume_whose_trash_leads_elsewhere_has_none() {
        let shm = Path::new("/dev/shm");
        let dev = |path: &Path| fs::metadata(path).map(|m| m.dev()).ok();
        if dev(shm).is_none() || dev(shm) == dev(&std::env::temp_dir()) {
            eprintln!("skipped: /dev/shm is not another file system than the temp folder");
            return;
        }
        // A stick made to have the user's own documents deleted with its Trash.
        let (mut t, stick) = (Dir::new("victim"), Dir::under(shm, "stick"));
        t.1.mountinfo = format!("1 0 0:1 / / rw - ext4 /dev/x rw\n2 1 0:2 / {} rw - ext4 /dev/y rw\n", stick.0.display());
        fs::create_dir_all(t.0.join("home/Documents")).unwrap();
        let trash = stick.0.join(format!(".Trash-{}", t.1.uid));
        fs::create_dir_all(trash.join("info")).unwrap();
        fs::write(trash.join("info/Documents.trashinfo"), "[Trash Info]\nPath=Documents\n").unwrap();
        symlink(t.0.join("home"), trash.join("files")).unwrap();
        assert_eq!(everything(&t.1), []);
        // Nothing is moved there: it is as if the volume had no Trash.
        let path = stick.file("a", "a");
        assert_eq!(put(&path, &t.1, SystemTime::now()).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert!(there(&path) && there(&t.0.join("home/Documents")));
        assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 1);
    }

    #[test]
    fn folders_that_may_not_be_written_to_are_deleted_in_the_trash_only() {
        let t = Dir::new("locked");
        let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        fs::create_dir(t.0.join("kept")).unwrap();
        t.file("kept/a", "");
        mode(&t.0.join("kept"), 0o555);
        // As Go's module cache has them, one that cannot even be looked into, and a link out.
        for (folder, locked) in [("tree/read/only", 0o555), ("tree/closed/in", 0)] {
            fs::create_dir_all(t.0.join(folder)).unwrap();
            t.file(format!("{folder}/f"), "");
            symlink(t.0.join("kept"), t.0.join(folder).join("link")).unwrap();
            mode(&t.0.join(folder), locked);
            mode(t.0.join(folder).parent().unwrap(), locked);
        }
        // SAFETY: only reads the process's own id. (To root nothing is locked.)
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(delete(&t.0.join("tree/read")).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
            assert_eq!(fs::metadata(t.0.join("tree/read")).unwrap().mode() & 0o777, 0o555);
        }
        remove(&t.put(&t.0.join("tree"))).unwrap();
        assert_eq!((t.held(), there(&t.0.join("kept/a"))), ((0, 0), true));
        assert_eq!(fs::metadata(t.0.join("kept")).unwrap().mode() & 0o777, 0o555, "what a link leads to is as it was");
        mode(&t.0.join("kept"), 0o755);
    }

    #[test]
    fn what_is_in_a_trash_by_its_path() {
        // SAFETY: only reads the process's own id.
        let uid = unsafe { libc::geteuid() };
        let held = |path: &str| holds("/h/.local/share/Trash".as_ref(), path.as_ref());
        for yes in ["/h/.local/share/Trash/files/a", "/h/.local/share/Trash", &format!("/mnt/.Trash-{uid}/files/a/b"), &format!("/mnt/.Trash/{uid}/files")] {
            assert!(held(yes), "{yes}");
        }
        for no in ["/h/.local/share", "/h/.local/share/Trash 2/a", "/mnt/.Trash", "/mnt/.Trash/x", "/"] {
            assert!(!held(no), "{no}");
        }
    }
}
