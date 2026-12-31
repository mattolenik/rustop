//! Compress…: the name of the archive, whose ending says the format.

use std::path::{Path, PathBuf};

use eframe::egui;
use rustop_common::cur;
use rustop_common::dialog::files::select_text;
use rustop_common::dialog::frame::Icon;

use super::super::App;
use super::super::act::counted;
use super::Sheet;
use crate::archive;
use crate::entry::Kind;
use crate::mime;
use crate::names;
use crate::ops::Op;

pub struct Compress {
    sources: Vec<PathBuf>,
    /// Which they are all in, and the archive is to be.
    folder: PathBuf,
    pub(in super::super) name: String,
    /// The name without its ending was selected, to be typed over.
    marked: bool,
}

impl Compress {
    /// Why there can be no such archive.
    pub(in super::super) fn problem(&self) -> Option<&'static str> {
        names::problem(self.name.as_ref()).or(archive::format(self.name.as_ref()).is_none().then_some("Its ending says the format: pick one"))
    }

    fn op(&self) -> Op {
        Op::Compress { sources: self.sources.clone(), archive: self.folder.join(&self.name) }
    }
}

/// The name without the ending that says a format, if it has one.
fn stem(name: &str) -> &str {
    &name[..name.len() - archive::format(name.as_ref()).map_or(0, str::len)]
}

/// Some(true): the archive is to be made; Some(false): it is given up. Nothing is an answer until the sheet is `ready`.
pub fn show(ui: &mut egui::Ui, compress: &mut Compress, ready: bool) -> Option<bool> {
    super::head(ui, Icon::Question, &format!("Compress {}", counted(&compress.sources)));
    let (field, entered) = super::field(ui, &mut compress.name, "Name of the archive");
    super::keyboard(ui, &field);
    // Not before it has the keyboard: with that comes a caret of its own.
    if field.has_focus() && !std::mem::replace(&mut compress.marked, true) {
        select_text(ui.ctx(), field.id, 0, stem(&compress.name).chars().count());
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for format in archive::FORMATS {
            let on = archive::format(compress.name.as_ref()) == Some(format);
            if ui.selectable_label(on, &format[1..]).clicked() {
                compress.name = format!("{}{format}", stem(&compress.name));
            }
        }
    });
    ui.add_space(4.0);
    let problem = compress.problem();
    // One line, always there: the buttons do not move as it changes.
    super::note(ui, problem.unwrap_or("It is made beside what goes into it."), if problem.is_some() { cur().error } else { cur().subtle });
    let fits = problem.is_none();
    let pressed = super::buttons_if(ui, &["Cancel", "Compress"], &[true, fits], 1, ready).map(|pressed| pressed == 1);
    pressed.or((entered && fits && ready).then_some(true))
}

impl App {
    /// The folder that all of what is selected is in, if there is one.
    pub(in super::super) fn one_folder(&self) -> Option<PathBuf> {
        let paths = self.tabs.pane().selected_paths();
        let folder = paths.first()?.parent()?;
        paths.iter().all(|path| path.parent() == Some(folder)).then(|| folder.to_owned())
    }

    pub(in super::super) fn compress(&mut self) {
        let pane = self.tabs.pane();
        let sources = pane.selected_paths();
        if sources.is_empty() {
            return;
        }
        let Some(folder) = self.one_folder() else { return self.say("Only what is in one folder can be compressed together".into()) };
        let like = match &sources[..] {
            [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            _ => "Archive".into(),
        };
        let like = format!("{like}.zip");
        // By the listing, not the disk, as New folder. If the name is taken after all, the job asks.
        let name = (1..).map(|n| names::both(like.as_ref(), n, false)).find(|name| !pane.lists(&folder.join(name))).unwrap_or_default();
        self.open(Sheet::Compress(Compress { sources, folder, name: name.to_string_lossy().into_owned(), marked: false }));
    }

    pub(super) fn make_archive(&mut self, compress: &Compress) {
        self.start(compress.op());
    }

    /// The archives that are selected, if all that is selected are such.
    pub(in super::super) fn chosen_archives(&self) -> Option<Vec<PathBuf>> {
        let pane = self.tabs.pane();
        let chosen: Vec<_> = pane.selected().into_iter().map(|i| &pane.entries()[i]).collect();
        let all = !chosen.is_empty() && chosen.iter().all(|e| e.kind == Kind::File && !e.broken && archive::is_archive(&mime::of(e), &e.name));
        all.then(|| chosen.iter().map(|e| e.path.clone()).collect())
    }

    /// Unpacks each beside itself: what is in it, if that is one thing, else a folder named after it.
    // shortcut: a job each, all at once; one after the other if anyone unpacks dozens.
    pub(in super::super) fn extract_here(&mut self) {
        for archive in self.chosen_archives().unwrap_or_default() {
            if let Some(into) = archive.parent().map(Path::to_owned) {
                self.start(Op::Extract { archive, into, own_folder: true });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_without_its_format() {
        for (name, want) in [("a.zip", "a"), ("ü.b.TAR.GZ", "ü.b"), ("a.txt", "a.txt"), ("a", "a"), (".zip", ".zip"), ("", "")] {
            assert_eq!(stem(name), want);
        }
    }
}
