//! The window as a part of the session: what later launches and other programs ask it to show, and what it asks of the
//! desktop while jobs run, to hold off sleep and to say that a long one has ended.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use eframe::egui;

use super::sheets::Sheet;
use super::{App, FAILED};
use crate::ipc::Request;
use crate::pane::Pane;
use crate::place::Place;
use crate::portal;
use crate::request::Found;
use crate::settings::Settings;
use crate::thumbs::Thumbs;
use crate::worker::Req;

/// Sleep is held off for a job that takes longer than this: not for each rename.
const SOON: Duration = Duration::from_millis(300);

/// What is held for as long as it lives.
type Held = Option<Box<dyn Any>>;
/// Given a notification's id, its title and its text.
type Notify = dyn Fn(&str, &str, &str) + Send + Sync;

pub struct Session {
    /// What is asked for, as it comes.
    pub asked: Receiver<Request>,
    /// What that came to, until no sheet is over the window.
    pub(super) found: VecDeque<Found>,
    /// The pane, by its id, that stands empty for the first thing asked for.
    waits: Option<u64>,
    /// While jobs run. Sleep is held off until it is dropped.
    awake: Option<Sender<()>>,
    /// The two calls of the portals, which block.
    pub(super) inhibit: Arc<dyn Fn() -> Held + Send + Sync>,
    pub(super) notify: Arc<Notify>,
}

impl Session {
    /// One that asks nothing of the desktop.
    pub fn new() -> Session {
        Session { asked: channel().1, found: VecDeque::new(), waits: None, awake: None, inhibit: Arc::new(|| None), notify: Arc::new(|_, _, _| {}) }
    }

    /// From now on it does.
    pub fn start(&mut self, asked: Receiver<Request>) {
        self.asked = asked;
        self.inhibit = Arc::new(|| portal::inhibit("Copying files").map(|held| Box::new(held) as Box<dyn Any>));
        self.notify = Arc::new(portal::notify);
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
        self.session.waits = Some(pane.id());
        self.ask(Req::Show(first));
    }

    /// Takes what was asked of the window since the last frame. Under a sheet it waits: the sheet is about what is shown.
    pub(super) fn hear_requests(&mut self) {
        while let Ok(request) = self.session.asked.try_recv() {
            self.ask(Req::Show(request));
        }
        while self.sheet.is_none()
            && let Some(found) = self.session.found.pop_front()
        {
            self.show(found);
        }
    }

    /// Each folder in a tab, one that has it already or a new one, and the first of them shown.
    fn show(&mut self, found: Found) {
        let waits = self.session.waits.take();
        let waiting = |pane: &Pane| Some(pane.id()) == waits && pane.starting;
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
            self.icons.thumbs = Thumbs::new(self.ctx.clone(), self.cache.clone(), new);
        }
        self.list(Pane::loading);
        self.describe_kinds();
    }

    /// Whether the settings could be saved is known.
    pub(super) fn hear_saved(&mut self) {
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
