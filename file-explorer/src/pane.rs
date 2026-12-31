//! A pane's state: where it is and was, what it lists, what is selected.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::entry::Entry;
use crate::mime;
use crate::order::{self, GroupBy, KindOf, Sort, SortKey};
use crate::place::Place;

/// How many places the history holds.
const HISTORY: usize = 100;

/// The icon sizes: how many there are, and which one a new pane has.
pub const ZOOMS: usize = 5;
pub const ZOOM: usize = 1;

/// How many selected entries a place left keeps, to be selected again when it is come back to:
/// more are forgotten, or a hundred places could each keep a huge folder's names.
const KEPT: usize = 10_000;

/// How long typed letters add up to a name.
const TYPING: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Icons,
    List,
    Columns,
}

/// What a new pane begins with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub view: View,
    pub zoom: usize,
    pub hidden: bool,
    pub folders_first: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look { view: View::List, zoom: ZOOM, hidden: false, folders_first: true }
    }
}

/// Where the view scrolls to when it is next drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    Stay,
    Top,
    /// To the focused entry.
    Focus,
}

/// The keys held during a click or a step.
#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Header(String),
    /// An index into `Pane::entries`, as every index here.
    Item(usize),
}

/// What a place was left with, by path: Back and Forward bring it back.
#[derive(Default)]
struct Left {
    selected: Vec<PathBuf>,
    focus: Option<PathBuf>,
}

pub struct Pane {
    pub view: View,
    /// Which of the five icon sizes, from the smallest.
    pub zoom: usize,
    /// What it is known by to the worker and to egui, as long as it lives.
    id: u64,
    pub scroll: Scroll,
    /// When the place shown was last asked for.
    pub asked: Instant,
    /// The folders the worker was asked to count since the last listing: each once a listing, and
    /// only those that came into view.
    pub counting: HashSet<PathBuf>,
    /// The field that filters the names is shown.
    pub filtering: bool,
    /// The place is a path given at launch, and the worker is still looking what it is.
    pub starting: bool,
    place: Place,
    /// Each place with what it was left with; the nearest is the last, in both.
    back: Vec<(Place, Left)>,
    forward: Vec<(Place, Left)>,
    loading: bool,
    error: Option<String>,
    /// The entries shown, in order.
    entries: Vec<Entry>,
    /// Of each of them, its place among all, those not shown included.
    ranks: Vec<usize>,
    /// The hidden and filtered-out ones, each with its place among all.
    rest: Vec<(usize, Entry)>,
    rows: Vec<Row>,
    /// How many entries each counted folder has, by its path: a reload keeps them, another place does not.
    counts: HashMap<PathBuf, u64>,
    sort: Sort,
    group: GroupBy,
    kind: KindOf,
    hidden: bool,
    filter: String,
    /// By path, and also of entries not shown: they count again when they are.
    selected: HashSet<PathBuf>,
    focus: Option<usize>,
    /// Where a range starts.
    anchor: Option<usize>,
    /// What was selected when the rubber band began, while there is one.
    band: Option<HashSet<PathBuf>>,
    /// To be selected once listed, and how many of them the last listing had.
    pending: Vec<PathBuf>,
    found: usize,
    /// Hidden files are shown if one of them is to be selected.
    reveal: bool,
    /// To have the focus once listed, whether it is selected or not.
    to_focus: Option<PathBuf>,
    /// What was typed to find a name, and when last.
    typed: Option<(String, Instant)>,
    /// The name of one entry is a text field.
    pub renaming: Option<Renaming>,
}

/// A name being changed in place: an item's, or a bookmark's.
#[derive(Clone, Debug, PartialEq)]
pub struct Renaming {
    /// Whose name.
    pub path: PathBuf,
    /// As it was when this began, and as typed so far.
    pub was: String,
    pub text: String,
    /// Why it cannot have that name: said under the field, which stays.
    pub error: Option<String>,
    /// The field is new: it gets the keyboard, with the name selected up to its extension.
    pub fresh: bool,
    /// The job that renames it, while that runs.
    pub job: Option<u64>,
    /// The entry whose name is changed next, once this one has its name: Tab.
    pub then: Option<PathBuf>,
    /// The field gets the keyboard by itself once nothing else has it: it is new, has an error, or a sheet, a menu or
    /// the view's edge came over it as it was typed in. Without this it waits for a click in it.
    pub covered: bool,
}

impl Renaming {
    /// `name`: as it is shown.
    pub fn new(path: PathBuf, name: String) -> Renaming {
        Renaming { path, text: name.clone(), was: name, error: None, fresh: true, job: None, then: None, covered: false }
    }

    /// Whether what is typed is another name than it has.
    pub fn changed(&self) -> bool {
        self.text != self.was
    }
}

impl Pane {
    #[cfg(test)]
    pub fn new(place: Place) -> Pane {
        // Not the types' descriptions: what has been read of them is the same for all tests.
        Pane { kind: order::by_extension, ..Pane::with(place, Look::default()) }
    }

    pub fn with(place: Place, look: Look) -> Pane {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Pane {
            view: look.view,
            zoom: look.zoom,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            scroll: Scroll::Top,
            asked: Instant::now(),
            counting: HashSet::new(),
            filtering: false,
            starting: false,
            place,
            back: Vec::new(),
            forward: Vec::new(),
            loading: true,
            error: None,
            entries: Vec::new(),
            ranks: Vec::new(),
            rest: Vec::new(),
            rows: Vec::new(),
            counts: HashMap::new(),
            sort: Sort { key: SortKey::Name, descending: false, folders_first: look.folders_first },
            group: GroupBy::None,
            kind: mime::kind,
            hidden: look.hidden,
            filter: String::new(),
            selected: HashSet::new(),
            focus: None,
            anchor: None,
            band: None,
            pending: Vec::new(),
            found: 0,
            reveal: false,
            to_focus: None,
            typed: None,
            renaming: None,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    /// Shows another place, which is empty until `loaded`.
    pub fn go(&mut self, place: Place) {
        if place != self.place {
            let left = self.left();
            self.back.push((std::mem::replace(&mut self.place, place), left));
            if self.back.len() > HISTORY {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.arrive();
    }

    pub fn back(&mut self) -> bool {
        self.jump(-1)
    }

    pub fn forward(&mut self) -> bool {
        self.jump(1)
    }

    /// To the place above, where the folder left is selected once listed.
    pub fn up(&mut self) -> bool {
        let Some(parent) = self.place.parent() else { return false };
        let from = self.place.folder().map(Path::to_owned);
        self.go(parent);
        self.pending.extend(from);
        true
    }

    /// The places Back and Forward lead to, the nearest last in both.
    pub fn history(&self) -> (Vec<&Place>, Vec<&Place>) {
        fn places(way: &[(Place, Left)]) -> Vec<&Place> {
            way.iter().map(|(place, _)| place).collect()
        }
        (places(&self.back), places(&self.forward))
    }

    /// Several steps at once, back if negative; none if there are not as many. What was selected
    /// and what had the focus when the place was left are so again once it is listed.
    pub fn jump(&mut self, steps: isize) -> bool {
        let mut left = self.left();
        let (from, to) = if steps < 0 { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        let n = steps.unsigned_abs();
        if n == 0 || n > from.len() {
            return false;
        }
        for (place, was) in from.drain(from.len() - n..).rev() {
            to.push((std::mem::replace(&mut self.place, place), left));
            left = was;
        }
        self.arrive();
        (self.pending, self.to_focus) = (left.selected, left.focus);
        true
    }

    fn left(&self) -> Left {
        let selected = Some(self.selected_paths()).filter(|paths| paths.len() <= KEPT).unwrap_or_default();
        Left { selected, focus: self.focus.and_then(|i| Some(self.entries.get(i)?.path.clone())) }
    }

    fn arrive(&mut self) {
        self.loading = true;
        self.error = None;
        self.scroll = Scroll::Top;
        // The filter is empty in another place, so its field goes too.
        (self.filtering, self.starting) = (false, false);
        self.filter.clear();
        self.typed = None;
        self.renaming = None;
        self.counts.clear();
        self.select_none();
        (self.focus, self.anchor) = (None, None);
        self.arrange(Some(Vec::new()), false);
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The listing of `place`, the first or a later one; dropped if another place is shown by now.
    pub fn loaded(&mut self, place: &Place, result: Result<Vec<Entry>, String>) {
        if *place != self.place {
            return;
        }
        let first = std::mem::take(&mut self.loading);
        self.counting.clear(); // a folder may hold more by now
        let entries = match result {
            Ok(entries) => {
                self.error = None;
                entries
            }
            Err(e) => {
                self.error = Some(e);
                Vec::new()
            }
        };
        if !self.selected.is_empty() || !self.counts.is_empty() || self.band.is_some() {
            let there: HashSet<&Path> = entries.iter().map(|e| e.path.as_path()).collect();
            self.selected.retain(|path| there.contains(path.as_path()));
            self.counts.retain(|path, _| there.contains(path.as_path()));
            // What was selected when a rubber band began, too: the band puts it back.
            if let Some(before) = &mut self.band {
                before.retain(|path| there.contains(path.as_path()));
            }
        }
        self.arrange(Some(entries), true);
        self.select_pending();
        if first && self.focus.is_some() {
            self.scroll = Scroll::Focus;
        }
    }

    /// A listed folder was counted: it has so many entries.
    pub fn counted(&mut self, dir: &Path, items: u64) {
        self.counts.insert(dir.into(), items);
    }

    /// How many entries a listed folder has, once counted.
    pub fn items(&self, dir: &Path) -> Option<u64> {
        self.counts.get(dir).copied()
    }

    /// What kind of thing an entry is, in the words the Kind column and its order go by.
    pub fn kind(&self, e: &Entry) -> String {
        (self.kind)(e)
    }

    /// The entries shown, in order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The same, with the groups' headers.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn sort(&self) -> Sort {
        self.sort
    }

    pub fn set_sort(&mut self, by: Sort) {
        self.sort = by;
        self.arrange(None, true);
    }

    pub fn group(&self) -> GroupBy {
        self.group
    }

    pub fn set_group(&mut self, by: GroupBy) {
        self.group = by;
        self.arrange(None, true);
    }

    /// Whether hidden files are shown.
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    pub fn set_hidden(&mut self, show: bool) {
        self.hidden = show;
        self.arrange(None, false);
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = text.into();
        self.arrange(None, false);
    }

    /// Whether the order goes by the kinds, so that it changes with what they are called.
    pub fn by_kind(&self) -> bool {
        self.sort.key == SortKey::Kind || self.group == GroupBy::Kind
    }

    pub fn set_kind(&mut self, kind: KindOf) {
        self.kind = kind;
        self.arrange(None, true);
    }

    /// Lists these entries, or again the ones there are, with the focus and the anchor on the
    /// entries they were on. If the focused one is not in a new listing the focus stays where it
    /// was in the list, so that the keys go on from there. Without `sort` they are in order already.
    // shortcut: sorts on the caller's thread, for as long as the `huge` test prints; sort in the worker first if that is felt.
    fn arrange(&mut self, new: Option<Vec<Entry>>, sort: bool) {
        let path = |i: Option<usize>| Some(self.entries.get(i?)?.path.clone());
        let (focus, anchor) = (path(self.focus), path(self.anchor));
        // Only where the entry is gone: one that is hidden or filtered out has no place to keep.
        let place = self.focus.filter(|_| new.is_some());

        let old = self.ranks.drain(..).zip(self.entries.drain(..)).chain(self.rest.drain(..));
        let mut all = new.unwrap_or_else(|| {
            let mut old: Vec<(usize, Entry)> = old.collect();
            old.sort_by_key(|(rank, _)| *rank);
            old.into_iter().map(|(_, e)| e).collect()
        });
        let now = SystemTime::now();
        if sort {
            order::sort(&mut all, self.sort, self.kind);
            if self.group != GroupBy::None {
                all.sort_by_cached_key(|e| order::group(e, self.group, now, self.kind));
            }
        }
        for (rank, e) in all.into_iter().enumerate() {
            if (self.hidden || !e.hidden) && order::passes(&self.filter, &e.name) {
                self.ranks.push(rank);
                self.entries.push(e);
            } else {
                self.rest.push((rank, e));
            }
        }

        self.rows.clear();
        let mut last = None;
        for (i, e) in self.entries.iter().enumerate() {
            if self.group != GroupBy::None {
                let group = Some(order::group(e, self.group, now, self.kind));
                if group != last {
                    self.rows.extend(group.clone().map(|(_, title)| Row::Header(title)));
                    last = group;
                }
            }
            self.rows.push(Row::Item(i));
        }

        let find = |path: Option<PathBuf>| path.and_then(|p| self.entries.iter().position(|e| e.path.as_os_str() == p.as_os_str()));
        let last = self.entries.len().checked_sub(1);
        (self.focus, self.anchor) = (find(focus).or(place.min(last)), find(anchor));
    }

    /// Plain: only this one. Ctrl: this one on or off. Shift: from the anchor to this one, with
    /// Ctrl beside what is selected.
    pub fn click(&mut self, i: usize, mods: Mods) {
        let Some(path) = self.entries.get(i).map(|e| e.path.clone()) else { return };
        self.chosen();
        if mods.shift {
            let from = *self.anchor.get_or_insert(self.focus.unwrap_or(i));
            if !mods.ctrl {
                self.selected.clear();
            }
            self.selected.extend(self.entries[from.min(i)..=from.max(i)].iter().map(|e| e.path.clone()));
        } else {
            if !mods.ctrl {
                self.selected.clear();
            }
            if !self.selected.remove(&path) {
                self.selected.insert(path);
            }
            self.anchor = Some(i);
        }
        self.focus = Some(i);
    }

    /// The keyboard: moves the focus, not past either end, and selects as a click there would;
    /// Ctrl alone moves only the focus.
    pub fn step(&mut self, by: isize, mods: Mods) {
        let Some(last) = self.entries.len().checked_sub(1) else { return };
        // Without a focus the first step down is onto the first entry.
        let to = self.focus.map_or(by.saturating_sub(1), |i| (i as isize).saturating_add(by));
        let to = (to.max(0) as usize).min(last);
        if mods.ctrl && !mods.shift {
            self.focus = Some(to);
        } else {
            self.click(to, mods);
        }
    }

    pub fn toggle_focused(&mut self) {
        if let Some(i) = self.focus {
            self.click(i, Mods { ctrl: true, shift: false });
        }
    }

    pub fn focused(&self) -> Option<usize> {
        self.focus
    }

    pub fn is_selected(&self, i: usize) -> bool {
        self.entries.get(i).is_some_and(|e| self.selected.contains(&e.path))
    }

    /// The selected entries that are shown.
    pub fn selected(&self) -> Vec<usize> {
        (0..self.entries.len()).filter(|&i| self.is_selected(i)).collect()
    }

    /// Whether more than one is selected, those not shown counted too: quick, for what is drawn every frame.
    pub fn several_selected(&self) -> bool {
        self.selected.len() > 1
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected().into_iter().map(|i| self.entries[i].path.clone()).collect()
    }

    pub fn select_all(&mut self) {
        self.chosen();
        self.selected.extend(self.entries.iter().map(|e| e.path.clone()));
    }

    pub fn select_none(&mut self) {
        self.chosen();
        self.selected.clear();
    }

    pub fn invert(&mut self) {
        self.chosen();
        for e in &self.entries {
            if !self.selected.remove(&e.path) {
                self.selected.insert(e.path.clone());
            }
        }
    }

    /// Selects only the names that pass as they would the filter, and says how many; an empty
    /// pattern is no name's.
    pub fn select_matching(&mut self, pattern: &str) -> usize {
        self.select_only(|e| !pattern.is_empty() && order::passes(pattern, &e.name))
    }

    /// The items a rubber band covers now; `add` keeps what was selected when it began.
    pub fn band(&mut self, hit: &[usize], add: bool) {
        let before = self.band.take().unwrap_or_else(|| self.selected.clone());
        self.chosen();
        self.selected = if add { before.clone() } else { HashSet::new() };
        self.selected.extend(hit.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.path.clone()));
        self.band = Some(before);
    }

    /// The rubber band was let go: the next `band` is another one.
    pub fn band_end(&mut self) {
        self.band = None;
    }

    /// Selects only these, as soon as a listing has them; until then the selection stays.
    pub fn select_paths(&mut self, paths: &[PathBuf]) {
        self.chosen();
        self.pending = paths.to_vec();
        self.select_pending();
    }

    /// Selects this one once it is listed, and shows hidden files if it is one of them: a path
    /// that was typed or given, which is to be seen.
    pub fn reveal(&mut self, path: PathBuf) {
        self.chosen();
        (self.pending, self.reveal) = (vec![path], true);
        self.select_pending();
    }

    fn select_pending(&mut self) {
        // Once, with the first listing: its entry coming later must not take the focus from where it is by then.
        let focus = if self.loading { None } else { self.to_focus.take() };
        self.select_wanted();
        if let Some(i) = focus.and_then(|path| self.entries.iter().position(|e| e.path == path)) {
            (self.focus, self.anchor) = (Some(i), Some(i));
        }
    }

    fn select_wanted(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let wanted: HashSet<PathBuf> = self.pending.iter().cloned().collect();
        if self.reveal && !self.hidden && self.rest.iter().any(|(_, e)| e.hidden && wanted.contains(&e.path)) {
            self.set_hidden(true);
        }
        // Only when a listing has more of them than the last: one that never comes (it is hidden,
        // filtered out or was never made) must not select the others again with every reload.
        let found = self.entries.iter().filter(|e| wanted.contains(&e.path)).count();
        if found <= self.found {
            return;
        }
        let (pending, reveal) = (std::mem::take(&mut self.pending), self.reveal);
        self.select_only(|e| wanted.contains(&e.path));
        if found < pending.len() {
            (self.pending, self.found, self.reveal) = (pending, found, reveal); // the rest may be in the next listing
        }
    }

    fn select_only(&mut self, which: impl Fn(&Entry) -> bool) -> usize {
        self.chosen();
        let found: Vec<usize> = (0..self.entries.len()).filter(|&i| which(&self.entries[i])).collect();
        self.selected = found.iter().map(|&i| self.entries[i].path.clone()).collect();
        if let Some(&first) = found.first() {
            (self.focus, self.anchor) = (Some(first), Some(first));
        }
        found.len()
    }

    /// A choice was made: it ends a rubber band, and what was still to be selected no longer is.
    fn chosen(&mut self) {
        self.band = None;
        self.pending.clear();
        (self.found, self.reveal, self.to_focus) = (0, false, None);
    }

    /// Whether anything listed is at this path, shown or not.
    pub fn lists(&self, path: &Path) -> bool {
        self.entries.iter().chain(self.rest.iter().map(|(_, e)| e)).any(|e| e.path == path)
    }

    /// Whether a letter typed now adds to a name being typed.
    pub fn typing(&self, now: Instant) -> bool {
        self.typed.as_ref().is_some_and(|(_, last)| now.duration_since(*last) <= TYPING)
    }

    /// Selects the first name that starts with what was typed, in any case; letters less than a
    /// second apart add up.
    pub fn type_ahead(&mut self, typed: &str, now: Instant) -> Option<usize> {
        let adds = self.typing(now);
        let before = self.typed.take().filter(|_| adds);
        let text = before.map_or_else(String::new, |(text, _)| text) + &typed.to_lowercase();
        let starts = |name: &OsStr| name.to_string_lossy().to_lowercase().starts_with(&text);
        let found = self.entries.iter().position(|e| starts(&e.name));
        self.typed = Some((text, now));
        if let Some(i) = found {
            self.click(i, Mods::default());
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Kind;

    const NONE: Mods = Mods { ctrl: false, shift: false };
    const CTRL: Mods = Mods { ctrl: true, shift: false };
    const SHIFT: Mods = Mods { ctrl: false, shift: true };
    const BOTH: Mods = Mods { ctrl: true, shift: true };

    fn folder(path: &str) -> Place {
        Place::Folder(path.into())
    }

    /// Files in `/d`; a name that ends in `/` is a folder's.
    fn files(names: &[&str]) -> Vec<Entry> {
        let entry = |name: &&str| {
            let kind = if name.ends_with('/') { Kind::Folder } else { Kind::File };
            let path = Path::new("/d").join(name.trim_end_matches('/'));
            Entry { hidden: name.starts_with('.'), ..Entry::bare(path, kind) }
        };
        names.iter().map(entry).collect()
    }

    fn pane(names: &[&str]) -> Pane {
        let mut p = Pane::new(folder("/d"));
        p.loaded(&folder("/d"), Ok(files(names)));
        p
    }

    fn shown(p: &Pane) -> Vec<&str> {
        p.entries().iter().map(|e| e.name.to_str().unwrap()).collect()
    }

    #[test]
    fn history() {
        let mut p = Pane::new(folder("/a"));
        assert!(!p.back() && !p.forward());
        p.go(folder("/b"));
        p.go(folder("/c"));
        p.go(folder("/c")); // again: no step
        assert!(p.back() && p.back() && !p.back());
        assert_eq!(p.place(), &folder("/a"));
        assert!(p.forward());
        assert_eq!(p.place(), &folder("/b"));
        assert_eq!(p.history(), (vec![&folder("/a")], vec![&folder("/c")]));
        p.set_filter("x");
        p.go(folder("/d"));
        assert_eq!((p.filter(), p.loading()), ("", true));
        assert!(!p.forward());
        assert_eq!(p.history(), (vec![&folder("/a"), &folder("/b")], vec![]));
        assert!(!p.jump(-3) && !p.jump(0) && p.jump(-2));
        assert_eq!(p.place(), &folder("/a"));
        assert!(p.jump(2));
        assert_eq!(p.place(), &folder("/d"));
        for i in 0..150 {
            p.go(folder(&format!("/{i}")));
        }
        assert_eq!(p.history().0.len(), 100);
        assert_eq!(p.history().0[99], &folder("/148"));
    }

    #[test]
    fn up_selects_where_it_came_from() {
        let mut p = Pane::new(folder("/d/sub"));
        assert!(p.up());
        assert_eq!(p.place(), &folder("/d"));
        p.loaded(&folder("/d"), Ok(files(&["a/", "sub/", "z"])));
        assert_eq!((p.selected(), p.focused()), (vec![1], Some(1)));
        assert!(p.up() && !p.up());
        assert_eq!(p.place(), &folder("/"));
    }

    #[test]
    fn back_and_forward_bring_back_the_selection_and_the_focus() {
        let (d, b, e) = (folder("/d"), folder("/d/b"), folder("/e"));
        let sub = |names: &[&str]| names.iter().map(|name| Entry::bare(Path::new("/d/b").join(name), Kind::File)).collect::<Vec<_>>();
        let mut p = pane(&["a/", "b/", "c", "d"]);
        // Three selected, the focus on the last of them.
        p.click(0, NONE);
        p.click(2, CTRL);
        p.click(1, CTRL);
        p.go(b.clone());
        p.loaded(&b, Ok(sub(&["x", "y", "z"])));
        // One selected, and the focus moved off it.
        p.click(1, NONE);
        p.step(1, CTRL);
        p.go(e.clone());
        p.loaded(&e, Ok(Vec::new()));
        assert!(p.back());
        p.loaded(&b, Ok(sub(&["x", "y", "z"])));
        assert_eq!((p.selected(), p.focused()), (vec![1], Some(2)));
        // Nothing selected there now: coming back selects nothing, and the focus is where it was.
        p.select_none();
        assert!(p.back());
        p.loaded(&d, Ok(files(&["a/", "b/", "c", "d", "new"])));
        assert_eq!((p.selected(), p.focused()), (vec![0, 1, 2], Some(1)));
        p.step(1, SHIFT); // a range goes on from the focus
        assert_eq!(p.selected(), [1, 2]);
        // Several steps at once: each place keeps its own.
        assert!(p.jump(2));
        p.loaded(&e, Ok(Vec::new()));
        assert!(p.jump(-1));
        p.loaded(&b, Ok(sub(&["w", "x", "y", "z"])));
        assert_eq!((p.selected(), p.focused()), (vec![], Some(3)), "by path, and none selected");
        assert!(p.jump(-1));
        p.loaded(&d, Ok(files(&["a/", "b/", "c", "d"])));
        assert_eq!((p.selected(), p.focused()), (vec![1, 2], Some(2)));
        // Where nothing had the focus, there is none; and the focus is put back once, not when its entry comes later.
        assert!(p.jump(2));
        p.loaded(&e, Ok(files(&["q"])));
        assert_eq!((p.selected(), p.focused()), (vec![], None));
        assert!(p.back());
        p.loaded(&b, Ok(sub(&["w", "x"])));
        p.step(1, CTRL);
        p.loaded(&b, Ok(sub(&["w", "x", "z"])));
        assert_eq!(p.focused(), Some(0));
    }

    #[test]
    fn a_huge_selection_is_not_kept_for_every_place_left() {
        let names: Vec<String> = (0..KEPT + 1).map(|i| i.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut p = pane(&names);
        p.select_all();
        p.go(folder("/e"));
        assert!(p.back());
        p.loaded(&folder("/d"), Ok(files(&names)));
        assert_eq!((p.selected().len(), p.focused()), (0, None));
    }

    #[test]
    fn an_answer_for_another_place_is_dropped() {
        let mut p = Pane::new(folder("/d"));
        p.go(folder("/e"));
        p.loaded(&folder("/d"), Ok(files(&["a"])));
        assert!(p.entries().is_empty() && p.loading());
    }

    #[test]
    fn a_reload_keeps_selection_and_focus_by_path() {
        let mut p = pane(&["b", "c", "d"]);
        p.click(0, NONE);
        p.click(2, CTRL);
        p.loaded(&folder("/d"), Ok(files(&["a", "b", "c", "d"])));
        assert_eq!((p.selected(), p.focused()), (vec![1, 3], Some(3)));
        p.click(2, SHIFT); // from the anchor, d
        assert_eq!(p.selected(), [2, 3]);
        p.loaded(&folder("/d"), Ok(files(&["a", "d"])));
        assert_eq!(p.selected(), [1]);
        // What was gone is not selected when it comes back.
        p.loaded(&folder("/d"), Ok(files(&["c", "d"])));
        assert_eq!(p.selected_paths(), [Path::new("/d/d")]);
    }

    #[test]
    fn the_focus_stays_in_place_when_its_entry_goes() {
        let mut p = pane(&["a", "b", "c", "d"]);
        p.click(1, NONE);
        p.loaded(&folder("/d"), Ok(files(&["a", "c", "d"]))); // b was deleted
        assert_eq!((p.selected(), p.focused()), (vec![], Some(1)));
        p.step(1, NONE); // goes on from there, not from the top
        assert_eq!(p.selected_paths(), [Path::new("/d/d")]);
        p.loaded(&folder("/d"), Ok(files(&["a", "c"])));
        assert_eq!(p.focused(), Some(1), "not past the end");
        p.loaded(&folder("/d"), Ok(Vec::new()));
        assert_eq!(p.focused(), None);
        // One that is only filtered out leaves no focus on another.
        let mut p = pane(&["a", "b", "c"]);
        p.click(1, NONE);
        p.set_filter("c");
        assert_eq!(p.focused(), None);
        // A range does not start where nothing is any more.
        let mut p = pane(&["a", "b", "c", "d"]);
        p.click(0, NONE);
        p.loaded(&folder("/d"), Ok(files(&["b", "c", "d"])));
        p.click(2, SHIFT);
        assert_eq!(p.selected(), [0, 1, 2], "from where the focus is");
    }

    #[test]
    fn an_error_is_kept_and_shown() {
        let mut p = pane(&["a"]);
        p.loaded(&folder("/d"), Err("No permission".into()));
        assert_eq!((p.error(), p.loading()), (Some("No permission"), false));
        assert!(p.entries().is_empty() && p.rows().is_empty());
        p.loaded(&folder("/d"), Ok(files(&["a"])));
        assert_eq!((p.error(), p.entries().len()), (None, 1));
    }

    #[test]
    fn click_ctrl_shift() {
        let mut p = pane(&["a", "b", "c", "d", "e"]);
        p.click(1, NONE);
        p.click(2, NONE);
        assert_eq!(p.selected(), [2]);
        p.click(4, SHIFT);
        assert_eq!(p.selected(), [2, 3, 4]);
        p.click(0, SHIFT);
        assert_eq!((p.selected(), p.focused()), (vec![0, 1, 2], Some(0)));
        p.click(1, CTRL);
        assert_eq!(p.selected(), [0, 2]);
        p.click(4, CTRL);
        p.click(3, BOTH);
        assert_eq!(p.selected(), [0, 2, 3, 4]);
        p.click(99, NONE); // not there: nothing happens
        assert_eq!(p.selected(), [0, 2, 3, 4]);
    }

    #[test]
    fn step_and_extend() {
        let mut p = pane(&["a", "b", "c", "d"]);
        p.step(1, NONE);
        assert_eq!(p.selected(), [0]);
        p.step(1, SHIFT);
        p.step(1, SHIFT);
        assert_eq!(p.selected(), [0, 1, 2]);
        p.step(1, CTRL);
        assert_eq!((p.selected(), p.focused()), (vec![0, 1, 2], Some(3)));
        p.toggle_focused();
        assert_eq!(p.selected(), [0, 1, 2, 3]);
        p.step(isize::MAX, NONE);
        assert_eq!(p.selected(), [3]);
        p.step(isize::MIN, NONE);
        assert_eq!(p.selected(), [0]);
        p.step(-1, NONE);
        assert_eq!(p.focused(), Some(0));
        let mut end = pane(&["a", "b", "c"]);
        end.step(isize::MAX, NONE);
        assert_eq!(end.focused(), Some(2));
        let mut empty = pane(&[]);
        empty.step(1, NONE);
        empty.toggle_focused();
        assert_eq!(empty.focused(), None);
    }

    #[test]
    fn band_adds_or_replaces() {
        let mut p = pane(&["a", "b", "c", "d"]);
        p.click(0, NONE);
        p.band(&[1, 2], true);
        assert_eq!(p.selected(), [0, 1, 2]);
        p.band(&[2], true); // drawn back
        assert_eq!(p.selected(), [0, 2]);
        p.band_end();
        p.band(&[3], true); // another band keeps the first one's
        assert_eq!(p.selected(), [0, 2, 3]);
        p.band_end();
        p.band(&[1], false);
        assert_eq!(p.selected(), [1]);
        p.band(&[], false);
        assert!(p.selected().is_empty());
    }

    #[test]
    fn a_reload_during_a_band_forgets_what_is_gone() {
        let mut p = pane(&["a", "b", "c"]);
        p.click(0, NONE);
        p.band(&[2], true);
        assert_eq!(p.selected(), [0, 2]);
        p.loaded(&folder("/d"), Ok(files(&["b", "c"])));
        p.loaded(&folder("/d"), Ok(files(&["a", "b", "c"])));
        p.band(&[1], true); // the same band, drawn on
        assert_eq!(p.selected_paths(), [Path::new("/d/b")], "a was gone, and is not selected for having come back");
    }

    #[test]
    fn all_none_invert_and_matching() {
        let mut p = pane(&["a.rs", "b.txt", "C.RS"]);
        p.click(1, NONE);
        p.invert();
        assert_eq!(p.selected(), [0, 2]);
        p.select_all();
        assert_eq!(p.selected().len(), 3);
        assert_eq!(p.select_matching("*.rs"), 2);
        assert_eq!(p.selected(), [0, 2]);
        assert_eq!(p.select_matching(""), 0);
        assert!(p.selected().is_empty());
        p.select_all();
        p.select_none();
        assert!(p.selected().is_empty());
    }

    #[test]
    fn select_paths_now_or_with_the_next_listing() {
        let mut p = pane(&["a", "b"]);
        p.select_paths(&["/d/b".into()]);
        assert_eq!((p.selected(), p.focused()), (vec![1], Some(1)));
        p.select_paths(&["/d/new".into()]);
        p.loaded(&folder("/d"), Ok(files(&["a", "b"]))); // read before it was made
        assert_eq!(p.selected(), [1]);
        p.loaded(&folder("/d"), Ok(files(&["a", "b", "new"])));
        assert_eq!(p.selected(), [2]);
        // The user's own choice in the meantime wins.
        p.select_paths(&["/d/later".into()]);
        p.click(0, NONE);
        p.loaded(&folder("/d"), Ok(files(&["a", "later"])));
        assert_eq!(p.selected(), [0]);
    }

    #[test]
    fn a_path_that_never_comes_selects_once() {
        let mut p = pane(&["a", "b", "c"]);
        p.select_paths(&["/d/b".into(), "/d/never".into()]);
        assert_eq!((p.selected(), p.focused()), (vec![1], Some(1)));
        p.step(1, CTRL); // the focus alone
        for _ in 0..2 {
            p.loaded(&folder("/d"), Ok(files(&["a", "b", "c"])));
            assert_eq!((p.selected(), p.focused()), (vec![1], Some(2)), "a reload that finds no more of them changes nothing");
        }
        // Not before there are more of them than were found.
        p.loaded(&folder("/d"), Ok(files(&["a", "c"])));
        p.loaded(&folder("/d"), Ok(files(&["a", "b", "c"])));
        assert_eq!((p.selected(), p.focused()), (vec![], Some(2)));
        p.loaded(&folder("/d"), Ok(files(&["a", "b", "c", "never"])));
        assert_eq!((p.selected(), p.focused()), (vec![1, 3], Some(1)));
    }

    #[test]
    fn reveal_shows_a_hidden_one() {
        // Hidden by its dot, or by the folder's `.hidden` list.
        let listed = || vec![Entry { hidden: true, ..Entry::bare("/d/listed".into(), Kind::File) }, Entry::bare("/d/.dot".into(), Kind::File), Entry::bare("/d/a".into(), Kind::File)];
        for name in [".dot", "listed"] {
            let mut p = Pane::new(folder("/d"));
            p.reveal(Path::new("/d").join(name));
            p.loaded(&folder("/d"), Ok(listed()));
            assert_eq!((p.hidden(), p.selected_paths()), (true, vec![Path::new("/d").join(name)]), "{name}");
        }
        // One that is not hidden turns nothing on, and neither does a plain selection of a hidden one.
        let mut p = Pane::new(folder("/d"));
        p.reveal("/d/a".into());
        p.loaded(&folder("/d"), Ok(listed()));
        assert_eq!((p.hidden(), shown(&p), p.selected()), (false, vec!["a"], vec![0]));
        p.select_paths(&["/d/listed".into()]);
        p.loaded(&folder("/d"), Ok(listed()));
        assert_eq!((p.hidden(), p.selected()), (false, vec![0]));
    }

    #[test]
    fn type_ahead() {
        let mut p = pane(&["alpha", "README", "rust"]);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(p.type_ahead("r", at(0)), Some(1));
        assert!(p.typing(at(900)) && !p.typing(at(1100)));
        assert_eq!(p.type_ahead("u", at(500)), Some(2));
        assert_eq!(p.type_ahead("re", at(2000)), Some(1));
        assert_eq!(p.type_ahead("a", at(2900)), Some(1));
        assert_eq!((p.selected(), p.focused()), (vec![1], Some(1)));
        assert_eq!(p.type_ahead("a", at(4000)), Some(0));
        assert_eq!(p.type_ahead("zz", at(6000)), None);
        assert_eq!(p.selected(), [0]);
    }

    #[test]
    fn hidden_and_filter_change_what_is_shown_not_what_is_selected_elsewhere() {
        let mut p = pane(&[".h", "a", "b"]);
        assert_eq!(shown(&p), ["a", "b"]);
        p.set_hidden(true);
        assert_eq!(shown(&p), [".h", "a", "b"]);
        p.select_all();
        p.set_filter("a");
        assert_eq!((shown(&p), p.selected_paths()), (vec!["a"], vec![PathBuf::from("/d/a")]));
        p.set_hidden(false);
        p.set_filter("");
        assert_eq!((shown(&p), p.selected()), (vec!["a", "b"], vec![0, 1]));
        p.set_hidden(true);
        assert_eq!(p.selected(), [0, 1, 2]);
        // What comes back is in its place in the order.
        p.set_sort(Sort { descending: true, ..p.sort() });
        p.set_filter("a");
        p.set_filter("");
        assert_eq!(shown(&p), ["b", "a", ".h"]);
    }

    #[test]
    fn rows_have_headers_only_when_grouped() {
        let mut p = pane(&["a.rs", "b.txt", "c.rs", "d/"]);
        assert_eq!(p.rows(), [0, 1, 2, 3].map(Row::Item));
        p.click(1, NONE);
        assert_eq!(p.entries()[1].name, "a.rs");
        p.set_group(GroupBy::Kind);
        let header = |s: &str| Row::Header(s.into());
        assert_eq!(p.rows(), [header("Folder"), Row::Item(0), header("RS file"), Row::Item(1), Row::Item(2), header("TXT file"), Row::Item(3)]);
        assert_eq!((shown(&p), p.focused()), (vec!["d", "a.rs", "c.rs", "b.txt"], Some(1)));
        p.set_sort(Sort { descending: true, ..p.sort() });
        assert_eq!((shown(&p), p.focused(), p.selected()), (vec!["d", "c.rs", "a.rs", "b.txt"], Some(2), vec![2]));
    }

    #[test]
    fn a_folder_s_count_is_kept_by_its_path() {
        let mut p = pane(&["a/", "b/", ".h/"]);
        let items = |p: &Pane, name: &str| p.items(&Path::new("/d").join(name));
        p.counted("/d/b".as_ref(), 7);
        p.counted("/d/.h".as_ref(), 2); // not shown now
        assert_eq!([items(&p, "a"), items(&p, "b")], [None, Some(7)]);
        p.set_hidden(true);
        p.set_sort(Sort { descending: true, ..p.sort() });
        assert_eq!([items(&p, ".h"), items(&p, "b")], [Some(2), Some(7)]);
    }

    #[test]
    fn a_reload_keeps_the_counts_of_what_is_still_there() {
        let mut p = pane(&["a/", "b/"]);
        let items = |p: &Pane, name: &str| p.items(&Path::new("/d").join(name));
        p.counted("/d/a".as_ref(), 1);
        p.counted("/d/b".as_ref(), 7);
        p.loaded(&folder("/d"), Ok(files(&["b/", "c/"])));
        assert_eq!([items(&p, "a"), items(&p, "b"), items(&p, "c")], [None, Some(7), None]);
        // What is gone and comes back is counted anew.
        p.loaded(&folder("/d"), Ok(files(&["a/", "b/"])));
        assert_eq!([items(&p, "a"), items(&p, "b")], [None, Some(7)]);
        // Another place starts without them, and so does this one when it is come back to.
        p.go(folder("/e"));
        assert!(p.back());
        p.loaded(&folder("/d"), Ok(files(&["a/", "b/"])));
        assert_eq!(items(&p, "b"), None);
    }

    #[test]
    fn counting_every_folder_of_a_huge_one_is_quick() {
        let names: Vec<String> = (0..30_000).map(|i| format!("{i}/")).collect();
        let mut p = pane(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let paths: Vec<PathBuf> = p.entries().iter().map(|e| e.path.clone()).collect();
        let start = Instant::now();
        for (n, path) in paths.iter().enumerate() {
            p.counted(path, n as u64);
        }
        // A scan of the entries for each one took over five seconds.
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        assert_eq!(p.items(&paths[29_999]), Some(29_999));
    }

    /// How long the window waits for a huge folder: `cargo test --release -p file-explorer huge -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn huge() {
        let entries: Vec<Entry> = (0..200_000u64).map(|i| Entry { size: i * 7919 % 100_003, ..Entry::bare(format!("/d/Picture {}.jpg", i * 7919 % 200_003).into(), Kind::File) }).collect();
        let mut p = Pane::new(folder("/d"));
        let timed = |what: &str, p: &mut Pane, f: &mut dyn FnMut(&mut Pane)| {
            let t = Instant::now();
            f(p);
            println!("{what}: {:?}", t.elapsed());
        };
        let mut all = Some(entries);
        timed("loaded", &mut p, &mut |p| p.loaded(&folder("/d"), Ok(all.take().unwrap())));
        timed("filter", &mut p, &mut |p| p.set_filter("99"));
        timed("filter off", &mut p, &mut |p| p.set_filter(""));
        timed("by size", &mut p, &mut |p| p.set_sort(Sort { key: order::SortKey::Size, ..p.sort() }));
        timed("filter by size", &mut p, &mut |p| p.set_filter("99"));
        timed("group by the types' names", &mut p, &mut |p| {
            p.set_kind(mime::kind);
            p.set_group(GroupBy::Kind);
        });
        p.set_kind(order::by_extension);
        timed("group", &mut p, &mut |p| p.set_group(GroupBy::Kind));
        p.set_filter("");
        timed("select all", &mut p, &mut |p| p.select_all());
        timed("selected", &mut p, &mut |p| assert_eq!(p.selected().len(), 200_000));
    }

    #[test]
    fn what_is_listed_is_known_by_its_whole_path() {
        let place = Place::Search { root: "/d".into(), text: "a".into(), contents: false };
        let mut pane = Pane::new(place.clone());
        let hidden = Entry { hidden: true, ..Entry::bare("/d/.a".into(), Kind::File) };
        pane.loaded(&place, Ok(vec![Entry::bare("/d/one/a".into(), Kind::File), Entry::bare("/d/two/b".into(), Kind::File), hidden]));
        assert_eq!(pane.entries().len(), 2);
        // The one that is not shown too; and a name alone is nothing: it can be in many folders.
        assert!(pane.lists("/d/one/a".as_ref()) && pane.lists("/d/.a".as_ref()));
        assert!(!pane.lists("/d/two/a".as_ref()) && !pane.lists("/d/one/b".as_ref()));
    }
}
