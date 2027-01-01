//! The keys in their order. What a key does can change what the next one is for: a command opens a field or another
//! folder, an arrow moves what the next command is about. The commands are done before a frame is drawn, and what the
//! view and the fields do with their keys as it is drawn; so of the events that came together a frame gets only those
//! that are for the same thing, and the next frame the rest. This is done before egui sees them.
//!
//! And whose the keys are while a name is asked for or typed, by a user who types ahead of the window. That is no mode
//! with a beginning and an end: it is a condition read from what is outstanding, and one place that routes each key.
//!
//! **A name is pending** (`App::names_pending`) while any of these holds, each read from the state there is:
//! 1. a name's field has the keyboard, or is about to have it (`App::field`);
//! 2. a rename that a field began has not ended (`Renaming::job`), or has ended and its item is not yet listed under
//!    its new name (`Keys::landed`);
//! 3. something being made in the folder shown is to be named and is not yet there with its field (`Row::names`,
//!    `App::to_rename`): every such job, the newest too;
//! 4. a next field is planned (`Renaming::then`): that goes with its job, which is 2.
//!
//! What is on its way counts for `NAME_WITHIN` (`Clock`, which begins anew whenever a job begins or ends and when
//! what was made is to be listed); then it "does not answer", and counts no more. So the condition cannot stay true.
//! Nothing else ends it: not a press, not the window losing the keyboard, not a job's end or a listing.
//!
//! **The keys are for one name or for none** (`Keys::of`): the newest thing the user asked to name. It changes by the
//! user's own act only, said where the act is done and not found out afterwards: F2 and Rename (`App::rename`: the
//! item, or the name that is typed already and is shown instead), New folder and New file (`App::make`: that job's
//! thing, which has a path once it is made), Tab and Shift+Tab (`App::renamed`: the next item; none if there is none
//! or the name was refused), Enter (none), a press into a name's field (that field), a press anywhere else and Escape
//! (none), a command typed in the field that leads away from it (none). An ask drops what still waited: that was
//! typed for the name before. **Only what the keys are for is given a field by the window itself**
//! (`App::rename_made`, `App::rename_ended`): so with none, nothing opens later.
//!
//! **One place routes a key** (`App::route`, asked for every event of the keyboard by `App::for_name`):
//! - to the field of the name the keys are for, if that has the keyboard;
//! - held (`Keys::for_name`) while that field is on its way, and, with no name, while a name is pending: those are
//!   commands in waiting, done in their order once nothing is pending (F2 after Enter is one: it names the item
//!   under its new path);
//! - dropped, while the keys are nobody's (`Clock::dropped`);
//! - else it is a command, or the view's, as ever. (A path's, a search's or a filter's field that has the keyboard
//!   has its own keys, whatever is pending: the user put the keyboard there.)
//!
//! Escape and Ctrl+Q are the exception: they are never held or dropped, and Escape, like a press, leaves the keys
//! for no name and drops what waited. A key that no text field keeps (F5, Ctrl+L) is the user's command wherever it
//! is typed: in its order, it is done in the frame it comes to.
//!
//! **The keys are nobody's**, and what is typed is dropped until `PAUSE` has passed without a key, or a press or
//! Escape came (`App::nobody`, the one place where what waited is dropped):
//! - the field the keys were for did not come (its job refused or too slow, its item gone, more than `MOST` waiting,
//!   the window lost the keyboard) and a key was held for it;
//! - a field that had the keyboard went away other than by the user's Enter, Tab, Escape, press or command, whether
//!   or not anything was typed;
//! - a name given by Enter or Tab was refused, at once or by its job: its field shows why and marks its name anew,
//!   and nothing is typed blind into it. (Refused at once after a press, by which the user turned to something
//!   else, it only says why and waits for a click in it.)
//!
//! After Tab with nothing next, and while a job that did not answer still hangs, the keys are nobody's too, but the
//! run has not begun: a key that no field keeps (F2) is still the user's command, and only a key that a name would
//! have kept begins the run. Where nothing was typed and no field had the keyboard (New folder refused at once),
//! nothing is dropped. The status row says that what was typed is dropped from the first key that is, until the run
//! has ended: what a job has to say meanwhile is shown after. When the run has ended, the field that has the keyboard
//! is the one the keys are for.
//!
//! What holds on every path, each with its test in `ui/tests/keys.rs`, and all of them in the chains at random there:
//! 1. Each event comes to a frame once, in the order it came in, or is dropped and never comes.
//! 2. A key is a command or a field's, never both.
//! 3. What is held is bounded: `MOST` events, and `NAME_WITHIN` for each thing on its way. (The time under a sheet or
//!    a menu does not count: nothing is typed for a name there.)
//! 4. While a name is pending, no key that a field would keep is a command or the view's, and none reaches a name's
//!    field other than the one the keys are for.
//! 5. No key is swallowed unless a name was pending or the keys were nobody's, and the status row says so whenever
//!    one is dropped.
//!
//! **F2 typed while a name is pending is always an entry** (`Keys::entry`), whatever it finds when it is done: the
//! keys behind it are for the item it names, and if there is none by then (the item whose name was being given has
//! a hidden name now, a filter hides it, it was moved away) they are nobody's (`App::nothing_to_name`). F2 typed
//! with nothing pending and nothing to name is nothing, and the keys behind it are commands.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, Popup, Pos2};

use super::{App, FAILED, jobs, rename, sidebar, title};
use crate::cmd::{self, Cmd};
use crate::ops::Done;
use crate::pane::{Pane, Renaming, View};
use crate::place::Place;

#[derive(Default)]
pub struct Keys {
    /// What came behind the last frame's: the next frame's first.
    pub(super) held: Vec<Event>,
    /// What waits while a name is pending: for the field of `of`, or with no name, commands in their order.
    pub(super) for_name: Wait,
    /// The name the keys are for: the newest thing the user asked to name.
    of: Option<Of>,
    /// Its field had the keyboard as the frame before began.
    had: bool,
    /// F2 was typed while a name was pending, and is still on its way: it is an entry whatever it finds. If its
    /// item is listed no more by then, the keys behind it are nobody's.
    entry: bool,
    /// What a field's job has renamed and the pane does not list yet: the pane, its place, the new path.
    landed: Option<(usize, Place, PathBuf)>,
    /// How long what is on its way has been awaited, and since when the keys are nobody's.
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

impl Keys {
    /// Whether the keys are for the name of what this job has made, or has filled: only that is listed to be named.
    pub(super) fn to_be_named(&self, job: u64, made: &Path) -> bool {
        self.of.as_ref().is_some_and(|of| of.what == What::Made(job) || matches!(&of.what, What::Name(path) if path == made))
    }
}

/// What is on its way is waited for so long at the most: a job, which may be on a mount that hangs; and then what it
/// made as long.
pub(super) const NAME_WITHIN: Duration = Duration::from_secs(5);
/// Keys that are nobody's are dropped until so long nothing is typed.
const PAUSE: Duration = Duration::from_secs(1);
/// So many events wait at the most: more than anybody types for a name before it is there.
const MOST: usize = 256;

/// What a name is of.
#[derive(Clone, PartialEq)]
enum What {
    /// An item, or a bookmark, by its path.
    Name(PathBuf),
    /// What this job is making, whose path is the job's to say.
    Made(u64),
}

/// A name that the keys are for.
#[derive(Clone, PartialEq)]
struct Of {
    what: What,
    /// The pane of the tab shown and the place it is at there, in whichever column; none: the sidebar.
    at: Option<(usize, Place)>,
}

/// What waits for a name's field, or for nothing to be pending.
#[derive(Default)]
pub(super) struct Wait {
    keys: Vec<Event>,
    /// So many of the frame before's events were handed on from `keys`.
    handed: usize,
    /// The frame before was given keys for the field that had the keyboard.
    gave: bool,
    /// What that frame was given that may have changed whose the keys are: Escape or a command, in the field; and
    /// in a bookmark's, which says nothing itself, Enter or Tab.
    turn: Option<Turn>,
}

impl Wait {
    /// How many events it holds.
    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Turn {
    Enter,
    Tab,
    Escape,
    /// A command of the user's own, typed with the field before them: where it leads, the keys follow.
    Command,
}

/// What is on its way: the jobs that give a name or make what is named, what is made or renamed and not listed yet,
/// a field that is about to have the keyboard.
#[derive(Clone, Default, PartialEq)]
struct Stage {
    jobs: Vec<u64>,
    listing: Option<PathBuf>,
    soon: bool,
}

/// How long what is on its way has been awaited; and the keys being nobody's.
pub(super) struct Clock {
    stage: Option<Stage>,
    /// Since when: it begins anew with every change of what is on its way.
    pub(super) since: Instant,
    /// Since when a sheet or a menu lies over the window: that time does not count.
    pub(super) over: Option<Instant>,
    /// It did not come in time: it counts no more. `armed`: and what is typed first while it still hangs is dropped.
    late: bool,
    armed: bool,
    /// The keys are nobody's since then, or since the last one that was dropped: until `PAUSE` after it.
    pub(super) dropped: Option<Instant>,
    /// The run has begun: also a key that no field keeps is dropped.
    run: bool,
    /// What the status row is to say at the first key dropped.
    line: Option<String>,
    /// What it said, which stays there until the run has ended, and whether that was of something that does not
    /// answer; and what a job had to say meanwhile, with its offer to undo.
    told: Option<(String, bool)>,
    news: Option<(String, bool)>,
}

impl Clock {
    fn new() -> Clock {
        Clock { stage: None, since: Instant::now(), over: None, late: false, armed: false, dropped: None, run: false, line: None, told: None, news: None }
    }
}

/// How things are for the name the keys are for.
#[derive(Clone, Copy, PartialEq)]
enum Stands {
    /// Its field has the keyboard, and has had it for a frame: egui lets it keep Tab and the arrows.
    Has,
    /// Its field is there and has the keyboard in a moment.
    Soon,
    /// Still on its way: being made, filled, listed, or next after a name that is being given.
    Waits,
    /// Its field is there, but waits for a click in it.
    Rests,
    /// It does not come, or not where it was awaited.
    Gone,
}

/// Where a key goes.
#[derive(PartialEq)]
enum Route {
    /// On to the frame: to the field that has the keyboard, or as a command, or to the view.
    Pass,
    Hold,
    Drop,
}

pub(super) const NEXT: &str = "What was typed for the next name is dropped";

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

/// F2, pressed.
fn renames(event: &Event) -> bool {
    matches!(event, Event::Key { key, pressed: true, modifiers, .. } if cmd::for_key(*key, *modifiers) == Some(Cmd::Rename))
}

/// Whether a key is the user's command whatever has the keyboard: no text field keeps it.
fn commands(event: &Event) -> bool {
    matches!(event, Event::Key { key, modifiers, .. } if cmd::for_key(*key, *modifiers).is_some() && !cmd::for_widget(*key, *modifiers, true))
}

impl App {
    /// Leaves in `events` what the next frame is to have, and keeps the rest.
    pub(super) fn in_order(&mut self, events: &mut Vec<Event>) {
        // What was left last time and not drawn is older than what was held then, and than what waits for a name.
        let again = self.keys.left.min(events.len());
        let mut all: Vec<Event> = events.drain(..again).collect();
        if again > 0 {
            // Nothing came of that frame: what was handed on for it waits again, and its keys have turned nothing.
            let wait = &mut self.keys.for_name;
            let back: Vec<Event> = all.drain(..wait.handed.min(again)).collect();
            wait.keys.splice(0..0, back);
            (wait.turn, wait.gave) = (None, false);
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
        // What this frame's keys make of the name is looked at as the next begins: it is not known before. (An item's
        // field says itself that Enter or Tab gave its name, `App::renamed`; a bookmark's does not.)
        let has = self.keys.of.as_ref().filter(|of| !self.over() && self.stands(of) == Stands::Has);
        let turn = all.iter().find_map(turn_of).filter(|turn| has.is_some_and(|of| of.at.is_none() || matches!(turn, Turn::Escape | Turn::Command)));
        let gave = has.is_some() && all.iter().any(|event| of_keyboard(event) && !let_go(event));
        (self.keys.for_name.turn, self.keys.for_name.gave) = (turn, gave);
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

    /// The condition: a name is asked for or typed, or on its way. Read from what there is, and from nothing that
    /// happened.
    pub(super) fn names_pending(&self) -> bool {
        self.field().is_some_and(|(_, has)| has) || self.awaited().is_some_and(|stage| !self.late(&stage))
    }

    /// The name's field that has the keyboard (true), or is about to have it, which nothing else has: whose it is.
    fn field(&self) -> Option<(Of, bool)> {
        let focused = self.ctx.memory(|m| m.focused());
        let has = !rename::keyboard_is_new(&self.ctx);
        let mark = |name: &Renaming| Of { what: What::Name(name.path.clone()), at: None };
        let typed = |name: &&Renaming| name.job.is_none();
        if focused == Some(sidebar::field_id()) {
            return self.sidebar.renaming.as_ref().filter(typed).map(|name| (mark(name), has));
        }
        let tab = self.tabs.shown();
        let parts = || tab.panes.iter().enumerate().flat_map(|(i, pane)| pane.all().map(move |part| (i, part)));
        let of = |i: usize, part: &Pane, name: &Renaming| Of { what: What::Name(name.path.clone()), at: Some((i, part.place().clone())) };
        if let Some((i, part)) = parts().find(|(_, part)| focused == Some(rename::id(part.id()))) {
            return part.renaming.as_ref().filter(typed).map(|name| (of(i, part, name), has));
        }
        if focused.is_some() {
            return None;
        }
        let soon = |name: &&Renaming| name.job.is_none() && (name.fresh || name.covered);
        let pane = tab.pane();
        if let Some(name) = pane.renaming.as_ref().filter(soon).filter(|name| pane.entries().iter().any(|e| e.path == name.path)) {
            return Some((of(tab.focused, pane, name), false));
        }
        self.sidebar.renaming.as_ref().filter(soon).map(|name| (mark(name), false))
    }

    /// What is on its way, if anything is: 2 and 3 of the condition, and a field that is about to have the keyboard.
    fn awaited(&self) -> Option<Stage> {
        let pane = self.tabs.pane();
        let here = |folder: Option<&Path>| folder.is_some() && folder == pane.place().folder();
        let given = self.tabs.shown().panes.iter().flat_map(Pane::all).filter_map(|part| part.renaming.as_ref()?.job);
        let made = self.jobs.iter().filter(|row| row.names() && (here(row.makes_in.as_deref()) || here(row.filled.as_deref().and_then(Path::parent)))).map(|row| row.job.id);
        let mut jobs: Vec<u64> = given.chain(made).collect();
        jobs.sort_unstable();
        let to_list = self.to_rename.as_ref().filter(|(path, _)| here(path.parent())).map(|(path, _)| path.clone());
        let listing = to_list.or_else(|| self.keys.landed.as_ref().map(|(.., path)| path.clone()));
        let stage = Stage { jobs, listing, soon: self.field().is_some_and(|(_, has)| !has) };
        (stage != Stage::default()).then_some(stage)
    }

    /// Whether this was awaited too long already: it counts no more.
    fn late(&self, stage: &Stage) -> bool {
        self.keys.clock.as_ref().is_some_and(|clock| clock.late && clock.stage.as_ref() == Some(stage))
    }

    /// The keys are nobody's: what is typed is dropped.
    fn cut(&self) -> bool {
        self.keys.clock.as_ref().is_some_and(|clock| clock.dropped.is_some() || clock.late && clock.armed)
    }

    /// The part of the tab shown that a name is awaited in.
    fn part_of(&self, of: &Of) -> Option<&Pane> {
        let (pane, place) = of.at.as_ref()?;
        self.tabs.shown().panes.get(*pane)?.all().find(|part| part.place() == place)
    }

    /// How things are for a name: by what there is, whatever happened.
    fn stands(&self, of: &Of) -> Stands {
        let focused = self.ctx.memory(|m| m.focused());
        // Only in the pane with the focus does a field take the keyboard by itself.
        let (name, field, here) = match &of.at {
            Some(_) => match self.part_of(of) {
                Some(part) => (part.renaming.as_ref(), rename::id(part.id()), self.tabs.pane().id() == part.id()),
                None => return Stands::Gone,
            },
            None => (self.sidebar.renaming.as_ref(), sidebar::field_id(), true),
        };
        match (&of.what, name) {
            // Its field is there.
            (What::Name(path), Some(name)) if name.job.is_none() && name.path == *path => match () {
                _ if focused == Some(field) => if rename::keyboard_is_new(&self.ctx) { Stands::Soon } else { Stands::Has },
                _ if focused.is_none() && here && (name.fresh || name.covered) => Stands::Soon,
                _ => Stands::Rests,
            },
            // Tab asked for it, and the name before it is still being given.
            (What::Name(path), Some(name)) if name.job.is_some() && name.then.as_ref() == Some(path) => Stands::Waits,
            // Made, and not listed yet; or filled first.
            (What::Name(path), _) if self.to_rename.as_ref().is_some_and(|(made, _)| made == path) => Stands::Waits,
            (What::Name(path), _) if self.jobs.iter().any(|row| row.names() && row.filled.as_ref() == Some(path)) => Stands::Waits,
            (What::Made(job), _) if self.jobs.iter().any(|row| row.job.id == *job && row.names()) => Stands::Waits,
            _ => Stands::Gone,
        }
    }

    /// What the status row says of keys dropped that were for the name the keys are for now.
    fn line(&self) -> String {
        match self.keys.of.as_ref().map(|of| &of.what) {
            Some(What::Name(path)) => format!("What was typed for the name of “{}” is dropped", jobs::shown(path)),
            Some(What::Made(_)) => "What was typed for the new name is dropped".into(),
            None => "What was typed is dropped".into(),
        }
    }

    /// The keys are for this name from here on, or for none. What the frame before was given was for the one before.
    fn keys_are_for(&mut self, of: Option<Of>) {
        (self.keys.of, self.keys.had) = (of, false);
        (self.keys.for_name.turn, self.keys.for_name.gave) = (None, false);
    }

    /// The user asked for this item's name in the pane with the focus, or this bookmark's (`mark`): the keys are for
    /// it from here on.
    pub(super) fn name_asked(&mut self, path: PathBuf, mark: bool) {
        let tab = self.tabs.shown();
        let at = (!mark).then(|| (tab.focused, tab.pane().place().clone()));
        self.keys_asked(Of { what: What::Name(path), at });
    }

    /// The user asked for something new in the folder shown, which this job makes: the keys are for its name.
    pub(super) fn new_asked(&mut self, job: u64) {
        let tab = self.tabs.shown();
        self.keys_asked(Of { what: What::Made(job), at: Some((tab.focused, tab.pane().place().clone())) });
    }

    /// F2 finds nothing to name. Typed while a name was pending it was for the item whose name was being given, which
    /// is listed no more (its new name is hidden, a filter hides it, it was moved away): the keys behind it are
    /// nobody's, as for any field that did not come. Typed with nothing pending, nothing comes of it.
    pub(super) fn nothing_to_name(&mut self) {
        if std::mem::take(&mut self.keys.entry) {
            self.keys_are_for(None);
            self.nobody_between_frames("What was typed for the name is dropped: its item is listed no more".into(), true);
        }
    }

    /// The newest thing the user asked to name. What still waits was typed before that, for another name or for none:
    /// it is not this one's, and is dropped; and no run of typing that was dropped goes on.
    fn keys_asked(&mut self, of: Of) {
        self.keys.entry = false;
        let let_go = self.turn_away();
        self.keys.held.splice(0..0, let_go);
        self.keys_are_for(Some(of));
    }

    /// The item whose name the keys are for, and the place it is at.
    pub(super) fn asked_name(&self) -> Option<(PathBuf, Place)> {
        let Some(Of { what: What::Name(path), at: Some((_, place)) }) = &self.keys.of else { return None };
        Some((path.clone(), place.clone()))
    }

    /// Whether the keys are for the name of this, at this place: only then does the window give it a field itself.
    pub(super) fn asked_for(&self, path: &Path, place: &Place) -> bool {
        matches!(&self.keys.of, Some(Of { what: What::Name(of), at: Some((_, at)) }) if of == path && at == place)
    }

    /// What became of a name in a field of the part `id`, as it is given or left. `next`: the keys are for that
    /// item's name now (Tab), or for none (Enter, a press). `Err`: they are nobody's, with what to say of it; `true`
    /// if the name was refused, where the run begins at once. Nothing of this if the keys were not for this name: a
    /// press gave it, by which the user turned to something else, or they are for another name by now.
    pub(super) fn name_given(&mut self, id: u64, was: &Path, next: Result<Option<PathBuf>, (String, bool)>) {
        let at = self.tabs.shown().panes.iter().enumerate().find_map(|(i, pane)| pane.all().find(|part| part.id() == id).map(|part| (i, part.place().clone())));
        let its = at.as_ref().is_some_and(|(_, place)| self.asked_for(was, place));
        match next {
            Ok(next) if its => self.keys_are_for(next.map(|path| Of { what: What::Name(path), at })),
            Err((line, refused)) if its => {
                self.keys_are_for(None);
                self.nobody_between_frames(line, refused);
            }
            _ => {}
        }
    }

    /// A job has ended. If it made what the keys are for, that has its path now; not made, it does not come: what was
    /// typed for its name is dropped, and with nothing typed nothing is.
    pub(super) fn made_ended(&mut self, job: u64, done: &Done) {
        let Some(Of { what: What::Made(of), at }) = &self.keys.of else { return };
        if *of != job {
            return;
        }
        match &done.made[..] {
            [made] => self.keys.of = Some(Of { what: What::Name(made.clone()), at: at.clone() }),
            _ => {
                let line = self.line();
                self.keys_are_for(None);
                if !self.keys.for_name.is_empty() {
                    self.nobody_between_frames(line, true);
                }
            }
        }
    }

    /// A field's job has renamed its item (`to`), in the part `id`. The next one that Tab asked for was `then`, and
    /// is not listed any more (`gone`): the keys are nobody's. And the name is pending until its item is listed.
    pub(super) fn name_landed(&mut self, id: u64, to: &Path, gone: bool) {
        let at = self.tabs.shown().panes.iter().enumerate().find_map(|(i, pane)| pane.all().find(|part| part.id() == id).map(|part| (i, part.place().clone(), part.lists(to))));
        if let Some((i, place, false)) = at {
            self.keys.landed = Some((i, place, to.to_owned()));
        }
        if gone {
            let line = self.line();
            self.keys_are_for(None);
            self.nobody_between_frames(line, false);
        }
    }

    /// A field's job could not give the name of `path`: its field is there again. What was typed behind it is
    /// dropped, unless the user is typing another name by now.
    pub(super) fn name_refused(&mut self, path: &Path) {
        if self.keys.of.as_ref().is_some_and(|of| matches!(self.stands(of), Stands::Has | Stands::Soon)) {
            return;
        }
        let line = if self.keys.of.is_some() { self.line() } else { format!("What was typed while “{}” was renamed is dropped", jobs::shown(path)) };
        self.keys_are_for(None);
        self.nobody_between_frames(line, true);
    }

    /// `nobody`, where no frame's events are at hand: the keys let go among those dropped are the next frame's first.
    fn nobody_between_frames(&mut self, line: String, run: bool) {
        let let_go = self.nobody(line, run);
        self.keys.held.splice(0..0, let_go);
    }

    /// Takes out of the events those that wait or are dropped, and puts before the others what is handed on.
    fn for_name(&mut self, all: Vec<Event>) -> Vec<Event> {
        let over = self.over();
        self.tick(over);
        // They are the sheet's or the menu's. All is as it was once that is gone. (But for an F2 that was on its
        // way: with several selected it has opened the sheet.)
        if over {
            self.keys.entry = false;
            return all;
        }
        let mut first = self.settle();
        for event in all {
            let field = || matches!(self.keys.of.as_ref().map(|of| self.stands(of)), Some(Stands::Has | Stands::Soon));
            match &event {
                // A press into a name's field: the keys are for that name. Anywhere else the user turns to something
                // else: no name, and nothing of what waited is done to what was pressed.
                Event::PointerButton { pos, pressed: true, .. } => {
                    match self.field_at(*pos) {
                        Some(of) if self.keys.of.as_ref() == Some(&of) => self.run_ends(),
                        pressed => {
                            first.append(&mut self.turn_away());
                            self.keys_are_for(pressed);
                        }
                    }
                    first.push(event);
                }
                // A key pressed as the window loses the keyboard is let go where this one does not hear of it: what
                // waits is dropped. Whose the keys are is as it was.
                Event::WindowFocused(false) => {
                    if !self.keys.for_name.is_empty() {
                        first.append(&mut self.nobody(self.line(), true));
                    }
                    first.push(event);
                }
                // Escape is the field's if that is there; else it and Ctrl+Q are never held, and never dropped.
                Event::Key { key, pressed: true, modifiers, .. } if matches!(cmd::for_key(*key, *modifiers), Some(Cmd::Escape | Cmd::Quit)) && (self.cut() || !field()) => {
                    first.append(&mut self.turn_away());
                    first.push(event);
                }
                _ if !of_keyboard(&event) => first.push(event),
                // Behind its press if that waits; else egui has seen the press, and would take the key for held.
                Event::Key { key, pressed: false, .. } => {
                    let waits = |held: &Event| matches!(held, Event::Key { key: other, pressed: true, .. } if other == key);
                    if self.keys.for_name.keys.iter().any(waits) { self.keys.for_name.keys.push(event) } else { first.push(event) }
                }
                _ => {
                    // Nobody's, but no run yet: a key that no field keeps is the user's command, and the keys are
                    // as they would be without.
                    if commands(&event) && self.keys.clock.as_ref().is_some_and(|clock| !clock.run) && self.cut() {
                        self.run_ends();
                        first.append(&mut self.settle());
                    }
                    let route = self.route(&event);
                    if renames(&event) {
                        self.keys.entry = route != Route::Drop && (self.keys.entry || self.names_pending());
                    }
                    match route {
                        Route::Pass => first.push(event),
                        Route::Hold => self.keys.for_name.keys.push(event),
                        Route::Drop => self.dropped_one(),
                    }
                }
            }
        }
        if self.keys.for_name.len() > MOST {
            first.append(&mut self.nobody(self.line(), true));
        }
        first
    }

    /// The one place where it is said whose a key is.
    fn route(&self, event: &Event) -> Route {
        let waits = !self.keys.for_name.is_empty();
        // Another field has the keyboard, by the user's own act: what a field keeps is that one's, whatever is
        // pending, and whatever was refused meanwhile.
        if !waits && !commands(event) && self.ctx.text_edit_focused() && !self.name_has_keyboard() {
            return Route::Pass;
        }
        if self.cut() {
            return Route::Drop;
        }
        match self.keys.of.as_ref().map(|of| self.stands(of)) {
            // Straight to its field, behind nothing that waits.
            Some(Stands::Has) => if waits { Route::Hold } else { Route::Pass },
            Some(Stands::Soon | Stands::Waits) if self.awaited().is_none_or(|stage| !self.late(&stage)) => Route::Hold,
            // No name, or one that does not come: commands, which wait while any name is pending.
            _ if waits || self.names_pending() => Route::Hold,
            _ => Route::Pass,
        }
    }

    /// Whether the field of a name has the keyboard: also one whose name is given, which has it for a frame more
    /// (`App::leave_given_names`).
    fn name_has_keyboard(&self) -> bool {
        let focused = self.ctx.memory(|m| m.focused());
        focused == Some(sidebar::field_id()) || self.tabs.shown().panes.iter().flat_map(Pane::all).any(|part| focused == Some(rename::id(part.id())))
    }

    /// The name whose field a press is in.
    fn field_at(&self, pos: Pos2) -> Option<Of> {
        let inside = |field| self.ctx.read_response(field).is_some_and(|field| field.interact_rect.contains(pos));
        let typed = |name: &&Renaming| name.job.is_none();
        if let Some(name) = self.sidebar.renaming.as_ref().filter(typed).filter(|_| inside(sidebar::field_id())) {
            return Some(Of { what: What::Name(name.path.clone()), at: None });
        }
        let parts = self.tabs.shown().panes.iter().enumerate().flat_map(|(i, pane)| pane.all().map(move |part| (i, part)));
        parts.filter(|(_, part)| inside(rename::id(part.id()))).find_map(|(i, part)| {
            let name = part.renaming.as_ref().filter(typed)?;
            Some(Of { what: What::Name(name.path.clone()), at: Some((i, part.place().clone())) })
        })
    }

    /// Once a frame: what the last frame's keys made of the name, where the name the keys are for stands, and what
    /// is handed on of what waited.
    fn settle(&mut self) -> Vec<Event> {
        let mut first = Vec::new();
        let wait = &mut self.keys.for_name;
        let (turn, gave) = (wait.turn.take(), std::mem::take(&mut wait.gave));
        wait.handed = 0;
        let had = std::mem::take(&mut self.keys.had);
        self.follow();
        if let (Some(turn), Some(of)) = (turn, self.keys.of.clone()) {
            let left = matches!(self.stands(&of), Stands::Rests | Stands::Gone);
            match turn {
                // Given up.
                Turn::Escape => self.keys_are_for(None),
                // A command that led away from the field; a bookmark's name given by Enter.
                Turn::Command | Turn::Enter if left => self.keys_are_for(None),
                // A bookmark's name given by Tab: there is no next one.
                Turn::Tab if left => {
                    self.keys_are_for(None);
                    first.append(&mut self.nobody(NEXT.into(), false));
                }
                _ => {}
            }
        }
        // What is on its way has taken too long: it counts no more. What waited for it is dropped; and with nothing
        // waiting, what is typed first while it still hangs, which is for its name whenever that comes.
        if let Some(clock) = self.keys.clock.as_mut().filter(|clock| clock.stage.is_some() && !clock.late && clock.since.elapsed() >= NAME_WITHIN) {
            clock.late = true;
            let hangs = clock.stage.as_ref().is_some_and(|stage| !stage.jobs.is_empty());
            let line = if hangs || self.keys.of.is_none() { format!("“{}” does not answer: what was typed is dropped", title(self.tabs.pane().place(), &self.roots.home)) } else { self.line() };
            // (What a job still makes has its field when it comes; what is only not listed does not come.)
            if !hangs {
                self.keys_are_for(None);
            }
            if self.keys.for_name.is_empty() {
                let clock = self.keys.clock.as_mut().filter(|clock| clock.dropped.is_none());
                clock.into_iter().for_each(|clock| (clock.armed, clock.line) = (true, Some(line.clone())));
            } else {
                first.append(&mut self.nobody(line, true));
            }
        }
        if let Some(of) = self.keys.of.clone() {
            match self.stands(&of) {
                Stands::Has => {
                    self.keys.had = true;
                    first.append(&mut self.hand_on());
                }
                Stands::Soon | Stands::Waits => {}
                // Its field went away under the keys, or it does not come where keys wait for it. (Not by Enter, Tab,
                // Escape or a press: after those the keys are for another name, or for none.) A field that is still
                // there and only lost the keyboard was left by a command of the user's own, from a menu; unless a
                // button has the keyboard now, which only egui's own Tab and arrows give it.
                stands => {
                    let line = self.line();
                    self.keys_are_for(None);
                    let taken = stands == Stands::Gone || self.ctx.memory(|m| m.focused()).is_some() && !self.ctx.text_edit_focused();
                    if had && taken || !self.keys.for_name.is_empty() {
                        first.append(&mut self.nobody(line, true));
                        // (What the frame before was given for it went nowhere.)
                        if gave {
                            self.dropped_one();
                        }
                    }
                }
            }
        }
        if self.keys.of.is_none() && !self.cut() {
            match self.field() {
                // A field has the keyboard, or is about to, and the keys are for no name: the user sees it, and what
                // is typed from here on is its own. Not what was typed before it was there.
                Some((field, _)) if self.keys.for_name.is_empty() => self.keys_are_for(Some(field)),
                Some(_) => first.append(&mut self.nobody(self.line(), true)),
                // Commands that waited: nothing is pending any more.
                None if !self.names_pending() => {
                    let wait = &mut self.keys.for_name;
                    wait.handed = wait.keys.len();
                    first.append(&mut wait.keys);
                }
                None => {}
            }
        }
        first
    }

    /// Whose the keys are follows what became of the name: given to a job, it is the next one's that Tab asked for,
    /// or no name's; and what was being made has its path when it is there.
    pub(super) fn follow(&mut self) {
        let Some(of) = &self.keys.of else { return };
        let next = match &of.what {
            What::Name(path) => match self.part_of(of).and_then(|part| part.renaming.as_ref()) {
                Some(name) if name.path == *path && name.job.is_some() => Some(name.then.clone().map(What::Name)),
                _ => None,
            },
            // (`App::made_ended` says so for a job that ends; a test that ends one by hand says it by `to_rename`.)
            What::Made(job) if !self.jobs.iter().any(|row| row.job.id == *job && row.names()) => {
                let folder = of.at.as_ref().and_then(|(_, place)| place.folder());
                self.to_rename.as_ref().filter(|(path, _)| path.parent() == folder).map(|(path, _)| Some(What::Name(path.clone())))
            }
            What::Made(_) => None,
        };
        if let Some(next) = next {
            let at = of.at.clone();
            self.keys_are_for(next.map(|what| Of { what, at }));
        }
    }

    /// Hands keys that waited to the field they waited for, which has the keyboard: a frame's part of them at a time.
    /// Enter, Tab, Escape or a command is the last that is the field's for now: what was typed behind it is in the
    /// order again, and whose it is is looked at when that key has done what it does.
    fn hand_on(&mut self) -> Vec<Event> {
        let wait = &mut self.keys.for_name;
        if wait.keys.is_empty() {
            return Vec::new();
        }
        let to = Keyboard { held: true, typing: true, over: false, columns: false };
        let part = self.ctx.input(|i| first_part(&wait.keys, to, |key| i.keys_down.contains(&key)));
        let mut now: Vec<Event> = wait.keys.drain(..part).collect();
        wait.handed = now.len();
        if now.iter().any(|event| turn_of(event).is_some()) {
            now.append(&mut wait.keys);
        }
        now
    }

    /// The keys are nobody's from here on. The one place where keys that waited are dropped. `run`: the run has
    /// begun, in which every key is dropped; else a key that no field keeps is still a command. The status row says
    /// so if any waited, or at the first that is dropped. The answer is the keys let go among those dropped, which
    /// egui may as well have.
    fn nobody(&mut self, line: String, run: bool) -> Vec<Event> {
        let (let_go, typed): (Vec<Event>, Vec<Event>) = std::mem::take(&mut self.keys.for_name.keys).into_iter().partition(let_go);
        self.keys.entry &= !typed.iter().any(renames);
        let clock = self.keys.clock.get_or_insert_with(Clock::new);
        clock.run |= run;
        clock.dropped = Some(Instant::now());
        // (Of one run it is said once.)
        if clock.told.is_none() {
            clock.line = Some(line);
        }
        if !typed.is_empty() {
            self.dropped_one();
        }
        let_go
    }

    /// The user's own turning to something else: a press, Escape, Ctrl+Q. The keys are for no name; what waited is
    /// dropped, and said to be; and a run of typing that was dropped has ended.
    fn turn_away(&mut self) -> Vec<Event> {
        let (let_go, typed): (Vec<Event>, Vec<Event>) = std::mem::take(&mut self.keys.for_name.keys).into_iter().partition(let_go);
        self.keys.entry &= !typed.iter().any(renames);
        let line = self.line();
        self.keys_are_for(None);
        self.run_ends();
        if !typed.is_empty() {
            self.say(line);
            self.news = FAILED;
        }
        let_go
    }

    /// A key was dropped: the run has begun, and the status row says so, once.
    fn dropped_one(&mut self) {
        let Some(clock) = &mut self.keys.clock else { return };
        (clock.dropped, clock.run, clock.armed) = (Some(Instant::now()), true, false);
        let Some(line) = clock.line.take() else { return };
        let late = clock.late;
        // After what was said of why: "“sub” is gone".
        match self.said.as_ref().map(|(said, _)| said.clone()) {
            Some(said) if !said.ends_with(&line) => self.say(format!("{said} · {line}")),
            _ => self.say(line),
        }
        self.news = FAILED;
        let told = self.said.as_ref().map(|(said, _)| (said.clone(), late));
        self.keys.clock.iter_mut().for_each(|clock| clock.told = told.clone());
    }

    /// The keys are nobody's no more: a pause, a press, Escape, or a command of the user's own before anything was
    /// dropped. What a job had to say meanwhile is said now; and that something did not answer is said no longer
    /// once it has.
    fn run_ends(&mut self) {
        let Some(clock) = &mut self.keys.clock else { return };
        (clock.dropped, clock.run, clock.armed, clock.line) = (None, false, false, None);
        let (told, news, late) = (clock.told.take(), clock.news.take(), clock.late);
        match (told, news) {
            (Some(_), Some((news, undo))) => {
                self.say(news);
                self.offers_undo = undo;
            }
            (Some((told, true)), None) if !late => drop(self.said.take_if(|(said, _)| *said == told)),
            _ => {}
        }
    }

    /// Once a frame: what is on its way and how long it has been, and the end of a run that was dropped.
    fn tick(&mut self, over: bool) {
        // Listed under its new name, or its pane is elsewhere: that rename is pending no more.
        let unlisted = |(pane, place, path): &(usize, Place, PathBuf)| self.tabs.shown().panes.get(*pane).and_then(|pane| pane.all().find(|part| part.place() == place)).is_some_and(|part| !part.lists(path));
        if !self.keys.landed.as_ref().is_some_and(unlisted) {
            self.keys.landed = None;
        }
        let stage = self.awaited();
        let Some(mut clock) = self.keys.clock.take().or_else(|| stage.is_some().then(Clock::new)) else { return };
        let now = Instant::now();
        match (over, clock.over) {
            (true, None) => clock.over = Some(now),
            (false, Some(since)) => (clock.since, clock.over) = (clock.since + since.elapsed(), None),
            _ => {}
        }
        // Something began or ended: what is on its way now has as long again.
        if clock.stage != stage {
            (clock.stage, clock.since, clock.late, clock.armed) = (stage, now, false, false);
            clock.over = clock.over.map(|_| now);
        }
        let ended = !over && clock.dropped.is_some_and(|at| at.elapsed() >= PAUSE);
        // The status row says that keys are dropped until the run has ended: what a job says meanwhile waits.
        if let Some((told, _)) = clock.told.as_ref().filter(|_| !ended)
            && self.said.as_ref().map(|(said, _)| said) != Some(told)
        {
            let told = told.clone();
            clock.news = self.said.take().map(|(said, _)| (said, self.offers_undo)).or(clock.news.take());
            self.say(told);
            self.news = FAILED;
        }
        self.keys.clock = Some(clock);
        if ended {
            self.run_ends();
        }
        // Nothing is on its way and the keys are somebody's: there is nothing to keep.
        self.keys.clock.take_if(|clock| clock.stage.is_none() && clock.dropped.is_none());
    }

    /// A job moved things in a place that nothing watches (`Pane::became`): the name the keys are for is still its
    /// item's, which has another path now, its own or that of a folder it is in.
    pub(super) fn names_became(&mut self, changes: &[(PathBuf, Option<crate::entry::Entry>)]) {
        let moved = |path: &PathBuf| {
            let went = |above: &Path| changes.iter().rev().find(|(was, _)| was == above).and_then(|(was, now)| Some((was, now.as_ref().filter(|now| now.path != *was)?)));
            let (was, now) = path.ancestors().find_map(went)?;
            Some(path.strip_prefix(was).ok().filter(|rest| !rest.as_os_str().is_empty()).map_or_else(|| now.path.clone(), |rest| now.path.join(rest)))
        };
        if let Some(Of { what: What::Name(path), at: Some((_, Place::Search { .. } | Place::Recent)) }) = &mut self.keys.of
            && let Some(now) = moved(path)
        {
            *path = now;
        }
    }

    /// When the window is to be drawn again by itself: to say that a name does not come, if keys wait for it; and to
    /// take away what it says of a run that was dropped.
    pub(super) fn name_due(&self) -> Option<Duration> {
        let clock = self.keys.clock.as_ref().filter(|clock| clock.over.is_none())?;
        let waits = (!self.keys.for_name.is_empty() && clock.stage.is_some() && !clock.late).then(|| NAME_WITHIN.saturating_sub(clock.since.elapsed()));
        let run = clock.dropped.filter(|_| clock.told.is_some()).map(|at| PAUSE.saturating_sub(at.elapsed()));
        waits.into_iter().chain(run).min()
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
        let wait = &self.keys.for_name;
        // What waits can go on: its field has the keyboard, or has it in the next frame; or nothing is pending any
        // more; or it is to be dropped.
        let ready = || match self.keys.of.as_ref().map(|of| self.stands(of)) {
            Some(Stands::Waits) => false,
            None => !self.names_pending(),
            _ => true,
        };
        !self.keys.held.is_empty() || wait.turn.is_some() || !wait.keys.is_empty() && !self.over() && ready()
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
