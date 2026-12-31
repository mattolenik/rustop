//! The menus: what is in the context menu and in the toolbar's ⋯, and drawing either.

use eframe::egui;

use super::App;
use crate::cmd::Cmd;
use crate::entry::Kind;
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
    },
    /// An application, with its icon if it has one.
    App { name: String, icon: Option<egui::TextureId>, cmd: Cmd },
    Separator,
    Sub(String, Vec<MenuItem>),
}

pub fn item(label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled: true, on: None }
}

fn item_if(enabled: bool, label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled, on: None }
}

pub fn switch(on: bool, label: &str, cmd: Cmd) -> MenuItem {
    MenuItem::Cmd { label: label.into(), cmd, enabled: true, on: Some(on) }
}

fn sort_by(app: &App) -> MenuItem {
    let key = app.tabs.pane().sort().key;
    let by = |label: &str, k: SortKey| switch(key == k, label, Cmd::SortBy(k));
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
    let by = |label: &str, g: GroupBy| switch(group == g, label, Cmd::GroupBy(g));
    MenuItem::Sub("Group by".into(), vec![by("None", GroupBy::None), by("Kind", GroupBy::Kind), by("Modified", GroupBy::Modified), by("Size", GroupBy::Size)])
}

/// New folder and New file ▸, where things can be made: in a folder, not in the Trash, in Recent or among what a search found.
fn new_items(app: &App) -> Vec<MenuItem> {
    if app.tabs.pane().place().folder().is_none() || app.in_trash() {
        return Vec::new();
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
/// Of the selection, in this order: what opens it or shows it; the clipboard; where it is copied, moved or sent to;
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
        let empty = if listing { vec![item_if(app.trash_count > 0, "Empty Trash", Cmd::EmptyTrash)] } else { Vec::new() };
        let terminal = if here { vec![item("Open terminal here", Cmd::OpenTerminal)] } else { Vec::new() };
        let properties = if pane.place().folder().is_some() { vec![item("Properties", Cmd::Properties)] } else { Vec::new() };
        return parts(vec![new_items(app), paste, empty, vec![item("Select all", Cmd::SelectAll), item("Select matching…", Cmd::SelectMatching)], vec![sort_by(app), group_by(app)], terminal, properties]);
    }
    let then = |applies: bool, label: &str, cmd: Cmd| applies.then(|| item(label, cmd));
    let folder = app.tabs.pane().chosen_folder().is_some();
    // Of several, the files are opened.
    let files = pane.selected().iter().any(|&i| pane.entries()[i].kind != Kind::Folder);
    // Not what the Trash lists: that is restored first.
    let opens = !app.shut();
    let other = app.tabs.other();
    let found = matches!(pane.place(), Place::Search { .. } | Place::Recent);
    let mut open: Vec<MenuItem> = then(folder || files, "Open", Cmd::Open).into_iter().collect();
    open.extend(opens.then(|| open_with(app)));
    open.extend(then(folder, "Open in new tab", Cmd::OpenInNewTab));
    open.extend(then(folder, "Open in new window", Cmd::OpenInNewWindow));
    open.extend(then(folder && other.is_some(), "Open in the other pane", Cmd::OpenInOther));
    open.extend(then(found && pane.selected().len() == 1, "Open containing folder", Cmd::OpenContaining));
    open.push(item("Quick Look", Cmd::QuickLook));

    // In the Trash nothing changes the files: what is there is restored, deleted or copied out.
    let clip = match trashed {
        true => vec![item("Copy", Cmd::Copy), item("Copy path", Cmd::CopyPath)],
        false => vec![item("Cut", Cmd::Cut), item("Copy", Cmd::Copy), item_if(app.can_paste(), "Paste", Cmd::Paste), item("Copy path", Cmd::CopyPath)],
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
        change.push(item(if pane.several_selected() { "Rename…" } else { "Rename" }, Cmd::Rename));
        // A copy or a link beside it is made in the folder shown: among what a search found there is none.
        if here {
            change.extend([item("New folder with selection", Cmd::NewFolderWithSelection), item("Duplicate", Cmd::Duplicate), item("Make link", Cmd::MakeLink)]);
        }
        // (An archive is made in the one folder that all of them are in.)
        let packs = app.packs.unwrap_or_else(|| app.packs());
        change.extend(then(packs.one_folder, "Compress…", Cmd::Compress));
        if packs.archives {
            change.extend([item("Extract here", Cmd::ExtractHere), item("Extract to…", Cmd::ExtractTo)]);
        }
        remove = vec![item("Move to Trash", Cmd::Trash), item("Delete…", Cmd::Delete)];
    } else if listing {
        remove = vec![item("Restore", Cmd::Restore), item("Delete…", Cmd::Delete)];
    }
    let mut known: Vec<MenuItem> = then(folder && !trashed, "Add to bookmarks", Cmd::Bookmark).into_iter().collect();
    known.push(item("Properties", Cmd::Properties));
    parts(vec![open, clip, send, change, remove, known])
}

/// The toolbar's ⋯ menu: everything that has no button.
pub fn main(app: &App) -> Vec<MenuItem> {
    let pane = app.tabs.pane();
    parts(vec![
        vec![item("New tab", Cmd::NewTab), item("New window", Cmd::NewWindow), switch(app.tabs.other().is_some(), "Split view", Cmd::Split), item("Reload", Cmd::Reload), item("Search…", Cmd::Search)],
        new_items(app),
        vec![item_if(!app.undo.is_empty(), "Undo", Cmd::Undo), item_if(!app.redo.is_empty(), "Redo", Cmd::Redo)],
        vec![item("Select all", Cmd::SelectAll), item("Invert selection", Cmd::Invert), item("Select matching…", Cmd::SelectMatching)],
        vec![sort_by(app), group_by(app), switch(pane.hidden(), "Show hidden files", Cmd::ToggleHidden), item("Filter…", Cmd::Filter)],
        vec![switch(app.state.sidebar, "Sidebar", Cmd::ToggleSidebar), switch(app.state.preview, "Preview pane", Cmd::TogglePreview)],
        // The one selected, or the one shown, if that is a folder.
        vec![item_if((app.tabs.pane().chosen_folder().is_some() || pane.place().folder().is_some()) && !app.in_trash(), "Add to bookmarks", Cmd::Bookmark)],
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
    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, content);
}

/// Draws a menu's items; the commands of those clicked go to `cmds`.
pub fn show(ui: &mut egui::Ui, items: &[MenuItem], cmds: &mut Vec<Cmd>) {
    for item in items {
        let (response, cmd) = match item {
            MenuItem::Cmd { label, cmd, enabled, on } => {
                let response = match *on {
                    Some(mut on) => ui.add_enabled(*enabled, egui::Checkbox::new(&mut on, label)),
                    None => ui.add_enabled(*enabled, egui::Button::new(label)),
                };
                (response, Some(cmd))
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
            MenuItem::Sub(label, items) => (ui.menu_button(label, |ui| scrolled(ui, |ui| show(ui, items, cmds))).response, None),
        };
        // Reached with an arrow, in a menu that is scrolled.
        if response.gained_focus() {
            response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none()); // animated, the next arrow would find it on its way
        }
        if let Some(cmd) = cmd.filter(|_| response.clicked()) {
            cmds.push(cmd.clone());
            ui.close(); // chosen with Enter it stays open otherwise
        }
    }
}
