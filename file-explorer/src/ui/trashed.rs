//! The Trash as a place: what can be done there, and the strip over it. What is in it is restored, deleted or copied
//! out, and changed in no other way, nor is what is in a trashed folder.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Layout, vec2};
use rustop_common::cur;
use crate::names::items as items_text;

use super::act::counted;
use super::sheets::{Confirm, Then};
use super::{App, toolbar};
use crate::cmd::Cmd;
use crate::ops::Op;
use crate::pane::Pane;
use crate::place::Place;
use crate::trash::{self, Item};
use crate::worker::Req;

/// What is said of everything that would change what is in a trash.
pub(super) const UNCHANGED: &str = "What is in the Trash can't be changed: restore it first";

/// Where what Empty Trash would delete waits for its question.
fn to_empty() -> egui::Id {
    egui::Id::unique("file-explorer: what Empty Trash waits with")
}

/// The row over the Trash's entries. `broken`: so many things more are in it that are not listed.
pub fn strip(ui: &mut egui::Ui, pane: &Pane, full: bool, broken: usize, cmds: &mut Vec<Cmd>) {
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (label, enabled, cmd) in [("Restore", !pane.selected().is_empty(), Cmd::Restore), ("Empty Trash", full, Cmd::EmptyTrash)] {
            if ui.add_enabled(enabled, egui::Button::new(label).min_size(vec2(0.0, toolbar::HEIGHT))).clicked() {
                cmds.push(cmd);
            }
        }
        if broken > 0 {
            let text = match broken {
                1 => "1 more item can't be restored: Empty Trash deletes it too".into(),
                n => format!("{} more items can't be restored: Empty Trash deletes them too", crate::names::count(n as u64)),
            };
            ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(cur().subtle)).truncate());
        }
    });
}

impl App {
    /// Whether a place is the Trash, a trashed folder, or a search of one.
    pub(super) fn is_trashed(&self, place: &Place) -> bool {
        *place == Place::Trash || place.base().is_some_and(|folder| trash::holds(&self.trash_home)(folder))
    }

    /// Whether a path is in a trash: a folder that nothing is put into, however it is named, or a thing that lies there.
    pub(super) fn holds(&self, path: &Path) -> bool {
        trash::holds(&self.trash_home)(path)
    }

    /// Whether the pane shows one of those, or something in a trash is selected among what is from many folders.
    pub(super) fn in_trash(&self) -> bool {
        let pane = self.tabs.pane();
        let holds = trash::holds(&self.trash_home);
        let inside = |i: usize| pane.entries()[i].path.parent().is_some_and(&holds);
        self.is_trashed(pane.place()) || pane.place().folder().is_none() && pane.selected().into_iter().any(inside)
    }

    /// Whether files are not opened where they lie: what a trash lists, and what a search found in one. In a trashed
    /// folder that is looked into they open as anywhere.
    pub(super) fn shut(&self) -> bool {
        self.in_trash() && self.tabs.pane().place().folder().is_none()
    }

    /// Says so of so many files, if they are `shut`; then the answer is true.
    pub(super) fn kept_shut(&mut self, files: usize) -> bool {
        if files == 0 || !self.shut() {
            return false;
        }
        self.say(if files == 1 { "Restore it to open it" } else { "Restore them to open them" }.into());
        true
    }

    /// What a command does in the Trash where that is not what it does elsewhere. False if it is the same.
    pub(super) fn run_in_trash(&mut self, cmd: &Cmd) -> bool {
        if !self.in_trash() {
            return false;
        }
        let listing = *self.tabs.pane().place() == Place::Trash;
        match cmd {
            // (Open itself is `open_entries`'s to refuse, to which Quick Look's Enter comes too. A drag out of the
            // listing is a restore, and out of a trashed folder a copy: `App::drag`. Copy to… copies out.)
            Cmd::OpenWith(_) | Cmd::OpenWithOther | Cmd::Email | Cmd::Print => return self.kept_shut(self.tabs.pane().selected().len()),
            // (Among what a search found in a folder that is none, it opens in that folder.)
            Cmd::OpenTerminal if self.is_trashed(self.tabs.pane().place()) => self.say("A terminal is not opened in the Trash".into()),
            Cmd::Trash | Cmd::Delete if listing => self.delete_trashed(),
            // To another place than it was in: that is what Restore is for.
            Cmd::MoveTo if listing => self.say("Use Restore to move it out of the Trash".into()),
            Cmd::NewFolder | Cmd::NewFile(_) | Cmd::NewFolderWithSelection | Cmd::Rename | Cmd::Duplicate | Cmd::MakeLink | Cmd::MoveToOther | Cmd::MoveTo | Cmd::Cut | Cmd::Paste | Cmd::Trash | Cmd::Delete | Cmd::Compress | Cmd::ExtractHere | Cmd::ExtractTo => {
                self.say(UNCHANGED.into());
            }
            Cmd::Bookmark => self.say("What is in the Trash can't be a bookmark".into()),
            _ => return false,
        }
        true
    }

    fn selected_items(&self) -> Vec<Item> {
        let pane = self.tabs.pane();
        if *pane.place() != Place::Trash {
            return Vec::new();
        }
        pane.selected().into_iter().filter_map(|i| Item::of(&pane.entries()[i])).collect()
    }

    /// What is selected goes back to where it was; what is there by now is asked about.
    pub(super) fn restore(&mut self) {
        let items = self.selected_items();
        if !items.is_empty() {
            self.start(Op::Restore(items));
        }
    }

    /// As `delete`, of what is selected in the Trash.
    fn delete_trashed(&mut self) {
        let items = self.selected_items();
        if !items.is_empty() {
            let originals: Vec<PathBuf> = items.iter().map(|item| item.original.clone()).collect();
            self.confirm(Confirm { title: format!("Delete {} for good?", counted(&originals)), detail: "This cannot be undone.", no: "Cancel", yes: "Delete", enter_is_yes: false, then: Then::Start(Op::DeleteTrashed(items)) });
        }
    }

    /// The worker has looked what Empty Trash would delete: that is what is asked about, and no more is deleted.
    pub(super) fn empty_trash(&mut self, items: Vec<Item>) {
        if items.is_empty() {
            return self.say("The Trash is empty".into());
        }
        if !self.settings.confirm_empty {
            self.start(Op::EmptyTrash(items));
        } else if self.sheet.is_some() {
            // Something else that is asked by now is not to be taken away.
            self.say("The Trash was not emptied: another question was open. Choose Empty Trash again".into());
        } else {
            // The question comes with the next frame, or once a name that is being typed is given or left.
            self.ctx.data_mut(|d| d.insert_temp(to_empty(), items));
            self.ctx.request_repaint();
        }
    }

    /// Once a frame: asks about what Empty Trash waits with, unless the keyboard is a name's.
    // shortcut: what waits is kept in the context's data, not in a field of `App`; make it a field when `ui/mod.rs` is next changed.
    pub(super) fn ask_to_empty(&mut self) {
        if self.sheet.is_some() || self.closing || self.names(None) {
            return;
        }
        let Some(items) = self.ctx.data_mut(|d| d.remove_temp::<Vec<Item>>(to_empty())) else { return };
        let title = format!("Delete {} in the Trash for good?", items_text(items.len() as u64));
        self.confirm(Confirm { title, detail: "This cannot be undone.", no: "Cancel", yes: "Empty Trash", enter_is_yes: false, then: Then::Start(Op::EmptyTrash(items)) });
    }

    /// Something came into the home trash or left it.
    pub(super) fn trash_changed(&mut self) {
        // With the listing comes how much there is.
        if self.tabs.shown().panes.iter().any(|pane| *pane.place() == Place::Trash) {
            self.list(|pane| *pane.place() == Place::Trash);
        } else {
            self.ask(Req::InTrash);
        }
    }
}
