//! Launcher input state machine: selection, query history browsing, key outcomes.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    Enter,
    ShiftEnter,
    CtrlEnter,
    Esc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Search,
    History,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    None,
    Close,
    Activate { row: usize, new_instance: bool },
    RunTyped(String),
    FillQuery(String),
}

#[derive(Default)]
pub struct Launcher {
    pub query: String,
    pub sel: usize,
    pub mode: Mode,
}

impl Launcher {
    /// The query changed: back to the top of the search results.
    pub fn edited(&mut self) {
        self.sel = 0;
        self.mode = Mode::Search;
    }

    /// `rows[i]`: whether result row `i` can be selected (section titles cannot).
    pub fn key(&mut self, k: Key, rows: &[bool], history: &[String]) -> Outcome {
        if self.mode == Mode::History {
            return self.history_key(k, history);
        }
        let above = (0..self.sel.min(rows.len())).rev().find(|&i| rows[i]);
        match k {
            Key::Up if self.query.trim().is_empty() && above.is_none() => {
                if history.is_empty() {
                    return Outcome::None;
                }
                self.mode = Mode::History;
                self.sel = 0;
            }
            Key::Up => self.sel = above.unwrap_or(self.sel),
            Key::Down => self.sel = (self.sel + 1..rows.len()).find(|&i| rows[i]).unwrap_or(self.sel),
            Key::Enter | Key::ShiftEnter if rows.get(self.sel) != Some(&true) => {}
            Key::Enter => return Outcome::Activate { row: self.sel, new_instance: false },
            Key::ShiftEnter => return Outcome::Activate { row: self.sel, new_instance: true },
            Key::CtrlEnter if !self.query.trim().is_empty() => {
                return Outcome::RunTyped(self.query.trim().to_string());
            }
            Key::CtrlEnter => {}
            Key::Esc if self.query.trim().is_empty() => return Outcome::Close,
            Key::Esc => {
                self.query.clear();
                self.edited();
                // The daemon must rebuild rows for the cleared query.
                return Outcome::FillQuery(String::new());
            }
        }
        Outcome::None
    }

    fn history_key(&mut self, k: Key, history: &[String]) -> Outcome {
        match k {
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => self.sel = (self.sel + 1).min(history.len().saturating_sub(1)),
            Key::Enter | Key::ShiftEnter | Key::CtrlEnter => {
                if let Some(q) = history.get(self.sel) {
                    let q = q.clone();
                    self.query = q.clone();
                    self.edited();
                    return Outcome::FillQuery(q);
                }
            }
            Key::Esc => {
                self.query.clear();
                self.edited();
            }
        }
        Outcome::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(q: &str, sel: usize) -> Launcher {
        Launcher { query: q.into(), sel, mode: Mode::Search }
    }

    #[test]
    fn esc_clears_then_closes() {
        let mut x = l("abc", 2);
        assert_eq!(x.key(Key::Esc, &[true; 5], &[]), Outcome::FillQuery(String::new()));
        assert_eq!((x.query.as_str(), x.sel), ("", 0));
        assert_eq!(x.key(Key::Esc, &[true; 5], &[]), Outcome::Close);
    }

    #[test]
    fn up_on_empty_opens_history() {
        let h = vec!["first".to_string(), "second".to_string()];
        let mut x = l("", 0);
        assert_eq!(x.key(Key::Up, &[true; 5], &h), Outcome::None);
        assert_eq!(x.mode, Mode::History);
        assert_eq!(x.key(Key::Enter, &[true; 5], &h), Outcome::FillQuery("first".into()));
        assert_eq!((x.mode, x.query.as_str()), (Mode::Search, "first"));
    }

    #[test]
    fn history_esc_returns_to_search() {
        let mut x = l("", 0);
        x.key(Key::Up, &[true; 5], &["a".into()]);
        assert_eq!(x.key(Key::Esc, &[true; 5], &["a".into()]), Outcome::None);
        assert_eq!((x.mode, x.query.as_str()), (Mode::Search, ""));
    }

    #[test]
    fn up_with_no_history_stays_in_search() {
        let mut x = l("  ", 0);
        assert_eq!(x.key(Key::Up, &[true; 5], &[]), Outcome::None);
        assert_eq!(x.mode, Mode::Search);
        assert_eq!(x.key(Key::Esc, &[true; 5], &[]), Outcome::Close);
    }

    #[test]
    fn arrows_skip_section_titles() {
        let rows = [false, true, true, false, true];
        let mut x = l("", 1);
        x.key(Key::Down, &rows, &[]);
        x.key(Key::Down, &rows, &[]);
        assert_eq!(x.sel, 4);
        x.key(Key::Down, &rows, &[]);
        assert_eq!(x.sel, 4);
        x.key(Key::Up, &rows, &[]);
        assert_eq!(x.sel, 2);
        x.key(Key::Up, &rows, &[]);
        assert_eq!(x.sel, 1);
        // Above the first selectable row is the query history.
        x.key(Key::Up, &rows, &["q".into()]);
        assert_eq!((x.sel, x.mode), (0, Mode::History));
    }

    #[test]
    fn up_with_text_moves_selection() {
        let mut x = l("f", 2);
        x.key(Key::Up, &[true; 5], &[]);
        assert_eq!((x.sel, x.mode), (1, Mode::Search));
    }

    #[test]
    fn down_clamps() {
        let mut x = l("f", 0);
        for _ in 0..9 {
            x.key(Key::Down, &[true; 3], &[]);
        }
        assert_eq!(x.sel, 2);
    }

    #[test]
    fn shift_enter_new_instance() {
        let mut x = l("f", 1);
        assert_eq!(x.key(Key::ShiftEnter, &[true; 5], &[]), Outcome::Activate { row: 1, new_instance: true });
        assert_eq!(x.key(Key::Enter, &[true; 5], &[]), Outcome::Activate { row: 1, new_instance: false });
    }

    #[test]
    fn ctrl_enter_runs_typed() {
        assert_eq!(l("ls -la", 0).key(Key::CtrlEnter, &[true; 5], &[]), Outcome::RunTyped("ls -la".into()));
        assert_eq!(l("", 0).key(Key::CtrlEnter, &[true; 5], &[]), Outcome::None);
    }
}
