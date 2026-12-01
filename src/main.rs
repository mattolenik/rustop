// Template: replace wifi-panel (binary/app_id suffix) and Wi-Fi (window title),
// and set the initial size for the window mode you chose.
mod cmd;
mod connect;
mod iw;
mod lock;
mod model;
mod nm;
mod terse;
mod theme;
mod ui;
mod worker;

use std::path::PathBuf;

const APP_ID: &str = "me.olenik.wifi-panel";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently, so a double click
    // in the bar or a repeated keybinding can't stack windows.
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("wifi-panel.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("wifi-panel: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Wi-Fi")
            .with_app_id(APP_ID)
            .with_inner_size([380.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Wi-Fi",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
