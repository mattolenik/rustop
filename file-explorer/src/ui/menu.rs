//! The menus: what is in the context menu and in the toolbar's ⋯, and drawing either.

use eframe::egui::{self, Atom, Color32, IdSalt, Stroke, pos2, vec2};
use rustop_common::cur;

use std::collections::HashSet;
use std::path::PathBuf;

use super::marks::{self, Mark};
use super::{App, items};
use crate::cmd::{self, Cmd};
use crate::order::{GroupBy, SortKey};
use crate::place::Place;

pub enum MenuItem {
    Cmd {
        label: String,
        cmd: Cmd,
        /// Whether it applies now: greyed out if not.
        enabled: bool,
        /// Of a switch, or of one of a choice: whether it is on.
        on: Option<bool>,
        /// It is one of a choice, of which one is always on.
        one: bool,
    },
    /// An application, with its icon if it has one.
    App { name: String, icon: Option<egui::TextureId>, cmd: Cmd },
    Separator,
    Sub(String, Vec<MenuItem>),
}

/// What the context menu was opened for: the pane, the place it showed, and what was selected there.
pub struct For {
    pane: u64,
    place: Place,
    paths: HashSet<PathBuf>,
    /// `Pane::selection_rev` when the selection was last looked at.
    rev: u64,
}

impl App {
    /// The one rule of the context menu: it acts on what it was opened for, or closes. Called once a frame before
    /// the menu is drawn, which is before anything chosen in it is done. Opening it is a choice of the user's, so a job
    /// that ends under it selects nothing there; and whatever else makes the pane show or select something else (a
    /// listing without the item, a job that began later, a request from outside) closes it, with nothing done.
    pub(super) fn keep_menu(&mut self) {
        if items::menu_is_new(&self.ctx) {
            let pane = self.tabs.pane_mut();
            pane.chosen();
            self.menu_for = Some(For { pane: pane.id(), place: pane.place().clone(), paths: pane.selected_paths().into_iter().collect(), rev: pane.selection_rev() });
            return;
        }
        if !items::menu_is_open(&self.ctx) {
            return self.menu_for = None;
        }
        let pane = self.tabs.pane();
        let rev = pane.selection_rev();
        let still = |menu: &For| menu.pane == pane.id() && menu.place == *pane.place() && (menu.rev == rev || pane.selects(&menu.paths));
        match self.menu_for.as_mut().filter(|menu| still(menu)) {
            Some(menu) => menu.rev = rev,
            None => {
                self.menu_for = None;
                items::close_menu(&self.ctx);
            }
        }
    }
}

pub fn item(label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled: true, on: None, one: false }
}

pub fn item_if(enabled: bool, label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled, on: None, one: false }
}

pub fn switch(on: bool, label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled: true, on: Some(on), one: false }
}

/// One of a choice.
fn one_of(on: bool, label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled: true, on: Some(on), one: true }
}

fn sort_by(app: &App) -> MenuItem {
    let sort = app.tabs.pane().sort();
    // The key that it goes by says which way: chosen again, it goes the other way.
    let by = |label: &str, k: SortKey| match sort.key == k {
        true => one_of(true, &format!("{label} {}", if sort.descending { '↓' } else { '↑' }), Cmd::SortBy(k)),
        false => one_of(false, label, Cmd::SortBy(k)),
    };
    // The key that only such a place has, by the name of its column.
    let own = match app.tabs.pane().place() {
        Place::Recent => Some(by("Used", SortKey::Deleted)),
        Place::Trash => Some(by("Deleted", SortKey::Deleted)),
        _ => None,
    };
    let all = [by("Name", SortKey::Name), by("Size", SortKey::Size), by("Modified", SortKey::Modified), by("Kind", SortKey::Kind)];
    MenuItem::Sub("Sort by".into(), all.into_iter().chain(own).collect())
}

fn group_by(app: &App) -> MenuItem {
    let group = app.tabs.pane().group();
    let by = |label: &str, g: GroupBy| one_of(group == g, label, Cmd::GroupBy(g));
    MenuItem::Sub("Group by".into(), vec![by("None", GroupBy::None), by("Kind", GroupBy::Kind), by("Modified", GroupBy::Modified), by("Size", GroupBy::Size)])
}

/// New folder and New file ▸, where things can be made: in a folder, not in the Trash, in Recent or among what a search found.
fn new_items(app: &App) -> Vec<MenuItem> {
    if app.tabs.pane().place().folder().is_none() || app.in_trash() {
        return Vec::new();
    }
    // Without templates there is only the empty one to make: no menu of one entry.
    if app.templates.is_empty() {
        return vec![item("New folder", Cmd::NewFolder), item("New file", Cmd::NewFile(None))];
    }
    let template = |file: &std::path::PathBuf| item(&super::jobs::shown(file), Cmd::NewFile(Some(file.clone())));
    let files = std::iter::once(item("Empty file", Cmd::NewFile(None))).chain(app.templates.iter().map(template)).collect();
    vec![item("New folder", Cmd::NewFolder), MenuItem::Sub("New file".into(), files)]
}

/// The applications for what is selected, once they are known, and the desktop's dialog for any other.
fn open_with(app: &App) -> MenuItem {
    let apps = match &app.opening.offered {
        None => vec![item_if(false, "Looking for applications…", Cmd::OpenWithOther)],
        Some(apps) => apps.iter().map(|app| MenuItem::App { name: app.name.clone(), icon: app.icon.as_ref().map(|icon| icon.id()), cmd: Cmd::OpenWith(app.id.clone()) }).collect(),
    };
    MenuItem::Sub("Open with".into(), parts(vec![apps, vec![item("Other…", Cmd::OpenWithOther)]]))
}

/// The parts of a menu that have anything in them, with a line between them.
fn parts(parts: Vec<Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for part in parts.into_iter().filter(|part| !part.is_empty()) {
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.extend(part);
    }
    items
}

/// The menu of what is selected (`on_item`), or of the folder shown. An entry is there only where it applies to
/// that; greyed out is one that only has nothing to do now (Paste).
///
/// Of the selection, in this order: what opens it or shows it or unpacks it, and keeps it as a bookmark; the clipboard; where it is copied, moved or sent to;
/// what changes it or makes something of it; what removes it; what is known of it. Of the folder: what is made in it;
/// Paste; what is selected; how it is shown; the terminal; what is known of it.
pub fn context(app: &App, on_item: bool) -> Vec<MenuItem> {
    let pane = app.tabs.pane();
    // A trashed folder is only looked at.
    let trashed = app.in_trash();
    let listing = *pane.place() == Place::Trash;
    let here = pane.place().folder().is_some() && !trashed;
    if !on_item {
        let paste = if here { vec![item_if(app.can_paste(), "Paste", Cmd::Paste)] } else { Vec::new() };
        let empty = if listing { vec![item_if(app.trash_count > 0, "Empty Trash…", Cmd::EmptyTrash)] } else { Vec::new() };
        let terminal = if here { vec![item("Open terminal here", Cmd::OpenTerminal)] } else { Vec::new() };
        let properties = if pane.place().folder().is_some() { vec![item("Properties", Cmd::Properties)] } else { Vec::new() };
        return parts(vec![new_items(app), paste, empty, vec![item("Select all", Cmd::SelectAll), item("Select matching…", Cmd::SelectMatching)], vec![sort_by(app), group_by(app)], terminal, properties]);
    }
    let then = |applies: bool, label: &str, cmd: Cmd| applies.then(|| item(label, cmd));
    let folder = app.tabs.pane().chosen_folder().is_some();
    // Not what the Trash lists: that is restored first.
    let opens = !app.shut();
    let other = app.tabs.other();
    let found = matches!(pane.place(), Place::Search { .. } | Place::Recent);
    let mut open: Vec<MenuItem> = then(!pane.selected().is_empty(), "Open", Cmd::Open).into_iter().collect();
    open.extend(opens.then(|| open_with(app)));
    // What an archive is mostly opened for.
    if !trashed && app.packs.unwrap_or_else(|| app.packs()).archives {
        open.extend([item("Extract here", Cmd::ExtractHere), item("Extract to…", Cmd::ExtractTo)]);
    }
    open.extend(then(folder, "Open in new tab", Cmd::OpenInNewTab));
    open.extend(then(folder, "Open in new window", Cmd::OpenInNewWindow));
    open.extend(then(folder && other.is_some(), "Open in the other pane", Cmd::OpenInOther));
    open.extend(then(folder && !trashed, "Add to bookmarks", Cmd::Bookmark));
    open.extend(then(found && pane.selected().len() == 1, "Open containing folder", Cmd::OpenContaining));
    open.push(item("Quick Look", Cmd::QuickLook));

    // In the Trash nothing changes the files: what is there is restored, deleted or copied out.
    let clip = match trashed {
        true => vec![item("Copy", Cmd::Copy), item("Copy path", Cmd::CopyPath)],
        false => {
            // Paste is of a folder: the one selected here, and the one shown in its own menu.
            let paste = then(folder, "Paste into folder", Cmd::Paste).map(|_| item_if(app.can_paste(), "Paste into folder", Cmd::Paste));
            [item("Cut", Cmd::Cut), item("Copy", Cmd::Copy)].into_iter().chain(paste).chain([item("Copy path", Cmd::CopyPath)]).collect()
        }
    };
    // Not into a trashed folder.
    let across = other.is_some_and(|other| other.place().folder().is_some() && !app.is_trashed(other.place()));
    let mut send = vec![item("Copy to…", Cmd::CopyTo)];
    send.extend(then(!trashed, "Move to…", Cmd::MoveTo));
    send.extend(then(across, "Copy to the other pane", Cmd::CopyToOther));
    send.extend(then(across && !trashed, "Move to the other pane", Cmd::MoveToOther));
    send.extend(then(opens && app.only_files(), "E-mail…", Cmd::Email));
    send.extend(then(opens && app.chosen_pdf().is_some(), "Print…", Cmd::Print));

    let (mut change, mut remove) = (Vec::new(), Vec::new());
    if !trashed {
        // (As the command counts them: those that are shown.)
        change.push(item(if pane.selected().len() > 1 { "Rename…" } else { "Rename" }, Cmd::Rename));
        // A copy or a link beside it is made in the folder shown: among what a search found there is none.
        if here {
            change.extend([item("Duplicate", Cmd::Duplicate), item("Make link", Cmd::MakeLink)]);
        }
        // (An archive is made in the one folder that all of them are in.)
        let packs = app.packs.unwrap_or_else(|| app.packs());
        change.extend(then(packs.one_folder, "Compress…", Cmd::Compress));
        change.extend(then(here, "New folder with selection", Cmd::NewFolderWithSelection));
        remove = vec![item("Move to Trash", Cmd::Trash), item("Delete…", Cmd::Delete)];
    } else if listing {
        remove = vec![item("Restore", Cmd::Restore), item("Delete…", Cmd::Delete)];
    }
    parts(vec![open, clip, send, change, remove, vec![item("Properties", Cmd::Properties)]])
}

/// The toolbar's ⋯ menu: everything that has no button. (The search has its field.)
pub fn main(app: &App) -> Vec<MenuItem> {
    let pane = app.tabs.pane();
    let select = vec![item("All", Cmd::SelectAll), item("Invert", Cmd::Invert), item("Matching…", Cmd::SelectMatching)];
    let show = vec![switch(app.state.sidebar, "Sidebar", Cmd::ToggleSidebar), switch(app.state.preview, "Preview pane", Cmd::TogglePreview), switch(app.tabs.other().is_some(), "Split view", Cmd::Split)];
    // What the folder's own menu has of the folder, which has little room to be opened on in a full list: it acts,
    // as every entry here, on the pane as it is when it is chosen.
    let here = pane.place().folder().is_some() && !app.in_trash();
    let mut new = new_items(app);
    new.extend(here.then(|| item_if(app.can_paste(), "Paste", Cmd::Paste)));
    let known = pane.place().folder().is_some() || !pane.selected().is_empty();
    parts(vec![
        vec![item("New tab", Cmd::NewTab), item("New window", Cmd::NewWindow)],
        new,
        vec![item_if(!app.undo.is_empty(), "Undo", Cmd::Undo), item_if(!app.redo.is_empty(), "Redo", Cmd::Redo)],
        vec![MenuItem::Sub("Select".into(), select)],
        vec![sort_by(app), group_by(app), switch(pane.hidden(), "Show hidden files", Cmd::ToggleHidden), item("Filter…", Cmd::Filter), item("Reload", Cmd::Reload)],
        vec![MenuItem::Sub("Show".into(), show)],
        // The one selected, or the one shown, if that is a folder.
        vec![item_if((app.tabs.pane().chosen_folder().is_some() || pane.place().folder().is_some()) && !app.in_trash(), "Add to bookmarks", Cmd::Bookmark), item_if(here, "Open terminal here", Cmd::OpenTerminal), item_if(known, "Properties", Cmd::Properties)],
        vec![item("Settings…", Cmd::Settings)],
    ])
}

/// A menu that the window is too low for is scrolled, not cut off.
pub fn scrolled(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    // As high as the window lets it, also where there is less under the pointer: it is moved up then.
    let most = ui.ctx().content_rect().height() - ui.spacing().menu_margin.sum().y - 4.0;
    scrolled_in(ui, most, content);
}

/// The same for a menu that hangs from its button: within the `room` under that.
pub fn scrolled_in(ui: &mut egui::Ui, room: f32, content: impl FnOnce(&mut egui::Ui)) {
    // (Without a handle, which would lie over the keys at its right edge: `more` says that it goes on.)
    let hidden = egui::scroll_area::ScrollBarVisibility::AlwaysHidden;
    let out = egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).scroll_bar_visibility(hidden).show(ui, content);
    more(ui, &out);
}

/// How high the band is that says of a card's scrolled part that it goes on, and how far what is under it fades.
pub const BAND: f32 = 14.0;
const FADE: f32 = 10.0;

/// Says that there is more of what was scrolled up and down in a card (a menu, a sheet), over it or under it: a band of
/// the card's fill at that edge with an arrow on it, and what comes out from under the band fades. The arrow lies on
/// nothing that is to be read. (What Tab or an arrow reaches is scrolled clear of the bands: `into_view`.)
pub fn more<R>(ui: &egui::Ui, scrolled: &egui::scroll_area::ScrollAreaOutput<R>) {
    let (t, rect) = (cur(), scrolled.inner_rect);
    for (edge, to) in cut_edges(scrolled) {
        let inner = edge + to * BAND;
        ui.painter().rect_filled(egui::Rect::from_x_y_ranges(rect.x_range(), edge.min(inner)..=edge.max(inner)), 0.0, t.bg);
        fade(ui.painter(), [pos2(rect.left(), inner), pos2(rect.right(), inner)], vec2(0.0, to * FADE));
        arrow(ui, pos2(rect.center().x, edge + to * BAND / 2.0), to);
    }
}

/// The same for a few lines that are no card of their own: the edge fades, with the arrow in it.
pub fn more_lines<R>(ui: &egui::Ui, scrolled: &egui::scroll_area::ScrollAreaOutput<R>) {
    let rect = scrolled.inner_rect;
    for (edge, to) in cut_edges(scrolled) {
        fade(ui.painter(), [pos2(rect.left(), edge), pos2(rect.right(), edge)], vec2(0.0, to * 16.0));
        arrow(ui, pos2(rect.center().x, edge + to * 6.0), to);
    }
}

/// The edges at which something scrolled is cut off: where each is, and which way is into it (1 down from the top).
fn cut_edges<R>(scrolled: &egui::scroll_area::ScrollAreaOutput<R>) -> impl Iterator<Item = (f32, f32)> {
    let rect = scrolled.inner_rect;
    let above = scrolled.state.clamped_offset().y;
    let below = scrolled.content_size.y - rect.height() - above;
    [(above > 1.0, rect.top(), 1.0), (below > 1.0, rect.bottom(), -1.0)].into_iter().filter(|(cut, ..)| *cut).map(|(_, edge, to)| (edge, to))
}

/// An arrow that points out of what is cut off at an edge.
fn arrow(ui: &egui::Ui, at: egui::Pos2, to: f32) {
    ui.painter().line(vec![at + vec2(-4.0, to * 2.0), at + vec2(0.0, -to * 2.0), at + vec2(4.0, to * 2.0)], Stroke::new(1.5, cur().subtle));
}

/// What is scrolled up and down in `ui` from now on ends short of its handle by so much, while there is one: the
/// handle lies beside what is scrolled, not over its right end.
pub const GUTTER: f32 = 8.0;

pub fn beside_handle(ui: &mut egui::Ui) {
    ui.spacing_mut().scroll.floating_allocated_width = GUTTER;
}

/// Scrolls what has just got the keyboard into view in a card whose cut edges have `more`'s bands: clear of them.
pub fn into_view(ui: &egui::Ui, response: &egui::Response) {
    if response.gained_focus() {
        // (Not animated: the next arrow would find it on its way.)
        ui.scroll_to_rect_animation(response.rect.expand2(vec2(0.0, BAND + 2.0)), None, egui::style::ScrollAnimation::none());
    }
}

/// What is cut off at an edge fades into the background there: from the two ends of the edge, so far `across` it.
pub fn fade(painter: &egui::Painter, edge: [egui::Pos2; 2], across: egui::Vec2) {
    let mut fade = egui::Mesh::default();
    for (by, ink) in [(egui::Vec2::ZERO, cur().bg), (across, Color32::TRANSPARENT)] {
        edge.iter().for_each(|at| fade.colored_vertex(*at + by, ink));
    }
    fade.add_triangle(0, 1, 2);
    fade.add_triangle(1, 2, 3);
    painter.add(fade);
}

/// Draws a menu's items; the commands of those clicked go to `cmds`. An entry says the key that sends its command,
/// and where any has a mark all begin after its place.
pub fn show(ui: &mut egui::Ui, items: &[MenuItem], cmds: &mut Vec<Cmd>) {
    draw(ui, items, cmds, true);
}

/// The same for a menu of switches that are flipped one after the other: it stays open. (Its popup is to close only by
/// a click outside it: `PopupCloseBehavior::CloseOnClickOutside`.)
pub fn show_kept(ui: &mut egui::Ui, items: &[MenuItem], cmds: &mut Vec<Cmd>) {
    draw(ui, items, cmds, false);
}

fn draw(ui: &mut egui::Ui, items: &[MenuItem], cmds: &mut Vec<Cmd>, close: bool) {
    let t = cur();
    let marked = items.iter().any(|item| matches!(item, MenuItem::Cmd { on: Some(_), .. }));
    let place = IdSalt::new("mark");
    let begun = |label: &str| {
        let mut atoms = egui::Atoms::new(label.to_owned());
        if marked {
            atoms.push_left(Atom::custom(place, vec2(marks::SIDE, marks::SIDE)));
        }
        atoms
    };
    for item in items {
        let (response, cmd) = match item {
            MenuItem::Cmd { label, cmd, enabled, on, one } => {
                let mut button = egui::Button::new(begun(label));
                if let Some(key) = cmd::key_text(cmd) {
                    // (With room before it, where the name is the longest of the menu.)
                    let room = Atom::custom(IdSalt::new("before the key"), vec2(10.0, 1.0));
                    button = button.shortcut_text((room, egui::RichText::new(key).color(t.on(t.raised, t.dim))));
                }
                let drawn = ui.add_enabled_ui(*enabled, |ui| button.atom_ui(ui)).inner;
                if let (Some(on), Some(rect)) = (on, drawn.rect(place)) {
                    let fill = if drawn.response.hovered() || drawn.response.has_focus() { t.raised } else { t.bg };
                    marks::paint(ui.painter(), rect, Mark::from(*on), *one, fill);
                }
                let role = if *one { egui::Role::RadioButton } else { egui::Role::CheckBox };
                drawn.response.widget_info(|| on.map_or_else(|| egui::WidgetInfo::labeled(egui::Role::Button, *enabled, label), |on| egui::WidgetInfo::selected(role, *enabled, on, label)));
                (drawn.response, Some(cmd))
            }
            MenuItem::App { name, icon, cmd } => {
                let button = match icon {
                    Some(icon) => egui::Button::image_and_text(egui::load::SizedTexture::new(*icon, egui::Vec2::splat(super::open::ICON)), name),
                    None => egui::Button::new(name),
                };
                (ui.add(button), Some(cmd))
            }
            MenuItem::Separator => {
                ui.separator();
                continue;
            }
            MenuItem::Sub(label, items) => (ui.menu_button(begun(label), |ui| scrolled(ui, |ui| draw(ui, items, cmds, close))).response, None),
        };
        // Reached with an arrow, in a menu that is scrolled.
        into_view(ui, &response);
        if let Some(cmd) = cmd.filter(|_| response.clicked()) {
            cmds.push(cmd.clone());
            if close {
                ui.close(); // chosen with Enter it stays open otherwise
            }
        }
    }
}
