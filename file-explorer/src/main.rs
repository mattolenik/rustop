#[allow(dead_code)]
mod apps;
mod archive;
mod args;
mod clipboard;
mod cmd;
// The model has more than the window uses yet: the tasks to come use the rest.
#[allow(dead_code)]
mod entry;
mod mime;
mod fm1;
mod ipc;
mod look;
mod names;
#[allow(dead_code)]
mod ops;
#[allow(dead_code)]
mod order;
#[allow(dead_code)]
mod pane;
#[allow(dead_code)]
mod place;
mod settings;
mod tabs;
mod thumbs;
#[allow(dead_code)]
mod portal;
mod properties;
mod recent;
mod request;
#[allow(dead_code)]
mod rename;
mod search;
#[allow(dead_code)]
mod trash;
mod ui;
mod watch;
#[allow(dead_code)]
mod volumes;
mod worker;

use std::fs::File;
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

/// The lock, if this is to be the window that takes what later launches ask for; None: the one that is open has been
/// given what this launch asks for.
fn lock_or_hand_over(launch: &Launch) -> Option<File> {
    let lock = single_instance(NAME);
    // shortcut: a window that is open does not take the bus's name again once another file manager has let go of it, so
    // this start is of no use and the call fails; have the window ask for the names again if that is met.
    if lock.is_some() || launch.service {
        return lock;
    }
    let paths = launch.paths.clone();
    let error = ipc::send(&if launch.select { Request::Select(paths) } else { Request::Open(paths) }).err()?;
    // Was it just closing? Then this is the window now.
    single_instance(NAME).or_else(|| {
        eprintln!("{NAME}: the window that is open does not answer: {error}");
        None
    })
}

/// Has sway give this program's window the focus. Not the window's own thread does it, which may stand still while the
/// window is hidden; and by its process, since windows of other processes have the same id.
fn come_forward() {
    if let Some(sway) = sway::socket_path() {
        let _ = sway::run_now(&sway, &[format!("[app_id=\"{APP_ID}\" pid={}] focus", std::process::id())], CALL);
    }
}

fn main() -> eframe::Result {
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let launch = args::parse(std::env::args_os().skip(1), &cwd);

    let (to, asked) = channel();
    // Not there before the window is, which then looks at what has come.
    let window = Arc::new(OnceLock::<eframe::egui::Context>::new());
    let (mut _lock, mut first) = (None, None);
    if !launch.new_window {
        _lock = lock_or_hand_over(&launch);
        if _lock.is_none() {
            return Ok(());
        }
        let wake = || {
            let window = window.clone();
            move || {
                if let Some(window) = window.get() {
                    window.request_repaint();
                }
                come_forward();
            }
        };
        if let Err(e) = ipc::listen(to.clone(), wake()) {
            eprintln!("{NAME}: later launches can't be heard: {e}");
        }
        fm1::serve(to, wake());
        if launch.service {
            first = asked.recv_timeout(CALL).ok();
        }
    }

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
        Ok(Box::new(ui::App::new(cc, launch, first, asked)))
    }))
}
