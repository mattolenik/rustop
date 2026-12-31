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

/// The parts of a menu that have anything in them, with a line between them. In every menu they are in one order:
/// what opens and leads somewhere, what makes and changes things, what is selected, how it is shown, the rest.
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

/// The menu of what is selected (`on_item`), or of the folder shown.
pub fn context(app: &App, on_item: bool) -> Vec<MenuItem> {
    let pane = app.tabs.pane();
    // A trashed folder is only looked at.
    let trashed = app.in_trash();
    let here = pane.place().folder().is_some() && !trashed;
    if !on_item {
        let paste = if here { vec![item_if(app.can_paste(), "Paste", Cmd::Paste)] } else { Vec::new() };
        let empty = if *pane.place() == Place::Trash { vec![item_if(app.trash_count > 0, "Empty Trash", Cmd::EmptyTrash)] } else { Vec::new() };
        let terminal = if here { vec![item("Open terminal here", Cmd::OpenTerminal)] } else { Vec::new() };
        let properties = if pane.place().folder().is_some() { vec![item("Properties", Cmd::Properties)] } else { Vec::new() };
        return parts(vec![new_items(app), paste, empty, vec![item("Select all", Cmd::SelectAll), item("Select matching…", Cmd::SelectMatching)], vec![sort_by(app), group_by(app)], terminal, properties]);
    }
    let folder = app.chosen_folder().is_some();
    // Of several, the files.
    let files = pane.selected().iter().any(|&i| pane.entries()[i].kind != Kind::Folder);
    let mut open = vec![item_if(folder || files, "Open", Cmd::Open)];
    if !app.shut() {
        open.push(open_with(app));
    }
    open.push(item_if(folder, "Open in new tab", Cmd::OpenInNewTab));
    // shortcut: no "Open in new window" yet: `Cmd::OpenInNewWindow` goes here once it asks for `Req::NewWindow` of the folder.
    if app.tabs.other().is_some() {
        open.push(item_if(folder, "Open in the other pane", Cmd::OpenInOther));
    }
    if matches!(pane.place(), Place::Search { .. } | Place::Recent) {
        open.push(item_if(pane.selected().len() == 1, "Open containing folder", Cmd::OpenContaining));
    }
    open.push(item("Quick Look", Cmd::QuickLook));
    // What changes the files. In the Trash none of it does: what is there is restored, deleted or copied out.
    let other = app.tabs.other().is_some_and(|other| other.place().folder().is_some() && !app.is_trashed(other.place()));
    let clip;
    let (mut change, mut remove, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    if trashed {
        clip = vec![item("Copy", Cmd::Copy), item("Copy path", Cmd::CopyPath)];
        if *pane.place() == Place::Trash {
            change.push(item("Restore", Cmd::Restore));
            remove.push(item("Delete…", Cmd::Delete));
        }
        change.push(item("Copy to…", Cmd::CopyTo));
        change.extend(other.then(|| item("Copy to the other pane", Cmd::CopyToOther)));
    } else {
        clip = vec![item("Cut", Cmd::Cut), item("Copy", Cmd::Copy), item_if(app.can_paste(), "Paste", Cmd::Paste), item("Copy path", Cmd::CopyPath)];
        change.push(item(if pane.several_selected() { "Rename…" } else { "Rename" }, Cmd::Rename));
        // A copy or a link beside it is made in the folder shown: among what a search found there is none.
        if here {
            change.extend([item("New folder with selection", Cmd::NewFolderWithSelection), item("Duplicate", Cmd::Duplicate), item("Make link", Cmd::MakeLink)]);
        }
        let packs = app.packs.unwrap_or_else(|| app.packs());
        change.push(item_if(packs.one_folder, "Compress…", Cmd::Compress));
        // shortcut: no "Extract to…", which needs the portal's folder chooser in the window (Task 13); it goes after this one once that is merged.
        change.extend(packs.archives.then(|| item("Extract here", Cmd::ExtractHere)));
        change.extend([item("Copy to…", Cmd::CopyTo), item("Move to…", Cmd::MoveTo)]);
        if other {
            change.extend([item("Copy to the other pane", Cmd::CopyToOther), item("Move to the other pane", Cmd::MoveToOther)]);
        }
        remove = vec![item("Move to Trash", Cmd::Trash), item("Delete…", Cmd::Delete)];
        rest.extend(app.only_files().then(|| item("E-mail…", Cmd::Email)));
        rest.extend(app.chosen_pdf().map(|_| item("Print…", Cmd::Print)));
    }
    rest.extend((folder && !trashed).then(|| item("Add to bookmarks", Cmd::Bookmark)));
    parts(vec![open, clip, change, remove, rest, vec![item("Properties", Cmd::Properties)]])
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
        vec![item_if((app.chosen_folder().is_some() || pane.place().folder().is_some()) && !app.in_trash(), "Add to bookmarks", Cmd::Bookmark)],
        vec![item("Settings…", Cmd::Settings)],
    ])
}

/// A menu that the window is too low for is scrolled, not cut off.
pub fn scrolled(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let most = ui.ctx().content_rect().height() - ui.spacing().menu_margin.sum().y - 4.0;
    // As high as the window lets it, also where there is less under the pointer: it is moved up then.
    egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).show(ui, content);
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
            response.scroll_to_me(None);
        }
        if let Some(cmd) = cmd.filter(|_| response.clicked()) {
            cmds.push(cmd.clone());
            ui.close(); // chosen with Enter it stays open otherwise
        }
    }
}
