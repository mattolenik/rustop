//! The settings: each is saved as it is changed, and holds at once.

use eframe::egui::{self, Key, RichText, ScrollArea, Stroke, StrokeKind, vec2};
use rustop_common::cur;

use super::super::App;
use super::super::grid::SIZES;
use super::Sheet;
use crate::pane::View;
use crate::settings::Settings as Chosen;

/// The names of the settings, before what each is, and the least between the two: a longer name is on two lines.
const NAMES: f32 = 222.0;
const BETWEEN: f32 = 12.0;
/// What the sheet has over and under what scrolls, with the space around it.
const REST: f32 = 150.0;
/// How far an arrow scrolls.
const STEP: f32 = 48.0;
/// A setting's height: a field's, so that all are alike.
const ROW: f32 = 25.0;
/// Between the settings of different things.
const GAP: f32 = 8.0;

pub struct Settings {
    /// The thumbnails' size limit as it is typed, which need not be a number.
    pub(in super::super) limit: String,
}

/// Changes `to` as the user does; true once it is closed. Nothing is changed until the sheet is `ready`. `error` is why
/// they could not be saved.
pub fn show(ui: &mut egui::Ui, of: &mut Settings, to: &mut Chosen, error: Option<&str>, ready: bool) -> bool {
    super::head(ui, None, "Settings");
    let was = (to.clone(), of.limit.clone());
    let most = (ui.ctx().content_rect().height() - REST).max(60.0);
    let scrolled = ScrollArea::vertical().max_height(most).auto_shrink([false, true]).show(ui, |ui| {
        // The arrows scroll it, unless something in it has the keyboard.
        if ui.memory(|m| m.focused().is_none()) {
            for (key, by) in [(Key::ArrowUp, STEP), (Key::ArrowDown, -STEP)] {
                if super::pressed(ui, key) {
                    ui.scroll_with_delta(vec2(0.0, by));
                }
            }
        }
        choice(ui, "A new window shows", &mut to.restore_session, &[("Home", false), ("Last tabs", true)]);
        switch(ui, "Open with one click", &mut to.single_click);
        ui.add_space(GAP);
        switch(ui, "Folders first", &mut to.folders_first);
        switch(ui, "Show hidden files", &mut to.show_hidden);
        choice(ui, "View of folders", &mut to.view, &[("Icons", View::Icons), ("List", View::List), ("Columns", View::Columns)]);
        let sizes: Vec<(String, usize)> = SIZES.iter().enumerate().map(|(zoom, size)| (size.to_string(), zoom)).collect();
        choice(ui, "Icon size", &mut to.zoom, &sizes);
        switch(ui, "Remember view per folder", &mut to.per_folder_view);
        ui.add_space(GAP);
        switch(ui, "Thumbnails", &mut to.thumbnails);
        row(ui, "Largest file to make a thumbnail for (MB)", |ui, name| {
            if field(ui, name, &mut of.limit, "")
                && let Ok(limit) = of.limit.trim().parse()
            {
                to.thumbnail_limit_mb = limit;
            }
        });
        if of.limit.trim().parse::<u64>().is_err() {
            super::note(ui, "The size takes a whole number", cur().error);
        }
        ui.add_space(GAP);
        switch(ui, "Ask before moving to Trash", &mut to.confirm_trash);
        switch(ui, "Ask before emptying Trash", &mut to.confirm_empty);
        ui.add_space(GAP);
        row(ui, "Terminal", |ui, name| {
            field(ui, name, &mut to.terminal, "The first one found");
        });
    });
    super::super::menu::more(ui, &scrolled);
    if let Some(error) = error {
        super::note(ui, &format!("The settings can't be saved: {error}"), cur().error);
    }
    if !ready {
        (*to, of.limit) = was;
    }
    super::buttons(ui, &["Close"], 0, ready).is_some()
}

/// `what` is given the name's id, for a screen reader.
fn row(ui: &mut egui::Ui, name: &str, what: impl FnOnce(&mut egui::Ui, egui::Id)) {
    ui.horizontal(|ui| {
        ui.set_min_height(ROW);
        let left = ui.cursor().left();
        let name = ui.scope(|ui| {
            ui.set_max_width(NAMES - BETWEEN);
            ui.add(egui::Label::new(RichText::new(name).color(cur().text)).wrap()).id
        });
        ui.add_space(left + NAMES - ui.cursor().left());
        what(ui, name.inner);
    });
}

fn switch(ui: &mut egui::Ui, name: &str, on: &mut bool) {
    row(ui, name, |ui, _| {
        let response = rustop_common::toggle(ui, *on, name);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, name));
        if response.has_focus() {
            ui.painter().rect_stroke(response.rect.expand(2.0), 11.0, Stroke::new(1.0, cur().accent), StrokeKind::Outside);
        }
        in_view(&response);
        if response.clicked() {
            *on = !*on;
        }
    });
}

fn choice<T: Copy + PartialEq>(ui: &mut egui::Ui, name: &str, chosen: &mut T, of: &[(impl AsRef<str>, T)]) {
    row(ui, name, |ui, _| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (label, value) in of {
            let response = ui.selectable_label(chosen == value, label.as_ref());
            in_view(&response);
            if response.clicked() {
                *chosen = *value;
            }
        }
    });
}

/// True if it was changed. Enter does nothing in it: it is taken as it is typed.
fn field(ui: &mut egui::Ui, name: egui::Id, text: &mut String, hint: &str) -> bool {
    let (field, _) = super::field(ui, text, hint);
    let field = field.labelled_by(name);
    in_view(&field);
    field.changed()
}

/// Reached with Tab, it is scrolled to.
fn in_view(response: &egui::Response) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

impl App {
    pub(in super::super) fn settings(&mut self) {
        let limit = self.settings.thumbnail_limit_mb.to_string();
        self.open(Sheet::Settings(Settings { limit }));
    }
}
