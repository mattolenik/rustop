mod sway_focus;
mod theme;
mod ui;

use std::path::PathBuf;
use weather::lock;

const APP_ID: &str = "me.olenik.weather";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently, so a double click
    // in the bar or a repeated keybinding can't stack windows.
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("weather.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("weather: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Weather")
            .with_app_id(APP_ID)
            .with_inner_size([640.0, 1000.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Weather",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
