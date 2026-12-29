//! A list of rows in columns, with a filter field, sorting, and check, radio or plain selection.

use super::{frame, picture};
use crate::cur;
use egui::{Align2, Color32, ColorImage, Id, Key, Modifiers, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle, pos2, vec2};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Left and right of a row's cells.
const PAD: f32 = 8.0;
/// A check box or radio mark, and between it and the first cell.
const MARK: f32 = 14.0;
const GAP: f32 = 9.0;
/// A picture's sides; `GAP` is after it too.
const PICTURE: f32 = 22.0;
/// Between two columns.
const COLUMN_GAP: f32 = 16.0;
/// The sort arrow beside a header.
const ARROW: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    One,
    Many,
    Check,
    Radio,
}

struct Edit {
    row: usize,
    column: usize,
    /// The cell as it was, for Escape.
    old: String,
    /// Its field has yet to be drawn for the first time.
    new: bool,
}

/// A picture's path and pixels a side.
type Asked = (String, u32);
type Loaded = (Asked, ColorImage);

/// The rows' pictures, loaded one after the other on a thread.
#[derive(Default)]
struct Pictures {
    /// None: not loaded yet, or it can't be.
    known: HashMap<Asked, Option<TextureHandle>>,
    worker: Option<(Sender<Asked>, Receiver<Loaded>)>,
}

impl Pictures {
    /// Asks for the picture the first time.
    fn get(&mut self, ctx: &egui::Context, path: &str) -> Option<&TextureHandle> {
        let key = (path.to_string(), (PICTURE * ctx.pixels_per_point()).ceil() as u32);
        if !self.known.contains_key(&key) {
            let (jobs, _) = self.worker.get_or_insert_with(|| load(ctx.clone()));
            let _ = jobs.send(key.clone());
            self.known.insert(key.clone(), None);
        }
        self.known[&key].as_ref()
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some((_, loaded)) = &self.worker else { return };
        for (key, image) in loaded.try_iter() {
            self.known.insert(key, Some(ctx.load_texture("row", image, egui::TextureOptions::LINEAR)));
        }
    }
}

/// The thread for `Pictures`. It ends with the list.
fn load(ctx: egui::Context) -> (Sender<Asked>, Receiver<Loaded>) {
    let (jobs, asked) = channel::<Asked>();
    let (tx, loaded) = channel();
    std::thread::spawn(move || {
        for key in asked {
            // A file that makes a decoder panic must not cost the others their pictures.
            if let Ok(Ok(image)) = std::panic::catch_unwind(|| picture::load(Path::new(&key.0), key.1)) {
                let _ = tx.send((key, image));
                ctx.request_repaint();
            }
        }
    });
    (jobs, loaded)
}

pub struct List {
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    /// Per row: how many cells it was given; the others are empty.
    given: Vec<usize>,
    select: Select,
    /// Per row: checked, or selected in One and Many.
    marks: Vec<bool>,
    header: bool,
    hidden: Vec<usize>,
    editable: bool,
    /// Column 0 holds their paths.
    pictures: Option<Box<Pictures>>,
    filter: String,
    /// The column, and whether it is descending.
    sort: Option<(usize, bool)>,
    /// The row the arrow keys move from, and the one Shift selects from.
    cursor: Option<usize>,
    anchor: Option<usize>,
    /// What `visible` answers, and per column the row with the longest cell, unless `stale`.
    shown: Vec<usize>,
    longest: Vec<usize>,
    stale: bool,
    /// The filter was typed in last, so a space belongs to it.
    typing: bool,
    /// Bring the cursor into view.
    scroll: bool,
    entered: bool,
    edit: Option<Edit>,
    #[cfg(test)]
    drawn: Vec<(usize, Rect)>,
}

impl List {
    /// `rows` hold only the cells to show. `checked.len() == rows.len()` for Check and Radio, else empty.
    pub fn new(columns: Vec<String>, mut rows: Vec<Vec<String>>, select: Select, checked: Vec<bool>) -> List {
        let given = rows.iter().map(Vec::len).collect();
        for row in &mut rows {
            pad(row, columns.len());
        }
        let mut marks = if boxes(select) { checked } else { Vec::new() };
        marks.resize(rows.len(), false);
        let last = marks.iter().rposition(|m| *m).filter(|_| select == Select::Radio);
        if let Some(last) = last {
            marks[..last].fill(false);
        }
        List {
            columns,
            rows,
            given,
            select,
            marks,
            header: true,
            hidden: Vec::new(),
            editable: false,
            pictures: None,
            filter: String::new(),
            sort: None,
            cursor: last,
            anchor: None,
            shown: Vec::new(),
            longest: Vec::new(),
            stale: true,
            typing: false,
            scroll: last.is_some(),
            entered: false,
            edit: None,
            #[cfg(test)]
            drawn: Vec::new(),
        }
    }

    pub fn header(mut self, show: bool) -> List {
        self.header = show;
        self
    }

    pub fn hide(mut self, columns: Vec<usize>) -> List {
        self.hidden = columns;
        self.stale = true;
        self
    }

    /// A double click edits the cell under it instead of activating the row, and F2 the first
    /// cell of the row under the cursor. Escape puts the old text back.
    pub fn editable(mut self, yes: bool) -> List {
        self.editable = yes;
        self
    }

    /// Column 0 holds a picture file's path. Unless it is hidden, the picture is drawn in front of
    /// the other columns.
    pub fn pictures(mut self, yes: bool) -> List {
        self.pictures = yes.then(Default::default);
        self.stale = true;
        self
    }

    /// Selects the row, in Check and Radio only puts the cursor on it, and scrolls to it.
    pub fn select_row(&mut self, row: usize) {
        if row >= self.rows.len() {
            return;
        }
        if boxes(self.select) {
            self.cursor = Some(row);
            self.scroll = true;
        } else {
            self.pick(row, false, false);
        }
    }

    pub fn push(&mut self, mut row: Vec<String>, checked: bool) {
        self.given.push(row.len());
        pad(&mut row, self.columns.len());
        let checked = checked && boxes(self.select);
        if checked && self.select == Select::Radio {
            self.marks.fill(false);
            self.cursor = Some(self.rows.len());
            self.scroll = true;
        }
        self.rows.push(row);
        self.marks.push(checked);
        self.stale = true;
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = text.into();
        self.typing = false;
        self.stale = true;
    }

    /// Again on the same column: the other direction.
    pub fn sort_by(&mut self, column: usize) {
        if column < self.columns.len() {
            self.sort = Some((column, self.sort == Some((column, false))));
            self.stale = true;
        }
    }

    /// Row indexes after the filter (case-insensitive substring of any shown cell) and the sort.
    pub fn visible(&self) -> Vec<usize> {
        if self.stale { self.arrange() } else { self.shown.clone() }
    }

    /// The answer. Check and Radio: every checked row, in the original order, filtered out or not.
    /// One and Many: the selected rows that are visible, in the order shown.
    pub fn chosen(&self) -> Vec<usize> {
        let mut rows = if boxes(self.select) { (0..self.rows.len()).collect() } else { self.visible() };
        rows.retain(|&i| self.marks[i]);
        rows
    }

    /// As it is now, after edits.
    pub fn row(&self, i: usize) -> &[String] {
        &self.rows[i]
    }

    /// The same without the cells the row was not given.
    pub fn given(&self, i: usize) -> &[String] {
        &self.rows[i][..self.given[i]]
    }

    /// Escape would clear the filter or end an edit. Ask before `show`, which does it.
    pub fn wants_escape(&self) -> bool {
        self.edit.is_some() || !self.filter.is_empty()
    }

    /// Enter was pressed in the last `show` while the list had the focus, whether or not that
    /// activated a row.
    pub fn entered(&self) -> bool {
        self.entered
    }

    /// Draws the filter field, the header and the rows in all the room there is. True when a row
    /// was activated: Enter or a double click, in One and Many. The filter field takes the focus
    /// whenever no widget has it. Two lists in one window need a `push_id` each.
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let field = ui.scope_id().with("filter");
        self.refresh();
        self.keys(ui, field);
        self.filter_field(ui, field);
        self.refresh();
        if let Some(pictures) = &mut self.pictures {
            pictures.receive(ui.ctx());
        }

        let columns = self.layout(ui);
        if self.header {
            self.header_row(ui, &columns);
        }
        let double_clicked = self.rows_area(ui, &columns);

        if self.edit.is_none() && ui.memory(|m| m.focused().is_none()) {
            ui.memory_mut(|m| m.request_focus(field));
            ui.ctx().request_repaint(); // the field gets the keys from its next frame on
        }
        double_clicked || (self.entered && !boxes(self.select) && !self.chosen().is_empty())
    }

    /// Whether each row has a picture, or room for one.
    fn illustrated(&self) -> bool {
        self.pictures.is_some() && !self.columns.is_empty() && !self.hidden.contains(&0)
    }

    /// Those with text.
    fn shown_columns(&self) -> Vec<usize> {
        (usize::from(self.pictures.is_some())..self.columns.len()).filter(|c| !self.hidden.contains(c)).collect()
    }

    fn arrange(&self) -> Vec<usize> {
        let columns = self.shown_columns();
        let filter = self.filter.to_lowercase();
        let matches = |row: &[String]| filter.is_empty() || columns.iter().any(|&c| row[c].to_lowercase().contains(&filter));
        let shown = (0..self.rows.len()).filter(|&i| matches(&self.rows[i]));
        let Some((column, descending)) = self.sort else { return shown.collect() };

        let cell = |i: usize| self.rows[i][column].trim();
        let number = |i: usize| cell(i).parse::<f64>().ok().filter(|n| n.is_finite());
        let numeric = (0..self.rows.len()).all(|i| cell(i).is_empty() || number(i).is_some());
        let key = |i| if numeric { (number(i), String::new()) } else { (None, cell(i).to_lowercase()) };
        let mut keyed: Vec<_> = shown.map(|i| (key(i), i)).collect();
        keyed.sort_by(|(a, _), (b, _)| {
            let (a, b) = if descending { (b, a) } else { (a, b) };
            a.partial_cmp(b).unwrap_or(Ordering::Equal)
        });
        keyed.into_iter().map(|(_, i)| i).collect()
    }

    fn refresh(&mut self) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        self.shown = self.arrange();
        let length = |c: usize, i: usize| self.rows[i][c].chars().count();
        self.longest = (0..self.columns.len()).map(|c| (0..self.rows.len()).max_by_key(|&i| length(c, i)).unwrap_or(0)).collect();
        // A cursor that was filtered out goes to the first match, so that Enter or Space acts on it.
        if let Some(&first) = self.shown.first()
            && self.cursor.is_none_or(|c| !self.shown.contains(&c))
            && (boxes(self.select) || (self.select == Select::One && !self.filter.is_empty()))
        {
            if boxes(self.select) {
                self.cursor = Some(first);
            } else {
                self.select_row(first);
            }
        }
    }

    /// What a click on a row does.
    fn pick(&mut self, row: usize, ctrl: bool, shift: bool) {
        let place = |row| self.shown.iter().position(|&i| i == row);
        match self.select {
            Select::Check => self.marks[row] ^= true,
            Select::Many if shift => {
                let to = place(row);
                let from = self.anchor.and_then(place).or(to);
                self.marks.fill(false);
                if let (Some(from), Some(to)) = (from, to) {
                    for &i in &self.shown[from.min(to)..=from.max(to)] {
                        self.marks[i] = true;
                    }
                }
            }
            Select::Many if ctrl => self.marks[row] ^= true,
            _ => {
                self.marks.fill(false);
                self.marks[row] = true;
            }
        }
        if !shift || self.anchor.is_none() {
            self.anchor = Some(row);
        }
        self.cursor = Some(row);
        self.scroll = true;
    }

    /// Moves the cursor, and in One and Many the selection with it.
    fn step(&mut self, by: isize, shift: bool) {
        let Some(last) = self.shown.len().checked_sub(1) else { return };
        let now = self.cursor.and_then(|c| self.shown.iter().position(|&i| i == c));
        let next = match now {
            Some(now) => now.saturating_add_signed(by).min(last),
            None if by > 0 => 0,
            None => last,
        };
        let row = self.shown[next];
        if boxes(self.select) {
            self.select_row(row);
        } else {
            self.pick(row, false, shift);
        }
    }

    fn start_edit(&mut self, row: usize, column: usize) {
        if self.editable && column < self.given[row] {
            self.edit = Some(Edit { row, column, old: self.rows[row][column].clone(), new: true });
        }
    }

    /// The keys that are not the filter field's, taken before it sees them.
    fn keys(&mut self, ui: &egui::Ui, field: Id) {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            if let Some(edit) = self.edit.take() {
                self.rows[edit.row][edit.column] = edit.old;
                self.stale = true;
            } else if !self.filter.is_empty() {
                self.set_filter("");
                self.scroll = true;
            }
        }
        if self.edit.is_some() || !ui.memory(|m| m.has_focus(field)) {
            return;
        }
        let modifiers = ui.input(|i| i.modifiers);
        if modifiers.alt || modifiers.command {
            return;
        }
        let presses = |key| ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key)) as isize;
        let page = ((ui.available_height() / row_height(ui)) as isize - 3).max(1);
        let by = presses(Key::ArrowDown) - presses(Key::ArrowUp) + page * (presses(Key::PageDown) - presses(Key::PageUp));
        if by != 0 {
            self.step(by, modifiers.shift);
            self.typing = false;
        }
        let Some(cursor) = self.cursor.filter(|c| self.shown.contains(c)) else { return };
        if boxes(self.select) && !self.typing {
            let spaces = presses(Key::Space);
            ui.input_mut(|i| i.events.retain(|e| spaces == 0 || !matches!(e, egui::Event::Text(t) if t == " ")));
            for _ in 0..spaces {
                self.pick(cursor, false, false);
            }
        }
        if presses(Key::F2) > 0
            && let Some(column) = self.shown_columns().first().copied()
        {
            self.start_edit(cursor, column);
            self.scroll = true;
        }
    }

    fn filter_field(&mut self, ui: &mut egui::Ui, id: Id) {
        let response = ui
            .scope(|ui| {
                frame::outline(ui);
                ui.add(egui::TextEdit::singleline(&mut self.filter).id(id).hint_text("Type to filter").margin(vec2(8.0, 5.0)).desired_width(f32::INFINITY))
            })
            .inner;
        if response.changed() {
            self.stale = true;
            self.scroll = true;
            self.typing = !self.filter.is_empty();
        }
        self.entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(2.0);
    }

    /// Where a row's text begins, counted from its left edge.
    fn text_left(&self) -> f32 {
        let mark = if boxes(self.select) { MARK + GAP } else { 0.0 };
        PAD + mark + if self.illustrated() { PICTURE + GAP } else { 0.0 }
    }

    /// The shown columns with their left and right edges, counted from a row's left edge.
    fn layout(&self, ui: &egui::Ui) -> Vec<(usize, f32, f32)> {
        let columns = self.shown_columns();
        let width = |text: &str| ui.painter().layout_no_wrap(start(text), font(ui), Color32::WHITE).size().x;
        let natural: Vec<f32> = columns
            .iter()
            .map(|&c| {
                let cells = self.rows.get(self.longest[c]).map_or(0.0, |row| width(&row[c]));
                if self.header { cells.max(width(&self.columns[c]) + ARROW) } else { cells }.ceil()
            })
            .collect();
        let mut left = self.text_left();
        let gaps = COLUMN_GAP * columns.len().saturating_sub(1) as f32;
        let widths = fit(&natural, ui.available_width() - left - PAD - gaps);
        let place = |(&column, width)| {
            let from = left;
            left += width + COLUMN_GAP;
            (column, from, from + width)
        };
        columns.iter().zip(widths).map(place).collect()
    }

    fn header_row(&mut self, ui: &mut egui::Ui, columns: &[(usize, f32, f32)]) {
        let (_, row) = ui.allocate_space(vec2(ui.available_width(), row_height(ui) - 4.0));
        for (n, &(column, left, right)) in columns.iter().enumerate() {
            let rect = Rect::from_x_y_ranges(row.left() + left..=row.left() + right, row.y_range());
            let sorted = self.sort.filter(|(c, _)| *c == column).map(|(_, descending)| descending);
            if header(ui, ui.scope_id().with(("header", column)), rect, &self.columns[column], sorted, n > 0) {
                self.sort_by(column);
                ui.ctx().request_repaint();
            }
        }
    }

    /// True on a double click that activates a row.
    fn rows_area(&mut self, ui: &mut egui::Ui, columns: &[(usize, f32, f32)]) -> bool {
        #[cfg(test)]
        self.drawn.clear();
        let height = row_height(ui);
        let editing = self.edit.as_ref().is_some_and(|e| !e.new);
        let mut edited = false;
        let mut activated = false;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().scroll.fade.strength = 0.0; // it dims a selected row at the edge
            let area = egui::ScrollArea::vertical().id_salt("rows").auto_shrink(false).min_scrolled_height(0.0);
            area.show_rows(ui, height, self.shown.len(), |ui, range| {
                let all = ui.max_rect();
                let rect = |n: usize| {
                    let top = all.top() + (n as f32 - range.start as f32) * height;
                    Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), height))
                };
                if std::mem::take(&mut self.scroll)
                    && let Some(n) = self.cursor.and_then(|c| self.shown.iter().position(|&i| i == c))
                {
                    ui.scroll_to_rect_animation(rect(n), None, egui::style::ScrollAnimation::none());
                }
                for n in range.clone() {
                    let row = self.shown[n];
                    edited |= self.edit.as_ref().is_some_and(|e| e.row == row);
                    activated |= self.draw_row(ui, row, rect(n), columns);
                }
            });
        });
        if editing && !edited {
            // Scrolled out of view, or gone from the rows shown.
            self.edit = None;
            self.stale = true;
        }
        activated
    }

    /// True on a double click that activates it.
    fn draw_row(&mut self, ui: &mut egui::Ui, row: usize, rect: Rect, columns: &[(usize, f32, f32)]) -> bool {
        #[cfg(test)]
        self.drawn.push((row, rect));
        // Not focusable: the arrow keys go through the rows, Tab past them.
        let response = ui.interact(rect, ui.scope_id().with(row), Sense::CLICK);
        let modifiers = ui.input(|i| i.modifiers);
        let mut activated = false;
        if response.clicked() {
            self.pick(row, modifiers.command, modifiers.shift);
            self.scroll = false; // else a row half in view moves away from a second click
            self.typing = false;
        }
        if response.double_clicked() {
            if self.editable {
                let x = response.interact_pointer_pos().map_or(0.0, |p| p.x - rect.left());
                if let Some(&(column, ..)) = columns.iter().find(|&&(_, left, right)| (left..=right).contains(&x)) {
                    self.start_edit(row, column);
                }
            } else {
                activated = !boxes(self.select) && !modifiers.command && !modifiers.shift;
            }
        }

        let t = cur();
        let marked = self.marks[row];
        let lit = if boxes(self.select) { self.cursor == Some(row) } else { marked };
        let fill = if lit { t.raised } else if response.hovered() { t.surface } else { t.bg };
        ui.painter().rect_filled(rect, 4.0, fill);
        if boxes(self.select) {
            let at = Rect::from_center_size(pos2(rect.left() + PAD + MARK / 2.0, rect.center().y), vec2(MARK, MARK));
            mark(ui.painter(), at, self.select, marked, t.on(fill, t.dim));
        }
        let illustrated = self.illustrated();
        let center = pos2(rect.left() + self.text_left() - GAP - PICTURE / 2.0, rect.center().y);
        if illustrated
            && let Some(pictures) = &mut self.pictures
            && let Some(texture) = pictures.get(ui.ctx(), &self.rows[row][0])
        {
            let size = texture.resolution_vec2();
            let at = Rect::from_center_size(center, size * (PICTURE / size.max_elem()));
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), at, whole, Color32::WHITE);
        }
        response.widget_info(|| {
            let role = match self.select {
                Select::Check => egui::Role::CheckBox,
                Select::Radio => egui::Role::RadioButton,
                _ => egui::Role::Button,
            };
            let mut cells: Vec<&str> = columns.iter().map(|&(c, ..)| self.rows[row][c].as_str()).collect();
            if cells.is_empty() && illustrated {
                cells.push(&self.rows[row][0]); // nothing else tells the rows apart
            }
            egui::WidgetInfo::selected(role, true, marked, cells.join(", "))
        });

        let mut cut = None;
        for (n, &(column, left, right)) in columns.iter().enumerate() {
            let at = Rect::from_x_y_ranges(rect.left() + left..=rect.left() + right, rect.y_range());
            if let Some(edit) = self.edit.as_mut().filter(|e| (e.row, e.column) == (row, column)) {
                let field = egui::TextEdit::singleline(&mut self.rows[row][column]).id(ui.scope_id().with("edit")).margin(vec2(4.0, 3.0));
                let response = ui.put(at.expand2(vec2(4.0, -1.5)), field);
                if std::mem::take(&mut edit.new) {
                    response.request_focus();
                    ui.ctx().request_repaint();
                } else if !response.has_focus() {
                    self.edit = None;
                    self.stale = true;
                    ui.ctx().request_repaint();
                }
                continue;
            }
            let color = if n == 0 { t.on(fill, t.text) } else { t.on(fill, t.dim) };
            let (_, elided) = cell(ui, at, &self.rows[row][column], color, n > 0);
            if elided && response.hover_pos().is_some_and(|p| at.contains(p)) {
                cut = Some(column);
            }
        }
        if let Some(column) = cut {
            response.on_hover_text(&self.rows[row][column]);
        }
        activated
    }
}

fn boxes(select: Select) -> bool {
    matches!(select, Select::Check | Select::Radio)
}

fn pad(row: &mut Vec<String>, columns: usize) {
    if row.len() < columns {
        row.resize(columns, String::new());
    }
}

fn font(ui: &egui::Ui) -> egui::FontId {
    egui::TextStyle::Body.resolve(ui.style())
}

pub(super) fn row_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Body).ceil() + 9.0
}

/// As much of a cell as can be shown: laying out a very long one takes long.
fn start(text: &str) -> String {
    text.chars().take(500).collect()
}

/// What each column gets of `room`: what it needs, and the first the rest too. If they don't fit,
/// the widest are cut to one width.
fn fit(natural: &[f32], room: f32) -> Vec<f32> {
    let spare = room - natural.iter().sum::<f32>();
    let mut widths = natural.to_vec();
    if spare >= 0.0 {
        if let Some(first) = widths.first_mut() {
            *first += spare;
        }
        return widths;
    }
    widths.sort_by(f32::total_cmp);
    let mut left = room.max(0.0);
    let mut most = 0.0;
    for (n, width) in widths.iter().enumerate() {
        most = left / (widths.len() - n) as f32;
        if *width > most {
            break;
        }
        left -= width;
    }
    natural.iter().map(|w| w.min(most)).collect()
}

/// A column's title, with an arrow if the rows are sorted by it: `Some(true)` is descending. True
/// when it was clicked.
pub(super) fn header(ui: &egui::Ui, id: Id, rect: Rect, name: &str, sorted: Option<bool>, at_right: bool) -> bool {
    let t = cur();
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let color = if response.hovered() || response.has_focus() { t.text } else { t.dim };
    let mut text = rect;
    if let Some(descending) = sorted {
        text.max.x -= ARROW;
        let (drawn, _) = cell(ui, text, name, color, at_right);
        let at = pos2(drawn.right() + ARROW / 2.0 + 1.0, rect.center().y);
        let up = if descending { -1.0 } else { 1.0 };
        let corners = vec![at + vec2(-3.5, 2.0 * up), at + vec2(3.5, 2.0 * up), at + vec2(0.0, -2.5 * up)];
        ui.painter().add(Shape::convex_polygon(corners, color, Stroke::NONE));
    } else {
        cell(ui, text, name, color, at_right);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand2(vec2(4.0, 0.0)), 4.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    response.clicked()
}

/// One line of text in `rect`, at its left or right. Where it is, and whether it was cut off.
pub(super) fn cell(ui: &egui::Ui, rect: Rect, text: &str, color: Color32, right: bool) -> (Rect, bool) {
    let mut job = egui::text::LayoutJob::simple_singleline(start(text), font(ui), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let at = if right { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }.align_size_within_rect(galley.size(), rect);
    let elided = galley.elided;
    ui.painter().galley(at.min, galley, color);
    (at, elided)
}

/// A check box or a radio mark.
fn mark(p: &egui::Painter, r: Rect, select: Select, on: bool, outline: Color32) {
    let t = cur();
    let (fill, line) = if on { (t.accent, t.accent) } else { (t.surface, outline) };
    let radius = if select == Select::Radio { r.width() / 2.0 } else { 3.0 };
    p.rect(r, radius, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    if !on {
        return;
    }
    if select == Select::Radio {
        p.circle_filled(r.center(), 3.0, t.bg);
    } else {
        let g = |x, y| r.min + vec2(x, y);
        p.add(Shape::line(vec![g(3.5, 7.0), g(6.0, 9.5), g(10.5, 4.5)], Stroke::new(1.6, t.bg)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, pos2};

    fn rows(n: &[&[&str]]) -> Vec<Vec<String>> {
        n.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect()
    }

    #[test]
    fn filter_and_sort() {
        let mut l = List::new(vec!["Name".into(), "N".into()], rows(&[&["pear", "10"], &["Apple", "9"], &["fig", "100"]]), Select::One, vec![]);
        assert_eq!(l.visible(), [0, 1, 2]);
        l.sort_by(0);
        assert_eq!(l.visible(), [1, 2, 0]); // case-insensitive
        l.sort_by(1);
        assert_eq!(l.visible(), [1, 0, 2]); // as numbers
        l.sort_by(1);
        assert_eq!(l.visible(), [2, 0, 1]);
        l.set_filter("P");
        assert_eq!(l.visible(), [0, 1]);
    }

    #[test]
    fn checked_rows_are_answered_even_when_filtered_out() {
        let mut l = List::new(vec!["x".into()], rows(&[&["a"], &["b"], &["c"]]), Select::Check, vec![true, false, true]);
        l.set_filter("b");
        assert_eq!(l.chosen(), [0, 2]);
    }

    #[test]
    fn a_plain_list_answers_only_what_is_shown() {
        let mut l = List::new(vec!["x".into()], rows(&[&["a"], &["b"]]), Select::One, vec![]);
        assert!(l.chosen().is_empty());
        l.select_row(1);
        assert_eq!(l.chosen(), [1]);
        l.set_filter("a");
        assert!(l.chosen().is_empty());
    }

    #[test]
    fn radio_keeps_one_mark() {
        let mut l = List::new(vec!["x".into()], rows(&[&["a"], &["b"], &["c"]]), Select::Radio, vec![true, false, true]);
        assert_eq!(l.chosen(), [2]); // the last one given wins
        l.push(vec!["d".into()], true);
        assert_eq!(l.chosen(), [3]);
        assert_eq!(l.cursor, Some(3));
    }

    #[test]
    fn twenty_thousand_rows_filter_quickly() {
        let big: Vec<Vec<String>> = (0..20_000).map(|i| vec![format!("row {i}")]).collect();
        let mut l = List::new(vec!["x".into()], big, Select::One, vec![]);
        let t = std::time::Instant::now();
        l.set_filter("1999");
        assert_eq!(l.visible().len(), 12); // 1999, 11999 and 19990 to 19999
        assert!(t.elapsed() < std::time::Duration::from_millis(200));
    }

    #[test]
    fn hidden_columns_and_odd_input() {
        let mut l = List::new(vec!["a".into(), "b".into()], rows(&[&["x"], &["y", "secret"], &[]]), Select::One, vec![]).hide(vec![1, 9]);
        l.set_filter("secret");
        assert!(l.visible().is_empty());
        l.set_filter("");
        l.sort_by(9);
        l.select_row(9);
        assert!(l.chosen().is_empty());
        l.push(vec![], true);
        assert_eq!(l.row(3), ["", ""]);
        assert!(l.chosen().is_empty()); // `checked` is for Check and Radio
    }

    #[test]
    fn columns_share_the_room() {
        assert_eq!(fit(&[50.0, 30.0], 100.0), [70.0, 30.0]);
        assert_eq!(fit(&[200.0, 20.0, 90.0], 120.0), [50.0, 20.0, 50.0]);
        assert_eq!(fit(&[10.0], -5.0), [0.0]);
        assert!(fit(&[], 10.0).is_empty());
    }

    /// The list in a window with a button below it.
    struct Window {
        ctx: egui::Context,
        time: f64,
        list: List,
        /// Of the frame with the last key press.
        entered: bool,
    }

    impl Window {
        fn new(list: List) -> Window {
            let mut w = Window { ctx: egui::Context::default(), time: 0.0, list, entered: false };
            w.frame(vec![], Modifiers::NONE);
            w.frame(vec![], Modifiers::NONE);
            w
        }

        /// Whether a row was activated.
        fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) -> bool {
            events.insert(0, Event::ModifiersChanged(modifiers));
            self.time += 0.05;
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 300.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let mut activated = false;
            let list = &mut self.list;
            let mut output = self.ctx.run_ui(input, |ui| {
                ui.allocate_ui(vec2(300.0, 250.0), |ui| activated = list.show(ui));
                let _ = ui.button("Cancel");
            });
            output.textures_delta.clear(); // epaint insists they are handled
            activated
        }

        fn press_with(&mut self, key: Key, modifiers: Modifiers) -> bool {
            let mut events = vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
            if key == Key::Space {
                events.push(Event::Text(" ".into()));
            }
            let activated = self.frame(events, modifiers);
            self.entered = self.list.entered();
            self.frame(vec![], Modifiers::NONE);
            activated
        }

        fn press(&mut self, key: Key) -> bool {
            self.press_with(key, Modifiers::NONE)
        }

        fn text(&mut self, text: &str) {
            self.frame(vec![Event::Text(text.into())], Modifiers::NONE);
            self.frame(vec![], Modifiers::NONE);
        }

        /// `count` quick clicks, long after the ones before them.
        fn click(&mut self, at: Pos2, count: usize, modifiers: Modifiers) -> bool {
            self.time += 5.0;
            self.frame(vec![Event::PointerMoved(at)], modifiers);
            let mut activated = false;
            for _ in 0..count {
                for pressed in [true, false] {
                    activated |= self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }], modifiers);
                }
            }
            self.frame(vec![], Modifiers::NONE);
            activated
        }

        /// The middle of the row shown as number `n`.
        fn row(&self, n: usize) -> Pos2 {
            pos2(60.0, self.list.drawn[n].1.center().y)
        }
    }

    fn letters(select: Select) -> List {
        List::new(vec!["x".into()], rows(&[&["a"], &["b"], &["c"], &["d"]]), select, vec![])
    }

    #[test]
    fn arrows_move_the_selection_and_keep_the_focus() {
        let mut w = Window::new(letters(Select::One));
        let focus = w.ctx.memory(|m| m.focused());
        assert!(focus.is_some() && !w.press(Key::Enter)); // nothing to activate
        assert!(w.entered);
        for (key, want) in [(Key::ArrowDown, 0), (Key::ArrowDown, 1), (Key::PageDown, 3), (Key::ArrowDown, 3), (Key::ArrowUp, 2)] {
            w.press(key);
            assert_eq!(w.list.chosen(), [want]);
        }
        assert_eq!(w.ctx.memory(|m| m.focused()), focus);
        assert!(w.press(Key::Enter));
        assert_eq!(w.ctx.memory(|m| m.focused()), focus);
        // Tab still reaches the button, where Enter is not the list's.
        w.press(Key::Tab); // the header
        w.press(Key::Tab);
        assert!(!w.press(Key::Enter) && !w.entered);
    }

    #[test]
    fn typing_filters_and_escape_clears() {
        let mut w = Window::new(letters(Select::One));
        w.text("c");
        assert_eq!((w.list.visible(), w.list.chosen()), (vec![2], vec![2])); // Enter takes the first match
        assert!(w.list.wants_escape());
        w.press(Key::Escape);
        assert_eq!(w.list.visible().len(), 4);
        assert!(!w.list.wants_escape());
        w.text("b");
        assert_eq!(w.list.visible(), [1]);
    }

    #[test]
    fn space_and_clicks_toggle_checks() {
        let mut w = Window::new(letters(Select::Check));
        w.press(Key::Space);
        w.press(Key::ArrowDown);
        w.press(Key::Space);
        assert_eq!(w.list.chosen(), [0, 1]);
        assert!(!w.click(w.row(1), 1, Modifiers::NONE));
        assert!(!w.click(w.row(3), 1, Modifiers::NONE));
        assert_eq!(w.list.chosen(), [0, 3]);
        assert!(!w.click(w.row(2), 2, Modifiers::NONE)); // on and off again
        assert!(!w.press(Key::Enter) && w.entered);
        assert_eq!(w.list.chosen(), [0, 3]);
        // While a filter is being typed, a space belongs to it.
        w.text("d");
        w.press(Key::Space);
        assert_eq!((w.list.filter.as_str(), w.list.chosen()), ("d ", vec![0, 3]));
        // After Escape it is the rows' again.
        w.press(Key::Escape);
        w.press(Key::Space);
        assert_eq!((w.list.filter.as_str(), w.list.chosen()), ("", vec![0]));
        // A letter filters again, and after Escape the arrows and Enter still work.
        w.text("b");
        assert_eq!(w.list.visible(), [1]);
        w.press(Key::Escape);
        w.press(Key::ArrowDown);
        assert_eq!((w.list.visible().len(), w.list.cursor), (4, Some(2)));
        assert!(!w.press(Key::Enter) && w.entered);
    }

    #[test]
    fn radio_moves_its_mark() {
        let mut w = Window::new(letters(Select::Radio));
        w.press(Key::ArrowDown);
        assert!(w.list.chosen().is_empty());
        w.press(Key::Space);
        assert_eq!(w.list.chosen(), [1]);
        w.click(w.row(3), 1, Modifiers::NONE);
        assert_eq!(w.list.chosen(), [3]);
    }

    #[test]
    fn many_rows_with_ctrl_and_shift() {
        let mut w = Window::new(letters(Select::Many));
        w.click(w.row(1), 1, Modifiers::NONE);
        w.click(w.row(3), 1, Modifiers::COMMAND);
        assert_eq!(w.list.chosen(), [1, 3]);
        w.click(w.row(1), 1, Modifiers::SHIFT);
        assert_eq!(w.list.chosen(), [1, 2, 3]);
        w.click(w.row(0), 1, Modifiers::NONE);
        w.press_with(Key::ArrowDown, Modifiers::SHIFT);
        w.press_with(Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(w.list.chosen(), [0, 1, 2]);
        w.press(Key::ArrowDown);
        assert_eq!(w.list.chosen(), [3]);
        w.list.sort_by(0);
        w.list.sort_by(0);
        w.frame(vec![], Modifiers::NONE);
        w.press_with(Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(w.list.chosen(), [3, 2]); // in the order shown
    }

    #[test]
    fn a_double_click_activates_and_a_header_sorts() {
        let mut w = Window::new(letters(Select::One));
        assert!(!w.click(w.row(2), 1, Modifiers::NONE));
        assert!(w.click(w.row(2), 2, Modifiers::NONE));
        assert_eq!(w.list.chosen(), [2]);
        let header = pos2(60.0, w.list.drawn[0].1.top() - 8.0);
        w.click(header, 1, Modifiers::NONE);
        w.click(header, 1, Modifiers::NONE);
        assert_eq!(w.list.visible(), [3, 2, 1, 0]);
        let mut w = Window::new(letters(Select::One).header(false));
        w.click(w.row(0), 1, Modifiers::NONE);
        assert_eq!(w.list.chosen(), [0]);
    }

    #[test]
    fn a_short_row_keeps_its_length() {
        let columns = vec!["a".into(), "b".into()];
        let mut l = List::new(columns, vec![vec!["x".into()]], Select::One, vec![]).editable(true);
        l.push(vec!["y".into(), String::new()], false);
        assert_eq!((l.row(0), l.given(0)), (&["x".to_string(), String::new()][..], &["x".to_string()][..]));
        assert_eq!(l.given(1), ["y", ""]);
        // There is nothing to edit in a cell it does not have.
        l.start_edit(0, 1);
        assert!(l.edit.is_none());
        l.start_edit(1, 1);
        assert!(l.edit.is_some());
    }

    #[test]
    fn a_cell_is_edited_or_left_as_it_was() {
        let mut w = Window::new(letters(Select::One).editable(true));
        assert!(!w.click(w.row(1), 2, Modifiers::NONE));
        w.text("x");
        assert_eq!(w.list.row(1), ["bx"]);
        assert!(w.list.filter.is_empty() && w.list.wants_escape());
        assert!(!w.press(Key::Enter) && !w.entered); // ends the edit only
        assert!(!w.list.wants_escape());
        w.press(Key::F2);
        w.text("y");
        assert_eq!(w.list.row(1), ["bxy"]);
        w.press(Key::Escape);
        assert_eq!(w.list.row(1), ["bx"]);
        w.text("a"); // the filter's again
        assert_eq!(w.list.visible(), [0]);
    }

    #[test]
    fn pictures_are_loaded_for_the_rows_in_view() {
        let dir = std::env::temp_dir().join(format!("rustop-common-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("wide.png").to_str().unwrap().to_string();
        image::RgbImage::from_pixel(200, 50, image::Rgb([255, 0, 0])).save(&good).unwrap();
        let row = |i: usize| vec![if i == 0 { good.clone() } else { format!("/nonexistent/{i}.png") }, format!("row {i}"), "b".into()];
        let columns = ["Icon", "Name", "Note"].map(String::from).to_vec();
        let mut w = Window::new(List::new(columns, (0..20_000).map(row).collect(), Select::One, vec![]).pictures(true));
        let key = (good.clone(), PICTURE as u32);
        let known = |w: &Window| w.list.pictures.as_ref().unwrap().known.clone();
        let start = std::time::Instant::now();
        while known(&w)[&key].is_none() {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(5));
            w.frame(vec![], Modifiers::NONE);
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // Only these were asked for, each once, and the ones that can't be loaded stay known.
        let count = known(&w).len();
        assert_eq!(count, w.list.drawn.len());
        assert!(count < 20);
        assert_eq!(known(&w).values().flatten().count(), 1);

        // The path is no text to find or edit, but it is answered.
        assert_eq!(w.list.row(0), [&good, "row 0", "b"]);
        assert_eq!(w.list.shown_columns(), [1, 2]);
        w.list.set_filter("nonexistent");
        assert!(w.list.visible().is_empty());
    }

    #[test]
    fn the_selected_row_is_scrolled_to() {
        let big = (0..20_000).map(|i| vec![i.to_string()]).collect();
        let mut l = List::new(vec!["x".into()], big, Select::One, vec![]);
        l.select_row(15_000);
        let mut w = Window::new(l);
        w.frame(vec![], Modifiers::NONE);
        let drawn = &w.list.drawn;
        assert!(drawn.iter().any(|(row, _)| *row == 15_000) && drawn.len() < 20, "{drawn:?}");
    }
}
