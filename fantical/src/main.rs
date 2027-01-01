mod agenda;
mod events;
mod permissions;
mod quickadd;
mod reminders;
mod theme;
mod ui;
mod write;

const APP_ID: &str = "me.olenik.fantical";

fn main() -> eframe::Result {
    let Some(_lock) = rustop_common::single_instance("fantical") else { return Ok(()) };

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
