//! The window: the toolbar on top, the status row at the bottom and the view between them; what
//! the worker answers, and what each command does.

mod items;
mod list;
mod menu;
mod status;
mod toolbar;

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, PointerButton, Stroke, vec2};
use rustop_common::dialog::files::{PathField, part};
use rustop_common::dialog::frame;
use rustop_common::{MARGIN, cur};

use crate::args::Launch;
use crate::cmd::{self, Cmd};
use crate::entry::{Entry, Kind};
use crate::order::Sort;
use crate::pane::{self, Pane};
use crate::place::Place;
use crate::watch::Watcher;
use crate::worker::{self, Reply, Req};

/// The window's size while it floats, and the least it can have then; tiled, sway decides.
pub const WIDTH: f32 = 1100.0;
pub const HEIGHT: f32 = 700.0;
pub const MIN: [f32; 2] = [520.0, 360.0];

/// Above and below the toolbar.
const PAD: f32 = 8.0;
/// Left and right of the view: a row's own padding puts its text at the window's margin.
const INSET: f32 = 4.0;
/// How long a folder may take before that is said.
const SLOW: Duration = Duration::from_millis(300);
/// How long the status row says what just happened.
const NEWS: Duration = Duration::from_secs(2);

/// Where the view scrolls to when it is next drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    Stay,
    Top,
    /// To the focused entry.
    Focus,
}

pub struct App {
    ctx: egui::Context,
    home: PathBuf,
    // One pane for now; Task 4 makes it tabs.
    pane: Pane,
    requests: Sender<Req>,
    replies: Receiver<Reply>,
    /// When the place shown was last asked for.
    asked: Instant,
    /// The folders the worker was asked to count since the place shown was last listed: each once
    /// a listing, and only those that came into view.
    counting: HashSet<PathBuf>,
    scroll: Scroll,
    /// The location, while it is a text field.
    location: Option<PathField>,
    /// The worker is still looking what the path given at launch is.
    starting: bool,
    /// The field that filters the names is shown.
    filter: bool,
    /// What just happened, for the status row, and when.
    said: Option<(String, Instant)>,
    /// Tells of changes in the folder shown, which is then read again.
    watcher: Watcher,
    changed: Receiver<PathBuf>,
}

fn filter_id() -> egui::Id {
    egui::Id::unique("file-explorer filter")
}

impl App {
    pub fn new(cc: &eframe::CreationContext, launch: Launch) -> App {
        // Font, visuals, and a repaint on every theme change. Once per process.
        rustop_common::init(&cc.egui_ctx);
        App::with(cc.egui_ctx.clone(), rustop_common::home_dir(), launch)
    }

    fn with(ctx: egui::Context, home: PathBuf, launch: Launch) -> App {
        // Ctrl with +, − and 0 are the icons' size, not egui's zoom of the whole window.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let (requests, replies) = worker::spawn(ctx.clone());
        // shortcut: only the first path is shown, the others are for the tabs of Task 4.
        let path = launch.paths.into_iter().next();
        let place = Place::Folder(path.clone().unwrap_or_else(|| home.clone()));
        let (changes, changed) = channel();
        let repaint = ctx.clone();
        let watcher = Watcher::new(move |folder| {
            // The window is gone if nobody takes it.
            let _ = changes.send(folder.to_owned());
            repaint.request_repaint();
        });
        let mut app = App { ctx, home, pane: Pane::new(place), requests, replies, asked: Instant::now(), counting: HashSet::new(), scroll: Scroll::Top, location: None, starting: false, filter: false, said: None, watcher, changed };
        match path {
            Some(path) if launch.select => match path.parent() {
                Some(folder) => app.start(folder.into(), path.file_name().map(OsString::from)),
                None => app.list(),
            },
            // A folder, or a file to show in its folder: the worker looks which.
            Some(path) => {
                app.ask(Req::Find { text: String::new(), from: path });
                app.starting = true;
            }
            None => app.list(),
        }
        app
    }

    /// Does what a key, a button or a menu asked for.
    pub fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Back => self.jump(-1),
            Cmd::Forward => self.jump(1),
            Cmd::Jump(steps) => self.jump(steps),
            Cmd::Up => {
                if self.pane.up() {
                    self.arrived();
                }
            }
            Cmd::Home => self.go(Place::Folder(self.home.clone())),
            Cmd::Reload => self.list(),
            Cmd::EditLocation => {
                // A name that is not UTF-8 can't be typed.
                let shown = self.pane.place().folder().and_then(Path::to_str).unwrap_or("/").trim_end_matches('/');
                self.edit_location(format!("{shown}/"));
            }
            Cmd::Go(place) => self.go(place),
            Cmd::GoTo(text) if text.is_empty() => self.location = None,
            Cmd::GoTo(text) => {
                let from = self.pane.place().folder().unwrap_or(&self.home).to_owned();
                self.ask(Req::Find { text, from });
            }
            Cmd::Complete(text) => self.ask(Req::Complete(text)),
            Cmd::SetView(view) => self.pane.view = view,
            Cmd::ZoomIn => self.pane.zoom = (self.pane.zoom + 1).min(pane::ZOOMS - 1),
            Cmd::ZoomOut => self.pane.zoom = self.pane.zoom.saturating_sub(1),
            Cmd::ZoomReset => self.pane.zoom = pane::ZOOM,
            Cmd::ToggleHidden => self.pane.set_hidden(!self.pane.hidden()),
            Cmd::SortBy(key) => {
                let sort = self.pane.sort();
                self.pane.set_sort(Sort { key, descending: sort.key == key && !sort.descending, ..sort });
            }
            Cmd::Open => {
                // shortcut: only into one folder; opening files is Task 13.
                let chosen = self.pane.selected();
                if let [i] = chosen[..]
                    && let Entry { kind: Kind::Folder, path, .. } = &self.pane.entries()[i]
                {
                    self.go(Place::Folder(path.clone()));
                }
            }
            // shortcut: these two do nothing yet: tabs are Task 4, the sheet that asks for the pattern Task 11.
            Cmd::OpenInNewTab | Cmd::SelectMatching => {}
            Cmd::SelectAll => self.pane.select_all(),
            Cmd::Invert => self.pane.invert(),
            Cmd::Filter => {
                self.filter = true;
                self.ctx.memory_mut(|m| m.request_focus(filter_id()));
            }
            Cmd::ContextMenu => items::open_menu_at_focus(&self.ctx, &self.pane),
            Cmd::Escape => match (self.location.take(), self.filter) {
                (Some(_), _) => {}
                (None, true) => {
                    self.filter = false;
                    self.pane.set_filter("");
                }
                // A button that Tab reached lets go of the keyboard.
                (None, false) => match self.ctx.memory(|m| m.focused()).filter(|_| !self.ctx.text_edit_focused()) {
                    Some(button) => self.ctx.memory_mut(|m| m.surrender_focus(button)),
                    None => self.pane.select_none(),
                },
            },
        }
    }

    /// For the status row, while it is news.
    fn say(&mut self, what: String) {
        self.said = Some((what, Instant::now()));
    }

    /// Watches the folder shown, and no other.
    fn watch(&self) {
        self.watcher.set(self.pane.place().folder().map(Path::to_owned).into_iter().collect());
    }

    fn ask(&self, req: Req) {
        // The thread ends only with the window.
        let _ = self.requests.send(req);
    }

    fn go(&mut self, place: Place) {
        self.pane.go(place);
        self.arrived();
    }

    fn jump(&mut self, steps: isize) {
        if self.pane.jump(steps) {
            self.arrived();
        }
    }

    /// The pane shows another place.
    fn arrived(&mut self) {
        // The pane's filter is empty in another place, so its field goes too.
        (self.location, self.starting, self.filter, self.said) = (None, false, false, None);
        self.scroll = Scroll::Top;
        self.list();
    }

    /// Reads the place shown, for the first time or again, and watches it: a folder that was gone
    /// and is there again is another one to the watcher, which had let go of it.
    fn list(&mut self) {
        self.watch();
        self.asked = Instant::now();
        self.ask(Req::List(self.pane.place().clone()));
    }

    /// The one place where a listing is handed to the pane, which puts it in order here, on the UI's thread.
    fn listed(&mut self, place: &Place, result: Result<Vec<Entry>, String>) {
        if place != self.pane.place() {
            return;
        }
        let first = self.pane.loading();
        self.pane.loaded(place, result);
        self.counting.clear(); // a folder may hold more by now
        if first && self.pane.focused().is_some() {
            self.scroll = Scroll::Focus;
        }
    }

    /// A folder to begin with, which nothing leads back from, and the name to select in it.
    fn start(&mut self, folder: PathBuf, name: Option<OsString>) {
        self.pane = Pane::new(Place::Folder(folder));
        self.select(name);
        self.arrived();
    }

    /// Selects a name in the folder shown, once it is listed: a hidden one is shown for it.
    fn select(&mut self, name: Option<OsString>) {
        if let (Some(name), Some(folder)) = (name, self.pane.place().folder()) {
            self.pane.reveal(folder.join(name));
        }
    }

    /// The folder asked for is not there. One that was shown has gone away under the window, which
    /// goes to the nearest above it that is left; one that never was is only a wrong path.
    fn gone(&mut self, place: Place, error: String, nearest: PathBuf) {
        // (Nor does it go anywhere if the folder is there again by the time it was looked for.)
        if place != *self.pane.place() || self.pane.loading() || self.pane.error().is_some() || place.folder() == Some(&nearest) {
            return self.listed(&place, Err(error));
        }
        self.go(Place::Folder(nearest));
        self.say(format!("{} is gone", place.title()));
    }

    /// Where a path leads: the one given at launch if `text` is empty, else the one typed.
    fn found(&mut self, text: String, result: Result<(PathBuf, Option<OsString>), String>) {
        if text.is_empty() {
            // Not if the user has gone elsewhere meanwhile.
            if std::mem::take(&mut self.starting) {
                match result {
                    Ok((folder, name)) => self.start(folder, name),
                    // Its listing says what is wrong with it.
                    Err(_) => self.list(),
                }
            }
            return;
        }
        // Not if the path was given up or typed on meanwhile.
        let Some(path) = self.location.as_mut().filter(|path| path.text == text) else { return };
        match result {
            Ok((folder, name)) => {
                self.pane.go(Place::Folder(folder));
                self.select(name);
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
                Reply::Counted(dir, items) => self.pane.counted(&dir, items),
                Reply::Completed(text, full, candidates) => {
                    if let Some(path) = &mut self.location {
                        path.completed(&self.ctx, &text, full, candidates);
                    }
                }
                Reply::Found(text, result) => self.found(text, result),
            }
        }
        // The folder shown has changed: it is read again, once for all that was reported.
        let folder = self.pane.place().folder();
        if self.changed.try_iter().filter(|changed| Some(changed.as_path()) == folder).count() > 0 {
            self.list();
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

    /// The entries, or why there are none.
    fn view(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let t = cur();
        if let Some(error) = self.pane.error() {
            let place = self.pane.place();
            let name = place.folder().map_or_else(|| place.title(), |folder| folder.display().to_string());
            return note(ui, &format!("{name} can't be shown: {error}"), t.error);
        }
        if self.pane.loading() {
            match SLOW.checked_sub(self.asked.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => return note(ui, "Reading this folder…", t.dim),
            }
        }
        // shortcut: every view is the list, until the icons of Task 5 and the columns of Task 14.
        let folders = list::show(ui, &mut self.pane, &mut self.scroll, cmds);
        let new: Vec<PathBuf> = folders.into_iter().filter(|dir| self.counting.insert(dir.clone())).collect();
        if !new.is_empty() {
            self.ask(Req::Count(new));
        }
    }
}

impl App {
    /// The field over the view: only the names that contain what is in it are listed.
    fn filter_field(&mut self, ui: &mut egui::Ui) {
        let mut text = self.pane.filter().to_owned();
        frame::outline(ui);
        // As the path field.
        let field = egui::TextEdit::singleline(&mut text).id(filter_id()).hint_text("Filter: names that contain this; * and ? stand for anything").margin(vec2(8.0, 5.0)).min_size(vec2(0.0, toolbar::HEIGHT)).align(egui::Align2::LEFT_CENTER);
        if ui.add(field.desired_width(f32::INFINITY)).changed() {
            self.pane.set_filter(&text);
            self.scroll = Scroll::Top;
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
        self.receive();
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
            let all = ui.max_rect();
            let (top, rest) = all.split_top_bottom_at_y(all.top() + toolbar::HEIGHT + 2.0 * PAD);
            let (mut middle, bottom) = rest.split_top_bottom_at_y((rest.bottom() - status::HEIGHT).max(rest.top()));
            part(ui, "toolbar", top.shrink2(vec2(MARGIN, PAD)), |ui| toolbar::show(ui, &self.pane, &self.home, &mut self.location, &more, &mut cmds));
            let line = Stroke::new(1.0, t.surface);
            ui.painter().hline(all.x_range(), middle.top(), line);
            ui.painter().hline(all.x_range(), middle.bottom(), line);
            if self.filter {
                let field;
                (field, middle) = middle.split_top_bottom_at_y((middle.top() + toolbar::HEIGHT + 2.0 * PAD).min(middle.bottom()));
                part(ui, "filter", field.shrink2(vec2(MARGIN, PAD)), |ui| self.filter_field(ui));
            }
            part(ui, "view", middle.shrink2(vec2(INSET, 0.0)), |ui| self.view(ui, &mut cmds));
            part(ui, "status", bottom, |ui| status::show(ui, &self.pane, self.said.as_ref().map(|(what, _)| what.as_str())));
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers};
    use std::fs;

    /// A window without a screen, in a home of its own with `sub/` (`deep/`, `f.txt`, `.dot`) and
    /// `a.txt`; in `sub/deep/`, `listed`, which its `.hidden` file names, and `broken`, a link to nowhere.
    struct Window {
        app: App,
        home: PathBuf,
        time: f64,
    }

    impl Drop for Window {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    impl Window {
        fn new(tag: &str, args: &[&str]) -> Window {
            let home = std::env::temp_dir().join(format!("file-explorer-ui-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&home);
            fs::create_dir_all(home.join("sub/deep")).unwrap();
            for file in ["a.txt", "sub/f.txt", "sub/.dot", "sub/deep/listed"] {
                fs::write(home.join(file), "").unwrap();
            }
            fs::write(home.join("sub/deep/.hidden"), "listed\n").unwrap();
            std::os::unix::fs::symlink("nowhere", home.join("sub/deep/broken")).unwrap();
            let launch = crate::args::parse(args.iter().map(OsString::from), &home);
            let mut window = Window { app: App::with(egui::Context::default(), home.clone(), launch), home, time: 0.0 };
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
            self.wait(|app| !app.starting && !app.pane.loading());
        }

        fn run(&mut self, cmd: Cmd) {
            self.app.run(cmd);
            self.settle();
        }

        /// A frame of the window, 900 × 500, with these events in it.
        fn draw(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
            events.insert(0, Event::ModifiersChanged(modifiers));
            self.time += 0.05;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 500.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (ctx, app) = (self.app.ctx.clone(), &mut self.app);
            ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear(); // epaint insists they are handled
        }

        /// A key pressed and let go, and the window drawn again once the worker has answered.
        fn press(&mut self, modifiers: Modifiers, key: Key) {
            let events = [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            self.draw(events.to_vec(), modifiers);
            self.settle();
            self.draw(Vec::new(), Modifiers::NONE);
        }

        /// Letters typed.
        fn type_text(&mut self, text: &str) {
            self.draw(vec![Event::Text(text.into())], Modifiers::NONE);
            self.draw(Vec::new(), Modifiers::NONE);
        }

        /// The names listed.
        fn names(&self) -> Vec<String> {
            self.app.pane.entries().iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
        }

        fn menu_open(&self) -> bool {
            egui::Popup::is_any_open(&self.app.ctx)
        }

        /// The folder shown, from home on, and the names selected in it.
        fn shown(&self) -> (String, Vec<String>) {
            let pane = &self.app.pane;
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
        assert_eq!((w.shown(), w.app.pane.hidden()), (at("sub", &[".dot"]), true));
        let w = Window::new("listed", &["sub/deep/listed"]);
        assert_eq!((w.shown(), w.app.pane.hidden()), (at("sub/deep", &["listed"]), true));
        // A link that leads nowhere is an item of its folder like any other.
        let w = Window::new("broken", &["sub/deep/broken"]);
        assert_eq!((w.shown(), w.app.pane.hidden(), w.app.pane.error()), (at("sub/deep", &["broken"]), false, None));
        let w = Window::new("missing", &["nope/x"]);
        assert_eq!((w.shown(), w.app.pane.error().is_some()), (at("nope/x", &[]), true));
    }

    #[test]
    fn moving_around() {
        let mut w = Window::new("moving", &[]);
        w.app.pane.click(1, Default::default()); // folders come first
        w.run(Cmd::Open);
        assert_eq!(w.shown(), at("", &["a.txt"]), "a file is not gone into");
        w.app.pane.click(0, Default::default());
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
        assert_eq!(w.app.pane.error(), Some("not built yet"));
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
            assert_eq!((w.shown(), w.app.pane.hidden()), (at("sub/deep", &[name]), name == "listed"));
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
        assert_eq!((w.app.pane.sort().key, w.app.pane.sort().descending), (crate::order::SortKey::Size, true));
        w.run(Cmd::Escape);
        assert!(w.app.pane.selected().is_empty());
    }

    #[test]
    fn a_key_is_a_command_or_the_field_s_and_never_both() {
        const NONE: Modifiers = Modifiers::NONE;
        // As winit sends Ctrl on Linux, which is what egui's own shortcuts go by.
        const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        const ALT: Modifiers = Modifiers::ALT;
        let mut w = Window::new("keys", &["sub"]);
        let zoom = |w: &Window| (w.app.pane.zoom, w.app.ctx.zoom_factor());
        let text = |w: &Window| w.app.location.as_ref().map(|path| path.text.clone());

        // Nothing has the keyboard: a key is its command, and egui's own zoom stays out of it.
        w.press(ALT, Key::ArrowUp);
        assert_eq!(w.shown(), at("", &["sub"]));
        w.press(CTRL, Key::H);
        assert!(w.app.pane.hidden());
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
        assert_eq!((text(&w).as_deref(), w.app.pane.hidden(), w.shown()), (Some(&whole[..whole.len() - 2]), true, at("sub", &[])));
        // Every other key is its command there too, and the field does not get it as well.
        w.press(CTRL, Key::Plus);
        assert_eq!((text(&w).as_deref(), zoom(&w)), (Some(&whole[..whole.len() - 2]), (pane::ZOOM + 1, 1.0)));
        w.press(ALT, Key::ArrowRight); // Forward, and no word to the right
        assert_eq!((text(&w), w.shown()), (None, at("", &["sub"])));

        // Escape goes back one level at a time: the field, then the selection.
        w.app.pane.click(0, Default::default());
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
        w.wait(|app| app.pane.entries().len() == 5); // the folder is watched, or else read again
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
        assert!(w.app.filter);
        w.type_text("*.rs");
        assert_eq!((w.app.pane.filter(), w.names(), w.shown()), ("*.rs", vec!["c.rs".into(), "d.rs".into()], at("", &["c.rs"])));
        w.press(NONE, Key::ArrowDown); // the field's, not the view's
        assert_eq!(w.shown(), at("", &["c.rs"]));
        // Enter gives the keyboard back to the view, and the filter stays.
        w.press(NONE, Key::Enter);
        w.press(NONE, Key::ArrowDown);
        assert_eq!((w.shown(), w.app.pane.filter()), (at("", &["d.rs"]), "*.rs"));
        w.press(Modifiers::SHIFT, Key::ArrowUp);
        w.press(CTRL, Key::I);
        w.type_text("x");
        assert!(w.names().is_empty());

        // Escape, a level at a time: the path field, the filter, the selection.
        w.press(CTRL, Key::L);
        w.press(NONE, Key::Escape);
        assert_eq!((w.app.location.is_none(), w.app.filter, w.app.pane.filter()), (true, true, "*.rsx"));
        w.press(NONE, Key::Escape);
        assert_eq!((w.app.filter, w.app.pane.filter(), w.names().len(), w.shown()), (false, "", 5, at("", &["c.rs", "d.rs"])));
        w.press(NONE, Key::Escape);
        assert_eq!(w.shown(), at("", &[]));

        // The filter goes with the place.
        w.press(CTRL, Key::I);
        w.type_text("s");
        w.app.pane.click(0, Default::default());
        w.run(Cmd::Open);
        assert_eq!((w.shown(), w.app.filter, w.app.pane.filter()), (at("sub", &[]), false, ""));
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
        w.app.pane.click(0, Default::default());
        assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open in new tab (off)"]);
        w.app.pane.click(1, Default::default()); // a file
        assert_eq!(labels(&menu::context(&w.app, true)), ["Open (off)", "Open in new tab (off)"]);
        w.run(Cmd::ToggleHidden);
        w.run(Cmd::SortBy(crate::order::SortKey::Size));
        assert_eq!(labels(&menu::main(&w.app)), ["Sort by ▸ 4", "Show hidden files ✓", "Filter…", "-", "Select all", "Invert selection", "Select matching… (off)", "-", "Reload"]);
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
        w.app.pane.click(1, Default::default());
        assert_eq!(w.shown(), at("sub", &["f.txt"]));
        std::thread::sleep(Duration::from_millis(200)); // the watch is asked for, and in place a moment later
        fs::write(w.home.join("sub/a new one"), "").unwrap();
        w.wait(|app| app.pane.entries().len() == 3);
        assert_eq!((w.names(), w.shown()), (vec!["deep".into(), "a new one".into(), "f.txt".into()], at("sub", &["f.txt"])));
        fs::remove_file(w.home.join("sub/a new one")).unwrap();
        w.wait(|app| app.pane.entries().len() == 2);
        assert_eq!(w.shown(), at("sub", &["f.txt"]));
        // Another folder is no longer watched once it is left.
        w.run(Cmd::Up);
        std::thread::sleep(Duration::from_millis(200));
        fs::write(w.home.join("sub/unseen"), "").unwrap();
        fs::write(w.home.join("seen"), "").unwrap();
        w.wait(|app| app.pane.entries().len() == 3);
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
        w.wait(|app| app.pane.entries().is_empty());
        // Until nothing more is told of the old folder's files: the next listing is the new one's doing.
        for _ in 0..2 {
            std::thread::sleep(Duration::from_millis(400));
            w.app.receive();
        }
        fs::write(deep.join("in the new one"), "").unwrap();
        w.wait(|app| app.pane.entries().len() == 1);
        drop(held);
        // Deleted and made again before the window looks: as `rm -rf build && mkdir build` does.
        fs::remove_dir_all(&deep).unwrap();
        fs::create_dir(&deep).unwrap();
        w.wait(|app| app.pane.entries().is_empty());
        assert_eq!((w.shown(), w.app.pane.error(), w.app.said.is_none()), (at("sub/deep", &[]), None, true));
        std::thread::sleep(Duration::from_millis(200));
        fs::write(deep.join("new"), "").unwrap();
        w.wait(|app| app.pane.entries().len() == 1);
        // Made only after the window saw it missing: Reload shows it, and watches it.
        w.run(Cmd::Up);
        w.run(Cmd::Back);
        fs::remove_dir_all(&deep).unwrap();
        w.wait(|app| app.said.is_some());
        w.settle();
        w.run(Cmd::Back);
        assert!(w.app.pane.error().is_some());
        fs::create_dir(&deep).unwrap();
        w.app.run(Cmd::Reload);
        w.wait(|app| app.pane.error().is_none());
        std::thread::sleep(Duration::from_millis(200));
        fs::write(deep.join("newer"), "").unwrap();
        w.wait(|app| app.pane.entries().len() == 1);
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
        w.wait(|app| app.pane.error().is_some());
        assert_eq!((w.shown(), w.app.said.is_none()), (at("sub/deep", &[]), true));
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();
        w.wait(|app| app.pane.error().is_none());
        // It is deleted with the folder it is in: the nearest one left is shown, and the status row says why.
        fs::remove_dir_all(w.home.join("sub")).unwrap();
        w.wait(|app| app.said.is_some());
        w.settle();
        assert_eq!((w.shown(), w.app.said.as_ref().map(|(what, _)| what.as_str())), (at("", &[]), Some("deep is gone")));
        assert_eq!(w.names(), ["a.txt"]);
        // Back to it is a wrong path like any other, and stays one when it is read again.
        w.run(Cmd::Back);
        assert_eq!((w.shown(), w.app.pane.error().is_some()), (at("sub/deep", &[]), true));
        w.run(Cmd::Reload);
        assert_eq!((w.shown(), w.app.pane.error().is_some(), w.app.said.is_none()), (at("sub/deep", &[]), true, true));
    }
}
