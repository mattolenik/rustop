//! The window as a part of the session: what later launches and other programs ask it to show, and what it asks of the
//! desktop while jobs run, to hold off sleep and to say that a long one has ended.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event};

use super::sheets::{GRACE, Sheet};
use super::{App, FAILED};
use crate::ipc::Request;
use crate::pane::{Pane, Renaming};
use crate::place::Place;
use crate::portal;
use crate::request::{self, Found};
use crate::settings::Settings;
use crate::thumbs::Thumbs;
use crate::worker::{self, Req};

/// Sleep is held off for a job that takes longer than this: not for each rename.
const SOON: Duration = Duration::from_millis(300);

/// The thumbnails' size limit holds once nothing has been typed for so long: they are all made anew for it.
const PAUSE: Duration = Duration::from_millis(500);

/// So long what was asked for is shown in the order it was asked for in; then one on a mount that hangs is passed over.
const IN_TURN: Duration = Duration::from_secs(1);

/// What is held for as long as it lives.
type Held = Option<Box<dyn Any>>;
/// Given a notification's id, its title and its text.
type Notify = dyn Fn(&str, &str, &str) + Send + Sync;

pub struct Session {
    /// What is asked for, as it comes.
    pub asked: Receiver<Request>,
    /// What the worker is looking at, since when, and what it came to if something asked for before it is still looked at.
    looking: Vec<(Request, Instant, Option<Found>)>,
    /// What each came to, until no sheet is over the window.
    pub(super) found: VecDeque<(Request, Found)>,
    /// Starts another window for what this one was asked for and can no longer show.
    pub(super) pass_on: Arc<dyn Fn(Request)>,
    /// Whether the window is closing: what is asked for then is refused.
    closing: Arc<AtomicBool>,
    /// When something asked for was shown last, or a question went by itself, by egui's clock.
    pub(super) shown: Option<f64>,
    /// When the thumbnails are to be made anew.
    pub(super) thumbs_due: Option<Instant>,
    /// The pane, by its id, that stands empty for the first thing asked for, and what that is.
    waits: Option<(u64, Request)>,
    /// While jobs run. Sleep is held off until it is dropped.
    awake: Option<Sender<()>>,
    /// The two calls of the portals, which block.
    pub(super) inhibit: Arc<dyn Fn() -> Held + Send + Sync>,
    pub(super) notify: Arc<Notify>,
}

impl Session {
    /// One that asks nothing of the desktop.
    pub fn new() -> Session {
        Session { asked: channel().1, looking: Vec::new(), found: VecDeque::new(), pass_on: Arc::new(|_| {}), closing: Default::default(), shown: None, thumbs_due: None, waits: None, awake: None, inhibit: Arc::new(|| None), notify: Arc::new(|_, _, _| {}) }
    }

    /// From now on it does.
    pub fn start(&mut self, asked: Receiver<Request>, closing: Arc<AtomicBool>) {
        (self.asked, self.closing) = (asked, closing);
        self.inhibit = Arc::new(|| portal::inhibit("Copying files").map(|held| Box::new(held) as Box<dyn Any>));
        self.notify = Arc::new(portal::notify);
        self.pass_on = Arc::new(|request| {
            if let Err(e) = request::pass_on(request) {
                eprintln!("file-explorer: {e}");
            }
        });
    }

    /// Holds off sleep while something is `busy`, once.
    pub(super) fn keep_awake(&mut self, busy: bool) {
        if !busy {
            self.awake = None;
        } else if self.awake.is_none() {
            let (awake, over) = channel::<()>();
            let inhibit = self.inhibit.clone();
            std::thread::spawn(move || {
                if over.recv_timeout(SOON) == Err(RecvTimeoutError::Timeout) {
                    let _held = inhibit();
                    let _ = over.recv(); // until `awake` is dropped
                }
            });
            self.awake = Some(awake);
        }
    }

    pub(super) fn tell(&self, id: String, title: String, text: String) {
        let notify = self.notify.clone();
        std::thread::spawn(move || notify(&id, &title, &text));
    }
}

impl App {
    /// The first thing that is asked for: the pane shown is for it, and shows nothing until it is known what it is.
    pub(super) fn wait_for(&mut self, first: Request) {
        let pane = self.tabs.pane_mut();
        pane.starting = true;
        self.session.waits = Some((pane.id(), first.clone()));
        self.look_at(first);
    }

    fn look_at(&mut self, request: Request) {
        self.session.looking.push((request.clone(), Instant::now(), None));
        self.ask(Req::Show(request));
    }

    /// The worker has looked at it.
    pub(super) fn looked_at(&mut self, request: Request, found: Found) {
        let looking = &mut self.session.looking;
        // (One answer is for all who asked for the same.)
        let mut found = Some(found);
        looking.retain_mut(|(other, _, answer)| {
            let asked = *other == request && answer.is_none();
            if asked && found.is_some() {
                *answer = found.take();
                return true;
            }
            !asked
        });
        self.in_turn();
    }

    fn in_turn(&mut self) {
        let session = &mut self.session;
        while let Some(i) = session.looking.iter().position(|(_, since, found)| found.is_some() || since.elapsed() < IN_TURN) {
            if session.looking[i].2.is_none() {
                self.ctx.request_repaint_after(IN_TURN.saturating_sub(session.looking[i].1.elapsed()));
                return;
            }
            let (request, _, found) = session.looking.remove(i);
            session.found.extend(found.map(|found| (request, found)));
        }
    }

    /// Whether later launches are to go elsewhere. `going`: the window closes now.
    pub(super) fn refuse(&mut self, going: bool) {
        // Asked whether to stop the jobs and close, the user may say yes: what waits under that would be lost.
        let asks = self.asks_to_close();
        self.session.closing.store(going || asks || self.closing, Ordering::Relaxed);
        // Whoever asked for these was told that they are taken. Not what this window was itself started for: on a mount
        // that hangs, each window that is closed would start the next. Nor what was looked at for long without an answer;
        // what waited behind as many of those as are looked at at once was not looked at at all.
        if going {
            let session = &mut self.session;
            let mut begun = 0;
            let looking = session.looking.drain(..).filter(|(_, since, found)| {
                begun += found.is_none() as usize;
                found.is_some() || begun > worker::AT_ONCE || since.elapsed() < IN_TURN
            });
            let waiting: Vec<Request> = session.found.drain(..).map(|(request, _)| request).chain(looking.map(|(request, ..)| request)).chain(session.asked.try_iter()).collect();
            let own = session.waits.take().map(|(_, first)| first);
            waiting.into_iter().filter(|request| Some(request) != own.as_ref()).for_each(|request| (self.session.pass_on)(request));
        }
    }

    /// Something is typed, or will be in a moment: a field has the keyboard, or a name's is about to have it (again).
    pub(super) fn types(&self) -> bool {
        let soon = |renaming: &Renaming| renaming.fresh || renaming.covered || renaming.job.is_some();
        let pane = self.tabs.pane();
        // (Of an item that the filter hides there is no field to finish.)
        let name = pane.renaming.as_ref().is_some_and(|renaming| soon(renaming) && pane.entries().iter().any(|e| e.path == renaming.path));
        self.ctx.text_edit_focused() || name || self.sidebar.renaming.as_ref().is_some_and(soon) || self.to_rename.is_some() || self.jobs.iter().any(|row| row.names())
    }

    /// Said for as long as something asked for waits until the user has finished typing, or the folder shown does not answer.
    pub(super) fn waiting(&self) -> Option<&'static str> {
        if !self.session.found.is_empty() && self.sheet.is_none() && self.types() {
            return Some("A folder is waiting to be shown: finish typing");
        }
        // (One that has shown nothing yet says so in place of its entries.)
        let pane = self.tabs.pane();
        if pane.silent() && !pane.loading() {
            return Some(match () {
                _ if pane.crowded_out => "Too many folders do not answer: what is shown may be old",
                _ if pane.slow() => "This folder is slow to answer: what is shown may be old",
                _ => "This folder does not answer: what is shown may be old",
            });
        }
        let late = self.session.looking.iter().filter(|(_, since, found)| found.is_none() && since.elapsed() >= IN_TURN).count();
        (late > worker::AT_ONCE).then_some("Too many folders do not answer: what was asked for waits")
    }

    /// A key pressed just as something asked for was shown, or as a question went by itself, was meant for what was
    /// there before.
    pub(super) fn drop_stray_keys(&self) {
        let Some(shown) = self.session.shown else { return };
        self.ctx.input_mut(|i| {
            if i.time - shown < GRACE {
                i.events.retain(|event| !matches!(event, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_)));
            }
        });
    }

    /// Takes what was asked of the window since the last frame. Under a sheet it waits, which is about what is shown;
    /// and while something is typed, since the next key would act on what is selected instead.
    pub(super) fn hear_requests(&mut self) {
        while let Ok(request) = self.session.asked.try_recv() {
            self.look_at(request);
        }
        self.in_turn();
        // Nor while something is dragged: the drop would land on what is shown in place of what it was held over. Nor
        // while a button is down: a rubber band would be cut off.
        let held = self.ctx.input(|i| i.pointer.any_down());
        while self.sheet.is_none()
            && !self.closing
            && !self.types()
            && !self.drags.busy()
            && !held
            && let Some((_, found)) = self.session.found.pop_front()
        {
            self.show(found);
        }
    }

    /// Each folder in a tab, one that has it already or a new one, and the first of them shown.
    fn show(&mut self, found: Found) {
        let waits = self.session.waits.take();
        let waiting = |pane: &Pane| waits.as_ref().is_some_and(|(id, _)| *id == pane.id()) && pane.starting;
        let mut first = None;
        for (folder, items) in found.folders {
            let place = Place::Folder(folder);
            if self.tabs.show_pane(waiting) {
                *self.tabs.pane_mut() = Pane::with(place, self.settings.look());
            } else if !self.tabs.show(&place) {
                self.tabs.open(place);
            }
            let pane = self.tabs.pane_mut();
            first.get_or_insert(pane.id());
            if !items.is_empty() {
                pane.filtering = false;
                pane.set_filter("");
                pane.reveal_all(items);
            }
        }
        if let Some(first) = first {
            // What lay over the window was about what it showed before.
            egui::Popup::close_all(&self.ctx);
            self.quick = None;
            self.tabs.show_pane(|pane| pane.id() == first);
            self.turned();
            // (A window that was started for it had nothing else to type at.)
            if waits.is_none() {
                self.session.shown = Some(self.ctx.input(|i| i.time));
            }
        } else if self.tabs.show_pane(waiting) {
            self.tabs.pane_mut().starting = false;
            self.turned();
        }
        if let Some(news) = found.news {
            self.say(news);
            self.news = FAILED;
        }
        if !found.items.is_empty() {
            self.properties_of(found.items);
        }
    }

    /// Takes what was chosen in the settings: it is saved, and holds for what is open too.
    pub(super) fn choose(&mut self, new: Settings) {
        let was = std::mem::replace(&mut self.settings, new);
        let new = &self.settings;
        self.settings_saver.save(new.clone());
        self.tabs.set_look(new.look());
        for pane in self.tabs.panes_mut() {
            if new.folders_first != was.folders_first {
                pane.set_folders_first(new.folders_first);
            }
            if new.show_hidden != was.show_hidden {
                pane.set_hidden(new.show_hidden);
                if matches!(pane.place(), Place::Search { .. }) {
                    pane.again(pane.place().clone()); // whether it looks at them is said when it starts
                }
            }
            // Not a folder that is remembered with a view of its own.
            let own = pane.place().folder().is_some_and(|folder| new.per_folder_view && self.views.get(folder).is_some());
            if (new.view, new.zoom) != (was.view, was.zoom) && !own {
                pane.set_folders_view(new.view, new.zoom);
            }
        }
        if (new.thumbnails, new.thumbnail_limit_mb) != (was.thumbnails, was.thumbnail_limit_mb) {
            self.session.thumbs_due = Some(Instant::now() + PAUSE);
        }
        self.list(Pane::loading);
        self.describe_kinds();
    }

    /// What there is to do some time after a setting was changed.
    pub(super) fn hear_settings(&mut self) {
        match self.session.thumbs_due.map(|due| due.saturating_duration_since(Instant::now())) {
            Some(Duration::ZERO) => {
                self.session.thumbs_due = None;
                self.icons.thumbs = Thumbs::new(self.ctx.clone(), self.cache.clone(), &self.settings);
            }
            Some(left) => self.ctx.request_repaint_after(left),
            None => {}
        }
        // Whether they could be saved.
        while let Ok(error) = self.saves.try_recv() {
            if let (Some(error), false) = (&error, matches!(self.sheet, Some(Sheet::Settings(_)))) {
                self.say(error.clone());
                self.news = FAILED;
            }
            self.unsaved = error;
        }
    }

    /// Remembers how the folder shown is looked at now, if each is to have its own view.
    pub(super) fn keep_view(&mut self) {
        let pane = self.tabs.pane();
        if let Some(folder) = pane.place().folder().filter(|_| self.settings.per_folder_view) {
            self.views.set(folder, pane.folder_view());
            self.views_saver.save(self.views.clone());
        }
    }
}
