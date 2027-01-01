mod apps;
mod archive;
mod args;
mod clipboard;
mod cmd;
mod entry;
mod mime;
mod fm1;
mod ipc;
mod look;
mod names;
mod ops;
mod order;
mod pane;
mod place;
mod settings;
mod tabs;
mod thumbs;
mod portal;
mod properties;
mod recent;
mod request;
mod rename;
mod search;
mod svg;
mod trash;
mod ui;
mod watch;
mod volumes;
mod worker;
mod dnd;

use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustop_common::{single_instance, sway};

use args::Launch;
use ipc::Request;

/// An app only: no popup, no sway rule, so it tiles like any window.
const APP_ID: &str = "me.olenik.app.file-explorer";
const NAME: &str = "file-explorer";

/// How long one that D-Bus has started waits for the call it was started for.
const CALL: Duration = Duration::from_secs(2);

/// What a launch comes to.
enum Role {
    /// It has the lock: the window that takes what later launches ask for.
    First(File),
    /// A window of its own, which takes nothing over.
    Own,
    /// The window that is open has been given what it asks for.
    Done,
}

/// `lock` takes the lock, if it is free, and `send` gives a request to the process that has it.
fn role(launch: &Launch, lock: impl Fn() -> Option<File>, send: impl FnOnce(&Request) -> std::io::Result<()>) -> Role {
    if launch.new_window {
        return Role::Own;
    }
    if let Some(lock) = lock() {
        return Role::First(lock);
    }
    // shortcut: a window that is open does not take the bus's name again once another file manager has let go of it, so
    // this start is of no use and the call fails; have the window ask for the names again if that is met.
    if launch.service {
        return Role::Done;
    }
    let paths = launch.paths.clone();
    match send(&if launch.select { Request::Select(paths) } else { Request::Open(paths) }) {
        Ok(()) => Role::Done,
        // It is closing, or does not listen: what was asked for is shown all the same.
        Err(e) => lock().map_or_else(|| {
            eprintln!("{NAME}: the window that is open does not take it: {e}");
            Role::Own
        }, Role::First),
    }
}

/// Has sway give this program's window the focus. Not the window's own thread does it, which may stand still while the
/// window is hidden; and by its process, since windows of other processes have the same id.
fn come_forward() {
    if let Some(sway) = sway::socket_path() {
        let _ = sway::run_now(&sway, &[format!("[app_id=\"{APP_ID}\" pid={}] focus", std::process::id())], CALL);
    }
}

/// Under `cargo test` the program that is started to draw an SVG is the tests' own, which has no `main` of this file:
/// it looks at its arguments before the tests begin, as `main` does before anything else.
#[cfg(test)]
#[used]
#[unsafe(link_section = ".init_array")]
static DRAWS_FIRST: extern "C" fn() = {
    extern "C" fn first() {
        use std::os::unix::ffi::OsStringExt;
        // (Not `std::env::args_os`: this can run before the standard library has its arguments.)
        let line = std::fs::read("/proc/self/cmdline").unwrap_or_default();
        let args: Vec<_> = line.strip_suffix(&[0]).unwrap_or(&line).split(|byte| *byte == 0).skip(1).map(|arg| std::ffi::OsString::from_vec(arg.to_vec())).collect();
        if let Some((side, path)) = args::draws(&args) {
            svg::draw(&path, side)
        }
    }
    first
};

fn main() -> eframe::Result {
    // Started to draw an SVG for a window of the program, it does that and nothing of what follows.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Some((side, path)) = args::draws(&args) {
        svg::draw(&path, side)
    }
    // Without this glibc raises the size from which it gives memory back at once with everything large that is freed,
    // and a huge folder's memory stays with the window long after it.
    // SAFETY: it takes no pointer, and no other thread runs yet.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20) };
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let mut launch = args::parse(args.into_iter(), &cwd);

    let (to, asked) = channel();
    // The window that is there is closing, and shows nothing more.
    let closing = Arc::new(AtomicBool::new(false));
    // Not there before the window is, which then looks at what has come.
    let window = Arc::new(OnceLock::<eframe::egui::Context>::new());
    let mut first = None;
    let role = role(&launch, || single_instance(NAME), ipc::send);
    launch.new_window = matches!(role, Role::Own);
    let _lock = match role {
        Role::Done => return Ok(()),
        Role::Own => None,
        Role::First(lock) => Some(lock),
    };
    if _lock.is_some() {
        let take = || {
            let (to, closing) = (to.clone(), closing.clone());
            move |request| !closing.load(Ordering::Relaxed) && to.send(request).is_ok()
        };
        let wake = || {
            let window = window.clone();
            move || {
                if let Some(window) = window.get() {
                    window.request_repaint();
                }
                come_forward();
            }
        };
        if let Err(e) = ipc::listen(take(), wake()) {
            eprintln!("{NAME}: later launches can't be heard: {e}");
        }
        fm1::serve(take(), wake());
        if launch.service {
            first = asked.recv_timeout(CALL).ok();
        }
    }

    // The portal is told which program this is before anything is asked of it, and not by the window's thread, which
    // would wait for the bus.
    std::thread::spawn(portal::register);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Files")
            .with_app_id(APP_ID)
            // Its size while it floats.
            .with_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_min_inner_size(ui::MIN),
        // egui would read the clipboard on the window's thread, which then waits for whoever filled it: `App::field_clip`.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native("Files", options, Box::new(move |cc| {
        let _ = window.set(cc.egui_ctx.clone());
        Ok(Box::new(ui::App::new(cc, launch, first, asked, closing)))
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// An empty folder of a test's own, removed on drop. `tag` is the test's, with its module's name in it: no two at once have one.
    pub(crate) struct Dir(pub std::path::PathBuf);

    impl Dir {
        pub(crate) fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("file-explorer-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        /// A file in it, in folders that are made for it.
        pub(crate) fn file(&self, name: impl AsRef<std::path::Path>, text: &str) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    /// A pipe at `path`: what is no file, and never answers whoever reads it.
    pub(crate) fn fifo(path: &std::path::Path) {
        let path = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str())).unwrap();
        // SAFETY: a C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }

    /// A folder of another file system than the temp folder's, where a test's folders are; or None, having said so.
    pub(crate) fn elsewhere() -> Option<&'static std::path::Path> {
        let shm = std::path::Path::new("/dev/shm");
        let dev = |path: &std::path::Path| std::fs::metadata(path).map(|m| std::os::unix::fs::MetadataExt::dev(&m)).ok();
        if dev(shm).is_none() || dev(shm) == dev(&std::env::temp_dir()) {
            eprintln!("skipped: /dev/shm is not another file system than the temp folder");
            return None;
        }
        Some(shm)
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            // (A test may have closed it.)
            let _ = std::fs::set_permissions(&self.0, std::os::unix::fs::PermissionsExt::from_mode(0o700));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What a launch with these arguments comes to where another process has the lock, for so many tries.
    fn comes_to(args: &[&str], held_for: usize, send: impl FnOnce(&Request) -> std::io::Result<()>) -> &'static str {
        let launch = args::parse(args.iter().map(Into::into), "/home".as_ref());
        let tries = Mutex::new(0);
        let lock = || {
            *tries.lock().unwrap() += 1;
            (*tries.lock().unwrap() > held_for).then(|| File::open("/dev/null").unwrap())
        };
        match role(&launch, lock, send) {
            Role::First(_) => "first",
            Role::Own => "own",
            Role::Done => "done",
        }
    }

    #[test]
    fn a_launch_never_vanishes() {
        let never = |_: &Request| -> std::io::Result<()> { panic!("nothing is sent") };
        assert_eq!(comes_to(&[], 0, never), "first");
        assert_eq!(comes_to(&["--new-window"], 0, never), "own");
        assert_eq!(comes_to(&["--service"], 9, never), "done");
        let dir = std::env::temp_dir().join(format!("file-explorer-role-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("sock");
        // One that has the lock and does not listen.
        assert_eq!(comes_to(&["a"], 9, |request| ipc::send_to(&socket, request)), "own");
        // One that is closing, and one that is gone by then.
        let (to, asked) = channel();
        let closing = Arc::new(AtomicBool::new(true));
        let refuses = closing.clone();
        ipc::listen_at(&socket, move |request| !refuses.load(Ordering::Relaxed) && to.send(request).is_ok(), || {}).unwrap();
        assert_eq!(comes_to(&["a"], 9, |request| ipc::send_to(&socket, request)), "own");
        assert_eq!(comes_to(&["a"], 1, |request| ipc::send_to(&socket, request)), "first");
        assert!(asked.try_recv().is_err());
        closing.store(false, Ordering::Relaxed);
        assert_eq!(comes_to(&["--select", "a"], 9, |request| ipc::send_to(&socket, request)), "done");
        assert_eq!(asked.try_recv(), Ok(Request::Select(vec!["/home/a".into()])));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
