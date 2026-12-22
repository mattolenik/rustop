use brightness_panel::{lock, ui};
use std::path::PathBuf;

const APP_ID: &str = "me.olenik.brightness-panel";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently, so a double click
    // in the bar or a repeated keybinding can't stack windows.
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("brightness-panel.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("brightness-panel: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Brightness Panel")
            .with_app_id(APP_ID)
            .with_inner_size([ui::WIDTH, ui::START_HEIGHT]),
        ..Default::default()
    };
    eframe::run_native(
        "Brightness Panel",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
