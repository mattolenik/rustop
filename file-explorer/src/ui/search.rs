//! Searching in the window: the field in the toolbar, and what the searches find, which is handed to the pane that shows it.

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui::{self, Align, Key, Layout, vec2};
use rustop_common::dialog::files::{arrow, select_text};
use rustop_common::dialog::frame;

use super::{App, toolbar};
use crate::apps;
use crate::cmd::Cmd;
use crate::entry::Entry;
use crate::pane::Pane;
use crate::search::Ended;
use crate::place::Place;

/// With less room than this at the toolbar's right the field is only its icon, until it is asked for.
pub const NARROW: f32 = 480.0;
const WIDTH: f32 = 180.0;
/// With so much room for it and all at its left the field keeps the room of its switch.
const ROOMY: f32 = 760.0;
/// For so many seconds nothing is typed before the search begins.
const PAUSE: f64 = 0.25;

enum Heard {
    Found(Vec<Entry>),
    Done(Ended),
}

/// What the searches of all panes send, each with its number.
pub struct Searches {
    tell: Sender<(u64, Heard)>,
    heard: Receiver<(u64, Heard)>,
    last: u64,
    /// How many threads walk for them (`search::AT_ONCE`).
    walking: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// Whether `rg` is there, once that has been looked up.
static RG: OnceLock<bool> = OnceLock::new();

impl Default for Searches {
    fn default() -> Searches {
        std::thread::spawn(|| RG.get_or_init(|| apps::installed("rg")));
        let (tell, heard) = channel();
        Searches { tell, heard, last: 0, walking: Default::default() }
    }
}

impl Searches {
    /// Begins the search that the pane shows, unless it has begun.
    pub fn start(&mut self, ctx: &egui::Context, pane: &mut Pane) {
        let Place::Search { root, text, contents } = pane.place().clone() else { return };
        if pane.search.is_some() {
            return;
        }
        self.last += 1;
        let number = self.last;
        let teller = || {
            let (tell, ctx) = (self.tell.clone(), ctx.clone());
            move |heard| {
                // The window is gone if nobody takes it.
                let _ = tell.send((number, heard));
                ctx.request_repaint();
            }
        };
        let (found, done) = (teller(), teller());
        let search = crate::search::start(root, text, contents, pane.hidden(), &self.walking, move |new| found(Heard::Found(new)), move |say| done(Heard::Done(say)));
        pane.search = Some((number, search));
    }
}

#[cfg(test)]
impl Searches {
    /// As if a search had found these.
    pub fn send(&self, number: u64, new: Vec<Entry>) {
        self.tell.send((number, Heard::Found(new))).unwrap();
    }
}

#[cfg(test)]
pub fn contents_offered() -> bool {
    RG.get() == Some(&true)
}

/// What is typed and not looked for yet.
struct Typed {
    text: String,
    /// By egui's clock.
    since: f64,
    /// For which pane, and what that showed.
    pane: u64,
    from: Place,
}

/// The field in the toolbar. It shows what the pane with the focus searches for, or what is typed.
#[derive(Default)]
pub struct Field {
    typed: Option<Typed>,
    /// To look in the files too. Of a search that is shown its own counts.
    contents: bool,
    /// In a narrow window: it is shown, in place of the location.
    pub open: bool,
    /// The switch for the files, when it was last drawn: it stays while it has the keyboard, or Tab could not go past it.
    switch: Option<egui::Id>,
    /// It is to have the keyboard back in the next frame: in this one the click elsewhere takes it away.
    back: bool,
}

fn field_id() -> egui::Id {
    egui::Id::unique("file-explorer search")
}

/// What a search is for, and whether in the files too.
fn searched(place: &Place) -> Option<(&str, bool)> {
    match place {
        Place::Search { text, contents, .. } => Some((text, *contents)),
        _ => None,
    }
}

impl Field {
    /// Gives it the keyboard, with all that is in it selected.
    pub fn focus(&mut self, ctx: &egui::Context, pane: &Pane) {
        self.open = true;
        let text = self.text(pane);
        select_text(ctx, field_id(), 0, text.chars().count());
        ctx.memory_mut(|m| m.request_focus(field_id()));
    }

    fn text<'a>(&'a self, pane: &'a Pane) -> &'a str {
        self.typed.as_ref().map(|typed| typed.text.as_str()).or(searched(pane.place()).map(|(text, _)| text)).unwrap_or_default()
    }

    fn contents(&self, place: &Place) -> bool {
        searched(place).map_or(self.contents, |(_, contents)| contents)
    }

    /// The search for what is typed, at once.
    fn pending(&mut self) -> Option<Cmd> {
        let Typed { text, pane, from, .. } = self.typed.take()?;
        let contents = self.contents(&from);
        Some(Cmd::SearchFor { pane, from, text, contents })
    }

    /// Takes the keyboard from it, and drops what was typed since the last search. False if it had neither.
    pub fn close(&mut self, ctx: &egui::Context) -> bool {
        let had = ctx.memory(|m| m.has_focus(field_id()));
        ctx.memory_mut(|m| m.surrender_focus(field_id()));
        self.open = false;
        self.typed.take().is_some() || had
    }
}

/// What a narrow window has in place of the field.
pub fn button(ui: &mut egui::Ui) -> egui::Response {
    let glass: Vec<(f32, f32)> = (0..=16).map(|n| (n as f32 * std::f32::consts::TAU / 16.0).sin_cos()).map(|(x, y)| (4.0 * x - 1.2, 4.0 * y - 1.2)).collect();
    arrow(ui, "Search (Ctrl+F)", true, &[&glass, &[(1.8, 1.8), (5.5, 5.5)]])
}

/// Draws the field, and beside it whether to look in the files. `fill`: with all the room there is.
pub fn show(ui: &mut egui::Ui, pane: &Pane, field: &mut Field, fill: bool, cmds: &mut Vec<Cmd>) {
    if std::mem::take(&mut field.back) {
        ui.memory_mut(|m| m.request_focus(field_id()));
    }
    let mut text = field.text(pane).to_owned();
    let mut contents = field.contents(pane.place());
    let used = fill || !text.is_empty() || ui.memory(|m| m.has_focus(field_id()) || field.switch.is_some_and(|id| m.has_focus(id)));
    let switch = used && RG.get() == Some(&true);
    const CONTENTS: &str = "Contents";
    // The switch's room is the field's own until it comes: nothing beside the two moves when it does. Not in a window
    // too narrow to spare it, where the way to the folder would be cut for it.
    let spare = if !switch && RG.get() == Some(&true) && ui.available_width() >= ROOMY { super::marks::width(ui, CONTENTS) + ui.spacing().item_spacing.x } else { 0.0 };

    let line = |ui: &mut egui::Ui, text: &mut String, width: f32| {
        ui.scope(|ui| {
            frame::outline(ui);
            // As the path field.
            let line = egui::TextEdit::singleline(text).id(field_id()).hint_text("Search").margin(vec2(8.0, 5.0)).min_size(vec2(0.0, toolbar::HEIGHT)).align(egui::Align2::LEFT_CENTER);
            ui.add(line.desired_width(width))
        })
        .inner
    };
    let check = |ui: &mut egui::Ui, contents: &mut bool| switch.then(|| {
        ui.scope(|ui| {
            frame::outline(ui);
            super::marks::check(ui, contents, CONTENTS).on_hover_text("Find files with this text in them too, not only in their names")
        })
        .inner
    });
    let (typed, checked) = if fill {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let checked = check(ui, &mut contents);
            (line(ui, &mut text, f32::INFINITY), checked)
        })
        .inner
    } else {
        // The switch comes at the left: the field stays where it was clicked.
        let typed = line(ui, &mut text, WIDTH + spare);
        (typed, check(ui, &mut contents))
    };

    field.switch = checked.as_ref().map(|checked| checked.id);
    if typed.changed() {
        field.typed = Some(Typed { text: text.clone(), since: ui.input(|i| i.time), pane: pane.id(), from: pane.place().clone() });
    }
    let entered = typed.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let switched = checked.is_some_and(|checked| checked.clicked());
    let left = !switched && typed.clicked_elsewhere();
    if switched {
        field.contents = contents;
        field.back = true;
        ui.ctx().request_repaint();
        field.typed = None;
        if !text.is_empty() {
            cmds.push(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text, contents });
        }
    } else if let Some(typed) = &field.typed {
        let wait = typed.since + PAUSE - ui.input(|i| i.time);
        if typed.text.is_empty() || entered || left || wait <= 0.0 {
            cmds.extend(field.pending());
        } else {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait));
        }
    }
    if entered || left {
        field.open = false;
    }
}

impl App {
    /// What was typed is searched for where it was typed, and the field is another pane's.
    pub(super) fn leave_field(&mut self) {
        let pending = self.field.pending();
        self.field = Default::default();
        if let Some(cmd) = pending {
            self.obey(cmd);
        }
    }

    /// The pane shows another place: it is read, now if the tab is shown, and else once it is.
    fn went(&mut self, id: u64) {
        if self.tabs.pane().id() == id { self.arrived() } else { self.list(Pane::loading) }
    }

    pub(super) fn search(&mut self, id: u64, from: &Place, text: String, contents: bool) {
        let focused = self.tabs.pane().id() == id;
        let Some(pane) = self.tabs.panes_mut().find(|pane| pane.id() == id && pane.place() == from) else { return };
        if text.is_empty() {
            self.leave_search(id);
            if focused {
                // Another text may be typed next.
                let open = self.ctx.memory(|m| m.has_focus(field_id()));
                self.field = Field { contents, open, ..Default::default() };
            }
            return;
        }
        let root = pane.place().base().unwrap_or(&self.roots.home).to_owned();
        let place = Place::Search { root, text, contents };
        match pane.place() {
            shown if *shown == place => return,
            Place::Search { .. } => pane.again(place),
            _ => pane.go(place),
        }
        self.went(id);
    }

    /// The pane goes back to where its search was begun, if it shows one.
    pub(super) fn leave_search(&mut self, id: u64) -> bool {
        let Some(pane) = self.tabs.panes_mut().find(|pane| pane.id() == id) else { return false };
        let Place::Search { root, .. } = pane.place() else { return false };
        let root = Place::Folder(root.clone());
        // (Without a history, as in a tab that was opened with it, that is the folder searched.)
        if !pane.back() {
            pane.go(root);
        }
        self.went(id);
        true
    }

    /// Hands what the searches found to the panes that show them. What comes from one that was left is dropped.
    pub(super) fn searched(&mut self) {
        let mut ended = false;
        for (number, heard) in self.searches.heard.try_iter() {
            let Some(pane) = self.tabs.panes_mut().find(|pane| pane.search.as_ref().is_some_and(|(shown, _)| *shown == number)) else { continue };
            match heard {
                Heard::Found(new) => pane.found(new),
                Heard::Done(say) => {
                    pane.ended(say);
                    ended = true;
                }
            }
        }
        if ended {
            self.describe_kinds();
        }
    }

    pub(super) fn open_containing(&mut self) {
        let pane = self.tabs.pane_mut();
        let [i] = pane.selected()[..] else { return };
        let path = pane.entries()[i].path.clone();
        let Some(folder) = path.parent() else { return };
        pane.go(Place::Folder(folder.into()));
        pane.reveal(path);
        self.arrived();
    }
}
