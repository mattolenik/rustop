//! inotify on the folders shown: one thread and one descriptor for all of them. Only asking the kernel for a watch
//! names a path, which can be on a mount that hangs: that is done apart, a thread a path.

use std::collections::HashMap;
use std::ffi::CString;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::ui::SILENT;
use crate::worker::{Apart, Req};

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
    /// The paths whose watch is being asked for, and since when.
    asking: HashMap<PathBuf, Instant>,
    /// The watches that were given since the thread last looked: a path, and its number or what is less than 0.
    given: Vec<(PathBuf, i32)>,
    /// The watcher is gone.
    gone: bool,
}

type Wanted = Arc<Mutex<Asked>>;

fn locked(wanted: &Wanted) -> MutexGuard<'_, Asked> {
    wanted.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asks the kernel to watch a folder: its number with this descriptor, or what is less than 0. On a mount that hangs
/// it never answers.
fn add_watch(fd: i32, path: &Path) -> i32 {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return -1 };
    // SAFETY: `path` is a NUL-terminated string that lives through the call.
    unsafe { libc::inotify_add_watch(fd, path.as_ptr(), CHANGES | libc::IN_ONLYDIR) }
}

// shortcut: a folder whose parent is renamed or moved is not told (inotify says so only of the folder itself), nor one
// deleted while something holds it open, nor a change in the instant between a listing and the watch being in place;
// Reload reads again, and `set` then finds the folder that is at the path now.
pub struct Watcher {
    wanted: Wanted,
    /// Wakes the thread. None if there is no thread.
    wake: Option<PipeWriter>,
    /// The descriptor that the thread reads, which it closes when it ends.
    fd: i32,
    /// Asks for each watch on a thread of its own, as the worker asks what can be on a mount that hangs, and by its
    /// rules: so many at once, and a path that gave no answer again only after a while.
    adds: Arc<Apart>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        locked(&self.wanted).gone = true;
        if let Some(mut wake) = self.wake.as_ref() {
            let _ = wake.write(&[0]);
        }
    }
}

impl Watcher {
    /// `on_change` is called on the watcher's thread with a watched folder whose entries changed,
    /// at most five times a second a folder, and once when the folder itself goes away.
    pub fn new(on_change: impl Fn(&Path) + Send + 'static) -> Watcher {
        Watcher::with(on_change, add_watch)
    }

    /// `add` stands in for the kernel where a test has a mount hang.
    fn with(on_change: impl Fn(&Path) + Send + 'static, add: fn(i32, &Path) -> i32) -> Watcher {
        let wanted = Wanted::default();
        let spawned = spawn(wanted.clone(), on_change).inspect_err(|e| eprintln!("file-explorer: not watching folders: {e}")).ok();
        let (fd, wake) = spawned.map_or((-1, None), |(fd, wake)| (fd, Some(wake)));
        let (given, waker) = (wanted.clone(), wake.as_ref().and_then(|wake| wake.try_clone().ok()));
        let adds = Apart::new(move |req, _| {
            let Req::Watch(fd, path) = req else { return };
            let wd = add(fd, &path);
            locked(&given).given.push((path, wd));
            if let Some(mut waker) = waker.as_ref() {
                let _ = waker.write(&[0]);
            }
        });
        Watcher { wanted, wake, fd, adds }
    }

    /// Watches these folders from now on, and no others. It only asks: each watch is asked for apart, since a folder on
    /// a mount that hangs would make this wait, and the thread that reports the changes of all the others too.
    pub fn set(&self, folders: Vec<PathBuf>) {
        let Some(mut wake) = self.wake.as_ref() else { return };
        let ask: Vec<PathBuf> = {
            let mut wanted = locked(&self.wanted);
            // One that is still being asked for is not asked for twice, until that is long ago.
            let mut ask: Vec<PathBuf> = folders.iter().filter(|path| wanted.asking.get(*path).is_none_or(|since| since.elapsed() >= SILENT)).cloned().collect();
            ask.sort();
            ask.dedup();
            let now = Instant::now();
            for path in &ask {
                wanted.asking.insert(path.clone(), now);
            }
            wanted.folders = Some(folders);
            wanted.count += 1;
            ask
        };
        let _ = wake.write(&[0]);
        ask.into_iter().for_each(|path| Apart::ask(&self.adds, Req::Watch(self.fd, path)));
    }

    /// Whether what was asked for last is watched by now.
    #[cfg(test)]
    pub fn in_place(&self) -> bool {
        let wanted = locked(&self.wanted);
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

fn spawn(wanted: Wanted, on_change: impl Fn(&Path) + Send + 'static) -> io::Result<(i32, PipeWriter)> {
    // SAFETY: no pointers are passed.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    let inotify = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let (woken, wake) = io::pipe()?;
    std::thread::Builder::new().name("watch".into()).spawn(move || run(inotify, woken, &wanted, &on_change))?;
    Ok((fd, wake))
}

fn run(mut inotify: std::fs::File, mut woken: PipeReader, wanted: &Wanted, on_change: &dyn Fn(&Path)) {
    const HEADER: usize = size_of::<libc::inotify_event>();
    let fd = inotify.as_raw_fd();
    let mut watches: HashMap<i32, Watch> = HashMap::new();
    // The folders that are to be watched.
    let mut want: Vec<PathBuf> = Vec::new();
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
            if matches!(woken.read(&mut buf), Ok(0) | Err(_)) {
                return;
            }
            // (Nothing here waits for the disk: the lock is held, and `in_place` is true of what is done.)
            let mut wanted = locked(wanted);
            if wanted.gone {
                return;
            }
            if let Some(folders) = wanted.folders.take() {
                want = folders;
                unwatch(fd, &mut watches, &want);
            }
            for (path, wd) in std::mem::take(&mut wanted.given) {
                wanted.asking.remove(&path);
                given(fd, &mut watches, &want, path, wd);
            }
            if !want.iter().any(|path| wanted.asking.contains_key(path)) {
                wanted.in_place = wanted.count;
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

/// Lets go of every folder that is no longer wanted.
fn unwatch(fd: i32, watches: &mut HashMap<i32, Watch>, want: &[PathBuf]) {
    watches.retain(|wd, watch| {
        watch.paths.retain(|path| want.contains(path));
        if watch.paths.is_empty() {
            // SAFETY: no pointers are passed.
            unsafe { libc::inotify_rm_watch(fd, *wd) };
        }
        !watch.paths.is_empty()
    });
}

/// The kernel's answer for a path: `wd`, the number of its watch, or what is less than 0. Each path is asked for anew
/// whenever the folders are set, one that is watched too: the folder at a path may be another by now (deleted and made
/// again), and while something holds the old one open the kernel does not say that it ended. The same folder answers
/// with the number it has. One that cannot be watched now stays as it was: watched, if its permissions were only taken
/// away, and else not at all (it is not there, or no folder).
fn given(fd: i32, watches: &mut HashMap<i32, Watch>, want: &[PathBuf], path: PathBuf, wd: i32) {
    if wd < 0 {
        return;
    }
    if !want.contains(&path) {
        // Asked for before it was no longer wanted: unless another path has the same folder, it is let go again.
        if !watches.contains_key(&wd) {
            // SAFETY: no pointers are passed.
            unsafe { libc::inotify_rm_watch(fd, wd) };
        }
        return;
    }
    // Another folder at a path that was watched: what was still to be said of the old one, and what is in the new one by
    // now, nobody would hear of.
    let mut replaced = false;
    watches.retain(|old, watch| {
        if *old == wd || !watch.paths.contains(&path) {
            return true;
        }
        replaced = true;
        watch.paths.retain(|other| *other != path);
        if watch.paths.is_empty() {
            // SAFETY: no pointers are passed.
            unsafe { libc::inotify_rm_watch(fd, *old) };
        }
        !watch.paths.is_empty()
    });
    // Two paths to one folder (a link) have one number.
    let watch = watches.entry(wd).or_insert(Watch { paths: Vec::new(), last: None, due: replaced });
    if !watch.paths.contains(&path) {
        watch.paths.push(path);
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
    fn a_folder_that_cannot_be_asked_about_holds_up_no_other() {
        // As on a mount that hangs: the kernel never answers for a path with `hangs` in it.
        fn add(fd: i32, path: &Path) -> i32 {
            while path.to_string_lossy().contains("hangs") {
                std::thread::park();
            }
            add_watch(fd, path)
        }
        let dir = std::env::temp_dir().join(format!("file-explorer-watch-apart-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("hangs")).unwrap();
        let (tx, reports) = channel();
        let watcher = Watcher::with(move |dir| drop(tx.send(dir.to_owned())), add);
        let w = Watched { dir: dir.clone(), watcher, reports };
        w.set(vec![dir.join("hangs"), dir.clone()]);
        assert!(!w.watcher.in_place(), "one of them is not watched");
        fs::write(dir.join("a"), "").unwrap();
        assert_eq!(w.next(), Some(dir.clone()), "the other one's change is heard");
        // Set again and again, as with every listing: the one that hangs is not asked about twice, and the others still are.
        w.count(300);
        (0..20).for_each(|_| w.watcher.set(vec![dir.join("hangs"), dir.clone()]));
        w.count(300);
        assert_eq!(w.watcher.adds.running(), 1);
        fs::write(dir.join("b"), "").unwrap();
        assert_eq!(w.next(), Some(dir.clone()));
        // Nor does it keep anything from being watched once it is wanted no more.
        w.set(vec![dir.clone()]);
        assert!(w.watcher.in_place());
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
