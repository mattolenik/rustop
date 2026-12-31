//! Compress…: the name of the archive, whose ending says the format.

use std::path::{Path, PathBuf};

use eframe::egui;
use rustop_common::cur;
use rustop_common::dialog::files::select_text;

use super::super::App;
use super::super::act::counted;
use super::Sheet;
use crate::archive;
use crate::entry::{Entry, Kind};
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

/// What can be done with what is selected.
#[derive(Clone, Copy)]
pub struct Packs {
    /// It is all in one folder, so it can be packed together.
    pub one_folder: bool,
    /// It is all archives.
    pub archives: bool,
}

/// The name without the ending that says a format, if it has one.
fn stem(name: &str) -> &str {
    &name[..name.len() - archive::format(name.as_ref()).map_or(0, str::len)]
}

/// Some(true): the archive is to be made; Some(false): it is given up. Nothing is an answer until the sheet is `ready`.
pub fn show(ui: &mut egui::Ui, compress: &mut Compress, ready: bool) -> Option<bool> {
    super::head(ui, None, &format!("Compress {}", counted(&compress.sources)));
    let (field, entered) = super::field(ui, &mut compress.name, "Name of the archive");
    super::keyboard(ui, &field);
    // Not before it has the keyboard: with that comes a caret of its own.
    if field.has_focus() && !std::mem::replace(&mut compress.marked, true) {
        select_text(ui.ctx(), field.id, 0, stem(&compress.name).chars().count());
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        // (`.tgz` is `.tar.gz` by another name: typed, it is still taken.)
        for format in archive::FORMATS.into_iter().filter(|format| *format != ".tgz") {
            let on = archive::format(compress.name.as_ref()) == Some(format);
            if ui.selectable_label(on, &format[1..]).clicked() {
                compress.name = format!("{}{format}", stem(&compress.name));
            }
        }
    });
    ui.add_space(4.0);
    let problem = compress.problem();
    // One line, always there: the buttons do not move as it changes.
    super::note(ui, problem.unwrap_or("The archive is made in the same folder."), if problem.is_some() { cur().error } else { cur().subtle });
    let fits = problem.is_none();
    let pressed = super::buttons_if(ui, &["Cancel", "Compress"], &[true, fits], 1, ready).map(|pressed| pressed == 1);
    pressed.or((entered && fits && ready).then_some(true))
}

impl App {
    /// Goes through all that is selected: once for a menu, not in every frame.
    pub(in super::super) fn packs(&self) -> Packs {
        let pane = self.tabs.pane();
        let selected = pane.selected();
        let chosen = || selected.iter().map(|&i| &pane.entries()[i]);
        let folder = chosen().next().and_then(|e| e.path.parent());
        let archive = |e: &Entry| e.kind == Kind::File && !e.broken && archive::is_archive(&mime::of(e), &e.name);
        Packs { one_folder: folder.is_some() && chosen().all(|e| e.path.parent() == folder), archives: !selected.is_empty() && chosen().all(archive) }
    }

    pub(in super::super) fn compress(&mut self) {
        let pane = self.tabs.pane();
        let sources = pane.selected_paths();
        if sources.is_empty() {
            return;
        }
        let folder = sources[0].parent().filter(|folder| sources.iter().all(|path| path.parent() == Some(folder))).map(Path::to_owned);
        let Some(folder) = folder else { return self.say("Only what is in one folder can be compressed together".into()) };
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

    /// Unpacks each beside itself: what is in it, if that is one thing, else a folder named after it.
    // shortcut: a job each, all at once; one after the other if anyone unpacks dozens.
    pub(in super::super) fn extract_here(&mut self) {
        let archives = if self.packs().archives { self.tabs.pane().selected_paths() } else { Vec::new() };
        for archive in archives {
            if let Some(into) = archive.parent().map(Path::to_owned) {
                self.start(Op::Extract { archive, into, own_folder: true });
            }
        }
    }

    /// Unpacks each straight into a folder that the desktop's dialog asks for: what is in the way there is asked about.
    pub(in super::super) fn extract_to(&mut self) {
        let archives = if self.packs().archives { self.tabs.pane().selected_paths() } else { Vec::new() };
        if archives.is_empty() {
            return;
        }
        let title = format!("Extract {} to", super::super::act::counted(&archives));
        self.choose_folder(title, move |folder| archives.into_iter().map(|archive| Op::Extract { archive, into: folder.to_owned(), own_folder: false }).collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_without_its_format() {
        for (name, want) in [("a.zip", "a"), ("ü.b.TAR.GZ", "ü.b"), ("backup.tar.zip", "backup.tar"), ("a.tar.gz", "a"), ("a.txt", "a.txt"), ("a", "a"), (".zip", ".zip"), ("", "")] {
            assert_eq!(stem(name), want);
        }
    }
}
