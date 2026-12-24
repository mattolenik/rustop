use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Where the saved choice lives.
pub fn state_file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
        })
        .join("rustop/theme")
}

/// The first line of `path`, trimmed; `None` if missing or empty.
pub fn read_id(path: &Path) -> Option<String> {
    // Reading a FIFO would block the app.
    if !path.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let id = text.lines().next()?.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

/// Replaces `path` atomically, creating its folder if needed.
pub fn write_id(path: &Path, id: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let done = std::fs::write(&temp, format!("{id}\n")).and_then(|()| std::fs::rename(&temp, path));
    if done.is_err() {
        _ = std::fs::remove_file(&temp);
    }
    done
}

/// Calls `on_change` from a new thread whenever `path` is written, renamed into place,
/// moved away or deleted.
/// The watch is in place when this returns.
pub fn watch_path(path: PathBuf, on_change: impl Fn() + Send + 'static) {
    if let Err(why) = spawn(&path, on_change) {
        eprintln!("rustop-common: not watching {}: {why}", path.display());
    }
}

fn spawn(path: &Path, on_change: impl Fn() + Send + 'static) -> io::Result<()> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let (parent, name) = (parent.to_owned(), name.to_owned());
    // SAFETY: no pointers are passed.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    let mut inotify = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let mut wd = add_watch(fd, &parent)?;
    std::thread::Builder::new()
        .name("rustop-common".into())
        .spawn(move || {
            const HEADER: usize = size_of::<libc::inotify_event>();
            const GONE: u32 = libc::IN_IGNORED | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
            let mut buf = [0u8; 4096];
            loop {
                let len = match inotify.read(&mut buf) {
                    Ok(0) => return,
                    Ok(len) => len,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                };
                let (mut hit, mut lost, mut at) = (false, false, 0);
                while at + HEADER <= len {
                    // SAFETY: the kernel wrote a whole event at `at`; the read is unaligned-safe.
                    let event: libc::inotify_event =
                        unsafe { std::ptr::read_unaligned(buf[at..].as_ptr().cast()) };
                    let end = at + HEADER + event.len as usize;
                    let named = buf[at + HEADER..end].split(|&b| b == 0).next();
                    at = end;
                    if event.mask & libc::IN_Q_OVERFLOW != 0 {
                        hit = true;
                    } else if event.wd == wd {
                        // Events left over from a removed watch carry its old `wd`.
                        lost |= event.mask & GONE != 0;
                        hit |= named == Some(name.as_bytes());
                    }
                }
                if lost {
                    // A moved folder keeps its watch until removed; a deleted one has none.
                    // SAFETY: no pointers are passed.
                    unsafe { libc::inotify_rm_watch(inotify.as_raw_fd(), wd) };
                    wd = match add_watch(inotify.as_raw_fd(), &parent) {
                        Ok(wd) => wd,
                        Err(why) => {
                            eprintln!("rustop-common: stopped watching {}: {why}", parent.display());
                            return;
                        }
                    };
                }
                // After a re-add too: a write may have landed while nothing was watching.
                if hit || lost {
                    on_change();
                }
            }
        })?;
    Ok(())
}

/// Creates `folder` if needed and watches it.
fn add_watch(fd: i32, folder: &Path) -> io::Result<i32> {
    std::fs::create_dir_all(folder)?;
    let folder = std::ffi::CString::new(folder.as_os_str().as_bytes())?;
    let mask = libc::IN_CLOSE_WRITE
        | libc::IN_MOVED_TO
        | libc::IN_MOVED_FROM
        | libc::IN_DELETE
        | libc::IN_DELETE_SELF
        | libc::IN_MOVE_SELF;
    // SAFETY: `folder` is a NUL-terminated string that outlives the call.
    let wd = unsafe { libc::inotify_add_watch(fd, folder.as_ptr(), mask) };
    if wd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(wd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rustop-common-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait_for(cond: impl Fn() -> bool) {
        let start = Instant::now();
        while !cond() {
            assert!(start.elapsed() < Duration::from_secs(2), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn counting(path: &Path) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        watch_path(path.to_owned(), move || {
            _ = c.fetch_add(1, Ordering::SeqCst)
        });
        count
    }

    /// Watches `path`, keeping what the latest callback read from it.
    fn reading(path: &Path) -> Arc<Mutex<Option<String>>> {
        let seen = Arc::new(Mutex::new(None));
        let (s, p) = (seen.clone(), path.to_owned());
        watch_path(path.to_owned(), move || *s.lock().unwrap() = read_id(&p));
        seen
    }

    #[test]
    fn missing_and_empty_read_as_none() {
        let path = temp("empty").join("theme");
        assert_eq!(read_id(&path), None);
        for text in ["", "\n"] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(read_id(&path), None, "{text:?}");
        }
    }

    #[test]
    fn reads_first_line_trimmed() {
        let path = temp("trim").join("theme");
        for (text, id) in [
            ("solarized-dark\r\nignored\n", "solarized-dark"),
            ("  twilight  \n", "twilight"),
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(read_id(&path).as_deref(), Some(id));
        }
    }

    #[test]
    fn write_then_read() {
        let folder = temp("write").join("a/b");
        let path = folder.join("theme");
        write_id(&path, "twilight").unwrap();
        assert_eq!(read_id(&path).as_deref(), Some("twilight"));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn watcher_sees_rename_and_overwrite() {
        let path = temp("watch").join("theme");
        let count = counting(&path);
        write_id(&path, "tomorrow").unwrap();
        wait_for(|| count.load(Ordering::SeqCst) == 1);
        std::fs::write(&path, "twilight\n").unwrap();
        wait_for(|| count.load(Ordering::SeqCst) == 2);
    }

    #[test]
    fn other_files_in_the_folder_are_ignored() {
        let dir = temp("others");
        let count = counting(&dir.join("theme"));
        for name in ["4913", "theme~", "theme.swp"] {
            std::fs::write(dir.join(name), "x").unwrap();
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn watcher_sees_the_file_deleted() {
        let path = temp("delete").join("theme");
        write_id(&path, "twilight").unwrap();
        let count = counting(&path);
        std::fs::remove_file(&path).unwrap();
        wait_for(|| count.load(Ordering::SeqCst) == 1);
    }

    #[test]
    fn watcher_sees_the_file_moved_away() {
        let path = temp("move-away").join("theme");
        write_id(&path, "twilight").unwrap();
        let count = counting(&path);
        std::fs::rename(&path, path.with_file_name("old")).unwrap();
        wait_for(|| count.load(Ordering::SeqCst) == 1);
    }

    #[test]
    fn rapid_writes_end_on_the_last_id() {
        let path = temp("rapid").join("theme");
        let seen = reading(&path);
        for i in 0..50 {
            write_id(&path, ["tomorrow", "twilight"][i % 2]).unwrap();
        }
        wait_for(|| seen.lock().unwrap().as_deref() == Some("twilight"));
    }

    #[test]
    fn survives_folder_removal() {
        let folder = temp("removal").join("rustop");
        let path = folder.join("theme");
        let seen = reading(&path);
        std::fs::remove_dir_all(&folder).unwrap();
        // The second write only shows up if the watch was re-added.
        for id in ["twilight", "tomorrow"] {
            write_id(&path, id).unwrap();
            wait_for(|| seen.lock().unwrap().as_deref() == Some(id));
        }
    }

    #[test]
    fn moved_folder_is_replaced() {
        let dir = temp("moved");
        let path = dir.join("rustop/theme");
        let seen = reading(&path);
        std::fs::rename(dir.join("rustop"), dir.join("old")).unwrap();
        wait_for(|| dir.join("rustop").is_dir());
        write_id(&path, "twilight").unwrap();
        wait_for(|| seen.lock().unwrap().as_deref() == Some("twilight"));
    }
}
