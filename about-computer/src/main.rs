mod info;
mod ui;

const APP_ID: &str = "me.olenik.about-computer";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently, so a double click
    // in the bar or a repeated keybinding can't stack windows.
    let Some(_lock) = rustop_common::single_instance("about-computer") else { return Ok(()) };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("About this computer")
            .with_app_id(APP_ID)
            .with_inner_size([ui::WIDTH, ui::HEIGHT]),
        ..Default::default()
    };
    eframe::run_native("About this computer", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc)))))
}
