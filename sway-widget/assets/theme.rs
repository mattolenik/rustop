//! Example, not a file to copy: how a widget takes its colours from `rustop-common`.
//! A widget has no palette of its own.

use eframe::egui::{self, RichText};

/// Call once, from `App::new`: font, visuals, and a repaint on every theme change.
pub fn setup(cc: &eframe::CreationContext) {
    rustop_common::init(&cc.egui_ctx);
}

/// A selectable row. Read the palette each time it is drawn; never store it or a colour.
pub fn row(ui: &mut egui::Ui, name: &str, selected: bool, failed: bool) -> egui::Response {
    let t = rustop_common::cur();
    let fill = if selected { t.raised } else { t.bg };
    // `error` carries meaning; a merely decorative red would be `t.red`.
    let colour = if failed { t.error } else { t.dim };
    // `on` keeps a hue or dim text readable on a hovered or selected fill.
    let text = RichText::new(name).color(t.on(fill, colour));
    ui.add(egui::Button::new(text).fill(fill))
}
