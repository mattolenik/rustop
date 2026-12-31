//! The window: the tabs, the toolbar, the sidebar and the panes, and the status row; what the
//! worker answers, and what each command does.

mod items;
mod list;
mod menu;
mod sidebar;
mod status;
mod tabs;
mod toolbar;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, PointerButton, Rect, Sense, Stroke, ViewportCommand, pos2, vec2};
use rustop_common::dialog::files::{PathField, Roots, part};
use rustop_common::dialog::frame;
use rustop_common::{MARGIN, cur};

use crate::args::Launch;
use crate::cmd::{self, Cmd};
use crate::entry::{Entry, Kind};
use crate::order::Sort;
use crate::pane::{self, Pane, Scroll};
use crate::place::Place;
use crate::settings::{self, Saver, Settings, State};
use crate::tabs::Tabs;
use crate::watch::Watcher;
use crate::worker::{self, Edit, Found, Reply, Req};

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
/// How long the status row says what just happened.
const NEWS: Duration = Duration::from_secs(2);

pub struct App {
    ctx: egui::Context,
    roots: Roots,
    settings: Settings,
    tabs: Tabs,
    /// Where the panes of the active tab were drawn last.
    panes: Vec<Rect>,
    requests: Sender<Req>,
    replies: Receiver<Reply>,
    /// The location of the pane with the focus, while it is a text field.
    location: Option<PathField>,
    /// What a crumb's menu shows.
    inside: Option<toolbar::FoldersIn>,
    sidebar: sidebar::Sidebar,
    /// How the window is left, and what of that the saver has.
    state: State,
    saved: State,
    saver: Saver,
    /// What just happened, for the status row, and when.
    said: Option<(String, Instant)>,
    /// Tells of changes in the folders shown, which are then read again.
    watcher: Watcher,
    changed: Receiver<PathBuf>,
}

/// Of a pane.
fn filter_id(pane: u64) -> egui::Id {
    egui::Id::unique(("file-explorer filter", pane))
}

/// What a place is called everywhere in the window.
fn title(place: &Place, home: &Path) -> String {
    if place.folder() == Some(home) { "Home".into() } else { place.title() }
}

impl App {
    pub fn new(cc: &eframe::CreationContext, launch: Launch) -> App {
        // Font, visuals, and a repaint on every theme change. Once per process.
        rustop_common::init(&cc.egui_ctx);
        let roots = Roots { home: rustop_common::home_dir(), config: rustop_common::config_dir(), state: rustop_common::state_dir() };
        App::with(cc.egui_ctx.clone(), roots, launch)
    }

    fn with(ctx: egui::Context, roots: Roots, launch: Launch) -> App {
        // Ctrl with +, − and 0 are the icons' size, not egui's zoom of the whole window.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let settings = Settings::load(&roots.config);
        let state = State::load(&roots.state);
        let (requests, replies) = worker::spawn(ctx.clone(), roots.clone());
        let (changes, changed) = channel();
        let repaint = ctx.clone();
        let watcher = Watcher::new(move |folder| {
            // The window is gone if nobody takes it.
            let _ = changes.send(folder.to_owned());
            repaint.request_repaint();
        });

        // The last session's folders are only listed; of a path given it is first to be found out
        // what it is: a folder, or a file to show in its folder.
        let given = !launch.paths.is_empty();
        let mut paths = launch.paths;
        if !given && settings.restore_session {
            paths = state.session.clone();
        }
        if paths.is_empty() {
            paths.push(roots.home.clone());
        }
        let mut tabs: Option<Tabs> = None;
        for path in paths {
            // Selected in the folder it is in; `/` is in none.
            let parent = path.parent().filter(|_| given && launch.select);
            let place = Place::Folder(parent.unwrap_or(&path).into());
            let tabs = match &mut tabs {
                Some(tabs) => {
                    tabs.open(place);
                    tabs
                }
                none => none.insert(Tabs::new(place, settings.look())),
            };
            match parent {
                Some(_) => tabs.pane_mut().reveal(path),
                None => tabs.pane_mut().starting = given,
            }
        }
        let mut tabs = tabs.unwrap_or_else(|| Tabs::new(Place::Folder(roots.home.clone()), settings.look()));
        tabs.activate(0);

        let saver = Saver::new(roots.state.clone());
        let mut app = App { ctx, roots, settings, tabs, panes: Vec::new(), requests, replies, location: None, inside: None, sidebar: Default::default(), saved: state.clone(), state, saver, said: None, watcher, changed };
        app.ask(Req::Sidebar); // first: a folder can take long
        let starting: Vec<PathBuf> = app.tabs.panes_mut().filter(|pane| pane.starting).filter_map(|pane| pane.place().folder().map(Path::to_owned)).collect();
        starting.into_iter().for_each(|path| app.ask(Req::Locate(path)));
        app.list(|_| true);
        app
    }

    /// Does what a key, a button or a menu asked for.
    pub fn run(&mut self, cmd: Cmd) {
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
            Cmd::Reload => self.list_focused(),
            Cmd::EditLocation => {
                // A name that is not UTF-8 can't be typed.
                let shown = self.tabs.pane().place().folder().and_then(Path::to_str).unwrap_or("/").trim_end_matches('/');
                self.edit_location(format!("{shown}/"));
            }
            Cmd::Go(place) => self.go(place),
            Cmd::GoTo(text) if text.is_empty() => self.location = None,
            Cmd::GoTo(text) => {
                let from = self.tabs.pane().place().folder().unwrap_or(&self.roots.home).to_owned();
                self.ask(Req::Find { text, from });
            }
            Cmd::Complete(text) => self.ask(Req::Complete(text)),
            Cmd::ListFolders(folder) => self.ask(Req::Folders(folder)),
            Cmd::SetView(view) => self.tabs.pane_mut().view = view,
            Cmd::ZoomIn => self.zoom(|zoom| (zoom + 1).min(pane::ZOOMS - 1)),
            Cmd::ZoomOut => self.zoom(|zoom| zoom.saturating_sub(1)),
            Cmd::ZoomReset => self.zoom(|_| pane::ZOOM),
            Cmd::ToggleHidden => {
                let pane = self.tabs.pane_mut();
                pane.set_hidden(!pane.hidden());
            }
            Cmd::SortBy(key) => {
                let pane = self.tabs.pane_mut();
                let sort = pane.sort();
                pane.set_sort(Sort { key, descending: sort.key == key && !sort.descending, ..sort });
            }
            // shortcut: only into one folder; opening files is Task 13.
            Cmd::Open => {
                if let Some(folder) = self.chosen_folder() {
                    self.go(Place::Folder(folder));
                }
            }
            Cmd::OpenInNewTab => {
                if let Some(folder) = self.chosen_folder() {
                    self.run(Cmd::OpenTab(Place::Folder(folder)));
                }
            }
            Cmd::OpenInOther => {
                let folder = self.chosen_folder();
                let focused = self.tabs.shown().focused;
                let other = self.tabs.shown_mut().panes.iter_mut().enumerate().find(|(i, _)| *i != focused);
                if let (Some(folder), Some((_, pane))) = (folder, other) {
                    pane.go(Place::Folder(folder));
                    let id = pane.id();
                    self.list(|pane| pane.id() == id);
                }
            }
            Cmd::OpenTab(place) => {
                self.tabs.open(place);
                self.turned();
            }
            Cmd::NewTab => self.run(Cmd::OpenTab(self.tabs.pane().place().clone())),
            Cmd::CloseTab => self.run(Cmd::CloseTabAt(self.tabs.active())),
            Cmd::CloseTabAt(i) => {
                if self.tabs.close(i) {
                    self.turned();
                } else {
                    self.run(Cmd::Quit);
                }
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
            Cmd::Bookmark => {
                let folder = self.chosen_folder().or_else(|| self.tabs.pane().place().folder().map(Path::to_owned));
                if let Some(folder) = folder {
                    self.ask(Req::Bookmarks(Edit::Add(folder)));
                }
            }
            Cmd::RenameBookmark(folder) => self.sidebar.rename(&self.ctx, folder),
            Cmd::EditBookmarks(edit) => self.ask(Req::Bookmarks(edit)),
            Cmd::Quit => self.ctx.send_viewport_cmd(ViewportCommand::Close),
            // shortcut: does nothing yet: the sheet that asks for the pattern is Task 11.
            Cmd::SelectMatching => {}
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
        }
    }

    /// Back one level.
    fn escape(&mut self) {
        if self.sidebar.renaming.take().is_some() || self.location.take().is_some() {
            return;
        }
        let pane = self.tabs.pane_mut();
        if pane.filtering {
            pane.filtering = false;
            return pane.set_filter("");
        }
        // A button that Tab reached lets go of the keyboard.
        match self.ctx.memory(|m| m.focused()).filter(|_| !self.ctx.text_edit_focused()) {
            Some(button) => self.ctx.memory_mut(|m| m.surrender_focus(button)),
            None => pane.select_none(),
        }
    }

    fn zoom(&mut self, to: impl Fn(usize) -> usize) {
        let pane = self.tabs.pane_mut();
        pane.zoom = to(pane.zoom);
    }

    /// The folder that is all there is selected.
    fn chosen_folder(&self) -> Option<PathBuf> {
        let pane = self.tabs.pane();
        match pane.selected()[..] {
            [i] => Some(&pane.entries()[i]).filter(|e| e.kind == Kind::Folder).map(|e| e.path.clone()),
            _ => None,
        }
    }

    /// For the status row, while it is news.
    fn say(&mut self, what: String) {
        self.said = Some((what, Instant::now()));
    }

    fn ask(&self, req: Req) {
        // The thread ends only with the window.
        let _ = self.requests.send(req);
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
        (self.location, self.said) = (None, None);
        self.list_focused();
    }

    /// Another pane has the focus: the path being typed was the other one's, and so was the
    /// keyboard, if a text field had it.
    fn elsewhere(&mut self) {
        self.location = None;
        if let Some(field) = self.ctx.memory(|m| m.focused()).filter(|_| self.ctx.text_edit_focused()) {
            self.ctx.memory_mut(|m| m.surrender_focus(field));
        }
    }

    /// Other panes are shown: what they list may be old, since only those shown are watched.
    fn turned(&mut self) {
        self.elsewhere();
        self.list(|_| true);
    }

    fn list_focused(&mut self) {
        let id = self.tabs.pane().id();
        self.list(|pane| pane.id() == id);
    }

    /// Reads the places of these panes of the active tab, for the first time or again, and watches
    /// all that it shows, and no others: a folder that was gone and is there again is another one to
    /// the watcher, which had let go of it.
    fn list(&mut self, which: impl Fn(&Pane) -> bool) {
        let panes = &mut self.tabs.shown_mut().panes;
        self.watcher.set(panes.iter().filter_map(|pane| pane.place().folder().map(Path::to_owned)).collect());
        // Of one that is starting it is not known yet what it shows.
        for pane in panes.iter_mut().filter(|pane| !pane.starting && which(pane)) {
            pane.asked = Instant::now();
            // The thread ends only with the window.
            let _ = self.requests.send(Req::List(pane.id(), pane.place().clone()));
        }
    }

    /// The one place where a listing is handed to the panes that show it, which put it in order here, on the UI's thread.
    fn listed(&mut self, place: &Place, result: Result<Vec<Entry>, String>) {
        let mut showing: Vec<&mut Pane> = self.tabs.panes_mut().filter(|pane| !pane.starting && pane.place() == place).collect();
        let last = showing.pop();
        showing.into_iter().for_each(|pane| pane.loaded(place, result.clone()));
        if let Some(pane) = last {
            pane.loaded(place, result);
        }
    }

    /// The folder asked for is not there. A pane that showed it had it go away under it, and goes to
    /// the nearest above it that is left; for one that never did it is only a wrong path.
    fn gone(&mut self, place: Place, error: String, nearest: PathBuf) {
        let mut left = false;
        for pane in self.tabs.panes_mut().filter(|pane| !pane.starting && *pane.place() == place) {
            // (Nor does it go anywhere if the folder is there again by the time it was looked for.)
            if pane.loading() || pane.error().is_some() || place.folder() == Some(&nearest) {
                pane.loaded(&place, Err(error.clone()));
            } else {
                pane.go(Place::Folder(nearest.clone()));
                left = true;
            }
        }
        if left {
            self.list(Pane::loading);
            self.say(format!("{} is gone", place.title()));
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
            Err(e) => path.error = Some(e),
        }
    }

    fn edit_location(&mut self, text: String) {
        self.location = Some(PathField::open(&self.ctx, text));
    }

    /// Takes the worker's answers.
    fn receive(&mut self) {
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Listed(place, result) => self.listed(&place, result),
                Reply::Gone(place, error, nearest) => self.gone(place, error, nearest),
                Reply::Counted(dir, items) => {
                    self.tabs.panes_mut().filter(|pane| pane.counting.contains(&dir)).for_each(|pane| pane.counted(&dir, items));
                }
                Reply::Completed(text, full, candidates) => {
                    if let Some(path) = &mut self.location {
                        path.completed(&self.ctx, &text, full, candidates);
                    }
                }
                Reply::Found(text, result) => self.found(text, result),
                Reply::Located(path, result) => self.located(path, result),
                Reply::Folders(of, folders) => {
                    if let Some(inside) = self.inside.as_mut().filter(|inside| inside.of == of) {
                        inside.folders = Some(folders);
                    }
                }
                Reply::Sidebar(listed) => self.sidebar.listed = listed,
                Reply::Failed(error) => self.say(error),
            }
        }
        // Folders shown have changed: they are read again, each once for all that was reported.
        let changed: HashSet<PathBuf> = self.changed.try_iter().collect();
        if !changed.is_empty() {
            self.list(|pane| pane.place().folder().is_some_and(|folder| changed.contains(folder)));
        }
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

    /// Does what the keys and the mouse's side buttons pressed since the last frame ask for.
    fn keys(&mut self) {
        // An open menu takes the keys, Escape too.
        if egui::Popup::is_any_open(&self.ctx) {
            return;
        }
        // A text field being typed in has keys of its own; a button reached with Tab only those that press it.
        let held = self.ctx.memory(|m| m.focused().is_some());
        let typing = self.ctx.text_edit_focused();
        let (mut cmds, mut path) = (Vec::new(), None);
        self.ctx.input_mut(|i| {
            cmds.extend(i.pointer.button_pressed(PointerButton::Extra1).then_some(Cmd::Back));
            cmds.extend(i.pointer.button_pressed(PointerButton::Extra2).then_some(Cmd::Forward));
            i.events.retain(|event| match event {
                Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    let theirs = held && cmd::for_widget(*key, *modifiers, typing);
                    let Some(cmd) = cmd::for_key(*key, *modifiers).filter(|_| !theirs) else { return true };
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
        cmds.into_iter().for_each(|cmd| self.run(cmd));
        if let Some(path) = path {
            self.edit_location(path);
        }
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
        }
        if pane.filtering {
            let field;
            (field, rect) = rect.split_top_bottom_at_y((rect.top() + toolbar::HEIGHT + 2.0 * PAD).min(rect.bottom()));
            part(ui, "filter", field.shrink2(vec2(MARGIN, PAD)), |ui| self.filter_field(ui, i));
        }
        part(ui, "view", rect.shrink2(vec2(INSET, 0.0)), |ui| self.view(ui, i, focused, cmds));
    }

    /// The entries, or why there are none.
    fn view(&mut self, ui: &mut egui::Ui, i: usize, focused: bool, cmds: &mut Vec<Cmd>) {
        let t = cur();
        let pane = &mut self.tabs.shown_mut().panes[i];
        if let Some(error) = pane.error() {
            let place = pane.place();
            let name = place.folder().map_or_else(|| place.title(), |folder| folder.display().to_string());
            return note(ui, &format!("{name} can't be shown: {error}"), t.error);
        }
        if pane.loading() {
            match SLOW.checked_sub(pane.asked.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => return note(ui, "Reading this folder…", t.dim),
            }
        }
        // shortcut: every view is the list, until the icons of Task 5 and the columns of Task 14.
        let folders = list::show(ui, pane, focused, cmds);
        let new: Vec<PathBuf> = folders.into_iter().filter(|dir| pane.counting.insert(dir.clone())).collect();
        if !new.is_empty() {
            let id = pane.id();
            self.ask(Req::Count(id, new));
        }
    }

    /// The field over the view: only the names that contain what is in it are listed.
    fn filter_field(&mut self, ui: &mut egui::Ui, i: usize) {
        let pane = &mut self.tabs.shown_mut().panes[i];
        let mut text = pane.filter().to_owned();
        frame::outline(ui);
        // As the path field.
        let field = egui::TextEdit::singleline(&mut text).id(filter_id(pane.id())).hint_text("Filter: names that contain this; * and ? stand for anything").margin(vec2(8.0, 5.0)).min_size(vec2(0.0, toolbar::HEIGHT)).align(egui::Align2::LEFT_CENTER);
        if ui.add(field.desired_width(f32::INFINITY)).changed() {
            pane.set_filter(&text);
            pane.scroll = Scroll::Top;
        }
    }

    /// The panes of the active tab, side by side, with a line between them.
    fn panes(&mut self, ui: &mut egui::Ui, area: Rect, cmds: &mut Vec<Cmd>) {
        let (left, right) = area.split_left_right_at_fraction(0.5);
        self.panes = if self.tabs.other().is_some() { vec![left, right] } else { vec![area] };
        for (i, rect) in self.panes.clone().into_iter().enumerate() {
            let mut asked = Vec::new();
            let id = self.tabs.shown().panes[i].id();
            part(ui, &format!("pane {id}"), rect, |ui| self.pane(ui, i, &mut asked));
            // Without a press in it: a header pressed with Enter, say.
            if !asked.is_empty() {
                self.focus_pane(i);
            }
            cmds.extend(asked);
        }
        if self.panes.len() > 1 {
            ui.painter().vline(right.left(), area.y_range(), Stroke::new(1.0, cur().surface));
        }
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
        let (bar, rest) = area.split_left_right_at_x(area.left() + self.state.sidebar_width);
        part(ui, "sidebar", Rect::from_x_y_ranges(bar.left() + INSET..=bar.right() - 3.0, bar.y_range()), |ui| sidebar::show(ui, &mut self.sidebar, self.tabs.pane().place(), cmds));
        let t = cur();
        let ink = if grip.hovered() || grip.dragged() { t.accent } else { t.surface };
        ui.painter().vline(bar.right(), area.y_range(), Stroke::new(1.0, ink));
        grip.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
        rest.with_min_x(rest.left() + 3.0)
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

/// A line in place of the entries.
fn note(ui: &mut egui::Ui, text: &str, ink: egui::Color32) {
    ui.add_space(PAD);
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        ui.add(egui::Label::new(egui::RichText::new(text).color(ink)).wrap());
    });
}

impl eframe::App for App {
    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl App {
    /// One frame: the worker's answers, the keys, and the window drawn.
    fn frame(&mut self, ui: &mut egui::Ui) {
        // Bookmarks and mounts may have changed while the user was elsewhere.
        if ui.input(|i| i.events.contains(&Event::WindowFocused(true))) {
            self.ask(Req::Sidebar);
        }
        self.receive();
        self.focus_pressed();
        self.keys();
        let t = cur();
        let mut cmds = Vec::new();
        let more = menu::main(self);
        if self.said.as_ref().is_some_and(|(_, when)| when.elapsed() >= NEWS) {
            self.said = None;
        }
        if let Some((_, when)) = &self.said {
            ui.ctx().request_repaint_after(NEWS.saturating_sub(when.elapsed())); // to take it away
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
            part(ui, "toolbar", top.shrink2(vec2(MARGIN, PAD)), |ui| toolbar::show(ui, self.tabs.pane(), &self.roots.home, &mut self.location, &mut self.inside, &more, &mut cmds));
            let area = self.side(ui, middle, &mut cmds);
            self.panes(ui, area, &mut cmds);
            ui.painter().hline(all.x_range(), middle.top(), line);
            ui.painter().hline(all.x_range(), middle.bottom(), line);
            part(ui, "status", bottom, |ui| status::show(ui, self.tabs.pane(), self.said.as_ref().map(|(what, _)| what.as_str())));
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
        items::menu(ui, |ui, on_item| menu::show(ui, &menu::context(self, on_item), &mut cmds));
        if !cmds.is_empty() {
            ui.ctx().request_repaint(); // what they change was drawn before
        }
        cmds.into_iter().for_each(|cmd| self.run(cmd));
        self.remember();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers};
    use std::ffi::OsString;
    use std::fs;

    /// A window without a screen, in a home of its own with `sub/` (`deep/`, `f.txt`, `.dot`) and
    /// `a.txt`; in `sub/deep/`, `listed`, which its `.hidden` file names, and `broken`, a link to nowhere.
    struct Window {
        app: App,
        home: PathBuf,
        time: f64,
        size: egui::Vec2,
        /// What the last frame asked of the window itself.
        asked: Vec<ViewportCommand>,
        /// What a screen reader was told of in it: what it is called, and where it is.
        labels: Vec<(String, Rect)>,
        // After `app`, which writes its state when it goes.
        _dir: Dir,
    }

    /// Removed on drop.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Window {
        fn new(tag: &str, args: &[&str]) -> Window {
            let dir = std::env::temp_dir().join(format!("file-explorer-ui-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let home = dir.join("home");
            fs::create_dir_all(home.join("sub/deep")).unwrap();
            for file in ["a.txt", "sub/f.txt", "sub/.dot", "sub/deep/listed"] {
                fs::write(home.join(file), "").unwrap();
            }
            fs::write(home.join("sub/deep/.hidden"), "listed\n").unwrap();
            std::os::unix::fs::symlink("nowhere", home.join("sub/deep/broken")).unwrap();
            Window::open(dir, args)
        }

        /// In the folder of a window that was there before, or would have been.
        fn open(dir: PathBuf, args: &[&str]) -> Window {
            let home = dir.join("home");
            let launch = crate::args::parse(args.iter().map(OsString::from), &home);
            let roots = Roots { home: home.clone(), config: dir.join("config"), state: dir.join("state") };
            let app = App::with(egui::Context::default(), roots, launch);
            app.ctx.enable_accesskit();
            let mut window = Window { app, home, time: 0.0, size: vec2(900.0, 500.0), asked: Vec::new(), labels: Vec::new(), _dir: Dir(dir) };
            window.settle();
            window
        }

        /// Takes the worker's answers until `done`.
        fn wait(&mut self, done: impl Fn(&App) -> bool) {
            for _ in 0..1000 {
                self.app.receive();
                if done(&self.app) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("the worker does not answer");
        }

        /// Until the place shown is listed.
        fn settle(&mut self) {
            self.wait(|app| app.tabs.shown().panes.iter().all(|pane| !pane.starting && !pane.loading()));
        }

        fn run(&mut self, cmd: Cmd) {
            self.app.run(cmd);
            self.settle();
        }

        /// A frame of the window with these events in it.
        fn draw(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
            events.insert(0, Event::ModifiersChanged(modifiers));
            self.time += 0.05;
            let screen = Rect::from_min_size(egui::Pos2::ZERO, self.size);
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (ctx, app) = (self.app.ctx.clone(), &mut self.app);
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear(); // epaint insists they are handled
            let nodes = out.platform_output.accesskit_update.map(|update| update.nodes).unwrap_or_default();
            let label = |node: &egui::accesskit::Node| {
                let b = node.bounds()?;
                Some((node.label()?.to_owned(), Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))))
            };
            self.labels = nodes.iter().filter_map(|(_, node)| label(node)).collect();
            self.labels.sort_by_key(|(_, rect)| (rect.top() as i32, rect.left() as i32));
            self.asked = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
        }

        /// A key pressed and let go, and the window drawn again once the worker has answered.
        fn press(&mut self, modifiers: Modifiers, key: Key) {
            let events = [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            self.draw(events.to_vec(), modifiers);
            self.settle();
            self.draw(Vec::new(), Modifiers::NONE);
        }

        /// Where the first thing called so is, from the top left, in a frame drawn now.
        fn find(&mut self, label: &str) -> Option<Rect> {
            self.draw(Vec::new(), Modifiers::NONE);
            self.labels.iter().find(|(name, _)| name == label).map(|(_, rect)| *rect)
        }

        fn button(&mut self, at: egui::Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
            self.draw(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers }], modifiers);
        }

        /// A click on the first thing called so, and the window drawn again once the worker has answered.
        fn click(&mut self, label: &str, button: PointerButton, modifiers: Modifiers) {
            let at = self.find(label).unwrap_or_else(|| panic!("no {label} in {:?}", self.labels)).center();
            self.click_at(at, button, modifiers);
        }

        fn click_at(&mut self, at: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
            self.button(at, button, true, modifiers);
            self.button(at, button, false, modifiers);
            self.settle();
            self.draw(Vec::new(), Modifiers::NONE);
            self.time += 1.0; // the next is no double click
        }

        /// The folders of the tabs, the active one in brackets, and the two of a split one with the focused one first.
        fn tabs(&self) -> String {
            let tabs = &self.app.tabs;
            let name = |pane: &Pane| title(pane.place(), &self.home);
            let tab = |i: usize| {
                let tab = tabs.tab(i);
                let both = tab.panes.iter().filter(|pane| pane.id() != tab.pane().id()).fold(name(tab.pane()), |all, pane| format!("{all}+{}", name(pane)));
                if i == tabs.active() { format!("[{both}]") } else { both }
            };
            (0..tabs.len()).map(tab).collect::<Vec<_>>().join(" ")
        }

        fn bookmarks(&self) -> String {
            let file = self.home.parent().unwrap().join("config/gtk-3.0/bookmarks");
            fs::read_to_string(file).unwrap_or_default().replace(&format!("file://{}/", self.home.display()), "~/")
        }

        /// Letters typed.
        fn type_text(&mut self, text: &str) {
            self.draw(vec![Event::Text(text.into())], Modifiers::NONE);
            self.draw(Vec::new(), Modifiers::NONE);
        }

        /// The names listed.
        fn names(&self) -> Vec<String> {
            self.app.tabs.pane().entries().iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
        }

        fn menu_open(&self) -> bool {
            egui::Popup::is_any_open(&self.app.ctx)
        }

        /// The folder shown, from home on, and the names selected in it.
        fn shown(&self) -> (String, Vec<String>) {
            let pane = self.app.tabs.pane();
            let folder = pane.place().folder().unwrap().strip_prefix(&self.home).unwrap().display().to_string();
            (folder, pane.selected().iter().map(|&i| pane.entries()[i].name.to_string_lossy().into_owned()).collect())
        }
    }

    fn at(folder: &str, selected: &[&str]) -> (String, Vec<String>) {
        (folder.into(), selected.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn a_launch_shows_home_a_folder_or_a_file_in_its_folder() {
        assert_eq!(Window::new("home", &[]).shown(), at("", &[]));
        let mut w = Window::new("folder", &["sub"]);
        assert_eq!(w.shown(), at("sub", &[]));
        // Nothing leads back from where it began.
        w.run(Cmd::Back);
        assert_eq!(w.shown(), at("sub", &[]));
        let mut w = Window::new("file", &["sub/f.txt"]);
        assert_eq!(w.shown(), at("sub", &["f.txt"]));
        w.run(Cmd::Back);
        assert_eq!(w.shown(), at("sub", &["f.txt"]));
        assert_eq!(Window::new("select", &["--select", "sub"]).shown(), at("", &["sub"]));
        // A hidden one is shown to be selected: hidden by its dot, or by the folder's `.hidden` file.
        let w = Window::new("hidden", &["sub/.dot"]);
        assert_eq!((w.shown(), w.app.tabs.pane().hidden()), (at("sub", &[".dot"]), true));
        let w = Window::new("listed", &["sub/deep/listed"]);
        assert_eq!((w.shown(), w.app.tabs.pane().hidden()), (at("sub/deep", &["listed"]), true));
        // A link that leads nowhere is an item of its folder like any other.
        let w = Window::new("broken", &["sub/deep/broken"]);
        assert_eq!((w.shown(), w.app.tabs.pane().hidden(), w.app.tabs.pane().error()), (at("sub/deep", &["broken"]), false, None));
        let w = Window::new("missing", &["nope/x"]);
        assert_eq!((w.shown(), w.app.tabs.pane().error().is_some()), (at("nope/x", &[]), true));
    }

    #[test]
    fn moving_around() {
        let mut w = Window::new("moving", &[]);
        w.app.tabs.pane_mut().click(1, Default::default()); // folders come first
        w.run(Cmd::Open);
        assert_eq!(w.shown(), at("", &["a.txt"]), "a file is not gone into");
        w.app.tabs.pane_mut().click(0, Default::default());
        w.run(Cmd::Open);
        assert_eq!(w.shown(), at("sub", &[]));
        w.run(Cmd::Up);
        assert_eq!(w.shown(), at("", &["sub"]), "where it came from is selected");
        w.run(Cmd::Back);
        assert_eq!(w.shown(), at("sub", &[]));
        w.run(Cmd::Jump(-1));
        w.run(Cmd::Forward);
        assert_eq!(w.shown(), at("sub", &[]));
        w.run(Cmd::Home);
        assert_eq!(w.shown(), at("", &[]));
        // A place that is not built yet says so, and is left like any other.
        w.run(Cmd::Go(Place::Trash));
        assert_eq!(w.app.tabs.pane().error(), Some("not built yet"));
        w.run(Cmd::Back);
        w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
        assert_eq!(w.shown(), at("sub/deep", &[]));

        // A typed path: a file's is its folder with the file selected, and a wrong one stays to be put right.
        w.run(Cmd::EditLocation);
        let typed = |w: &mut Window, text: &str| {
            let path = w.app.location.as_mut().unwrap();
            (path.text, path.error) = (text.into(), None); // as typing does
            w.app.run(Cmd::GoTo(text.into()));
            w.wait(|app| app.location.as_ref().is_none_or(|path| path.error.is_some()));
            w.settle();
        };
        typed(&mut w, "~/sub/nope");
        assert!(w.app.location.as_ref().unwrap().error.is_some());
        assert_eq!(w.shown(), at("sub/deep", &[]));
        typed(&mut w, "../f.txt");
        assert_eq!((w.shown(), w.app.location.is_none()), (at("sub", &["f.txt"]), true));
        // One hidden by the folder's `.hidden` file is shown for it, and a broken link is found.
        for name in ["broken", "listed"] {
            w.run(Cmd::EditLocation);
            typed(&mut w, &format!("deep/{name}"));
            assert_eq!((w.shown(), w.app.tabs.pane().hidden()), (at("sub/deep", &[name]), name == "listed"));
            w.run(Cmd::Up);
        }
        // Back and Forward select again what had the focus.
        w.run(Cmd::Back);
        assert_eq!(w.shown(), at("sub/deep", &["listed"]));
        w.run(Cmd::Back);
        w.run(Cmd::Back);
        assert_eq!(w.shown(), at("sub/deep", &["broken"]));
        w.run(Cmd::Jump(3));
        assert_eq!(w.shown(), at("sub", &["deep"]));
        w.run(Cmd::ToggleHidden);
        // An answer for a path that was given up is dropped.
        w.app.found("~".into(), Ok((w.home.clone(), None)));
        assert_eq!(w.shown(), at("sub", &["deep"]));

        w.run(Cmd::SortBy(crate::order::SortKey::Size));
        w.run(Cmd::SortBy(crate::order::SortKey::Size));
        assert_eq!((w.app.tabs.pane().sort().key, w.app.tabs.pane().sort().descending), (crate::order::SortKey::Size, true));
        w.run(Cmd::Escape);
        assert!(w.app.tabs.pane().selected().is_empty());
    }

    #[test]
    fn a_key_is_a_command_or_the_field_s_and_never_both() {
        const NONE: Modifiers = Modifiers::NONE;
        // As winit sends Ctrl on Linux, which is what egui's own shortcuts go by.
        const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        const ALT: Modifiers = Modifiers::ALT;
        let mut w = Window::new("keys", &["sub"]);
        let zoom = |w: &Window| (w.app.tabs.pane().zoom, w.app.ctx.zoom_factor());
        let text = |w: &Window| w.app.location.as_ref().map(|path| path.text.clone());

        // Nothing has the keyboard: a key is its command, and egui's own zoom stays out of it.
        w.press(ALT, Key::ArrowUp);
        assert_eq!(w.shown(), at("", &["sub"]));
        w.press(CTRL, Key::H);
        assert!(w.app.tabs.pane().hidden());
        w.press(NONE, Key::Backspace);
        assert_eq!(w.shown(), at("sub", &[]));
        w.press(CTRL, Key::Plus);
        w.press(CTRL, Key::Equals);
        assert_eq!(zoom(&w), (pane::ZOOM + 2, 1.0));
        w.press(CTRL, Key::Minus);
        assert_eq!(zoom(&w), (pane::ZOOM + 1, 1.0));
        w.press(CTRL, Key::Num0);
        assert_eq!(zoom(&w), (pane::ZOOM, 1.0));

        // The path field has the keys it edits with: each takes a character, and does nothing else.
        w.press(CTRL, Key::L);
        let whole = text(&w).unwrap();
        assert!(whole.ends_with("/sub/"));
        w.press(CTRL, Key::H);
        w.press(NONE, Key::Backspace);
        assert_eq!((text(&w).as_deref(), w.app.tabs.pane().hidden(), w.shown()), (Some(&whole[..whole.len() - 2]), true, at("sub", &[])));
        // Every other key is its command there too, and the field does not get it as well.
        w.press(CTRL, Key::Plus);
        assert_eq!((text(&w).as_deref(), zoom(&w)), (Some(&whole[..whole.len() - 2]), (pane::ZOOM + 1, 1.0)));
        w.press(ALT, Key::ArrowRight); // Forward, and no word to the right
        assert_eq!((text(&w), w.shown()), (None, at("", &["sub"])));

        // Escape goes back one level at a time: the field, then the selection.
        w.app.tabs.pane_mut().click(0, Default::default());
        w.press(CTRL, Key::L);
        w.press(NONE, Key::Escape);
        assert_eq!((text(&w), w.shown()), (None, at("", &["sub"])));
        w.press(NONE, Key::Escape);
        assert_eq!(w.shown(), at("", &[]));
    }

    #[test]
    fn a_focused_button_leaves_the_view_its_keys() {
        const NONE: Modifiers = Modifiers::NONE;
        let focused = |w: &Window| w.app.ctx.memory(|m| m.focused());
        let mut w = Window::new("tabbed", &["sub"]);
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Tab);
        let button = focused(&w);
        assert!(button.is_some(), "Tab reaches the toolbar");
        // The arrows and typing are still the view's, and the focus stays on the button.
        w.press(NONE, Key::ArrowDown);
        w.press(Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!((w.shown(), focused(&w)), (at("sub", &["deep", "f.txt"]), button));
        w.type_text("d");
        assert_eq!((w.shown(), focused(&w)), (at("sub", &["deep"]), button));
        // So are the commands: Backspace is Back, not the button's.
        w.run(Cmd::Open);
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Backspace);
        assert_eq!((w.shown(), focused(&w)), (at("sub", &["deep"]), button));
        // Space presses the button, and selects nothing: the first stop is Up.
        w.press(NONE, Key::Space);
        assert_eq!((w.shown(), focused(&w)), (at("", &["sub"]), button));
        // Escape lets go of the button first, then of the selection.
        w.press(NONE, Key::Escape);
        assert_eq!((focused(&w), w.shown()), (None, at("", &["sub"])));
        w.press(NONE, Key::Escape);
        assert_eq!(w.shown(), at("", &[]));
    }

    #[test]
    fn selecting_with_the_keys_the_filter_and_escape() {
        const NONE: Modifiers = Modifiers::NONE;
        const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        const SHIFT: Modifiers = Modifiers::SHIFT;
        let mut w = Window::new("selecting", &[]);
        for name in ["b.txt", "c.rs", "d.rs"] {
            fs::write(w.home.join(name), "").unwrap();
        }
        w.wait(|app| app.tabs.pane().entries().len() == 5); // the folder is watched, or else read again
        assert_eq!(w.names(), ["sub", "a.txt", "b.txt", "c.rs", "d.rs"]);
        w.draw(Vec::new(), NONE);

        // The view's keys go through the list to the items.
        w.press(NONE, Key::ArrowDown);
        w.press(SHIFT, Key::ArrowDown);
        w.press(SHIFT, Key::ArrowDown);
        assert_eq!(w.shown(), at("", &["sub", "a.txt", "b.txt"]));
        w.press(CTRL, Key::ArrowDown);
        w.press(NONE, Key::Space);
        assert_eq!(w.shown(), at("", &["sub", "a.txt", "b.txt", "c.rs"]));
        w.press(CTRL | SHIFT, Key::A);
        assert_eq!(w.shown(), at("", &["d.rs"]));
        w.press(CTRL, Key::A);
        assert_eq!(w.shown().1.len(), 5);
        w.type_text("c");
        assert_eq!(w.shown(), at("", &["c.rs"]));

        // The filter: its field has the keyboard, and the names that pass are left.
        w.press(CTRL, Key::I);
        assert!(w.app.tabs.pane().filtering);
        w.type_text("*.rs");
        assert_eq!((w.app.tabs.pane().filter(), w.names(), w.shown()), ("*.rs", vec!["c.rs".into(), "d.rs".into()], at("", &["c.rs"])));
        w.press(NONE, Key::ArrowDown); // the field's, not the view's
        assert_eq!(w.shown(), at("", &["c.rs"]));
        // Enter gives the keyboard back to the view, and the filter stays.
        w.press(NONE, Key::Enter);
        w.press(NONE, Key::ArrowDown);
        assert_eq!((w.shown(), w.app.tabs.pane().filter()), (at("", &["d.rs"]), "*.rs"));
        w.press(Modifiers::SHIFT, Key::ArrowUp);
        w.press(CTRL, Key::I);
        w.type_text("x");
        assert!(w.names().is_empty());

        // Escape, a level at a time: the path field, the filter, the selection.
        w.press(CTRL, Key::L);
        w.press(NONE, Key::Escape);
        assert_eq!((w.app.location.is_none(), w.app.tabs.pane().filtering, w.app.tabs.pane().filter()), (true, true, "*.rsx"));
        w.press(NONE, Key::Escape);
        assert_eq!((w.app.tabs.pane().filtering, w.app.tabs.pane().filter(), w.names().len(), w.shown()), (false, "", 5, at("", &["c.rs", "d.rs"])));
        w.press(NONE, Key::Escape);
        assert_eq!(w.shown(), at("", &[]));

        // The filter goes with the place.
        w.press(CTRL, Key::I);
        w.type_text("s");
        w.app.tabs.pane_mut().click(0, Default::default());
        w.run(Cmd::Open);
        assert_eq!((w.shown(), w.app.tabs.pane().filtering, w.app.tabs.pane().filter()), (at("sub", &[]), false, ""));
    }

    #[test]
    fn the_menus() {
        const NONE: Modifiers = Modifiers::NONE;
        let labels = |items: &[menu::MenuItem]| -> Vec<String> {
            let label = |item: &menu::MenuItem| match item {
                menu::MenuItem::Cmd { label, enabled, on, .. } => format!("{label}{}{}", if *enabled { "" } else { " (off)" }, on.map_or("", |on| if on { " ✓" } else { " ·" })),
                menu::MenuItem::Separator => "-".into(),
                menu::MenuItem::Sub(label, items) => format!("{label} ▸ {}", items.len()),
            };
            items.iter().map(label).collect()
        };
        let mut w = Window::new("menus", &[]);
        assert_eq!(labels(&menu::context(&w.app, false)), ["Select all", "-", "Sort by ▸ 4"]);
        w.app.tabs.pane_mut().click(0, Default::default());
        assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open in new tab", "-", "Add to bookmarks"]);
        w.app.tabs.pane_mut().click(1, Default::default()); // a file
        assert_eq!(labels(&menu::context(&w.app, true)), ["Open (off)", "Open in new tab (off)"]);
        w.run(Cmd::Split);
        assert_eq!(labels(&menu::context(&w.app, true)), ["Open (off)", "Open in new tab (off)", "Open in the other pane (off)"]);
        w.run(Cmd::Split);
        w.run(Cmd::ToggleHidden);
        w.run(Cmd::SortBy(crate::order::SortKey::Size));
        assert_eq!(labels(&menu::main(&w.app)), ["Sort by ▸ 4", "Show hidden files ✓", "Filter…", "-", "New tab", "Split view ·", "Sidebar ✓", "Add to bookmarks", "-", "Select all", "Invert selection", "Select matching… (off)", "-", "Reload"]);
        let menu::MenuItem::Sub(_, by) = &menu::main(&w.app)[0] else { panic!("no Sort by") };
        assert_eq!(labels(by), ["Name ·", "Size ✓", "Modified ·", "Kind ·"]);

        // From the keyboard it opens, takes the keys while it is open, and Escape closes it and nothing else.
        w.draw(Vec::new(), NONE);
        w.press(Modifiers::SHIFT, Key::F10);
        assert!(w.menu_open());
        w.press(NONE, Key::Backspace); // Back, were it not open
        w.press(NONE, Key::Escape);
        assert_eq!((w.menu_open(), w.shown()), (false, at("", &["a.txt"])));
        w.press(NONE, Key::Menu);
        assert!(w.menu_open());
    }

    #[test]
    fn a_change_in_the_folder_shown_is_listed_by_itself() {
        let mut w = Window::new("watched", &["sub"]);
        w.app.tabs.pane_mut().click(1, Default::default());
        assert_eq!(w.shown(), at("sub", &["f.txt"]));
        std::thread::sleep(Duration::from_millis(200)); // the watch is asked for, and in place a moment later
        fs::write(w.home.join("sub/a new one"), "").unwrap();
        w.wait(|app| app.tabs.pane().entries().len() == 3);
        assert_eq!((w.names(), w.shown()), (vec!["deep".into(), "a new one".into(), "f.txt".into()], at("sub", &["f.txt"])));
        fs::remove_file(w.home.join("sub/a new one")).unwrap();
        w.wait(|app| app.tabs.pane().entries().len() == 2);
        assert_eq!(w.shown(), at("sub", &["f.txt"]));
        // Another folder is no longer watched once it is left.
        w.run(Cmd::Up);
        std::thread::sleep(Duration::from_millis(200));
        fs::write(w.home.join("sub/unseen"), "").unwrap();
        fs::write(w.home.join("seen"), "").unwrap();
        w.wait(|app| app.tabs.pane().entries().len() == 3);
        assert_eq!(w.shown(), at("", &["sub"]));
    }

    #[test]
    fn a_folder_made_again_is_watched_again() {
        let mut w = Window::new("again", &["sub/deep"]);
        std::thread::sleep(Duration::from_millis(200));
        let deep = w.home.join("sub/deep");
        // The same while something holds the old folder open, a shell in it say: nothing tells of
        // its end then, and reading it again finds the new one.
        let held = fs::File::open(&deep).unwrap();
        fs::remove_dir_all(&deep).unwrap();
        fs::create_dir(&deep).unwrap();
        w.app.run(Cmd::Reload);
        w.wait(|app| app.tabs.pane().entries().is_empty());
        // Until nothing more is told of the old folder's files: the next listing is the new one's doing.
        for _ in 0..2 {
            std::thread::sleep(Duration::from_millis(400));
            w.app.receive();
        }
        fs::write(deep.join("in the new one"), "").unwrap();
        w.wait(|app| app.tabs.pane().entries().len() == 1);
        drop(held);
        // Deleted and made again before the window looks: as `rm -rf build && mkdir build` does.
        fs::remove_dir_all(&deep).unwrap();
        fs::create_dir(&deep).unwrap();
        w.wait(|app| app.tabs.pane().entries().is_empty());
        assert_eq!((w.shown(), w.app.tabs.pane().error(), w.app.said.is_none()), (at("sub/deep", &[]), None, true));
        std::thread::sleep(Duration::from_millis(200));
        fs::write(deep.join("new"), "").unwrap();
        w.wait(|app| app.tabs.pane().entries().len() == 1);
        // Made only after the window saw it missing: Reload shows it, and watches it.
        w.run(Cmd::Up);
        w.run(Cmd::Back);
        fs::remove_dir_all(&deep).unwrap();
        w.wait(|app| app.said.is_some());
        w.settle();
        w.run(Cmd::Back);
        assert!(w.app.tabs.pane().error().is_some());
        fs::create_dir(&deep).unwrap();
        w.app.run(Cmd::Reload);
        w.wait(|app| app.tabs.pane().error().is_none());
        std::thread::sleep(Duration::from_millis(200));
        fs::write(deep.join("newer"), "").unwrap();
        w.wait(|app| app.tabs.pane().entries().len() == 1);
    }

    #[test]
    fn a_folder_that_goes_away_or_may_no_longer_be_read() {
        use std::os::unix::fs::PermissionsExt;
        let mut w = Window::new("gone", &[]);
        w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
        std::thread::sleep(Duration::from_millis(200));
        // Its permissions are taken: the error is in the view, and it is still the place shown.
        let deep = w.home.join("sub/deep");
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o000)).unwrap();
        w.wait(|app| app.tabs.pane().error().is_some());
        assert_eq!((w.shown(), w.app.said.is_none()), (at("sub/deep", &[]), true));
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();
        w.wait(|app| app.tabs.pane().error().is_none());
        // It is deleted with the folder it is in: the nearest one left is shown, and the status row says why.
        fs::remove_dir_all(w.home.join("sub")).unwrap();
        w.wait(|app| app.said.is_some());
        w.settle();
        assert_eq!((w.shown(), w.app.said.as_ref().map(|(what, _)| what.as_str())), (at("", &[]), Some("deep is gone")));
        assert_eq!(w.names(), ["a.txt"]);
        // Back to it is a wrong path like any other, and stays one when it is read again.
        w.run(Cmd::Back);
        assert_eq!((w.shown(), w.app.tabs.pane().error().is_some()), (at("sub/deep", &[]), true));
        w.run(Cmd::Reload);
        assert_eq!((w.shown(), w.app.tabs.pane().error().is_some(), w.app.said.is_none()), (at("sub/deep", &[]), true, true));
    }

    const NONE: Modifiers = Modifiers::NONE;
    // As winit sends Ctrl on Linux.
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..CTRL };

    #[test]
    fn tabs_by_the_keys_and_the_mouse() {
        let mut w = Window::new("tabs", &[]);
        w.draw(Vec::new(), NONE);
        assert_eq!(w.find("New tab (Ctrl+T)"), None, "one tab has no row");
        w.press(CTRL, Key::T);
        w.press(NONE, Key::ArrowDown); // `sub`, in the new one
        w.press(CTRL, Key::Enter);
        assert_eq!((w.tabs(), w.names()), ("Home Home [sub]".into(), vec!["deep".into(), "f.txt".into()]));
        w.press(CTRL, Key::Tab);
        assert_eq!((w.tabs(), w.shown()), ("[Home] Home sub".into(), at("", &[])));
        w.press(CTRL_SHIFT, Key::Tab);
        w.press(CTRL_SHIFT, Key::Tab);
        assert_eq!((w.tabs(), w.shown()), ("Home [Home] sub".into(), at("", &["sub"])), "each keeps its own");
        w.press(Modifiers::ALT, Key::Num3);
        w.press(Modifiers::ALT, Key::Num9); // there is none
        assert_eq!(w.tabs(), "Home Home [sub]");
        w.press(CTRL, Key::W);
        w.press(CTRL_SHIFT, Key::T);
        assert_eq!(w.tabs(), "Home Home [sub]");
        // In the path field Ctrl+W deletes a word, and closes nothing; Ctrl+T is a tab there too.
        w.press(CTRL, Key::L);
        w.press(CTRL, Key::W);
        assert_eq!((w.tabs(), w.app.location.is_some()), ("Home Home [sub]".into(), true));
        w.press(CTRL, Key::T);
        assert_eq!((w.tabs(), w.app.location.is_none()), ("Home Home sub [sub]".into(), true), "the path typed was the other tab's");
        w.press(CTRL, Key::W);

        // The mouse: a click shows one, + opens, × and the middle button close, a drag reorders.
        w.click("New tab (Ctrl+T)", PointerButton::Primary, NONE);
        assert_eq!(w.tabs(), "Home Home sub [sub]");
        w.click("Home", PointerButton::Primary, NONE);
        assert_eq!(w.tabs(), "[Home] Home sub sub");
        w.click("Close sub", PointerButton::Primary, NONE);
        assert_eq!(w.tabs(), "[Home] Home sub");
        w.click("Home", PointerButton::Middle, NONE);
        assert_eq!(w.tabs(), "[Home] sub");
        let (from, to) = (w.find("sub").unwrap().center(), w.find("Home").unwrap().center());
        w.button(from, PointerButton::Primary, true, NONE);
        w.draw(vec![Event::PointerMoved(from + (to - from) / 2.0)], NONE);
        w.draw(vec![Event::PointerMoved(to)], NONE);
        w.button(to, PointerButton::Primary, false, NONE);
        assert_eq!(w.tabs(), "sub [Home]");

        // A folder with the middle button, and the last tab closes the window.
        let row = w.labels.iter().find(|(name, _)| name.starts_with("sub, ")).unwrap().1.center();
        w.click_at(row, PointerButton::Middle, NONE);
        assert_eq!(w.tabs(), "sub Home [sub]");
        for left in ["sub [Home]", "[sub]"] {
            w.press(CTRL, Key::W);
            assert_eq!(w.tabs(), left);
        }
        w.draw(vec![Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }], CTRL);
        assert_eq!((w.tabs().as_str(), &w.asked[..]), ("[sub]", &[ViewportCommand::Close][..]));
    }

    #[test]
    fn two_panes_and_the_focus() {
        let mut w = Window::new("split", &["sub"]);
        w.press(NONE, Key::F3);
        assert_eq!(w.tabs(), "[sub+sub]");
        w.press(NONE, Key::F3);
        assert_eq!(w.tabs(), "[sub]");
        w.press(NONE, Key::F3);
        // The keys, and what they do, are the focused pane's alone.
        w.press(NONE, Key::F6);
        w.press(NONE, Key::Backspace); // nowhere: its history is its own
        w.press(Modifiers::ALT, Key::ArrowUp);
        assert_eq!((w.tabs(), w.shown()), ("[Home+sub]".into(), at("", &["sub"])));
        assert!(w.app.tabs.other().unwrap().selected().is_empty());
        w.type_text("a");
        assert_eq!((w.shown(), w.app.tabs.other().unwrap().selected()), (at("", &["a.txt"]), vec![]));
        // The filter of each is its own, and stays where the focus leaves.
        w.press(CTRL, Key::I);
        w.type_text("a");
        assert_eq!(w.names(), ["a.txt"]);
        w.press(NONE, Key::F6);
        assert_eq!((w.names().len(), w.app.tabs.other().unwrap().filter()), (2, "a"));
        w.type_text("f");
        assert_eq!((w.shown(), w.app.tabs.other().unwrap().filter()), (at("sub", &["f.txt"]), "a"), "the keyboard went with the focus");
        // Escape there is that pane's.
        w.press(NONE, Key::Escape);
        assert_eq!((w.shown(), w.app.tabs.other().unwrap().filter()), (at("sub", &[]), "a"));

        // A press in a pane gives it the focus first, whatever the press is for.
        let right = w.app.panes[1].center() + vec2(0.0, 150.0);
        w.click_at(right, PointerButton::Primary, NONE);
        assert_eq!((w.tabs(), w.shown()), ("[Home+sub]".into(), at("", &[])));
        let left = w.app.panes[0].center() + vec2(0.0, 150.0);
        w.click_at(left, PointerButton::Secondary, NONE);
        assert!(w.menu_open());
        assert_eq!(w.tabs(), "[sub+Home]");
        w.press(NONE, Key::Escape);
        // The side button is Back in the pane it is pressed over.
        w.click_at(right, PointerButton::Extra1, NONE);
        assert_eq!(w.tabs(), "[sub+sub]");
        assert_eq!(w.app.tabs.shown().focused, 1);

        // Into the other pane, which does not take the focus.
        w.type_text("d");
        w.run(Cmd::OpenInOther);
        assert_eq!((w.tabs(), w.app.tabs.shown().focused), ("[sub+deep]".into(), 1));
        // Splitting again leaves the one with the focus.
        w.press(NONE, Key::F3);
        assert_eq!(w.tabs(), "[sub]");
    }

    #[test]
    fn every_pane_shown_hears_of_a_change() {
        let mut w = Window::new("panes", &["sub"]);
        let count = |app: &App, i: usize| app.tabs.shown().panes[i].entries().len();
        w.run(Cmd::Split);
        std::thread::sleep(Duration::from_millis(200));
        // Both on one folder.
        fs::write(w.home.join("sub/new"), "").unwrap();
        w.wait(|app| count(app, 0) == 3 && count(app, 1) == 3);
        // Each on its own, the one without the focus too.
        w.run(Cmd::Home);
        std::thread::sleep(Duration::from_millis(400));
        fs::write(w.home.join("sub/newer"), "").unwrap();
        fs::write(w.home.join("new"), "").unwrap();
        w.wait(|app| count(app, 0) == 3 && count(app, 1) == 4);
        // Of a tab that is not shown nothing is heard: it is read again when it is.
        w.run(Cmd::NewTab);
        std::thread::sleep(Duration::from_millis(200));
        fs::remove_file(w.home.join("sub/newer")).unwrap();
        w.app.run(Cmd::PreviousTab);
        w.wait(|app| count(app, 1) == 3);

        // A folder goes away under both panes: both go to what is left.
        w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
        std::thread::sleep(Duration::from_millis(400));
        fs::remove_dir_all(w.home.join("sub")).unwrap();
        w.wait(|app| app.said.is_some());
        w.settle();
        assert_eq!(w.tabs(), "[Home+Home] Home");
    }

    #[test]
    fn folders_are_counted_in_both_panes() {
        let mut w = Window::new("counts", &[]);
        w.run(Cmd::Split);
        w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
        w.draw(Vec::new(), NONE);
        let (sub, deep) = (w.home.join("sub"), w.home.join("sub/deep"));
        w.wait(|app| app.tabs.pane().items(&deep) == Some(3) && app.tabs.other().unwrap().items(&sub) == Some(3));
    }

    #[test]
    fn a_launch_with_several_paths_and_what_is_remembered() {
        let mut w = Window::new("several", &["sub", "a.txt", "sub", "nope"]);
        assert_eq!(w.tabs(), "[sub] Home sub nope");
        w.wait(|app| (0..4).all(|i| !app.tabs.tab(i).pane().starting));
        w.press(CTRL, Key::Tab);
        assert_eq!(w.shown(), at("", &["a.txt"]));
        w.press(Modifiers::ALT, Key::Num4);
        assert!(w.app.tabs.pane().error().is_some());
        w.run(Cmd::CloseTab);
        w.run(Cmd::Go(Place::Trash)); // no folder, so it is not kept
        w.run(Cmd::ToggleSidebar);
        w.draw(Vec::new(), NONE);

        // Closed, and opened again: Home, unless the settings say otherwise. A path given comes first.
        let dir = w.home.parent().unwrap().to_owned();
        let again = |w: Window, settings: &str, args: &[&str]| {
            let Window { app, _dir, .. } = w;
            drop(app); // writes the state
            std::mem::forget(_dir);
            fs::create_dir_all(dir.join("config/file-explorer")).unwrap();
            fs::write(dir.join("config/file-explorer/settings"), settings).unwrap();
            Window::open(dir.clone(), args)
        };
        let saved = "restore_session = true\nshow_hidden = true\nzoom = 3\nview = icons\nfolders_first = false";
        let mut w = again(w, saved, &[]);
        assert_eq!((w.tabs(), w.app.state.sidebar), ("[sub] Home".into(), false));
        let pane = |w: &Window| (w.app.tabs.pane().hidden(), w.app.tabs.pane().zoom, w.app.tabs.pane().view, w.names());
        let want = || (true, 3, pane::View::Icons, vec![".dot".into(), "deep".into(), "f.txt".into()]);
        assert_eq!(pane(&w), want());
        w.run(Cmd::NewTab);
        assert_eq!(pane(&w), want());
        w.draw(Vec::new(), NONE);
        let w = again(w, saved, &["sub/deep"]);
        assert_eq!(w.tabs(), "[deep]");
        let w = again(w, "", &[]);
        assert_eq!(w.tabs(), "[Home]");
    }

    #[test]
    fn the_sidebar() {
        let mut w = Window::new("sidebar", &["sub"]);
        for name in ["one", "two", "three"] {
            fs::create_dir(w.home.join(name)).unwrap();
        }
        assert!(w.find("Recent").is_some());
        // Ctrl+D: the selected folder, else the one shown.
        w.press(CTRL, Key::D);
        w.type_text("d");
        w.press(CTRL, Key::D);
        let marks = |w: &mut Window, n: usize| w.wait(|app| app.sidebar.listed.bookmarks.len() == n);
        marks(&mut w, 2);
        for name in ["one", "two", "three"] {
            w.app.run(Cmd::EditBookmarks(Edit::Add(w.home.join(name))));
        }
        marks(&mut w, 5);
        assert_eq!(w.bookmarks(), "~/sub\n~/sub/deep\n~/one\n~/two\n~/three\n");

        // A click goes there; the middle button and Ctrl open a tab.
        w.click("one", PointerButton::Primary, NONE);
        assert_eq!(w.tabs(), "[one]");
        w.click("two", PointerButton::Middle, NONE);
        w.click("three", PointerButton::Primary, CTRL);
        assert_eq!(w.tabs(), "one two [three]");
        w.click("Trash", PointerButton::Primary, NONE);
        assert_eq!(w.tabs(), "one two [Trash]");
        w.run(Cmd::CloseTab);
        w.run(Cmd::CloseTab);

        // Renamed in place: the keys are the field's, Escape gives it up, Enter renames.
        for (typed, done, name) in [("no", Key::Escape, "deep"), ("Down there", Key::Enter, "Down there"), ("", Key::Enter, "deep")] {
            let at = w.app.sidebar.listed.bookmarks[1].name.clone();
            w.click(&at, PointerButton::Secondary, NONE);
            w.click("Rename", PointerButton::Primary, NONE);
            assert!(w.app.sidebar.renaming.is_some());
            w.press(NONE, Key::Backspace); // all of it is selected
            w.type_text(typed);
            w.press(NONE, done);
            assert!(w.app.sidebar.renaming.is_none());
            w.wait(|app| app.sidebar.listed.bookmarks[1].name == name);
            assert_eq!(w.tabs(), "[one]");
        }

        // Dragged under the last: a line shows where it goes, and letting go moves it.
        let (from, to) = (w.find("sub").unwrap().center(), w.find("three").unwrap().center() + vec2(0.0, 4.0));
        w.button(from, PointerButton::Primary, true, NONE);
        w.draw(vec![Event::PointerMoved(from + (to - from) / 2.0)], NONE);
        w.draw(vec![Event::PointerMoved(to)], NONE);
        w.button(to, PointerButton::Primary, false, NONE);
        w.wait(|app| app.sidebar.listed.bookmarks[4].name == "sub");
        assert_eq!((w.bookmarks().as_str(), w.tabs().as_str()), ("~/sub/deep\n~/one\n~/two\n~/three\n~/sub\n", "[one]"));
        w.click("two", PointerButton::Secondary, NONE);
        w.click("Remove", PointerButton::Primary, NONE);
        marks(&mut w, 4);
        // Bookmarks that can't be written stay, and the status row says why.
        fs::write(w.home.parent().unwrap().join("config/gtk-3.0/bookmarks"), b"\xff").unwrap();
        w.app.run(Cmd::Bookmark);
        w.wait(|app| app.said.as_ref().is_some_and(|(said, _)| said.contains("can't be read")));

        // Its edge is dragged, within limits; F9 hides it, and so does a narrow window.
        let edge = pos2(w.app.state.sidebar_width, 300.0);
        w.button(edge, PointerButton::Primary, true, NONE);
        w.draw(vec![Event::PointerMoved(edge + vec2(40.0, 0.0))], NONE);
        w.draw(vec![Event::PointerMoved(edge + vec2(60.0, 0.0))], NONE);
        assert_eq!(w.app.state.sidebar_width, edge.x + 60.0);
        w.draw(vec![Event::PointerMoved(edge + vec2(600.0, 0.0))], NONE);
        w.button(edge + vec2(600.0, 0.0), PointerButton::Primary, false, NONE);
        assert_eq!(w.app.state.sidebar_width, 400.0);
        w.press(NONE, Key::F9);
        assert_eq!(w.find("Recent"), None);
        w.press(NONE, Key::F9);
        assert!(w.find("Recent").is_some());
        w.size.x = 619.0;
        assert_eq!(w.find("Recent"), None);
        w.size.x = 620.0;
        assert!(w.find("Recent").is_some());
    }

    #[test]
    fn a_crumb_s_arrow_lists_its_folders() {
        let mut w = Window::new("crumbs", &["sub/deep"]);
        for name in ["other", ".hidden one"] {
            fs::create_dir(w.home.join(name)).unwrap();
        }
        w.click("Folders in Home", PointerButton::Primary, NONE);
        w.wait(|app| app.inside.as_ref().is_some_and(|inside| inside.folders.is_some()));
        assert!(w.menu_open());
        assert_eq!(w.find(".hidden one"), None);
        w.click("other", PointerButton::Primary, NONE);
        assert_eq!((w.shown(), w.menu_open()), (at("other", &[]), false));
    }
}
