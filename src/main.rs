mod agenda;
mod events;
mod lock;
mod permissions;
mod quickadd;
mod sway_focus;
mod theme;
mod ui;
mod write;

use std::path::PathBuf;

const APP_ID: &str = "me.olenik.fantical";

fn main() -> eframe::Result {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("fantical.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()), // another instance is running
        Err(e) => {
            eprintln!("fantical: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Fantical")
            .with_app_id(APP_ID)
            .with_inner_size([380.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Fantical",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
