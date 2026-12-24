mod pages;
mod remote;
mod ui;
mod windows;

const APP_ID: &str = "me.olenik.system-settings";

/// `system-settings [themes|statusbar|windows]`: opens the settings on that page, or on the first one.
fn main() -> eframe::Result {
    let page = std::env::args().nth(1).and_then(|word| pages::Page::parse(&word));
    // One window: a second launch shows its page in the open one and brings that forward.
    let Some(_lock) = rustop_common::single_instance("system-settings") else {
        pages::hand_over(page, APP_ID);
        return Ok(());
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("System settings")
            .with_app_id(APP_ID)
            .with_inner_size([ui::WIDTH, ui::HEIGHT]),
        ..Default::default()
    };
    eframe::run_native("System settings", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, page)))))
}
