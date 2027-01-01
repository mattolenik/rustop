//! Opening: files with their applications, the terminal, and what the desktop's dialogs are for: another
//! application, a folder to copy or move to, an e-mail, a print. Each runs on a thread of its own: a dialog waits
//! for a person, and an application that does not start for seconds. What type a file is, is looked at before that
//! and apart (`Req::Types`): on a mount that hangs it is never known, which the status row then says.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, TextureHandle, TextureOptions};
use rustop_common::icons;

use super::sheets::{Confirm, Sheet, Then};
use super::{App, FAILED, SILENT};
use crate::apps::{self, Apps};
use crate::entry::{Entry, Kind};
use crate::mime;
use crate::ops::{Op, counted};
use crate::place::Place;
use crate::portal;
use crate::request;
use crate::worker::Req;

/// More files than this are opened only once it is asked.
const MANY: usize = 10;
/// The side of an application's icon in the menu, in points.
pub const ICON: f32 = 16.0;

/// With what files are opened.
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// The default application of each one's type.
    Default,
    /// What the person chooses, for each.
    Choose,
    /// This application, a desktop id.
    With(String),
}

/// What is asked of the desktop.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Start an application, a desktop id, with these files.
    Launch(String, Vec<PathBuf>),
    /// Have the person choose an application for a file, and open it. The answer is the file, None if it was cancelled.
    Choose(PathBuf),
    /// Open the terminal in a folder; with it the setting for its command.
    Terminal(PathBuf, String),
    /// A folder, the dialog having this title and beginning there. The answer is the one chosen, None if it was cancelled.
    Folder(String, Option<PathBuf>),
    Email(Vec<PathBuf>),
    Print(PathBuf),
    /// Make an application, a desktop id, the one that files of a type open with.
    SetDefault(String, String),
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
        Ask::Choose(file) => {
            let chosen = portal::open_with_chooser(&file).or_else(|e| {
                // Without a session bus there is no portal to ask.
                if rustop_common::portal::session().is_err() { apps::open(&file).map(|()| true) } else { Err(e) }
            });
            return chosen.map(|chosen| chosen.then_some(file));
        }
        Ask::Terminal(folder, setting) => apps::open_terminal(&folder, &setting),
        Ask::Folder(title, start) => return rustop_common::portal::choose_folder(&title, start.as_deref()),
        Ask::Email(files) => portal::email(&files),
        Ask::Print(file) => portal::print(&file),
        Ask::SetDefault(mime, app) => apps::set_default(&mime, &app),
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

/// What files of one type open with: for Properties.
pub struct OpensWith {
    pub mime: String,
    /// The first of `apps` is the type's default.
    pub default: bool,
    /// Never none.
    pub apps: Vec<Choice>,
}

/// What is started once a folder is chosen for it.
type Into = Box<dyn FnOnce(&Path) -> Vec<Op> + Send>;

/// What the threads have to say.
enum Told {
    Failed(String),
    /// No application is known for these.
    Undecided(Vec<PathBuf>),
    Closed(Dialog),
    /// A folder was chosen: what is to be done with it.
    Into(Into, PathBuf),
    /// For the menu with this number.
    Offered(u64, Vec<Choice>),
    /// For the sheet with this number.
    OpensWith(u64, Option<OpensWith>),
    /// The application picked in that sheet could not be made the default, and why.
    NotSet(u64, String),
}

/// What is done with files once the type of each is known.
#[derive(Clone, Copy, PartialEq)]
enum Typed {
    /// They are opened with their applications.
    Open,
    /// Their applications are offered in the menu with this number.
    Offer(u64),
    /// What they open with is told to the sheet with this number.
    OpensWith(u64),
}

/// Files whose types are being looked at.
pub(super) struct Typing {
    files: Vec<PathBuf>,
    then: Typed,
    pub(super) since: Instant,
    /// The status row has said that they give no answer.
    told: bool,
}

pub struct Opening {
    pub(super) desktop: Desktop,
    tell: Sender<Told>,
    told: Receiver<Told>,
    /// The kinds of dialog that are open: one of a kind at a time. (A portal that goes away with its dialog open ends the
    /// wait, `rustop_common::portal::request`, so its kind is let go.)
    open: HashSet<Dialog>,
    /// The applications for what the menu is of, None until they are known; and which menu that is, counted: the
    /// threads look at it too, and one that looks for an earlier menu's stops.
    pub offered: Option<Vec<Choice>>,
    menu: Arc<AtomicU64>,
    /// The files whose types the worker was asked for, each with what is then done with them.
    pub(super) typing: Vec<Typing>,
}

impl Opening {
    /// Starts nothing and opens no dialog until `start`.
    pub fn new() -> Opening {
        let (tell, told) = channel();
        let desktop = Desktop { ask: Arc::new(|_| Err("The desktop is not in use".into())), apps_for: |_| Apps::default(), look_up: |_| None };
        Opening { desktop, tell, told, open: HashSet::new(), offered: None, menu: Default::default(), typing: Vec::new() }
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

/// The files with their types, as the worker found them (`mime::to_open`).
type Types = Vec<(PathBuf, Result<String, String>)>;

/// Starts the default application of each file's type, each application once with all its files. The answer is the
/// files that have none, or one that is not there. What went wrong is told, and keeps none of the others from opening.
fn open_all(desktop: &Desktop, files: Types, tell: &dyn Fn(Told)) -> Vec<PathBuf> {
    let mut defaults: HashMap<String, Option<String>> = HashMap::new();
    let (mut launches, mut undecided): (Vec<(String, Vec<PathBuf>)>, Vec<PathBuf>) = Default::default();
    for (file, mime) in files {
        let mime = match mime {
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
        if (desktop.look_up)(&app).is_none() {
            tell(Told::Failed(format!("{app}, which these files open with, was not found")));
            undecided.extend(files);
        } else if let Err(e) = (desktop.ask)(Ask::Launch(app, files)) {
            tell(Told::Failed(e));
        }
    }
    undecided
}

/// The applications that open all files of these types, the default of the first one's type first. None once it is
/// no longer `wanted`.
pub(super) fn choices(desktop: &Desktop, ctx: &egui::Context, of: &[Result<String, String>], wanted: impl Fn() -> bool) -> Option<Vec<Choice>> {
    let mut types: HashSet<&String> = HashSet::new();
    let mut common: Option<Vec<String>> = None;
    for mime in of {
        if !wanted() {
            return None;
        }
        let Some(mime) = mime.as_ref().ok().filter(|mime| !types.contains(mime)) else { continue };
        let apps = (desktop.apps_for)(mime);
        types.insert(mime);
        let mut ids: Vec<String> = apps.default.into_iter().chain(apps.others).collect();
        if let Some(mut before) = common.take() {
            before.retain(|id| ids.contains(id));
            ids = before;
        }
        // The other files can add none.
        if ids.is_empty() {
            return Some(Vec::new());
        }
        common = Some(ids);
    }
    Some(named(desktop, ctx, common.unwrap_or_default()))
}

/// These applications with their names and icons, without those whose entry is not found.
fn named(desktop: &Desktop, ctx: &egui::Context, ids: Vec<String>) -> Vec<Choice> {
    let (roots, themes, px) = (icons::icon_roots(), icons::themes(rustop_common::cur().dark), (ICON * ctx.pixels_per_point()).round() as u32);
    // As the worker's icons: one that makes the decoder panic is only not shown.
    let icon = |name: &str| std::panic::catch_unwind(|| icons::load(&icons::find_app_icon(name, &roots, &themes, px)?, px)).ok().flatten();
    let choice = |id: String| {
        let (name, icon_name) = (desktop.look_up)(&id)?;
        let image = icon_name.and_then(|name| icon(&name));
        Some(Choice { icon: image.map(|image| ctx.load_texture(&id, image, TextureOptions::LINEAR)), id, name })
    };
    ids.into_iter().filter_map(choice).collect()
}

/// The one type of all these files, by which they open: None if they are of several, or one cannot be opened at all.
fn one_type(types: &[Result<String, String>]) -> Option<String> {
    let mime = types.first()?.clone().ok()?;
    types[1..].iter().all(|other| other.as_ref() == Ok(&mime)).then_some(mime)
}

/// The applications for a type, its default first: None if there is none at all, and for a folder: what opens folders
/// is for `rustop-mimeapps.list` to say, and `gio` would change it for every session but this one.
fn opens_with(desktop: &Desktop, ctx: &egui::Context, mime: String) -> Option<OpensWith> {
    if mime == "inode/directory" {
        return None;
    }
    let apps = (desktop.apps_for)(&mime);
    let listed = named(desktop, ctx, apps.default.iter().cloned().chain(apps.others).collect());
    let default = listed.first().is_some_and(|first| Some(&first.id) == apps.default.as_ref());
    (!listed.is_empty()).then_some(OpensWith { mime, default, apps: listed })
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

    /// Has the worker look what type each of these files is, after which `then` is done with them. Asked a second
    /// time while that is looked at, they are not looked at twice, and opened once: on a mount that hangs every press
    /// would be another thread that never ends.
    fn type_files(&mut self, files: Vec<PathBuf>, then: Typed) {
        let typing = &mut self.opening.typing;
        // One menu at a time: what the one before was of is no longer waited for.
        if let Typed::Offer(_) = then {
            typing.retain(|other| !matches!(other.then, Typed::Offer(_)) || other.files == files);
        }
        let kind = std::mem::discriminant(&then);
        let asked = typing.iter().position(|other| other.files == files && std::mem::discriminant(&other.then) == kind);
        if let Some(asked) = asked.filter(|&i| typing[i].since.elapsed() < SILENT) {
            return typing[asked].then = then;
        }
        // (Long ago: it is asked again, and the worker decides whether that is another thread.)
        asked.map(|i| typing.remove(i));
        typing.push(Typing { files: files.clone(), then, since: Instant::now(), told: false });
        self.ask(Req::Types(files));
    }

    /// The worker's answer: what was to be done with these files is done, on a thread of its own.
    pub(super) fn types_found(&mut self, files: Vec<PathBuf>, types: Vec<Result<String, String>>) {
        let (done, rest) = std::mem::take(&mut self.opening.typing).into_iter().partition(|typing| typing.files == files);
        self.opening.typing = rest;
        let done: Vec<Typing> = done;
        for Typing { then, .. } in done {
            let (ctx, types) = (self.ctx.clone(), types.clone());
            match then {
                Typed::Open => {
                    let files: Types = files.iter().cloned().zip(types).collect();
                    self.aside(move |desktop, tell| {
                        let undecided = open_all(desktop, files, tell);
                        if !undecided.is_empty() {
                            tell(Told::Undecided(undecided));
                        }
                    });
                }
                Typed::Offer(menu) => {
                    let now = self.opening.menu.clone();
                    self.aside(move |desktop, tell| {
                        if let Some(choices) = choices(desktop, &ctx, &types, || now.load(Ordering::Relaxed) == menu) {
                            tell(Told::Offered(menu, choices));
                        }
                    });
                }
                Typed::OpensWith(sheet) => self.aside(move |desktop, tell| tell(Told::OpensWith(sheet, one_type(&types).and_then(|mime| opens_with(desktop, &ctx, mime))))),
            }
        }
    }

    /// When it is to be said that files whose types are looked at give no answer.
    pub(super) fn types_due(&self) -> Option<Duration> {
        self.opening.typing.iter().filter(|typing| !typing.told).map(|typing| SILENT.saturating_sub(typing.since.elapsed())).min()
    }

    /// Takes what the threads have to say.
    pub(super) fn hear_opening(&mut self) {
        // What was to be opened, or have its menu, and is on a mount that hangs.
        let mut silent = self.opening.typing.iter_mut().filter(|typing| !typing.told && typing.since.elapsed() >= SILENT).peekable();
        if let Some(line) = silent.peek().map(|typing| format!("{} does not answer", counted(typing.files.iter()))) {
            silent.for_each(|typing| typing.told = true);
            self.say(line);
            self.news = FAILED;
        }
        while let Ok(told) = self.opening.told.try_recv() {
            match told {
                Told::Failed(error) => {
                    self.say(error);
                    self.news = FAILED;
                }
                Told::Undecided(files) => self.choose_app(files),
                Told::Closed(which) => drop(self.opening.open.remove(&which)),
                // Chosen by its path, a folder in a trash takes nothing either.
                Told::Into(_, folder) if self.holds(&folder) => {
                    self.say(super::trashed::UNCHANGED.into());
                    self.news = FAILED;
                }
                Told::Into(ops, folder) => {
                    for op in ops(&folder) {
                        self.start(op);
                    }
                }
                Told::Offered(menu, choices) if menu == self.opening.menu.load(Ordering::Relaxed) => self.opening.offered = Some(choices),
                Told::Offered(..) => {}
                Told::OpensWith(sheet, found) => {
                    if let (Some(Sheet::Properties(of)), true) = (&mut self.sheet, sheet == self.sheet_opened.0) {
                        (of.opens, of.unset) = (found, None);
                    }
                }
                // Said where it was asked for, if that sheet is still there.
                Told::NotSet(sheet, why) => match (&mut self.sheet, sheet == self.sheet_opened.0) {
                    (Some(Sheet::Properties(of)), true) => of.unset = Some(why),
                    _ => {
                        self.say(why);
                        self.news = FAILED;
                    }
                },
            }
        }
    }

    /// Goes into the one folder, or opens the files among these entries with their applications.
    /// Of several, each folder is shown in a tab of its own, as many as a launch opens at most.
    pub(super) fn open_entries(&mut self, which: &[usize]) {
        let entries = self.tabs.pane().entries();
        if let [i] = which
            && entries[*i].kind == Kind::Folder
        {
            return self.go(Place::Folder(entries[*i].path.clone()));
        }
        let (folders, files): (Vec<_>, Vec<_>) = which.iter().map(|&i| &entries[i]).partition(|e| e.kind == Kind::Folder);
        let paths = |entries: Vec<&Entry>| entries.into_iter().map(|e| e.path.clone()).collect::<Vec<PathBuf>>();
        let (folders, files) = (paths(folders), paths(files));
        // Not files that the Trash lists.
        if !files.is_empty() && !self.kept_shut(files.len()) {
            self.open_files(files, How::Default);
        }
        if folders.is_empty() {
            return;
        }
        let more = folders.len().saturating_sub(request::MOST);
        // The first is shown, as of those that a launch opens.
        let first = self.tabs.active() + 1;
        for folder in folders.into_iter().take(request::MOST) {
            self.tabs.open(Place::Folder(folder));
        }
        self.tabs.activate(first);
        self.turned();
        if let Some(more) = request::too_many(more) {
            self.say(more);
            self.news = FAILED;
        }
    }

    /// Asks first if they are many: an application can take one file only, and is then started for each.
    fn open_files(&mut self, files: Vec<PathBuf>, how: How) {
        if files.len() <= MANY {
            return self.open_now(files, how);
        }
        let title = format!("Open {} files?", crate::names::count(files.len() as u64));
        self.confirm(Confirm { title, detail: "", no: "Cancel", yes: "Open", enter_is_yes: true, then: Then::Open(files, how) });
    }

    pub(super) fn open_now(&mut self, files: Vec<PathBuf>, how: How) {
        match how {
            How::Choose => self.choose_app(files),
            How::Default => self.type_files(files, Typed::Open),
            How::With(app) => self.aside(move |desktop, tell| {
                if let Err(e) = (desktop.ask)(Ask::Launch(app, files)) {
                    tell(Told::Failed(e));
                }
            }),
        }
    }

    /// The portal's dialog, for one file after the other, until one is cancelled.
    fn choose_app(&mut self, files: Vec<PathBuf>) {
        self.dialog(Dialog::Application, move |desktop, tell| {
            for file in files {
                match (desktop.ask)(Ask::Choose(file)) {
                    Ok(Some(_)) => {}
                    Ok(None) => return,
                    Err(e) => tell(Told::Failed(e)),
                }
            }
        });
    }

    /// What is selected, with this application, or with one that the person chooses.
    pub(super) fn open_with(&mut self, app: Option<String>) {
        let files = self.tabs.pane().selected_paths();
        if !files.is_empty() {
            self.open_files(files, app.map_or(How::Choose, How::With));
        }
    }

    /// The selection's menu opens: which applications are for it is found out.
    pub(super) fn offer_apps(&mut self) {
        let menu = self.opening.menu.fetch_add(1, Ordering::Relaxed) + 1;
        self.opening.offered = None;
        // (What is not opened where it lies has no such menu.)
        let files = if self.shut() { Vec::new() } else { self.tabs.pane().selected_paths() };
        // shortcut: the type of every file selected is looked at, also after the menu is closed or when the first has no application; have the worker stop at either if menus of tens of thousands of files are felt.
        if !files.is_empty() {
            self.type_files(files, Typed::Offer(menu));
        }
    }

    /// Finds out what these open with, for the Properties sheet that was opened last.
    // shortcut: it looks at every file also after the sheet is closed; have it hear of that if tens of thousands are ever asked about.
    pub(super) fn look_up_opens_with(&mut self, files: Vec<PathBuf>) {
        self.type_files(files, Typed::OpensWith(self.sheet_opened.0));
    }

    /// Makes an application the one that a type opens with, and tells the sheet what the type opens with then.
    pub(super) fn set_default(&mut self, mime: String, app: String) {
        let (sheet, ctx, list) = (self.sheet_opened.0, self.ctx.clone(), self.roots.config.join("rustop-mimeapps.list"));
        self.aside(move |desktop, tell| match (desktop.ask)(Ask::SetDefault(mime.clone(), app.clone())) {
            Ok(_) => {
                // Named only if it is that one: in another session it can be another list.
                let names = std::fs::read_to_string(&list).is_ok_and(|text| text.lines().any(|line| line.split_once('=').is_some_and(|(key, _)| key.trim() == mime)));
                let found = opens_with(desktop, &ctx, mime);
                let set = found.as_ref().is_some_and(|found| found.default && found.apps[0].id == app);
                tell(Told::OpensWith(sheet, found));
                // `gio` writes `mimeapps.list` and calls that done, also where the session's own list outranks it.
                if !set {
                    let why = if names { "The session's own list names another: rustop-mimeapps.list" } else { "Another list of this session names another program for this type" };
                    tell(Told::NotSet(sheet, why.into()));
                }
            }
            Err(e) => tell(Told::NotSet(sheet, e)),
        });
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
        let pane = self.tabs.pane();
        // Each by the name shown: in the Trash the file's own can be another.
        let (paths, names): (Vec<PathBuf>, Vec<PathBuf>) = pane.selected().into_iter().map(|i| &pane.entries()[i]).map(|e| (e.path.clone(), PathBuf::from(&e.name))).unzip();
        if paths.is_empty() {
            return;
        }
        let title = format!("{verb} {} to", counted(names.iter()));
        // What the Trash lists is copied as the item that is listed now (`App::copy_out`): the folder is chosen later.
        let items = self.copy_out(Path::new("")).map(|out| if let Op::CopyOut(items) = out { items } else { Vec::new() });
        self.choose_folder(title, move |folder| match items {
            Some(items) => vec![Op::CopyOut(items.into_iter().map(|item| crate::trash::Item { original: folder.join(&item.original), ..item }).collect())],
            None => vec![op(paths.into_iter().zip(names).map(|(path, name)| (path, folder.join(name))).collect())],
        });
    }

    /// Asks for a folder in the desktop's dialog, which begins in the folder shown or searched; `ops` are then started,
    /// unless the folder chosen is in a trash (`hear_opening`).
    pub(super) fn choose_folder(&mut self, title: String, ops: impl FnOnce(&Path) -> Vec<Op> + Send + 'static) {
        // Not in a trashed folder, where nothing can be put: at Home then.
        let start = match self.tabs.pane().place().base() {
            Some(folder) if self.holds(folder) => Some(self.roots.home.clone()),
            folder => folder.map(ToOwned::to_owned),
        };
        self.dialog(Dialog::Folder, move |desktop, tell| match (desktop.ask)(Ask::Folder(title, start)) {
            Ok(Some(folder)) => tell(Told::Into(Box::new(ops), folder)),
            Ok(None) => {}
            Err(e) => tell(Told::Failed(e)),
        });
    }

    /// Whether something is selected and all of it is files, which can be attached to an e-mail.
    pub(super) fn only_files(&self) -> bool {
        let pane = self.tabs.pane();
        let selected = pane.selected();
        !selected.is_empty() && selected.iter().map(|&i| &pane.entries()[i]).all(|e| e.kind == Kind::File && !e.broken)
    }

    pub(super) fn email(&mut self) {
        if self.only_files() {
            let files = self.tabs.pane().selected_paths();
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
