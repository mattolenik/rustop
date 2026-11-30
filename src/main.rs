mod fmt;
mod kill;
mod lock;
mod procs;
mod sysinfo;
mod theme;
mod tree;
mod ui;
mod view;

use std::path::PathBuf;

const APP_ID: &str = "me.olenik.activity-monitor";

fn main() -> eframe::Result {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("activity-monitor.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()), // another instance is running
        Err(e) => {
            eprintln!("activity-monitor: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Activity Monitor")
            .with_app_id(APP_ID)
            .with_inner_size([900.0, 650.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Activity Monitor",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
