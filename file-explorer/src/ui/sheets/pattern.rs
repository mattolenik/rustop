//! Select matching…: a pattern, and the names it fits are selected.

use eframe::egui;
use rustop_common::cur;
use rustop_common::dialog::frame::Icon;

/// Some(true): the names are to be selected; Some(false): it is given up. Nothing is an answer until the sheet is
/// `ready`, nor is an empty pattern ever one.
pub fn show(ui: &mut egui::Ui, pattern: &mut String, ready: bool) -> Option<bool> {
    super::head(ui, Icon::Question, "Select matching");
    super::note(ui, "Names that contain this; * and ? stand for anything.", cur().subtle);
    ui.add_space(8.0);
    let (field, entered) = super::field(ui, pattern, "*.jpg");
    super::keyboard(ui, &field);
    let filled = !pattern.is_empty();
    let pressed = super::buttons_if(ui, &["Cancel", "Select"], &[true, filled], 1, ready).map(|pressed| pressed == 1);
    pressed.or((entered && filled && ready).then_some(true))
}
