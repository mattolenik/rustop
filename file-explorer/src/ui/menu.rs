//! The menus: what is in the context menu and in the toolbar's ⋯, and drawing either.

use eframe::egui;

use super::App;
use crate::cmd::Cmd;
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
    if app.tabs.pane().place().folder().is_none() {
        return Vec::new();
    }
    let template = |file: &std::path::PathBuf| item(&super::jobs::shown(file), Cmd::NewFile(Some(file.clone())));
    let files = std::iter::once(item("Empty file", Cmd::NewFile(None))).chain(app.templates.iter().map(template)).collect();
    vec![MenuItem::Separator, item("New folder", Cmd::NewFolder), MenuItem::Sub("New file".into(), files)]
}

/// The menu of what is selected (`on_item`), or of the folder shown.
pub fn context(app: &App, on_item: bool) -> Vec<MenuItem> {
    if !on_item {
        let mut items = vec![item("Select all", Cmd::SelectAll), MenuItem::Separator, sort_by(app), group_by(app)];
        items.extend(new_items(app));
        if app.tabs.pane().place().folder().is_some() {
            items.extend([MenuItem::Separator, item_if(app.can_paste(), "Paste", Cmd::Paste)]);
        }
        return items;
    }
    // shortcut: Open is only into one folder, as `Cmd::Open` is; files open with Task 13.
    let folder = app.chosen_folder().is_some();
    let mut items = vec![item_if(folder, "Open", Cmd::Open), item_if(folder, "Open in new tab", Cmd::OpenInNewTab)];
    if app.tabs.other().is_some() {
        items.push(item_if(folder, "Open in the other pane", Cmd::OpenInOther));
    }
    if folder {
        items.extend([MenuItem::Separator, item("Add to bookmarks", Cmd::Bookmark)]);
    }
    items.push(item("Quick Look", Cmd::QuickLook));
    if matches!(app.tabs.pane().place(), Place::Search { .. } | Place::Recent) {
        items.push(item_if(app.tabs.pane().selected().len() == 1, "Open containing folder", Cmd::OpenContaining));
    }
    // What changes the files. In the Trash none of it does: what is there is restored or deleted there.
    let pane = app.tabs.pane();
    if *pane.place() != Place::Trash {
        // shortcut: only one at a time, until the sheet for several is built (Task 11).
        items.extend([MenuItem::Separator, item_if(!pane.several_selected(), "Rename", Cmd::Rename)]);
        if pane.place().folder().is_some() {
            items.extend([item("Duplicate", Cmd::Duplicate), item("Make link", Cmd::MakeLink)]);
        }
        if app.tabs.other().is_some_and(|other| other.place().folder().is_some()) {
            items.extend([item("Copy to the other pane", Cmd::CopyToOther), item("Move to the other pane", Cmd::MoveToOther)]);
        }
        items.extend([MenuItem::Separator, item("Move to Trash", Cmd::Trash), item("Delete…", Cmd::Delete)]);
        items.extend([MenuItem::Separator, item("Cut", Cmd::Cut), item("Copy", Cmd::Copy), item_if(app.can_paste(), "Paste", Cmd::Paste), item("Copy path", Cmd::CopyPath)]);
    }
    items
}

/// The toolbar's ⋯ menu: everything that has no button.
pub fn main(app: &App) -> Vec<MenuItem> {
    vec![
        sort_by(app),
        switch(app.tabs.pane().hidden(), "Show hidden files", Cmd::ToggleHidden),
        item("Filter…", Cmd::Filter),
        MenuItem::Separator,
        item("New tab", Cmd::NewTab),
        switch(app.tabs.other().is_some(), "Split view", Cmd::Split),
        switch(app.state.sidebar, "Sidebar", Cmd::ToggleSidebar),
        switch(app.state.preview, "Preview pane", Cmd::TogglePreview),
        // The one selected, or the one shown, if that is a folder.
        item_if(app.chosen_folder().is_some() || app.tabs.pane().place().folder().is_some(), "Add to bookmarks", Cmd::Bookmark),
        MenuItem::Separator,
        item("Select all", Cmd::SelectAll),
        item("Invert selection", Cmd::Invert),
        // Greyed out until its sheet is built (Task 11).
        item_if(false, "Select matching…", Cmd::SelectMatching),
        MenuItem::Separator,
        item("Reload", Cmd::Reload),
        MenuItem::Separator,
        group_by(app),
        item("Search…", Cmd::Search),
    ]
    .into_iter()
    .chain(new_items(app))
    .chain([MenuItem::Separator, item_if(!app.undo.is_empty(), "Undo", Cmd::Undo), item_if(!app.redo.is_empty(), "Redo", Cmd::Redo)])
    .collect()
}

/// Draws a menu's items; the commands of those clicked go to `cmds`.
pub fn show(ui: &mut egui::Ui, items: &[MenuItem], cmds: &mut Vec<Cmd>) {
    for item in items {
        match item {
            MenuItem::Cmd { label, cmd, enabled, on } => {
                let clicked = match *on {
                    Some(mut on) => ui.add_enabled(*enabled, egui::Checkbox::new(&mut on, label)).clicked(),
                    None => ui.add_enabled(*enabled, egui::Button::new(label)).clicked(),
                };
                if clicked {
                    cmds.push(cmd.clone());
                    ui.close(); // chosen with Enter it stays open otherwise
                }
            }
            MenuItem::Separator => drop(ui.separator()),
            MenuItem::Sub(label, items) => drop(ui.menu_button(label, |ui| show(ui, items, cmds))),
        }
    }
}
