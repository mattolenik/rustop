#[allow(dead_code)]
mod apps;
#[allow(dead_code)]
mod archive;
mod args;
mod clipboard;
mod cmd;
// The model has more than the window uses yet: the tasks to come use the rest.
#[allow(dead_code)]
mod entry;
mod mime;
#[allow(dead_code)]
mod fm1;
#[allow(dead_code)]
mod ipc;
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
#[allow(dead_code)]
mod recent;
#[allow(dead_code)]
mod rename;
#[allow(dead_code)]
mod search;
#[allow(dead_code)]
mod trash;
mod ui;
mod watch;
#[allow(dead_code)]
mod volumes;
mod worker;

/// An app only: no popup, no sway rule, so it tiles like any window.
const APP_ID: &str = "me.olenik.app.file-explorer";

fn main() -> eframe::Result {
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let launch = args::parse(std::env::args_os().skip(1), &cwd);

    // shortcut: one window, and a second launch only brings it forward; Task 19 hands its paths over and makes `--new-window`.
    let Some(_lock) = rustop_common::single_instance("file-explorer") else {
        let open = r#"[app_id="^me\.olenik\.app\.file-explorer$"] focus"#;
        let _ = rustop_common::run(&["swaymsg", open], std::time::Duration::from_secs(2));
        return Ok(());
    };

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
    eframe::run_native("Files", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, launch)))))
}
