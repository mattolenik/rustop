mod cmd;
mod connect;
mod iw;
mod model;
mod nm;
mod terse;
mod ui;
mod worker;

const APP_ID: &str = "me.olenik.wifi-panel";

fn main() -> eframe::Result {
    // For the first-frame timing (`WIFI_PANEL_TIMING=1`).
    let started = std::time::Instant::now();
    // One instance at a time: a second launch exits silently, so a double click
    // in the bar or a repeated keybinding can't stack windows.
    let Some(_lock) = rustop_common::single_instance("wifi-panel") else { return Ok(()) };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Wi-Fi")
            .with_app_id(APP_ID)
            .with_inner_size([380.0, 392.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Wi-Fi",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc, started)))),
    );
    // The window is gone by now; let a running action (and its cleanup)
    // finish before the process exits. The lock stays held until then.
    worker::wait_for_exit();
    result
}
