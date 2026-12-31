// The window uses these from the next task on.
#[allow(dead_code)]
mod entry;
#[allow(dead_code)]
mod order;
#[allow(dead_code)]
mod pane;
#[allow(dead_code)]
mod place;
mod ui;

/// The popup's window: its sway rule, the toggle script and the bar find it by this id.
const POPUP_ID: &str = "me.olenik.file-explorer";
/// The window of a plain launch. No sway rule matches it, so it is a window like any other. The
/// word comes before the name because a rule's `app_id` matches anywhere in an id: the popup's
/// rule would take `me.olenik.file-explorer.app` too.
const APP_ID: &str = "me.olenik.app.file-explorer";

fn main() -> eframe::Result {
    // `file-explorer-toggle` (the bar, a key) passes --popup. A plain launch (the launcher, a terminal) is the app.
    let popup = std::env::args().any(|a| a == "--popup");

    // One instance, whichever way it was opened: a second launch brings the open window forward.
    let Some(_lock) = rustop_common::single_instance("file-explorer") else {
        let open = r#"[app_id="^me\.olenik\.(app\.)?file-explorer$"] focus"#;
        let _ = rustop_common::run(&["swaymsg", open], std::time::Duration::from_secs(2));
        return Ok(());
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Files")
            .with_app_id(if popup { POPUP_ID } else { APP_ID })
            // The popup's size, which its sway rule repeats, and the app's while it floats.
            .with_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_min_inner_size(ui::MIN),
        ..Default::default()
    };
    eframe::run_native("Files", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, popup)))))
}
