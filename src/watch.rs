//! Background index refresh: one inotify fd over app and PATH dirs, debounced rescans.
use crate::{apps, commands, daemon::Msg};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MASK: u32 = libc::IN_CREATE
    | libc::IN_DELETE
    | libc::IN_MOVED_TO
    | libc::IN_MOVED_FROM
    | libc::IN_CLOSE_WRITE
    | libc::IN_ATTRIB;
const DEBOUNCE: Duration = Duration::from_millis(500);

/// What a watch descriptor belongs to: an app dir (by index, possibly a subdir of it) or a PATH dir.
#[derive(Clone, Copy)]
enum Kind {
    Apps(usize),
    Path(usize),
}

struct Event {
    wd: i32,
    mask: u32,
    name: String,
}

/// Reads all pending inotify events.
fn read_events(fd: i32) -> Vec<Event> {
    let mut buf = [0u8; 4096];
    let mut out = Vec::new();
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            return out;
        }
        let (mut off, n) = (0, n as usize);
        while off + 16 <= n {
            let u = |o: usize| u32::from_ne_bytes(buf[off + o..off + o + 4].try_into().unwrap());
            let len = u(12) as usize;
            let raw = &buf[off + 16..(off + 16 + len).min(n)];
            let name = raw.split(|&b| b == 0).next().unwrap_or(&[]);
            out.push(Event {
                wd: u(0) as i32,
                mask: u(4),
                name: String::from_utf8_lossy(name).into_owned(),
            });
            off += 16 + len;
        }
    }
}

struct Watcher {
    ino: i32,
    app_dirs: Vec<PathBuf>,
    path_dirs: Vec<PathBuf>,
    app_ok: Vec<bool>,
    path_ok: Vec<bool>,
    map: HashMap<i32, (Kind, PathBuf)>,
    dirty_apps: bool,
    dirty_paths: HashSet<usize>,
}

impl Watcher {
    fn watch(&mut self, dir: &Path, kind: Kind) -> bool {
        let Ok(c) = CString::new(dir.as_os_str().as_bytes()) else {
            return false;
        };
        let wd = unsafe { libc::inotify_add_watch(self.ino, c.as_ptr(), MASK) };
        if wd >= 0 {
            self.map.insert(wd, (kind, dir.to_path_buf()));
        }
        wd >= 0
    }

    /// Watches `dir` and nested subdirectories (desktop ids may live in them).
    fn watch_tree(&mut self, dir: &Path, i: usize, depth: u8) -> bool {
        if !self.watch(dir, Kind::Apps(i)) {
            return false;
        }
        if depth > 0 {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if e.path().is_dir() {
                    self.watch_tree(&e.path(), i, depth - 1);
                }
            }
        }
        true
    }

    /// Watches every dir not yet watched; newly watched dirs are marked dirty (they may hold files).
    fn add_missing(&mut self) {
        for i in 0..self.app_dirs.len() {
            if !self.app_ok[i] {
                let d = self.app_dirs[i].clone();
                self.app_ok[i] = self.watch_tree(&d, i, 3);
                self.dirty_apps |= self.app_ok[i];
            }
        }
        for i in 0..self.path_dirs.len() {
            if !self.path_ok[i] {
                let d = self.path_dirs[i].clone();
                self.path_ok[i] = self.watch(&d, Kind::Path(i));
                if self.path_ok[i] {
                    self.dirty_paths.insert(i);
                }
            }
        }
    }

    /// Returns true if the event marked anything dirty.
    fn handle(&mut self, ev: &Event) -> bool {
        if ev.mask & libc::IN_Q_OVERFLOW != 0 {
            self.dirty_apps = true;
            self.dirty_paths.extend(0..self.path_dirs.len());
            return true;
        }
        let Some((kind, path)) = self.map.get(&ev.wd).cloned() else {
            return false;
        };
        if ev.mask & libc::IN_IGNORED != 0 {
            // Watched dir was deleted; let the next poke re-add it.
            self.map.remove(&ev.wd);
            match kind {
                Kind::Apps(i) if path == self.app_dirs[i] => self.app_ok[i] = false,
                Kind::Path(i) => self.path_ok[i] = false,
                Kind::Apps(_) => {}
            }
        }
        match kind {
            Kind::Apps(i) => {
                let new_dir = ev.mask & libc::IN_ISDIR != 0
                    && ev.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0;
                if new_dir {
                    self.watch_tree(&path.join(&ev.name), i, 3);
                }
                self.dirty_apps = true;
            }
            Kind::Path(i) => {
                self.dirty_paths.insert(i);
            }
        }
        true
    }

    /// Sends rescans for dirty dirs; false once the receiver is gone.
    fn flush(&mut self, tx: &Sender<Msg>) -> bool {
        if std::mem::take(&mut self.dirty_apps)
            && tx.send(Msg::Apps(apps::scan(&self.app_dirs))).is_err()
        {
            return false;
        }
        for i in std::mem::take(&mut self.dirty_paths) {
            let d = &self.path_dirs[i];
            let _ = tx.send(Msg::CommandsDir(d.clone(), commands::scan_dir(d)));
        }
        true
    }
}

/// Sends the initial scans, then keeps them fresh. Poking the returned sender
/// retries watches on directories that did not exist (or were recreated).
pub fn spawn(app_dirs: Vec<PathBuf>, path_dirs: Vec<PathBuf>, tx: Sender<Msg>) -> mpsc::Sender<()> {
    let (poke_tx, poke_rx) = mpsc::channel::<()>();
    let ino = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    let evfd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if ino < 0 || evfd < 0 {
        eprintln!("woodhouse: inotify/eventfd unavailable; index will not refresh");
    }
    // Forward pokes to the eventfd so the poll below wakes immediately.
    std::thread::spawn(move || {
        while poke_rx.recv().is_ok() {
            unsafe { libc::write(evfd, &1u64 as *const u64 as *const _, 8) };
        }
    });
    std::thread::spawn(move || {
        let mut w = Watcher {
            ino,
            app_ok: vec![false; app_dirs.len()],
            path_ok: vec![false; path_dirs.len()],
            app_dirs,
            path_dirs,
            map: HashMap::new(),
            dirty_apps: false,
            dirty_paths: HashSet::new(),
        };
        if ino >= 0 && evfd >= 0 {
            w.add_missing(); // watch first, then scan: nothing can slip between
        }
        w.dirty_apps = true;
        w.dirty_paths.extend(0..w.path_dirs.len());
        if !w.flush(&tx) || ino < 0 || evfd < 0 {
            return;
        }
        let mut pending: Option<Instant> = None;
        loop {
            let timeout = pending.map_or(-1, |t| {
                t.saturating_duration_since(Instant::now()).as_millis() as i32
            });
            let mut fds = [
                libc::pollfd {
                    fd: ino,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: evfd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
            let mut dirty = false;
            if fds[1].revents != 0 {
                let mut n = 0u64;
                unsafe { libc::read(evfd, &mut n as *mut u64 as *mut _, 8) };
                w.add_missing();
                dirty = w.dirty_apps || !w.dirty_paths.is_empty();
            }
            if fds[0].revents != 0 {
                for ev in read_events(ino) {
                    dirty |= w.handle(&ev);
                }
            }
            if dirty {
                pending.get_or_insert_with(|| Instant::now() + DEBOUNCE);
            }
            if pending.is_some_and(|t| Instant::now() >= t) {
                pending = None;
                if !w.flush(&tx) {
                    return;
                }
            }
        }
    });
    poke_tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::drain;
    use smithay_client_toolkit::reexports::calloop::channel;
    use std::os::unix::fs::PermissionsExt;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("woodhouse-watch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn exe(p: &Path) {
        std::fs::write(p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn new_executable_reported() {
        let d = tmp("exe");
        let (tx, rx) = channel::channel();
        let _p = spawn(vec![], vec![d.clone()], tx);
        exe(&d.join("newcmd"));
        let got = drain(rx, usize::MAX, Duration::from_secs(2));
        assert!(
            matches!(got.last(), Some(Msg::CommandsDir(p, n)) if *p == d && n.contains(&"newcmd".to_string())),
            "{got:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn new_desktop_file_reported() {
        let d = tmp("apps");
        let (tx, rx) = channel::channel();
        let _p = spawn(vec![d.clone()], vec![], tx);
        std::fs::write(
            d.join("x.desktop"),
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\n",
        )
        .unwrap();
        let got = drain(rx, usize::MAX, Duration::from_secs(2));
        assert!(
            matches!(got.last(), Some(Msg::Apps(a)) if a.iter().any(|a| a.id == "x.desktop")),
            "{got:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn burst_is_debounced() {
        let d = tmp("burst");
        let (tx, rx) = channel::channel();
        let _p = spawn(vec![], vec![d.clone()], tx);
        for i in 0..50 {
            exe(&d.join(format!("c{i}")));
        }
        let got = drain(rx, usize::MAX, Duration::from_secs(2));
        let n = got
            .iter()
            .filter(|m| matches!(m, Msg::CommandsDir(..)))
            .count();
        assert!(n <= 2, "{got:?}");
        assert!(
            matches!(got.last(), Some(Msg::CommandsDir(_, n)) if n.len() == 50),
            "{got:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_dir_picked_up_after_poke() {
        let d = tmp("missing").join("bin");
        let (tx, rx) = channel::channel();
        let poke = spawn(vec![], vec![d.clone()], tx);
        std::fs::create_dir_all(&d).unwrap();
        exe(&d.join("late"));
        poke.send(()).unwrap();
        let got = drain(rx, usize::MAX, Duration::from_secs(2));
        assert!(
            matches!(got.last(), Some(Msg::CommandsDir(p, n)) if *p == d && n.contains(&"late".to_string())),
            "{got:?}"
        );
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn new_subdir_desktop_file_reported() {
        let d = tmp("subdir");
        let (tx, rx) = channel::channel();
        let _p = spawn(vec![d.clone()], vec![], tx);
        std::fs::create_dir(d.join("sub")).unwrap();
        // Wait out the debounce so the file below is only seen through the new subdir's watch.
        std::thread::sleep(DEBOUNCE + Duration::from_millis(300));
        std::fs::write(
            d.join("sub/y.desktop"),
            "[Desktop Entry]\nType=Application\nName=Y\nExec=y\n",
        )
        .unwrap();
        let got = drain(rx, usize::MAX, Duration::from_secs(2));
        assert!(
            matches!(got.last(), Some(Msg::Apps(a)) if a.iter().any(|a| a.id == "sub-y.desktop")),
            "{got:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn recreated_dir_picked_up_after_poke() {
        let d = tmp("recreate");
        let (tx, rx) = channel::channel();
        let poke = spawn(vec![], vec![d.clone()], tx);
        std::fs::remove_dir_all(&d).unwrap();
        // Let the watcher see IN_IGNORED before the dir comes back.
        std::thread::sleep(DEBOUNCE + Duration::from_millis(300));
        std::fs::create_dir_all(&d).unwrap();
        exe(&d.join("again"));
        poke.send(()).unwrap();
        let got = drain(rx, usize::MAX, Duration::from_secs(2));
        assert!(
            matches!(got.last(), Some(Msg::CommandsDir(p, n)) if *p == d && n.contains(&"again".to_string())),
            "{got:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
