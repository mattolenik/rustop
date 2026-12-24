use theme_panel::ui;

const APP_ID: &str = "me.olenik.theme-panel";

fn main() -> eframe::Result {
    // One instance at a time: a second launch exits silently.
    let Some(_lock) = rustop_common::single_instance("theme-panel") else {
        return Ok(());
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
