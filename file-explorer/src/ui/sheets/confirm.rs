//! A question with two buttons, asked before something that is not undone, or that stops work.

use eframe::egui;
use rustop_common::cur;
use rustop_common::dialog::frame::Icon;

use crate::ops::Op;

pub struct Confirm {
    /// The question, with the count of what it is about: "Delete 3 items for good?"
    pub title: String,
    pub detail: &'static str,
    /// The button that gives it up, which Escape presses, and the one that goes on.
    pub no: &'static str,
    pub yes: &'static str,
    /// Which of the two Enter presses.
    pub enter_is_yes: bool,
    pub then: Then,
}

/// What a yes does.
pub enum Then {
    Start(Op),
    /// Stops the jobs, and closes the window once they have ended.
    Close,
}

/// Some(true) when it is answered with yes.
pub fn show(ui: &mut egui::Ui, confirm: &Confirm) -> Option<bool> {
    super::head(ui, Icon::Warning, &confirm.title);
    super::note(ui, confirm.detail, cur().subtle);
    super::buttons(ui, &[confirm.no, confirm.yes], usize::from(confirm.enter_is_yes)).map(|pressed| pressed == 1)
}
