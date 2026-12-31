//! inotify on the folders shown: one thread and one descriptor for all of them.

use std::collections::HashMap;
use std::ffi::CString;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A folder is reported at most this often.
const EVERY: Duration = Duration::from_millis(200);
/// The folder itself was deleted, moved or unmounted.
const GONE: u32 = libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_UNMOUNT;
/// What changes a listing. Not IN_MODIFY: a file being written would have its folder listed five
/// times a second; its size is read again when it is closed.
const CHANGES: u32 = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_ATTRIB | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;

#[derive(Default)]
struct Asked {
    /// The folders to watch from now on, until the thread has taken them.
    folders: Option<Vec<PathBuf>>,
    /// How often that was asked, and the last of them that is in place.
    count: u64,
    in_place: u64,
}

type Wanted = Arc<Mutex<Asked>>;

// shortcut: a folder whose parent is renamed or moved is not told (inotify says so only of the folder itself), nor one
// deleted while something holds it open, nor a change in the instant between a listing and the watch being in place;
// Reload reads again, and `set` then finds the folder that is at the path now.
pub struct Watcher {
    wanted: Wanted,
    /// Wakes the thread, and ends it when it is dropped. None if there is no thread.
    wake: Option<PipeWriter>,
}

impl Watcher {
    /// `on_change` is called on the watcher's thread with a watched folder whose entries changed,
    /// at most five times a second a folder, and once when the folder itself goes away.
    pub fn new(on_change: impl Fn(&Path) + Send + 'static) -> Watcher {
        let wanted = Wanted::default();
        let wake = spawn(wanted.clone(), on_change).inspect_err(|e| eprintln!("file-explorer: not watching folders: {e}")).ok();
        Watcher { wanted, wake }
    }

    /// Watches these folders from now on, and no others. It only asks: the thread does it, since
    /// a folder on a mount that hangs would make this wait.
    pub fn set(&self, folders: Vec<PathBuf>) {
        let Some(mut wake) = self.wake.as_ref() else { return };
        {
            let mut wanted = self.wanted.lock().unwrap_or_else(|e| e.into_inner());
            wanted.folders = Some(folders);
            wanted.count += 1;
        }
        let _ = wake.write(&[0]);
    }

    /// Whether what was asked for last is watched by now.
    #[cfg(test)]
    pub fn in_place(&self) -> bool {
        let wanted = self.wanted.lock().unwrap();
        self.wake.is_none() || wanted.in_place == wanted.count
    }
}

/// One watched folder.
struct Watch {
    /// Every path it is watched by: a link to it is the same folder to inotify.
    paths: Vec<PathBuf>,
    /// When it was last reported.
    last: Option<Instant>,
    /// It has changed since.
    due: bool,
}

fn spawn(wanted: Wanted, on_change: impl Fn(&Path) + Send + 'static) -> io::Result<PipeWriter> {
    // SAFETY: no pointers are passed.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    let inotify = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let (woken, wake) = io::pipe()?;
    std::thread::Builder::new().name("watch".into()).spawn(move || run(inotify, woken, &wanted, &on_change))?;
    Ok(wake)
}

fn run(mut inotify: std::fs::File, mut woken: PipeReader, wanted: &Wanted, on_change: &dyn Fn(&Path)) {
    const HEADER: usize = size_of::<libc::inotify_event>();
    let fd = inotify.as_raw_fd();
    let mut watches: HashMap<i32, Watch> = HashMap::new();
    let mut buf = [0u8; 4096];
    loop {
        // Until something happens, or a folder that changed too soon after its last report may be reported.
        let now = Instant::now();
        let wait = watches.values().filter(|w| w.due).filter_map(|w| Some((w.last? + EVERY).saturating_duration_since(now))).min();
        let mut fds = [fd, woken.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: `fds` is two entries long, and lives through the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, wait.map_or(-1, |d| d.as_millis() as i32 + 1)) };
        if ready < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return;
        }
        if ready > 0 && fds[1].revents != 0 {
            match woken.read(&mut buf) {
                Ok(0) | Err(_) => return, // the watcher is gone
                Ok(_) => {}
            }
            let (folders, count) = {
                let mut wanted = wanted.lock().unwrap_or_else(|e| e.into_inner());
                (wanted.folders.take(), wanted.count)
            };
            if let Some(folders) = folders {
                watch(fd, &mut watches, folders); // without the lock: a mount that hangs would hold up `set`
                wanted.lock().unwrap_or_else(|e| e.into_inner()).in_place = count;
            }
        }
        if ready > 0 && fds[0].revents != 0 {
            let len = match inotify.read(&mut buf) {
                Ok(len) => len,
                Err(e) => return eprintln!("file-explorer: no longer watching folders: {e}"),
            };
            let mut at = 0;
            while at + HEADER <= len {
                // SAFETY: the kernel wrote a whole event at `at`; the read is unaligned-safe.
                let event: libc::inotify_event = unsafe { std::ptr::read_unaligned(buf[at..].as_ptr().cast()) };
                at += HEADER + event.len as usize;
                if event.mask & libc::IN_Q_OVERFLOW != 0 {
                    watches.values_mut().for_each(|w| w.due = true);
                } else if event.mask & GONE != 0 {
                    // Events left over from a watch that was removed find nothing here.
                    if let Some(gone) = watches.remove(&event.wd) {
                        // A moved folder keeps its watch until removed; a deleted one has none.
                        // SAFETY: no pointers are passed.
                        unsafe { libc::inotify_rm_watch(fd, event.wd) };
                        gone.paths.iter().for_each(|path| on_change(path));
                    }
                } else if let Some(w) = watches.get_mut(&event.wd) {
                    w.due = true;
                }
            }
        }
        let now = Instant::now();
        for w in watches.values_mut().filter(|w| w.due && w.last.is_none_or(|last| now.duration_since(last) >= EVERY)) {
            (w.last, w.due) = (Some(now), false);
            w.paths.iter().for_each(|path| on_change(path));
        }
    }
}

/// Makes `folders` the ones watched. Each is asked for anew, one that is watched too: the folder
/// at a path may be another by now (deleted and made again), and while something holds the old one
/// open the kernel does not say that it ended. The same folder answers with the descriptor it has.
/// One that cannot be watched now stays as it was: watched, if its permissions were only taken
/// away, and else not at all (it is not there, or no folder).
fn watch(fd: i32, watches: &mut HashMap<i32, Watch>, folders: Vec<PathBuf>) {
    let mut wanted: HashMap<i32, Vec<PathBuf>> = HashMap::new();
    for path in folders {
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else { continue };
        // SAFETY: `c_path` is a NUL-terminated string that lives through the call.
        let new = unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), CHANGES | libc::IN_ONLYDIR) };
        let old = || watches.iter().find(|(_, w)| w.paths.contains(&path)).map(|(wd, _)| *wd);
        let Some(wd) = Some(new).filter(|wd| *wd >= 0).or_else(old) else { continue };
        // Two paths to one folder (a link) have one descriptor.
        let paths = wanted.entry(wd).or_default();
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    // Another folder at a path that was watched: what was still to be said of the old one, and what is in the new one by
    // now, nobody would hear of.
    let replaced = |wd: i32, paths: &[PathBuf]| watches.iter().any(|(old, w)| *old != wd && w.paths.iter().any(|path| paths.contains(path)));
    let due: Vec<i32> = wanted.iter().filter(|(wd, paths)| !watches.contains_key(wd) && replaced(**wd, paths)).map(|(wd, _)| *wd).collect();
    watches.retain(|wd, _| {
        let keep = wanted.contains_key(wd);
        if !keep {
            // SAFETY: no pointers are passed.
            unsafe { libc::inotify_rm_watch(fd, *wd) };
        }
        keep
    });
    for (wd, paths) in wanted {
        watches.entry(wd).or_insert(Watch { paths: Vec::new(), last: None, due: due.contains(&wd) }).paths = paths;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    /// A watcher of a new, empty folder that is removed on drop, and what it reports.
    struct Watched {
        dir: PathBuf,
        watcher: Watcher,
        reports: Receiver<PathBuf>,
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl Watched {
        fn new(tag: &str) -> Watched {
            let dir = std::env::temp_dir().join(format!("file-explorer-watch-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let (tx, reports) = channel();
            let watcher = Watcher::new(move |dir| drop(tx.send(dir.to_owned())));
            let watched = Watched { dir, watcher, reports };
            watched.set(vec![watched.dir.clone()]);
            watched
        }

        /// `set` only asks: the thread has it in place a moment later.
        fn set(&self, folders: Vec<PathBuf>) {
            self.watcher.set(folders);
            std::thread::sleep(Duration::from_millis(200));
        }

        /// The folder of the next report, if one comes within a second.
        fn next(&self) -> Option<PathBuf> {
            self.reports.recv_timeout(Duration::from_secs(1)).ok()
        }

        /// How many reports come within `ms`.
        fn count(&self, ms: u64) -> usize {
            std::thread::sleep(Duration::from_millis(ms));
            self.reports.try_iter().count()
        }
    }

    #[test]
    fn a_change_is_reported() {
        let w = Watched::new("change");
        let (a, b) = (w.dir.join("a"), w.dir.join("b\n%"));
        fs::write(&a, "").unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()), "a file made");
        w.count(300);
        fs::rename(&a, &b).unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()), "a file renamed");
        w.count(300);
        fs::remove_file(&b).unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()), "a file deleted");
    }

    #[test]
    fn no_longer_watched() {
        let w = Watched::new("unwatched");
        fs::write(w.dir.join("a"), "").unwrap();
        assert!(w.next().is_some());
        w.count(300);
        w.set(Vec::new());
        fs::write(w.dir.join("b"), "").unwrap();
        assert_eq!(w.next(), None);
        // And watched again.
        w.set(vec![w.dir.clone()]);
        fs::write(w.dir.join("c"), "").unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()));
    }

    #[test]
    fn two_paths_to_one_folder_are_both_reported() {
        let w = Watched::new("linked");
        let link = w.dir.with_extension("link");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&w.dir, &link).unwrap();
        w.set(vec![w.dir.clone(), link.clone()]);
        fs::write(w.dir.join("a"), "").unwrap();
        let mut reported = [w.next(), w.next()];
        reported.sort();
        assert_eq!(reported, [Some(w.dir.clone()), Some(link.clone())]);
        // One of them is no longer wanted: the other still is.
        w.count(300);
        w.set(vec![link.clone()]);
        fs::write(w.dir.join("b"), "").unwrap();
        assert_eq!(w.next(), Some(link.clone()));
        // Making the file and closing it can be two reports.
        std::thread::sleep(Duration::from_millis(300));
        assert!(w.reports.try_iter().all(|path| path == link));
        fs::remove_file(&link).unwrap();
    }

    #[test]
    fn a_folder_made_again_while_the_old_one_is_held_open() {
        let w = Watched::new("held");
        // As a shell whose working folder it is: the kernel says nothing of its end until that lets go.
        let held = fs::File::open(&w.dir).unwrap();
        fs::remove_dir(&w.dir).unwrap();
        fs::create_dir(&w.dir).unwrap();
        w.count(300);
        w.set(vec![w.dir.clone()]); // as the window does whenever it reads the folder
        assert_eq!(w.next(), Some(w.dir.clone()), "another folder than the one last read");
        assert_eq!(w.count(300), 0);
        fs::write(w.dir.join("a"), "").unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()), "the new folder is the one watched");
        w.count(300);
        drop(held);
        assert_eq!(w.count(500), 0, "the old one's end is not this folder's");
        fs::write(w.dir.join("b"), "").unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()));
    }

    #[test]
    fn a_burst_is_one_report() {
        let w = Watched::new("burst");
        for i in 0..100 {
            fs::write(w.dir.join(i.to_string()), "").unwrap();
        }
        // One at once and one for the rest; a third if the loop took over a fifth of a second.
        let reports = w.count(700);
        assert!((1..=3).contains(&reports), "{reports} reports");
    }

    #[test]
    fn the_folder_itself_going_away_is_reported() {
        let w = Watched::new("gone");
        fs::remove_dir(&w.dir).unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()));
        assert_eq!(w.count(500), 0, "once");

        // Moved away is gone too, and what happens in it there is no longer this folder's.
        let w = Watched::new("moved");
        let away = w.dir.with_extension("away");
        fs::rename(&w.dir, &away).unwrap();
        assert_eq!(w.next(), Some(w.dir.clone()));
        fs::write(away.join("a"), "").unwrap();
        assert_eq!(w.count(500), 0, "once");
        fs::remove_dir_all(&away).unwrap();
    }
}
