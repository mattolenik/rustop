//! The picker's list and selection. No I/O.

use eframe::egui::Color32;
use rustop_theme::{DEFAULT_ID, Palette, Scheme};

pub struct Row {
    pub id: String,
    pub name: String,
    pub dark: bool,
    /// The background, then the eight hues, as the apps draw them.
    pub swatch: [Color32; 9],
}

impl Row {
    fn new(s: Scheme) -> Row {
        let p = Palette::from_scheme(&s);
        Row {
            dark: s.is_dark(),
            swatch: [
                p.bg, p.red, p.orange, p.yellow, p.green, p.cyan, p.blue, p.purple, p.brown,
            ],
            id: s.id,
            name: s.name,
        }
    }
}

pub struct Model {
    pub rows: Vec<Row>,
    pub sel: usize,
    /// The scheme selected when the picker opened.
    original: String,
    /// Escape is final: nothing moves or sends after it.
    escaped: bool,
}

impl Model {
    /// Dark schemes first, each group sorted by name. `schemes` must not be empty.
    pub fn new(schemes: Vec<Scheme>, current: &str) -> Model {
        let mut rows: Vec<Row> = schemes.into_iter().map(Row::new).collect();
        rows.sort_by_cached_key(|r| (!r.dark, r.name.to_lowercase()));
        let at = |id: &str| rows.iter().position(|r| r.id == id);
        let sel = at(current).or_else(|| at(DEFAULT_ID)).unwrap_or(0);
        let original = rows[sel].id.clone();
        Model {
            rows,
            sel,
            original,
            escaped: false,
        }
    }

    /// Moves the selection, stopping at the ends; returns the id to apply.
    pub fn step(&mut self, delta: isize) -> &str {
        self.pick(self.sel.saturating_add_signed(delta))
    }

    pub fn pick(&mut self, i: usize) -> &str {
        self.sel = i.min(self.rows.len() - 1);
        &self.rows[self.sel].id
    }

    /// One frame's input: the ids to send to themed, in order, and whether to close.
    pub fn frame(
        &mut self,
        escape: bool,
        steps: isize,
        click: Option<usize>,
    ) -> (Vec<String>, bool) {
        if self.escaped {
            return (Vec::new(), true);
        }
        if escape {
            self.escaped = true;
            return (self.revert().map(str::to_owned).into_iter().collect(), true);
        }
        let mut send = Vec::new();
        let before = self.sel;
        let id = self.step(steps).to_owned();
        // A key held at either end repeats without moving.
        if self.sel != before {
            send.push(id);
        }
        if let Some(i) = click {
            send.push(self.pick(i).to_owned());
        }
        (send, false)
    }

    /// Follows a change made outside the picker.
    pub fn sync(&mut self, current: &str) {
        if self.escaped {
            return;
        }
        if let Some(i) = self.rows.iter().position(|r| r.id == current) {
            self.sel = i;
        }
    }

    /// The id to restore on Escape, if the selection has moved off it.
    pub fn revert(&self) -> Option<&str> {
        (self.rows[self.sel].id != self.original).then_some(self.original.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustop_theme::{BUILTIN, parse};

    fn demo(id: &str, name: &str, dark: bool) -> Scheme {
        let (bg, fg) = if dark {
            ("000000", "ffffff")
        } else {
            ("ffffff", "000000")
        };
        let mut yaml = format!("name: \"{name}\"\n");
        for i in 0..16 {
            let c = if i == 0 { bg } else { fg };
            yaml.push_str(&format!("base0{i:X}: \"{c}\"\n"));
        }
        parse(id, &yaml).unwrap()
    }

    fn builtins() -> Vec<Scheme> {
        BUILTIN
            .iter()
            .map(|(id, y)| parse(id, y).unwrap())
            .collect()
    }

    fn selected(m: &Model) -> &str {
        &m.rows[m.sel].id
    }

    #[test]
    fn groups_dark_then_light_sorted() {
        let m = Model::new(
            vec![
                demo("a", "A", false),
                demo("z", "Z", true),
                demo("b", "B", true),
            ],
            "a",
        );
        let names: Vec<&str> = m.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["B", "Z", "A"]);
        assert_eq!(
            m.rows.iter().map(|r| r.dark).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert_eq!(m.rows[0].swatch[0], Color32::BLACK, "background first");
    }

    #[test]
    fn selection_starts_on_current_and_clamps() {
        let mut m = Model::new(builtins(), "twilight");
        assert_eq!(selected(&m), "twilight");
        m.pick(0);
        let first = m.rows[0].id.clone();
        assert_eq!(m.step(-1), first);
        let last = m.rows.last().unwrap().id.clone();
        assert_eq!(m.step(99), last);
    }

    #[test]
    fn only_a_step_that_moves_sends() {
        let mut m = Model::new(builtins(), "twilight");
        let last = m.rows.len() - 1;
        for (end, delta) in [(0, -1), (last, 1)] {
            m.pick(end);
            assert_eq!(m.frame(false, delta, None), (NOTHING, false), "row {end}");
            assert_eq!(m.sel, end);
            // Clicking the selected row re-applies it.
            let id = selected(&m).to_owned();
            assert_eq!(m.frame(false, 0, Some(end)), (vec![id], false));
            assert_eq!(m.frame(false, -delta, None).0.len(), 1, "row {end}");
        }
    }

    #[test]
    fn unknown_current_selects_default() {
        let m = Model::new(builtins(), "nope");
        assert_eq!(selected(&m), "gruvbox-dark-medium");
        assert_eq!(m.revert(), None);
    }

    #[test]
    fn revert_only_when_changed() {
        let mut m = Model::new(builtins(), "twilight");
        assert_eq!(m.revert(), None);
        m.step(1);
        assert_eq!(m.revert(), Some("twilight"));
        m.step(-1);
        assert_eq!(m.revert(), None);
    }

    const NOTHING: Vec<String> = Vec::new();

    #[test]
    fn escape_after_a_change_sends_the_original() {
        let mut m = Model::new(builtins(), "twilight");
        m.frame(false, 1, None);
        assert_eq!(m.frame(true, 0, None), (vec!["twilight".to_owned()], true));
    }

    #[test]
    fn escape_with_nothing_changed_sends_nothing() {
        let mut m = Model::new(builtins(), "twilight");
        assert_eq!(m.frame(true, 0, None), (NOTHING, true));
    }

    #[test]
    fn down_in_the_escape_frame_ends_on_the_original() {
        let mut m = Model::new(builtins(), "twilight");
        let (send, close) = m.frame(true, 1, None);
        assert!(close);
        assert!(send.last().is_none_or(|id| id == "twilight"), "{send:?}");
    }

    #[test]
    fn nothing_moves_or_sends_after_escape() {
        let mut m = Model::new(builtins(), "twilight");
        m.frame(false, 1, None);
        m.frame(true, 0, None);
        let sel = m.sel;
        assert_eq!(m.frame(false, 1, None).0, NOTHING, "Down");
        assert_eq!(m.frame(false, 0, Some(0)).0, NOTHING, "click");
        m.sync("gruvbox-dark-medium");
        assert_eq!(m.sel, sel);
    }

    #[test]
    fn sync_moves_selection() {
        let mut m = Model::new(builtins(), "gruvbox-dark-medium");
        m.sync("twilight");
        assert_eq!(selected(&m), "twilight");
        assert_eq!(m.revert(), Some("gruvbox-dark-medium"));
        m.sync("not-listed");
        assert_eq!(selected(&m), "twilight");
    }
}
