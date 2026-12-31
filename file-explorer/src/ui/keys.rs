//! The keys in their order. What a key does can change what the next one is for: a command opens a field or another
//! folder, an arrow moves what the next command is about. The commands are done before a frame is drawn, and what the
//! view and the fields do with their keys as it is drawn; so of the events that came together a frame gets only those
//! that are for the same thing, and the next frame the rest. This is done before egui sees them.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, Popup};

use super::{App, FAILED, rename, title};
use crate::cmd::{self, Cmd};
use crate::pane::{Renaming, View};

#[derive(Default)]
pub struct Keys {
    /// What came behind the last frame's: the next frame's first.
    pub(super) held: Vec<Event>,
    /// Typed while a name was on its way to its item, or its field on its way to the keyboard: for what comes after that.
    pub(super) for_name: Vec<Event>,
    /// While a job is waited for.
    pub(super) clock: Option<Clock>,
    /// They are for the name of something still to be made.
    made: bool,
    /// So many events were left for a frame that has not been drawn: a hidden window has none, and gets them again.
    left: usize,
}

/// The keys wait so long for a job at the most, which may be on a mount that hangs.
const NAME_WITHIN: Duration = Duration::from_secs(5);
/// After that what is still typed for the name is dropped, until so long nothing is typed.
const PAUSE: Duration = Duration::from_secs(1);

/// How long a job has been waited for, and what came of it.
pub(super) struct Clock {
    pub(super) since: Instant,
    /// When a key was dropped last, since the job took too long.
    pub(super) dropped: Option<Instant>,
    /// The keys are commands again, though it still runs.
    free: bool,
    /// What the status row was told of it.
    told: Option<String>,
}

/// What the keys wait for.
#[derive(Clone, Copy, PartialEq)]
enum Wait {
    /// A field that is there, and has the keyboard in a moment.
    Field,
    /// The job that gives the name in a field.
    Job,
    /// Something new, whose name is then typed.
    Made,
}

/// Who has the keyboard as a frame begins.
#[derive(Clone, Copy, Default)]
struct Keyboard {
    /// A widget; and whether it is a text field.
    held: bool,
    typing: bool,
    /// A menu or a sheet is open.
    over: bool,
    columns: bool,
}

/// Whether what follows this key may be for something else than the key was: it is a command, gives the keyboard away,
/// or is an answer. (A key held down answers and commands nothing more.)
fn turns(key: Key, mods: Modifiers, to: Keyboard) -> bool {
    use Key::*;
    let arrow = matches!(key, ArrowLeft | ArrowRight | ArrowUp | ArrowDown);
    if matches!(key, Enter | Tab | Escape) || to.over && (arrow || !to.typing) {
        return true;
    }
    let theirs = to.held && cmd::for_widget(key, mods, to.typing);
    !theirs && cmd::for_key(key, mods).is_some()
        || !to.typing && (key == Space || to.columns && mods.is_none() && matches!(key, ArrowLeft | ArrowRight))
}

/// What an event is to the order.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Goes with whatever is around it.
    Any,
    /// Moves, selects or types: as many of them as there are.
    Typed,
    Pressed,
    /// Alone.
    Turn,
}

/// How many of the events, from the first, are for one frame. `down`: the keys that were held already.
fn first_part(events: &[Event], to: Keyboard, down: impl Fn(Key) -> bool) -> usize {
    let mut before = Part::Any;
    let mut own_text = false;
    let mut pressed = Vec::new(); // or let go, of the keys in `events`: the last counts
    for (n, event) in events.iter().enumerate() {
        let part = match event {
            Event::Key { key, pressed: is_down, modifiers, .. } => {
                let repeat = pressed.iter().rev().find(|(k, _)| k == key).map_or_else(|| down(*key), |(_, down)| *down);
                pressed.push((*key, *is_down));
                match () {
                    _ if !is_down => Part::Any,
                    _ if !repeat && turns(*key, *modifiers, to) => {
                        // These print as well, and that belongs to the key.
                        own_text = *key == Key::Space || modifiers.alt;
                        Part::Turn
                    }
                    // Only asked for now: the text comes when the worker has it.
                    _ if to.typing && cmd::for_key(*key, *modifiers) == Some(Cmd::Paste) => Part::Any,
                    _ => Part::Typed,
                }
            }
            Event::Text(_) if std::mem::take(&mut own_text) => Part::Any,
            // It begins a path, whose field has what follows.
            Event::Text(text) if !to.typing && !to.over && text.starts_with(['/', '~']) => Part::Turn,
            Event::Text(_) | Event::Paste(_) | Event::Ime(_) | Event::Copy | Event::Cut => Part::Typed,
            Event::PointerButton { .. } => Part::Pressed,
            _ => Part::Any,
        };
        if part != Part::Any {
            if before != Part::Any && (part != before || part == Part::Turn) {
                return n;
            }
            before = part;
        }
    }
    events.len()
}

/// Of the keyboard: what is held while a name is on its way. (A key let go too, or egui would take the key for held.)
fn of_keyboard(event: &Event) -> bool {
    matches!(event, Event::Key { .. } | Event::Text(_) | Event::Paste(_) | Event::Ime(_))
}

impl App {
    /// Leaves in `events` what the next frame is to have, and keeps the rest.
    pub(super) fn in_order(&mut self, events: &mut Vec<Event>) {
        // What was left last time and not drawn is older than what was held then.
        let mut all: Vec<Event> = events.drain(..self.keys.left.min(events.len())).collect();
        all.append(&mut self.keys.held);
        all.append(events);
        all = self.for_name(all);
        self.keys.left = 0;
        // egui lets a text field keep these only from the frame after the one it got the keyboard in.
        let moves = |event: &Event| matches!(event, Event::Key { key: Key::Tab | Key::Escape | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight, pressed: true, .. });
        if self.ctx.text_edit_focused() && rename::keyboard_is_new(&self.ctx) && all.iter().any(moves) {
            self.keys.held = all;
            return;
        }
        let to = Keyboard {
            held: self.ctx.memory(|m| m.focused().is_some()),
            typing: self.ctx.text_edit_focused(),
            over: self.sheet.is_some() || Popup::is_any_open(&self.ctx),
            columns: self.tabs.pane().view == View::Columns,
        };
        let part = self.ctx.input(|i| first_part(&all, to, |key| i.keys_down.contains(&key)));
        self.keys.held = all.split_off(part);
        self.keys.left = all.len();
        *events = all;
    }

    /// A frame is drawn with what was left for it.
    pub(super) fn keys_drawn(&mut self) {
        self.keys.left = 0;
    }

    /// Takes out of the events those that wait for a name, or puts them back before the others once it is there. What
    /// was typed for a name that does not come is dropped: it was meant as no command.
    fn for_name(&mut self, all: Vec<Event>) -> Vec<Event> {
        let wait = self.name_on_its_way();
        let job = matches!(wait, Some(Wait::Job | Wait::Made));
        if !job && let Some(Clock { told: Some(told), .. }) = self.keys.clock.take() {
            // It has answered after all.
            self.said.take_if(|(said, _)| *said == told);
        }
        // By a press the user turns to something else, and by Escape or Ctrl+Q gives up what was typed.
        let leaves = |event: &Event| match event {
            Event::PointerButton { pressed: true, .. } => true,
            Event::Key { key, pressed: true, modifiers, .. } => job && matches!(cmd::for_key(*key, *modifiers), Some(Cmd::Escape | Cmd::Quit)),
            _ => false,
        };
        let left = all.iter().rposition(leaves);
        // What was to be made is not there, or is not to be named.
        let lost = wait.is_none() && self.sheet.is_none() && std::mem::take(&mut self.keys.made) && self.tabs.pane().renaming.is_none();
        self.keys.made |= wait == Some(Wait::Made);
        let mut others = if left.is_some() || lost { self.drop_typed() } else { Vec::new() };
        if wait.is_none() {
            if self.sheet.is_none() {
                others.append(&mut self.keys.for_name);
            }
            others.extend(all);
            return others;
        }
        let late = job && self.keys.clock.get_or_insert_with(|| Clock { since: Instant::now(), dropped: None, free: false, told: None }).since.elapsed() >= NAME_WITHIN;
        if late && !self.keys.for_name.is_empty() {
            others.append(&mut self.drop_typed());
            self.too_late();
        }
        for (n, event) in all.into_iter().enumerate() {
            let clock = self.keys.clock.as_mut().filter(|_| late);
            if leaves(&event) {
                clock.into_iter().for_each(|clock| clock.free = true);
                others.push(event);
            } else if !of_keyboard(&event) {
                others.push(event);
            } else if let Event::Key { key, pressed: false, .. } = &event {
                // Behind its press if that waits; else egui has seen the press, and would take the key for held.
                let waits = self.keys.for_name.iter().any(|held| matches!(held, Event::Key { key: other, pressed: true, .. } if other == key));
                if waits { self.keys.for_name.push(event) } else { others.push(event) }
            } else if left.is_some_and(|left| n < left) {
                // Given up.
            } else if let Some(clock) = clock {
                clock.free |= clock.dropped.is_some_and(|last| last.elapsed() >= PAUSE);
                if clock.free { others.push(event) } else { self.too_late() }
            } else {
                self.keys.for_name.push(event);
            }
        }
        others
    }

    /// Forgets what was typed for a name. The answer is the keys let go among that: egui may have seen them pressed.
    fn drop_typed(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.keys.for_name).into_iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).collect()
    }

    /// A key was dropped since the job takes too long: that is said, once.
    fn too_late(&mut self) {
        let Some(clock) = &mut self.keys.clock else { return };
        clock.dropped = Some(Instant::now());
        if clock.told.is_some() {
            return;
        }
        let folder = title(self.tabs.pane().place(), &self.roots.home);
        self.say(format!("“{folder}” does not answer: what was typed is dropped"));
        self.news = FAILED;
        if let Some(clock) = &mut self.keys.clock {
            clock.told = self.said.as_ref().map(|(said, _)| said.clone());
        }
    }

    /// Whether the keys wait for a name: a job gives it, after which its field may be there again or the next one's; or
    /// its field is about to have the keyboard, which nothing else has; or what is to be named is being made in the
    /// folder shown.
    fn name_on_its_way(&self) -> Option<Wait> {
        if self.sheet.is_some() || self.quick.is_some() || self.ctx.text_edit_focused() || Popup::is_any_open(&self.ctx) {
            return None;
        }
        let free = self.ctx.memory(|m| m.focused().is_none());
        let soon = |name: &Renaming| free && (name.fresh || name.covered);
        let pane = self.tabs.pane();
        if pane.renaming.as_ref().is_some_and(|name| name.job.is_some()) {
            return Some(Wait::Job);
        }
        let item = pane.renaming.as_ref().is_some_and(|name| soon(name) && pane.entries().iter().any(|e| e.path == name.path));
        if item || self.sidebar.renaming.as_ref().is_some_and(soon) {
            return Some(Wait::Field);
        }
        // (A folder that is filled first is named when that is done, which can take long.)
        let here = |folder: Option<&Path>| folder.is_some() && folder == pane.place().folder();
        let made = self.to_rename.as_ref().is_some_and(|(path, _)| here(path.parent())) || self.jobs.iter().any(|row| row.names() && row.fill.is_empty() && here(row.makes_in.as_deref()));
        (free && made).then_some(Wait::Made)
    }

    /// When it is to be said that the name does not come, if keys wait for it.
    pub(super) fn name_due(&self) -> Option<Duration> {
        let clock = self.keys.clock.as_ref().filter(|_| !self.keys.for_name.is_empty())?;
        Some(NAME_WITHIN.saturating_sub(clock.since.elapsed()))
    }

    /// The field of a name that is given, or left as it was, lets go of the keyboard at once: egui would leave it that
    /// for one more frame, and the keys in it would be nobody's.
    pub(super) fn leave_given_names(&mut self) {
        let Some(field) = self.ctx.memory(|m| m.focused()) else { return };
        // (A new name in the same field has it from the frame on that selects the name.)
        if self.name_of(field).is_some_and(|name| name.as_ref().is_none_or(|name| name.job.is_some() || name.fresh)) {
            self.ctx.memory_mut(|m| m.surrender_focus(field));
        }
    }

    /// Whether there are keys for the next frame, which is then to come at once.
    pub(super) fn keys_left(&self) -> bool {
        !self.keys.held.is_empty() || !self.keys.for_name.is_empty() && self.sheet.is_none() && self.name_on_its_way().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn text(text: &str) -> Event {
        Event::Text(text.into())
    }

    /// The events in the parts that they come to the frames in, if the keyboard stays where it is.
    fn parts(events: Vec<Event>, to: Keyboard) -> Vec<usize> {
        let (mut rest, mut parts) = (&events[..], Vec::new());
        while !rest.is_empty() {
            let part = first_part(rest, to, |_| false);
            parts.push(part);
            rest = &rest[part..];
        }
        parts
    }

    #[test]
    fn what_comes_together_is_taken_apart_where_one_may_change_what_the_next_is_for() {
        let view = Keyboard::default();
        let field = Keyboard { held: true, typing: true, ..view };
        let button = Keyboard { held: true, ..view };
        let menu = Keyboard { over: true, ..view };
        let columns = Keyboard { columns: true, ..view };
        let press = || Event::PointerButton { pos: Default::default(), button: eframe::egui::PointerButton::Primary, pressed: true, modifiers: NONE };
        for (events, to, want) in [
            // Arrows and letters are the view's, all of them; a command is alone, and so is what comes after it.
            (vec![key(Key::ArrowDown, NONE), key(Key::ArrowDown, NONE), key(Key::Delete, NONE)], view, vec![2, 1]),
            (vec![text("a"), text("b"), key(Key::Enter, NONE), text("c")], view, vec![2, 1, 1]),
            (vec![key(Key::A, CTRL), key(Key::Delete, NONE)], view, vec![1, 1]),
            (vec![key(Key::F2, NONE), text("b")], view, vec![1, 1]),
            // Space and its letter are one key.
            (vec![text("a"), key(Key::Space, NONE), text(" "), text("b")], view, vec![1, 2, 1]),
            (vec![key(Key::Num1, Modifiers::ALT), text("1"), text("b")], view, vec![2, 1]),
            // A field has all that it edits with; Enter, Tab and a command are apart.
            (vec![text("a"), key(Key::Backspace, NONE), key(Key::Delete, NONE), key(Key::Space, NONE), text(" ")], field, vec![5]),
            (vec![text("a"), key(Key::Enter, NONE), key(Key::Backspace, NONE)], field, vec![1, 1, 1]),
            (vec![text("a"), key(Key::Tab, NONE), text("b"), key(Key::F5, NONE)], field, vec![1, 1, 1, 1]),
            (vec![text("/"), text("u")], field, vec![2]),
            // A `/` in the view begins a path.
            (vec![text("/"), text("u")], view, vec![1, 1]),
            // A button is pressed by Enter and Space; Tab goes on from it.
            (vec![key(Key::Tab, NONE), key(Key::Space, NONE), text(" "), key(Key::ArrowDown, NONE)], button, vec![1, 2, 1]),
            // A menu goes one step a frame.
            (vec![key(Key::ArrowDown, NONE), key(Key::ArrowDown, NONE), key(Key::Enter, NONE)], menu, vec![1, 1, 1]),
            (vec![key(Key::ArrowRight, NONE), key(Key::ArrowDown, NONE)], columns, vec![1, 1]),
            (vec![key(Key::ArrowRight, NONE), key(Key::ArrowDown, NONE)], view, vec![2]),
            // The pointer has its turn too.
            (vec![press(), key(Key::Delete, NONE)], view, vec![1, 1]),
            (vec![key(Key::ArrowDown, NONE), Event::PointerMoved(Default::default()), press()], view, vec![2, 1]),
        ] {
            let said = format!("{events:?}");
            assert_eq!(parts(events, to), want, "{said}");
        }
        // One that is held down commands nothing, and is no turn.
        let held = [key(Key::ArrowDown, NONE), key(Key::Delete, NONE), key(Key::ArrowDown, NONE)];
        assert_eq!(first_part(&held, view, |key| key == Key::Delete), 3);
        let twice = [key(Key::Delete, NONE), key(Key::Delete, NONE), text("a")];
        assert_eq!(first_part(&twice, view, |_| false), 1);
    }
}
