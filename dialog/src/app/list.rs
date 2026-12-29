//! The list dialog: plain, multiple, check and radio.

use super::simple::{accept, prompt, spans};
use super::{Event, View};
use crate::request::{self, Kind, Update, Value};
use eframe::egui::{self, Vec2, vec2};
use rustop_common::dialog::{list, markup};

const SIZE: Vec2 = vec2(480.0, 360.0);
/// A filter, a header and some rows.
const LEAST: Vec2 = vec2(200.0, 180.0);

pub fn view(kind: &Kind) -> Option<Box<dyn View>> {
    match kind {
        Kind::List(l) => Some(Box::new(ListView::new(l))),
        _ => None,
    }
}

struct ListView {
    text: Vec<markup::Span>,
    list: list::List,
    count: usize,
    /// The state column's cells as they were given, if there is one: the list has the others.
    states: Option<Vec<String>>,
    /// Selected as soon as there is such a row.
    preselect: Option<usize>,
}

impl ListView {
    fn new(l: &request::List) -> ListView {
        let select = match l.select {
            request::Select::One => list::Select::One,
            request::Select::Many => list::Select::Many,
            request::Select::Check => list::Select::Check,
            request::Select::Radio => list::Select::Radio,
        };
        let first = usize::from(l.state_column);
        let columns = l.columns.iter().skip(first).cloned().collect();
        let hidden = l.hidden.iter().filter_map(|c| c.checked_sub(first)).collect();
        let list = list::List::new(columns, Vec::new(), select, Vec::new());
        let list = list.header(l.show_header).hide(hidden).editable(l.editable).pictures(l.image_column);
        let mut view = ListView { text: spans(&l.text), list, count: 0, states: l.state_column.then(Vec::new), preselect: l.preselect };
        for row in &l.rows {
            view.push(row.clone());
        }
        view.select();
        view
    }

    fn push(&mut self, mut row: Vec<String>) {
        let mut checked = false;
        if let Some(states) = &mut self.states {
            let state = if row.is_empty() { String::new() } else { row.remove(0) };
            checked = state.eq_ignore_ascii_case("true");
            states.push(state);
        }
        self.list.push(row, checked);
        self.count += 1;
    }

    fn select(&mut self) {
        if let Some(row) = self.preselect
            && row < self.count
        {
            self.preselect = None;
            // Rows can arrive after the user has chosen one.
            if self.list.chosen().is_empty() {
                self.list.select_row(row);
            }
        }
    }
}

impl View for ListView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        // A long text must leave room for the rows.
        let most = ui.available_height() * 0.4;
        egui::ScrollArea::vertical().id_salt("text").max_height(most).show(ui, |ui| prompt(ui, &self.text));
        let activated = self.list.show(ui);
        accept(activated || self.list.entered())
    }

    fn value(&self) -> Value {
        let row = |i: usize| {
            let state = self.states.iter().map(|s| &s[i]);
            state.chain(self.list.given(i)).cloned().collect()
        };
        Value::Rows(self.list.chosen().into_iter().map(row).collect())
    }

    fn update(&mut self, u: Update) -> Event {
        if let Update::Row(row) = u {
            self.push(row);
            self.select();
        }
        Event::None
    }

    fn wants_escape(&self) -> bool {
        self.list.wants_escape()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::Select;

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    fn rows(r: &[&[&str]]) -> Value {
        Value::Rows(r.iter().map(|r| strings(r)).collect())
    }

    #[test]
    fn a_checklist_answers_the_cells_it_was_given() {
        let mut v = ListView::new(&request::List {
            columns: strings(&["", "Tag", "Name", "Id"]),
            rows: vec![strings(&["TRUE", "a", "Alpha", "1"]), strings(&["no", "b", "Beta", "2"]), strings(&["true"]), vec![]],
            select: Select::Check,
            state_column: true,
            hidden: vec![0, 3],
            ..Default::default()
        });
        assert_eq!(v.value(), rows(&[&["TRUE", "a", "Alpha", "1"], &["true"]]));
        v.update(Update::Row(strings(&["True", "c"])));
        assert_eq!(v.value(), rows(&[&["TRUE", "a", "Alpha", "1"], &["true"], &["True", "c"]]));
        v.update(Update::Row(strings(&["true", "d", "", ""])));
        assert!(matches!(v.value(), Value::Rows(r) if r[3] == strings(&["true", "d", "", ""])));
        // Column 3 of the request is hidden: its cells are not searched.
        v.list.set_filter("1");
        assert!(v.list.visible().is_empty());
        v.list.set_filter("alpha");
        assert_eq!(v.list.visible(), [0]);
        assert!(v.wants_escape());
    }

    #[test]
    fn the_preselected_row_may_arrive_later() {
        let list = request::List { columns: strings(&["x"]), preselect: Some(1), ..Default::default() };
        let mut v = ListView::new(&list);
        v.update(Update::Row(strings(&["a"])));
        assert_eq!(v.value(), rows(&[]));
        v.update(Update::Row(strings(&["b"])));
        assert_eq!(v.value(), rows(&[&["b"]]));
        let mut v = ListView::new(&list);
        v.update(Update::Row(strings(&["a"])));
        v.list.select_row(0);
        v.update(Update::Row(strings(&["b"])));
        assert_eq!(v.value(), rows(&[&["a"]]));
        assert_eq!(ListView::new(&request::List { rows: vec![strings(&["a"]), strings(&["b"])], ..list }).value(), rows(&[&["b"]]));
    }
}
