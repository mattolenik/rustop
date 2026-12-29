//! The pieces every dialog window is made of.

pub mod calendar;
pub mod colour;
pub mod files;
pub mod frame;
pub mod list;
pub mod markup;
pub mod picture;
pub mod progress;

/// Whether the arrow keys stay with a widget that has the focus. Call it in each frame, after the
/// widget. Consuming the keys is not enough: egui has moved the focus before anything is drawn.
pub fn lock_arrows(ui: &egui::Ui, id: egui::Id, lock: bool) {
    let filter = egui::EventFilter { horizontal_arrows: lock, vertical_arrows: lock, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
}
