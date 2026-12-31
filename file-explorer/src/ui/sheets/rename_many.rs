//! New names for several at once, by one of three rules, each shown beside the old one before anything happens.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;

use eframe::egui::{self, Sense, pos2, vec2};
use rustop_common::dialog::frame::Icon;
use rustop_common::{clipped, cur};

use super::super::App;
use super::Sheet;
use crate::entry::Kind;
use crate::names::one_line;
use crate::ops::Op;
use crate::pane::Pane;
use crate::place::Place;
use crate::rename::{self, Rule};
use crate::worker::{Req, Unfit};

const RULES: [&str; 3] = ["Replace text", "Add text", "Number"];
/// How wide the sheet is, where the window has it.
pub const WIDTH: f32 = 620.0;
/// A row of the list; and how high that is, by what else the sheet has over and under it.
const ROW: f32 = 20.0;
const LIST: std::ops::RangeInclusive<f32> = 60.0..=320.0;
const REST: f32 = 270.0;
const TEXT: f32 = 12.0;
/// The old names' part of a row.
const OLD: f32 = 0.4;

pub struct RenameMany {
    /// In the order they were listed, which is the order they are numbered in.
    items: Vec<PathBuf>,
    names: Vec<OsString>,
    folders: Vec<bool>,
    /// What is known to be there: what the pane lists, and what the worker found besides.
    there: HashSet<PathBuf>,
    /// The three rules, each with what was typed for it, and which of them is shown.
    pub(in super::super) rules: [Rule; 3],
    pub(in super::super) which: usize,
    /// None: to be made anew.
    new: Option<New>,
    /// The worker is looking whether the disk agrees.
    waiting: bool,
    /// How many of the items were gone when it looked.
    gone: usize,
    /// Why it could not look.
    error: Option<String>,
}

/// The new names and what is wrong with each, by the rule they were made with.
struct New {
    by: Rule,
    names: Vec<OsString>,
    wrong: Vec<Option<&'static str>>,
}

impl RenameMany {
    fn new(pane: &Pane) -> RenameMany {
        let chosen: Vec<_> = pane.selected().into_iter().map(|i| &pane.entries()[i]).collect();
        let rules = [
            Rule::Replace { find: String::new(), with: String::new(), case: false },
            Rule::Add { text: String::new(), before: false },
            // As many digits as the last number has.
            Rule::Number { name: String::new(), start: 1, digits: chosen.len().to_string().len() },
        ];
        RenameMany {
            items: chosen.iter().map(|e| e.path.clone()).collect(),
            // By the path: what a place calls its entry need not be the file's name.
            names: chosen.iter().map(|e| e.path.file_name().unwrap_or_default().to_owned()).collect(),
            // A link to a folder is itself a file, but nobody sees an extension in its name either.
            folders: chosen.iter().map(|e| e.kind == Kind::Folder).collect(),
            there: pane.paths().cloned().collect(),
            rules,
            which: 0,
            new: None,
            waiting: false,
            gone: 0,
            error: None,
        }
    }

    /// Makes the new names by the rule as it is now; false if they are by that already.
    fn refresh(&mut self) -> bool {
        let rule = &self.rules[self.which];
        if self.new.as_ref().is_some_and(|new| new.by == *rule) {
            return false;
        }
        // What it said was of the names as they were. (After its answer `new` is None, and the rule the same.)
        if self.new.is_some() {
            (self.gone, self.error) = (0, None);
        }
        let names = rename::apply(rule, &self.names, &self.folders);
        let wrong = rename::clashes(&self.items, &names, &|path| self.there.contains(path));
        self.new = Some(New { by: rule.clone(), names, wrong });
        true
    }

    /// Whether they can all be renamed as they are shown, and one of them changes.
    fn fits(&self) -> bool {
        !self.waiting && self.new.as_ref().is_some_and(|new| new.wrong.iter().all(Option::is_none) && new.names != self.names)
    }

    /// Each item with the path it is to have, if that `fits`.
    fn pairs(&self) -> Option<Vec<(PathBuf, PathBuf)>> {
        let new = self.new.as_ref().filter(|_| self.fits())?;
        Some(self.items.iter().zip(&new.names).map(|(old, new)| (old.clone(), old.with_file_name(new))).collect())
    }

    /// What there is to say under the list, and whether it is what kept or keeps them from being renamed.
    pub(in super::super) fn summary(&self) -> (String, bool) {
        let Some(New { names, wrong, .. }) = &self.new else { return Default::default() };
        let all = self.items.len();
        let mut clashes = wrong.iter().flatten();
        if let Some(first) = clashes.next() {
            return (format!("{} of {all} can't be renamed so: {}", clashes.count() + 1, first.to_lowercase()), true);
        }
        if let Some(error) = &self.error {
            return (error.clone(), true);
        }
        let changed = names.iter().zip(&self.names).filter(|(new, old)| new != old).count();
        let gone = match self.gone {
            0 => String::new(),
            1 => " · 1 item is gone and was left out".into(),
            n => format!(" · {n} items are gone and were left out"),
        };
        (if self.waiting { "Looking at the folder…".into() } else { format!("{changed} of {all} get another name{gone}") }, false)
    }
}

/// Some(true): they are to be renamed; Some(false): it is given up. Nothing is an answer until the sheet is `ready`.
pub fn show(ui: &mut egui::Ui, many: &mut RenameMany, ready: bool) -> Option<bool> {
    super::head(ui, Icon::Question, &format!("Rename {} items", many.items.len()));
    let entered = ui.add_enabled_ui(!many.waiting, |ui| fields(ui, many)).inner;
    ui.add_space(8.0);
    let changed = many.refresh();
    list(ui, many, changed);
    ui.add_space(4.0);
    let (text, wrong) = many.summary();
    let t = cur();
    // One line, always there: the buttons do not move as it changes.
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    clipped(ui, line.left_center(), line.width(), &text, TEXT, if wrong { t.error } else { t.subtle });
    let fits = many.fits();
    let pressed = super::buttons_if(ui, &["Cancel", "Rename"], &[true, fits], 1, ready).map(|pressed| pressed == 1);
    pressed.or((entered && fits && ready).then_some(true))
}

/// The three rules, and what the one shown asks for. True if Enter was pressed in a text field.
fn fields(ui: &mut egui::Ui, many: &mut RenameMany) -> bool {
    ui.horizontal(|ui| {
        for (i, label) in RULES.into_iter().enumerate() {
            if ui.selectable_label(many.which == i, label).clicked() {
                many.which = i;
                // Its first field has the keyboard then.
                super::unfocus(ui.ctx());
            }
        }
    });
    ui.add_space(6.0);
    // Each rule's fields are others to egui, with what each keeps to undo.
    ui.push_id(many.which, |ui| match &mut many.rules[many.which] {
        Rule::Replace { find, with, case } => {
            let entered = ui.columns(2, |ui| {
                let (first, entered) = super::field(&mut ui[0], find, "Find");
                super::keyboard(&ui[0], &first);
                entered | super::field(&mut ui[1], with, "Replace with").1
            });
            ui.add_space(4.0);
            ui.checkbox(case, "Match case");
            entered
        }
        Rule::Add { text, before } => {
            let (first, entered) = super::field(ui, text, "Text to add");
            super::keyboard(ui, &first);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.radio_value(before, true, "Before the name");
                ui.radio_value(before, false, "After the name");
            });
            entered
        }
        Rule::Number { name, start, digits } => {
            let (first, entered) = super::field(ui, name, "New name");
            super::keyboard(ui, &first);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = ui.label("Start at");
                ui.add(egui::DragValue::new(start).range(0..=999_999_999)).labelled_by(label.id);
                ui.add_space(12.0);
                let label = ui.label("Digits");
                ui.add(egui::DragValue::new(digits).range(1..=9).speed(0.1)).labelled_by(label.id);
            });
            entered
        }
    })
    .inner
}

/// Every item's old name and its new one, with what is wrong with that. `changed`: the names are new, and the first
/// that cannot be is brought into view.
fn list(ui: &mut egui::Ui, many: &RenameMany, changed: bool) {
    let Some(New { names, wrong, .. }) = &many.new else { return };
    let t = cur();
    let height = (ui.ctx().content_rect().height() - REST).clamp(*LIST.start(), *LIST.end()).min(many.items.len().max(1) as f32 * ROW);
    let mut area = egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]);
    if let Some(first) = wrong.iter().position(Option::is_some).filter(|_| changed) {
        area = area.vertical_scroll_offset(first as f32 * ROW);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    area.show_rows(ui, ROW, many.items.len(), |ui, range| {
        for i in range {
            let (old, new) = (one_line(&many.names[i]), one_line(&names[i]));
            let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let (same, middle) = (new == old && wrong[i].is_none(), row.left() + row.width() * OLD);
            clipped(ui, row.left_center(), row.width() * OLD - 10.0, &old, TEXT, t.subtle);
            clipped(ui, pos2(middle, row.center().y), 16.0, "→", TEXT, t.dim);
            let text = wrong[i].map_or_else(|| new.clone(), |why| format!("{new} · {why}"));
            let ink = if wrong[i].is_some() { t.error } else if same { t.dim } else { t.text };
            clipped(ui, pos2(middle + 20.0, row.center().y), row.right() - middle - 20.0, &text, TEXT, ink);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{old} → {text}")));
            response.on_hover_ui(|ui| {
                ui.label(format!("{old} → {text}"));
            });
        }
    });
}

impl App {
    /// F2 with several selected: the sheet for their names.
    pub(in super::super) fn rename_many(&mut self) {
        // What is in the Trash keeps the names it was deleted under.
        if *self.tabs.pane().place() != Place::Trash && !self.name_waits(None) {
            self.open(Sheet::RenameMany(RenameMany::new(self.tabs.pane())));
        }
    }

    /// Rename was pressed: the worker looks whether the disk agrees with the listing, and finds an order.
    pub(super) fn ask_names(&self, many: &mut RenameMany) {
        if let Some(pairs) = many.pairs() {
            (many.waiting, many.gone, many.error) = (true, 0, None);
            self.ask(Req::Names(self.sheet_opened.0, pairs));
        }
    }

    /// The worker has looked, for the sheet of this number: they are renamed, or the sheet shows what is in the way.
    pub(in super::super) fn names_looked_at(&mut self, sheet: u64, found: Result<Vec<(PathBuf, PathBuf)>, Unfit>) {
        let Some(Sheet::RenameMany(many)) = self.sheet.as_mut().filter(|_| sheet == self.sheet_opened.0) else { return };
        match found {
            Ok(pairs) => {
                self.sheet = None;
                self.start(Op::Rename(pairs));
            }
            Err(Unfit { taken, gone, error }) => {
                (many.waiting, many.new, many.gone, many.error) = (false, None, gone.len(), error);
                many.there.retain(|path| !gone.contains(path));
                many.there.extend(taken);
                let left: Vec<usize> = (0..many.items.len()).filter(|&i| !gone.contains(&many.items[i])).collect();
                many.items = left.iter().map(|&i| many.items[i].clone()).collect();
                many.names = left.iter().map(|&i| many.names[i].clone()).collect();
                many.folders = left.iter().map(|&i| many.folders[i]).collect();
            }
        }
    }

    /// A folder was listed: what the sheet goes by is there or not is what is listed now.
    pub(in super::super) fn names_relisted(&mut self) {
        if let Some(Sheet::RenameMany(many)) = &mut self.sheet {
            (many.there, many.new) = (self.tabs.pane().paths().cloned().collect(), None);
        }
    }
}
