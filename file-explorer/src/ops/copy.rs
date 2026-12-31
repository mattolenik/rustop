//! Copying one file or one link, and counting what a job has before it. Nothing here asks anything.

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{names, trash};

/// Between two of these Pause and Cancel take effect.
const PIECE: u64 = 8 << 20;

/// A name beside `to` for what is not whole yet: `.<name>.<random>.part`, the name cut so that it fits.
pub fn part(to: &Path) -> PathBuf {
    // The standard library's one source of random numbers.
    let random = RandomState::new().build_hasher().finish() as u32;
    let mut name = OsString::from(".");
    name.push(names::insert(to.file_name().unwrap_or_default(), &format!(".{random:08x}.part"), true, names::MAX - 1));
    to.with_file_name(name)
}

/// Gives what is whole its name: over what is there only if `over`, else `ErrorKind::AlreadyExists`.
fn finish(part: &Path, to: &Path, over: bool) -> io::Result<()> {
    let named = if over { fs::rename(part, to) } else { trash::rename_new(part, to) };
    named.inspect_err(|_| drop(fs::remove_file(part)))
}

/// Why something that is no file, folder or link is not copied.
pub fn special(kind: fs::FileType) -> io::Error {
    let what = if kind.is_fifo() {
        "a pipe"
    } else if kind.is_socket() {
        "a socket"
    } else {
        "a device"
    };
    io::Error::new(io::ErrorKind::Unsupported, format!("{what} is not copied"))
}

/// The mode a copy gets from its original's, which is `owner`'s. The copy is `user`'s: a program that runs as its
/// owner or its group (setuid, setgid) would run as the user for everybody, so those two are kept only on the user's own.
pub fn mode(mode: u32, owner: u32, user: u32) -> u32 {
    mode & if owner == user { 0o7777 } else { 0o1777 }
}

/// Gives `file` the mode and times of `meta`, where its file system takes them: a copy on FAT is a copy too.
pub fn keep(file: &fs::File, meta: &fs::Metadata) {
    let _ = file.set_permissions(fs::Permissions::from_mode(mode(meta.mode(), meta.uid(), trash::own_uid())));
    if let (Ok(accessed), Ok(modified)) = (meta.accessed(), meta.modified()) {
        let _ = file.set_times(fs::FileTimes::new().set_accessed(accessed).set_modified(modified));
    }
}

/// Copies a file to `to` by way of a temporary name beside it, with its mode and times. `piece` is told the
/// bytes of each piece as it is done, and answers false to stop: nothing is left then, as after any failure.
/// `sync` has the copy on the disk before it has its name: for a move, which then removes the original.
// shortcut: holes are filled where the file system cannot share blocks, and extended attributes are not copied; seek for the data (`SEEK_DATA`) and list the attributes when files need them.
pub fn file(from: &Path, to: &Path, over: bool, sync: bool, piece: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    // Not by a link put there meanwhile, and not waiting for a pipe's other end.
    let source = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(from)?;
    let meta = source.metadata()?;
    if !meta.is_file() {
        return Err(special(meta.file_type()));
    }
    let (part, copy) = loop {
        let part = part(to);
        match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            copy => break (part, copy?),
        }
    };
    let whole = fill(&source, &copy, meta.len(), piece).and_then(|()| {
        keep(&copy, &meta);
        if sync {
            copy.sync_all()?;
        }
        // A network file system may say only now that the disk is full: dropping the file would not hear it.
        // SAFETY: the file is given up to this call, which is the one that closes it.
        if unsafe { libc::close(copy.into_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    });
    if let Err(e) = whole {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    finish(&part, to, over)
}

fn fill(source: &fs::File, copy: &fs::File, len: u64, piece: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let stopped = || Err(io::ErrorKind::Interrupted.into());
    // btrfs and XFS share the blocks: the whole file at once.
    // SAFETY: two open files, and a request that takes the second's number.
    if unsafe { libc::ioctl(copy.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } == 0 {
        return if piece(len) { Ok(()) } else { stopped() };
    }
    loop {
        // In the kernel where it can (`copy_file_range`), else read and written: `io::copy` tries them in that order.
        let bytes = io::copy(&mut source.take(PIECE), &mut &*copy)?;
        if bytes == 0 {
            return Ok(());
        }
        if !piece(bytes) {
            return stopped();
        }
    }
}

/// A link at `to` that leads to `target`: over what is there only if `over`, else `ErrorKind::AlreadyExists`.
pub fn link(target: &Path, to: &Path, over: bool) -> io::Result<()> {
    if !over {
        return symlink(target, to);
    }
    let part = part(to);
    symlink(target, &part)?;
    finish(&part, to, true)
}

/// The names in a folder, in order, so that a job asks the same questions every time.
pub fn names_in(dir: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(dir)?.map(|entry| Ok(entry?.file_name())).collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

/// Where a path really is: the links in what there is of its folder followed, its own name as it is.
pub fn real(path: &Path) -> PathBuf {
    // `..` stays for the system to follow: after a link it is not what its text says.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return path };
    let real = folder.ancestors().find_map(|above| Some(fs::canonicalize(above).ok()?.join(folder.strip_prefix(above).ok()?)));
    real.unwrap_or_else(|| folder.into()).join(name)
}

/// How many things, folders too, and how many bytes of files there are: all of a source that is `whole`, else
/// the one thing. As a job goes: no link followed, nothing mounted gone into. None when stopped.
pub fn count(sources: &[(PathBuf, bool)], stop: &AtomicBool) -> Option<(u64, u64)> {
    let (mut things, mut bytes) = (0, 0u64);
    // With each, the mount of the folder it is in: none for what the user named.
    let mut todo: Vec<(PathBuf, Option<u64>, bool)> = sources.iter().map(|(path, whole)| (path.clone(), None, *whole)).collect();
    while let Some((path, above, whole)) = todo.pop() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        things += 1;
        let Ok(meta) = path.symlink_metadata() else { continue };
        if meta.is_file() && whole {
            bytes = bytes.saturating_add(meta.len());
        } else if meta.is_dir() && whole && let Ok(mount) = trash::mount_at(&path) && above.is_none_or(|above| above == mount) {
            todo.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|entry| (entry.path(), Some(mount), true)));
        }
    }
    Some((things, bytes))
}
