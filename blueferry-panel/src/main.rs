mod setup;
mod ui;
mod wire;
mod worker;

const APP_ID: &str = "me.olenik.blueferry-panel";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently, so a double click
    // in the bar or a repeated keybinding can't stack windows.
    let Some(_lock) = rustop_common::single_instance("blueferry-panel") else { return Ok(()) };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Messages")
            .with_app_id(APP_ID)
            .with_inner_size([ui::WIDTH, ui::HEIGHT]),
        ..Default::default()
    };
    eframe::run_native("Messages", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc)))))
}
