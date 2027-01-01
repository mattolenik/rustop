//! The picker as it is drawn: a sidebar, the folder's files and a preview, under a path. What each
//! part draws is in the modules below; here is what the parts do together.

mod preview;
mod rows;
mod sidebar;
mod toolbar;

pub use rows::{icon, icon_in};
pub use sidebar::{nearest, place_row, section_title};
pub use toolbar::{arrow, crumbs};

use super::places::Place;
use super::worker::{self, Found, Reply, Req, Roots, Sidebar, There};
use super::{Filter, Mode, Model, absolute};
use crate::cur;
use crate::dialog::frame;
use egui::text::{CCursor, CCursorRange};
use egui::{Id, Key, Modifiers, Rect, Stroke, UiBuilder, vec2};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

const GAP: f32 = 8.0;
const SIDEBAR: f32 = 150.0;
const PREVIEW: f32 = 190.0;

pub enum Picked {
    None,
    Accept(Vec<PathBuf>),
}

pub struct Picker {
    ctx: egui::Context,
    model: Model,
    roots: Roots,
    requests: Sender<Req>,
    replies: Receiver<Reply>,
    sidebar: Sidebar,
    /// Since when the folder is being read.
    listing: Option<Instant>,
    /// The folder is the one remembered, which can be gone by now.
    remembered: bool,
    /// Save: the name, and the text of its field. Not every name is text: this one is answered as it
    /// was given or picked until the field is edited.
    name: OsString,
    name_text: String,
    /// Its text before the extension is yet to be selected.
    select_stem: bool,
    /// To select in the folder once it is read, and whether the user asked for it.
    select: Option<(OsString, bool)>,
    /// The entry the arrow keys move from, and the one Shift selects from.
    cursor: Option<OsString>,
    anchor: Option<OsString>,
    /// The selection is the filter's first match, and none of the user's.
    first_match: bool,
    /// Bring the cursor into view.
    scroll: bool,
    /// The path, while it is a text field.
    path: Option<PathField>,
    new_folder: Option<NewFolder>,
    /// The file to save as, while the worker looks what is there, and since when.
    checking: Option<(PathBuf, Instant)>,
    /// The file that would be replaced.
    question: Option<PathBuf>,
    /// The entry the last click was on.
    clicked: Option<OsString>,
    /// What went wrong, over the end of the list.
    message: Option<String>,
    preview: Option<preview::Preview>,
    /// The rows as they were drawn last.
    #[cfg(test)]
    drawn: Vec<(OsString, Rect)>,
}

/// A path as a text field: Tab completes it, and under it is what Tab found or what is wrong.
#[derive(Default)]
pub struct PathField {
    pub text: String,
    /// What Tab found, if it is more than one.
    candidates: Vec<String>,
    pub error: Option<String>,
    /// Which of them the arrows are on, and the text up to its last `/` as Tab left it: the one chosen goes after that.
    on: Option<usize>,
    head: String,
}

/// What was pressed in a path field.
#[derive(Debug, PartialEq)]
pub enum PathKey {
    /// The text is to be completed: the answer goes to `PathField::completed`.
    Tab,
    Enter,
}

#[derive(Default)]
struct NewFolder {
    name: String,
    error: Option<String>,
}

/// Of the widgets that are given the keyboard.
fn id(name: &str) -> Id {
    Id::unique(("file picker", name))
}

/// Selects the characters `from..to` of a text field.
pub fn select_text(ctx: &egui::Context, id: Id, from: usize, to: usize) {
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))));
    state.store(ctx, id);
}

impl Picker {
    /// `folder`: where to open (None: the folder last used, else home). `name` is the file to save
    /// as, or the one to select.
    pub fn new(ctx: &egui::Context, mode: Mode, folder: Option<PathBuf>, name: Option<OsString>, filters: Vec<Filter>, filter: usize) -> Picker {
        let roots = Roots { home: crate::home_dir(), config: crate::config_dir(), state: crate::state_dir() };
        Picker::with_roots(ctx, roots, Model::new(mode, folder.map(|f| absolute(&f)).unwrap_or_default(), filters, filter), name)
    }

    /// A `model` with an empty folder opens in the one last used.
    fn with_roots(ctx: &egui::Context, roots: Roots, mut model: Model, name: Option<OsString>) -> Picker {
        let remembered = model.folder().as_os_str().is_empty();
        if remembered {
            let last = std::fs::read(roots.last_folder()).map(|b| PathBuf::from(OsString::from_vec(b)));
            model.restart(last.ok().filter(|p| p.is_absolute()).unwrap_or_else(|| roots.home.clone()));
        }
        let (requests, replies) = worker::spawn(ctx.clone(), roots.clone());
        let mut picker = Picker {
            ctx: ctx.clone(),
            model,
            roots,
            requests,
            replies,
            sidebar: Sidebar::default(),
            listing: None,
            remembered,
            name: OsString::new(),
            name_text: String::new(),
            select_stem: false,
            select: None,
            cursor: None,
            anchor: None,
            first_match: false,
            scroll: false,
            path: None,
            new_folder: None,
            checking: None,
            question: None,
            clicked: None,
            message: None,
            preview: None,
            #[cfg(test)]
            drawn: Vec::new(),
        };
        picker.ask(Req::Sidebar); // first: the folder can take long
        picker.list();
        match name {
            Some(name) if picker.saving() => picker.set_name(name),
            name => picker.select = name.map(|name| (name, false)),
        }
        picker
    }

    pub fn filter(&self) -> usize {
        self.model.filter()
    }

    /// Escape has something to close or clear first. Ask before `show`, which does it.
    pub fn wants_escape(&self) -> bool {
        self.question.is_some() || self.new_folder.is_some() || self.path.is_some() || !self.model.typed().is_empty()
    }

    /// Saves the folder shown as the last one used. Call when the dialog is accepted.
    pub fn remember(&self) {
        // Opening elsewhere next time is no reason to trouble the user.
        let _ = crate::write_atomic(&self.roots.last_folder(), self.model.folder().as_os_str().as_bytes());
    }

    /// Everything between the title row and the button row. `Accept` on Enter or a double click on
    /// a file.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Picked {
        let checked = self.receive();
        self.keys(ui);

        let mut done = None;
        if self.saving() {
            if self.name_row(ui) {
                done = self.activate();
            }
            ui.add_space(GAP);
        }
        if self.toolbar(ui) {
            done = self.activate();
        }
        ui.add_space(GAP);

        let body = ui.available_rect_before_wrap();
        ui.allocate_rect(body, egui::Sense::hover());
        let line = Stroke::new(1.0, cur().surface);
        ui.painter().hline(body.x_range(), body.top(), line);
        ui.painter().hline(body.x_range(), body.bottom(), line);
        let inside = body.shrink2(vec2(0.0, 1.0));
        let (side, mut middle) = inside.split_left_right_at_x(inside.left() + SIDEBAR);
        ui.painter().vline(side.right(), body.y_range(), line);
        self.update_preview();
        if self.preview.is_some() {
            let (list, pane) = middle.split_left_right_at_x((middle.right() - PREVIEW).max(middle.left()));
            ui.painter().vline(pane.left(), body.y_range(), line);
            part(ui, "preview", pane.shrink2(vec2(12.0, 10.0)), |ui| self.preview_pane(ui));
            middle = list;
        }
        part(ui, "sidebar", side, |ui| self.sidebar_pane(ui));
        done = part(ui, "files", middle.shrink2(vec2(GAP, 0.0)), |ui| self.files_pane(ui)).or(done);

        if self.question.is_none() && ui.memory(|m| m.focused().is_none()) {
            let home = match () {
                () if self.new_folder.is_some() => "new folder",
                () if self.path.is_some() => "path",
                () if self.saving() => "name",
                () => "filter",
            };
            ui.memory_mut(|m| m.request_focus(id(home)));
            ui.ctx().request_repaint(); // the field gets the keys from its next frame on
        }
        checked.or(done).map_or(Picked::None, Picked::Accept)
    }

    /// The paths if the user pressed the accept button now; None if there is nothing to accept yet,
    /// and for a Save: whether there is a file to replace is found out first, and then `show` accepts or
    /// asks.
    pub fn accept(&mut self) -> Option<Vec<PathBuf>> {
        self.ctx.request_repaint(); // most of what follows changes what is shown
        if self.path.is_some() {
            self.find();
            return None;
        }
        // Without its folder, or into the wrong one: not before the new folder is made or given up.
        if self.question.is_some() || self.new_folder.is_some() {
            return None;
        }
        if !matches!(self.model.mode(), Mode::Folder | Mode::Folders)
            && let Some(folder) = self.one_folder()
        {
            self.go(folder);
            return None;
        }
        // The list says why the folder can't be read, or that it still is being.
        if self.model.error().is_some() || self.listing.is_some() {
            return None;
        }
        // Whoever is looking for something in the folder shown does not mean the folder itself.
        if !self.saving() && !self.model.typed().is_empty() && self.model.chosen().next().is_none() {
            self.message = Some(if self.model.visible().is_empty() {
                format!("Nothing here matches {}", self.model.typed())
            } else {
                "Nothing is selected: choose something here, or clear the filter".into()
            });
            return None;
        }
        let paths = self.model.answer(&self.name);
        if !self.saving() {
            if paths.is_none() {
                self.message = Some("Nothing is selected: choose a file first".into());
            }
            return paths;
        }
        let Some(paths) = paths else {
            self.message = Some(if self.name.is_empty() { "Type a name for the file first".into() } else { format!("A file can't be named {}", self.name_text) });
            return None;
        };
        let path = paths.into_iter().next()?;
        if self.checking.as_ref().is_none_or(|(asked, _)| *asked != path) {
            self.message = None;
            self.ask(Req::Check(path.clone()));
            self.checking = Some((path, Instant::now()));
        }
        None
    }

    /// What is at the path to save to is known: the answer, if nothing is.
    fn checked(&mut self, path: PathBuf, there: std::io::Result<There>) -> Option<Vec<PathBuf>> {
        // Not if the name or the folder is another one by now.
        self.checking.take_if(|(asked, _)| *asked == path)?;
        match there {
            Ok(There::Nothing) => return Some(vec![path]),
            Ok(There::Folder) => self.go(path),
            Ok(There::File) => {
                self.question = Some(path);
                // For its Cancel button to take.
                self.ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
            }
            Err(e) => self.message = Some(format!("Can't save as {}: {e}", self.name_text)),
        }
        None
    }

    /// Enter and a double click: into a folder, else accept.
    fn activate(&mut self) -> Option<Vec<PathBuf>> {
        match self.one_folder() {
            Some(folder) => {
                self.go(folder);
                None
            }
            None => self.accept(),
        }
    }

    fn saving(&self) -> bool {
        self.model.mode() == Mode::Save
    }

    /// The folder that is all there is selected.
    fn one_folder(&self) -> Option<PathBuf> {
        let mut chosen = self.model.chosen();
        let first = chosen.next().filter(|e| e.dir)?;
        chosen.next().is_none().then(|| self.model.folder().join(&first.name))
    }

    fn ask(&self, req: Req) {
        // The thread ends only with the picker.
        let _ = self.requests.send(req);
    }

    fn go(&mut self, folder: PathBuf) {
        self.model.go(folder);
        self.arrived();
    }

    fn back(&mut self) {
        if self.model.back() {
            self.arrived();
        }
    }

    fn up(&mut self) {
        if self.model.up() {
            self.arrived();
        }
    }

    /// The model shows another folder.
    fn arrived(&mut self) {
        (self.path, self.new_folder, self.checking, self.question, self.message) = (None, None, None, None, None);
        (self.select, self.cursor, self.anchor, self.clicked) = (None, None, None, None);
        (self.remembered, self.first_match) = (false, false);
        self.list();
    }

    fn list(&mut self) {
        self.listing = Some(Instant::now());
        self.ask(Req::List(self.model.folder().into()));
        self.ctx.request_repaint();
    }

    /// Takes the worker's replies; the answer, if one of them settles it.
    fn receive(&mut self) -> Option<Vec<PathBuf>> {
        let mut done = None;
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Listed(folder, result) if folder == self.model.folder() => {
                    if std::mem::take(&mut self.remembered) && result.is_err() && folder != self.roots.home {
                        self.model.restart(self.roots.home.clone());
                        self.list();
                        continue;
                    }
                    self.listing = None;
                    self.model.loaded(&folder, result);
                    self.select_asked();
                    self.select_first(); // what was typed meanwhile
                }
                Reply::Listed(..) => {}
                Reply::Preview(path, result) => self.previewed(&path, result),
                Reply::Completed(text, full, candidates) => {
                    if let Some(path) = &mut self.path {
                        path.completed(&self.ctx, &text, full, candidates);
                    }
                }
                Reply::Found(text, result) => {
                    let Some(path) = self.path.as_mut().filter(|p| p.text == text) else { continue };
                    match result {
                        Ok(Found { folder, name }) => {
                            self.go(folder);
                            match name {
                                Some(name) if self.saving() => self.set_name(name),
                                name => self.select = name.map(|name| (name, true)),
                            }
                        }
                        Err(e) => (path.error, path.candidates) = (Some(e), Vec::new()),
                    }
                }
                Reply::Checked(path, there) => done = self.checked(path, there).or(done),
                Reply::Sidebar(sidebar) => self.sidebar = sidebar,
                Reply::Failed(message) => self.message = Some(message),
                Reply::Made(path, result) => {
                    // Not if the user has gone elsewhere, or given it up.
                    let here = path.parent() == Some(self.model.folder());
                    let Some(new) = self.new_folder.as_mut().filter(|_| here) else { continue };
                    match result {
                        Ok(()) => self.go(path),
                        Err(e) => new.error = Some(e.to_string()),
                    }
                }
            }
        }
        done
    }

    fn select_asked(&mut self) {
        let Some((name, asked)) = self.select.take() else { return };
        if asked && name.as_encoded_bytes().starts_with(b".") && !self.model.hidden() {
            self.model.toggle_hidden();
        }
        if self.model.visible().iter().any(|e| e.name == name) {
            self.pick(&name, false, false);
        } else if asked {
            self.message = Some(format!("{} is not of the kind to choose here", name.display()));
        }
    }

    /// What a click on an entry does.
    fn pick(&mut self, name: &OsStr, ctrl: bool, shift: bool) {
        (self.message, self.checking, self.question) = (None, None, None);
        self.first_match = false;
        let visible = self.model.visible();
        let place = |name: &OsStr| visible.iter().position(|e| e.name == name);
        let Some(to) = place(name) else { return };
        if self.saving() && !visible[to].dir {
            // Whether to replace it is asked later.
            (self.name, self.name_text) = (name.into(), name.to_string_lossy().into_owned());
        }
        let many = matches!(self.model.mode(), Mode::OpenMany | Mode::Folders);
        if shift && many {
            let from = self.anchor.as_deref().and_then(place).unwrap_or(to);
            let range: Vec<OsString> = visible[from.min(to)..=from.max(to)].iter().map(|e| e.name.clone()).collect();
            self.model.select_none();
            range.iter().for_each(|name| self.model.select(name, true));
        } else {
            self.model.select(name, ctrl);
        }
        if !shift || self.anchor.is_none() {
            self.anchor = Some(name.into());
        }
        self.cursor = Some(name.into());
        self.scroll = true;
    }

    /// Moves the selection.
    fn step(&mut self, by: isize, shift: bool) {
        let visible = self.model.visible();
        let Some(last) = visible.len().checked_sub(1) else { return };
        let now = self.cursor.as_ref().and_then(|c| visible.iter().position(|e| e.name == *c));
        let next = match now {
            Some(now) => now.saturating_add_signed(by).min(last),
            None if by > 0 => 0,
            None => last,
        };
        let name = visible[next].name.clone();
        self.pick(&name, false, shift);
    }

    /// The Name field's text as the caller or a typed path gave it.
    fn set_name(&mut self, name: OsString) {
        self.checking = None;
        self.name_text = name.to_string_lossy().into_owned();
        (self.name, self.select_stem) = (name, true);
    }

    fn open_path(&mut self, text: String) {
        self.checking = None;
        self.path = Some(PathField::open(&self.ctx, text));
    }

    /// Goes where the typed path leads, once that is known.
    fn find(&mut self) {
        if let Some(path) = &self.path {
            self.ask(Req::Find { text: path.text.clone(), folder: self.model.folder().into(), new: self.saving() });
        }
    }

    fn make_folder(&mut self) {
        let Some(new) = &mut self.new_folder else { return };
        if matches!(new.name.as_str(), "" | "." | "..") || new.name.contains('/') {
            new.error = Some("A folder can't be named that".into());
            return;
        }
        let path = self.model.folder().join(&new.name);
        self.ask(Req::NewFolder(path));
    }

    fn type_filter(&mut self, text: &str) {
        self.model.set_typed(text);
        self.scroll = true;
        if text.is_empty() && std::mem::take(&mut self.first_match) {
            self.model.select_none();
            (self.cursor, self.anchor) = (None, None);
        }
        self.relisted();
    }

    /// Other entries of the folder are listed than before.
    fn relisted(&mut self) {
        self.message = None;
        self.select_first();
    }

    /// Of a filtered list, unless something in it is selected.
    fn select_first(&mut self) {
        // Enter then takes the first match. Not a file to save over: that is for the user to name.
        if !self.model.typed().is_empty() && self.model.chosen().next().is_none() {
            let first = self.model.visible().first().filter(|e| e.dir || !self.saving()).map(|e| e.name.clone());
            if let Some(first) = first {
                self.pick(&first, false, false);
                self.first_match = true;
            }
        }
    }

    /// The keys that are not the fields' own, taken before they see them.
    fn keys(&mut self, ui: &egui::Ui) {
        // A field without the focus drops its selection.
        if self.select_stem && ui.memory(|m| m.has_focus(id("name"))) {
            self.select_stem = false;
            // The extension mostly stays.
            let stem = Path::new(&self.name_text).file_stem().unwrap_or_default().to_string_lossy().chars().count();
            select_text(&self.ctx, id("name"), 0, stem);
        }
        if egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            let closed = self.question.take().is_some() || self.new_folder.take().is_some() || self.path.take().is_some();
            if !closed && !self.model.typed().is_empty() {
                self.type_filter("");
            }
        }
        if self.question.is_some() || self.new_folder.is_some() {
            return;
        }
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::ALT, Key::ArrowLeft) {
            self.back();
        }
        if pressed(Modifiers::ALT, Key::ArrowUp) {
            self.up();
        }
        if pressed(Modifiers::COMMAND, Key::H) {
            self.model.toggle_hidden();
            self.relisted();
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.ask(Req::Bookmark { folder: self.model.folder().into(), add: true });
        }
        if pressed(Modifiers::COMMAND, Key::L) {
            // A name that is not UTF-8 can't be typed.
            let shown = self.model.folder().to_str().unwrap_or("/").trim_end_matches('/');
            self.open_path(format!("{shown}/"));
        }

        let focused = |name| ui.memory(|m| m.has_focus(id(name)));
        let (filter, name) = (focused("filter"), focused("name"));
        if !filter && !name {
            return;
        }
        self.typed_path(ui, name);
        // Not by holding the key down that cleared the filter.
        let fresh = |e: &egui::Event| matches!(e, egui::Event::Key { key: Key::Backspace, pressed: true, repeat: false, .. });
        if filter && self.model.typed().is_empty() && ui.input(|i| i.modifiers.is_none() && i.events.iter().any(fresh)) {
            self.up();
        }
        let modifiers = ui.input(|i| i.modifiers);
        if modifiers.alt || modifiers.command {
            return;
        }
        let presses = |key| ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key)) as isize;
        let page = ((ui.available_height() / rows::height(ui)) as isize - 5).max(1);
        let by = presses(Key::ArrowDown) - presses(Key::ArrowUp) + page * (presses(Key::PageDown) - presses(Key::PageUp));
        if by != 0 {
            self.step(by, modifiers.shift);
        }
    }

    /// No name has a `/` in it and few start with `~`: typed or pasted into the filter or the name,
    /// they start a path.
    fn typed_path(&mut self, ui: &egui::Ui, name: bool) {
        let selected = |id| egui::text_edit::TextEditState::load(ui.ctx(), id).and_then(|s| s.cursor.char_range());
        let replaced = || selected(id("name")).is_some_and(|r| !r.is_empty() && r.sorted_cursors()[0].index == CCursor::new(0).index);
        let at_start = if name { self.name_text.is_empty() || replaced() } else { self.model.typed().is_empty() };
        let starts = |t: &str| t.starts_with('/') || t.starts_with("~/") || (t.starts_with('~') && at_start);
        let mut path: Option<String> = None;
        ui.input_mut(|i| {
            i.events.retain(|e| {
                let (egui::Event::Text(text) | egui::Event::Paste(text)) = e else { return true };
                let line = text.lines().next().unwrap_or_default();
                if path.is_none() && !starts(line) {
                    return true;
                }
                path.get_or_insert_default().push_str(line);
                false
            });
        });
        if let Some(path) = path {
            self.open_path(path);
        }
    }
}

/// Draws a part of a window in `rect` and nowhere else.
pub fn part<R>(ui: &mut egui::Ui, name: &str, rect: Rect, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().id_salt(name).max_rect(rect), |ui| {
        ui.shrink_clip_rect(rect);
        ui.spacing_mut().scroll.fade.strength = 0.0; // it dims a selected row at the edge
        draw(ui)
    })
    .inner
}

/// The folders on the way to `path`, for the toolbar; those above home are left out.
pub fn parts(path: &Path, home: &Path) -> Vec<Place> {
    let mut parts: Vec<Place> = Vec::new();
    for folder in path.ancestors() {
        let at_home = folder == home;
        let name = if at_home { "Home".into() } else { folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned() };
        parts.push(Place { name, path: folder.into() });
        if at_home {
            break;
        }
    }
    parts.reverse();
    parts
}

/// The local calendar's reading of a time in seconds since 1970.
pub fn local_time(seconds: i64) -> Option<libc::tm> {
    // SAFETY: all zeros is a `tm`; `localtime_r` only writes to it, or answers null.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&seconds, &mut tm).is_null()).then_some(tm)
    }
}

/// Seconds since 1970, negative before it.
pub fn unix_seconds(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |s| -s),
    }
}

/// `Dec 27 14:02`, or `Dec 27 2024` when that is more than a year from `now`; both in seconds.
pub fn date_text(time: i64, now: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const YEAR: u64 = 365 * 24 * 3600;
    let Some(tm) = local_time(time) else { return String::new() };
    let month = MONTHS[tm.tm_mon.rem_euclid(12) as usize];
    if time.abs_diff(now) > YEAR {
        format!("{month} {:02} {}", tm.tm_mday, i64::from(tm.tm_year) + 1900)
    } else {
        format!("{month} {:02} {:02}:{:02}", tm.tm_mday, tm.tm_hour, tm.tm_min)
    }
}

/// When an entry was changed, as text.
fn modified(e: &super::Entry) -> String {
    e.modified.map(|t| date_text(unix_seconds(t), unix_seconds(std::time::SystemTime::now()))).unwrap_or_default()
}

#[cfg(test)]
mod tests;
