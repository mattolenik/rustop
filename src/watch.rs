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

#[derive(Clone, Copy)]
enum Kind {
    Apps,
    Path(usize),
}

fn watch_dir(fd: i32, dir: &Path) -> Option<i32> {
    let c = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let wd = unsafe { libc::inotify_add_watch(fd, c.as_ptr(), MASK) };
    (wd >= 0).then_some(wd)
}

/// Watches `dir` and nested subdirectories (desktop ids may live in them); false if `dir` is missing.
fn watch_tree(fd: i32, dir: &Path, depth: u8, map: &mut HashMap<i32, Kind>) -> bool {
    let Some(wd) = watch_dir(fd, dir) else {
        return false;
    };
    map.insert(wd, Kind::Apps);
    if depth > 0 {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                watch_tree(fd, &e.path(), depth - 1, map);
            }
        }
    }
    true
}

/// Reads all pending inotify events, returning their watch descriptors.
fn read_wds(fd: i32) -> Vec<i32> {
    let mut buf = [0u8; 4096];
    let mut wds = Vec::new();
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            return wds;
        }
        let (mut off, n) = (0, n as usize);
        while off + 16 <= n {
            let wd = i32::from_ne_bytes(buf[off..off + 4].try_into().unwrap());
            let len = u32::from_ne_bytes(buf[off + 12..off + 16].try_into().unwrap()) as usize;
            wds.push(wd);
            off += 16 + len;
        }
    }
}

/// Watches every dir not yet watched; returns (any app dir newly watched, newly watched path-dir indexes).
fn add(
    ino: i32,
    app_dirs: &[PathBuf],
    path_dirs: &[PathBuf],
    app_ok: &mut [bool],
    path_ok: &mut [bool],
    map: &mut HashMap<i32, Kind>,
) -> (bool, Vec<usize>) {
    let mut added = (false, Vec::new());
    for i in 0..app_dirs.len() {
        if app_ok[i] {
            continue;
        }
        app_ok[i] = watch_tree(ino, &app_dirs[i], 3, map);
        added.0 |= app_ok[i];
    }
    for i in 0..path_dirs.len() {
        if path_ok[i] {
            continue;
        }
        if let Some(wd) = watch_dir(ino, &path_dirs[i]) {
            map.insert(wd, Kind::Path(i));
            path_ok[i] = true;
            added.1.push(i);
        }
    }
    added
}

/// Sends the initial scans, then keeps them fresh. Poking the returned sender
/// retries watches on directories that did not exist before.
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
        let _ = tx.send(Msg::Apps(apps::scan(&app_dirs)));
        for d in &path_dirs {
            let _ = tx.send(Msg::CommandsDir(d.clone(), commands::scan_dir(d)));
        }
        if ino < 0 || evfd < 0 {
            return;
        }
        let mut map = HashMap::new();
        let mut app_ok = vec![false; app_dirs.len()];
        let mut path_ok = vec![false; path_dirs.len()];
        add(
            ino,
            &app_dirs,
            &path_dirs,
            &mut app_ok,
            &mut path_ok,
            &mut map,
        );
        let mut pending: Option<Instant> = None;
        let (mut dirty_apps, mut dirty_paths) = (false, HashSet::new());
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
            if fds[1].revents != 0 {
                let mut n = 0u64;
                unsafe { libc::read(evfd, &mut n as *mut u64 as *mut _, 8) };
                // A dir that appeared may already hold files; scan it as if it changed.
                let (apps_new, paths_new) = add(
                    ino,
                    &app_dirs,
                    &path_dirs,
                    &mut app_ok,
                    &mut path_ok,
                    &mut map,
                );
                dirty_apps |= apps_new;
                dirty_paths.extend(paths_new);
                if dirty_apps || !dirty_paths.is_empty() {
                    pending.get_or_insert_with(|| Instant::now() + DEBOUNCE);
                }
            }
            if fds[0].revents != 0 {
                for wd in read_wds(ino) {
                    match map.get(&wd) {
                        Some(Kind::Apps) => dirty_apps = true,
                        Some(Kind::Path(i)) => {
                            dirty_paths.insert(*i);
                        }
                        None => continue,
                    }
                    pending.get_or_insert_with(|| Instant::now() + DEBOUNCE);
                }
            }
            if pending.is_some_and(|t| Instant::now() >= t) {
                pending = None;
                if std::mem::take(&mut dirty_apps)
                    && tx.send(Msg::Apps(apps::scan(&app_dirs))).is_err()
                {
                    return;
                }
                for i in std::mem::take(&mut dirty_paths) {
                    let _ = tx.send(Msg::CommandsDir(
                        path_dirs[i].clone(),
                        commands::scan_dir(&path_dirs[i]),
                    ));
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
        std::thread::sleep(Duration::from_millis(200));
        exe(&d.join("newcmd"));
        let got = drain(rx, 3, Duration::from_secs(2));
        assert!(
            matches!(&got[..], [_, _, Msg::CommandsDir(p, n)] if *p == d && n.contains(&"newcmd".to_string())),
            "{got:?}"
        );
    }

    #[test]
    fn new_desktop_file_reported() {
        let d = tmp("apps");
        let (tx, rx) = channel::channel();
        let _p = spawn(vec![d.clone()], vec![], tx);
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(
            d.join("x.desktop"),
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\n",
        )
        .unwrap();
        let got = drain(rx, 2, Duration::from_secs(2));
        assert!(
            matches!(&got[..], [_, Msg::Apps(a)] if a.iter().any(|a| a.id == "x.desktop")),
            "{got:?}"
        );
    }

    #[test]
    fn burst_is_debounced() {
        let d = tmp("burst");
        let (tx, rx) = channel::channel();
        let _p = spawn(vec![], vec![d.clone()], tx);
        std::thread::sleep(Duration::from_millis(200));
        for i in 0..50 {
            exe(&d.join(format!("c{i}")));
        }
        let got = drain(rx, 4, Duration::from_millis(1500));
        assert_eq!(got.len(), 3, "{got:?}");
    }

    #[test]
    fn missing_dir_picked_up_after_poke() {
        let d = tmp("missing").join("bin");
        let (tx, rx) = channel::channel();
        let poke = spawn(vec![], vec![d.clone()], tx);
        std::thread::sleep(Duration::from_millis(200));
        std::fs::create_dir_all(&d).unwrap();
        exe(&d.join("late"));
        poke.send(()).unwrap();
        let got = drain(rx, 3, Duration::from_secs(2));
        assert!(
            matches!(&got[..], [_, _, Msg::CommandsDir(p, n)] if *p == d && n.contains(&"late".to_string())),
            "{got:?}"
        );
    }
}
