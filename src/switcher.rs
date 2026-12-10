//! Alt+Tab switcher state: MRU order, selection, release/commit.
use crate::launcher::Key;

#[derive(Debug, PartialEq)]
pub enum Out {
    Stay,
    Switch(i64),
    Cancel,
}

pub struct Switcher {
    pub order: Vec<i64>,
    pub sel: usize,
}

impl Switcher {
    /// Selects the most recent window unless it is the focused one, then the one before it.
    pub fn open(order: Vec<i64>, focused: Option<i64>) -> Switcher {
        let sel = usize::from(order.len() > 1 && order.first() == focused.as_ref());
        Switcher { order, sel }
    }

    pub fn step(&mut self, forward: bool) {
        let n = self.order.len();
        if n > 0 {
            self.sel = if forward { (self.sel + 1) % n } else { (self.sel + n - 1) % n };
        }
    }

    /// Keeps the selected con if it is still present, else clamps the index.
    pub fn refresh(&mut self, order: Vec<i64>) {
        let cur = self.order.get(self.sel).copied();
        self.sel = cur
            .and_then(|c| order.iter().position(|x| *x == c))
            .unwrap_or_else(|| self.sel.min(order.len().saturating_sub(1)));
        self.order = order;
    }

    pub fn alt(&mut self, down: bool) -> Out {
        if down {
            return Out::Stay;
        }
        self.commit()
    }

    pub fn key(&mut self, k: Key) -> Out {
        match k {
            Key::Up => self.step(false),
            Key::Down | Key::Tab => self.step(true),
            Key::Enter | Key::ShiftEnter | Key::CtrlEnter | Key::AltEnter => return self.commit(),
            Key::Esc => return Out::Cancel,
            Key::Pin | Key::Delete => {}
        }
        Out::Stay
    }

    fn commit(&self) -> Out {
        self.order.get(self.sel).map_or(Out::Cancel, |c| Out::Switch(*c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_on_second() {
        assert_eq!(Switcher::open(vec![1, 2, 3], Some(1)).sel, 1);
        assert_eq!(Switcher::open(vec![1], Some(1)).sel, 0);
    }

    #[test]
    fn opens_on_first_when_it_is_not_focused() {
        // An empty workspace (nothing focused) or a focused window that isn't the most recent.
        assert_eq!(Switcher::open(vec![1, 2, 3], None).sel, 0);
        assert_eq!(Switcher::open(vec![1, 2, 3], Some(2)).sel, 0);
    }

    #[test]
    fn quick_tap_switches_to_previous() {
        assert_eq!(Switcher::open(vec![1, 2], Some(1)).alt(false), Out::Switch(2));
    }

    #[test]
    fn steps_wrap() {
        let mut s = Switcher::open(vec![1, 2, 3], Some(1));
        s.step(true);
        s.step(true);
        assert_eq!(s.sel, 0);
        s.step(false);
        assert_eq!(s.sel, 2);
    }

    #[test]
    fn selected_window_closes() {
        let mut s = Switcher::open(vec![1, 2, 3], Some(1));
        s.step(true);
        s.refresh(vec![1, 2]);
        assert_eq!(s.sel, 1);
        assert_eq!(s.alt(false), Out::Switch(2));
    }

    #[test]
    fn refresh_follows_selected_con() {
        let mut s = Switcher::open(vec![1, 2, 3], Some(1));
        s.refresh(vec![3, 2, 1]);
        assert_eq!(s.order[s.sel], 2);
    }

    #[test]
    fn empty_cancels() {
        assert_eq!(Switcher::open(vec![], None).alt(false), Out::Cancel);
    }
}
