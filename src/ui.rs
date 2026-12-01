//! The popup window.

use crate::theme;
use eframe::egui;

pub struct App;

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        // A blinking cursor repaints twice a second; the popup should idle at zero.
        cc.egui_ctx
            .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        App
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.heading("Wi-Fi");
        ui.label("Loading…");
    }
}
