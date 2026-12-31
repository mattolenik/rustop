//! The menus: what is in the context menu and in the toolbar's ⋯, and drawing either.

use eframe::egui;

use super::App;
use crate::cmd::Cmd;
use crate::order::SortKey;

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
    MenuItem::Sub("Sort by".into(), vec![by("Name", SortKey::Name), by("Size", SortKey::Size), by("Modified", SortKey::Modified), by("Kind", SortKey::Kind)])
}

/// The menu of what is selected (`on_item`), or of the folder shown.
pub fn context(app: &App, on_item: bool) -> Vec<MenuItem> {
    if !on_item {
        return vec![item("Select all", Cmd::SelectAll), MenuItem::Separator, sort_by(app)];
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
        item("Add to bookmarks", Cmd::Bookmark),
        MenuItem::Separator,
        item("Select all", Cmd::SelectAll),
        item("Invert selection", Cmd::Invert),
        // Greyed out until its sheet is built (Task 11).
        item_if(false, "Select matching…", Cmd::SelectMatching),
        MenuItem::Separator,
        item("Reload", Cmd::Reload),
    ]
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
