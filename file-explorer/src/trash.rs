//! The Trash, by the freedesktop Trash specification 1.0: the home trash, and one on each other
//! file system. A trash is a folder with `files` (what was deleted) and `info` (for each, where it
//! was and when it was deleted). Everything here blocks: call it on a worker thread.

use std::collections::HashSet;
use std::ffi::{CStr, CString, OsStr};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustop_common::dialog::files::places::{from_uri, mounts, to_uri};
use rustop_common::dialog::files::{local_time, unix_seconds};

use crate::entry::{self, Entry};
use crate::names;

const INFO: &str = ".trashinfo";

/// What is said of an item that is not in its trash as it was looked at.
pub const GONE: &str = "it is no longer in the Trash";

/// What is said of a thing for which there is no Trash.
pub const NONE: &str = "its file system has no Trash";

/// What is said of a folder of which some is deleted for good and some is left, the job having been stopped.
pub const IN_PART: &str = "deleted in part";

/// Where the trashes are.
pub struct Roots {
    /// The home trash, `$XDG_DATA_HOME/Trash`.
    pub home: PathBuf,
    /// The text of `volumes::mount_table`.
    pub mountinfo: String,
}

impl Roots {
    /// Where the trashes of a window with these folders are now: the system's.
    #[cfg(not(test))]
    pub fn of(_: &rustop_common::dialog::files::Roots) -> Roots {
        Roots { home: rustop_common::data_dir().join("Trash"), mountinfo: crate::volumes::mount_table() }
    }

    /// In a test build one beside the window's own folders, for whatever file system the files are on: never the real
    /// one, nor one at a mount's top.
    #[cfg(test)]
    pub fn of(own: &rustop_common::dialog::files::Roots) -> Roots {
        Roots { home: own.state.with_file_name("Trash"), mountinfo: String::new() }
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
    /// Its record, as that was when the item was looked at or put; none if it had none. Whatever is done to an item is
    /// done only while this is still its record (`Held::of`): once the item is restored or deleted, the next thing
    /// thrown away under its name gets the same name in the trash.
    pub record: Option<RecordId>,
}

/// Which record one is: when it was written, and its text (where the thing was and when it was deleted, as they are
/// written; as a number). Not the file's device and inode: FAT numbers its files anew when a stick is put in again, and
/// btrfs its devices at a mount. And not where the item is to go: a drag out of the Trash says another place.
// shortcut: something thrown away twice from one path within one second has two records of one text, which are told apart by their times alone: where those are kept more coarsely than the two lie apart (two seconds on FAT) the second is taken for the first; write a line of the record's own into it, which other programs pass over, if that is met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordId {
    written: (i64, i64),
    text: u64,
}

impl RecordId {
    fn of(meta: &fs::Metadata, text: &[u8]) -> RecordId {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(text, &mut hasher);
        RecordId { written: (meta.mtime(), meta.mtime_nsec()), text: std::hash::Hasher::finish(&hasher) }
    }
}

/// What is in a plain file. By a link it could be anything; and a pipe is not waited for, nor read.
fn read_plain(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let mut bytes = Vec::new();
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    file.read_to_end(&mut bytes).map(|_| bytes)
}

impl Item {
    /// The item that the Trash lists as `e`.
    pub fn of(e: &Entry) -> Option<Item> {
        Some(Item { info: info_of(&e.path)?, file: e.path.clone(), original: e.origin.clone()?, deleted: e.deleted, record: e.record })
    }

    /// As it is listed: by the name it had, and nothing hidden, or it would be missed. None if it is gone.
    pub fn entry(&self) -> Option<Entry> {
        let e = match entry::read(&self.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            read => read.unwrap_or_else(|_| Entry::bare(self.file.clone(), entry::Kind::File)),
        };
        let name = self.original.file_name().map_or_else(|| e.name.clone(), OsStr::to_owned);
        Some(Entry { name, hidden: false, origin: Some(self.original.clone()), deleted: self.deleted, record: self.record, ..e })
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

/// The user a trash must belong to, and whose number a volume's trash has in its name: the one the program acts as.
pub fn own_uid() -> u32 {
    // SAFETY: only reads the process's own id.
    unsafe { libc::geteuid() }
}

/// What a trash at a volume's top is called: the user's own, and the user's part of one that everybody shares.
fn volume_trashes(uid: u32) -> [PathBuf; 2] {
    [format!(".Trash-{uid}").into(), format!(".Trash/{uid}").into()]
}

/// Whether a path is in a trash, `home` being the home trash. By the path alone: the disk is not asked. A function to
/// ask for many paths, which has the names made once.
// shortcut: a way in by a link is not noticed; ask the worker for the real path if that is ever met.
pub fn holds(home: &Path) -> impl Fn(&Path) -> bool {
    let trash = trash_of(home);
    move |path| trash(path).is_some()
}

/// The trash a path is in, as `holds` tells it.
fn trash_of(home: &Path) -> impl Fn(&Path) -> Option<PathBuf> {
    let [own, shared] = volume_trashes(own_uid());
    move |path| path.ancestors().find(|above| *above == home || above.ends_with(&own) || above.ends_with(&shared)).map(Path::to_owned)
}

/// The marks of `busy`.
pub struct Busy(Vec<fs::File>);

impl Drop for Busy {
    /// Taken away, and not only closed: a program that is just being started has the open files for a moment too.
    fn drop(&mut self) {
        self.0.iter().for_each(|files| drop(files.unlock()));
    }
}

/// Marks the trashes that these paths are in as having things taken out of them, or `deleting` as being emptied, for as
/// long as the answer is kept. Fails with `ErrorKind::WouldBlock` while the other is done there by any window of the
/// program: each can be a process of its own, and none sees the others' jobs. Taking out goes on beside taking out.
/// A file system without such locks has no mark, and nothing fails there.
pub fn busy(home: &Path, paths: &[&Path], deleting: bool) -> io::Result<Busy> {
    let trash_of = trash_of(home);
    let trashes: HashSet<PathBuf> = paths.iter().filter_map(|path| trash_of(path)).collect();
    let mut marks = Busy(Vec::new());
    for trash in trashes {
        let Ok(files) = fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(trash.join("files")) else { continue };
        let marked = if deleting { files.try_lock() } else { files.try_lock_shared() };
        if matches!(marked, Err(fs::TryLockError::WouldBlock)) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        marks.0.push(files);
    }
    Ok(marks)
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

/// The way to an open folder that no renaming or link can change.
fn by_fd(dir: &fs::File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

/// Holds a folder open without a right to it, only to reach what is in it by `by_fd`. `flags`: `O_NOFOLLOW`, or 0.
fn hold_dir(path: &Path, flags: libc::c_int) -> io::Result<fs::File> {
    fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY | flags).open(path)
}

fn mount_of(dir: &fs::File) -> io::Result<u64> {
    mount_id(dir.as_raw_fd(), c"", libc::AT_EMPTY_PATH)
}

/// A trash, looked at once and held open: whatever is put in place of its folders meanwhile, what is done by way of this
/// is done to those that were looked at. Its `files` and its `info` are folders of its own, real ones of the user's on the
/// mount it is on; None: not there. By a link, or with something mounted there, they could be any folder, whose contents
/// would be deleted as if they had been thrown away, or which would get what is.
/// One way out is left: the home trash may be a link (`new`), so one put there before it is opened is followed, if it
/// leads to a real `files` and `info` of the user's.
pub struct Held {
    path: PathBuf,
    trash: fs::File,
    files: Option<fs::File>,
    info: Option<fs::File>,
}

impl Held {
    /// `ErrorKind::NotFound` if there is no trash. The home trash itself may be reached by a link, which is the user's
    /// own doing; a volume's may not. `make`: its folders are made if they are not there.
    fn new(trash: &Path, make: bool) -> io::Result<Held> {
        let alone = |path: &Path| io::Error::other(format!("{} is a link, a mount or somebody else's, so this Trash is left alone", path.display()));
        let real = |at: &Path, shown: &Path| hold_dir(at, libc::O_NOFOLLOW).map_err(|e| if matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) { alone(shown) } else { e });
        let own = |dir: &fs::File| io::Result::Ok(dir.metadata()?.uid() == own_uid());
        let [private, shared] = volume_trashes(own_uid());
        let dir = if trash.ends_with(&shared) {
            let above = trash.parent().unwrap_or(trash);
            real(&by_fd(&real(above, above)?).join(trash.file_name().unwrap_or_default()), trash)?
        } else if trash.ends_with(&private) {
            real(trash, trash)?
        } else {
            hold_dir(trash, 0)?
        };
        if (trash.ends_with(&shared) || trash.ends_with(&private)) && !own(&dir)? {
            return Err(alone(trash));
        }
        let mount = mount_of(&dir)?;
        let part = |sub: &str| {
            let at = by_fd(&dir).join(sub);
            if make && let Err(e) = fs::DirBuilder::new().mode(0o700).create(&at).or_else(|e| if e.kind() == io::ErrorKind::AlreadyExists { Ok(()) } else { Err(e) }) {
                return Err(e);
            }
            match real(&at, &trash.join(sub)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Ok(part) if !own(&part)? || mount_of(&part)? != mount => Err(alone(&trash.join(sub))),
                part => part.map(Some),
            }
        };
        let (files, info) = (part("files")?, part("info")?);
        Ok(Held { path: trash.into(), trash: dir, files, info })
    }

    /// The trash that an item is in, as it is now, for as long as something is done to the item. None: the item is not
    /// in it as it was looked at: there is no such trash, or its record is gone or is another one (`GONE`). Everything
    /// that is done to an item begins here.
    /// What can wait after this (a question, a pause, a long look through a folder) is followed by `has` before
    /// anything is moved or deleted.
    pub fn of(item: &Item) -> io::Result<Option<Held>> {
        match Held::around(item) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            held => held.map(|held| held.has(item).then_some(held)),
        }
    }

    /// Whether the item is in it still as it was looked at: asked right before it is moved out or deleted.
    // shortcut: between this and the system's call that then goes by the item's name another program can still change the name's file; a lock on the trash, which no other program would heed, is all that could close that.
    pub fn has(&self, item: &Item) -> bool {
        self.record_id(item) == item.record
    }

    /// The trash at the place of an item's, whatever has the item's name in it by now.
    fn around(item: &Item) -> io::Result<Held> {
        Held::new(item.info.parent().and_then(Path::parent).unwrap_or(Path::new("/")), false)
    }

    /// Fails if other folders are at its path by now.
    fn still_there(&self) -> io::Result<()> {
        let now = Held::new(&self.path, false)?;
        let id = |dir: &fs::File| dir.metadata().ok().map(|m| (m.dev(), m.ino()));
        let same = |a: &Option<fs::File>, b: &Option<fs::File>| a.as_ref().map(id) == b.as_ref().map(id);
        if id(&self.trash) == id(&now.trash) && same(&self.files, &now.files) && same(&self.info, &now.info) {
            return Ok(());
        }
        Err(io::Error::other(format!("{} is another folder by now, so this Trash is left alone", self.path.display())))
    }

    /// The folder that has what was thrown away, by a way that stays, and its path. `ErrorKind::NotFound` if it is not there.
    pub fn files(&self) -> io::Result<(PathBuf, PathBuf)> {
        let files = self.files.as_ref().ok_or(io::ErrorKind::NotFound)?;
        Ok((by_fd(files), self.path.join("files")))
    }

    /// Takes out the info file and the size of an item whose file is gone. Failing is no error: an info file without its
    /// file is not listed.
    pub fn forget(&self, item: &Item) {
        if let (Some(info), Some(name)) = (&self.info, item.info.file_name()) {
            let _ = fs::remove_file(by_fd(info).join(name));
        }
        self.forget_size(item);
    }

    /// Which file an item's record is now, if it has one.
    fn record_id(&self, item: &Item) -> Option<RecordId> {
        record_at(&by_fd(self.info.as_ref()?).join(item.info.file_name()?))
    }

    fn forget_size(&self, item: &Item) {
        if let Some(file) = file_of(&item.info) {
            record_size(&by_fd(&self.trash), file.file_name().unwrap_or_default(), None);
        }
    }
}

/// Which record is at a path, if anything is there. What is no plain file of a record's size has no text.
fn record_at(info: &Path) -> Option<RecordId> {
    let meta = info.symlink_metadata().ok()?;
    let text = if meta.is_file() && meta.len() < 1 << 20 { read_plain(info).unwrap_or_default() } else { Vec::new() };
    Some(RecordId::of(&meta, &text))
}

/// The trash of an item, held for as long as the items that follow are in the same one.
fn held_for<'a>(held: &'a mut Option<Held>, item: &Item) -> Option<&'a Held> {
    let trash = item.info.parent().and_then(Path::parent)?;
    if held.as_ref().is_none_or(|held| held.path != trash) {
        *held = Held::around(item).ok();
    }
    held.as_ref()
}

/// Forgets the records of those of these items whose file is gone from its trash, looking again for so long: a
/// program that took the files out moves them in its own time. What is still there by then keeps its record; and a
/// record of the same name that is not the one the item was listed with (`Held::has`) is a new one, of something
/// trashed since, and is left alone. It blocks.
pub fn forget_gone(mut items: Vec<Item>, patience: Duration) {
    let until = std::time::Instant::now() + patience;
    loop {
        let mut held = None;
        items.retain(|item| {
            let Some(held) = held_for(&mut held, item) else { return true };
            let Ok((files, _)) = held.files() else { return true };
            let gone = files.join(item.file.file_name().unwrap_or_default()).symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
            if gone && item.record.is_some() && held.has(item) {
                held.forget(item);
            }
            !gone
        });
        if items.is_empty() || std::time::Instant::now() >= until {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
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
            _ if is_own(&trash, uid) && Held::new(&trash, false).is_ok() => return Ok(Some(trash)),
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
    // Held: it is looked at, and moved from, by one way.
    let folder = hold_dir(parent, 0)?;
    let real = fs::canonicalize(by_fd(&folder))?;
    // Past a link, `..` is not what its text says.
    let climbs = parent.components().any(|c| c == Component::ParentDir);
    // Joined anew, without a slash at the end, which would have the system follow a link.
    let path = if climbs { real.join(name) } else { parent.join(name) };
    let source = by_fd(&folder).join(name);
    source.symlink_metadata()?;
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
        let own = top.map(|top| own_trash(top, own_uid())).transpose()?.flatten();
        let trash = own.ok_or_else(|| io::Error::new(io::ErrorKind::CrossesDevices, "its file system has no Trash that can be used"))?;
        let inside = top.and_then(|top| real.strip_prefix(top).ok()).unwrap_or(&real);
        (trash, inside.join(name))
    };
    let held = Held::new(&trash, true)?;
    let at = fs::canonicalize(by_fd(&held.trash))?;
    if real.starts_with(&at) {
        return Err(invalid("it is in the Trash already"));
    }
    if at.starts_with(real.join(name)) {
        return Err(invalid("the Trash is in it"));
    }
    let tm = local_time(unix_seconds(now)).ok_or_else(|| invalid("the clock is wrong"))?;
    place(&source, path, &held, &info_text(&stored, &tm))
}

/// Moves what is at `path` into the trash under a name that is free there, its info file first: that takes the name.
/// `original` is the path that is said of it.
fn place(path: &Path, original: PathBuf, trash: &Held, text: &str) -> io::Result<Item> {
    let (Some(files), Some(infos)) = (&trash.files, &trash.info) else { return Err(io::ErrorKind::NotFound.into()) };
    let (files, infos) = (by_fd(files), by_fd(infos));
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
        // Not synced, as GLib and KDE do not: that takes some 10 ms a record on a disk, and for all of a job at once
        // (`syncfs`) as long as any other program's unwritten data. A power cut can so leave a thing in the trash with
        // an empty record, which is not lost: `leftovers` has it.
        let record = out.write_all(text.as_bytes()).and_then(|()| out.metadata()).map(|meta| RecordId::of(&meta, text.as_bytes()));
        match record.as_ref().map_err(|e| io::Error::new(e.kind(), e.to_string())).and_then(|_| rename_new(path, &file)) {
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
            record_size(&by_fd(&trash.trash), &name, Some(format!("{} {made} {}", disk_size(&file), encode(name.as_ref()))));
        }
        let deleted = parse_info(text).and_then(|(_, date)| time(&date));
        let file = trash.path.join("files").join(&name);
        return Ok(Item { info: info_of(&file).unwrap_or(info), file, original, deleted, record: record.ok() });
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
    let (mut total, mut seen, mut todo) = (0u64, HashSet::new(), vec![dir.to_owned()]);
    while let Some(path) = todo.pop() {
        let Ok(meta) = path.symlink_metadata() else { continue };
        if meta.is_dir() {
            todo.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
        } else if meta.nlink() > 1 && !seen.insert((meta.dev(), meta.ino())) {
            continue; // another name of a file already counted
        }
        total = total.saturating_add(meta.blocks().saturating_mul(512));
    }
    total
}

type Lock = Arc<Mutex<()>>;

/// The lock of one trash's `directorysizes`: two jobs at once must not lose each other's lines. One for each trash, so
/// that a volume that does not answer holds up no other's.
fn sizes_lock(trash: &Path) -> Lock {
    static LOCKS: Mutex<Vec<((u64, u64), Lock)>> = Mutex::new(Vec::new());
    // Asked of the disk before the list is held.
    let id = trash.metadata().map(|m| (m.dev(), m.ino())).unwrap_or_default();
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, lock)) = locks.iter().find(|(of, _)| *of == id) {
        return lock.clone();
    }
    locks.push((id, Arc::default()));
    locks[locks.len() - 1].1.clone()
}

/// Replaces the line of the folder `name` in the `directorysizes` of a trash, or takes it out. `trash`: `by_fd`.
fn record_size(trash: &Path, name: &OsStr, line: Option<String>) {
    rewrite_sizes(trash, &|of| of == name, line);
}

/// Takes the lines of what is no longer in these items' trashes out of their `directorysizes`: once for each trash, after
/// many were deleted (`remove`), where once for each item would read the whole file as often as it has lines.
pub fn forget_sizes(items: &[Item]) {
    let mut seen = HashSet::new();
    for item in items.iter().filter(|item| item.info.parent().and_then(Path::parent).is_some_and(|trash| seen.insert(trash))) {
        let Ok(held) = Held::around(item) else { continue };
        let files = held.files.as_ref().map(by_fd);
        let there = |name: &OsStr| files.as_ref().is_some_and(|files| files.join(name).symlink_metadata().is_ok());
        rewrite_sizes(&by_fd(&held.trash), &|name| !there(name), None);
    }
}

/// Writes the `directorysizes` of a trash again without the lines of the folders that `gone` names, and with `line`.
/// The file is only a cache for other programs, so failing to write it is no error.
fn rewrite_sizes(trash: &Path, gone: &dyn Fn(&OsStr) -> bool, line: Option<String>) {
    let lock = sizes_lock(trash);
    let _held = lock.lock();
    let path = trash.join("directorysizes");
    // (`write_atomic` follows no link either.)
    let old = match read_plain(&path) {
        Ok(old) => String::from_utf8_lossy(&old).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let other = |line: &&str| line.splitn(3, ' ').nth(2).and_then(decode).is_none_or(|n| !gone(n.as_os_str()));
    let new: String = old.lines().filter(other).chain(line.as_deref()).flat_map(|line| [line, "\n"]).collect();
    if new != old {
        let _ = rustop_common::write_atomic(&path, new);
    }
}

/// Every trash there is that has folders of its own (`Held`), each with what a relative path in it starts from.
fn trashes(roots: &Roots) -> Vec<(PathBuf, PathBuf)> {
    let mut all = vec![(roots.home.clone(), roots.home.parent().unwrap_or(&roots.home).to_owned())];
    for top in mount_points(roots) {
        all.extend(trashes_of(&top, own_uid()).into_iter().filter(|trash| is_own(trash, own_uid())).map(|trash| (trash, top.clone())));
    }
    // A file system can be mounted at two places.
    let mut seen = HashSet::new();
    all.retain(|(trash, _)| Held::new(trash, false).is_ok_and(|held| held.files.is_some() && held.info.is_some()) && fs::metadata(trash).is_ok_and(|m| seen.insert((m.dev(), m.ino()))));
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
        left.extend(files.filter(|file| !known.contains(file.as_path())).filter_map(|file| {
            let info = info_of(&file)?;
            Some(Item { record: record_at(&info), info, original: file.clone(), file, deleted: None })
        }));
        let alone = |info: &PathBuf| file_of(info).is_some_and(|file| file.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
        left.extend(infos.filter(alone).map(|info| Item { record: record_at(&info), file: info.clone(), original: info.clone(), info, deleted: None }));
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
    let record = info.metadata().ok().filter(|m| m.is_file() && m.len() < 1 << 20)?;
    let text = fs::read_to_string(info.path()).ok()?;
    let (stored, date) = parse_info(&text)?;
    Some(Item { info: info.path(), file, original: base.join(stored), deleted: time(&date), record: Some(RecordId::of(&record, text.as_bytes())) })
}

/// Makes the folder `to` is to be in, then runs `put`. When either fails, the folders made are taken away again.
/// They are the user's alone: who could look into the ones that were there before is not known here.
/// `ErrorKind::NotADirectory` when a file is where a folder would be.
pub fn with_parents<T>(to: &Path, put: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let parent = to.parent().unwrap_or(to);
    // The deepest first.
    let missing: Vec<&Path> = parent.ancestors().take_while(|dir| dir.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound)).collect();
    let made = make_private(parent).map_err(|e| match e.kind() {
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

/// Opens the folder at `path`, never by a link. None: it is on another mount than `mount`, and is left alone. If it is
/// the user's own and its owner lacks any of these `rights`, it is given them first.
fn enter(path: &Path, mount: u64, rights: u32) -> io::Result<Option<fs::File>> {
    // Only held: that needs no right to the folder, and what is done next is done to this very one.
    let held = hold_dir(path, libc::O_NOFOLLOW)?;
    if mount_of(&held)? != mount {
        return Ok(None);
    }
    let (at, meta) = (by_fd(&held), held.metadata()?);
    if meta.mode() & rights != rights && meta.uid() == own_uid() {
        // If it fails, what needs the right says so.
        let _ = fs::set_permissions(&at, fs::Permissions::from_mode(meta.mode() & 0o7777 | rights));
    }
    fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(&at).map(Some)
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

/// So many folders in each other are gone through, and no more: `walk` calls itself for each, on a stack that has an
/// end (`ops::STACK`, of which this takes a part), and running out of it would end the whole program. Nothing a
/// person or a program makes by its path is a twentieth as deep; an open folder for each is needed besides.
const DEEPEST: usize = 20_000;

/// How a folder is gone through.
struct Walk<'a> {
    /// A folder on another mount than this one ends it, with `ErrorKind::ResourceBusy`.
    mount: u64,
    /// What is in it is deleted.
    delete: bool,
    /// As in `enter`.
    rights: u32,
    /// A folder that may not be read is passed over, and not an error.
    pass_closed: bool,
    /// Something was deleted.
    gone: bool,
    go_on: &'a mut dyn FnMut(&Path) -> bool,
}

/// Goes through the folder open as `dir`, which is so many folders `deep` in what was named, and deletes what is in it if
/// asked. Never by a link, and by way of /proc, so that no path is too long for the system. `shown` is the folder's
/// path, for the error.
fn walk(dir: &fs::File, shown: &Path, deep: usize, how: &mut Walk) -> io::Result<()> {
    if deep > DEEPEST {
        return Err(io::Error::other(format!("more than {DEEPEST} folders lie in each other in it, which is deeper than this goes")));
    }
    let at = by_fd(dir);
    // Read whole, so that only one folder a level is open.
    let entries = fs::read_dir(&at)?.map(|entry| entry.and_then(|e| Ok((e.file_name(), e.file_type()?.is_dir())))).collect::<io::Result<Vec<_>>>()?;
    for (name, folder) in entries {
        let (path, shown) = (at.join(&name), shown.join(&name));
        if !(how.go_on)(&shown) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if folder {
            let sub = match enter(&path, how.mount, how.rights) {
                Err(e) if how.pass_closed && e.kind() == io::ErrorKind::PermissionDenied => continue,
                sub => sub?.ok_or_else(|| io::Error::new(io::ErrorKind::ResourceBusy, format!("something is mounted in it, at {}", shown.display())))?,
            };
            walk(&sub, &shown, deep + 1, how)?;
            if how.delete {
                fs::remove_dir(&path)?;
                how.gone = true;
            }
        } else if how.delete {
            fs::remove_file(&path)?;
            how.gone = true;
        }
    }
    Ok(())
}

/// Looks through a folder, then deletes it if asked. Anything else is deleted as the one thing it is.
fn tree(path: &Path, delete: bool, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    let absolute = std::path::absolute(path)?;
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "this can't be deleted"));
    };
    // By its name in the folder, without a slash at the end, which would have the system follow a link.
    tree_in(&hold_dir(parent, 0)?, name, &absolute, delete.then_some(&|| Ok(())), false, go_on)
}

/// The same of what is called `name` in an open folder; `shown` is its path. `delete` is asked once it is looked through,
/// and nothing is deleted if that fails. `unlock`: the user's own folders in it are made readable to look through them, and
/// writable once they are to be emptied.
/// Where nothing is to be deleted, a folder that may not be read is passed over: whoever then takes the tree apart
/// cannot read it either, and leaves it where it is.
fn tree_in(parent: &fs::File, name: &OsStr, shown: &Path, delete: Option<&dyn Fn() -> io::Result<()>>, unlock: bool, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    let path = by_fd(parent).join(name);
    let folder = path.symlink_metadata()?.is_dir();
    // The folder it is in tells whether something is mounted on the folder itself.
    let mount = mount_of(parent)?;
    let (look, empty) = if unlock { (0o500, 0o700) } else { (0, 0) };
    let open = |rights| enter(&path, mount, rights)?.ok_or_else(|| io::Error::new(io::ErrorKind::ResourceBusy, "something is mounted on it"));
    let mut how = Walk { mount, delete: false, rights: look, pass_closed: delete.is_none(), gone: false, go_on };
    if folder {
        match open(look) {
            Err(e) if how.pass_closed && e.kind() == io::ErrorKind::PermissionDenied => {}
            dir => walk(&dir?, shown, 1, &mut how)?,
        }
    }
    let Some(sure) = delete else { return Ok(()) };
    sure()?;
    if !folder {
        return fs::remove_file(path);
    }
    (how.delete, how.rights) = (true, empty);
    let emptied = walk(&open(empty)?, shown, 1, &mut how);
    emptied.map_err(|e| if how.gone && e.kind() == io::ErrorKind::Interrupted { io::Error::new(e.kind(), IN_PART) } else { e })?;
    fs::remove_dir(path)
}

/// `ErrorKind::ResourceBusy` if something is mounted on the folder or anywhere in it, as far as it can be read: a folder
/// that may not be is passed over. `go_on` is asked as in `delete`.
pub fn no_mounts(path: &Path, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    tree(path, false, go_on)
}

/// Deletes for good: a link itself, never what it leads to, and never what is mounted.
/// With something mounted on a folder or in it (`ErrorKind::ResourceBusy`) nothing is deleted.
/// `go_on` is asked at each thing in a folder, with its path, while the folder is looked through and again as
/// it is deleted: false stops there (`ErrorKind::Interrupted`), and what is deleted by then stays deleted: the error is then `IN_PART`.
pub fn delete(path: &Path, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<()> {
    tree(path, true, go_on)
}

/// Deletes an item for good, as `delete` does, also with folders of the user's in it that may not be written to.
/// What fails or is stopped halfway stays in the Trash. False, and no failure: it was not there as it was looked at
/// (`Held::of`), and nothing was deleted. The line that says a folder's size stays: `forget_sizes` takes it out, with
/// those of the others that are deleted.
pub fn remove(item: &Item, go_on: &mut dyn FnMut(&Path) -> bool) -> io::Result<bool> {
    let Some(held) = Held::of(item)? else { return Ok(false) };
    // An info file that was alone when it was listed: the file comes after it, and may have come by now.
    let alone = item.file == item.info;
    let come = |file: PathBuf| held.files.as_ref().is_some_and(|files| by_fd(files).join(file.file_name().unwrap_or_default()).symlink_metadata().is_ok());
    if alone && file_of(&item.info).is_some_and(come) {
        return Ok(false);
    }
    // Looked through, and that can have taken as long as a pause: it is deleted only if it is still the item.
    let other = std::cell::Cell::new(false);
    let sure = || {
        held.still_there()?;
        other.set(!held.has(item));
        if other.get() { Err(io::ErrorKind::NotFound.into()) } else { Ok(()) }
    };
    // The info file last: until then what is left can be restored. (It can be a folder, or a link, if it is broken.)
    for (dir, path) in [(held.files.as_ref().filter(|_| !alone), &item.file), (held.info.as_ref(), &item.info)] {
        let (Some(dir), Some(name)) = (dir, path.file_name()) else { continue };
        match tree_in(dir, name, path, Some(&sure), true, go_on) {
            Err(_) if other.get() => return Ok(false),
            // `InvalidFilename`: with `INFO` after it the name of a file without one can be too long to be there.
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidFilename) && by_fd(dir).join(name).symlink_metadata().is_err() => {}
            done => done?,
        }
    }
    // (Not `forget`: a record of this name would be a new one by now, of something else.)
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// As the program deletes one: then its size is forgotten.
    fn remove(item: &Item) -> io::Result<()> {
        super::remove(item, &mut |_| true)?;
        forget_sizes(std::slice::from_ref(item));
        Ok(())
    }

    /// What `restore` says of something in the way.
    const TAKEN: &str = "something is there";

    /// Puts an item back at `to` as the program does: by `Op::Restore`. Whatever that asks is answered with Skip, and the
    /// error is what it asked about, or what it left out unasked.
    fn restore(item: &Item, to: &Path) -> Result<(), String> {
        use crate::ops::{self, Answer, Control, Env, Op, Progress, Question};
        struct Skips(std::cell::RefCell<Vec<String>>);
        impl Control for Skips {
            fn progress(&self, _: &Progress) {}

            fn ask(&self, q: Question) -> (Answer, bool) {
                self.0.borrow_mut().push(match q {
                    Question::Failed { error, .. } => error,
                    _ => TAKEN.into(),
                });
                (Answer::Skip, false)
            }

            fn wait_if_paused(&self) -> bool {
                true
            }
        }
        // (A restore asks nothing of where the trashes are: the item says where it is.)
        let (skips, env) = (Skips(Default::default()), Env { trash: Roots { home: PathBuf::new(), mountinfo: String::new() } });
        let done = ops::run(Op::Restore(vec![Item { original: to.into(), ..item.clone() }]), &env, &skips);
        let said = skips.0.into_inner().into_iter().chain(done.skipped.into_iter().map(|(_, why)| why)).next();
        said.map_or(Ok(()), Err)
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
            let roots = Roots { home: dir.join("Trash"), mountinfo: String::new() };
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
    fn of_what_was_taken_away_only_its_very_record_is_forgotten() {
        let t = Dir::new("forget-gone");
        let [taken, kept, again] = ["taken", "kept", "again"].map(|name| t.put(&t.file(name, name)));
        let noted = vec![taken.clone(), kept.clone(), again.clone()];
        assert!(noted.iter().all(|item| item.record.is_some()));
        // Another program moves one away. A second one went another way, and something of its name was trashed since,
        // whose record is there before its file is: that one is a new record, and stays.
        fs::rename(&taken.file, t.0.join("elsewhere")).unwrap();
        fs::remove_file(&again.file).unwrap();
        fs::remove_file(&again.info).unwrap();
        // (Told apart by its text, wherever the file system puts it.)
        fs::write(&again.info, fs::read(&kept.info).unwrap()).unwrap();
        forget_gone(noted, Duration::ZERO);
        assert!(!taken.info.exists(), "its file is gone: forgotten");
        assert!(kept.info.exists() && kept.file.exists(), "its file is still there");
        assert!(again.info.exists(), "a new record of the same name");
        // One that was listed without a record has none to forget, whatever is there later.
        let late = t.put(&t.file("late", ""));
        fs::write(&late.info, "new").unwrap();
        fs::remove_file(&late.file).unwrap();
        forget_gone(vec![Item { record: None, ..late.clone() }], Duration::ZERO);
        assert!(late.info.exists());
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
        assert_eq!(restore(&item, &path).unwrap_err(), TAKEN);
        assert_eq!((fs::read_to_string(&path).unwrap(), fs::read_to_string(&item.file).unwrap()), ("new".into(), "old".into()));
        // A broken link is something too.
        fs::remove_file(&path).unwrap();
        symlink("gone", &path).unwrap();
        assert_eq!(restore(&item, &path).unwrap_err(), TAKEN);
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
        assert_eq!(error, format!("{} is not a folder", t.0.join("sub").display()));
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
        // (Not `volumes::mount_table`, which can be told of another table.)
        t.1.mountinfo = String::from_utf8_lossy(&fs::read("/proc/self/mountinfo").unwrap()).into_owned();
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
        // As `Roots::of` reads the table: a byte that is no text is U+FFFD there.
        t.1.mountinfo = format!("2 1 0:2 / {}/\u{fffd}/tree/in rw - ext4 /dev/y rw\n", t.0.display());
        assert_eq!(put(&odd.join("tree"), &t.1, SystemTime::now()).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        assert!(there(&odd.join("tree/in")));
    }

    #[test]
    fn a_failed_restore_leaves_no_folders_behind() {
        let Some(shm) = crate::tests::elsewhere() else { return };
        let (t, other) = (Dir::new("tidy"), Dir::under(shm, "tidy"));
        // To another file system a restore copies, and a pipe is not copied.
        crate::tests::fifo(&t.0.join("a"));
        let item = t.put(&t.0.join("a"));
        fs::create_dir(other.0.join("was")).unwrap();
        assert_eq!(restore(&item, &other.0.join("was/new/deeper/a")).unwrap_err(), "a pipe is not copied");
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
        let Some(shm) = crate::tests::elsewhere() else { return };
        let (mut t, other) = (Dir::new("home"), Dir::under(shm, "a mount"));
        let top = &other.0;
        let path = other.file("a", "far");
        let trash = |t: &Dir| put(&path, &t.1, SystemTime::now());

        // No mount is known there: refused, nothing moved, nothing left behind.
        assert_eq!(trash(&t).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert_eq!((there(&path), t.held()), (true, (0, 0)));

        let point = top.to_str().unwrap().replace(' ', "\\040");
        t.1.mountinfo = format!("1 0 0:1 / / rw - ext4 /dev/x rw\n2 1 0:2 / {point} rw - ext4 /dev/y rw\n");
        let own = top.join(format!(".Trash-{}", own_uid()));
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
        round(&shared.join(own_uid().to_string()));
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
        // (Of the sizes, those of what is there stay.)
        assert_eq!((t.held(), t.sizes(), there(&kept)), ((1, 2), "4096 1 no%20file\n".into(), true));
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
        let item = Item { info: infos.join("Documents.trashinfo"), file: files.join("Documents"), original: t.0.join("was"), deleted: None, record: record_at(&infos.join("Documents.trashinfo")) };
        assert!(there(&item.info) && there(&item.file), "{sub} by {how}: the test finds what it is about");
        assert_eq!((list(&t.1), everything(&t.1)), (vec![], vec![]), "{sub} by {how}");
        // Also if it was listed before it became so.
        let removed = [remove(&item), remove(&Item { file: item.info.clone(), ..item.clone() })].map(|done| done.map_err(|e| e.to_string()));
        for done in removed.into_iter().chain([restore(&item, &item.original)]) {
            assert!(done.unwrap_err().contains("is left alone"), "{sub} by {how}");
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

    /// A trash like a volume's, with a folder `docs` in it, and `real/`, which has a `docs`, a `docs.trashinfo` and a
    /// trash's two folders with the same: what a swap leads to, and nothing of which may go.
    fn with_a_way_out(tag: &str) -> (Dir, Item) {
        let mut t = Dir::new(tag);
        t.1.home = t.0.join(format!(".Trash-{}", own_uid()));
        fs::create_dir(t.0.join("docs")).unwrap();
        t.file("docs/a", "thrown away");
        let item = t.put(&t.0.join("docs"));
        for under in ["real", "real/files", "real/info"] {
            fs::create_dir_all(t.0.join(under).join("docs")).unwrap();
            t.file(format!("{under}/docs/a"), "kept");
            t.file(format!("{under}/docs.trashinfo"), "kept");
            t.file(format!("{under}/directorysizes"), "1 1 docs\n");
        }
        (t, item)
    }

    #[test]
    fn a_trash_that_is_swapped_while_it_is_emptied_leads_nowhere() {
        let outside = |t: &Dir| ["real", "real/files", "real/info"].map(|under| {
            let at = t.0.join(under);
            (fs::read_to_string(at.join("docs/a")).ok(), fs::read_to_string(at.join("docs.trashinfo")).ok(), fs::read_to_string(at.join("directorysizes")).ok())
        });
        // What is swapped for a link, for what, and at which thing: looked through, then deleted, `a` is gone through twice.
        for (tag, sub, to, nth) in [("files", "files", "real", 1), ("info", "info", "real", 2), ("whole", "", "real", 1), ("late", "files", "real", 2)] {
            let (t, item) = with_a_way_out(&format!("swap-{tag}"));
            let (before, at, aside) = (outside(&t), t.1.home.join(sub), t.0.join("aside"));
            let mut n = 0;
            let done = super::remove(&item, &mut |_| {
                n += 1;
                if n == nth {
                    fs::rename(t.0.join(&at), &aside).unwrap();
                    symlink(t.0.join(to), t.0.join(at.components().collect::<PathBuf>())).unwrap();
                }
                true
            });
            assert!(n >= nth && done.as_ref().is_err_and(|e| e.to_string().contains("is left alone")), "{tag}: {done:?}");
            assert_eq!(outside(&t), before, "{tag}");
            // Before anything is deleted, nothing is.
            let thrown = if sub == "files" { aside.join("docs/a") } else { aside.join("files/docs/a") };
            assert_eq!(there(&thrown), nth == 1, "{tag}");
        }
        // Swapped since it was listed, by a link or for another folder that is no trash.
        let (t, item) = with_a_way_out("swap-before");
        let before = outside(&t);
        fs::rename(&t.1.home, t.0.join("aside")).unwrap();
        symlink(t.0.join("real"), &t.1.home).unwrap();
        for done in [remove(&item).map_err(|e| e.to_string()), restore(&item, &t.0.join("back"))] {
            assert!(done.unwrap_err().contains("is left alone"));
        }
        assert!(put(&t.file("new", ""), &t.1, SystemTime::now()).unwrap_err().to_string().contains("is left alone"));
        assert_eq!((outside(&t), there(&t.0.join("back")), there(&t.0.join("new"))), (before, false, true));
    }

    #[test]
    fn what_is_thrown_away_goes_to_the_trash_that_was_looked_at() {
        let (t, _) = with_a_way_out("swap-put");
        let (held, new) = (Held::new(&t.1.home, true).unwrap(), t.file("new", "new"));
        fs::rename(&t.1.home, t.0.join("aside")).unwrap();
        symlink(t.0.join("real"), &t.1.home).unwrap();
        place(&new, new.clone(), &held, "[Trash Info]\nPath=/new\n").unwrap();
        assert!(there(&t.0.join("aside/files/new")) && there(&t.0.join("aside/info/new.trashinfo")));
        assert!(!there(&t.0.join("real/files/new")) && !there(&t.0.join("real/info/new.trashinfo")));
    }

    #[test]
    fn the_sizes_are_written_and_read_through_no_link() {
        let t = Dir::new("sizes-link");
        let outside = t.file("outside", "4096 1 tree\nkept\n");
        let kept = || fs::read_to_string(&outside).unwrap() == "4096 1 tree\nkept\n";
        let folder = || {
            fs::create_dir(t.0.join("tree")).unwrap();
            t.0.join("tree")
        };
        t.put(&t.file("first", "")); // so that there is a trash
        // (A link at the temporary name is `write_atomic`'s own test.)
        let item = t.put(&folder());
        assert!(t.sizes().ends_with(" tree\n"));
        remove(&item).unwrap();
        assert!(t.sizes().is_empty());
        // The file itself as a link: a cache that is not there is no loss, and what it leads to is not read either.
        fs::remove_file(t.1.home.join("directorysizes")).unwrap();
        symlink(&outside, t.1.home.join("directorysizes")).unwrap();
        remove(&t.put(&folder())).unwrap();
        assert!(kept() && fs::read_link(t.1.home.join("directorysizes")).unwrap() == outside);
    }

    #[test]
    fn the_sizes_of_many_that_are_deleted_are_taken_out_at_once() {
        let t = Dir::new("sizes-many");
        let items = ["a", "b", "c"].map(|name| {
            fs::create_dir(t.0.join(name)).unwrap();
            t.put(&t.0.join(name))
        });
        let named = |t: &Dir| t.sizes().lines().map(|line| line.rsplit(' ').next().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(named(&t), ["a", "b", "c"]);
        // One of many leaves its line, and the file unread; then every line of what is gone goes, whoever's it was.
        assert!(super::remove(&items[0], &mut |_| true).unwrap());
        fs::write(t.1.home.join("directorysizes"), format!("{}4096 1 long%20gone\n", t.sizes())).unwrap();
        assert_eq!(named(&t), ["a", "b", "c", "long%20gone"]);
        forget_sizes(&items);
        assert_eq!(named(&t), ["b", "c"]);
        // Each trash has a lock of its own for this file, which is the same one every time.
        let other = Dir::new("sizes-other");
        assert!(Arc::ptr_eq(&sizes_lock(&t.0), &sizes_lock(&t.0)) && !Arc::ptr_eq(&sizes_lock(&t.0), &sizes_lock(&other.0)));
    }

    #[test]
    fn a_folder_that_may_not_be_read_is_passed_over_where_mounts_are_looked_for_only() {
        // SAFETY: only reads the process's own id. (To root nothing is closed.)
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let t = Dir::new("closed");
        fs::create_dir_all(t.0.join("tree/shut/in")).unwrap();
        t.file("tree/open", "");
        let mode = |mode| fs::set_permissions(t.0.join("tree/shut"), fs::Permissions::from_mode(mode)).unwrap();
        mode(0);
        let mut seen = Vec::new();
        no_mounts(&t.0.join("tree"), &mut |at| {
            seen.push(at.strip_prefix(&t.0).unwrap().to_owned());
            true
        })
        .unwrap();
        seen.sort();
        assert_eq!(seen, [Path::new("tree/open"), Path::new("tree/shut")]);
        // Itself closed, too; but what is to be deleted has to be seen through first.
        no_mounts(&t.0.join("tree/shut"), &mut |_| true).unwrap();
        assert_eq!(delete(&t.0.join("tree")).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        mode(0o755);
        assert!(there(&t.0.join("tree/shut/in")) && there(&t.0.join("tree/open")));
    }

    #[test]
    fn what_is_deleted_for_good_is_looked_at_again_once_it_is_looked_through() {
        let t = Dir::new("swap-item");
        let folder = |file: &str| {
            fs::create_dir(t.0.join("d")).unwrap();
            t.file(Path::new("d").join(file), "");
            t.put(&t.0.join("d"))
        };
        let item = folder("mine");
        // While it is looked through, which a pause makes as long as it likes, another program restores it elsewhere
        // and throws another folder of its name away.
        let mut theirs = None;
        let removed = super::remove(&item, &mut |_| {
            if theirs.is_none() {
                fs::rename(&item.file, t.0.join("elsewhere")).unwrap();
                fs::remove_file(&item.info).unwrap();
                theirs = Some(folder("theirs"));
            }
            true
        });
        let theirs = theirs.unwrap();
        assert!(!removed.unwrap(), "it was not there to delete");
        assert!(there(&theirs.file.join("theirs")) && there(&theirs.info) && there(&t.0.join("elsewhere/mine")));
    }

    #[test]
    fn what_a_power_cut_left_of_a_trashing_is_counted_and_can_be_deleted() {
        let t = Dir::new("cut");
        let whole = t.put(&t.file("whole", ""));
        // A record that never got its text, one with half of it, and a file with none at all.
        for (name, record) in [("empty", Some("")), ("torn", Some("[Trash Info]\nPa")), ("bare", None)] {
            t.file(format!("Trash/files/{name}"), "kept");
            if let Some(text) = record {
                t.file(format!("Trash/info/{name}.trashinfo"), text);
            }
        }
        // None is listed, since nothing says where it was; each is counted, so that the Trash says how many more there are.
        assert_eq!(list(&t.1), std::slice::from_ref(&whole));
        let left = leftovers(&t.1, std::slice::from_ref(&whole));
        let mut names: Vec<_> = left.iter().map(|item| item.file.file_name().unwrap().to_owned()).collect();
        names.sort();
        assert_eq!((names, everything(&t.1).len()), (vec!["bare".into(), "empty".into(), "torn".into()], 4));
        // And Empty Trash deletes them.
        for item in &left {
            assert!(super::remove(item, &mut |_| true).unwrap(), "{:?}", item.file);
        }
        assert_eq!((t.held(), list(&t.1)), ((1, 1), vec![whole]));
    }

    #[test]
    fn a_shared_trash_is_reached_by_no_link_either() {
        let mut t = Dir::new("shared");
        let uid = own_uid().to_string();
        t.1.home = t.0.join(".Trash").join(&uid);
        let item = t.put(&t.file("a", "a"));
        fs::rename(t.0.join(".Trash"), t.0.join("aside")).unwrap();
        symlink("aside", t.0.join(".Trash")).unwrap();
        assert!(remove(&item).unwrap_err().to_string().contains("is left alone"));
        assert!(there(&t.0.join("aside").join(uid).join("files/a")));
    }

    #[test]
    fn a_trash_that_another_program_emptied_is_no_failure() {
        for whole in [false, true] {
            let t = Dir::new("emptied");
            let item = t.put(&t.file("a", "a"));
            fs::remove_dir_all(&t.1.home).unwrap();
            if !whole {
                fs::create_dir(&t.1.home).unwrap();
            }
            remove(&item).unwrap();
            assert_eq!(there(&t.1.home), !whole, "nothing is made anew");
        }
        // Of one whose files alone are gone the record goes too.
        let t = Dir::new("emptied");
        let item = t.put(&t.file("a", "a"));
        fs::remove_dir_all(t.1.home.join("files")).unwrap();
        remove(&item).unwrap();
        assert!(!there(&item.info));
        // The home trash itself can be a link.
        let t = Dir::new("linked-home");
        fs::create_dir(t.0.join("disk")).unwrap();
        symlink("disk", &t.1.home).unwrap();
        let item = t.put(&t.file("a", "a"));
        assert_eq!(list(&t.1), std::slice::from_ref(&item));
        remove(&item).unwrap();
        assert_eq!(t.held(), (0, 0));
    }

    #[test]
    fn a_volume_whose_trash_leads_elsewhere_has_none() {
        let Some(shm) = crate::tests::elsewhere() else { return };
        // A stick made to have the user's own documents deleted with its Trash.
        let (mut t, stick) = (Dir::new("victim"), Dir::under(shm, "stick"));
        t.1.mountinfo = format!("1 0 0:1 / / rw - ext4 /dev/x rw\n2 1 0:2 / {} rw - ext4 /dev/y rw\n", stick.0.display());
        fs::create_dir_all(t.0.join("home/Documents")).unwrap();
        let trash = stick.0.join(format!(".Trash-{}", own_uid()));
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
        let held = |path: &str| holds("/h/.local/share/Trash".as_ref())(path.as_ref());
        for yes in ["/h/.local/share/Trash/files/a", "/h/.local/share/Trash", &format!("/mnt/.Trash-{uid}/files/a/b"), &format!("/mnt/.Trash/{uid}/files")] {
            assert!(held(yes), "{yes}");
        }
        for no in ["/h/.local/share", "/h/.local/share/Trash 2/a", "/mnt/.Trash", "/mnt/.Trash/x", "/"] {
            assert!(!held(no), "{no}");
        }
    }

    #[test]
    fn a_folder_that_becomes_a_link_while_its_tree_is_deleted_is_not_gone_into() {
        // Looked through first, and then deleted: at either, another program puts a link to a folder of the user's
        // where a folder of the tree was.
        for at_the in [1, 2] {
            let t = Dir::new(&format!("delete-swapped-{at_the}"));
            for folder in ["top/sub", "elsewhere"] {
                fs::create_dir_all(t.0.join(folder)).unwrap();
            }
            t.file("top/sub/inside", "inside");
            let kept = t.file("elsewhere/kept", "kept");
            let met = std::cell::Cell::new(0);
            let deleted = super::delete(&t.0.join("top"), &mut |at: &Path| {
                if at.ends_with("top/sub") && met.replace(met.get() + 1) + 1 == at_the {
                    fs::rename(t.0.join("top/sub"), t.0.join("aside")).unwrap();
                    symlink(t.0.join("elsewhere"), t.0.join("top/sub")).unwrap();
                }
                true
            });
            assert!(deleted.is_err(), "{at_the}");
            assert_eq!((fs::read_to_string(&kept).unwrap(), t.0.join("aside/inside").exists()), ("kept".into(), true), "{at_the}");
        }
    }
}
