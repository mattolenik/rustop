//! The tabs, each of one pane or two side by side, and the places of the tabs closed last.

use crate::pane::{Look, Pane};
use crate::place::Place;

/// How many closed tabs can be opened again.
const CLOSED: usize = 10;

pub struct Tab {
    /// One, or two when it is split.
    pub panes: Vec<Pane>,
    /// The one that the keys and the toolbar act on.
    pub focused: usize,
}

impl Tab {
    pub fn pane(&self) -> &Pane {
        &self.panes[self.focused]
    }
}

/// There is always a tab, and it always has a pane.
pub struct Tabs {
    /// What new panes begin with.
    look: Look,
    tabs: Vec<Tab>,
    active: usize,
    /// The places of the closed tabs, the last one closed at the end.
    closed: Vec<Place>,
}

impl Tabs {
    pub fn new(place: Place, look: Look) -> Tabs {
        Tabs { look, tabs: vec![Tab { panes: vec![Pane::with(place, look)], focused: 0 }], active: 0, closed: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn tab(&self, i: usize) -> &Tab {
        &self.tabs[i]
    }

    /// The active tab.
    pub fn shown(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn shown_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Opens a tab after the active one, and shows it.
    pub fn open(&mut self, place: Place) -> usize {
        self.active += 1;
        self.tabs.insert(self.active, Tab { panes: vec![Pane::with(place, self.look)], focused: 0 });
        self.active
    }

    /// False if it is the last one, which stays: closing it closes the window.
    pub fn close(&mut self, i: usize) -> bool {
        if self.tabs.len() == 1 {
            return false;
        }
        if i < self.tabs.len() {
            let tab = self.tabs.remove(i);
            self.closed.push(tab.pane().place().clone());
            if self.closed.len() > CLOSED {
                self.closed.remove(0);
            }
            // The one after it takes the place of the active one.
            if i < self.active || self.active == self.tabs.len() {
                self.active -= 1;
            }
        }
        true
    }

    /// The tab closed last, again, at the place it showed.
    pub fn reopen(&mut self) -> bool {
        let Some(place) = self.closed.pop() else { return false };
        self.open(place);
        true
    }

    /// Nothing if there is no such tab.
    pub fn activate(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
        }
    }

    /// Shows a tab that has a pane at this place, the nearest from the active one on, and gives that pane the focus.
    /// False if there is none; one that is starting may yet show another place.
    pub fn show(&mut self, place: &Place) -> bool {
        self.show_pane(|pane| !pane.starting && pane.place() == place)
    }

    /// The same for the pane that this holds for.
    pub fn show_pane(&mut self, which: impl Fn(&Pane) -> bool) -> bool {
        let n = self.tabs.len();
        for i in (0..n).map(|i| (self.active + i) % n) {
            let tab = &mut self.tabs[i];
            // The one with the focus, if it is both.
            let pane = std::iter::once(tab.focused).chain(0..tab.panes.len()).find(|&pane| which(&tab.panes[pane]));
            if let Some(pane) = pane {
                (tab.focused, self.active) = (pane, i);
                return true;
            }
        }
        false
    }

    /// What panes begin with from now on.
    pub fn set_look(&mut self, look: Look) {
        self.look = look;
    }

    /// The one to the right; after the last, the first.
    pub fn next(&mut self) {
        self.active = (self.active + 1) % self.tabs.len();
    }

    pub fn previous(&mut self) {
        self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
    }

    /// Puts a tab in another's place; the active one stays the active one.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from.max(to) >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = match self.active {
            active if active == from => to,
            active if from < active && active <= to => active - 1,
            active if to <= active && active < from => active + 1,
            active => active,
        };
    }

    /// The pane with the focus, of the active tab.
    pub fn pane(&self) -> &Pane {
        self.shown().pane()
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        let tab = self.shown_mut();
        &mut tab.panes[tab.focused]
    }

    /// The pane without the focus, if the active tab is split.
    pub fn other(&self) -> Option<&Pane> {
        let tab = self.shown();
        tab.panes.iter().enumerate().find(|(i, _)| *i != tab.focused).map(|(_, pane)| pane)
    }

    /// Every pane of every tab.
    pub fn panes_mut(&mut self) -> impl Iterator<Item = &mut Pane> {
        self.tabs.iter_mut().flat_map(|tab| &mut tab.panes)
    }

    /// A second pane at the first's folder. The focus stays, so that `unsplit` undoes it.
    pub fn split(&mut self) {
        let look = self.look;
        let tab = self.shown_mut();
        if let [pane] = &tab.panes[..] {
            let second = Pane::with(pane.place().clone(), look);
            tab.panes.push(second);
        }
    }

    /// Closes the pane without the focus.
    pub fn unsplit(&mut self) {
        let tab = self.shown_mut();
        tab.panes.swap(0, tab.focused);
        tab.panes.truncate(1);
        tab.focused = 0;
    }

    pub fn focus_other(&mut self) {
        self.focus_pane(1 - self.shown().focused);
    }

    pub fn focus_pane(&mut self, i: usize) {
        let tab = self.shown_mut();
        if i < tab.panes.len() {
            tab.focused = i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str) -> Place {
        Place::Folder(path.into())
    }

    /// Tabs at these folders, the last one active.
    fn tabs(paths: &[&str]) -> Tabs {
        let mut tabs = Tabs::new(folder(paths[0]), Look::default());
        for path in &paths[1..] {
            tabs.open(folder(path));
        }
        tabs
    }

    /// The tabs' folders, the active one in brackets.
    fn shown(tabs: &Tabs) -> String {
        let name = |i: usize| {
            let title = tabs.tab(i).pane().place().title();
            if i == tabs.active() { format!("[{title}]") } else { title }
        };
        (0..tabs.len()).map(name).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn open_goes_after_the_active_one() {
        let mut t = tabs(&["/a", "/b", "/c"]);
        assert_eq!(shown(&t), "a b [c]");
        t.activate(0);
        assert_eq!(t.open(folder("/d")), 1);
        assert_eq!(shown(&t), "a [d] b c");
        t.previous();
        t.previous();
        assert_eq!(shown(&t), "a d b [c]", "round the end");
        t.next();
        assert_eq!(shown(&t), "[a] d b c");
        t.activate(9);
        assert_eq!(shown(&t), "[a] d b c", "there is no tenth");
        t.pane_mut().go(folder("/x"));
        assert_eq!((shown(&t), t.panes_mut().count()), ("[x] d b c".into(), 4));
    }

    #[test]
    fn closing_the_last_says_so() {
        let mut t = tabs(&["/a", "/b", "/c", "/d"]);
        t.activate(1);
        assert!(t.close(1));
        assert_eq!(shown(&t), "a [c] d", "the next one takes its place");
        assert!(t.close(0));
        assert_eq!(shown(&t), "[c] d");
        assert!(t.close(7));
        t.activate(1);
        assert!(t.close(1));
        assert_eq!(shown(&t), "[c]");
        assert!(!t.close(0));
        assert_eq!(shown(&t), "[c]");
    }

    #[test]
    fn reopen_brings_back_the_last_ten() {
        let mut t = tabs(&["/a"]);
        assert!(!t.reopen());
        for n in 0..12 {
            t.open(folder(&format!("/{n}")));
            t.close(1);
        }
        assert!(t.reopen());
        assert_eq!(shown(&t), "a [11]");
        let mut again = 1;
        while t.reopen() {
            again += 1;
        }
        assert_eq!((again, shown(&t)), (CLOSED, "a 11 10 9 8 7 6 5 4 3 [2]".into()));
    }

    #[test]
    fn split_opens_at_the_same_folder_and_unsplit_closes_the_other() {
        let mut t = tabs(&["/a", "/b"]);
        assert!(t.other().is_none());
        t.focus_other();
        assert_eq!(t.shown().focused, 0, "there is no other");
        t.split();
        t.split(); // two at most
        assert_eq!((t.shown().panes.len(), t.pane().place(), t.other().unwrap().place()), (2, &folder("/b"), &folder("/b")));
        t.focus_other();
        t.pane_mut().go(folder("/c"));
        assert_eq!((t.pane().place(), t.other().unwrap().place()), (&folder("/c"), &folder("/b")));
        assert_eq!(shown(&t), "a [c]");
        t.unsplit();
        assert_eq!((t.pane().place(), t.other().is_none()), (&folder("/c"), true), "the one with the focus is left");
        t.unsplit();
        assert_eq!(t.shown().panes.len(), 1);
        // The other tab was never split.
        t.activate(0);
        assert!(t.other().is_none());
        t.split();
        t.focus_pane(1);
        t.focus_pane(2);
        assert_eq!(t.shown().focused, 1);
    }

    #[test]
    fn a_place_that_is_shown_is_found() {
        let mut t = tabs(&["/a", "/b", "/a", "/c"]);
        t.activate(1);
        assert!(t.show(&folder("/a")) && t.active() == 2, "the next one from where it is");
        assert!(t.show(&folder("/a")) && t.active() == 2, "it is shown already");
        assert!(!t.show(&folder("/d")) && t.active() == 2);
        // The pane without the focus.
        t.split();
        t.pane_mut().go(folder("/x"));
        t.activate(3);
        t.close(0);
        assert!(t.show(&folder("/a")));
        assert_eq!((shown(&t), t.shown().focused), ("b [a] c".into(), 1));
        t.pane_mut().starting = true;
        assert!(!t.show(&folder("/a")));
    }

    #[test]
    fn reorder() {
        for (active, from, to, want) in [(0, 0, 2, "b c [a] d"), (1, 0, 2, "[b] c a d"), (2, 3, 0, "d a b [c]"), (3, 0, 1, "b a c [d]"), (0, 1, 1, "[a] b c d"), (1, 1, 4, "a [b] c d")] {
            let mut t = tabs(&["/a", "/b", "/c", "/d"]);
            t.activate(active);
            t.reorder(from, to);
            assert_eq!(shown(&t), want, "{from} to {to}");
        }
    }
}
