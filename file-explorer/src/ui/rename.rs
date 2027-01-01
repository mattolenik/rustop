//! A name typed in place, in the one text field the window has for that: over an item's name, in whatever view shows
//! it, or over a bookmark's in the sidebar. When what is typed is given, and when the field has the keyboard.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, Id, Key, Modifiers, Rect, Stroke, StrokeKind, vec2};
use rustop_common::cur;
use rustop_common::dialog::frame;

use super::items::Drawn;
use super::keys::NAME_WITHIN;
use super::{App, jobs, sidebar};
use crate::cmd::Cmd;
use crate::entry::Kind;
use crate::names;
use crate::ops::{Done, Op};
use crate::pane::{Mods, Pane, Renaming, Scroll};

/// What the status row says when a second name is asked for.
const TYPED: &str = "A name is being typed. Press Enter to give the name, or Escape to leave it";

/// What may have to do with a name's field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// A key went down, or goes on being held (`repeat`).
    Key { key: Key, repeat: bool, modifiers: Modifiers },
    /// A button of the mouse went down, in the field or elsewhere.
    Press { inside: bool },
}

/// What that does to the name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Nothing,
    /// Its owner gets it.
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
        Input::Press { inside } => if inside { Does::Nothing } else { Does::Commit },
        // A key held down is the press it began with, which may have been for something else: a sheet's answer.
        Input::Key { repeat: true, .. } => Does::Nothing,
        Input::Key { key: Key::Enter, .. } => Does::Commit,
        // With Ctrl or Alt, Tab is not the field's.
        Input::Key { key: Key::Tab, modifiers, .. } if modifiers.is_none() => Does::GoOn(1),
        Input::Key { key: Key::Tab, modifiers, .. } if modifiers == Modifiers::SHIFT => Does::GoOn(-1),
        Input::Key { key: Key::Escape, .. } => Does::GiveUp,
        Input::Key { .. } => Does::Nothing,
    }
}

fn keyboard_id() -> Id {
    Id::unique("file-explorer keyboard as the frame before ended")
}

/// As a frame ends: which widget has the keyboard, none if the window does not have it; which one has it in the window,
/// also then; and whether it got it only in this frame.
#[derive(Clone, Copy, Default)]
struct Keyboard {
    has: Option<Id>,
    within: Option<Id>,
    new: bool,
}

/// Notes that, last of all in a frame. In the next frame a press, a command or egui itself may take it from a field
/// before that is drawn, with the events that were still the field's.
fn frame_ends(ctx: &egui::Context) {
    let (within, before) = (ctx.memory(|m| m.focused()), keyboard(ctx));
    let has = within.filter(|_| ctx.input(|i| i.focused));
    // (Also where the window lost it in the frame in which the widget got it.)
    let new = within.is_some() && within != before.within || has.is_some() && has != before.has;
    ctx.data_mut(|d| d.insert_temp(keyboard_id(), Keyboard { has, within, new }));
}

fn keyboard(ctx: &egui::Context) -> Keyboard {
    ctx.data(|d| d.get_temp(keyboard_id())).unwrap_or_default()
}

/// Whether a widget has got the keyboard only in the frame before.
pub(super) fn keyboard_is_new(ctx: &egui::Context) -> bool {
    keyboard(ctx).new
}

/// The widget that had the keyboard when this frame's events came.
fn keyboard_before(ctx: &egui::Context) -> Option<Id> {
    keyboard(ctx).has
}

/// Whether a press is in the field: in what is seen of it. Columns are scrolled sideways, and a field's end can lie
/// under the pane or the sidebar beside it, where a press is one on that.
fn inside(field: &egui::Response, pos: egui::Pos2) -> bool {
    field.interact_rect.contains(pos)
}

fn pressed_beside(ui: &egui::Ui, field: &egui::Response) -> bool {
    ui.input(|i| i.events.iter().any(|event| matches!(event, Event::PointerButton { pos, pressed: true, .. } if !inside(field, *pos))))
}

/// What this frame's events do to the name in a field, in their order. `had`: the field had the keyboard as they came,
/// which is what a press goes by; `has`: and nothing has taken it since, which is what a key goes by.
fn events_do(ui: &egui::Ui, field: &egui::Response, had: bool, has: bool) -> Does {
    ui.input(|i| {
        let (mut had, mut has) = (had, has);
        for event in &i.events {
            let (input, keyboard) = match event {
                // The window's keyboard went or came: what follows in this frame is not the field's, also the
                // press that brought the window back.
                Event::WindowFocused(_) => {
                    (had, has) = (false, false);
                    continue;
                }
                Event::Key { key, pressed: true, repeat, modifiers, .. } => (Input::Key { key: *key, repeat: *repeat, modifiers: *modifiers }, has),
                Event::PointerButton { pos, pressed: true, .. } => (Input::Press { inside: inside(field, *pos) }, had),
                _ => continue,
            };
            let does = does(input, keyboard);
            if does != Does::Nothing {
                return does;
            }
        }
        Does::Nothing
    })
}

/// The keys that a name's field keeps from egui, which would go to another widget with them.
const KEPT: egui::EventFilter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };

/// The field of a pane.
pub fn id(pane: u64) -> Id {
    Id::unique(("file-explorer rename", pane))
}

/// Gives the name of entry `i` a text field: it alone is selected, and brought into view.
fn begin(pane: &mut Pane, i: usize) {
    let Some(e) = pane.entries().get(i) else { return };
    let renaming = Renaming::new(e.path.clone(), e.name.to_string_lossy().into_owned());
    pane.click(i, Mods::default());
    pane.renaming = Some(renaming);
    pane.scroll = Scroll::Focus;
}

/// The item's name that is being typed in a pane, in whichever of its columns: one that is another name than the item has.
fn typed_in(pane: &Pane) -> Option<&Renaming> {
    // One that a job gives already is typed no more; nor is one whose item has gone.
    pane.all().find_map(|part| part.renaming.as_ref().filter(|name| name.job.is_none() && name.changed() && part.lists(&name.path)))
}

/// A click in the field of a name gave the field's column the focus, and with it the pane's id in place of `column`,
/// its own until then (`Pane::focus_column`): the field is another to egui now. The caret that the click put in it is
/// that one's; and so is the keyboard, once the click is over, at whose end egui takes it from a field that the click
/// did not begin in.
// shortcut: a drag that this press begins selects nothing in the field, which is another one at once; give the field an id that stays with its column if that is felt.
pub fn follow(ctx: &egui::Context, column: u64, pane: &mut Pane) {
    if let Some(state) = egui::text_edit::TextEditState::load(ctx, id(column)) {
        state.store(ctx, id(pane.id()));
    }
    ctx.memory_mut(|m| m.surrender_focus(id(column)));
    pane.renaming.iter_mut().for_each(|name| name.covered = true);
}

/// Whose name is in a field: an item's, in a pane of a tab, or a bookmark's.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Whose {
    Item { tab: usize, pane: usize },
    Bookmark,
}

impl App {
    /// F2: the selected item's name becomes a text field.
    pub(super) fn rename(&mut self) {
        let pane = self.tabs.pane();
        if let &[i] = &pane.selected()[..] {
            let path = pane.entries()[i].path.clone();
            let here = Whose::Item { tab: self.tabs.active(), pane: self.tabs.shown().focused };
            if !self.name_waits(Some((here, &path))) {
                self.elsewhere(); // asked for, it has the keyboard, whatever had it
                begin(self.tabs.pane_mut(), i);
                self.name_asked(path, false);
            }
        } else {
            self.nothing_to_name("Nothing is selected to rename");
        }
    }

    /// The name of a bookmark becomes a text field.
    pub(super) fn rename_bookmark(&mut self, folder: PathBuf) {
        if !self.name_waits(Some((Whose::Bookmark, &folder))) {
            self.elsewhere();
            self.sidebar.rename(folder.clone());
            self.name_asked(folder, true);
        }
    }

    /// The one name that is being typed in the window, if what is typed is another name than its owner has.
    fn typed(&self) -> Option<(Whose, PathBuf)> {
        let mark = self.sidebar.renaming.as_ref().filter(|name| name.changed()).map(|name| (Whose::Bookmark, name.path.clone()));
        let panes = |tab: usize| self.tabs.tab(tab).panes.iter().enumerate().find_map(move |(pane, shown)| Some((Whose::Item { tab, pane }, typed_in(shown)?.path.clone())));
        mark.or_else(|| (0..self.tabs.len()).find_map(panes))
    }

    /// No field is left: one that was left as it was goes when another name is begun.
    fn no_names(&mut self) {
        self.tabs.panes_mut().for_each(|pane| {
            pane.renaming = None;
            pane.others.iter_mut().for_each(|column| column.renaming = None);
        });
        self.sidebar.renaming = None;
    }

    /// Does `what`, by which a pane may leave its folder or go: a command, the worker's answers, the dropping of
    /// columns. If an item's name was being typed before it and is not after it, the status row says that the item was
    /// not renamed, after what `what` itself had to say (that a mount is gone). So it does if the name was refused and
    /// its tab is no longer the one shown, where its field cannot say why; one that only waits in such a tab does so on.
    pub(super) fn or_say_not_given<T>(&mut self, what: impl FnOnce(&mut App) -> T) -> T {
        // The one name that is typed: whose, why it was refused, and whether in the tab shown.
        let typed = |app: &App| (0..app.tabs.len()).find_map(|tab| app.tabs.tab(tab).panes.iter().find_map(typed_in).map(|name| (name.path.clone(), name.error.clone(), tab == app.tabs.active())));
        let (before, news) = (typed(self), self.said.as_ref().map(|(_, when)| *when));
        let done = what(self);
        let Some((path, error, shown)) = before else { return done };
        let lost = match typed(self) {
            None => true,
            Some((.., still)) => error.is_some() && shown && !still,
        };
        if lost {
            let why = error.map(|why| format!(": {why}")).unwrap_or_default();
            let line = format!("“{}” was not renamed{why}", jobs::shown(&path));
            match self.said.as_ref().filter(|(_, when)| Some(*when) != news).map(|(said, _)| said.clone()) {
                // (Said already, by a command within this one.)
                Some(said) if said.ends_with(&line) => {}
                Some(said) => self.say(format!("{said} · {line}")),
                None => self.say(line),
            }
        }
        done
    }

    /// Asked before any name is begun, `asked` being whose, if that is there already. One name is typed at a time in the
    /// whole window: while one is, no other is begun. Its field is shown and has the keyboard instead, in whatever tab
    /// and pane it is, and the status row says what to do with it, which is then true. False if none is being typed.
    pub(super) fn name_waits(&mut self, asked: Option<(Whose, &Path)>) -> bool {
        // A name that was refused is left where another is asked for: that one's letters are not typed into it.
        let other = |name: &Renaming| name.job.is_none() && name.error.is_some() && asked.is_none_or(|(_, path)| path != name.path);
        let left = self.tabs.panes_mut().find_map(|pane| {
            let part = pane.part_mut(|part| part.renaming.as_ref().is_some_and(other))?;
            part.renaming.iter_mut().for_each(|name| (name.covered, name.fresh) = (false, false));
            Some(id(part.id()))
        });
        if let Some(field) = left {
            self.ctx.memory_mut(|m| m.surrender_focus(field));
            self.leave_refused();
        }
        let Some((whose, path)) = self.typed() else {
            self.no_names();
            return false;
        };
        if let Whose::Item { tab, pane } = whose {
            if tab != self.tabs.active() {
                self.tabs.activate(tab);
                self.turned();
            }
            self.tabs.focus_pane(pane);
            let place = |pane: &Pane| pane.entries().iter().position(|e| e.path == path);
            let pane = self.tabs.pane_mut();
            // In a column beside the one with the focus: that one has it now.
            let column = pane.others.iter().find(|column| column.renaming.as_ref().is_some_and(|name| name.path == path)).map(|column| column.place().clone());
            if column.is_some_and(|column| pane.focus_column(&column)) {
                self.list(Pane::loading); // each by the id that it has now
            }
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
            self.describe_kinds();
        }
        self.elsewhere();
        let name = match whose {
            Whose::Item { .. } => &mut self.tabs.pane_mut().renaming,
            Whose::Bookmark => {
                self.sidebar.reveal = true;
                &mut self.sidebar.renaming
            }
        };
        name.iter_mut().for_each(|name| name.covered = true);
        // Asked for the very name that waits, that is all: it has the keyboard, and what was typed.
        if asked != Some((whose, &path)) {
            self.say(TYPED.into());
        }
        // Whatever was asked for, the keys are for the name that is shown for it.
        self.name_asked(path, whose == Whose::Bookmark);
        true
    }

    /// The name whose field this is, if it is the field of one.
    pub(super) fn name_of(&mut self, field: Id) -> Option<&mut Option<Renaming>> {
        if field == sidebar::field_id() {
            return Some(&mut self.sidebar.renaming);
        }
        self.tabs.panes_mut().find_map(|pane| pane.part_mut(|part| id(part.id()) == field)).map(|part| &mut part.renaming)
    }

    /// A sheet or a menu comes over the window and has the keyboard: a name's field that had it takes it back by
    /// itself once that is gone. True if one had it.
    pub(super) fn cover_name(&mut self) -> bool {
        let field = self.ctx.memory(|m| m.focused());
        let name = field.and_then(|field| self.name_of(field)).and_then(Option::as_mut);
        name.map(|name| name.covered = true).is_some()
    }

    /// A name that was refused is typed on only while its field has the keyboard, or is about to have it again: once the
    /// user has turned to something else, the item shows the name it has, and the status row says so.
    pub(super) fn leave_refused(&mut self) {
        let focused = self.ctx.memory(|m| m.focused());
        let shown: Vec<u64> = self.tabs.shown().panes.iter().flat_map(Pane::all).map(Pane::id).collect();
        let left = self.tabs.panes_mut().find_map(|pane| {
            pane.part_mut(|part| {
                let name = part.renaming.as_ref().filter(|name| name.job.is_none() && name.error.is_some());
                name.is_some_and(|name| !shown.contains(&part.id()) || focused != Some(id(part.id())) && !name.covered && !name.fresh)
            })?
            .renaming
            .take()
        });
        let Some(Renaming { path, error: Some(why), .. }) = left else { return };
        let line = format!("“{}” was not renamed: {why}", jobs::shown(&path));
        // (Said already, where the tab or the folder was left: `or_say_not_given`.)
        if self.said.as_ref().is_none_or(|(said, _)| !said.ends_with(&line)) {
            self.say(line);
        }
    }

    /// Last of all in a frame.
    pub(super) fn names_frame_ends(&mut self) {
        self.leave_refused();
        let menu = egui::Popup::is_any_open(&self.ctx);
        // The keys are the menu's while it is open: a field would keep the arrows, Enter and the letters from it.
        if menu && self.cover_name() && let Some(field) = self.ctx.memory(|m| m.focused()) {
            self.ctx.memory_mut(|m| m.surrender_focus(field));
        }
        // Closed, there is a frame at once, in which a field takes the keyboard back before the next key comes.
        if self.menus && !menu {
            self.ctx.request_repaint();
        }
        frame_ends(&self.ctx);
    }

    /// Escape: the name being typed is given up, if its field has the keyboard.
    pub(super) fn give_up_name(&mut self) -> bool {
        let escape = Input::Key { key: Key::Escape, repeat: false, modifiers: Modifiers::NONE };
        let Some(name) = keyboard_before(&self.ctx).and_then(|field| self.name_of(field)) else { return false };
        name.take_if(|_| does(escape, true) == Does::GiveUp).is_some()
    }

    /// What was typed is to be the item's name. Then the same begins for the item `step` further on, if
    /// that is not 0. A name that cannot be, or is taken, is said under the field, and nothing happens.
    pub(super) fn renamed(&mut self, pane: u64, step: isize) {
        let asked = self.asked_name();
        // The pane whose field was left, which need not have the focus any more: a click in the other one left it. That
        // one may have a name waiting too.
        // Nor be more than a column beside the one with the focus, by now.
        let Some(pane) = self.tabs.panes_mut().find_map(|other| other.part_mut(|part| part.id() == pane)) else { return };
        let Some(renaming) = pane.renaming.clone().filter(|renaming| renaming.job.is_none()) else { return };
        let (id, was) = (pane.id(), renaming.path.clone());
        // Given by a key in its field: not by a press, by which the user turned to something else.
        let by_key = asked.is_some_and(|(path, place)| path == was && place == *pane.place());
        // Refused, and not typed in since: a press leaves it, and does not ask again (`leave_refused`).
        if renaming.error.is_some() && !by_key {
            return;
        }
        // Whose the keys are from here on: the next item's that Tab goes on to; no name's after Enter or a press;
        // nobody's where Tab has nothing to go on to, and where the name is refused.
        let nobody = |refused: bool| Err((if refused && step == 0 { format!("What was typed after the name of “{}” was refused is dropped", jobs::shown(&was)) } else { super::keys::NEXT.into() }, refused));
        let to_next = |then: Option<PathBuf>| if step == 0 { Ok(None) } else { then.map(Some).ok_or(()).or_else(|()| nobody(false)) };
        // Gone meanwhile: there is nothing to name.
        let Some(i) = pane.entries().iter().position(|e| e.path == renaming.path) else {
            pane.renaming = None;
            return self.name_given(id, &was, nobody(true));
        };
        let then = i.checked_add_signed(step).filter(|_| step != 0).and_then(|next| pane.entries().get(next)).map(|e| e.path.clone());
        // Left as it is shown, it is left as it is: also a name that is no text, of which the field has only a likeness.
        if renaming.text == pane.entries()[i].name.to_string_lossy() {
            pane.renaming = None;
            let then = then.filter(|then| go_on(pane, Some(then.clone())));
            return self.name_given(id, &was, to_next(then));
        }
        // shortcut: the name is what the field has, as text: of a name that is no text, the bytes it shows as � are
        // written as that character where they are kept; edit such names by their bytes when they matter.
        let name = OsString::from(&renaming.text);
        let to = renaming.path.with_file_name(&name);
        // By the listing, not the disk: this is the UI's thread. A name taken since then is asked about by the job.
        // (What a search found, or was used, may be gone by now: there it is the job that looks.)
        let taken = || (pane.place().folder().is_some() && pane.lists(&to)).then(|| format!("“{}” is taken", renaming.text));
        if let Some(error) = names::problem(&name).map(str::to_owned).or_else(taken) {
            // Marked anew, as a new field's name is: what is typed next takes its place. (After a press it is left:
            // `leave_refused`.)
            pane.renaming = Some(Renaming { error: Some(error), covered: by_key, fresh: by_key, ..renaming });
            pane.scroll = Scroll::Focus;
            self.ctx.request_repaint();
            return self.name_given(id, &was, nobody(true));
        }
        let job = self.give(renaming.path.clone(), to);
        // Given by a press, it was given before that press chose anything: what the press chose stands when the job
        // ends, also where its release came in the same frame and was seen first.
        let before = self.chosen_before;
        if let Some(row) = self.jobs.iter_mut().find(|row| row.job.id == job).filter(|_| !by_key) {
            row.choice = row.choice.min(before);
        }
        if let Some(pane) = self.tabs.panes_mut().find_map(|other| other.part_mut(|part| part.id() == id)) {
            // (None was started if the window is closing: the field stays as it was.)
            pane.renaming = Some(Renaming { job: (job != 0).then_some(job), then: then.clone(), ..renaming });
        }
        if job != 0 {
            self.name_given(id, &was, to_next(then));
        }
    }

    /// Starts the job that gives a name: a move of one pair, so it is undone like any other. (A test can keep it from
    /// starting, to end it as it likes: `Keys::standin`.)
    fn give(&mut self, from: PathBuf, to: PathBuf) -> u64 {
        #[cfg(test)]
        if let Some((given, waiting)) = &mut self.keys.standin {
            *given += 1;
            waiting.push((u64::MAX - *given, from, to));
            return u64::MAX - *given;
        }
        self.start(Op::Move(vec![(from, to)]))
    }

    /// A job has ended: if it was to give an item the name in a field, the field goes, or stays with what
    /// was typed and why the item could not have that name. True if it stays.
    pub(super) fn rename_ended(&mut self, job: u64, done: &Done) -> bool {
        self.made_ended(job, done);
        let given = |part: &Pane| part.renaming.as_ref().filter(|renaming| renaming.job == Some(job)).map(|renaming| (part.id(), part.place().clone(), renaming.then.clone()));
        let Some((id, place, then)) = self.tabs.panes_mut().find_map(|pane| pane.all().find_map(given)) else { return false };
        // On to the next only while the keys are still for it: a press or Escape since then, and nothing opens.
        let then = then.filter(|then| self.asked_for(then, &place));
        let Some(pane) = self.tabs.panes_mut().find_map(|pane| pane.part_mut(|part| part.id() == id)) else { return false };
        let Some(mut renaming) = pane.renaming.take() else { return false };
        if let Some(made) = done.made.first() {
            let gone = then.is_some_and(|then| !go_on(pane, Some(then)));
            self.name_landed(id, made, gone);
            return false;
        }
        let why = done.refused.clone().or_else(|| done.skipped.first().map(|(_, why)| why.clone()));
        (renaming.job, renaming.then) = (None, None);
        renaming.error = Some(why.unwrap_or_else(|| "It was not renamed".into()));
        // (Marked anew, as a new field's name is: what is typed next takes its place.)
        (renaming.covered, renaming.fresh) = (true, true);
        let path = renaming.path.clone();
        pane.renaming = Some(renaming);
        self.ctx.request_repaint();
        self.name_refused(&path);
        true
    }

    /// What a job just made (New folder, New file) is put into rename as soon as it is listed.
    pub(super) fn rename_made(&mut self) {
        let Some((path, made)) = self.to_rename.clone() else { return };
        self.follow(); // the keys that wait for it know it by its path from here on
        let pane = self.tabs.pane();
        if let Some(i) = pane.entries().iter().position(|e| e.path == path) {
            // Only while the keys are still for its name: the user has turned to nothing else since. Nor in place of
            // a name that is being typed, wherever that is.
            if self.asked_for(&path, pane.place()) && self.typed().is_none() {
                self.no_names();
                begin(self.tabs.pane_mut(), i);
            }
        } else if pane.place().folder().is_some_and(|folder| path.parent() == Some(folder)) && made.elapsed() < NAME_WITHIN {
            return; // not listed yet
        }
        // Elsewhere by now, or never to be seen (a template with a hidden name): it is left alone.
        self.to_rename = None;
    }
}

/// After a rename: on to the item that Tab asked for, if it is still listed, which is the answer.
fn go_on(pane: &mut Pane, then: Option<PathBuf>) -> bool {
    let next = then.and_then(|path| pane.entries().iter().position(|e| e.path == path));
    next.map(|i| begin(pane, i)).is_some()
}

/// The field over the item's name that is being changed, where its item is among `drawn`. The answer is `Renamed`
/// when `does` says that the item gets the name. `focused`: the pane has the focus.
pub fn field(ui: &mut egui::Ui, drawn: &[Drawn], pane: &mut Pane, focused: bool) -> Option<Cmd> {
    let path = &pane.renaming.as_ref()?.path;
    let at = drawn.iter().find(|d| pane.entries().get(d.index).is_some_and(|e| e.path == *path));
    // Looked for only when it is not drawn: there can be very many.
    let Some(i) = at.map(|d| d.index).or_else(|| pane.entries().iter().position(|e| e.path == *path)) else {
        // Gone, there is nothing to name; only filtered out, it waits. One being renamed may be listed under its new
        // name already.
        let there = pane.lists(path);
        pane.renaming.take_if(|name| name.job.is_none() && !there);
        return None;
    };
    let folder = pane.entries()[i].kind == Kind::Folder;
    let pane_id = pane.id();
    let name = pane.renaming.as_mut()?;
    // All of a folder's name, and a file's up to its extension.
    let select = match name.fresh {
        false => 0,
        true if folder => name.text.chars().count(),
        true => names::split(&OsString::from(&name.text)).0.to_string_lossy().chars().count(),
    };
    // Under an icon the name is in the middle of its item, and so is what is typed.
    let middle = at.is_some_and(|d| (d.name.center().x - d.rect.center().x).abs() < 1.0);
    let align = if middle { egui::Align2::CENTER_CENTER } else { egui::Align2::LEFT_CENTER };
    let rect = at.map(|d| d.name.expand2(vec2(4.0, 0.0)).intersect(d.rect.expand(2.0)));
    let (does, key) = name_field(ui, id(pane_id), name, At { rect, align, margin: vec2(4.0, 2.0), fill: cur().bg, select, focused });
    if key {
        pane.click(i, Mods::default());
        pane.scroll = Scroll::Focus;
    }
    match does {
        Does::Commit => Some(Cmd::Renamed(pane_id, 0)),
        Does::GoOn(step) => Some(Cmd::Renamed(pane_id, step)),
        // Escape is a command, `App::give_up_name`.
        Does::Nothing | Does::GiveUp => None,
    }
}

/// Where a name's field is and how it looks, which is its owner's to say.
pub struct At {
    /// Over the name; None while that is out of view.
    pub rect: Option<Rect>,
    pub align: egui::Align2,
    pub margin: egui::Vec2,
    pub fill: egui::Color32,
    /// So many letters of a new one are selected, from the first.
    pub select: usize,
    /// Its part of the window gets the keys that no widget has: only then does it take the keyboard by itself.
    pub focused: bool,
}

/// The one field for a name, whoever's it is. What this frame's events do to the name, by `does`; and whether a key
/// was pressed in the field while it is out of view, where it is then to be brought back.
pub fn name_field(ui: &mut egui::Ui, field: Id, name: &mut Renaming, at: At) -> (Does, bool) {
    const NOTHING: (Does, bool) = (Does::Nothing, false);
    let (seen, waits) = (at.rect.is_some(), name.job.is_some());
    // A new one is on its way into view; and one that a job gives already is typed in no more.
    if !seen && (waits || name.fresh) {
        return NOTHING;
    }
    // It had the keyboard when this frame's events came; and no command among them has taken it since.
    let had = keyboard_before(ui.ctx()) == Some(field);
    let has = had && ui.memory(|m| m.has_focus(field));
    // Tab is this field's: it goes on to the next name, and not to the next widget. And so is Escape: egui would take
    // the keyboard from the field, also when it only closes a menu. Nor does Enter make it let go: what Enter does is
    // for `does` to say, and a field that keeps its name keeps the keyboard.
    let edit = egui::TextEdit::singleline(&mut name.text).id(field).event_filter(KEPT).return_key(None).margin(at.margin).background_color(at.fill).align(at.align);
    let response = match at.rect {
        Some(rect) => {
            let scope = ui.scope(|ui| {
                frame::outline(ui);
                // What is selected of the name is as strong as the rest of it: the house's hue on `raised` reads fainter.
                // egui outlines the field in the same colour, so the house's outline is painted over that.
                let (t, outline) = (rustop_common::cur(), ui.visuals().selection.stroke);
                ui.visuals_mut().selection.stroke.color = t.on(t.raised, t.text);
                let field = ui.add_enabled_ui(!waits, |ui| ui.put(rect, edit)).inner;
                if field.has_focus() {
                    let state = ui.visuals().widgets.active;
                    ui.painter().rect_stroke(field.rect.expand(state.expansion), state.corner_radius, outline, egui::StrokeKind::Inside);
                }
                field
            });
            scope.inner
        }
        // Out of view it is drawn out of sight, and can so keep the keyboard: or the next key would be a command to
        // whatever is selected.
        None => {
            let nowhere = Rect::from_min_size(ui.clip_rect().min - vec2(0.0, 1000.0), vec2(200.0, 20.0));
            ui.new_child(egui::UiBuilder::new().max_rect(nowhere)).add(edit)
        }
    };
    // A click in it makes it a new one to egui, which would then let Tab, Escape and the arrows lead away from it.
    if ui.memory(|m| m.has_focus(field)) {
        ui.memory_mut(|m| m.set_focus_lock_filter(field, KEPT));
    }
    // (Not under a sheet: egui marks nothing in a field that is drawn without the keyboard.)
    if !super::sheets::over(ui.ctx()) && std::mem::take(&mut name.fresh) {
        // Nothing of the name that was typed in this field before: what egui kept of that one, to undo, is not this one's.
        let mut state = egui::text_edit::TextEditState::default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(at.select))));
        state.store(ui.ctx(), field);
        name.covered = true;
    }
    if response.changed() {
        name.error = None;
    }
    // Under a sheet it is left alone: the sheet has the keyboard, and the presses.
    if super::sheets::over(ui.ctx()) {
        return NOTHING;
    }
    if let (Some(error), true) = (&name.error, seen) {
        said_under(ui, &response, error);
    }
    if waits {
        return NOTHING;
    }
    let (pressed, key) = if seen {
        let does = events_do(ui, &response, had, has);
        if matches!(does, Does::Commit | Does::GoOn(_)) {
            return (does, false);
        }
        (pressed_beside(ui, &response), false)
    } else {
        // Out of view nothing gives the name, whatever moved it there, and a key brings it back. Seen again it has
        // the keyboard as before, unless a press came.
        name.covered |= had;
        let pressed = ui.input(|i| i.pointer.any_pressed());
        let key = |event: &Event| matches!(event, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Paste(_));
        (pressed, has && !pressed && ui.input(|i| i.events.iter().any(key)))
    };
    // Once the user has turned to something else it waits for a click in it.
    name.covered &= !pressed;
    if name.covered {
        name.covered = !take_keyboard(ui, &response, at.focused) || !seen;
    }
    if key {
        ui.ctx().request_repaint(); // where it is brought back
    }
    (Does::Nothing, key)
}

/// The one way a name's field gets the keyboard by itself: new, back in view, from under a sheet or a menu, or with an
/// error. It takes it from nothing: another field may be typed into by now, or another part of the window be the one
/// with the focus, or a menu be open, whose keys are its own. True if it has it; else it waits for the keyboard to be
/// free, or for a click in it.
fn take_keyboard(ui: &egui::Ui, field: &egui::Response, focused: bool) -> bool {
    match ui.memory(|m| m.focused()) {
        Some(other) => other == field.id,
        None if !focused || egui::Popup::is_any_open(ui.ctx()) => false,
        // Not during a click, at whose end egui takes the keyboard from a field that is elsewhere.
        None if ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) => {
            ui.ctx().request_repaint();
            false
        }
        None => {
            field.request_focus();
            // Asked for, the field is a new one to egui, which lets it keep Tab, Escape and the arrows only once it
            // is told so: at once where it may be (the field had the keyboard in the frame before: F2 in it), else
            // from the frame after this one, which is drawn now, not when the next key comes.
            ui.memory_mut(|m| m.set_focus_lock_filter(field.id, KEPT));
            ui.ctx().request_repaint();
            true
        }
    }
}

/// Why the name cannot be, under the field, or over it at the bottom of the window: on top of whatever is there,
/// and all of it in the window where that is wide enough.
fn said_under(ui: &egui::Ui, field: &egui::Response, error: &str) {
    let t = cur();
    let galley = ui.painter().layout_no_wrap(error.to_owned(), egui::FontId::proportional(12.0), t.error);
    let size = galley.size() + vec2(12.0, 6.0);
    let window = ui.ctx().content_rect().shrink(4.0);
    // Under what is seen of the field: in the columns its left can be scrolled out of view, or all of it.
    if !ui.is_rect_visible(field.rect) {
        return;
    }
    let mut at = egui::pos2(field.rect.left().max(ui.clip_rect().left()), field.rect.bottom() + 2.0);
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
        const NONE: Modifiers = Modifiers::NONE;
        const SHIFT: Modifiers = Modifiers::SHIFT;
        // As winit sends Ctrl on Linux.
        const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let key = |key, modifiers| Input::Key { key, repeat: false, modifiers };
        let held = |key| Input::Key { key, repeat: true, modifiers: NONE };
        for (input, with) in [
            (key(Key::Enter, NONE), Does::Commit),
            (key(Key::Tab, NONE), Does::GoOn(1)),
            (key(Key::Tab, SHIFT), Does::GoOn(-1)),
            (Input::Press { inside: false }, Does::Commit),
            (Input::Press { inside: true }, Does::Nothing),
            (key(Key::Escape, NONE), Does::GiveUp),
            // A key that is held is no press of it.
            (held(Key::Enter), Does::Nothing),
            (held(Key::Tab), Does::Nothing),
            (held(Key::Escape), Does::Nothing),
            // With Ctrl or Alt, Tab is not the field's.
            (key(Key::Tab, CTRL), Does::Nothing),
            (key(Key::Tab, CTRL | SHIFT), Does::Nothing),
            (key(Key::Tab, Modifiers::ALT), Does::Nothing),
            // Nor is any other key a name's.
            (key(Key::ArrowDown, NONE), Does::Nothing),
            (key(Key::A, NONE), Does::Nothing),
        ] {
            assert_eq!((does(input, true), does(input, false)), (with, Does::Nothing), "{input:?}");
        }
    }
}
