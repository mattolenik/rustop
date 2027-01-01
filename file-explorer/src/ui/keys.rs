//! The keys in their order. What a key does can change what the next one is for: a command opens a field or another
//! folder, an arrow moves what the next command is about. The commands are done before a frame is drawn, and what the
//! view and the fields do with their keys as it is drawn; so of the events that came together a frame gets only those
//! that are for the same thing, and the next frame the rest. This is done before egui sees them.
//!
//! And the keys typed for a name whose field is not there yet. Tab asks for the next item's name while a job still
//! gives the first; New folder's name is typed before the folder is made and listed; a field that is drawn has the
//! keyboard a frame later. One rule: **keys typed while a name's field is awaited are for exactly that field, that
//! path's in that pane at that place, and are handed to it or to nothing.**
//!
//! What is awaited is a value made as the wait begins (`Of`: what, in which pane and place, of which job), and the keys
//! held belong to it (`Awaited`). Each frame `App::stands` says of that value alone how things are: it is still on its
//! way, it has the keyboard, or anything else. The keys are handed on in one place, `App::hand_on`, while it has the
//! keyboard; and dropped in one place, `App::drop_keys`, whatever else ended the wait: another field, no field,
//! another place or pane, too long, too many; or the user's own press, Escape or Ctrl+Q, which are never held. The
//! status row then says that what was typed is dropped, and the same thing is not waited for again. Whoever typed on
//! has not seen that yet: the rest of such a run of typing is dropped too, until a second without a key, a press, or
//! Escape.
//!
//! Three things can be awaited (`What`): a name's field (`Name`); the field of what a job is still making (`Made`,
//! which becomes `Name` once its path is known); and, after Enter, the end of the job that gives a name (`Given`). Keys
//! typed after Enter are not for a name: they are the view's again once the name is given, as they would have been a
//! moment later, and that same name's field's if it is refused.
//!
//! What holds on every path, each with its test in `ui/tests/keys.rs`:
//! 1. Each event comes to a frame once, in the order it came in, or is dropped and never comes.
//! 2. A key is a command or a field's, never both: one that waited is handed to the field or, after Enter, to the
//!    view, and to nothing else.
//! 3. What is held is bounded: `MOST` events, and `NAME_WITHIN` for a job and again for the field after it. (The time
//!    under a sheet or a menu does not count: nothing is typed for a name there.)
//! 4. No key typed for a name becomes a command, or a part of another name.
//! 5. No key is swallowed unless it was typed into a wait, or in the run of typing of which a part was dropped; and
//!    the status row says so.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, Popup};

use super::{App, FAILED, jobs, rename, sidebar, title};
use crate::cmd::{self, Cmd};
use crate::pane::{Pane, View};
use crate::place::Place;

#[derive(Default)]
pub struct Keys {
    /// What came behind the last frame's: the next frame's first.
    pub(super) held: Vec<Event>,
    /// The name that keys wait for, and those keys.
    pub(super) for_name: Wait,
    /// How long that has been awaited. It outlives the wait: what did not come is not waited for again.
    pub(super) clock: Option<Clock>,
    /// So many events were left for a frame that has not been drawn: a hidden window has none, and gets them again.
    left: usize,
    /// For a test: the jobs that give names are not started, but kept here (how many there were, and those that
    /// wait: their number, from, to), to be ended as the test likes.
    #[cfg(test)]
    pub(super) standin: Option<(u64, Vec<(u64, PathBuf, PathBuf)>)>,
}

/// A job is waited for so long at the most, which may be on a mount that hangs; and then its field as long.
const NAME_WITHIN: Duration = Duration::from_secs(5);
/// What is typed on after keys were dropped is dropped too, until so long nothing is typed.
const PAUSE: Duration = Duration::from_secs(1);
/// So many events wait at the most: more than anybody types for a name before it is there.
const MOST: usize = 256;

/// What keys wait for.
#[derive(Clone, PartialEq)]
enum What {
    /// The field of this item's name, or this bookmark's: the next one's after Tab, what was just made, or one that
    /// is drawn and has the keyboard in a moment.
    Name(PathBuf),
    /// The field of what a job is making in the folder shown, whose path is not known before it has ended.
    Made,
    /// The end of the job that gives this item its name, after Enter. Then the keys are the view's again; or this
    /// name's field's, if it was refused.
    Given(PathBuf),
}

/// What is awaited, as it was when the wait began: nothing else gets the keys.
#[derive(Clone, PartialEq)]
struct Of {
    what: What,
    /// The pane it is in, which had the focus, and the place that showed; none: the sidebar.
    at: Option<(u64, Place)>,
    /// The job it comes of, if one does.
    job: Option<u64>,
}

/// A wait, and the keys typed into it.
struct Awaited {
    of: Of,
    keys: Vec<Event>,
}

/// The wait there is, if there is one.
#[derive(Default)]
pub(super) struct Wait(Option<Awaited>);

impl Wait {
    /// How many events it holds.
    pub(super) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |wait| wait.keys.len())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// How long something has been awaited, and what came of that.
pub(super) struct Clock {
    of: Of,
    /// Since when: the job, and once that has ended (`ended`) the field after it.
    pub(super) since: Instant,
    ended: bool,
    /// Since when a sheet or a menu lies over the window: that time does not count.
    pub(super) over: Option<Instant>,
    /// The wait ended without its field, so there is none for this again; and whether because it took too long.
    spent: bool,
    late: bool,
    /// When a key was dropped last; and the run of typing that was dropped is over: what is typed now is as ever.
    pub(super) dropped: Option<Instant>,
    free: bool,
    /// What the status row is to say at the first key dropped, and what it was told of a job that took too long.
    line: Option<String>,
    told: Option<String>,
}

/// How things are for what is awaited.
#[derive(Clone, Copy, PartialEq)]
enum Stands {
    /// Still on its way; `field`: its field is there, and has the keyboard in a moment.
    Waits { field: bool },
    /// It has the keyboard.
    Has,
    /// It does not come, or not where it was awaited.
    Ended,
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
    // A button of the pointer among them so far, and whether it was let go last.
    let mut button = None;
    for (n, event) in events.iter().enumerate() {
        // A click is made with Ctrl and Shift as they are at its frame's end: what changes them after it is the next
        // frame's. And two clicks are two frames': egui knows of one a frame.
        match event {
            Event::ModifiersChanged(_) if button.is_some() => return n,
            Event::PointerButton { pressed: true, .. } if button == Some(false) => return n,
            Event::PointerButton { pressed, .. } => button = Some(*pressed),
            _ => {}
        }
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

/// A key that is let go.
fn let_go(event: &Event) -> bool {
    matches!(event, Event::Key { pressed: false, .. })
}

/// egui lets a text field keep these only from the frame after the one it got the keyboard in.
fn moves(event: &Event) -> bool {
    matches!(event, Event::Key { key: Key::Tab | Key::Escape | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight, pressed: true, .. })
}

impl App {
    /// Leaves in `events` what the next frame is to have, and keeps the rest.
    pub(super) fn in_order(&mut self, events: &mut Vec<Event>) {
        // What was left last time and not drawn is older than what was held then, and than what waits for a name.
        let again = self.keys.left.min(events.len());
        let mut all: Vec<Event> = events.drain(..again).collect();
        all.append(&mut self.keys.held);
        all.append(events);
        self.keys.left = 0;
        all = self.for_name(all, again);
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

    /// A sheet, a menu or Quick Look has the keys: no name's field can have the keyboard.
    fn over(&self) -> bool {
        self.sheet.is_some() || self.quick.is_some() || Popup::is_any_open(&self.ctx)
    }

    /// Takes out of the events those that wait for a name, and puts before the others what is handed on. The first
    /// `again` of them a frame had that was not drawn.
    fn for_name(&mut self, mut all: Vec<Event>, again: usize) -> Vec<Event> {
        let over = self.over();
        self.tick(over);
        // They are the sheet's or the menu's. What waits does so on, and is looked at once that is gone.
        if over {
            return all;
        }
        let mut wait = self.keys.for_name.0.take();
        // Handed on to a frame that was not drawn, they are the first that wait again.
        if let Some(wait) = &mut wait {
            let mut came = all.split_off(again);
            let (back, others): (Vec<Event>, Vec<Event>) = all.into_iter().partition(of_keyboard);
            wait.keys.splice(0..0, back);
            all = others;
            all.append(&mut came);
        }
        let mut first = Vec::new();
        if let Some(awaited) = wait.take() {
            match self.fate(&awaited.of) {
                Stands::Waits { .. } => wait = Some(awaited),
                Stands::Has => (first, wait) = self.hand_on(awaited, &all),
                Stands::Ended => {
                    // Still on its way, it is its job that took too long.
                    let waits = matches!(self.stands(&awaited.of), Stands::Waits { .. });
                    self.keys.clock.iter_mut().for_each(|clock| clock.late = waits && !clock.ended && clock.of.job.is_some());
                    first = self.drop_keys(awaited.keys);
                }
            }
        }
        // A wait begins: not for what did not come before, nor in a run of typing that is being dropped.
        if wait.is_none()
            && !self.dropping()
            && let Some(of) = self.awaits()
        {
            let known = self.keys.clock.as_ref().is_some_and(|clock| clock.of == of || of.job.is_some() && clock.of.job == of.job);
            if !known {
                self.keys.clock = Some(Clock { of: of.clone(), since: Instant::now(), ended: false, over: None, spent: false, late: false, dropped: None, free: false, line: None, told: None });
            }
            if self.keys.clock.as_ref().is_some_and(|clock| !clock.spent) {
                wait = Some(Awaited { of, keys: Vec::new() });
            }
        }
        // Escape is the field's if that is there already; else it and Ctrl+Q are never held, and give up what was typed.
        let field = wait.as_ref().is_some_and(|wait| self.stands(&wait.of) == Stands::Waits { field: true });
        let gives_up = |event: &Event| match event {
            // By a press the user turns to something else; and a key pressed as the window loses the keyboard is let
            // go where this one does not hear of it.
            Event::PointerButton { pressed: true, .. } | Event::WindowFocused(false) => true,
            Event::Key { key, pressed: true, modifiers, .. } => !field && matches!(cmd::for_key(*key, *modifiers), Some(Cmd::Escape | Cmd::Quit)),
            _ => false,
        };
        for event in all {
            if gives_up(&event) {
                if let Some(awaited) = wait.take() {
                    first.append(&mut self.drop_keys(awaited.keys));
                }
                // What is typed from here on is for what the user has turned to.
                self.keys.clock.iter_mut().for_each(|clock| clock.free = true);
                first.push(event);
            } else if !of_keyboard(&event) {
                first.push(event);
            } else if let Event::Key { key, pressed: false, .. } = &event {
                // Behind its press if that waits; else egui has seen the press, and would take the key for held.
                let waits = |held: &Event| matches!(held, Event::Key { key: other, pressed: true, .. } if other == key);
                match &mut wait {
                    Some(wait) if wait.keys.iter().any(waits) => wait.keys.push(event),
                    _ => first.push(event),
                }
            } else if let Some(wait) = &mut wait {
                wait.keys.push(event);
            } else if self.dropping() {
                self.dropped_one();
            } else {
                first.push(event);
            }
        }
        if let Some(awaited) = wait.take_if(|wait| wait.keys.len() > MOST) {
            first.append(&mut self.drop_keys(awaited.keys));
        }
        self.keys.for_name.0 = wait;
        first
    }

    /// The one place where keys that waited are handed on: what they waited for has the keyboard. A field gets a
    /// frame's part of them at a time, and only while it has the keyboard. The key that gives the name or gives it up
    /// is the last that is the field's: what was typed behind it is for what comes then, and is in the order again.
    /// The answer is what this frame gets, and the wait if keys are left in it.
    fn hand_on(&mut self, mut awaited: Awaited, came: &[Event]) -> (Vec<Event>, Option<Awaited>) {
        // After Enter the view has them, as it would have had them a moment later.
        if !self.ctx.text_edit_focused() {
            return (awaited.keys, None);
        }
        if rename::keyboard_is_new(&self.ctx) && awaited.keys.iter().chain(came).any(moves) {
            return (Vec::new(), Some(awaited));
        }
        let to = Keyboard { held: true, typing: true, over: false, columns: false };
        let part = self.ctx.input(|i| first_part(&awaited.keys, to, |key| i.keys_down.contains(&key)));
        let mut now: Vec<Event> = awaited.keys.drain(..part).collect();
        let last = |event: &Event| matches!(event, Event::Key { key: Key::Enter | Key::Tab | Key::Escape, pressed: true, .. });
        if now.iter().any(last) || awaited.keys.is_empty() {
            now.append(&mut awaited.keys);
            return (now, None);
        }
        (now, Some(awaited))
    }

    /// The one place where keys that waited are dropped, and their wait ends: what they were typed for does not get
    /// them, and nothing else does. The status row says so. There is no wait for the same again; and whoever types on
    /// has not seen it yet, so the rest of that run of typing is dropped too (`dropping`). The answer is the keys let
    /// go among them, which egui may as well have.
    fn drop_keys(&mut self, keys: Vec<Event>) -> Vec<Event> {
        let (let_go, typed): (Vec<Event>, Vec<Event>) = keys.into_iter().partition(let_go);
        let home = &self.roots.home;
        let Some(clock) = &mut self.keys.clock else { return let_go };
        clock.line = Some(match &clock.of.what {
            _ if clock.late => format!("“{}” does not answer: what was typed is dropped", title(self.tabs.pane().place(), home)),
            What::Name(path) => format!("What was typed for the name of “{}” is dropped", jobs::shown(path)),
            What::Made => "What was typed for the new name is dropped".into(),
            What::Given(path) => format!("What was typed while “{}” was renamed is dropped", jobs::shown(path)),
        });
        // (Of a job that still hangs nothing is seen: there the first that is typed is dropped whenever it comes.)
        (clock.spent, clock.free) = (true, false);
        clock.dropped = (!clock.late).then(Instant::now);
        if !typed.is_empty() {
            self.dropped_one();
        }
        let_go
    }

    /// A key typed for a name was dropped: the status row says so, once.
    fn dropped_one(&mut self) {
        let Some(clock) = &mut self.keys.clock else { return };
        clock.dropped = Some(Instant::now());
        let Some(line) = clock.line.take() else { return };
        let late = clock.late;
        // After what was said of why: "“sub” is gone".
        match self.said.as_ref().map(|(said, _)| said.clone()) {
            Some(said) if !said.ends_with(&line) => self.say(format!("{said} · {line}")),
            _ => self.say(line),
        }
        self.news = FAILED;
        if let (true, Some(clock)) = (late, &mut self.keys.clock) {
            clock.told = self.said.as_ref().map(|(said, _)| said.clone());
        }
    }

    /// Whether what is typed now is dropped: it goes on from what was typed for a name that did not come.
    fn dropping(&self) -> bool {
        self.keys.clock.as_ref().is_some_and(|clock| clock.spent && !clock.free)
    }

    /// Once a frame: the clock of what is, or was, awaited.
    fn tick(&mut self, over: bool) {
        let Some(mut clock) = self.keys.clock.take() else { return };
        let now = Instant::now();
        match (over, clock.over) {
            (true, None) => clock.over = Some(now),
            (false, Some(since)) => (clock.since, clock.over) = (clock.since + since.elapsed(), None),
            _ => {}
        }
        // The job has ended: its field, if one comes of it, has as long again.
        if !clock.ended && clock.of.job.is_some_and(|job| !self.gives_a_name(job)) {
            (clock.ended, clock.since, clock.late) = (true, now, false);
            clock.over = clock.over.map(|_| now);
            clock.dropped = clock.dropped.or(clock.spent.then_some(now));
            // It has answered after all.
            if let Some(told) = clock.told.take() {
                self.said.take_if(|(said, _)| *said == told);
            }
        }
        // The run ends with a pause; and where the field has the keyboard after all.
        clock.free |= clock.dropped.is_some_and(|last| last.elapsed() >= PAUSE) || clock.spent && self.stands(&clock.of) == Stands::Has;
        // It goes with its job, and not before: a job that hangs is waited for once.
        let hangs = clock.of.job.is_some() && !clock.ended;
        let run = clock.spent && !clock.free;
        if self.keys.for_name.0.is_some() || hangs || run || self.awaits().is_some_and(|of| of == clock.of) {
            self.keys.clock = Some(clock);
        }
    }

    /// Whether a job still gives a name, or makes what is then named: in any tab.
    fn gives_a_name(&self, job: u64) -> bool {
        let names = |pane: &Pane| pane.all().any(|part| part.renaming.as_ref().is_some_and(|name| name.job == Some(job)));
        (0..self.tabs.len()).any(|tab| self.tabs.tab(tab).panes.iter().any(names)) || self.jobs.iter().any(|row| row.job.id == job && row.names())
    }

    /// What was being made has this path: its field is the one awaited from now on.
    pub(super) fn made(&mut self, path: &Path) {
        let becomes = |of: &mut Of| {
            if of.what == What::Made && of.at.as_ref().is_some_and(|(_, place)| place.folder() == path.parent()) {
                of.what = What::Name(path.to_owned());
            }
        };
        self.keys.for_name.0.iter_mut().for_each(|wait| becomes(&mut wait.of));
        self.keys.clock.iter_mut().for_each(|clock| becomes(&mut clock.of));
    }

    /// What keys typed now would wait for, if no field has the keyboard: the name that a job gives in the pane with
    /// the focus, after which its field may be there again or the next one's; a field that is about to have the
    /// keyboard, which nothing else has; or what is to be named and is being made in the folder shown.
    fn awaits(&self) -> Option<Of> {
        if self.ctx.text_edit_focused() {
            return None;
        }
        let free = self.ctx.memory(|m| m.focused().is_none());
        let pane = self.tabs.pane();
        let at = Some((pane.id(), pane.place().clone()));
        if let Some(name) = &pane.renaming {
            if name.job.is_some() {
                let what = name.then.clone().map_or_else(|| What::Given(name.path.clone()), What::Name);
                return Some(Of { what, at, job: name.job });
            }
            if free && (name.fresh || name.covered) && pane.entries().iter().any(|e| e.path == name.path) {
                return Some(Of { what: What::Name(name.path.clone()), at, job: None });
            }
        }
        if !free {
            return None;
        }
        if let Some(name) = self.sidebar.renaming.as_ref().filter(|name| name.fresh || name.covered) {
            return Some(Of { what: What::Name(name.path.clone()), at: None, job: None });
        }
        // (A folder that is filled first is named when that is done, which can take long.)
        let here = |folder: Option<&Path>| folder.is_some() && folder == pane.place().folder();
        if let Some((path, _)) = self.to_rename.as_ref().filter(|(path, _)| here(path.parent())) {
            return Some(Of { what: What::Name(path.clone()), at, job: None });
        }
        let row = self.jobs.iter().find(|row| row.names() && row.fill.is_empty() && here(row.makes_in.as_deref()))?;
        Some(Of { what: What::Made, at, job: Some(row.job.id) })
    }

    /// How things are for what is awaited: by that value alone, whatever else there is by now.
    fn stands(&self, of: &Of) -> Stands {
        let waits = Stands::Waits { field: false };
        let pane = self.tabs.pane();
        // Where it was awaited: the pane with the focus, at the place it showed.
        if of.at.as_ref().is_some_and(|(id, place)| pane.id() != *id || pane.place() != place) {
            return Stands::Ended;
        }
        let (name, field) = match &of.at {
            Some((id, _)) => (pane.renaming.as_ref(), rename::id(*id)),
            None => (self.sidebar.renaming.as_ref(), sidebar::field_id()),
        };
        let focused = self.ctx.memory(|m| m.focused());
        let free = focused.is_none();
        let here = |path: &Path| of.at.as_ref().is_some_and(|(_, place)| place.folder() == path.parent());
        match (&of.what, name) {
            // The job still runs: the one that this began with, for the same next name.
            (What::Name(next), Some(name)) if name.job.is_some() && name.job == of.job && name.then.as_ref() == Some(next) => waits,
            (What::Given(path), Some(name)) if name.job.is_some() && name.job == of.job && name.path == *path => waits,
            // Its field is there.
            (What::Name(path) | What::Given(path), Some(name)) if name.job.is_none() && name.path == *path => match () {
                _ if focused == Some(field) => Stands::Has,
                _ if free && (name.fresh || name.covered) => Stands::Waits { field: true },
                _ => Stands::Ended,
            },
            // Given, and nothing else has the keyboard.
            (What::Given(_), None) if free => Stands::Has,
            // Made, and not listed yet.
            (What::Name(path), None) if free && self.to_rename.as_ref().is_some_and(|(made, _)| made == path) => waits,
            (What::Made, None) if free && self.to_rename.as_ref().is_some_and(|(made, _)| here(made)) => waits,
            (What::Made, None) if free && self.jobs.iter().any(|row| of.job == Some(row.job.id) && row.names()) => waits,
            // Another name's field, none, or something else with the keyboard.
            _ => Stands::Ended,
        }
    }

    /// The same, and that it is awaited no longer than it may be.
    fn fate(&self, of: &Of) -> Stands {
        let late = self.keys.clock.as_ref().is_some_and(|clock| clock.since.elapsed() >= NAME_WITHIN);
        match self.stands(of) {
            Stands::Waits { .. } if late => Stands::Ended,
            stands => stands,
        }
    }

    /// When it is to be said that the name does not come, if keys wait for it.
    pub(super) fn name_due(&self) -> Option<Duration> {
        let clock = self.keys.clock.as_ref().filter(|clock| !self.keys.for_name.is_empty() && clock.over.is_none())?;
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
        let ready = |wait: &Awaited| !wait.keys.is_empty() && !self.over() && !matches!(self.fate(&wait.of), Stands::Waits { .. });
        !self.keys.held.is_empty() || self.keys.for_name.0.as_ref().is_some_and(ready)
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
        let pointer = |pressed| Event::PointerButton { pos: Default::default(), button: eframe::egui::PointerButton::Primary, pressed, modifiers: NONE };
        let (press, release, mods) = (|| pointer(true), || pointer(false), Event::ModifiersChanged);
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
            // A click is made with the keys that were held then, and each click is one.
            (vec![mods(CTRL), press(), release(), mods(NONE)], view, vec![3, 1]),
            (vec![press(), release(), mods(CTRL), press(), release()], view, vec![2, 3]),
            (vec![press(), release(), press(), release()], view, vec![2, 2]),
            (vec![press(), Event::PointerMoved(Default::default()), release()], view, vec![3]),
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
