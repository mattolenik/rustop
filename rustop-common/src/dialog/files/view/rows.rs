//! The folder's entries under their headers, and what can lie over them: an error, the name of a
//! new folder, the question before a file is replaced.

use super::{GAP, PathBuf, Picker, Req, cur, id, modified};
use crate::dialog::files::{Entry, SortKey, size_text};
use crate::dialog::{frame, list};
use egui::{Button, Color32, Key, Painter, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, pos2, vec2};
use std::ffi::OsString;
use std::time::Duration;

/// Left and right of a row's cells, and between them.
const PAD: f32 = 8.0;
const BETWEEN: f32 = 10.0;
const SIZE: f32 = 70.0;
const MODIFIED: f32 = 110.0;
/// An entry's icon, and between it and the name.
const ICON: f32 = 16.0;
/// About the height of the question, which a low window has to show.
const LOW: f32 = 130.0;
/// How long a folder may take before that is said.
const SLOW: Duration = Duration::from_millis(300);

pub(super) fn height(ui: &egui::Ui) -> f32 {
    list::row_height(ui)
}

/// The cells of a row: name, size and modified.
fn columns(row: Rect) -> [Rect; 3] {
    let cell = |from: f32, to: f32| Rect::from_x_y_ranges(from.min(to)..=to, row.y_range());
    let right = row.right() - PAD;
    let modified = right - MODIFIED;
    let size = modified - BETWEEN - SIZE;
    [cell(row.left() + PAD, size - BETWEEN), cell(size, size + SIZE), cell(modified, right)]
}

/// A folder's or a file's painted shape at the left of `name`; what is left of it for the name.
pub fn icon(p: &Painter, name: Rect, dir: bool, ink: Color32) -> Rect {
    icon_in(p, Rect::from_min_size(name.left_center() - vec2(0.0, ICON / 2.0), vec2(ICON, ICON)), dir, ink);
    name.with_min_x((name.left() + ICON + GAP).min(name.right()))
}

/// The same shape as large as `square`.
pub fn icon_in(p: &Painter, square: Rect, dir: bool, ink: Color32) {
    let k = square.width() / ICON;
    let shape = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(square.min + k * vec2(x, y), k * vec2(w, h));
    if dir {
        p.rect_filled(shape(1.0, 3.5, 6.0, 4.0), k, ink);
        p.rect_filled(shape(1.0, 5.5, 14.0, 8.5), k, ink);
    } else {
        p.rect_stroke(shape(2.5, 2.0, 11.0, 12.0), 1.5 * k, Stroke::new(1.2 * k, ink), StrokeKind::Middle);
    }
}

impl Picker {
    /// The answer, if there was one.
    pub(super) fn files_pane(&mut self, ui: &mut egui::Ui) -> Option<Vec<PathBuf>> {
        ui.spacing_mut().item_spacing.y = 0.0;
        let all = ui.max_rect();
        self.headers(ui);
        ui.add_space(3.0);
        self.new_folder_row(ui);
        let asking = self.question.is_some();
        let clicked = ui.add_enabled_ui(!asking, |ui| self.entries(ui)).inner;
        let double_clicked = match clicked {
            Some((name, double)) => self.click(ui, name, double),
            None => {
                if ui.input(|i| i.pointer.any_click()) {
                    self.clicked = None;
                }
                false
            }
        };
        self.notice(ui, all);
        if asking {
            return ui.scope_builder(egui::UiBuilder::new().max_rect(all), |ui| self.replace_question(ui)).inner;
        }
        if double_clicked { self.activate() } else { None }
    }

    fn headers(&mut self, ui: &mut egui::Ui) {
        let sort = self.model.sort();
        let mut by = None;
        ui.scope(|ui| {
            ui.style_mut().text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(11.5));
            let (_, row) = ui.allocate_space(vec2(ui.available_width(), height(ui)));
            let keys = [("Name", SortKey::Name), ("Size", SortKey::Size), ("Modified", SortKey::Modified)];
            for (n, ((name, key), rect)) in keys.into_iter().zip(columns(row)).enumerate() {
                let sorted = (sort.0 == key).then_some(sort.1);
                if list::header(ui, ui.scope_id().with(name), rect, name, sorted, n > 0) {
                    by = Some(key);
                }
            }
            ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, cur().surface));
        });
        if let Some(key) = by {
            self.model.sort_by(key);
            ui.ctx().request_repaint();
        }
    }

    fn new_folder_row(&mut self, ui: &mut egui::Ui) {
        let Some(new) = &mut self.new_folder else { return };
        let (_, row) = ui.allocate_space(vec2(ui.available_width(), frame::BUTTON_HEIGHT));
        let name = icon(ui.painter(), columns(row)[0], true, cur().accent);
        frame::outline(ui);
        let edit = TextEdit::singleline(&mut new.name).id(id("new folder")).hint_text("Name of the new folder").margin(vec2(6.0, 4.0));
        let response = ui.put(name, edit.desired_width(name.width()));
        if response.changed() {
            new.error = None;
        }
        if let Some(error) = &new.error {
            ui.horizontal(|ui| {
                ui.add_space(PAD + ICON + GAP);
                ui.add(egui::Label::new(RichText::new(error).color(cur().error)).wrap());
            });
        }
        ui.add_space(3.0);
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.make_folder();
        }
    }

    /// What went wrong, or what takes long: over the end of the list, so that it moves no row as it
    /// comes and goes.
    fn notice(&mut self, ui: &mut egui::Ui, pane: Rect) {
        let t = cur();
        let (text, ink) = match (&self.message, &self.checking) {
            (Some(message), _) => (message.clone(), t.error),
            (None, Some((_, since))) => match SLOW.checked_sub(since.elapsed()) {
                Some(left) => return ui.ctx().request_repaint_after(left),
                None => (format!("Checking {}…", self.name_text), t.dim),
            },
            _ => return,
        };
        let galley = ui.painter().layout(text, egui::TextStyle::Body.resolve(ui.style()), ink, (pane.width() - 2.0 * PAD).max(0.0));
        let cover = pane.with_min_y((pane.bottom() - galley.size().y - 12.0).max(pane.top()));
        ui.painter().rect_filled(cover, 0.0, t.bg);
        ui.painter().hline(cover.x_range(), cover.top(), Stroke::new(1.0, t.surface));
        // What is under it gets no clicks.
        let response = ui.interact(cover, id("notice"), Sense::CLICK);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, galley.text()));
        ui.painter().galley(cover.min + vec2(PAD, 6.0), galley, ink);
        if response.clicked() {
            self.message = None;
        }
    }

    /// The entry clicked, and whether egui takes that for a double click.
    fn entries(&mut self, ui: &mut egui::Ui) -> Option<(OsString, bool)> {
        let note = |ui: &mut egui::Ui, text: &str, ink| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                ui.add(egui::Label::new(RichText::new(text).color(ink)).wrap());
            });
        };
        if let Some(error) = self.model.error() {
            note(ui, error, cur().error);
            return None;
        }
        if let Some(since) = self.listing {
            match SLOW.checked_sub(since.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => note(ui, "Reading this folder…", cur().dim),
            }
            return None;
        }

        #[cfg(test)]
        let mut drawn = Vec::new();
        let height = height(ui);
        let (mut clicked, mut bookmark) = (None, None);
        let visible = self.model.visible();
        let scroll = std::mem::take(&mut self.scroll).then(|| visible.iter().position(|e| Some(&e.name) == self.cursor.as_ref())).flatten();
        // Each folder keeps its own place.
        let area = egui::ScrollArea::vertical().id_salt(self.model.folder()).auto_shrink(false).min_scrolled_height(0.0);
        area.show_rows(ui, height, visible.len(), |ui, range| {
            let all = ui.max_rect();
            let rect = |n: usize| {
                let top = all.top() + (n as f32 - range.start as f32) * height;
                Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), height))
            };
            if let Some(n) = scroll {
                ui.scroll_to_rect_animation(rect(n), None, egui::style::ScrollAnimation::none());
            }
            for n in range.clone() {
                let entry = visible[n];
                #[cfg(test)]
                drawn.push((entry.name.clone(), rect(n)));
                let response = row(ui, rect(n), entry, self.model.is_selected(&entry.name));
                if response.clicked() {
                    clicked = Some((entry.name.clone(), response.double_clicked()));
                }
                if entry.dir {
                    response.context_menu(|ui| {
                        if ui.button("Add to bookmarks").clicked() {
                            bookmark = Some(self.model.folder().join(&entry.name));
                            ui.close();
                        }
                    });
                }
            }
        });
        #[cfg(test)]
        (self.drawn = drawn);
        if let Some(folder) = bookmark {
            self.ask(Req::Bookmark { folder, add: true });
        }
        clicked
    }

    /// Whether the click opens or accepts what it was on.
    fn click(&mut self, ui: &egui::Ui, name: OsString, double: bool) -> bool {
        // To egui two quick clicks on one spot, whatever has moved there in between.
        let same = self.clicked.replace(name.clone()).is_some_and(|before| before == name);
        let modifiers = ui.input(|i| i.modifiers);
        let plain = !modifiers.command && !modifiers.shift;
        self.path = None;
        self.pick(&name, modifiers.command, modifiers.shift);
        self.scroll = false; // else a row half in view moves away from a second click
        ui.ctx().request_repaint(); // the preview and the name are drawn before the list
        double && same && plain
    }

    /// Over the list; the answer if it is Replace.
    fn replace_question(&mut self, ui: &mut egui::Ui) -> Option<Vec<PathBuf>> {
        let path = self.question.clone()?;
        let t = cur();
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, t.bg.gamma_multiply(0.8));
        // Whatever is under it gets no clicks.
        ui.interact(all, id("question"), Sense::CLICK);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let width = (all.width() - 40.0).clamp(0.0, 360.0);
        let top: Pos2 = pos2(all.center().x - width / 2.0, all.top() + (all.height() - LOW).max(0.0) * 0.25);
        let mut answer = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_max(top, all.max).with_max_x(top.x + width)), |ui| {
            egui::Frame::new().fill(t.bg).stroke(Stroke::new(1.0, t.raised)).corner_radius(8).inner_margin(14).show(ui, |ui| {
                ui.add(egui::Label::new(format!("Replace {name}?")).wrap());
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new("There is a file with this name already. Its content will be lost.").color(t.subtle)).wrap());
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    ui.add_space((ui.available_width() - 2.0 * 80.0 - GAP).max(0.0));
                    let button = |text| Button::new(text).min_size(vec2(80.0, frame::BUTTON_HEIGHT));
                    let cancel = ui.add(button("Cancel"));
                    if ui.memory(|m| m.focused().is_none()) {
                        cancel.request_focus();
                    }
                    if cancel.clicked() {
                        self.question = None;
                    }
                    if ui.add(button("Replace")).clicked() {
                        answer = Some(vec![path.clone()]);
                    }
                });
            });
        });
        answer
    }
}

fn row(ui: &egui::Ui, rect: Rect, entry: &Entry, selected: bool) -> egui::Response {
    // Not focusable: the arrow keys go through the rows, Tab past them.
    let response = ui.interact(rect, ui.scope_id().with(&entry.name), Sense::CLICK);
    let t = cur();
    let fill = if selected { t.raised } else if response.hovered() { t.surface } else { t.bg };
    ui.painter().rect_filled(rect, 5.0, fill);
    let name = entry.name.to_string_lossy();
    let (size, date) = (size_text(entry), modified(entry));
    let [first, second, third] = columns(rect);
    let ink = if entry.dir { t.accent } else if selected { t.text } else { t.subtle };
    let first = icon(ui.painter(), first, entry.dir, t.on(fill, ink));
    let (_, elided) = list::cell(ui, first, &name, t.on(fill, t.text), false);
    // Room to the left for `20000 items`.
    list::cell(ui, second.with_min_x(second.left() - 2.0 * BETWEEN), &size, t.on(fill, t.subtle), true);
    list::cell(ui, third, &date, t.on(fill, t.subtle), true);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, format!("{name}, {size}, {date}")));
    if elided && response.hover_pos().is_some_and(|p| first.contains(p)) { response.on_hover_text(name) } else { response }
}
