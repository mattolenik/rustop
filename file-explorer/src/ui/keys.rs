//! The keys in their order. What a key does can change what the next one is for: a command opens a field or another
//! folder, an arrow moves what the next command is about. The commands are done before a frame is drawn, and what the
//! view and the fields do with their keys as it is drawn; so of the events that came together a frame gets only those
//! that are for the same thing, and the next frame the rest. This is done before egui sees them.
//!
//! And whose the keys are while a name is asked for or typed. That is a mode of the window, **naming** (`Naming`),
//! with its entries and its exits in one place each:
//!
//! - **It begins** (`App::entry`) when a name is asked for or being typed: a name's field has the keyboard (F2, a
//!   click into it, a bookmark's), or is drawn and has it in a moment, or what is to be named is still being made
//!   (New folder and New file, with a selection too: the folder is filled first).
//! - **While naming there is one name the keys are for** (`Naming::of`: a path or a thing being made, in a pane and
//!   place), **or none.** A key goes to that name's field if the field has the keyboard; it is held while the field
//!   is still awaited (five seconds, `MOST` events); else it is dropped. It never becomes a command, and never goes
//!   to another name's field.
//! - **Tab and Shift+Tab change which name the keys are for**, whatever becomes of the name just given
//!   (`App::turned`): the next item's if there is one and the name was accepted, else none, though the refused
//!   field still shows and has the keyboard.
//! - **If the field the keys are for goes away** (its item is removed, its job refused or too slow, another place
//!   is shown) **they are for none from then on** (`App::nobody`, the one place where held keys are dropped). None
//!   stays none: once a key of a run of typing was dropped, no later one is handed on.
//! - **It ends** (`App::settle`, `App::turn_away`) with Enter in the field; with Escape, which also takes back what Tab
//!   asked for; with a press of the pointer; with a command of the user's own that leads away from the field; and,
//!   while the keys are nobody's, with a second without a key. Who typed nothing for the name loses nothing: then
//!   it ends at once when the name goes. (A job that still hangs is the exception: what is typed then is for its
//!   name whenever it comes, so the first run of it is dropped.)
//! - After Enter the keys are commands again, but wait in their order until the job that gives the name has ended
//!   (`What::Given`): then they are the view's, as a moment later, or that name's field's if it was refused.
//!
//! The status row says once that what was typed is dropped, and only when something was.
//!
//! What holds on every path, each with its test in `ui/tests/keys.rs`, and all of them in the chains at random there:
//! 1. Each event comes to a frame once, in the order it came in, or is dropped and never comes.
//! 2. A key is a command or a field's, never both.
//! 3. What is held is bounded: `MOST` events, and `NAME_WITHIN` for a job and again for the field after it. (The time
//!    under a sheet or a menu does not count: nothing is typed for a name there.)
//! 4. No key typed while naming becomes a command, or a part of another name.
//! 5. No key is swallowed unless it was typed while naming for a name that did not come, and the status row says so.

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
    /// The keyboard is naming, or commands wait behind a name that is being given.
    pub(super) for_name: Wait,
    /// How long the name that the keys are for has been awaited. It outlives the naming: what did not come is not
    /// waited for again.
    pub(super) clock: Option<Clock>,
    /// So many events were left for a frame that has not been drawn: a hidden window has none, and gets them again.
    left: usize,
    /// For a test: the jobs that give names are not started, but kept here (how many there were, and those that
    /// wait: their number, from, to), to be ended as the test likes.
    #[cfg(test)]
    pub(super) standin: Option<(u64, Vec<Standin>)>,
}

/// A job that a test keeps from starting: its number, from, to.
#[cfg(test)]
pub(super) type Standin = (u64, PathBuf, PathBuf);

/// A job is waited for so long at the most, which may be on a mount that hangs; and then its field as long.
const NAME_WITHIN: Duration = Duration::from_secs(5);
/// Keys that are nobody's are dropped until so long nothing is typed.
const PAUSE: Duration = Duration::from_secs(1);
/// So many events wait at the most: more than anybody types for a name before it is there.
const MOST: usize = 256;

/// What keys wait for.
#[derive(Clone, PartialEq)]
enum What {
    /// The field of this item's name, or this bookmark's.
    Name(PathBuf),
    /// The field of what a job is making in the folder shown, whose path is not known before it has ended.
    Made,
    /// The end of the job that gives this item its name, after Enter: no name's, but commands in waiting. Then they
    /// are the view's again; or this name's field's, if it was refused.
    Given(PathBuf),
}

/// The name the keys are for, as it was when they began to be: nothing else gets them.
#[derive(Clone, PartialEq)]
struct Of {
    what: What,
    /// The pane it is in and the place that showed; none: the sidebar.
    at: Option<(u64, Place)>,
    /// The job it comes of, if one does.
    job: Option<u64>,
}

/// The mode: a name is asked for or typed, and the keys are that name's or nobody's.
struct Naming {
    /// The name the keys are for. None: nobody's, and they are dropped; it stays so until this ends.
    of: Option<Of>,
    /// Held for it while its field is awaited.
    keys: Vec<Event>,
    /// A key has come since this began: only then is anything dropped when the name goes.
    typed: bool,
    /// What the frame before was given that may have ended this or changed whose the keys are: Enter, Tab, Escape or
    /// a command, in the field.
    turn: Option<Turn>,
    /// So many of that frame's events were handed on from `keys`.
    handed: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Turn {
    Enter,
    Tab,
    Escape,
    /// A command of the user's own, typed with the field before them: where it leads, the keys follow.
    Command,
}

/// The mode there is, if there is one.
#[derive(Default)]
pub(super) struct Wait(Option<Naming>);

impl Wait {
    /// How many events it holds.
    pub(super) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |naming| naming.keys.len())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// How long a name has been awaited, and what came of that.
pub(super) struct Clock {
    of: Of,
    /// Since when: the job, and once that has ended (`ended`) the field after it.
    pub(super) since: Instant,
    ended: bool,
    /// Since when a sheet or a menu lies over the window: that time does not count.
    pub(super) over: Option<Instant>,
    /// It did not come, or the user turned away: there is no waiting for this again; and whether because it took too long.
    spent: bool,
    late: bool,
    /// When a key was dropped last, or the keys became nobody's: the pause that ends the naming counts from here.
    pub(super) dropped: Option<Instant>,
    /// What the status row is to say at the first key dropped, and what it was told of a job that took too long.
    line: Option<String>,
    told: Option<String>,
}

impl Clock {
    fn new(of: Of) -> Clock {
        Clock { of, since: Instant::now(), ended: false, over: None, spent: false, late: false, dropped: None, line: None, told: None }
    }
}

/// How things are for the name the keys are for.
#[derive(Clone, Copy, PartialEq)]
enum Stands {
    /// Still on its way; `field`: its field is there, and has the keyboard in a moment.
    Waits { field: bool },
    /// It has the keyboard.
    Has,
    /// Its field is there, but waits for a click in it: the user has turned to something else.
    Rests,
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

/// What a key in a name's field may make of the naming. (Whether Enter or Tab gave the name is the field's to say:
/// `Keys::name_given`.)
fn turn_of(event: &Event) -> Option<Turn> {
    let Event::Key { key, pressed: true, repeat: false, modifiers, .. } = event else { return None };
    match key {
        Key::Escape => Some(Turn::Escape),
        _ if cmd::for_key(*key, *modifiers).is_some() && !cmd::for_widget(*key, *modifiers, true) => Some(Turn::Command),
        Key::Enter => Some(Turn::Enter),
        Key::Tab if modifiers.is_none() || *modifiers == Modifiers::SHIFT => Some(Turn::Tab),
        _ => None,
    }
}

impl Keys {
    /// A name's field gave its name, by Enter or a press (`step` 0) or by Tab, which goes on so far: said as it
    /// happens, before it is known what becomes of the name.
    pub(super) fn name_given(&mut self, step: isize) {
        if let Some(naming) = &mut self.for_name.0 {
            naming.turn = Some(if step == 0 { Turn::Enter } else { Turn::Tab });
        }
    }
}

impl App {
    /// Leaves in `events` what the next frame is to have, and keeps the rest.
    pub(super) fn in_order(&mut self, events: &mut Vec<Event>) {
        // What was left last time and not drawn is older than what was held then, and than what waits for a name.
        let again = self.keys.left.min(events.len());
        let mut all: Vec<Event> = events.drain(..again).collect();
        if let Some(naming) = self.keys.for_name.0.as_mut().filter(|_| again > 0) {
            // Nothing came of that frame: what was handed on for it waits again, and its keys have turned nothing.
            let back: Vec<Event> = all.drain(..naming.handed.min(again)).collect();
            naming.keys.splice(0..0, back);
            naming.turn = None;
        }
        all.append(&mut self.keys.held);
        all.append(events);
        self.keys.left = 0;
        all = self.for_name(all);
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
        // What this frame's keys make of the name is looked at as the next begins: it is not known before.
        let has = |of: &Of| !matches!(of.what, What::Given(_)) && self.stands(of) == Stands::Has;
        // (A bookmark's field says nothing of Enter and Tab: there it is the keys that say it.)
        let of = self.keys.for_name.0.as_ref().and_then(|naming| naming.of.as_ref()).filter(|of| has(of));
        let turn = all.iter().find_map(turn_of).filter(|turn| of.is_some_and(|of| of.at.is_none() || matches!(turn, Turn::Escape | Turn::Command)));
        if let Some(naming) = &mut self.keys.for_name.0 {
            naming.turn = turn;
        }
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

    /// Takes out of the events those that are a name's and not yet its field's, and puts before the others what is
    /// handed on.
    fn for_name(&mut self, all: Vec<Event>) -> Vec<Event> {
        let over = self.over();
        self.tick(over);
        // They are the sheet's or the menu's. The naming is as it was once that is gone.
        if over {
            return all;
        }
        let mut first = Vec::new();
        let mut mode = self.keys.for_name.0.take();
        if let Some(naming) = mode.take() {
            (first, mode) = self.settle(naming, &all);
        }
        // The one entry: a name is asked for or being typed. (Not for what did not come before, unless its field is
        // there after all.)
        if mode.is_none()
            && let Some(of) = self.entry()
        {
            let known = self.keys.clock.as_ref().is_some_and(|clock| clock.of == of || of.job.is_some() && clock.of.job == of.job);
            let spent = known && self.keys.clock.as_ref().is_some_and(|clock| clock.spent);
            if !spent || self.stands(&of) == Stands::Has {
                if !known || spent {
                    self.keys.clock = Some(Clock::new(of.clone()));
                }
                mode = Some(Naming { of: Some(of), keys: Vec::new(), typed: false, turn: None, handed: 0 });
            }
        }
        let stands = mode.as_ref().and_then(|naming| naming.of.as_ref()).map(|of| self.fate(of));
        // Escape is the field's if that is there; else it and Ctrl+Q are never held.
        let field = matches!(stands, Some(Stands::Has | Stands::Waits { field: true }));
        let leaves = |event: &Event| match event {
            // By a press the user turns to something else; and a key pressed as the window loses the keyboard is let
            // go where this one does not hear of it.
            Event::PointerButton { pressed: true, .. } | Event::WindowFocused(false) => true,
            Event::Key { key, pressed: true, modifiers, .. } => !field && matches!(cmd::for_key(*key, *modifiers), Some(Cmd::Escape | Cmd::Quit)),
            _ => false,
        };
        for event in all {
            if leaves(&event) {
                if let Some(naming) = mode.take() {
                    first.append(&mut self.turn_away(naming, matches!(event, Event::Key { .. })));
                }
                first.push(event);
            } else if !of_keyboard(&event) {
                first.push(event);
            } else if let Event::Key { key, pressed: false, .. } = &event {
                // Behind its press if that waits; else egui has seen the press, and would take the key for held.
                let waits = |held: &Event| matches!(held, Event::Key { key: other, pressed: true, .. } if other == key);
                match &mut mode {
                    Some(naming) if naming.keys.iter().any(waits) => naming.keys.push(event),
                    _ => first.push(event),
                }
            } else if let Some(naming) = &mut mode {
                naming.typed = true;
                match (&naming.of, stands) {
                    (None, _) => self.dropped_one(),
                    // Straight to its field, behind nothing that waits.
                    (Some(_), Some(Stands::Has)) if naming.keys.is_empty() => first.push(event),
                    _ => naming.keys.push(event),
                }
            } else {
                first.push(event);
            }
        }
        if let Some(naming) = mode.as_mut().filter(|naming| naming.keys.len() > MOST) {
            first.append(&mut self.nobody(naming, false));
        }
        self.keys.for_name.0 = mode;
        first
    }

    /// Once a frame while naming: what the last frame's keys made of the name, whether the name the keys are for is
    /// still on its way, there or gone, and whether the naming ends. The answer is what is handed on for this frame,
    /// and the mode as it is now.
    fn settle(&mut self, mut naming: Naming, came: &[Event]) -> (Vec<Event>, Option<Naming>) {
        let mut first = Vec::new();
        let turn = naming.turn.take();
        naming.handed = 0;
        // (The name given by Enter or Tab has its job by now, if it was accepted; and is told so where no key said it.)
        if let Some(of) = naming.of.clone().filter(|of| turn.is_some() || self.given(of).is_some()) {
            // (A bookmark's field that still has its name has not given it: out of view it only waits.)
            let turn = turn.filter(|turn| of.at.is_some() || !matches!(turn, Turn::Enter | Turn::Tab) || self.stands(&of) == Stands::Ended);
            match (turn, self.after(&of, turn == Some(Turn::Tab))) {
                // It ends with Enter, and with Escape, which also takes back what Tab asked for; and where a command
                // of the user's own has led away from the field.
                (Some(Turn::Enter), None) => return (naming.keys, None),
                (Some(Turn::Escape), _) => {
                    self.forget_next();
                    return (naming.keys, None);
                }
                (Some(Turn::Command), _) => {
                    if matches!(self.stands(&of), Stands::Ended | Stands::Rests) {
                        return (naming.keys, None);
                    }
                }
                // Tab, with no next name or a name that was refused.
                (Some(Turn::Tab), None) => {
                    naming.of = None;
                    first = self.nobody(&mut naming, false);
                }
                (_, Some(next)) => {
                    self.keys.clock = Some(Clock::new(next.clone()));
                    naming.of = Some(next);
                }
                (None, None) => {}
            }
        }
        if let Some(of) = &mut naming.of {
            self.follow(of);
            let of = of.clone();
            match self.fate(&of) {
                Stands::Waits { .. } => {}
                // The name waits for a click in it: the keys are for what the user has turned to.
                Stands::Rests if naming.keys.is_empty() => return (first, None),
                Stands::Has => {
                    let done;
                    (first, done) = self.hand_on(&mut naming, came);
                    if done {
                        return (first, None);
                    }
                }
                Stands::Rests | Stands::Ended => {
                    // Still on its way, it is its job that took too long.
                    let late = matches!(self.stands(&of), Stands::Waits { .. }) && self.keys.clock.as_ref().is_some_and(|clock| !clock.ended && clock.of.job.is_some());
                    first = self.nobody(&mut naming, late);
                }
            }
        }
        // The keys are nobody's: that ends when nothing was typed (nothing is swallowed then), or with a pause. While
        // a job still hangs, what is typed first is for its name whenever it comes.
        if naming.of.is_none() {
            let clock = self.keys.clock.as_ref();
            let hangs = clock.is_some_and(|clock| clock.late && !clock.ended);
            let dropped = clock.and_then(|clock| clock.dropped);
            if dropped.is_some_and(|at| at.elapsed() >= PAUSE) || !hangs && (!naming.typed || dropped.is_none()) {
                return (first, None);
            }
        }
        (first, Some(naming))
    }

    /// The one entry: the name that is asked for or being typed now, if one is and the keyboard is not naming yet. A
    /// name's field has the keyboard; or the name that a job gives in the pane with the focus was given with Enter;
    /// or a field is about to have the keyboard, which nothing else has; or what is to be named is being made in the
    /// folder shown, or filled first.
    fn entry(&self) -> Option<Of> {
        let focused = self.ctx.memory(|m| m.focused());
        if self.ctx.text_edit_focused() {
            if focused == Some(sidebar::field_id()) {
                return self.sidebar.renaming.as_ref().map(|name| Of { what: What::Name(name.path.clone()), at: None, job: None });
            }
            let part = self.tabs.shown().panes.iter().flat_map(Pane::all).find(|part| focused == Some(rename::id(part.id())))?;
            let name = part.renaming.as_ref().filter(|name| name.job.is_none())?;
            return Some(Of { what: What::Name(name.path.clone()), at: Some((part.id(), part.place().clone())), job: None });
        }
        let free = focused.is_none();
        let pane = self.tabs.pane();
        let at = Some((pane.id(), pane.place().clone()));
        if let Some(name) = &pane.renaming {
            if name.job.is_some() {
                return Some(Of { what: What::Given(name.path.clone()), at, job: name.job });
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
        let here = |folder: Option<&Path>| folder.is_some() && folder == pane.place().folder();
        if let Some((path, _)) = self.to_rename.as_ref().filter(|(path, _)| here(path.parent())) {
            return Some(Of { what: What::Name(path.clone()), at, job: None });
        }
        let row = self.jobs.iter().find(|row| row.names() && (here(row.makes_in.as_deref()) || here(row.filled.as_deref().and_then(Path::parent))))?;
        let what = row.filled.clone().map_or(What::Made, What::Name);
        Some(Of { what, at, job: Some(row.job.id) })
    }

    /// The name that an item's is given to by its job, if it has one: the field's own name is with the job.
    fn given<'a>(&'a self, of: &Of) -> Option<&'a crate::pane::Renaming> {
        let (What::Name(path), Some((id, _))) = (&of.what, &of.at) else { return None };
        self.part(*id)?.renaming.as_ref().filter(|name| name.path == *path && name.job.is_some() && name.job != of.job)
    }

    /// Whose the keys are after the name they were for was given, by what became of it. `tab`: with Tab, which asks
    /// for the next item's: that one's if the name was accepted and there is a next, else nobody's (None). With
    /// Enter: commands in waiting while a job gives the name (`What::Given`), else nothing (None).
    fn after(&self, of: &Of, tab: bool) -> Option<Of> {
        let (What::Name(path), Some((id, _))) = (&of.what, &of.at) else { return None };
        let at = of.at.clone();
        match self.part(*id)?.renaming.as_ref() {
            Some(name) if name.path == *path && name.job.is_some() => match &name.then {
                Some(next) => Some(Of { what: What::Name(next.clone()), at, job: name.job }),
                None if tab => None,
                None => Some(Of { what: What::Given(path.clone()), at, job: name.job }),
            },
            // Left as it was, and the next one's field is there already.
            Some(name) if tab && name.path != *path && name.job.is_none() => Some(Of { what: What::Name(name.path.clone()), at, job: None }),
            _ => None,
        }
    }

    /// The pane, or column of one, with this id in the tab shown.
    fn part(&self, id: u64) -> Option<&Pane> {
        self.tabs.shown().panes.iter().flat_map(Pane::all).find(|part| part.id() == id)
    }

    /// Escape: the item that Tab was to go on to is not gone on to.
    fn forget_next(&mut self) {
        let forget = |part: &mut Pane| part.renaming.iter_mut().for_each(|name| name.then = None);
        for pane in &mut self.tabs.shown_mut().panes {
            forget(pane);
            pane.others.iter_mut().for_each(forget);
        }
    }

    /// The folder that was being made is there and is filled now: its name is awaited by its path, and with that job.
    fn follow(&mut self, of: &mut Of) {
        let folder = of.at.as_ref().and_then(|(_, place)| place.folder());
        let filled = |row: &jobs::Row| Some((row.filled.clone().filter(|path| row.names() && path.parent() == folder)?, row.job.id));
        if of.what == What::Made
            && let Some((path, job)) = self.jobs.iter().find_map(filled)
        {
            (of.what, of.job) = (What::Name(path), Some(job));
            self.keys.clock = Some(Clock::new(of.clone()));
        }
    }

    /// Hands keys that waited to what they waited for, which has the keyboard: a name's field gets a frame's part of
    /// them at a time, and only while it has the keyboard. Enter, Tab, Escape or a command is the last that is the
    /// field's for now: what was typed behind it is in the order again, and is looked at when that key has done what
    /// it does. The answer is what this frame gets, and whether that was all there is to wait for.
    fn hand_on(&mut self, naming: &mut Naming, came: &[Event]) -> (Vec<Event>, bool) {
        // After Enter the view has them, as it would have had them a moment later.
        if !self.ctx.text_edit_focused() {
            return (std::mem::take(&mut naming.keys), true);
        }
        // (Refused after Enter, the name's field is there again, and being typed in.)
        if let Some(Of { what, .. }) = &mut naming.of
            && let What::Given(path) = what
        {
            *what = What::Name(path.clone());
        }
        if naming.keys.is_empty() || rename::keyboard_is_new(&self.ctx) && naming.keys.iter().chain(came).any(moves) {
            return (Vec::new(), false);
        }
        let to = Keyboard { held: true, typing: true, over: false, columns: false };
        let part = self.ctx.input(|i| first_part(&naming.keys, to, |key| i.keys_down.contains(&key)));
        let mut now: Vec<Event> = naming.keys.drain(..part).collect();
        naming.handed = now.len();
        if now.iter().any(|event| turn_of(event).is_some()) {
            now.append(&mut naming.keys);
        }
        (now, false)
    }

    /// The keys are nobody's from here on: the name they were for does not come, or not where it was awaited. The one
    /// place where keys that waited are dropped. The status row says so if any were, or at the first that is typed
    /// on. There is no waiting for the same again. The answer is the keys let go among those dropped, which egui may
    /// as well have.
    fn nobody(&mut self, naming: &mut Naming, late: bool) -> Vec<Event> {
        let (let_go, typed): (Vec<Event>, Vec<Event>) = std::mem::take(&mut naming.keys).into_iter().partition(let_go);
        let line = match naming.of.take().map(|of| of.what) {
            _ if late => format!("“{}” does not answer: what was typed is dropped", title(self.tabs.pane().place(), &self.roots.home)),
            Some(What::Name(path)) => format!("What was typed for the name of “{}” is dropped", jobs::shown(&path)),
            Some(What::Made) => "What was typed for the new name is dropped".into(),
            Some(What::Given(path)) => format!("What was typed while “{}” was renamed is dropped", jobs::shown(&path)),
            None => "What was typed for the next name is dropped".into(),
        };
        if let Some(clock) = &mut self.keys.clock {
            (clock.line, clock.late, clock.spent) = (Some(line), late, true);
            // (Of a job that still hangs nothing is seen: the pause counts from the first key that is dropped.)
            clock.dropped = (!late).then(Instant::now);
        }
        if !typed.is_empty() {
            self.dropped_one();
        }
        let_go
    }

    /// The user's own end of a naming: a press, Escape or Ctrl+Q (`by_key`), or the window losing the keyboard. What
    /// was typed for the name and waited is dropped, and said to be.
    fn turn_away(&mut self, mut naming: Naming, by_key: bool) -> Vec<Event> {
        if by_key {
            self.forget_next();
        }
        self.nobody(&mut naming, false)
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
            // It has answered after all.
            if let Some(told) = clock.told.take() {
                self.said.take_if(|(said, _)| *said == told);
            }
        }
        // It goes with its job, and not before: a job that hangs is waited for once.
        let hangs = clock.of.job.is_some() && !clock.ended;
        if self.keys.for_name.0.is_some() || hangs || self.entry().is_some_and(|of| of == clock.of) {
            self.keys.clock = Some(clock);
        }
    }

    /// Whether a job still gives a name, or makes or fills what is then named: in any tab.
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
        self.keys.for_name.0.iter_mut().filter_map(|naming| naming.of.as_mut()).for_each(becomes);
        self.keys.clock.iter_mut().for_each(|clock| becomes(&mut clock.of));
    }

    /// A job moved things in a place that nothing watches (`Pane::became`): the name the keys are for is still its
    /// item's, which has another path now, its own or that of a folder it is in.
    pub(super) fn names_became(&mut self, changes: &[(PathBuf, Option<crate::entry::Entry>)]) {
        let moved = |path: &PathBuf| {
            let went = |above: &Path| changes.iter().rev().find(|(was, _)| was == above).and_then(|(was, now)| Some((was, now.as_ref().filter(|now| now.path != *was)?)));
            let (was, now) = path.ancestors().find_map(went)?;
            Some(path.strip_prefix(was).ok().filter(|rest| !rest.as_os_str().is_empty()).map_or_else(|| now.path.clone(), |rest| now.path.join(rest)))
        };
        let follow = |of: &mut Of| {
            let unwatched = of.at.as_ref().is_some_and(|(_, place)| matches!(place, Place::Search { .. } | Place::Recent));
            if let (What::Name(path) | What::Given(path), true) = (&mut of.what, unwatched)
                && let Some(now) = moved(path)
            {
                *path = now;
            }
        };
        self.keys.for_name.0.iter_mut().filter_map(|naming| naming.of.as_mut()).for_each(follow);
        self.keys.clock.iter_mut().for_each(|clock| follow(&mut clock.of));
    }

    /// How things are for the name the keys are for: by that value alone, whatever else there is by now.
    fn stands(&self, of: &Of) -> Stands {
        let waits = Stands::Waits { field: false };
        let focused = self.ctx.memory(|m| m.focused());
        // Where it was awaited: that pane, at the place it showed. Only in the pane with the focus does a field take
        // the keyboard by itself, and has the view the keys.
        let (part, name, field, here) = match &of.at {
            Some((id, place)) => match self.part(*id).filter(|part| part.place() == place) {
                Some(part) => (Some(part), part.renaming.as_ref(), rename::id(*id), self.tabs.pane().id() == *id),
                None => return Stands::Ended,
            },
            None => (None, self.sidebar.renaming.as_ref(), sidebar::field_id(), true),
        };
        let free = focused.is_none() && here;
        let folder = |path: &Path| of.at.as_ref().is_some_and(|(_, place)| place.folder() == path.parent());
        match (&of.what, name) {
            // The job still runs: the one that this began with, for the same next name.
            (What::Name(next), Some(name)) if here && name.job.is_some() && name.job == of.job && name.then.as_ref() == Some(next) => waits,
            (What::Given(path), Some(name)) if here && name.job.is_some() && name.job == of.job && name.path == *path => waits,
            // Its field is there.
            (What::Name(path) | What::Given(path), Some(name)) if name.job.is_none() && name.path == *path => match () {
                _ if focused == Some(field) => Stands::Has,
                _ if free && (name.fresh || name.covered) => Stands::Waits { field: true },
                _ => Stands::Rests,
            },
            // Given, and nothing else has the keyboard.
            (What::Given(_), None) if free => Stands::Has,
            // Made, and filled first or not listed yet.
            (What::Name(path), None) if free && self.to_rename.as_ref().is_some_and(|(made, _)| made == path) => waits,
            (What::Name(path), None) if free && self.jobs.iter().any(|row| row.names() && row.filled.as_ref() == Some(path)) => waits,
            (What::Made, None) if free && self.to_rename.as_ref().is_some_and(|(made, _)| folder(made)) => waits,
            (What::Made, None) if free && self.jobs.iter().any(|row| of.job == Some(row.job.id) && row.names()) => waits,
            // No field, and its item is there as before: nothing was made of the name, and it is typed no more.
            (What::Name(path), None) if part.is_some_and(|part| part.lists(path)) => Stands::Rests,
            // Another name's field, or none and its item gone, or something else with the keyboard.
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

    /// Whether there are keys for the next frame, or something to make of the last one's, so that it is to come at once.
    pub(super) fn keys_left(&self) -> bool {
        let ready = |naming: &Naming| naming.turn.is_some() || !naming.keys.is_empty() && !self.over() && naming.of.as_ref().is_none_or(|of| !matches!(self.fate(of), Stands::Waits { .. }));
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
