//! The file picker as a dialog.

use super::{Event, View};
use crate::request::{Files, FilesMode, How, Kind, Value};
use eframe::egui::{self, Vec2, vec2};
use rustop_common::dialog::files::{Filter, Mode, Picked, Picker};
use std::path::PathBuf;

const SIZE: Vec2 = vec2(900.0, 560.0);
/// A filter, a header and some files beside the sidebar.
const LEAST: Vec2 = vec2(440.0, 220.0);

pub fn view(kind: &Kind) -> Option<Box<dyn View>> {
    match kind {
        Kind::Files(files) => Some(Box::new(FilesView { files: files.clone(), picker: None, paths: Vec::new() })),
        _ => None,
    }
}

struct FilesView {
    files: Files,
    /// None until the first frame: it starts to read files.
    picker: Option<Picker>,
    /// The answer.
    paths: Vec<PathBuf>,
}

impl FilesView {
    fn open(&self, ctx: &egui::Context) -> Picker {
        let f = &self.files;
        let mode = match f.mode {
            FilesMode::Open => Mode::Open,
            FilesMode::OpenMany => Mode::OpenMany,
            FilesMode::Save => Mode::Save,
            FilesMode::Folder => Mode::Folder,
            FilesMode::Folders => Mode::Folders,
        };
        let filters = f.filters.iter().map(|f| Filter { name: f.name.clone(), patterns: f.patterns.clone() }).collect();
        Picker::new(ctx, mode, f.folder.clone(), f.name.clone(), filters, f.filter)
    }

    fn chosen(&mut self, paths: Vec<PathBuf>) {
        self.paths = paths;
        if let Some(picker) = &self.picker {
            picker.remember();
        }
    }
}

impl View for FilesView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        if self.picker.is_none() {
            self.picker = Some(self.open(ui.ctx()));
        }
        match self.picker.as_mut().map(|picker| picker.show(ui)) {
            Some(Picked::Accept(paths)) => {
                self.chosen(paths);
                Event::Answer(How::Ok)
            }
            _ => Event::None,
        }
    }

    fn value(&self) -> Value {
        Value::Files { paths: self.paths.clone(), filter: self.picker.as_ref().map_or(self.files.filter, Picker::filter) }
    }

    fn accept(&mut self) -> bool {
        let paths = self.picker.as_mut().and_then(Picker::accept);
        let done = paths.is_some();
        if let Some(paths) = paths {
            self.chosen(paths);
        }
        done
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        if let Some(picker) = &mut self.picker {
            picker.filter_menu(ui);
        }
    }

    fn wants_escape(&self) -> bool {
        self.picker.as_ref().is_some_and(Picker::wants_escape)
    }

    fn resizable(&self) -> bool {
        true
    }

    fn default_size(&self) -> Option<Vec2> {
        Some(SIZE)
    }

    fn least(&self) -> Vec2 {
        LEAST
    }
}
