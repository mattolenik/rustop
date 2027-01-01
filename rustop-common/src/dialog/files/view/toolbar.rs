//! The Name row, Back, Up, the path, the filter field, New folder, and the file types.

use super::{GAP, NewFolder, PathField, PathKey, Picker, Place, Req, cur, frame, id, parts, select_text};
use egui::{Align, Button, Key, Layout, Pos2, RichText, Shape, Stroke, TextEdit, vec2};
use std::path::{Path, PathBuf};

const HEIGHT: f32 = frame::BUTTON_HEIGHT;
const FILTER: f32 = 170.0;
/// Between two parts of the path.
const ARROW: f32 = 8.0;
const ARROW_BUTTON: f32 = 16.0;
const NEW_FOLDER: &str = "New folder";
const CRUMB_GAP: f32 = 2.0;

/// A text field of a dialog's height.
fn field<'t>(text: &'t mut String, name: &str) -> TextEdit<'t> {
    TextEdit::singleline(text).id(id(name)).margin(vec2(8.0, 5.0)).min_size(vec2(0.0, HEIGHT)).align(egui::Align2::LEFT_CENTER)
}

/// Whether Enter ended the typing in a field.
fn entered(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// A square button with a painted arrow: `points` around its middle.
pub fn arrow(ui: &mut egui::Ui, tip: &str, enabled: bool, points: &[&[(f32, f32)]]) -> egui::Response {
    let response = ui.add_enabled(enabled, Button::new("").min_size(vec2(HEIGHT, HEIGHT)));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let ink = if enabled { ui.style().interact(&response).fg_stroke.color } else { cur().faint };
    let center = response.rect.center();
    for line in points {
        let line: Vec<Pos2> = line.iter().map(|&(x, y)| center + vec2(x, y)).collect();
        ui.painter().add(Shape::line(line, Stroke::new(1.6, ink)));
    }
    response.on_hover_text(tip)
}

impl Picker {
    /// True on Enter.
    pub(super) fn name_row(&mut self, ui: &mut egui::Ui) -> bool {
        ui.horizontal(|ui| {
            ui.set_min_height(HEIGHT);
            let label = ui.label(RichText::new("Name").color(cur().subtle));
            frame::outline(ui);
            let response = ui.add(field(&mut self.name_text, "name").desired_width(f32::INFINITY)).labelled_by(label.id);
            if response.changed() {
                // The name is typed now, and not one from the list.
                self.name = self.name_text.clone().into();
                self.model.select_none();
                (self.checking, self.question, self.message) = (None, None, None);
            }
            entered(ui, &response)
        })
        .inner
    }

    /// True on Enter in the filter field.
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) -> bool {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), HEIGHT), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_height(HEIGHT);
            ui.spacing_mut().item_spacing.x = GAP;
            if arrow(ui, "Back (Alt+Left)", self.model.can_back(), &[&[(2.5, -5.0), (-2.5, 0.0), (2.5, 5.0)]]).clicked() {
                self.back();
            }
            let up: [&[(f32, f32)]; 2] = [&[(0.0, 5.5), (0.0, -5.0)], &[(-4.5, -0.5), (0.0, -5.0), (4.5, -0.5)]];
            if arrow(ui, "Up (Alt+Up)", self.model.folder().parent().is_some(), &up).clicked() {
                self.up();
            }
            let font = egui::TextStyle::Button.resolve(ui.style());
            let label = ui.painter().layout_no_wrap(NEW_FOLDER.into(), font, cur().text).size().x;
            let new = if self.saving() { label + 2.0 * ui.spacing().button_padding.x + GAP } else { 0.0 };
            let room = (ui.available_width() - FILTER - GAP - new).max(0.0);
            ui.allocate_ui_with_layout(vec2(room, HEIGHT), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(room);
                self.location(ui);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.saving() && ui.add(Button::new(NEW_FOLDER).min_size(vec2(0.0, HEIGHT))).clicked() {
                    (self.path, self.checking, self.question, self.message) = (None, None, None, None);
                    self.new_folder = Some(NewFolder::default());
                    ui.memory_mut(|m| m.request_focus(id("new folder")));
                }
                self.filter_field(ui)
            })
            .inner
        })
        .inner
    }

    fn filter_field(&mut self, ui: &mut egui::Ui) -> bool {
        let mut typed = self.model.typed().to_string();
        let response = ui
            .scope(|ui| {
                frame::outline(ui);
                ui.add(field(&mut typed, "filter").hint_text("Type to filter").desired_width(ui.available_width().min(FILTER)))
            })
            .inner;
        if response.changed() {
            self.path = None;
            self.type_filter(&typed);
        }
        // While saving, Enter here goes into the folder found, and is no answer to the Name field.
        entered(ui, &response) && (!self.saving() || self.model.chosen().next().is_some())
    }

    /// The folder shown as buttons, or the path being typed.
    fn location(&mut self, ui: &mut egui::Ui) {
        let Some(path) = &mut self.path else {
            if let Some(folder) = crumbs(ui, &parts(self.model.folder(), &self.roots.home), None, &mut |_, _| {}) {
                self.go(folder);
            }
            return;
        };
        match path.show(ui).1 {
            Some(PathKey::Tab) => {
                let text = path.text.clone();
                self.ask(Req::Complete(text));
            }
            Some(PathKey::Enter) => self.find(),
            None => {}
        }
    }

    /// The file types to choose from, for the left of the button row; nothing if there are none.
    pub fn filter_menu(&mut self, ui: &mut egui::Ui) {
        let labels: Vec<String> = self.model.filters().iter().map(label).collect();
        let Some(shown) = labels.get(self.model.filter()) else { return };
        let font = egui::TextStyle::Button.resolve(ui.style());
        let text = ui.painter().layout_no_wrap(shown.clone(), font, cur().text).size().x;
        let width = (text + ui.spacing().icon_width + 3.0 * GAP).min(ui.available_width());
        ui.spacing_mut().interact_size.y = HEIGHT;
        let mut filter = self.model.filter();
        let combo = egui::ComboBox::from_id_salt("file types").width(width).truncate().selected_text(shown.as_str());
        combo.show_ui(ui, |ui| {
            for (i, label) in labels.iter().enumerate() {
                if ui.selectable_label(i == filter, label).clicked() {
                    filter = i;
                    ui.close(); // chosen with Enter it stays open otherwise
                }
            }
        });
        if filter != self.model.filter() {
            self.model.set_filter(filter);
            self.relisted();
        }
    }
}

/// How many of what Tab found are shown under a path field.
const MOST: usize = 10;

impl PathField {
    /// With the keyboard, and the cursor at the end of `text`.
    pub fn open(ctx: &egui::Context, text: String) -> PathField {
        let end = text.chars().count();
        select_text(ctx, id("path"), end, end);
        ctx.memory_mut(|m| m.request_focus(id("path")));
        PathField { text, ..Default::default() }
    }

    /// What Tab found for `text`: it completed to `full`. Dropped if the text is another by now.
    pub fn completed(&mut self, ctx: &egui::Context, text: &str, full: String, candidates: Vec<String>) {
        if self.text != text {
            return;
        }
        self.candidates = if candidates.len() > 1 { candidates } else { Vec::new() };
        self.text = full;
        (self.on, self.head) = (None, self.text[..self.text.rfind('/').map_or(0, |at| at + 1)].to_owned());
        let end = self.text.chars().count();
        select_text(ctx, id("path"), end, end);
    }

    /// The arrows go through what Tab found, so many on: the one they come to is put into the field after its folder,
    /// so that Enter goes to it and Tab goes on from it. False if Tab found nothing to go through.
    pub fn step(&mut self, ctx: &egui::Context, by: isize) -> bool {
        let shown = self.candidates.len().min(MOST) as isize;
        if shown == 0 {
            return false;
        }
        let on = self.on.map_or(if by < 0 { shown - 1 } else { 0 }, |on| (on as isize + by).rem_euclid(shown)) as usize;
        self.on = Some(on);
        self.text = format!("{}{}", self.head, self.candidates[on]);
        let end = self.text.chars().count();
        select_text(ctx, id("path"), end, end);
        true
    }

    /// The field, as wide as there is room, and under it what Tab found or what is wrong.
    pub fn show(&mut self, ui: &mut egui::Ui) -> (egui::Response, Option<PathKey>) {
        // Tab is for completing here.
        let keys = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
        let response = ui.add(field(&mut self.text, "path").event_filter(keys).desired_width(f32::INFINITY));
        if response.changed() {
            self.error = None;
            self.candidates.clear();
        }
        self.hint(ui, &response);
        let key = if response.has_focus() && ui.input(|i| i.key_pressed(Key::Tab)) {
            Some(PathKey::Tab)
        } else {
            entered(ui, &response).then_some(PathKey::Enter)
        };
        (response, key)
    }

    fn hint(&self, ui: &egui::Ui, field: &egui::Response) {
        if self.error.is_none() && self.candidates.is_empty() {
            return;
        }
        let area = egui::Area::new(id("hint")).order(egui::Order::Foreground).fixed_pos(field.rect.left_bottom() + vec2(0.0, 2.0));
        area.interactable(false).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width((field.rect.width() - 16.0).max(100.0));
                if let Some(error) = &self.error {
                    ui.label(RichText::new(error).color(cur().error));
                    return;
                }
                for (n, name) in self.candidates.iter().take(MOST).enumerate() {
                    // The one the arrows are on.
                    let t = cur();
                    let name = if self.on == Some(n) { RichText::new(name).color(t.on(t.raised, t.strong)).background_color(t.raised) } else { RichText::new(name) };
                    ui.add(egui::Label::new(name).truncate());
                }
                if self.candidates.len() > MOST {
                    ui.label(RichText::new(format!("and {} more", self.candidates.len() - MOST)).color(cur().dim));
                }
            });
        });
    }
}

/// What is done with the arrow behind a crumb: its response, and the crumb's folder.
type Opens<'a> = &'a mut dyn FnMut(&egui::Response, &Path);

/// The folders to a place as buttons, the last ones that fit, and `…` for the one before them.
/// The path of the one clicked. With `opens` the arrows between them are buttons: it is called with
/// each one's response and the folder it stands behind, to show what is in that folder. `each` is called with
/// every button's response and its folder, for what else is done with one.
pub fn crumbs(ui: &mut egui::Ui, parts: &[Place], mut opens: Option<Opens>, each: &mut dyn FnMut(&egui::Response, &Path)) -> Option<PathBuf> {
    let arrow = if opens.is_some() { ARROW_BUTTON } else { ARROW };
    ui.spacing_mut().item_spacing.x = CRUMB_GAP;
    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
    let t = cur();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let width = |name: &str| ui.painter().layout_no_wrap(name.into(), font.clone(), t.text).size().x + 16.0;
    let mut room = ui.available_width() - width("…") - arrow - 2.0 * CRUMB_GAP;
    let fits = |place: &&Place| {
        room -= width(&place.name) + arrow + 2.0 * CRUMB_GAP;
        room >= 0.0
    };
    let shown = parts.iter().rev().take_while(fits).count().max(1);
    let first = parts.len().saturating_sub(shown);
    let mut clicked = None;
    for (i, place) in parts.iter().enumerate().skip(first.saturating_sub(1)) {
        let last = i + 1 == parts.len();
        let name = if i < first { "…" } else { &place.name };
        let ink = if last { t.on(t.surface, t.text) } else { t.subtle };
        let button = Button::new(RichText::new(name).color(ink)).frame_when_inactive(last).min_size(vec2(0.0, HEIGHT)).truncate();
        let button = ui.add(button);
        each(&button, &place.path);
        if button.clicked() {
            clicked = Some(place.path.clone());
        }
        if !last {
            let sense = if opens.is_some() { egui::Sense::click() } else { egui::Sense::hover() };
            let (rect, response) = ui.allocate_exact_size(vec2(arrow, HEIGHT), sense);
            let mut ink = t.dim;
            if let Some(opens) = &mut opens {
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Folders in {}", place.name)));
                if response.hovered() || response.has_focus() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response)) {
                    ui.painter().rect_filled(rect, 4.0, t.surface);
                    ink = t.on(t.surface, t.text);
                }
                opens(&response, &place.path);
            }
            let at = |x, y| rect.center() + vec2(x, y);
            ui.painter().add(Shape::line(vec![at(-1.5, -3.0), at(1.5, 0.0), at(-1.5, 3.0)], Stroke::new(1.2, ink)));
        }
    }
    clicked
}

/// `Pictures (*.png *.jpg)`, unless the name already says so.
pub(super) fn label(filter: &super::Filter) -> String {
    /// A type like `image/*` has a hundred.
    const MOST: usize = 6;
    let patterns = &filter.patterns;
    if patterns.first().is_none_or(|p| p == "*" || filter.name.contains(p.as_str())) {
        return filter.name.clone();
    }
    let more = if patterns.len() > MOST { " …" } else { "" };
    format!("{} ({}{more})", filter.name, patterns[..patterns.len().min(MOST)].join(" ")).trim_start().into()
}
