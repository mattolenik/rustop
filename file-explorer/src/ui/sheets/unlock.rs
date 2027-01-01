//! The password of a locked volume.

use eframe::egui::{self, Key, vec2};
use rustop_common::cur;
use rustop_common::dialog::frame::{self, Icon};

use super::super::devices::Goal;
use crate::volumes::{Volume, wipe};

/// How many letters a password may have, and the room it is given at once for them: text that outgrows its room
/// moves, and leaves a copy where it was.
const LETTERS: usize = 255;
const ROOM: usize = 4 * LETTERS;

pub struct Unlock {
    pub volume: Volume,
    /// Where it is shown once it is mounted.
    pub goal: Goal,
    /// As typed so far: drawn as dots, written and said nowhere, and overwritten once it is sent or given up.
    password: String,
    /// Why the last one did not unlock it, in UDisks2's words.
    error: Option<String>,
    /// It was sent, and UDisks2 has not answered.
    waiting: bool,
}

impl Unlock {
    pub fn new(volume: Volume, goal: Goal) -> Unlock {
        Unlock { volume, goal, password: String::with_capacity(ROOM), error: None, waiting: false }
    }

    /// What was typed, to be sent, which the sheet then waits for the answer to. None of an empty one: that is never sent.
    pub fn sent(&mut self) -> Option<String> {
        if self.password.is_empty() || self.waiting {
            return None;
        }
        (self.waiting, self.error) = (true, None);
        Some(std::mem::replace(&mut self.password, String::with_capacity(ROOM)))
    }

    /// Why the last password sent did not lead to the volume being shown.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// It was not unlocked: the sheet says why, and its field is empty for another.
    pub fn failed(&mut self, error: String) {
        (self.error, self.waiting) = (Some(error), false);
    }
}

impl Drop for Unlock {
    fn drop(&mut self) {
        wipe(&mut self.password);
    }
}

/// Some(true): the password is to be sent; Some(false): it is given up. Nothing is an answer until the sheet is
/// `ready`, nor is an empty password ever one.
pub fn show(ui: &mut egui::Ui, unlock: &mut Unlock, ready: bool) -> Option<bool> {
    let t = cur();
    super::head(ui, Some(Icon::Password), &format!("“{}” is locked", unlock.volume.name));
    super::note(ui, "Its password unlocks it.", t.subtle);
    ui.add_space(8.0);
    let field = ui
        .scope(|ui| {
            frame::outline(ui);
            let field = egui::TextEdit::singleline(&mut unlock.password).password(true).hint_text("Password").char_limit(LETTERS).margin(vec2(8.0, 5.0)).desired_width(f32::INFINITY);
            ui.add_enabled(!unlock.waiting, field)
        })
        .inner;
    // egui keeps what a field had, to undo what is typed: not of this one.
    if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), field.id) {
        state.clear_undoer();
        state.store(ui.ctx(), field.id);
    }
    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    // The keyboard is the field's whenever no button has it: as the sheet comes, after Enter, after a click beside it,
    // and when a password did not unlock.
    if !unlock.waiting && ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
    ui.add_space(4.0);
    match &unlock.error {
        _ if unlock.waiting => super::note(ui, "Unlocking…", t.dim),
        Some(error) => super::note(ui, error, t.error),
        None => {}
    }
    let filled = !unlock.password.is_empty() && !unlock.waiting;
    let pressed = super::buttons_if(ui, &["Cancel", "Unlock"], &[true, filled], 1, ready).map(|pressed| pressed == 1);
    pressed.or((entered && filled && ready).then_some(true))
}
