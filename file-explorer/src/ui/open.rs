//! Opening: files with their applications, the terminal, and what the desktop's dialogs are for: another
//! application, a folder to copy or move to, an e-mail, a print. Each runs on a thread of its own: a dialog waits
//! for a person, and an application that does not start for seconds.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, TextureHandle, TextureOptions};
use rustop_common::icons;

use super::act::counted;
use super::sheets::{Confirm, Then};
use super::{App, FAILED};
use crate::apps::{self, Apps};
use crate::entry::Kind;
use crate::mime;
use crate::ops::{self, Op};
use crate::place::Place;
use crate::portal;

/// More files than this are opened only once it is asked.
const MANY: usize = 10;
/// The side of an application's icon in the menu, in points.
pub const ICON: f32 = 16.0;

/// What is asked of the desktop. Only `Folder` has an answer: what was chosen, if it was not cancelled.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Start an application, a desktop id, with these files.
    Launch(String, Vec<PathBuf>),
    /// Have the person choose an application for a file, and open it.
    Choose(PathBuf),
    /// Open the terminal in a folder; with it the setting for its command.
    Terminal(PathBuf, String),
    /// A folder, the dialog having this title and beginning there.
    Folder(String, Option<PathBuf>),
    Email(Vec<PathBuf>),
    Print(PathBuf),
}

type Answer = Result<Option<PathBuf>, String>;
/// An application's name and its icon's name.
type Found = Option<(String, Option<String>)>;

/// The desktop the window runs in. Tests have a stand-in, which starts nothing and opens no dialog.
#[derive(Clone)]
pub struct Desktop {
    pub ask: Arc<dyn Fn(Ask) -> Answer + Send + Sync>,
    /// The applications for a type, and what one is called.
    pub apps_for: fn(&str) -> Apps,
    pub look_up: fn(&str) -> Found,
}

fn ask(ask: Ask) -> Answer {
    match ask {
        Ask::Launch(app, files) => apps::launch(&app, &files),
        Ask::Choose(file) => portal::open_with_chooser(&file).or_else(|e| {
            // Without a session bus there is no portal to ask.
            if rustop_common::portal::session().is_err() { apps::open(&file) } else { Err(e) }
        }),
        Ask::Terminal(folder, setting) => apps::open_terminal(&folder, &setting),
        Ask::Folder(title, start) => return rustop_common::portal::choose_folder(&title, start.as_deref()),
        Ask::Email(files) => portal::email(&files),
        Ask::Print(file) => portal::print(&file),
    }
    .map(|()| None)
}

/// The dialogs, of each of which one is open at a time.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Dialog {
    Application,
    Folder,
    Email,
    Print,
}

/// An application in the menu.
pub struct Choice {
    pub id: String,
    pub name: String,
    pub icon: Option<TextureHandle>,
}

/// What the threads have to say.
enum Told {
    Failed(String),
    /// No application is known for these.
    Undecided(Vec<PathBuf>),
    Closed(Dialog),
    /// These go into the folder that was chosen.
    Into(fn(Vec<(PathBuf, PathBuf)>) -> Op, Vec<PathBuf>, PathBuf),
    /// For the menu with this number.
    Offered(u64, Vec<Choice>),
}

pub struct Opening {
    pub(super) desktop: Desktop,
    tell: Sender<Told>,
    told: Receiver<Told>,
    // shortcut: a portal that dies with its dialog open never answers, and that kind of dialog is then not opened again by this window; have `portal::request` watch the portal's name if it happens.
    open: HashSet<Dialog>,
    /// The applications for what the menu is of, None until they are known; and which menu that is, counted.
    pub offered: Option<Vec<Choice>>,
    menu: u64,
}

impl Opening {
    /// Starts nothing and opens no dialog until `start`.
    pub fn new() -> Opening {
        let (tell, told) = channel();
        let desktop = Desktop { ask: Arc::new(|_| Err("The desktop is not in use".into())), apps_for: |_| Apps::default(), look_up: |_| None };
        Opening { desktop, tell, told, open: HashSet::new(), offered: None, menu: 0 }
    }

    /// From now on the desktop is the session's.
    pub fn start(&mut self) {
        self.desktop = Desktop { ask: Arc::new(ask), apps_for: apps::apps_for, look_up: apps::look_up };
    }

    /// Whether no dialog is open.
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.open.is_empty()
    }
}

/// Starts the default application of each file's type, each application once with all its files. The answer is the
/// files that have none. What went wrong is told, and keeps none of the others from opening.
fn open_all(desktop: &Desktop, files: Vec<PathBuf>, tell: &dyn Fn(Told)) -> Vec<PathBuf> {
    let mut defaults: HashMap<String, Option<String>> = HashMap::new();
    let (mut launches, mut undecided): (Vec<(String, Vec<PathBuf>)>, Vec<PathBuf>) = Default::default();
    for file in files {
        let mime = match mime::to_open(&file) {
            Ok(mime) => mime,
            Err(e) => {
                tell(Told::Failed(e));
                continue;
            }
        };
        match defaults.entry(mime).or_insert_with_key(|mime| (desktop.apps_for)(mime).default) {
            None => undecided.push(file),
            Some(app) => match launches.iter_mut().find(|(other, _)| other == app) {
                Some((_, files)) => files.push(file),
                None => launches.push((app.clone(), vec![file])),
            },
        }
    }
    for (app, files) in launches {
        if let Err(e) = (desktop.ask)(Ask::Launch(app, files)) {
            tell(Told::Failed(e));
        }
    }
    undecided
}

/// The applications that open all of these, the default of the first one's type first.
fn choices(desktop: &Desktop, ctx: &egui::Context, files: &[PathBuf]) -> Vec<Choice> {
    let mut types: Vec<String> = Vec::new();
    for mime in files.iter().filter_map(|file| mime::to_open(file).ok()) {
        if !types.contains(&mime) {
            types.push(mime);
        }
    }
    let all = |mime: &String| {
        let apps = (desktop.apps_for)(mime);
        apps.default.into_iter().chain(apps.others).collect::<Vec<_>>()
    };
    let mut lists = types.iter().map(all);
    let mut ids = lists.next().unwrap_or_default();
    lists.for_each(|list| ids.retain(|id| list.contains(id)));
    let (roots, themes, px) = (icons::icon_roots(), crate::worker::themes(rustop_common::cur().dark), (ICON * ctx.pixels_per_point()).round() as u32);
    // As the worker's icons: one that makes the decoder panic is only not shown.
    let icon = |name: &str| std::panic::catch_unwind(|| icons::load(&icons::find_app_icon(name, &roots, &themes, px)?, px)).ok().flatten();
    let choice = |id: String| {
        let (name, icon_name) = (desktop.look_up)(&id)?;
        let image = icon_name.and_then(|name| icon(&name));
        Some(Choice { icon: image.map(|image| ctx.load_texture(&id, image, TextureOptions::LINEAR)), id, name })
    };
    ids.into_iter().filter_map(choice).collect()
}

impl App {
    /// Has it done on a thread of its own, which tells what comes of it.
    fn aside(&self, work: impl FnOnce(&Desktop, &dyn Fn(Told)) + Send + 'static) {
        let (ctx, desktop, tell) = (self.ctx.clone(), self.opening.desktop.clone(), self.opening.tell.clone());
        std::thread::spawn(move || {
            work(&desktop, &|told| {
                // The window is gone if nobody takes it.
                let _ = tell.send(told);
                ctx.request_repaint();
            });
        });
    }

    /// The same for what opens a dialog, unless one of its kind is open.
    fn dialog(&mut self, which: Dialog, work: impl FnOnce(&Desktop, &dyn Fn(Told)) + Send + 'static) {
        if !self.opening.open.insert(which) {
            return self.say("A dialog for that is open already".into());
        }
        self.aside(move |desktop, tell| {
            work(desktop, tell);
            tell(Told::Closed(which));
        });
    }

    /// Takes what the threads have to say.
    pub(super) fn hear_opening(&mut self) {
        while let Ok(told) = self.opening.told.try_recv() {
            match told {
                Told::Failed(error) => {
                    self.say(error);
                    self.news = FAILED;
                }
                Told::Undecided(files) => self.choose_app(files),
                Told::Closed(which) => drop(self.opening.open.remove(&which)),
                Told::Into(op, paths, folder) => drop(self.start(op(ops::into(&paths, &folder)))),
                Told::Offered(menu, choices) if menu == self.opening.menu => self.opening.offered = Some(choices),
                Told::Offered(..) => {}
            }
        }
    }

    /// Goes into the one folder, or opens the files among these entries with their applications.
    // shortcut: of several, the folders are left alone; open each in a tab if that is missed.
    pub(super) fn open_entries(&mut self, which: &[usize]) {
        let entries = self.tabs.pane().entries();
        if let [i] = which
            && entries[*i].kind == Kind::Folder
        {
            return self.go(Place::Folder(entries[*i].path.clone()));
        }
        let files: Vec<PathBuf> = which.iter().map(|&i| &entries[i]).filter(|e| e.kind != Kind::Folder).map(|e| e.path.clone()).collect();
        match (files.is_empty(), which.is_empty()) {
            (false, _) => self.open_files(files, false),
            (true, false) => self.say("Folders are opened one at a time".into()),
            _ => {}
        }
    }

    /// Asks first if they are many. `choose`: the person says with which application, for each.
    fn open_files(&mut self, files: Vec<PathBuf>, choose: bool) {
        if files.len() <= MANY {
            return self.open_now(files, choose);
        }
        let title = format!("Open {} files?", files.len());
        self.confirm(Confirm { title, detail: "", no: "Cancel", yes: "Open", enter_is_yes: true, then: Then::Open(files, choose) });
    }

    pub(super) fn open_now(&mut self, files: Vec<PathBuf>, choose: bool) {
        if choose {
            return self.choose_app(files);
        }
        self.aside(move |desktop, tell| {
            let undecided = open_all(desktop, files, tell);
            if !undecided.is_empty() {
                tell(Told::Undecided(undecided));
            }
        });
    }

    /// The portal's dialog, for one file after the other.
    fn choose_app(&mut self, files: Vec<PathBuf>) {
        self.dialog(Dialog::Application, move |desktop, tell| {
            for file in files {
                if let Err(e) = (desktop.ask)(Ask::Choose(file)) {
                    tell(Told::Failed(e));
                }
            }
        });
    }

    /// What is selected, with this application, or with one that the person chooses.
    pub(super) fn open_with(&mut self, app: Option<String>) {
        let files = self.selected_outside_trash();
        match app {
            _ if files.is_empty() => {}
            None => self.open_files(files, true),
            Some(app) => self.aside(move |desktop, tell| {
                if let Err(e) = (desktop.ask)(Ask::Launch(app, files)) {
                    tell(Told::Failed(e));
                }
            }),
        }
    }

    /// The selection's menu opens: which applications are for it is found out.
    pub(super) fn offer_apps(&mut self) {
        self.opening.menu += 1;
        self.opening.offered = None;
        let (menu, files, ctx) = (self.opening.menu, self.selected_outside_trash(), self.ctx.clone());
        if !files.is_empty() {
            self.aside(move |desktop, tell| tell(Told::Offered(menu, choices(desktop, &ctx, &files))));
        }
    }

    /// In the folder shown, or the one searched.
    pub(super) fn open_terminal(&mut self) {
        let Some(folder) = self.tabs.pane().place().base().map(ToOwned::to_owned) else { return };
        let setting = self.settings.terminal.clone();
        self.aside(move |desktop, tell| {
            if let Err(e) = (desktop.ask)(Ask::Terminal(folder, setting)) {
                tell(Told::Failed(e));
            }
        });
    }

    /// What is selected now, copied or moved into a folder that the person chooses. `verb`: "Copy" or "Move".
    pub(super) fn send_to(&mut self, verb: &str, op: fn(Vec<(PathBuf, PathBuf)>) -> Op) {
        let paths = self.selected_outside_trash();
        if paths.is_empty() {
            return;
        }
        let title = format!("{verb} {} to", counted(&paths));
        let start = self.tabs.pane().place().base().map(ToOwned::to_owned);
        self.dialog(Dialog::Folder, move |desktop, tell| match (desktop.ask)(Ask::Folder(title, start)) {
            Ok(Some(folder)) => tell(Told::Into(op, paths, folder)),
            Ok(None) => {}
            Err(e) => tell(Told::Failed(e)),
        });
    }

    /// What is selected, if all of it is files, which can be attached to an e-mail.
    pub(super) fn selected_files(&self) -> Option<Vec<PathBuf>> {
        let pane = self.tabs.pane();
        let selected = pane.selected();
        let files = selected.iter().map(|&i| &pane.entries()[i]).map(|e| (e.kind == Kind::File && !e.broken).then(|| e.path.clone())).collect::<Option<Vec<_>>>();
        files.filter(|files| !files.is_empty())
    }

    pub(super) fn email(&mut self) {
        if let Some(files) = self.selected_files() {
            self.dialog(Dialog::Email, move |desktop, tell| {
                if let Err(e) = (desktop.ask)(Ask::Email(files)) {
                    tell(Told::Failed(e));
                }
            });
        }
    }

    /// The one selected thing, if it is a PDF, which the portal can print.
    pub(super) fn chosen_pdf(&self) -> Option<PathBuf> {
        let pane = self.tabs.pane();
        let [i] = pane.selected()[..] else { return None };
        Some(&pane.entries()[i]).filter(|e| !e.broken && mime::of(e) == "application/pdf").map(|e| e.path.clone())
    }

    pub(super) fn print(&mut self) {
        if let Some(file) = self.chosen_pdf() {
            self.dialog(Dialog::Print, move |desktop, tell| {
                if let Err(e) = (desktop.ask)(Ask::Print(file)) {
                    tell(Told::Failed(e));
                }
            });
        }
    }
}
