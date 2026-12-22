mod lock;
mod model;
mod sway_focus;
mod ui;

use std::path::PathBuf;

const APP_ID: &str = "me.olenik.theme-panel";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently.
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("theme-panel.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("theme-panel: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Theme")
            .with_app_id(APP_ID)
            .with_inner_size([ui::WIDTH, ui::HEIGHT]),
        ..Default::default()
    };
    eframe::run_native(
        "Theme",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
