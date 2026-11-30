//! The eframe application.

use crate::theme;
use eframe::egui;
use std::time::Duration;

pub struct App {
    scratch: String,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        App { scratch: String::new() }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        egui::CentralPanel::default().show_inside(ui, |ui| {
            ui.heading("Activity Monitor");
            ui.text_edit_singleline(&mut self.scratch);
        });
    }
}
