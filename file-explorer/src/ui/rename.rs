//! Renaming in place: a text field over an item's name, in whatever view shows it.

use std::ffi::OsString;
use std::path::PathBuf;

use eframe::egui::{self, Event, Id, Key, Stroke, StrokeKind, vec2};
use rustop_common::cur;
use rustop_common::dialog::frame;

use super::items::Drawn;
use super::App;
use crate::cmd::Cmd;
use crate::entry::Kind;
use crate::names;
use crate::ops::{Done, Op};
use crate::pane::{Mods, Pane, Renaming, Scroll};
use crate::place::Place;

/// How long what was just made may take to be listed, to be put into rename.
const LISTED_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// What may have to do with a name's field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Enter,
    /// 1, or -1 with Shift.
    Tab(isize),
    /// A button of the mouse went down, in the field or elsewhere.
    Press { inside: bool },
    Escape,
}

/// What that does to the name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Nothing,
    /// The item gets it.
    Commit,
    /// That, and then the item so many further on is named.
    GoOn(isize),
    GiveUp,
}

/// The one rule of when a name is given: by Enter, by Tab, and by a press elsewhere, each only while the field has the
/// keyboard. That the keyboard went elsewhere says nothing: without it the field waits, with what is typed.
pub fn does(input: Input, has_keyboard: bool) -> Does {
    match input {
        _ if !has_keyboard => Does::Nothing,
        Input::Enter | Input::Press { inside: false } => Does::Commit,
        Input::Tab(step) => Does::GoOn(step),
        Input::Press { inside: true } => Does::Nothing,
        Input::Escape => Does::GiveUp,
    }
}

fn keyboard_id() -> Id {
    Id::unique("file-explorer keyboard as the frame before ended")
}

/// Notes which widget has the keyboard, last of all in a frame. In the next one a press, a command or egui itself (at
/// Escape) may take it from a field before that is drawn, with the events that were still the field's.
pub fn frame_ends(ctx: &egui::Context) {
    let focused = ctx.memory(|m| m.focused());
    ctx.data_mut(|d| d.insert_temp(keyboard_id(), focused));
}

/// Whether the field had the keyboard when this frame's events came.
fn had_keyboard(ctx: &egui::Context, field: Id) -> bool {
    ctx.data(|d| d.get_temp::<Option<Id>>(keyboard_id())).flatten() == Some(field)
}

fn pressed_beside(ui: &egui::Ui, field: &egui::Response) -> bool {
    ui.input(|i| i.events.iter().any(|event| matches!(event, Event::PointerButton { pos, pressed: true, .. } if !field.rect.contains(*pos))))
}

/// What this frame's events do to the name in a field, once that is drawn and has the letters among them.
pub fn events_do(ui: &egui::Ui, field: &egui::Response) -> Does {
    let had = had_keyboard(ui.ctx(), field.id);
    let input = |event: &Event| match event {
        Event::Key { key: Key::Enter, pressed: true, .. } => Some(Input::Enter),
        Event::Key { key: Key::Tab, pressed: true, modifiers, .. } => Some(Input::Tab(if modifiers.shift { -1 } else { 1 })),
        Event::PointerButton { pos, pressed: true, .. } => Some(Input::Press { inside: field.rect.contains(*pos) }),
        _ => None,
    };
    ui.input(|i| i.events.iter().filter_map(input).map(|input| does(input, had)).find(|does| *does != Does::Nothing)).unwrap_or(Does::Nothing)
}

/// The field of a pane.
pub fn id(pane: u64) -> Id {
    Id::unique(("file-explorer rename", pane))
}

/// Gives the name of entry `i` a text field: it alone is selected, and brought into view.
fn begin(pane: &mut Pane, i: usize) {
    let Some(e) = pane.entries().get(i) else { return };
    let renaming = Renaming { path: e.path.clone(), text: e.name.to_string_lossy().into_owned(), error: None, fresh: true, job: None, then: None, covered: false };
    pane.click(i, Mods::default());
    pane.renaming = Some(renaming);
    pane.scroll = Scroll::Focus;
}

impl App {
    /// F2: the selected item's name becomes a text field.
    // shortcut: one item only; with several selected nothing happens until their sheet is built (Task 11).
    pub(super) fn rename(&mut self) {
        let pane = self.tabs.pane();
        // What is in the Trash keeps the name it was deleted under.
        if let (&[i], false) = (&pane.selected()[..], *pane.place() == Place::Trash) {
            let path = &pane.entries()[i].path;
            if pane.renaming.as_ref().is_some_and(|renaming| renaming.path != *path) && self.being_typed() {
                return;
            }
            self.elsewhere(); // asked for, it has the keyboard, whatever had it
            begin(self.tabs.pane_mut(), i);
        }
    }

    /// Whether a name that is not the item's is in the pane's field, which nothing else may replace. That is said, and
    /// the field is brought into view and has the keyboard, so that what is said of Enter and Escape is true.
    pub(super) fn being_typed(&mut self) -> bool {
        let pane = self.tabs.pane();
        // One that a job gives already is typed no more; nor is one whose item has gone.
        let typed = |renaming: &&Renaming| renaming.job.is_none() && renaming.changed() && pane.lists(&renaming.path);
        let Some(path) = pane.renaming.as_ref().filter(typed).map(|renaming| renaming.path.clone()) else { return false };
        let place = |pane: &Pane| pane.entries().iter().position(|e| e.path == path);
        self.elsewhere();
        let pane = self.tabs.pane_mut();
        if place(pane).is_none() {
            pane.filtering = false;
            pane.set_filter("");
        }
        if place(pane).is_none() {
            pane.set_hidden(true);
        }
        if let Some(i) = place(pane) {
            pane.click(i, Mods::default());
        }
        pane.scroll = Scroll::Focus;
        pane.renaming.iter_mut().for_each(|renaming| renaming.covered = true);
        self.describe_kinds();
        self.say("A name is being typed. Press Enter to give the name, or Escape to leave it".into());
        true
    }

    /// Escape: the name being typed in the pane with the focus is given up, if its field has the keyboard.
    pub(super) fn give_up_name(&mut self) -> bool {
        let pane = self.tabs.pane_mut();
        let has_keyboard = had_keyboard(&self.ctx, id(pane.id()));
        pane.renaming.take_if(|_| does(Input::Escape, has_keyboard) == Does::GiveUp).is_some()
    }

    /// What was typed is to be the item's name. Then the same begins for the item `step` further on, if
    /// that is not 0. A name that cannot be, or is taken, is said under the field, and nothing happens.
    pub(super) fn renamed(&mut self, pane: u64, step: isize) {
        // The pane whose field was left, which need not have the focus any more: a click in the other one left it. That
        // one may have a name waiting too.
        let Some(pane) = self.tabs.panes_mut().find(|other| other.id() == pane) else { return };
        let Some(renaming) = pane.renaming.clone().filter(|renaming| renaming.job.is_none()) else { return };
        // Gone meanwhile: there is nothing to name.
        let Some(i) = pane.entries().iter().position(|e| e.path == renaming.path) else { return pane.renaming = None };
        let then = i.checked_add_signed(step).filter(|_| step != 0).and_then(|next| pane.entries().get(next)).map(|e| e.path.clone());
        // Left as it is shown, it is left as it is: also a name that is no text, of which the field has only a likeness.
        if renaming.text == pane.entries()[i].name.to_string_lossy() {
            pane.renaming = None;
            return go_on(pane, then);
        }
        // shortcut: the name is what the field has, as text: of a name that is no text, the bytes it shows as � are
        // written as that character where they are kept; edit such names by their bytes when they matter.
        let name = OsString::from(&renaming.text);
        let to = renaming.path.with_file_name(&name);
        // By the listing, not the disk: this is the UI's thread. A name taken since then is asked about by the job.
        // By the whole path: among what a search found, a name can be in many folders.
        let taken = || pane.lists(&to).then(|| format!("“{}” is taken", renaming.text));
        if let Some(error) = names::problem(&name).map(str::to_owned).or_else(taken) {
            pane.renaming = Some(Renaming { error: Some(error), covered: true, ..renaming });
            pane.scroll = Scroll::Focus;
            return self.ctx.request_repaint();
        }
        let pane = pane.id();
        // A move of one pair, so it is undone like any other.
        let job = self.start(Op::Move(vec![(renaming.path.clone(), to)]));
        if let Some(pane) = self.tabs.panes_mut().find(|other| other.id() == pane) {
            pane.renaming = Some(Renaming { job: Some(job), then, ..renaming });
        }
    }

    /// A job has ended: if it was to give an item the name in a field, the field goes, or stays with what
    /// was typed and why the item could not have that name. True if it stays.
    pub(super) fn rename_ended(&mut self, job: u64, done: &Done) -> bool {
        let Some(pane) = self.tabs.panes_mut().find(|pane| pane.renaming.as_ref().is_some_and(|renaming| renaming.job == Some(job))) else { return false };
        let Some(mut renaming) = pane.renaming.take() else { return false };
        if !done.made.is_empty() {
            go_on(pane, renaming.then);
            return false;
        }
        let why = done.refused.clone().or_else(|| done.skipped.first().map(|(_, why)| why.clone()));
        (renaming.job, renaming.then) = (None, None);
        renaming.error = Some(why.unwrap_or_else(|| "It was not renamed".into()));
        renaming.covered = true;
        pane.renaming = Some(renaming);
        self.ctx.request_repaint();
        true
    }

    /// What a job just made (New folder, New file) is put into rename as soon as it is listed.
    pub(super) fn rename_made(&mut self) {
        let Some((path, made)) = &self.to_rename else { return };
        let pane = self.tabs.pane_mut();
        if let Some(i) = pane.entries().iter().position(|e| e.path == *path) {
            // Not in place of a name that the user began to type meanwhile.
            if !pane.renaming.as_ref().is_some_and(Renaming::changed) {
                begin(pane, i);
            }
        } else if pane.place().folder().is_some_and(|folder| path.parent() == Some(folder)) && made.elapsed() < LISTED_WITHIN {
            return; // not listed yet
        }
        // Elsewhere by now, or never to be seen (a template with a hidden name): it is left alone.
        self.to_rename = None;
    }
}

/// After a rename: on to the item that Tab asked for, if it is still listed.
fn go_on(pane: &mut Pane, then: Option<PathBuf>) {
    if let Some(i) = then.and_then(|path| pane.entries().iter().position(|e| e.path == path)) {
        begin(pane, i);
    }
}

/// The field over the name that is being changed, if its item is among `drawn`. The answer is `Renamed` when `does`
/// says that the item gets the name, and never while the field is out of view. `focused`: the pane has the focus.
pub fn field(ui: &mut egui::Ui, drawn: &[Drawn], pane: &mut Pane, focused: bool) -> Option<Cmd> {
    let path = &pane.renaming.as_ref()?.path;
    let at = drawn.iter().find(|d| pane.entries().get(d.index).is_some_and(|e| e.path == *path));
    // Looked for only when it is not drawn: there can be very many.
    let listed = if at.is_none() { pane.entries().iter().position(|e| e.path == *path) } else { None };
    let there = listed.is_some() || at.is_none() && pane.lists(path);
    let folder = at.is_some_and(|d| pane.entries()[d.index].kind == Kind::Folder);
    let field = id(pane.id());
    let renaming = pane.renaming.as_mut()?;
    let waits = renaming.job.is_some();
    let under = super::sheets::over(ui.ctx());
    let t = cur();
    // Tab is this field's: it goes on to the next name, and not to the next widget. And so is Escape: egui would take
    // the keyboard from the field, also when it only closes a menu.
    let keys = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
    let edit = egui::TextEdit::singleline(&mut renaming.text).id(field).event_filter(keys).margin(vec2(4.0, 2.0)).background_color(t.bg);
    let Some(d) = at else {
        // A new one is on its way into view; and one being renamed may be listed under its new name already.
        if waits || renaming.fresh && listed.is_some() {
            return None;
        }
        let Some(i) = listed else {
            // Gone, there is nothing to name; only filtered out, it waits.
            pane.renaming.take_if(|_| !there);
            return None;
        };
        // Out of view nothing gives the item its name, whatever moved it there. The field keeps the keyboard, out of
        // sight, or the next key would be a command to the item; and a key brings it back. A press leaves it waiting.
        let had = had_keyboard(ui.ctx(), field);
        let pressed = ui.input(|i| i.pointer.any_pressed());
        renaming.covered = (renaming.covered || had) && !pressed;
        let keys = !under && had && ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Paste(_))));
        let nowhere = egui::Rect::from_min_size(ui.clip_rect().min - vec2(0.0, 1000.0), vec2(200.0, 20.0));
        let response = ui.new_child(egui::UiBuilder::new().max_rect(nowhere)).add(edit);
        if keys {
            response.request_focus();
            pane.click(i, Mods::default());
            pane.scroll = Scroll::Focus;
            ui.ctx().request_repaint();
        }
        return None;
    };
    // Under an icon the name is in the middle of its item, and so is what is typed.
    let middle = (d.name.center().x - d.rect.center().x).abs() < 1.0;
    let edit = edit.align(if middle { egui::Align2::CENTER_CENTER } else { egui::Align2::LEFT_CENTER });
    let rect = d.name.expand2(vec2(4.0, 0.0)).intersect(d.rect.expand(2.0));
    let response = ui.scope(|ui| {
        frame::outline(ui);
        ui.add_enabled_ui(!waits, |ui| ui.put(rect, edit)).inner
    });
    let response = response.inner;
    if std::mem::take(&mut renaming.fresh) {
        // All of a folder's name, and a file's up to its extension.
        let name = OsString::from(&renaming.text);
        let stem = if folder { renaming.text.chars().count() } else { names::split(&name).0.to_string_lossy().chars().count() };
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), field).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
        state.store(ui.ctx(), field);
        renaming.covered = true;
    }
    if response.changed() {
        renaming.error = None;
    }
    // Under a sheet it is left alone: the sheet has the keyboard, and the presses.
    if under {
        return None;
    }
    if let Some(error) = &renaming.error {
        said_under(ui, &response, error);
    }
    if waits {
        return None;
    }
    match events_do(ui, &response) {
        Does::Commit => return Some(Cmd::Renamed(pane.id(), 0)),
        Does::GoOn(step) => return Some(Cmd::Renamed(pane.id(), step)),
        // Escape is a command, `App::give_up_name`.
        Does::Nothing | Does::GiveUp => {}
    }
    // Once the user has turned to something else it waits for a click in it.
    renaming.covered &= !pressed_beside(ui, &response);
    if renaming.covered {
        renaming.covered = !take_keyboard(ui, &response, focused);
    }
    None
}

/// The one way a name's field gets the keyboard by itself: new, back in view or from under a sheet, or with an error.
/// It takes it from nothing: another field may be typed into by now, or the other pane be the one with the focus. True
/// if it has it; else it waits for the keyboard to be free, or for a click in it.
fn take_keyboard(ui: &egui::Ui, field: &egui::Response, focused: bool) -> bool {
    match ui.memory(|m| m.focused()) {
        Some(other) => other == field.id,
        // Not during a click, at whose end egui takes the keyboard from a field that is elsewhere.
        None if focused && ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) => {
            ui.ctx().request_repaint();
            false
        }
        None if focused => {
            field.request_focus();
            // egui lets a field keep Tab only from the frame after the one it got the keyboard in: that one is drawn
            // now, not when the next key comes, which may be Tab.
            ui.ctx().request_repaint();
            true
        }
        None => false,
    }
}

/// Why the name cannot be, under the field, or over it at the bottom of the window: on top of whatever is there,
/// and all of it in the window where that is wide enough.
fn said_under(ui: &egui::Ui, field: &egui::Response, error: &str) {
    let t = cur();
    let galley = ui.painter().layout_no_wrap(error.to_owned(), egui::FontId::proportional(12.0), t.error);
    let size = galley.size() + vec2(12.0, 6.0);
    let window = ui.ctx().content_rect().shrink(4.0);
    let mut at = field.rect.left_bottom() + vec2(0.0, 2.0);
    if at.y + size.y > window.bottom() {
        at.y = field.rect.top() - 2.0 - size.y;
    }
    at.x = at.x.min(window.right() - size.x).max(window.left());
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, field.id.with("error")));
    let rect = egui::Rect::from_min_size(at, size);
    painter.rect(rect, 4.0, t.surface, Stroke::new(1.0, t.raised), StrokeKind::Inside);
    painter.galley(rect.min + vec2(6.0, 3.0), galley, t.error);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_given_by_three_events_and_nothing_else() {
        for (input, with, without) in [
            (Input::Enter, Does::Commit, Does::Nothing),
            (Input::Tab(1), Does::GoOn(1), Does::Nothing),
            (Input::Tab(-1), Does::GoOn(-1), Does::Nothing),
            (Input::Press { inside: false }, Does::Commit, Does::Nothing),
            (Input::Press { inside: true }, Does::Nothing, Does::Nothing),
            (Input::Escape, Does::GiveUp, Does::Nothing),
        ] {
            assert_eq!((does(input, true), does(input, false)), (with, without), "{input:?}");
        }
    }
}
