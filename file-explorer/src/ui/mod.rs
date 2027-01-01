//! The window: the tabs, the toolbar, the sidebar and the panes, and the status row; what the
//! worker answers, and what each command does.

mod columns;
mod devices;
mod act;
mod clip;
mod grid;
mod items;
mod jobs;
mod keys;
mod list;
mod marks;
mod menu;
mod preview;
mod quicklook;
mod search;
mod rename;
mod sheets;
mod sidebar;
mod status;
mod tabs;
mod textures;
mod toolbar;
mod trashed;
mod session;
mod open;
mod drag;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, PointerButton, Rect, Sense, Stroke, ViewportCommand, pos2, vec2};
use rustop_common::dialog::files::{PathField, Roots, part};
use rustop_common::dialog::frame;
use rustop_common::{MARGIN, cur};

use crate::args::Launch;
use crate::cmd::{self, Cmd};
use crate::entry::Entry;
use crate::mime;
use crate::names;
use crate::ops::Op;
use crate::order::{GroupBy, Ordered, Sort, SortKey};
use crate::pane::{self, Pane, Scroll, View};
use crate::place::Place;
use crate::request;
use crate::ipc::Request;
use crate::settings::{self, FolderView, Saver, Settings, State, Views};
use crate::tabs::Tabs;
use crate::thumbs::Thumbs;
use crate::trash;
use crate::watch::Watcher;
use crate::worker::{self, Edit, Found, Reply, Req, Requests};

/// The window's size while it floats, and the least it can have then; tiled, sway decides.
pub const WIDTH: f32 = 1100.0;
pub const HEIGHT: f32 = 700.0;
pub const MIN: [f32; 2] = [520.0, 360.0];

/// A narrower window has no sidebar.
const NARROW: f32 = 620.0;
/// Above and below the toolbar.
const PAD: f32 = 8.0;
/// Left and right of the view: a row's own padding puts its text at the window's margin.
const INSET: f32 = 4.0;
/// The row over each pane of a split tab, with its folder's name.
const HEADER: f32 = 25.0;
/// How long a folder may take before that is said.
const SLOW: Duration = Duration::from_millis(300);
/// After so long it is said to give no answer: a mount can hang for ever. It is still listed if it does.
pub const SILENT: Duration = Duration::from_secs(10);
/// Until then the folder shown is only said to be slow: a share far away takes longer than `SILENT` for a few dozen entries.
pub const DEAD: Duration = Duration::from_secs(60);
/// How long the status row says what just happened.
const NEWS: Duration = Duration::from_secs(2);
/// How long it says why something could not be done to a volume: UDisks2's sentences are long.
const FAILED: Duration = Duration::from_secs(8);
/// A scroll handle is at least so long.
const HANDLE: f32 = 24.0;
/// So many points on a touchpad are one icon size.
const PINCH: f32 = 60.0;

pub struct App {
    ctx: egui::Context,
    roots: Roots,
    settings: Settings,
    tabs: Tabs,
    /// Where the panes of the active tab were drawn last.
    panes: Vec<Rect>,
    requests: Requests,
    replies: Receiver<Reply>,
    icons: textures::Icons,
    /// The types whose descriptions were asked for.
    described: HashSet<String>,
    /// How far Ctrl and the wheel have turned towards the next icon size, in steps of it.
    wheel: f32,
    /// The location of the pane with the focus, while it is a text field.
    location: Option<PathField>,
    /// The path that Tab asked to have completed, and when, until its answer comes.
    completing: Option<(String, Instant)>,
    /// What a crumb's menu shows.
    inside: Option<toolbar::FoldersIn>,
    sidebar: sidebar::Sidebar,
    preview: preview::Preview,
    /// How the window is left, and what of that the saver has.
    state: State,
    saved: State,
    saver: Saver<State>,
    /// What just happened, for the status row, and when.
    said: Option<(String, Instant)>,
    /// Tells of changes in the folders shown, which are then read again.
    watcher: Watcher,
    changed: Arc<Mutex<HashSet<PathBuf>>>,
    /// The keys that wait for their turn.
    keys: keys::Keys,
    /// While it covers the window.
    quick: Option<quicklook::QuickLook>,
    /// The search field, and what the searches find.
    field: search::Field,
    searches: search::Searches,
    /// The volumes, and the free space.
    devices: devices::Devices,
    /// How long the status row says what it says now.
    news: Duration,
    /// The operations that run, and those that ended with something to say.
    jobs: Vec<jobs::Row>,
    /// What undoes the last operations, the latest last, and what does those undone again.
    undo: Vec<Op>,
    redo: Vec<Op>,
    /// What is asked over the window.
    sheet: Option<sheets::Sheet>,
    /// The jobs are being stopped, and the window closes once they have ended.
    closing: bool,
    /// What a job made a moment ago, to be put into rename once it is listed.
    to_rename: Option<(PathBuf, Instant)>,
    /// The files New file offers, and whether a menu was open in the frame before: they are read as one opens.
    templates: Vec<PathBuf>,
    menus: bool,
    /// Which sheet this is, counted, and when it came, by egui's clock: each is another to egui, and none is
    /// answered in its first moment.
    sheet_opened: (u64, f64),
    /// What the status row says is of something Undo takes back: it ends in a button for that.
    offers_undo: bool,
    /// There are files on the clipboard, as far as is known.
    pasteable: bool,
    /// How often a text was asked for to paste into a field, and the one that is under way.
    texts_asked: u64,
    field_paste: Option<clip::FieldPaste>,
    /// The home trash, and how many things all the trashes have, as far as is known.
    trash_home: PathBuf,
    trash_count: usize,
    /// What the open context menu offers of archives, and what it was opened for.
    packs: Option<sheets::Packs>,
    menu_for: Option<menu::For>,
    /// What others ask of the window, and it of the desktop.
    session: session::Session,
    /// Where the thumbnails are.
    cache: PathBuf,
    /// Writes the settings; what comes of each time, an error or none, and why they are not saved now.
    settings_saver: Saver<Settings>,
    saves: Receiver<Option<String>>,
    unsaved: Option<String>,
    /// How each folder was looked at, for when that is to be remembered.
    views: Views,
    views_saver: Saver<Views>,
    /// The window was closed while jobs ran, and the user is still to be asked about that.
    close_asked: bool,
    /// The question before closing lies over another sheet. That one stays where it is meanwhile, under its own number:
    /// what the worker answers for it still finds it, and what was typed in it is there when it is seen again.
    closing_over: bool,
    /// The number of the last choice made in a pane as this frame began (`pane::last_choice`): what a press in this
    /// frame gives or begins was asked for before that press chose anything.
    chosen_before: u64,
    /// What Empty Trash would delete, waiting for its question: that comes with the next frame, or once a name that is
    /// being typed is given or left.
    to_empty: Option<crate::ops::Op>,
    /// The applications, the terminal and the desktop's dialogs.
    opening: open::Opening,
    /// What is dragged out of the window and over it.
    drags: drag::Drags,
    /// The folder that the toolbar's New folder was last asked about, and whether it can be written to, once the
    /// worker has said.
    makes_in: Option<(PathBuf, Option<bool>)>,
}

/// The colours of egui's that this program has of its own, put back whenever the house has set its own anew, which it
/// does at every change of scheme: a scroll handle is `dim` as it can be read on `bg`, and stronger under the pointer.
/// (egui takes them from the fills of sliders and of its own check boxes, of which the program has none.)
fn own_colours(ui: &egui::Ui) {
    let (ctx, t) = (ui.ctx(), cur());
    let handle = t.on(t.bg, t.dim);
    if ui.visuals().widgets.inactive.bg_fill != handle {
        ctx.all_styles_mut(|style| {
            let widgets = &mut style.visuals.widgets;
            (widgets.inactive.bg_fill, widgets.hovered.bg_fill, widgets.active.bg_fill) = (handle, t.subtle, t.text);
        });
        ctx.request_repaint(); // this frame has the house's
    }
}

/// Of a pane.
fn filter_id(pane: u64) -> egui::Id {
    egui::Id::unique(("file-explorer filter", pane))
}

/// What a place is called everywhere in the window.
fn title(place: &Place, home: &Path) -> String {
    match place {
        Place::Folder(folder) if folder == home => "Home".into(),
        Place::Search { root, text, .. } if root == home => format!("“{text}” in Home"),
        _ => place.title(),
    }
}

impl App {
    /// `asked` is what later launches and other programs ask for, `closing` is set once that is refused, and `first` what this one was started for by one.
    pub fn new(cc: &eframe::CreationContext, launch: Launch, first: Option<Request>, asked: Receiver<Request>, closing: Arc<AtomicBool>) -> App {
        // Font, visuals, and a repaint on every theme change. Once per process.
        rustop_common::init(&cc.egui_ctx);
        // A name can be in any script.
        rustop_common::system_fonts(&cc.egui_ctx);
        let roots = Roots { home: rustop_common::home_dir(), config: rustop_common::config_dir(), state: rustop_common::state_dir() };
        let mut app = App::with(cc.egui_ctx.clone(), roots, rustop_common::cache_dir(), launch);
        app.devices.start(); // not in `with`: a test never gets near the computer's own
        app.session.start(asked, closing); // nor the session's portals
        if let Some(first) = first {
            app.wait_for(first);
        }
        app.opening.start(); // nor starts an application
        app.drags.dnd = crate::dnd::Dnd::new(cc); // nor has a compositor
        app
    }

    /// `cache` is where the thumbnails are.
    fn with(ctx: egui::Context, roots: Roots, cache: PathBuf, launch: Launch) -> App {
        // Ctrl with +, − and 0 are the icons' size, not egui's zoom of the whole window.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        ctx.all_styles_mut(|style| {
            // The only text to mark is a field's: with none focused Ctrl+C is the files'.
            style.interaction.selectable_labels = false;
            // Where a view is scrolled to is seen without the pointer over it: the house's handle shows only then, and
            // of thousands of entries it is a dot. Its colours are `own_colours`'.
            let scroll = &mut style.spacing.scroll;
            (scroll.handle_min_length, scroll.floating_width, scroll.foreground_color) = (HANDLE, 4.0, false);
            (scroll.dormant_handle_opacity, scroll.active_handle_opacity) = (1.0, 1.0);
        });
        let settings = Settings::load(&roots.config);
        let state = State::load(&roots.state);
        let (requests, replies) = worker::spawn(ctx.clone(), roots.clone());
        // (Each once: while the window is hidden nobody takes them.)
        let changed: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
        let (changes, repaint) = (changed.clone(), ctx.clone());
        let watcher = Watcher::new(move |folder| {
            changes.lock().unwrap_or_else(PoisonError::into_inner).insert(folder.to_owned());
            repaint.request_repaint();
        });

        // The last session's folders are only listed; of a path given it is first to be found out
        // what it is: a folder, or a file to show in its folder.
        // What is to be selected is asked for as a later launch would.
        let mut paths = launch.paths;
        let select = if launch.select { std::mem::take(&mut paths) } else { Vec::new() };
        let given = !paths.is_empty();
        let more = paths.len().saturating_sub(request::MOST);
        paths.truncate(request::MOST);
        if !given && select.is_empty() && !launch.service && !launch.new_window && settings.restore_session {
            paths = state.session.clone();
        }
        if paths.is_empty() {
            paths.push(roots.home.clone());
        }
        let mut tabs: Option<Tabs> = None;
        for path in paths {
            let place = Place::Folder(path);
            let tabs = match &mut tabs {
                Some(tabs) => {
                    tabs.open(place);
                    tabs
                }
                none => none.insert(Tabs::new(place, settings.look())),
            };
            tabs.pane_mut().starting = given;
        }
        let mut tabs = tabs.unwrap_or_else(|| Tabs::new(Place::Folder(roots.home.clone()), settings.look()));
        tabs.activate(0);

        let devices = devices::Devices::new(&ctx);
        let folder = roots.state.clone();
        let saver = Saver::new(move |state: State| {
            if let Err(e) = state.save(&folder) {
                eprintln!("file-explorer: the window's state is not saved: {e}");
            }
        });
        let (saved, saves) = channel();
        let (config, repaint, mut was) = (roots.config.clone(), ctx.clone(), settings.clone());
        let settings_saver = Saver::new(move |settings: Settings| {
            let error = settings.save(&config, &was).err().map(|e| e.to_string());
            if error.is_none() {
                was = settings;
            }
            let _ = saved.send(error);
            repaint.request_repaint();
        });
        let views = Views::load(&roots.state);
        let (folder, mut was) = (roots.state.clone(), views.clone());
        let views_saver = Saver::new(move |views: Views| match views.save(&folder, &was) {
            Ok(()) => was = views,
            Err(e) => eprintln!("file-explorer: the folders' views are not saved: {e}"),
        });
        let icons = textures::Icons::new(requests.clone(), Thumbs::new(ctx.clone(), cache.clone(), &settings));
        let trash_home = trash::Roots::of(&roots).home;
        let mut app = App { ctx, roots, settings, tabs, panes: Vec::new(), icons, requests, replies, described: HashSet::new(), wheel: 0.0, location: None, completing: None, inside: None, sidebar: Default::default(), preview: Default::default(), saved: state.clone(), state, saver, said: None, watcher, changed, keys: Default::default(), quick: None, field: Default::default(), searches: Default::default(), devices, news: NEWS, jobs: Vec::new(), undo: Vec::new(), redo: Vec::new(), sheet: None, closing: false, to_rename: None, templates: Vec::new(), menus: false, sheet_opened: (0, 0.0), offers_undo: false, pasteable: false, texts_asked: 0, field_paste: None, trash_home, trash_count: 0, packs: None, menu_for: None, session: session::Session::new(), cache, settings_saver, saves, unsaved: None, views, views_saver, close_asked: false, closing_over: false, chosen_before: 0, to_empty: None, opening: open::Opening::new(), drags: Default::default(), makes_in: None };
        app.ask(Req::Sidebar); // first: a folder can take long
        app.ask(Req::InTrash);
        let starting: Vec<PathBuf> = app.tabs.panes_mut().filter(|pane| pane.starting).filter_map(|pane| pane.place().folder().map(Path::to_owned)).collect();
        starting.into_iter().for_each(|path| app.ask(Req::Locate(path)));
        if !select.is_empty() {
            app.wait_for(Request::Select(select));
        }
        if let Some(more) = request::too_many(more) {
            app.say(more);
            app.news = FAILED;
        }
        app.list(|_| true);
        app
    }

    /// Does what a key, a button or a menu asked for.
    pub fn run(&mut self, cmd: Cmd) {
        if self.run_in_trash(&cmd) {
            return self.not_in_trash(&cmd);
        }
        match cmd {
            Cmd::Back => self.jump(-1),
            Cmd::Forward => self.jump(1),
            Cmd::Jump(steps) => self.jump(steps),
            Cmd::Up => {
                if self.tabs.pane_mut().up() {
                    self.arrived();
                }
            }
            Cmd::Home => self.go(Place::Folder(self.roots.home.clone())),
            Cmd::Reload => {
                let pane = self.tabs.pane_mut();
                if matches!(pane.place(), Place::Search { .. }) {
                    pane.again(pane.place().clone()); // it is looked for anew
                }
                let ids: Vec<u64> = self.tabs.pane().all().map(Pane::id).collect();
                self.list(|pane| ids.contains(&pane.id()));
            }
            Cmd::EditLocation => {
                // A name that is not UTF-8 can't be typed.
                let shown = self.tabs.pane().place().base().filter(|folder| folder.to_str().is_some()).map_or("/".into(), |folder| list::folder_text(folder, &self.roots.home));
                // All of it selected, to be typed over; an arrow puts the caret at its end, to go on from the folder.
                self.edit_location(format!("{}/", shown.trim_end_matches('/')), true);
            }
            Cmd::Go(place) => self.go(place),
            Cmd::GoTo(text) if text.is_empty() => self.location = None,
            Cmd::GoTo(text) => {
                let from = self.tabs.pane().place().base().unwrap_or(&self.roots.home).to_owned();
                self.ask(Req::Find { text, from });
            }
            Cmd::Complete(text) => {
                self.completing = Some((text.clone(), Instant::now()));
                self.ask(Req::Complete(text));
            }
            Cmd::Candidate(by) => {
                if let Some(path) = &mut self.location {
                    path.step(&self.ctx, by);
                }
            }
            Cmd::ListFolders(folder) => self.ask(Req::Folders(folder)),
            // Columns are of folders.
            Cmd::SetView(View::Columns) if self.tabs.pane().place().folder().is_none() => {}
            Cmd::SetView(view) => {
                self.tabs.pane_mut().set_view(view);
                self.keep_view();
            }
            Cmd::ZoomIn => self.zoom(|zoom| (zoom + 1).min(pane::ZOOMS - 1)),
            Cmd::ZoomOut => self.zoom(|zoom| zoom.saturating_sub(1)),
            Cmd::ZoomReset => self.zoom(|_| pane::ZOOM),
            Cmd::ToggleHidden => {
                let pane = self.tabs.pane_mut();
                pane.set_hidden(!pane.hidden());
                if matches!(pane.place(), Place::Search { .. }) {
                    return self.run(Cmd::Reload); // whether it looks at them is said when it starts
                }
                self.describe_kinds();
            }
            Cmd::SortBy(key) => {
                let pane = self.tabs.pane_mut();
                let sort = pane.sort();
                // The last used or deleted first: Recent begins so.
                let descending = if sort.key == key { !sort.descending } else { key == SortKey::Deleted };
                pane.set_sort(Sort { key, descending, ..sort });
                self.keep_view();
                self.describe_kinds();
            }
            Cmd::ToggleColumn(title) => list::toggle(&mut self.state.columns, title),
            Cmd::Open => self.open_entries(&self.tabs.pane().selected()),
            Cmd::OpenInNewTab => {
                if let Some(folder) = self.tabs.pane().chosen_folder().map(Path::to_owned) {
                    self.run(Cmd::OpenTab(Place::Folder(folder)));
                }
            }
            Cmd::OpenInOther => {
                let folder = self.tabs.pane().chosen_folder().map(Path::to_owned);
                let focused = self.tabs.shown().focused;
                let other = self.tabs.shown_mut().panes.iter_mut().enumerate().find(|(i, _)| *i != focused);
                if let (Some(folder), Some((_, pane))) = (folder, other) {
                    pane.go(Place::Folder(folder));
                    let id = pane.id();
                    self.list(|pane| pane.id() == id || pane.loading());
                }
            }
            Cmd::OpenTab(place) => {
                self.tabs.open(place);
                self.turned();
            }
            Cmd::NewTab => self.run(Cmd::OpenTab(self.tabs.pane().place().clone())),
            Cmd::CloseTab => self.run(Cmd::CloseTabAt(self.tabs.active())),
            Cmd::CloseTabAt(i) => {
                let shown = i == self.tabs.active();
                if !self.tabs.close(i) {
                    self.run(Cmd::Quit);
                } else if shown {
                    self.turned();
                }
            }
            Cmd::CloseOtherTabs(keep) => {
                let stays = keep == self.tabs.active();
                // From the last one: those before it keep their numbers. Each can be opened again, up to `tabs::CLOSED`.
                for i in (0..self.tabs.len()).rev().filter(|i| *i != keep) {
                    self.tabs.close(i);
                }
                if !stays {
                    self.turned();
                }
            }
            Cmd::DuplicateTab(i) => {
                self.tabs.activate(i);
                self.run(Cmd::OpenTab(self.tabs.pane().place().clone()));
            }
            Cmd::ReopenTab => {
                if self.tabs.reopen() {
                    self.turned();
                }
            }
            Cmd::NextTab => {
                self.tabs.next();
                self.turned();
            }
            Cmd::PreviousTab => {
                self.tabs.previous();
                self.turned();
            }
            Cmd::Tab(i) => {
                self.tabs.activate(i);
                self.turned();
            }
            Cmd::MoveTab(from, to) => self.tabs.reorder(from, to),
            Cmd::Split => {
                if self.tabs.other().is_some() {
                    self.tabs.unsplit();
                } else {
                    self.tabs.split();
                }
                self.turned();
            }
            Cmd::OtherPane => {
                self.tabs.focus_other();
                self.elsewhere();
            }
            Cmd::ToggleSidebar => self.state.sidebar = !self.state.sidebar,
            Cmd::TogglePreview => self.state.preview = !self.state.preview,
            Cmd::Bookmark => {
                let folder = self.tabs.pane().chosen_folder().map(Path::to_owned).or_else(|| self.tabs.pane().place().folder().map(Path::to_owned));
                if let Some(folder) = folder {
                    self.ask(Req::Bookmarks(Edit::Add(folder)));
                }
            }
            Cmd::RenameBookmark(folder) => self.rename_bookmark(folder),
            Cmd::EditBookmarks(edit) => self.ask(Req::Bookmarks(edit)),
            // Not while jobs run, unless they are to be stopped.
            Cmd::Quit if self.running() > 0 => self.stop_first(),
            Cmd::Quit => self.ctx.send_viewport_cmd(ViewportCommand::Close),
            Cmd::SelectMatching => self.open(sheets::Sheet::Pattern(String::new())),
            Cmd::SelectAll => self.tabs.pane_mut().select_all(),
            Cmd::Invert => self.tabs.pane_mut().invert(),
            Cmd::Filter => {
                let pane = self.tabs.pane_mut();
                pane.filtering = true;
                let field = filter_id(pane.id());
                self.ctx.memory_mut(|m| m.request_focus(field));
            }
            Cmd::ContextMenu => items::open_menu_at_focus(&self.ctx, self.tabs.pane()),
            Cmd::Escape => self.escape(),
            Cmd::QuickLook => {
                if self.tabs.pane_mut().focus_selected() {
                    self.quick = Some(quicklook::QuickLook::new(&self.ctx));
                }
            }
            Cmd::Search => {
                self.location = None;
                self.field.focus(&self.ctx, self.tabs.pane());
            }
            Cmd::SearchFor { pane, from, text, contents } => self.search(pane, &from, text, contents),
            Cmd::GroupBy(by) => {
                let pane = self.tabs.pane_mut();
                pane.set_group(by);
                pane.scroll = Scroll::Top; // where the first heading is
                self.keep_view();
                self.describe_kinds();
            }
            Cmd::OpenContaining => self.open_containing(),
            Cmd::OpenVolume { id, tab } => self.open_volume(&id, tab),
            Cmd::Eject(id) => self.eject(&id),
            Cmd::NewFolder => drop(self.make(|n| names::fresh("New folder", n), Op::NewFolder)),
            Cmd::NewFile(template) => self.new_file(template),
            Cmd::Rename if self.tabs.pane().selected().len() > 1 => self.rename_many(),
            Cmd::Rename => self.rename(),
            Cmd::Renamed(pane, step) => self.renamed(pane, step),
            Cmd::Duplicate => self.beside(Op::Copy),
            Cmd::MakeLink => self.beside(Op::Link),
            Cmd::Trash => self.trash(),
            Cmd::Delete => self.delete(),
            Cmd::Undo => self.undo(),
            Cmd::Redo => self.redo(),
            Cmd::CopyToOther => self.across(Op::Copy),
            Cmd::MoveToOther => self.across(Op::Move),
            Cmd::Cut => self.hold(true),
            Cmd::Copy => self.hold(false),
            Cmd::Paste => self.paste(),
            Cmd::CopyPath => self.copy_path(),
            Cmd::NewFolderWithSelection => self.new_folder_with(),
            Cmd::Restore => self.restore(),
            Cmd::EmptyTrash => self.ask(Req::ToEmpty),
            Cmd::Properties => self.properties(),
            Cmd::Compress => self.compress(),
            Cmd::ExtractHere => self.extract_here(),
            // At the folder shown, or the one searched; from another place at Home.
            Cmd::NewWindow => self.ask(Req::NewWindow(self.tabs.pane().place().base().map(Path::to_owned))),
            Cmd::Settings => self.settings(),
            Cmd::OpenWith(app) => self.open_with(Some(app)),
            Cmd::OpenWithOther => self.open_with(None),
            Cmd::OpenTerminal => self.open_terminal(),
            Cmd::CopyTo => self.send_to("Copy", Op::Copy),
            Cmd::MoveTo => self.send_to("Move", Op::Move),
            Cmd::Email => self.email(),
            Cmd::Print => self.print(),
            Cmd::OpenInNewWindow => {
                if let Some(folder) = self.tabs.pane().chosen_folder().map(Path::to_owned) {
                    self.ask(Req::NewWindow(Some(folder)));
                }
            }
            Cmd::OpenWindow(folder) => self.ask(Req::NewWindow(Some(folder))),
            Cmd::Drag(paths, from_trash) => self.drag(paths, from_trash),
            Cmd::DropAs(how) => self.drop_as(how),
            Cmd::ExtractTo => self.extract_to(),
            Cmd::FolderMenu(at) => {
                self.tabs.pane_mut().select_none();
                items::open_menu(&self.ctx, at, false);
            }
        }
    }

    /// Back one level.
    fn escape(&mut self) {
        // A name being typed in the field that has the keyboard is given up; one that waits elsewhere stays.
        if self.give_up_name() || self.location.take().is_some() {
            return;
        }
        // The search field if it is being typed in; then the filter; then the search.
        let typing = self.field.close(&self.ctx);
        let pane = self.tabs.pane_mut();
        if pane.filtering && !typing {
            return self.end_filter(self.tabs.shown().focused);
        }
        let id = pane.id();
        if self.or_say_not_given(|app| app.leave_search(id)) || typing {
            return;
        }
        let pane = self.tabs.pane_mut();
        // A button that Tab reached lets go of the keyboard.
        match self.ctx.memory(|m| m.focused()).filter(|_| !self.ctx.text_edit_focused()) {
            Some(button) => self.ctx.memory_mut(|m| m.surrender_focus(button)),
            None => pane.select_none(),
        }
    }

    fn zoom(&mut self, to: impl Fn(usize) -> usize) {
        let pane = self.tabs.pane_mut();
        pane.set_zoom(to(pane.zoom));
        self.keep_view();
    }

    /// For the status row, while it is news.
    fn say(&mut self, what: String) {
        self.offers_undo = false;
        (self.said, self.news) = (Some((names::plain(&what), Instant::now())), NEWS);
    }

    fn ask(&self, req: Req) {
        self.requests.send(req);
    }

    /// Does what the user asked for. A name being typed that goes by it is said to be not given (`or_say_not_given`),
    /// unless the command gives it, or is Escape, which gives it up knowingly.
    fn obey(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Renamed(..) | Cmd::Escape => self.run(cmd),
            cmd => self.or_say_not_given(|app| app.run(cmd)),
        }
    }

    /// Has the worker read what these types are called, each once.
    fn describe(&mut self, types: impl IntoIterator<Item = String>) {
        for mime in types {
            if !self.described.contains(&mime) {
                self.described.insert(mime.clone());
                self.ask(Req::Describe(mime));
            }
        }
    }

    /// The types of all that is listed where the order goes by what they are called: described only
    /// as they come into view, they would move what is in view.
    fn describe_kinds(&mut self) {
        let types: HashSet<String> = self.tabs.panes_mut().flat_map(|pane| pane.all().filter(|part| part.by_kind()).flat_map(Pane::entries).map(mime::of).collect::<Vec<_>>()).collect();
        self.describe(types);
    }

    fn go(&mut self, place: Place) {
        self.tabs.pane_mut().go(place);
        self.arrived();
    }

    fn jump(&mut self, steps: isize) {
        if self.tabs.pane_mut().jump(steps) {
            self.arrived();
        }
    }

    /// The pane with the focus shows another place.
    fn arrived(&mut self) {
        self.said = None;
        if self.location.take().is_some() {
            sheets::unfocus(&self.ctx); // it was the field's
        }
        if !matches!(self.tabs.pane().place(), Place::Search { .. }) {
            self.field = Default::default();
        }
        self.list_focused();
    }

    /// Another pane has the focus: the path being typed was the other one's, and so was the
    /// keyboard, whatever had it. What was typed to be searched for is, there.
    fn elsewhere(&mut self) {
        self.location = None;
        self.leave_field();
        sheets::unfocus(&self.ctx);
    }

    /// Other panes are shown: what they list may be old, since only those shown are watched.
    fn turned(&mut self) {
        self.elsewhere();
        self.list(|_| true);
    }

    /// The place of the pane with the focus, and every column still to be read, or read again: `Pane::focus_column`
    /// may have given its id, which the worker keeps one listing for, to another.
    fn list_focused(&mut self) {
        let id = self.tabs.pane().id();
        self.list(|pane| pane.id() == id || pane.loading() || pane.asks());
    }

    /// Reads the places of these panes of the active tab, for the first time or again, and watches
    /// all that it shows, and no others: a folder that was gone and is there again is another one to
    /// the watcher, which had let go of it.
    fn list(&mut self, which: impl Fn(&Pane) -> bool) {
        self.watch();
        // Of one that is starting it is not known yet what it shows.
        for pane in self.tabs.shown_mut().panes.iter_mut().filter(|pane| !pane.starting) {
            // Every pane that comes to a place is listed here before it is drawn.
            if std::mem::take(&mut pane.fresh)
                && self.settings.per_folder_view
                && let Some(folder) = pane.place().folder()
            {
                let new = FolderView { view: self.settings.view, zoom: self.settings.zoom, sort: SortKey::Name, descending: false, group: GroupBy::None };
                pane.put_on(self.views.get(folder).unwrap_or(new));
            }
            let mut ask = |pane: &mut Pane| {
                if !which(pane) {
                    return;
                }
                // One that has begun is not begun again: only `Pane::again` and coming back to it do that.
                if matches!(pane.place(), Place::Search { .. }) {
                    self.searches.start(&self.ctx, pane);
                } else {
                    pane.asked = Instant::now();
                    pane.unanswered.get_or_insert(pane.asked);
                    self.requests.send(Req::List(pane.id(), pane.place().clone(), pane.order()));
                }
            };
            ask(pane);
            pane.others.iter_mut().for_each(ask);
        }
    }

    /// Watches the folders that the active tab shows, and the home trash, and no others.
    fn watch(&self) {
        let shown = self.tabs.shown().panes.iter().flat_map(Pane::all);
        let folders = shown.filter_map(|pane| pane.place().folder().map(Path::to_owned));
        // And the home trash, for the sidebar's icon.
        // shortcut: the other volumes' are looked at when the window gets the focus and when a job ends, and one that is not there yet is watched from the next listing on; watch them all if that is felt.
        self.watcher.set(folders.chain([self.trash_home.join("info")]).collect());
    }

    /// Whether New folder has a point in the pane with the focus: it shows a folder, not one in a trash, and that can
    /// be written to as far as is known. The worker is asked once for a folder, and again when that is listed anew.
    fn can_make(&mut self) -> bool {
        let Some(folder) = self.tabs.pane().place().folder().filter(|_| !self.in_trash()).map(Path::to_owned) else { return false };
        if self.makes_in.as_ref().is_none_or(|(asked, _)| *asked != folder) {
            self.ask(Req::Landing(None, folder.clone()));
            self.makes_in = Some((folder, None));
        }
        self.makes_in.as_ref().and_then(|(_, writable)| *writable).unwrap_or(true)
    }

    /// The one place where a listing is handed to the panes that show it. One whose order is another than it was read
    /// in puts it in that itself.
    fn listed(&mut self, place: &Place, result: Result<Vec<Entry>, String>, ordered: Option<Ordered>) {
        // Its permissions may be others by now. Until that is known they are what they were: the button would flash.
        if let Some((folder, _)) = self.makes_in.as_ref().filter(|(asked, _)| place.folder() == Some(asked)) {
            self.ask(Req::Landing(None, folder.clone()));
        }
        let mut showing: Vec<&mut Pane> = self.tabs.panes_mut().filter(|pane| !pane.starting && pane.shows(place)).collect();
        let last = showing.pop();
        showing.into_iter().for_each(|pane| pane.listed(place, result.clone(), ordered.clone()));
        if let Some(pane) = last {
            pane.listed(place, result, ordered);
        }
        self.names_relisted();
        self.describe_kinds();
    }

    /// The folder asked for is not there. A pane that showed it had it go away under it, and goes to
    /// the nearest above it that is left; for one that never did it is only a wrong path.
    fn gone(&mut self, place: Place, error: String, nearest: PathBuf) {
        let nearest = self.instead(&place, nearest);
        let mut left = false;
        for pane in self.tabs.panes_mut().filter(|pane| !pane.starting && pane.shows(&place)) {
            // A column beside the one with the focus only says so.
            if *pane.place() != place {
                pane.loaded(&place, Err(error.clone()));
                continue;
            }
            // (Nor does it go anywhere if the folder is there again by the time it was looked for.)
            if pane.loading() || pane.error().is_some() || place.folder() == Some(&nearest) {
                pane.loaded(&place, Err(error.clone()));
            } else {
                // Restored or deleted, a trashed folder leads to the Trash and not to the folder that keeps it.
                pane.go(if trash::holds(&self.trash_home)(&nearest) { Place::Trash } else { Place::Folder(nearest.clone()) });
                left = true;
            }
        }
        if left {
            self.list(Pane::loading);
            self.say_after(format!("“{}” is gone", place.title()));
        }
    }

    /// What a path given at launch is: a folder, or a file to show in its folder.
    fn located(&mut self, path: PathBuf, result: Found) {
        let look = self.settings.look();
        // Not if the user has gone elsewhere meanwhile.
        for pane in self.tabs.panes_mut().filter(|pane| pane.starting && pane.place().folder() == Some(&path)) {
            match &result {
                // Nothing leads back from it.
                Ok((folder, name)) => {
                    *pane = Pane::with(Place::Folder(folder.clone()), look);
                    if let Some(name) = name {
                        pane.reveal(folder.join(name));
                    }
                }
                // Its listing says what is wrong with it.
                Err(_) => pane.starting = false,
            }
        }
        self.list(Pane::loading);
    }

    /// Where a typed path leads.
    fn found(&mut self, text: String, result: Found) {
        // Not if the path was given up or typed on meanwhile.
        let Some(path) = self.location.as_mut().filter(|path| path.text == text) else { return };
        match result {
            Ok((folder, name)) => {
                let pane = self.tabs.pane_mut();
                pane.go(Place::Folder(folder.clone()));
                if let Some(name) = name {
                    pane.reveal(folder.join(name));
                }
                self.arrived();
            }
            // "“~/documents” can't be opened: no such file or directory": the worker says the path, a colon, and why.
            Err(e) => {
                let why = e.strip_prefix(&format!("{text}: ")).unwrap_or(&e);
                path.error = Some(format!("“{}” can't be opened: {}", names::plain(&text), names::reason(why)));
            }
        }
    }

    /// A path that Tab was to complete and that gives no answer, under a mount that hangs: its field says so. The
    /// answer is when that is due, if it is waited for.
    fn completion_due(&mut self) -> Option<Duration> {
        let (text, since) = self.completing.as_ref()?;
        // Typed on, or given up: nobody waits for it.
        let path = self.location.as_mut().filter(|path| path.text == *text);
        let left = SILENT.checked_sub(since.elapsed());
        if let (Some(path), None) = (path, left) {
            path.error = Some(format!("“{}” does not answer", names::plain(text)));
        }
        let waited_for = self.location.as_ref().is_some_and(|path| path.text == *text);
        if !waited_for || left.is_none() {
            self.completing = None;
        }
        left.filter(|_| waited_for)
    }

    /// `select`: all of it, as its field is drawn; else the caret is at its end.
    fn edit_location(&mut self, text: String, select: bool) {
        toolbar::select_location(&self.ctx, select);
        self.location = Some(PathField::open(&self.ctx, text));
    }

    /// Takes the worker's answers.
    fn receive(&mut self) {
        let mut described = false;
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                // (By these a pane leaves its folder, as by a command, or loses an item.)
                Reply::Listed(place, result, ordered) => self.or_say_not_given(|app| app.listed(&place, result, ordered)),
                Reply::Gone(place, error, nearest) => self.or_say_not_given(|app| app.gone(place, error, nearest)),
                Reply::Counted(dir, items) => {
                    self.tabs.panes_mut().filter(|pane| pane.counting.contains(&dir)).for_each(|pane| pane.counted(&dir, items));
                }
                Reply::Described(mime, text) => {
                    mime::described(mime, text);
                    described = true;
                }
                Reply::Icon(key, image) => self.icons.loaded(&self.ctx, &key, image),
                Reply::Completed(text, full, candidates) => {
                    self.completing.take_if(|(asked, _)| *asked == text);
                    if let Some(path) = &mut self.location {
                        path.completed(&self.ctx, &text, full, candidates);
                    }
                }
                Reply::Found(text, result) => self.or_say_not_given(|app| app.found(text, result)),
                Reply::Located(path, result) => self.located(path, result),
                Reply::Folders(of, folders) => {
                    if let Some(inside) = self.inside.as_mut().filter(|inside| inside.of == of) {
                        inside.folders = Some(folders);
                    }
                }
                Reply::Previewed(path, facts) => self.preview.found(&path, facts),
                Reply::Sidebar(listed) => self.sidebar_read(listed),
                Reply::Failed(error) => self.say(error),
                Reply::Templates(files) => self.templates = files,
                Reply::Sides(from, to, sides) => self.sided(&from, &to, sides),
                Reply::Clipboard(held) => self.held(&held),
                Reply::Text(nth, text) => self.text_came(nth, text),
                Reply::Pasted(chosen, shown, held, there) => self.pasted(chosen, shown, held, there),
                Reply::Became(changes) => {
                    self.names_became(&changes);
                    let unseen: HashSet<PathBuf> = self.or_say_not_given(|app| app.tabs.panes_mut().flat_map(|pane| pane.became(&changes)).collect());
                    if !unseen.is_empty() {
                        self.ask(Req::Became(unseen.into_iter().map(|path| (path, None)).collect()));
                    }
                    self.describe_kinds();
                }
                Reply::Names(sheet, found) => self.names_looked_at(sheet, found),
                Reply::InTrash(count) => self.trash_count = count,
                Reply::ToEmpty(items) => self.empty_trash(items),
                Reply::Shown(request, found) => self.looked_at(request, found),
                Reply::Landing(from, to, met) => {
                    if let Some((_, known)) = self.makes_in.as_mut().filter(|(asked, _)| from.is_none() && *asked == to) {
                        *known = Some(met.writable);
                    }
                    self.landed(from, to, met)
                }
                Reply::Types(files, types) => self.types_found(files, types),
                Reply::Space(path, space) => self.devices.measured(path, space),
                Reply::AreFolders(folders) => self.ask(Req::Bookmarks(Edit::AddFolders(folders))),
            }
        }
        self.searched();
        self.hear_devices();
        self.hear_requests();
        self.hear_settings();
        self.hear_opening();
        // What is in the order of the kinds is put in order again, once for all of them.
        if described {
            self.tabs.panes_mut().filter(|pane| pane.by_kind()).for_each(|pane| pane.set_kind(mime::kind));
        }
        self.keep_ordered();
        // Folders shown have changed: they are read again, each once for all that was reported.
        let changed = std::mem::take(&mut *self.changed.lock().unwrap_or_else(PoisonError::into_inner));
        if changed.contains(&self.trash_home.join("info")) {
            self.trash_changed();
        }
        if !changed.is_empty() {
            self.list(|pane| pane.place().folder().is_some_and(|folder| changed.contains(folder)));
        }
    }

    /// Of huge folders, in every tab: one that is in another order than it is to have is put in that by a thread.
    fn keep_ordered(&mut self) {
        let ctx = self.ctx.clone();
        let wake = move || ctx.request_repaint();
        self.tabs.panes_mut().for_each(|pane| pane.keep_ordered(&wake));
    }

    /// The wheel is an open menu's: turned beside the menu, it scrolls nothing of what lies behind it and makes no icon
    /// larger. Such turns are taken out of what egui is given.
    fn wheel_is_a_menu_s(&self, events: &mut Vec<Event>) {
        if !egui::Popup::is_any_open(&self.ctx) || !events.iter().any(|event| matches!(event, Event::MouseWheel { .. })) {
            return;
        }
        // Where the pointer is as each turn comes: where it was, or where this batch has moved it since.
        let mut at = self.ctx.input(|i| i.pointer.latest_pos());
        events.retain(|event| {
            if let Event::PointerMoved(to) = event {
                at = Some(*to);
            }
            let behind = || at.is_none_or(|at| self.ctx.layer_id_at(at).is_none_or(|layer| layer.order == egui::Order::Background));
            !(matches!(event, Event::MouseWheel { .. }) && behind())
        });
    }

    /// A press in a pane gives it the focus before anything is made of the press.
    fn focus_pressed(&mut self) {
        let at = self.ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        // Not one in a menu that lies over it.
        let Some(at) = at.filter(|at| self.ctx.layer_id_at(*at).is_none_or(|layer| layer.order == egui::Order::Background)) else { return };
        if let Some(i) = self.panes.iter().position(|pane| pane.contains(at)) {
            self.focus_pane(i);
        }
    }

    fn focus_pane(&mut self, i: usize) {
        if i != self.tabs.shown().focused {
            self.tabs.focus_pane(i);
            self.elsewhere();
        }
    }

    /// Does what the keys pressed since the last frame ask for. The answer is what the mouse's side buttons ask for,
    /// to be done with what the drawn window asks for: theirs is a press, which a name's field is to see first.
    fn keys(&mut self) -> Vec<Cmd> {
        self.field_clip();
        // An open menu takes the keys, Escape too; and so does a sheet, under which nothing does anything.
        if egui::Popup::is_any_open(&self.ctx) || self.sheet.is_some() {
            return Vec::new();
        }
        // A text field being typed in has keys of its own; a button reached with Tab only those that press it.
        let held = self.ctx.memory(|m| m.focused().is_some());
        let typing = self.ctx.text_edit_focused();
        let (mut cmds, mut side, mut path) = (Vec::new(), Vec::new(), None);
        // After Ctrl with an arrow Space puts the focused item into the selection, and in a name being typed it is a letter.
        let space = !self.tabs.pane().roaming() && !self.tabs.pane().typing(Instant::now());
        self.ctx.input_mut(|i| {
            side.extend(i.pointer.button_pressed(PointerButton::Extra1).then_some(Cmd::Back));
            side.extend(i.pointer.button_pressed(PointerButton::Extra2).then_some(Cmd::Forward));
            i.events.retain(|event| match event {
                Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    let theirs = held && cmd::for_widget(*key, *modifiers, typing);
                    let Some(cmd) = cmd::for_key(*key, *modifiers).filter(|cmd| !theirs && (space || *cmd != Cmd::QuickLook)) else { return true };
                    // Not again while the key is held down.
                    cmds.extend((!repeat).then_some(cmd));
                    // A key that is a command is nothing else: no widget drawn after this sees it.
                    false
                }
                // No name has a `/` in it and few start with `~`: typed in the view, they begin a path.
                Event::Text(text) if !typing && path.is_none() && text.starts_with(['/', '~']) => {
                    path = Some(text.clone());
                    false
                }
                _ => true,
            });
        });
        cmds.into_iter().for_each(|cmd| self.obey(cmd));
        if let Some(path) = path {
            self.edit_location(path, false);
        }
        side
    }

    /// One pane of the active tab: its name if there are two, its filter, and its view.
    fn pane(&mut self, ui: &mut egui::Ui, i: usize, cmds: &mut Vec<Cmd>) {
        let t = cur();
        let mut rect = ui.max_rect();
        let tab = self.tabs.shown();
        let (focused, pane) = (i == tab.focused, &tab.panes[i]);
        if tab.panes.len() > 1 {
            let header;
            (header, rect) = rect.split_top_bottom_at_y(rect.top() + HEADER);
            let at = pos2(header.left() + MARGIN, header.center().y);
            let ink = if focused { t.accent } else { t.dim };
            rustop_common::clipped(ui, at, header.width() - 2.0 * MARGIN, &title(pane.place(), &self.roots.home), 12.0, ink);
            ui.painter().hline(header.x_range(), header.bottom(), Stroke::new(1.0, t.surface));
            // Which of the two has the keys is said by more than a hue.
            if focused {
                ui.painter().hline(header.x_range(), header.bottom() - 0.5, Stroke::new(2.0, t.accent));
            }
        }
        if *pane.place() == Place::Trash {
            let strip;
            (strip, rect) = rect.split_top_bottom_at_y((rect.top() + toolbar::HEIGHT + 2.0 * PAD).min(rect.bottom()));
            // While something is deleted or restored the two counts are not of one moment.
            let broken = if pane.loading() || self.running() > 0 { 0 } else { self.trash_count.saturating_sub(pane.paths().count()) };
            part(ui, "trash", strip.shrink2(vec2(MARGIN, PAD)), |ui| trashed::strip(ui, pane, self.trash_count > 0, broken, cmds));
        }
        if pane.filtering {
            let field;
            (field, rect) = rect.split_top_bottom_at_y((rect.top() + toolbar::HEIGHT + 2.0 * PAD).min(rect.bottom()));
            part(ui, "filter", field.shrink2(vec2(MARGIN, PAD)), |ui| self.filter_field(ui, i));
        }
        let keys = focused && self.sheet.is_none();
        part(ui, "view", rect.shrink2(vec2(INSET, 0.0)), |ui| self.view(ui, i, keys, cmds));
    }

    /// The entries, or why there are none.
    fn view(&mut self, ui: &mut egui::Ui, i: usize, focused: bool, cmds: &mut Vec<Cmd>) {
        let pane = &mut self.tabs.shown_mut().panes[i];
        // Ctrl and the wheel, over this pane. egui makes a zoom of them, and scrolls nothing.
        if ui.rect_contains_pointer(ui.max_rect()) {
            let steps = |event: &Event| match event {
                Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.ctrl => match unit {
                    egui::MouseWheelUnit::Point => delta.y / PINCH,
                    _ => delta.y,
                },
                _ => 0.0,
            };
            self.wheel += ui.input(|i| i.events.iter().map(steps).sum::<f32>());
            let whole = self.wheel.trunc();
            self.wheel -= whole;
            let zoom = if whole > 0.0 { Cmd::ZoomIn } else { Cmd::ZoomOut };
            cmds.extend(std::iter::repeat_n(zoom, whole.abs() as usize));
        }
        match pane.view {
            View::Icons => return grid::show(ui, pane, focused, &mut self.icons, cmds),
            View::Columns => return self.columns(ui, i, focused, cmds),
            View::List => {}
        }
        let seen = list::show(ui, pane, focused, &mut self.state.columns, &mut self.icons, cmds);
        let new: Vec<PathBuf> = seen.folders.into_iter().filter(|dir| pane.counting.insert(dir.clone())).collect();
        if !new.is_empty() {
            let id = pane.id();
            self.ask(Req::Count(id, new));
        }
        self.describe(seen.types);
    }

    /// The field over the view: only the names that contain what is in it are listed. It says what it is for before
    /// what is typed in it (it is no second search field), and ends in a ✕ that takes it away, as Escape does.
    fn filter_field(&mut self, ui: &mut egui::Ui, i: usize) {
        const CLOSE: f32 = 18.0;
        let t = cur();
        let pane = &mut self.tabs.shown_mut().panes[i];
        let id = filter_id(pane.id());
        let mut text = pane.filter().to_owned();
        frame::outline(ui);
        let label = ui.painter().layout_no_wrap("Filter".into(), egui::TextStyle::Body.resolve(ui.style()), t.on(t.surface, t.dim));
        let margin = egui::Margin { left: (16.0 + label.size().x) as i8, right: (CLOSE + 10.0) as i8, top: 5, bottom: 5 };
        // As the path field.
        let field = egui::TextEdit::singleline(&mut text).id(id).hint_text("by name: * and ? stand for anything").margin(margin).min_size(vec2(0.0, toolbar::HEIGHT)).align(egui::Align2::LEFT_CENTER);
        let field = ui.add(field.desired_width(f32::INFINITY));
        ui.painter().galley(pos2(field.rect.left() + 8.0, field.rect.center().y - label.size().y / 2.0), label, t.text);
        let cross = Rect::from_center_size(pos2(field.rect.right() - 6.0 - CLOSE / 2.0, field.rect.center().y), vec2(CLOSE, CLOSE));
        // (Not for Tab: Escape is its key, and Tab goes on from the field to the view's headers.)
        let close = ui.interact(cross, id.with("close"), Sense::CLICK);
        close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close the filter"));
        let mut ink = t.on(t.surface, t.dim);
        if close.hovered() {
            ui.painter().rect_filled(cross, 4.0, t.raised);
            ink = t.on(t.raised, t.text);
        }
        for end in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
            ui.painter().line_segment([cross.center() - end, cross.center() + end], Stroke::new(1.3, ink));
        }
        if close.on_hover_text("Close the filter (Esc)").clicked() {
            return self.end_filter(i);
        }
        if field.changed() {
            pane.set_filter(&text);
            pane.scroll = Scroll::Top;
            self.describe_kinds();
        }
    }

    /// The filter of the pane `i` of the tab shown goes, with its field: all the names are listed again.
    fn end_filter(&mut self, i: usize) {
        let pane = &mut self.tabs.shown_mut().panes[i];
        pane.filtering = false;
        pane.set_filter("");
        self.describe_kinds();
    }

    /// The panes of the active tab, side by side, with a line between them.
    fn panes(&mut self, ui: &mut egui::Ui, area: Rect, cmds: &mut Vec<Cmd>) {
        let (left, right) = area.split_left_right_at_fraction(0.5);
        self.panes = if self.tabs.other().is_some() { vec![left, right] } else { vec![area] };
        for (i, rect) in self.panes.clone().into_iter().enumerate() {
            let mut asked = Vec::new();
            let id = self.tabs.shown().panes[i].id();
            part(ui, &format!("pane {id}"), rect, |ui| self.pane(ui, i, &mut asked));
            // Without a press in it: a header pressed with Enter, say. Not for a name's field that was left: that
            // was for something elsewhere.
            if asked.iter().any(|cmd| !matches!(cmd, Cmd::Renamed(..))) {
                self.focus_pane(i);
            }
            cmds.extend(asked);
        }
        // Tab goes from one pane into the other: the pane's focus follows the keyboard.
        if let Some(i) = self.pane_with_keyboard(ui.layer_id()).filter(|i| *i != self.tabs.shown().focused) {
            self.tabs.focus_pane(i);
            self.location = None;
            self.leave_field();
            ui.ctx().request_repaint(); // the toolbar and the headers were drawn before
        }
        if self.panes.len() > 1 {
            ui.painter().vline(right.left(), area.y_range(), Stroke::new(1.0, cur().surface));
        }
    }

    /// The pane that the widget with the keyboard is in, if it is in one.
    fn pane_with_keyboard(&self, layer: egui::LayerId) -> Option<usize> {
        let widget = self.ctx.read_response(self.ctx.memory(|m| m.focused())?).filter(|widget| widget.layer_id == layer)?;
        // Cut off at its own pane's edge: a column that is out of view is in no other pane.
        let at = widget.interact_rect;
        self.panes.iter().position(|pane| at.min.x >= pane.min.x && at.max.x <= pane.max.x && at.min.y >= pane.min.y)
    }

    /// The sidebar in the left of `area`, unless it is hidden or there is no room for it. What is left for the panes.
    fn side(&mut self, ui: &mut egui::Ui, area: Rect, cmds: &mut Vec<Cmd>) -> Rect {
        if !self.state.sidebar || area.width() < NARROW {
            self.sidebar.renaming = None;
            return area;
        }
        // Its edge is dragged: a little to either side of the line.
        let edge = area.left() + self.state.sidebar_width;
        let grip = ui.interact(Rect::from_x_y_ranges(edge - 3.0..=edge + 3.0, area.y_range()), ui.scope_id().with("sidebar edge"), Sense::DRAG);
        if let Some(at) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.state.sidebar_width = (at.x - area.left()).round().clamp(*settings::SIDEBAR.start(), *settings::SIDEBAR.end());
        }
        // A trashed folder is the Trash's, though the home folder has it.
        let place = self.tabs.pane().place();
        let place = if self.is_trashed(place) { &Place::Trash } else { place };
        let (bar, rest) = area.split_left_right_at_x(area.left() + self.state.sidebar_width);
        part(ui, "sidebar", Rect::from_x_y_ranges(bar.left() + INSET..=bar.right() - 3.0, bar.y_range()), |ui| sidebar::show(ui, &mut self.sidebar, &self.devices, place, self.trash_count > 0, &mut self.icons, cmds));
        let t = cur();
        let ink = if grip.hovered() || grip.dragged() { t.accent } else { t.surface };
        ui.painter().vline(bar.right(), area.y_range(), Stroke::new(1.0, ink));
        grip.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
        rest.with_min_x(rest.left() + 3.0)
    }

    fn preview_shown(&self) -> bool {
        self.state.preview && self.ctx.content_rect().width() >= preview::NARROW
    }

    /// The preview in the right of `area`, unless it is hidden or the window is too narrow. What is left for the panes.
    fn previewed(&mut self, ui: &mut egui::Ui, area: Rect, window: f32) -> Rect {
        let shown = self.preview_shown();
        // The last column of a selected file has what the preview would have.
        if !shown && self.tabs.pane().view != View::Columns {
            self.preview = Default::default(); // read anew when it is there again
            return area;
        }
        let pane = self.tabs.pane();
        let selected = pane.selected();
        let kind = selected.first().map(|&i| mime::of(&pane.entries()[i]));
        if let Some(path) = self.preview.follow(pane, &selected) {
            self.ask(Req::Preview(path));
        }
        self.describe(kind);
        if !shown {
            return area;
        }
        let (rest, side) = area.split_left_right_at_x(area.right() - preview::width(window));
        let pane = self.tabs.pane();
        let title = title(pane.place(), &self.roots.home);
        part(ui, "preview", side.shrink(MARGIN), |ui| self.preview.show(ui, pane, &selected, &title, &mut self.icons));
        ui.painter().vline(side.left(), side.y_range(), Stroke::new(1.0, cur().surface));
        rest
    }

    /// Has the saver write how the window is now, if that is not what it has.
    fn remember(&mut self) {
        let tabs = &self.tabs;
        self.state.session = (0..tabs.len()).filter_map(|i| tabs.tab(i).pane().place().folder().map(Path::to_owned)).collect();
        if self.state != self.saved {
            self.saved = self.state.clone();
            self.saver.save(self.saved.clone());
        }
    }
}

impl eframe::App for App {
    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
        // A drag's own news of the pointer, which winit has none of.
        if let Some(dnd) = &mut self.drags.dnd {
            dnd.raw_input(i);
        }
        self.wheel_is_a_menu_s(&mut i.events);
        self.in_order(&mut i.events);
        // The window's keyboard is as the events say that this frame gets: its going may wait behind keys typed before.
        if let Some(Event::WindowFocused(focused)) = self.keys.held.iter().find(|event| matches!(event, Event::WindowFocused(_))) {
            i.focused = !focused;
        }
    }

    // Before each frame, and all there is while the window is hidden: a job that ends then, and the window being closed,
    // are heard of here.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.jobs_end(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl App {
    /// One frame: the worker's answers, the keys, and the window drawn.
    fn frame(&mut self, ui: &mut egui::Ui) {
        own_colours(ui);
        self.chosen_before = crate::pane::last_choice();
        self.keys_drawn();
        // Bookmarks, mounts and the clipboard may have changed while the user was elsewhere.
        if ui.input(|i| i.events.contains(&Event::WindowFocused(true))) {
            self.ask(Req::Sidebar);
            self.ask(Req::InTrash);
            self.ask(Req::Clipboard);
        }
        self.receive();
        items::follow_hand(ui.ctx(), false);
        let trashed = self.trash_count;
        let crowded = |pane: &mut Pane| (pane.crowded_out, pane.leftovers) = (pane.silent() && self.requests.crowded_out(pane.place()), *pane.place() == Place::Trash && trashed > pane.unfiltered());
        self.tabs.shown_mut().panes.iter_mut().for_each(|pane| {
            crowded(pane);
            pane.others.iter_mut().for_each(crowded);
        });
        self.drop_stray_keys();
        self.drags_begin();
        self.jobs_frame(ui);
        items::set_single_click(ui.ctx(), self.settings.single_click);
        let mut cmds = Vec::new();
        if self.quick.is_none() {
            self.focus_pressed();
            cmds = self.keys();
        }
        // Quick Look is drawn in place of the window. A sheet lies over it as over the window, and comes first: it
        // has the keys, of which Quick Look would leave none.
        let looking = self.quick.is_some();
        if looking {
            self.sheet(ui);
            if self.look(ui) {
                return self.drawn();
            }
        }
        let t = cur();
        let more = menu::main(self);
        let can_make = self.can_make();
        if self.said.as_ref().is_some_and(|(_, when)| when.elapsed() >= self.news) {
            self.said = None;
        }
        if let Some((_, when)) = &self.said {
            ui.ctx().request_repaint_after(self.news.saturating_sub(when.elapsed())); // to take it away
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg)).show(ui, |ui| {
            let line = Stroke::new(1.0, t.surface);
            let mut all = ui.max_rect();
            if self.tabs.len() > 1 {
                let row;
                (row, all) = all.split_top_bottom_at_y(all.top() + tabs::HEIGHT);
                part(ui, "tab row", row.shrink2(vec2(PAD, 4.0)), |ui| tabs::show(ui, &self.tabs, &self.roots.home, &mut cmds));
                ui.painter().hline(all.x_range(), all.top(), line);
            }
            let (top, rest) = all.split_top_bottom_at_y(all.top() + toolbar::HEIGHT + 2.0 * PAD);
            let (middle, bottom) = rest.split_top_bottom_at_y((rest.bottom() - status::HEIGHT).max(rest.top()));
            // The jobs' strip, between the view and the status row, while there are any.
            let (middle, strip) = middle.split_top_bottom_at_y(middle.bottom() - jobs::height(&self.jobs, middle.height() / 2.0));
            part(ui, "toolbar", top.shrink2(vec2(MARGIN, PAD)), |ui| toolbar::show(ui, self.tabs.pane(), &self.roots.home, &mut self.location, &mut self.inside, &more, can_make, &mut self.field, &mut cmds));
            let area = self.side(ui, middle, &mut cmds);
            // Before the panes, so that its thumbnail is the first to be made.
            let area = self.previewed(ui, area, all.width());
            self.panes(ui, area, &mut cmds);
            ui.painter().hline(all.x_range(), middle.top(), line);
            ui.painter().hline(all.x_range(), middle.bottom(), line);
            if strip.height() > 0.0 {
                part(ui, "jobs", strip, |ui| jobs::show(ui, &mut self.jobs));
                ui.painter().hline(all.x_range(), strip.bottom(), line);
            }
            let bottom = self.space_left(ui, bottom);
            let said = self.said.as_ref().map(|(what, _)| what.as_str());
            let undo = said.is_some() && self.offers_undo;
            // What a drag held over the window would do comes before the news.
            let (said, undo) = self.drags.says.as_deref().map_or((said.or(self.waiting()), undo), |says| (Some(says), false));
            part(ui, "status", bottom, |ui| status::show(ui, self.tabs.pane(), said, undo, &mut cmds));
        });
        // While a button has the keyboard the arrows are still the view's, and Escape is a command:
        // egui would move the focus to the next button with the one and drop it with the other,
        // before anything here saw the key. (A text field says what it keeps by itself.)
        if let Some(button) = ui.memory(|m| m.focused()).filter(|_| !ui.ctx().text_edit_focused()) {
            // Not in an open menu, which is gone through with the arrows.
            let keep = !egui::Popup::is_any_open(ui.ctx());
            let keys = egui::EventFilter { horizontal_arrows: keep, vertical_arrows: keep, escape: keep, tab: false };
            ui.memory_mut(|m| m.set_focus_lock_filter(button, keys));
        }
        // Over everything, and after the view, which asks for it.
        if items::menu_opens(ui.ctx()) {
            self.offer_apps();
            self.packs = Some(self.packs());
        } else if !egui::Popup::is_any_open(ui.ctx()) {
            self.packs = None;
        }
        self.keep_menu();
        items::menu(ui, |ui, on_item| menu::show(ui, &menu::context(self, on_item), &mut cmds));
        self.drop_menu(ui, &mut cmds);
        if !cmds.is_empty() {
            ui.ctx().request_repaint(); // what they change was drawn before
        }
        // A name that a press gives is given before the click leads elsewhere, also when both come in one frame.
        cmds.sort_by_key(|cmd| !matches!(cmd, Cmd::Renamed(..)));
        cmds.into_iter().for_each(|cmd| self.obey(cmd));
        // (Once a frame: Quick Look, closed as it was to be drawn, has drawn it.)
        if !looking {
            self.sheet(ui);
        }
        self.drawn();
    }

    /// The frame is drawn.
    fn drawn(&mut self) {
        let chosen = self.tabs.shown().panes.iter().flat_map(Pane::all).any(|pane| pane.choice() > self.chosen_before);
        items::follow_hand(&self.ctx, chosen);
        self.drags_end();
        self.icons.thumbs.frame_done();
        self.remember();
        self.leave_given_names();
        // Until it can be said that one is slow to answer, and then that it does not.
        let waits = self.name_due().into_iter().chain(self.types_due()).chain(self.completion_due()).min();
        let silent = self.tabs.shown().panes.iter().flat_map(Pane::all).filter(|pane| pane.asks()).filter_map(|pane| [SILENT, DEAD].into_iter().find_map(|after| after.checked_sub(pane.waited())));
        if let Some(left) = silent.chain(waits).min() {
            self.ctx.request_repaint_after(left);
        }
        self.names_frame_ends();
        if self.keys_left() {
            self.ctx.request_repaint();
        }
        self.keep_ordered(); // a command of this frame may have asked for another order
        // The field was left in this frame, or the drag ended in it; a button let go wakes the window itself. (While the window closes nothing is shown any more.)
        if !self.session.found.is_empty() && self.sheet.is_none() && !self.types() && !self.drags.busy() && !self.closing && !items::held(&self.ctx) {
            self.ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests;
