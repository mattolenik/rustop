mod ui;

/// The popup's window: its sway rule, the toggle script and the bar find it by this id.
const POPUP_ID: &str = "me.olenik.__NAME__";
/// The window of a plain launch. No sway rule matches it, so it is a window like any other. The
/// word comes before the name because a rule's `app_id` matches anywhere in an id: the popup's
/// rule would take `me.olenik.__NAME__.app` too.
const APP_ID: &str = "me.olenik.app.__NAME__";

fn main() -> eframe::Result {
    // `__NAME__-toggle` (the bar, a key) passes --popup. A plain launch (the launcher, a terminal) is the app.
    let popup = std::env::args().any(|a| a == "--popup");

    // One instance, whichever way it was opened: a second launch brings the open window forward.
    let Some(_lock) = rustop_common::single_instance("__NAME__") else {
        let open = r#"[app_id="^me\.olenik\.(app\.)?__NAME__$"] focus"#;
        let _ = rustop_common::run(&["swaymsg", open], std::time::Duration::from_secs(2));
        return Ok(());
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("__TITLE__")
            .with_app_id(if popup { POPUP_ID } else { APP_ID })
            // The popup's size, which its sway rule repeats, and the app's while it floats.
            .with_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_min_inner_size(ui::MIN),
        ..Default::default()
    };
    eframe::run_native("__TITLE__", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, popup)))))
}
