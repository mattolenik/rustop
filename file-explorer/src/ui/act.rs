//! The commands that change files: each starts a job, some having asked first.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::App;
use super::jobs::shown;
use super::sheets::{Confirm, Then};
use crate::names;
use crate::ops::{self, Op};
use crate::place::Place;

/// "“a.txt”", or "3 items".
pub(super) fn counted(paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("“{}”", shown(one)),
        _ => format!("{} items", paths.len()),
    }
}

impl App {
    /// Makes a folder or a file at once in the folder shown, under the first of `name(1)`, `name(2)`, … that
    /// nothing there has, and has it put into rename.
    pub(super) fn make(&mut self, name: impl Fn(u32) -> OsString, op: impl FnOnce(PathBuf) -> Op) {
        let pane = self.tabs.pane();
        // Not in the Trash, in Recent or among what a search found.
        let Some(folder) = pane.place().folder() else { return };
        let folder = folder.to_owned();
        if self.name_waits(None) {
            return;
        }
        let pane = self.tabs.pane();
        // By the listing, not the disk: this is the UI's thread. If the name is taken after all, the job says so.
        let Some(path) = (1..).map(|n| folder.join(name(n))).find(|path| !pane.lists(path)) else { return };
        self.elsewhere(); // its name is typed next, whatever has the keyboard now
        let id = self.start(op(path));
        if let Some(row) = self.jobs.iter_mut().find(|row| row.job.id == id) {
            row.rename = true;
        }
    }

    pub(super) fn new_file(&mut self, template: Option<PathBuf>) {
        match template.as_deref().and_then(Path::file_name).map(ToOwned::to_owned) {
            Some(like) => self.make(|n| names::both(&like, n, false), |path| Op::NewFile { path, template }),
            None => self.make(|n| names::fresh("New file", n), |path| Op::NewFile { path, template: None }),
        }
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
        let paths = pane.selected_paths();
        let to = self.tabs.other().and_then(|other| other.place().folder());
        // What is in the Trash is restored, not moved out of it.
        if let Some(to) = to.filter(|_| !paths.is_empty() && *pane.place() != Place::Trash) {
            self.start(op(ops::into(&paths, to)));
        }
    }

    /// What is selected, or none of it in the Trash: what is there is deleted or restored there.
    pub(super) fn selected_outside_trash(&self) -> Vec<PathBuf> {
        let pane = self.tabs.pane();
        if *pane.place() == Place::Trash { Vec::new() } else { pane.selected_paths() }
    }

    pub(super) fn trash(&mut self) {
        let paths = self.selected_outside_trash();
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
        let paths = self.selected_outside_trash();
        if !paths.is_empty() {
            let title = format!("Delete {} for good?", counted(&paths));
            self.confirm(Confirm { title, detail: "This cannot be undone.", no: "Cancel", yes: "Delete", enter_is_yes: false, then: Then::Start(Op::Delete(paths)) });
        }
    }
}
