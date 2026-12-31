//! The list view: a table of the pane's entries, a line each.

use std::path::PathBuf;
use std::time::SystemTime;

use eframe::egui::{self, Rect, ScrollArea, Stroke, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{bytes_text, date_text, icon, items_text, unix_seconds};
use rustop_common::dialog::list::{cell, header, row_height};

use super::items::{self, Area, Drawn};
use crate::cmd::Cmd;
use crate::entry::{Entry, Kind};
use crate::order::SortKey;
use crate::pane::{Pane, Row, Scroll};

/// Left and right of a row's cells, and between them.
const PAD: f32 = 8.0;
const BETWEEN: f32 = 12.0;
/// The name's cell has what the others leave, within these: in a window too narrow the last cells
/// are cut off, and in a wide one they stay near the names.
const NAME: std::ops::RangeInclusive<f32> = 150.0..=560.0;
/// Room for `200000 items`.
const SIZE: f32 = 86.0;
const MODIFIED: f32 = 104.0;
const KIND: f32 = 110.0;

const COLUMNS: [(&str, SortKey, bool); 4] = [("Name", SortKey::Name, false), ("Size", SortKey::Size, true), ("Modified", SortKey::Modified, false), ("Kind", SortKey::Kind, false)];

/// The cells of a row: name, size, modified and kind.
fn columns(row: Rect) -> [Rect; 4] {
    let name = (row.width() - 2.0 * PAD - SIZE - MODIFIED - KIND - 3.0 * BETWEEN).clamp(*NAME.start(), *NAME.end());
    let mut left = row.left() + PAD;
    [name, SIZE, MODIFIED, KIND].map(|width| {
        let cell = Rect::from_x_y_ranges(left..=left + width, row.y_range());
        left += width + BETWEEN;
        cell
    })
}

/// Draws the entries under their headers, and scrolls as `Pane::scroll` says; `keys`: the pane has the
/// keyboard. What is done to them is
/// `items::interact`'s; whatever is for the window to do goes to `cmds`. The answer is the folders
/// in view, which are the ones to count.
pub fn show(ui: &mut egui::Ui, pane: &mut Pane, keys: bool, cmds: &mut Vec<Cmd>) -> Vec<PathBuf> {
    ui.spacing_mut().item_spacing.y = 0.0;
    headers(ui, pane, cmds);
    ui.add_space(3.0);

    let t = cur();
    let height = row_height(ui);
    let now = unix_seconds(SystemTime::now());
    let id = ui.scope_id().with("items");
    let space = ui.available_rect_before_wrap();
    let to = std::mem::replace(&mut pane.scroll, Scroll::Stay);
    let mut folders = Vec::new();
    let mut area = ScrollArea::vertical().auto_shrink(false);
    if to == Scroll::Top {
        area = area.vertical_scroll_offset(0.0);
    }
    area.show_rows(ui, height, pane.rows().len(), |ui, range| {
        let all = ui.max_rect();
        let rect = |n: usize| Rect::from_min_size(pos2(all.left(), all.top() + (n as f32 - range.start as f32) * height), vec2(all.width(), height));
        if to == Scroll::Focus
            && let Some(n) = pane.focused().and_then(|i| pane.rows().iter().position(|row| *row == Row::Item(i)))
        {
            ui.scroll_to_rect_animation(rect(n), None, egui::style::ScrollAnimation::none());
        }
        let mut drawn = Vec::new();
        for n in range.clone() {
            let i = match &pane.rows()[n] {
                Row::Header(title) => {
                    cell(ui, rect(n).shrink2(vec2(PAD, 0.0)), title, t.dim, false);
                    continue;
                }
                Row::Item(i) => *i,
            };
            let e = &pane.entries()[i];
            let size = match e.kind {
                Kind::Folder => pane.items(&e.path).map(items_text).unwrap_or_default(),
                Kind::File => bytes_text(e.size),
                Kind::Special => String::new(),
            };
            if e.kind == Kind::Folder {
                folders.push(e.path.clone());
            }
            let date = e.modified.map(|at| date_text(unix_seconds(at), now)).unwrap_or_default();
            let kind = pane.kind(e);
            let hit = row(ui, rect(n), items::id(id, e), e, pane.is_selected(i), [&size, &date, &kind]);
            drawn.push(Drawn { index: i, rect: rect(n), hit, label: format!("{}, {size}, {date}, {kind}", e.name.to_string_lossy()) });
        }
        let area = Area { id, rect: space, origin: rect(0).min, columns: 1, page: (space.height() / height) as usize, keys };
        cmds.extend(items::interact(ui, &area, &drawn, pane));
    });
    folders
}

fn headers(ui: &mut egui::Ui, pane: &Pane, cmds: &mut Vec<Cmd>) {
    let sort = pane.sort();
    ui.scope(|ui| {
        ui.style_mut().text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(11.5));
        let (_, row) = ui.allocate_space(vec2(ui.available_width(), row_height(ui)));
        for ((name, key, at_right), rect) in COLUMNS.into_iter().zip(columns(row)) {
            let sorted = (sort.key == key).then_some(sort.descending);
            if header(ui, ui.scope_id().with(name), rect, name, sorted, at_right) {
                cmds.push(Cmd::SortBy(key));
            }
        }
        ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, cur().surface));
    });
}

/// Paints one entry in `rect`, with the texts of its other cells. The answer is what selects it:
/// only the icon and the name, the rest of a row is empty space.
fn row(ui: &egui::Ui, rect: Rect, id: egui::Id, e: &Entry, selected: bool, [size, date, kind]: [&str; 3]) -> Rect {
    let t = cur();
    // How wide the name is, is known once it is laid out, so the row is filled as the pointer was
    // in the frame before.
    let before = ui.ctx().read_response(id);
    let hovered = before.as_ref().is_some_and(|r| r.hovered());
    let fill = if selected { t.raised } else if hovered { t.surface } else { t.bg };
    if fill != t.bg {
        ui.painter().rect_filled(rect, 5.0, fill);
    }
    let folder = e.kind == Kind::Folder;
    let name = e.name.to_string_lossy();
    let [first, second, third, fourth] = columns(rect);
    let ink = if folder { t.accent } else if selected { t.text } else { t.subtle };
    let text = icon(ui.painter(), first, folder, t.on(fill, ink));
    let (drawn, elided) = cell(ui, text, &name, t.on(fill, t.text), false);
    cell(ui, second, size, t.on(fill, t.subtle), true);
    cell(ui, third, date, t.on(fill, t.subtle), false);
    cell(ui, fourth, kind, t.on(fill, t.subtle), false);
    if elided && let Some(response) = before {
        response.on_hover_text(name);
    }
    Rect::from_x_y_ranges(first.left()..=drawn.right(), rect.y_range())
}
