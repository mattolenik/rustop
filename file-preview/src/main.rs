mod chooser;
mod folder;
mod request;
mod ui;
mod view;
mod worker;

/// No sway rule matches it, so it is a window like any other. There is no popup of it.
const APP_ID: &str = "me.olenik.app.file-preview";

/// `file-preview [PATH]`: shows the picture at PATH, or the first one of the folder there.
fn main() -> eframe::Result {
    let path = request::parse(std::env::args_os().skip(1), &std::env::current_dir().unwrap_or_default());
    // One window: a second launch shows its picture in the open one and brings that forward.
    let Some(_lock) = rustop_common::single_instance("file-preview") else {
        request::hand_over(path.as_deref(), APP_ID);
        return Ok(());
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("File preview")
            .with_app_id(APP_ID)
            // Its size while it floats; tiled, sway decides.
            .with_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_min_inner_size(ui::MIN),
        ..Default::default()
    };
    eframe::run_native("File preview", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, path)))))
}
