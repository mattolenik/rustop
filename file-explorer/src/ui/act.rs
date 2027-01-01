//! The commands that change files: each starts a job, some having asked first.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::names::items as items_text;

use super::App;
use super::sheets::{Confirm, Then};
use crate::names;
use crate::ops::Op;
use crate::pane::Scroll;

/// "“a.txt”", or "3 items", as a job's title says it.
pub(super) fn counted(paths: &[PathBuf]) -> String {
    crate::ops::counted(paths.iter())
}

impl App {
    /// Makes a folder or a file at once in the folder shown, under the first of `name(1)`, `name(2)`, … that
    /// nothing there has, and has it put into rename. The answer is the job's id, if there is one.
    pub(super) fn make(&mut self, name: impl Fn(u32) -> OsString, op: impl FnOnce(PathBuf) -> Op) -> Option<u64> {
        let pane = self.tabs.pane();
        // Not in the Trash, in Recent or among what a search found.
        let Some(folder) = pane.place().folder().map(Path::to_owned) else {
            self.nothing_to_name("Nothing is made here");
            return None;
        };
        if self.name_waits(None) {
            return None;
        }
        let pane = self.tabs.pane();
        // By the listing, not the disk: this is the UI's thread. If the name is taken after all, the job says so.
        let path = (1..).map(|n| folder.join(name(n))).find(|path| !pane.lists(path))?;
        self.elsewhere(); // its name is typed next, whatever has the keyboard now
        let id = self.start(op(path));
        if let Some(row) = self.jobs.iter_mut().find(|row| row.job.id == id) {
            row.rename = true;
            self.new_asked(id); // the keys are for its name
        }
        Some(id)
    }

    /// Makes a folder and moves what is selected into it, as a second job, after which its name is typed.
    pub(super) fn new_folder_with(&mut self) {
        let paths = self.tabs.pane().selected_paths();
        if paths.is_empty() {
            return self.nothing_to_name("Nothing is selected");
        }
        let id = self.make(|n| names::fresh("New folder", n), Op::NewFolder);
        if let Some(row) = self.jobs.iter_mut().find(|row| Some(row.job.id) == id) {
            row.fill = paths;
        }
    }

    pub(super) fn select_matching(&mut self, pattern: &str) {
        let pane = self.tabs.pane_mut();
        let found = pane.select_matching(pattern);
        pane.scroll = if found > 0 { Scroll::Focus } else { pane.scroll };
        self.say(match found {
            0 => format!("No name matches “{pattern}”"),
            n => format!("{} selected", items_text(n as u64)),
        });
    }

    pub(super) fn new_file(&mut self, template: Option<PathBuf>) {
        match template.as_deref().and_then(Path::file_name).map(ToOwned::to_owned) {
            Some(like) => self.make(|n| names::both(&like, n, false), |path| Op::NewFile { path, template }),
            None => self.make(|n| names::fresh("New file", n), |path| Op::NewFile { path, template: None }),
        };
    }

    /// A copy of each selected item beside it, or a link to it: the job finds the names.
    pub(super) fn beside(&mut self, op: fn(Vec<(PathBuf, PathBuf)>) -> Op) {
        let pane = self.tabs.pane();
        let paths = pane.selected_paths();
        if !paths.is_empty() && pane.place().folder().is_some() {
            self.start(op(paths.into_iter().map(|path| (path.clone(), path)).collect()));
        }
    }

    /// What is selected, copied or moved into the folder of the pane without the focus.
    pub(super) fn across(&mut self, op: fn(Vec<(PathBuf, PathBuf)>) -> Op) {
        let pane = self.tabs.pane();
        // Not into a trashed folder.
        let Some(to) = self.tabs.other().filter(|other| !self.is_trashed(other.place())).and_then(|other| other.place().folder()) else { return };
        // What the Trash lists is copied as the item that was listed, not as whatever has its name there by now.
        if let Some(out) = self.copy_out(to) {
            self.start(out);
            return;
        }
        // By the name shown: in the Trash the file's own can be another.
        let pairs: Vec<_> = pane.selected().into_iter().map(|i| &pane.entries()[i]).map(|e| (e.path.clone(), to.join(&e.name))).collect();
        if !pairs.is_empty() {
            self.start(op(pairs));
        }
    }

    /// What copies the selected items of the Trash's listing into a folder, each under the name it had. None where
    /// the pane shows something else, or nothing is selected.
    pub(super) fn copy_out(&self, to: &Path) -> Option<Op> {
        let pane = self.tabs.pane();
        if *pane.place() != crate::place::Place::Trash {
            return None;
        }
        let there = |item: crate::trash::Item| crate::trash::Item { original: to.join(item.original.file_name().unwrap_or_default()), ..item };
        let items: Vec<_> = pane.selected().into_iter().filter_map(|i| crate::trash::Item::of(&pane.entries()[i])).map(there).collect();
        (!items.is_empty()).then_some(Op::CopyOut(items))
    }

    pub(super) fn trash(&mut self) {
        let paths = self.tabs.pane().selected_paths();
        self.trash_these(paths);
    }

    /// Moves these to the Trash, having asked first where that is set. The answer is the job's id: 0 if there is none
    /// yet, or none at all.
    pub(super) fn trash_these(&mut self, paths: Vec<PathBuf>) -> u64 {
        if paths.is_empty() {
            return 0;
        }
        let title = format!("Move {} to Trash?", counted(&paths));
        let op = Op::Trash(paths);
        if self.settings.confirm_trash {
            self.confirm(Confirm { title, detail: "", no: "Cancel", yes: "Move to Trash", enter_is_yes: true, then: Then::Start(op) });
            return 0;
        }
        self.start(op)
    }

    /// For good, which is always asked first; and Enter gives it up, since it cannot be taken back.
    pub(super) fn delete(&mut self) {
        let paths = self.tabs.pane().selected_paths();
        if !paths.is_empty() {
            let title = format!("Delete {} for good?", counted(&paths));
            self.confirm(Confirm { title, detail: "This cannot be undone.", no: "Cancel", yes: "Delete", enter_is_yes: false, then: Then::Start(Op::Delete(paths)) });
        }
    }
}
