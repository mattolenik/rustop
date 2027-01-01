//! A pane's state: where it is and was, what it lists, what is selected.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::ops::{Deref, DerefMut, Range};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

use crate::entry::{Entry, Kind};
use crate::mime;
use crate::order::{self, GroupBy, KindOf, Order, Ordered, Sort, SortKey};
use crate::place::Place;
use crate::search::{Ended, Search};
use crate::settings::FolderView;

/// How many places the history holds.
const HISTORY: usize = 100;

/// The icon sizes: how many there are, and which one a new pane has.
pub const ZOOMS: usize = 5;
pub const ZOOM: usize = 1;

/// How many selected entries a place left keeps, to be selected again when it is come back to:
/// more are forgotten, or a hundred places could each keep a huge folder's names.
const KEPT: usize = 10_000;

/// More entries than this are put in order on a thread: the window would stand still for it.
pub const HUGE: usize = 5_000;

/// More entries than this, selected or not at one key, have what is selected counted anew.
const MANY: usize = 100;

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

/// The selected paths, those not shown too, and which of the entries shown they are. That is asked for several times
/// a frame, and goes through all of a huge folder: it is worked out once, and again after either has changed.
#[derive(Default)]
struct Selected {
    paths: HashSet<PathBuf>,
    shown: OnceCell<Shown>,
}

/// The selected entries that are shown.
#[derive(Default)]
struct Shown {
    /// Another number whenever they may be others than before.
    rev: u64,
    indices: Vec<usize>,
    /// How many of them are files, and the bytes of those: more than a file system has fit in, so what is added can be taken off again.
    files: usize,
    bytes: u128,
}

impl Shown {
    fn bytes_of(e: &Entry) -> Option<u128> {
        (e.kind == Kind::File).then_some(e.size.into())
    }
}

/// One entry at a time, where what is shown of all need not be worked out anew.
impl Selected {
    /// `i`: its index.
    fn put(&mut self, i: usize, e: &Entry) {
        looked_at(1);
        if self.paths.contains(&e.path) {
            return;
        }
        self.paths.insert(e.path.clone());
        if let Some(shown) = self.shown.get_mut()
            && let Err(at) = shown.indices.binary_search(&i)
        {
            looked_at(shown.indices.len() - at);
            shown.rev = next_choice();
            shown.indices.insert(at, i);
            shown.files += Shown::bytes_of(e).is_some() as usize;
            shown.bytes += Shown::bytes_of(e).unwrap_or(0);
        }
    }

    fn take(&mut self, i: usize, e: &Entry) {
        looked_at(1);
        if self.paths.remove(&e.path)
            && let Some(shown) = self.shown.get_mut()
            && let Ok(at) = shown.indices.binary_search(&i)
        {
            shown.indices.remove(at);
            shown.rev = next_choice();
            looked_at(shown.indices.len() - at);
            shown.files -= Shown::bytes_of(e).is_some() as usize;
            shown.bytes -= Shown::bytes_of(e).unwrap_or(0);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many entries were looked at one by one, and how many indices moved for one: what the window's thread does for each key press or frame must not go through all of a huge folder.
    pub static LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn looked_at(_entries: usize) {
    #[cfg(test)]
    LOOKED_AT.set(LOOKED_AT.get() + _entries);
}

/// A rubber band being drawn, by path: a reload may move every index, and what is scrolled out of view is no longer among the drawn.
struct Band {
    /// What was selected when it began, if it adds to that.
    before: HashSet<PathBuf>,
    // shortcut: an item out of view is as it was when last drawn, so a band made narrower (in a grid) keeps the ones scrolled away; ask the view for every item's rect if that is felt.
    covered: HashSet<PathBuf>,
}

/// The last choice that was made in any pane: they are numbered.
static CHOICES: AtomicU64 = AtomicU64::new(0);

fn next_choice() -> u64 {
    CHOICES.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn last_choice() -> u64 {
    CHOICES.load(Ordering::Relaxed)
}

impl Deref for Selected {
    type Target = HashSet<PathBuf>;

    fn deref(&self) -> &HashSet<PathBuf> {
        &self.paths
    }
}

impl DerefMut for Selected {
    fn deref_mut(&mut self) -> &mut HashSet<PathBuf> {
        self.shown.take();
        &mut self.paths
    }
}

/// How the entries shown are put in place.
enum Put {
    /// They are in order already.
    AsTheyAre,
    /// So they were put in order.
    So(Ordered),
    /// In the pane's order: now, or by a thread if there are too many.
    InOrder,
}

/// A listing that is not shown yet.
enum Newer {
    None,
    ToSort(Vec<Entry>),
    Sorting,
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
    /// Since when no answer to that has come, while there is none.
    pub unanswered: Option<Instant>,
    /// It is not even asked: too many others give no answer.
    pub crowded_out: bool,
    /// Of the Trash: there is more in it, which cannot be restored.
    pub leftovers: bool,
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
    /// How many of those only the filter keeps out.
    filtered_out: usize,
    rows: Vec<Row>,
    /// The order that all of them are in, which is another than the pane's while a thread is at that.
    ordered: Ordered,
    /// From the thread that puts them in the pane's order. Dropped with the entries it was given.
    sorting: Option<Receiver<(Vec<Entry>, Ordered)>>,
    /// A newer listing of the place, in another order than the pane's: a thread is to put it in that, or is at it, before it is shown.
    newer: Newer,
    /// How many entries each counted folder has, by its path: a reload keeps them, another place does not.
    counts: HashMap<PathBuf, u64>,
    sort: Sort,
    group: GroupBy,
    kind: KindOf,
    hidden: bool,
    filter: String,
    /// By path, and also of entries not shown: they count again when they are.
    selected: Selected,
    focus: Option<usize>,
    /// Where a range starts.
    anchor: Option<usize>,
    /// While there is one.
    band: Option<Band>,
    /// The entries selected last with Shift, or by a click, all of which still are; and whether nothing else is.
    range: Option<(Range<usize>, bool)>,
    /// The number of the last choice made here, by the user: 0 if none was since it came to its place.
    choice: u64,
    /// To be selected once listed, and how many of them the last listing had.
    pending: Vec<PathBuf>,
    found: usize,
    /// Hidden files are shown if one of them is to be selected.
    reveal: bool,
    /// To have the focus once listed, whether it is selected or not.
    to_focus: Option<PathBuf>,
    /// What was typed to find a name, and when last.
    typed: Option<(String, Instant)>,
    /// The last key that moved the focus was one with Ctrl, which selected nothing: Space is for the selection then.
    roaming: bool,
    /// In the view of columns: the others beside this one, in no order, each with an id of its own for the worker.
    pub others: Vec<Pane>,
    /// The pointer was pressed on it when it was last drawn.
    pub pressed: bool,
    /// The search for the place shown, by the number that what it finds comes with. It stops when it is dropped.
    pub search: Option<(u64, Search)>,
    /// What there is to say of the entries found: that they are not all, say.
    remark: Option<String>,
    /// While a place that is no folder is shown, which has a view and an order of its own: those of the folders.
    of_folders: Option<(View, Sort)>,
    /// The name of one entry is a text field.
    pub renaming: Option<Renaming>,
    /// In a place that nothing watches: what a job took away of the entries, each with where it stood among them and
    /// with the path that went, its own or that of a folder it is in. That path being there again brings it back.
    taken: Vec<(usize, Entry, PathBuf)>,
    /// It has just come to its place, and the view that the folder is remembered with, if it is, is still to be put on.
    pub fresh: bool,
    /// How often the entries shown have become others, or more.
    arranged: u64,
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

/// Frees the entries of a huge folder, on a thread: that takes a moment, and the allocator keeps what they took, a
/// hundred megabytes and more, unless it is told to give it back to the system.
fn give_back(entries: Vec<Entry>, rest: Vec<(usize, Entry)>) {
    std::thread::spawn(move || {
        drop((entries, rest));
        // SAFETY: it takes no pointer, and may be called from any thread.
        unsafe { libc::malloc_trim(0) }
    });
}

/// Puts entries in an order, and reads first what their types are called if it goes by that. It blocks: for a thread.
pub fn put_in_order(entries: &mut [Entry], by: Order, kind: KindOf) -> Ordered {
    if by.by_kind() {
        mime::learn(entries);
    }
    order::arrange(entries, by, kind)
}

impl Pane {
    #[cfg(test)]
    pub fn new(place: Place) -> Pane {
        // Not the types' descriptions: what has been read of them is the same for all tests.
        Pane { kind: order::by_extension, ..Pane::with(place, Look::default()) }
    }

    pub fn with(place: Place, look: Look) -> Pane {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut pane = Pane {
            view: look.view,
            zoom: look.zoom,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            scroll: Scroll::Top,
            asked: Instant::now(),
            unanswered: None,
            crowded_out: false,
            leftovers: false,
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
            filtered_out: 0,
            rows: Vec::new(),
            ordered: Ordered { by: None, at: SystemTime::now(), heads: Vec::new() },
            sorting: None,
            newer: Newer::None,
            counts: HashMap::new(),
            sort: Sort { key: SortKey::Name, descending: false, folders_first: look.folders_first },
            group: GroupBy::None,
            kind: mime::kind,
            hidden: look.hidden,
            filter: String::new(),
            selected: Selected::default(),
            focus: None,
            anchor: None,
            band: None,
            range: None,
            choice: 0,
            pending: Vec::new(),
            found: 0,
            reveal: false,
            to_focus: None,
            typed: None,
            roaming: false,
            others: Vec::new(),
            pressed: false,
            search: None,
            remark: None,
            of_folders: None,
            renaming: None,
            taken: Vec::new(),
            fresh: true,
            arranged: 0,
        };
        pane.dress();
        pane
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    /// Shows another place, which is empty until `loaded`.
    pub fn go(&mut self, place: Place) {
        if self.focus_column(&place) {
            self.filtering = false;
            return;
        }
        if place != self.place {
            let left = self.left();
            let from = std::mem::replace(&mut self.place, place);
            self.came_from(from, left);
        }
        self.arrive();
    }

    /// The same place read again from nothing, or a search of the same folder in its place: no step of the history.
    pub fn again(&mut self, place: Place) {
        let own = (self.view, self.sort);
        self.place = place;
        self.arrive();
        (self.view, self.sort) = own;
    }

    /// The view and the order that the place begins with: the folders' share one, and a place whose
    /// entries are from many begins as a list.
    fn dress(&mut self) {
        (self.view, self.sort) = self.of_folders.take().unwrap_or((self.view, self.sort));
        if self.place.folder().is_none() {
            self.of_folders = Some((self.view, self.sort));
            self.view = View::List;
            self.others.clear();
        }
        if matches!(self.place, Place::Recent | Place::Trash) {
            self.sort = Sort { key: SortKey::Deleted, descending: true, folders_first: false }; // last used or deleted first
        }
    }

    /// A step of the history.
    fn came_from(&mut self, place: Place, left: Left) {
        self.back.push((place, left));
        if self.back.len() > HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    /// The places that the view of columns shows, from the left: those above the pane's from a root
    /// on (`home` if it is under that), its own, and the folder that is all there is selected in it.
    pub fn columns(&self, home: &Path) -> Vec<Place> {
        let mut places = match &self.place {
            Place::Folder(folder) => {
                let root = if folder.starts_with(home) { home } else { Path::new("/") };
                let mut way: Vec<Place> = folder.ancestors().take_while(|above| above.starts_with(root)).map(|above| Place::Folder(above.into())).collect();
                way.reverse();
                way
            }
            place => vec![place.clone()],
        };
        places.extend(self.chosen_folder().map(|folder| Place::Folder(folder.into())));
        places
    }

    /// The column of a place, if it is there: the pane itself, or one beside it.
    pub fn column(&mut self, place: &Place) -> Option<&mut Pane> {
        self.part_mut(|part| part.place == *place)
    }

    /// The pane itself, or the first column beside it, that this holds for: a name's field and a job's end are
    /// of a column that need not have the focus any more.
    pub fn part_mut(&mut self, which: impl Fn(&Pane) -> bool) -> Option<&mut Pane> {
        if which(self) { Some(self) } else { self.others.iter_mut().find(|other| which(other)) }
    }

    /// Whether a listing of this place is for it.
    pub fn shows(&self, place: &Place) -> bool {
        self.place == *place || self.others.iter().any(|other| other.place == *place)
    }

    /// The pane, and the columns beside it.
    pub fn all(&self) -> impl Iterator<Item = &Pane> {
        std::iter::once(self).chain(&self.others)
    }

    /// Whether `wanted` will take a column away, and with it a name that waits there.
    pub fn drops_a_column(&self, home: &Path) -> bool {
        if self.others.is_empty() {
            return false;
        }
        let places = if self.view == View::Columns { self.columns(home) } else { Vec::new() };
        self.others.iter().any(|other| other.place == self.place || !places.contains(&other.place))
    }

    /// Has the columns that `columns` names beside it, and no others: in another view, none. The
    /// answer is what is still to be listed of them, and for which `Pane::id`.
    pub fn wanted(&mut self, home: &Path) -> Vec<(u64, Place)> {
        if self.view != View::Columns {
            self.others.clear();
            return Vec::new();
        }
        let places = self.columns(home);
        let (kept, gone): (Vec<Pane>, Vec<Pane>) = std::mem::take(&mut self.others).into_iter().partition(|other| other.place != self.place && places.contains(&other.place));
        self.others = kept;
        // A new one has the id of one that went: of the folders gone through with a held key the worker reads the last.
        let mut ids = gone.into_iter().map(|other| other.id);
        let mut wanted = Vec::new();
        for place in &places {
            if !self.shows(place) {
                let look = Look { view: self.view, zoom: self.zoom, hidden: self.hidden, folders_first: true };
                let mut new = Pane { sort: self.sort, group: self.group, kind: self.kind, fresh: false, ..Pane::with(place.clone(), look) };
                new.id = ids.next().unwrap_or(new.id);
                wanted.push((new.id, place.clone()));
                self.others.push(new);
            }
        }
        let own = places.iter().position(|place| *place == self.place);
        for other in &mut self.others {
            let at = places.iter().position(|place| *place == other.place);
            if at > own {
                // Its focus stays, for when it is come back to.
                if !other.selected.is_empty() {
                    other.select_none();
                }
            } else if let Some(next) = at.and_then(|at| places.get(at + 1)?.folder()) {
                other.lead_to(next);
            }
        }
        wanted
    }

    /// Selects the one entry that the next column is of, if it is not that already.
    fn lead_to(&mut self, next: &Path) {
        let only = |mut paths: std::collections::hash_set::Iter<PathBuf>| paths.len() == 1 && paths.next().is_some_and(|path| path == next);
        if !only(self.selected.iter()) && self.pending != [next] {
            self.selected.clear();
            self.select_paths(&[next.into()]);
            self.scroll = Scroll::Focus;
        }
    }

    /// The pane's place is that of another column now, at once and with all that is listed and
    /// selected there; what it showed is a column beside it. False if there is no such column.
    pub fn focus_column(&mut self, place: &Place) -> bool {
        let Some(n) = self.others.iter().position(|other| other.place == *place) else { return false };
        let left = self.left();
        if !self.filter.is_empty() {
            self.set_filter("");
        }
        let mut other = self.others.swap_remove(n);
        std::mem::swap(self, &mut other);
        // What is the pane's, whatever it shows. (An empty filter's field stays: without it the rows would move under the pointer.)
        std::mem::swap(&mut self.id, &mut other.id);
        std::mem::swap(&mut self.back, &mut other.back);
        std::mem::swap(&mut self.forward, &mut other.forward);
        std::mem::swap(&mut self.others, &mut other.others);
        std::mem::swap(&mut self.filtering, &mut other.filtering);
        self.came_from(other.place.clone(), left);
        self.others.push(other);
        true
    }

    /// The focus goes to the column at the left; false if there is none.
    pub fn left_column(&mut self, home: &Path) -> bool {
        let places = self.columns(home);
        let left = places.iter().position(|place| *place == self.place).and_then(|own| places.get(own.checked_sub(1)?));
        let went = left.is_some_and(|left| self.focus_column(left));
        if went {
            self.scroll = Scroll::Focus;
        }
        went
    }

    /// The focus goes into the selected folder's column: to what had it there before, or else to the
    /// first entry. False if no folder is selected.
    pub fn right_column(&mut self) -> bool {
        let Some(folder) = self.chosen_folder().map(|folder| Place::Folder(folder.into())) else { return false };
        let went = self.focus_column(&folder);
        if went {
            self.click(self.focus.unwrap_or(0), Mods::default());
            self.scroll = Scroll::Focus;
        }
        went
    }

    /// The folder that is all there is selected.
    pub fn chosen_folder(&self) -> Option<&Path> {
        let [i] = self.selection().indices[..] else { return None };
        Some(&self.entries[i]).filter(|e| e.kind == Kind::Folder).map(|e| e.path.as_path())
    }

    pub fn back(&mut self) -> bool {
        self.jump(-1)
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
        if !left.selected.is_empty() {
            self.chosen(); // it was, when the place was left
        }
        (self.pending, self.to_focus) = (left.selected, left.focus);
        true
    }

    fn left(&self) -> Left {
        let selected = Some(self.selected_paths()).filter(|paths| paths.len() <= KEPT).unwrap_or_default();
        Left { selected, focus: self.focus.and_then(|i| Some(self.entries.get(i)?.path.clone())) }
    }

    fn arrive(&mut self) {
        self.loading = true;
        self.unanswered = None;
        self.error = None;
        self.scroll = Scroll::Top;
        self.fresh = true;
        // The filter is empty in another place, so its field goes too.
        (self.filtering, self.starting) = (false, false);
        (self.search, self.remark) = (None, None);
        self.dress();
        self.filter.clear();
        self.typed = None;
        self.renaming = None;
        self.taken.clear();
        self.counts.clear();
        self.counting.clear(); // a search is not `loaded`, which does it for a folder
        self.select_none();
        (self.focus, self.anchor, self.choice) = (None, None, 0);
        self.arrange(Some(Vec::new()), Put::AsTheyAre);
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    /// How long the place has been asked for, without an answer. (A column is asked for as it is made.)
    pub fn waited(&self) -> Duration {
        self.unanswered.unwrap_or(self.asked).elapsed()
    }

    /// Whether an answer about the place is still to come.
    pub fn asks(&self) -> bool {
        self.loading && !self.searching() || self.unanswered.is_some()
    }

    /// Whether the place was asked for so long ago that it seems to give no answer at all.
    pub fn silent(&self) -> bool {
        self.asks() && self.waited() >= crate::ui::SILENT
    }

    /// Whether it can still be that it is only slow to answer.
    pub fn slow(&self) -> bool {
        self.waited() < crate::ui::DEAD
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The listing of `place`, in no order.
    pub fn loaded(&mut self, place: &Place, result: Result<Vec<Entry>, String>) {
        self.listed(place, result, None);
    }

    /// The listing of `place`, the first or a later one, and how it was put in order, if it was; dropped if another
    /// place is shown by now.
    pub fn listed(&mut self, place: &Place, result: Result<Vec<Entry>, String>, ordered: Option<Ordered>) {
        if *place != self.place {
            if let Some(other) = self.others.iter_mut().find(|other| other.place == *place) {
                other.listed(place, result, ordered);
            }
            return;
        }
        let first = std::mem::take(&mut self.loading);
        self.unanswered = None;
        self.counting.clear(); // a folder may hold more by now
        self.taken.clear(); // read anew, it is as the disk has it
        let entries = match result {
            Ok(entries) => entries,
            Err(e) => {
                // What was selected is so again once it can be read.
                let focus = self.focus.and_then(|i| self.entries.get(i)).map(|e| e.path.clone()).or(self.to_focus.take());
                self.arrange(Some(Vec::new()), Put::InOrder);
                (self.error, self.to_focus) = (Some(e), focus);
                return;
            }
        };
        self.error = None;
        let put = ordered.filter(|ordered| ordered.by == Some(self.order())).map_or(Put::InOrder, Put::So);
        // Another pane's order: what there is stays, in this one's, until a thread has put the new listing in it.
        if matches!(put, Put::InOrder) && entries.len() > HUGE && self.huge() && self.ordered.by == Some(self.order()) {
            self.newer = Newer::ToSort(entries);
            return;
        }
        self.show_listing(entries, put);
        if first && self.focus.is_some() {
            self.scroll = Scroll::Focus;
        }
    }

    /// Lists these in place of what there was, of which what is still there stays selected.
    fn show_listing(&mut self, entries: Vec<Entry>, put: Put) {
        if !self.selected.is_empty() || !self.counts.is_empty() || self.band.is_some() {
            // (By their bytes: a path is slow to compare.)
            let there: HashSet<&OsStr> = entries.iter().map(|e| e.path.as_os_str()).collect();
            self.selected.retain(|path| there.contains(path.as_os_str()));
            self.counts.retain(|path, _| there.contains(path.as_os_str()));
            // What was selected when a rubber band began, too: the band puts it back.
            if let Some(band) = &mut self.band {
                band.before.retain(|path| there.contains(path.as_os_str()));
                band.covered.retain(|path| there.contains(path.as_os_str()));
            }
        }
        self.arrange(Some(entries), put);
        self.select_pending();
    }

    /// Whether the search shown is still looking.
    pub fn searching(&self) -> bool {
        self.loading && matches!(self.place, Place::Search { .. })
    }

    /// What there is to say of the entries, beside how many they are.
    pub fn remark(&self) -> Option<&str> {
        self.remark.as_deref()
    }

    /// More that the search has found. Until it ends they are in the order they come, without headings.
    pub fn found(&mut self, new: Vec<Entry>) {
        self.arranged += 1;
        self.ordered.by = None;
        self.selected.shown.take();
        for e in new {
            let rank = self.entries.len() + self.rest.len();
            if self.passes(&e) {
                self.rows.push(Row::Item(self.entries.len()));
                self.ranks.push(rank);
                self.entries.push(e);
            } else {
                self.filtered_out += usize::from(self.hidden || !e.hidden);
                self.rest.push((rank, e));
            }
        }
    }

    /// The search has ended: what it found is put in order, once. A failure is only a remark where something was found
    /// all the same.
    pub fn ended(&mut self, how: Ended) {
        self.loading = false;
        match how {
            Err(why) if self.entries.is_empty() && self.rest.is_empty() => self.error = Some(why),
            Err(why) => self.remark = Some(why),
            Ok(remark) => self.remark = remark,
        }
        self.arrange(None, Put::InOrder);
        self.select_pending();
        if self.focus.is_some() {
            self.scroll = Scroll::Focus;
        }
    }

    /// In a place that nothing watches (a search, Recent): what became of things that a job took from their places
    /// or put there, each by the path it had. One that is gone is no longer listed, nor is what was in it; one that
    /// has another path is listed by that, and what is in it under that; and what was taken out so is listed again,
    /// where it stood, once the thing that went is there again. Paths alone are compared: the disk is not asked here.
    /// The answer is what is listed again because the folder it was in is there again, which can be another by the same
    /// name: whether they are there is to be looked at.
    #[must_use]
    pub fn became(&mut self, changes: &[(PathBuf, Option<Entry>)]) -> Vec<PathBuf> {
        if !matches!(self.place, Place::Search { .. } | Place::Recent) {
            return Vec::new();
        }
        // The last said of a path counts, for all that follows: a move is told of twice if it ended elsewhere than planned.
        let now: HashMap<&Path, Option<&Entry>> = changes.iter().map(|(was, now)| (was.as_path(), now.as_ref())).collect();
        let there = |path: &Path| now.get(path).is_some_and(|now| now.is_some_and(|now| now.path == path));
        // Of a listed path: the thing that went, which is itself or a folder above it, and what that is now.
        let went = |path: &'_ Path| -> Option<(PathBuf, Option<&Entry>)> {
            path.ancestors().find_map(|above| now.get(above).filter(|now| now.is_none_or(|now| now.path != above)).map(|now| (above.to_owned(), *now)))
        };
        // What was taken out and is, or is in, something that has another path now goes by that one, and is asked about
        // there: the answer that took it out may have looked where its folder no longer was.
        let mut unseen = Vec::new();
        for (_, e, by) in &mut self.taken {
            let Some((was, Some(new))) = went(&e.path) else { continue };
            let moved = |path: &Path| path.strip_prefix(&was).map_or_else(|_| path.to_owned(), |rest| new.path.join(rest));
            (e.path, *by) = (moved(&e.path), moved(by));
            if !unseen.contains(by) {
                unseen.push(by.clone());
            }
        }
        if unseen.is_empty() && !self.taken.iter().any(|(_, _, by)| there(by)) && !self.entries.iter().chain(self.rest.iter().map(|(_, e)| e)).any(|e| went(&e.path).is_some()) {
            return Vec::new();
        }
        let (back, taken): (Vec<_>, Vec<_>) = std::mem::take(&mut self.taken).into_iter().partition(|(_, _, by)| there(by));
        self.taken = taken;
        let mut all: Vec<(usize, Entry)> = self.ranks.iter().copied().zip(self.entries.iter().cloned()).chain(self.rest.iter().cloned()).collect();
        all.sort_by_key(|(rank, _)| *rank);
        let mut kept = Vec::with_capacity(all.len());
        // Selected again after them all: one can get the path that another is still to leave.
        let mut selected = Vec::new();
        let mut moved = false;
        for (rank, e) in all {
            match went(&e.path) {
                None => kept.push(e),
                Some((by, None)) => {
                    self.selected.remove(&e.path);
                    self.taken.push((rank, e, by));
                }
                Some((was, Some(new))) => {
                    let new = match e.path.strip_prefix(&was) {
                        // In a folder that moved: under the folder's new path.
                        Ok(rest) if !rest.as_os_str().is_empty() => Entry { path: new.path.join(rest), ..e.clone() },
                        // When it was used last, in Recent, is not the file's own to tell.
                        _ => Entry { deleted: e.deleted, ..new.clone() },
                    };
                    // Selected it stays, and nothing else is for it.
                    if self.selected.remove(&e.path) {
                        selected.push(new.path.clone());
                    }
                    // A name being typed is still this item's, and so is the one that Tab goes on to.
                    if let Some(name) = &mut self.renaming {
                        // Left as it was, it is the new name's field: given, it would else put the old one back.
                        if name.path == e.path && !name.changed() {
                            name.was = new.name.to_string_lossy().into_owned();
                            name.text.clone_from(&name.was);
                        }
                        for path in [Some(&mut name.path), name.then.as_mut()].into_iter().flatten().filter(|path| **path == e.path) {
                            path.clone_from(&new.path);
                        }
                    }
                    kept.push(new);
                    moved = true;
                }
            }
        }
        self.selected.extend(selected);
        unseen.extend(back.iter().filter(|(_, e, by)| e.path != *by).map(|(_, e, _)| e.path.clone()));
        for (rank, e, _) in back {
            kept.insert(rank.min(kept.len()), e);
        }
        // One that took the place of another listed one is listed once.
        if moved {
            let mut seen = HashSet::new();
            kept.retain(|e| seen.insert(e.path.clone()));
        }
        self.arrange(Some(kept), Put::AsTheyAre);
        unseen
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

    /// Another number whenever the entries shown are others than before, or more: what is worked out of all of them
    /// is good for as long as this is the same.
    pub fn arranged(&self) -> u64 {
        self.arranged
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
        self.others.iter_mut().for_each(|other| other.set_sort(by));
        self.sort = by;
        self.arrange(None, Put::InOrder);
    }

    /// Folders before files, or among them. Recent and the Trash have an order of their own, which stays.
    pub fn set_folders_first(&mut self, on: bool) {
        if let Some((_, sort)) = &mut self.of_folders {
            sort.folders_first = on;
        }
        if !matches!(self.place, Place::Recent | Place::Trash) {
            self.set_sort(Sort { folders_first: on, ..self.sort });
        }
    }

    pub fn group(&self) -> GroupBy {
        self.group
    }

    pub fn set_view(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.others.clear(); // the columns, which only that view has
            self.scroll = if self.focus.is_some() { Scroll::Focus } else { Scroll::Top };
        }
    }

    pub fn set_zoom(&mut self, zoom: usize) {
        self.zoom = zoom;
        self.others.iter_mut().for_each(|other| other.zoom = zoom);
    }

    /// The view and the icon size that folders have from now on: a place that is none keeps its list, and goes back to them.
    pub fn set_folders_view(&mut self, view: View, zoom: usize) {
        match &mut self.of_folders {
            Some((of_folders, _)) => *of_folders = view,
            None => self.set_view(view),
        }
        self.set_zoom(zoom);
    }

    /// How its folder is looked at, to be remembered.
    pub fn folder_view(&self) -> FolderView {
        FolderView { view: self.view, zoom: self.zoom, sort: self.sort.key, descending: self.sort.descending, group: self.group }
    }

    /// Looks at its folder so.
    pub fn put_on(&mut self, as_it_was: FolderView) {
        let FolderView { view, zoom, sort, descending, group } = as_it_was;
        self.set_view(view);
        self.set_zoom(zoom);
        self.group = group;
        self.set_sort(Sort { key: sort, descending, ..self.sort });
    }

    pub fn set_group(&mut self, by: GroupBy) {
        self.others.iter_mut().for_each(|other| other.set_group(by));
        self.group = by;
        self.arrange(None, Put::InOrder);
    }

    /// Whether hidden files are shown.
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    pub fn set_hidden(&mut self, show: bool) {
        for other in &mut self.others {
            other.set_hidden(show);
            other.select_wanted(); // where it leads to may have been hidden
        }
        self.hidden = show;
        self.arrange(None, Put::AsTheyAre);
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// How many entries there would be without the filter.
    pub fn unfiltered(&self) -> usize {
        self.entries.len() + self.filtered_out
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = text.into();
        self.arrange(None, Put::AsTheyAre);
    }

    /// The order that is asked of the entries.
    pub fn order(&self) -> Order {
        Order { sort: self.sort, group: self.group }
    }

    /// Whether the order goes by the kinds and changes here with what they are called. (Before a thread puts entries
    /// in order it reads what their types are called.)
    pub fn by_kind(&self) -> bool {
        self.order().by_kind() && !self.huge()
    }

    /// Whether there are too many entries to be put in order while the window waits.
    fn huge(&self) -> bool {
        self.entries.len() + self.rest.len() > HUGE
    }

    /// Whether the entries are still being put in the order asked for.
    pub fn sorting(&self) -> bool {
        self.sorting.is_some() || matches!(self.newer, Newer::ToSort(_))
    }

    /// Has a thread put the entries in the pane's order if they are not, and takes what it has done; so do the columns
    /// beside it. To be called again when the thread calls `wake`.
    pub fn keep_ordered(&mut self, wake: &(impl Fn() + Clone + Send + 'static)) {
        self.others.iter_mut().for_each(|other| other.keep_ordered(wake));
        match self.sorting.as_ref().map(Receiver::try_recv) {
            Some(Ok((entries, ordered))) => {
                // As `ended` does where it puts them in order itself.
                let found = self.ordered.by.is_none() && matches!(self.place, Place::Search { .. });
                match self.newer {
                    Newer::Sorting => self.show_listing(entries, Put::So(ordered)),
                    _ => self.arrange(Some(entries), Put::So(ordered)),
                }
                if found && self.focus.is_some() {
                    self.scroll = Scroll::Focus;
                }
            }
            Some(Err(TryRecvError::Empty)) if !matches!(self.newer, Newer::ToSort(_)) => return, // another order asked for meanwhile is the next one's
            Some(Err(TryRecvError::Empty)) => {}
            // It panicked: left as they are, they are at least shown.
            Some(Err(TryRecvError::Disconnected)) => (self.sorting, self.newer, self.ordered.by) = (None, Newer::None, Some(self.order())),
            None => {}
        }
        let mut entries: Vec<Entry> = match std::mem::replace(&mut self.newer, Newer::None) {
            Newer::ToSort(entries) => {
                self.newer = Newer::Sorting;
                entries
            }
            // (What a search finds is put in order once it ends.)
            _ if self.loading || self.ordered.by == Some(self.order()) => return,
            _ => self.entries.iter().chain(self.rest.iter().map(|(_, e)| e)).cloned().collect(),
        };
        let (done, sorting) = channel();
        let (order, kind, wake) = (self.order(), self.kind, wake.clone());
        self.sorting = Some(sorting);
        std::thread::spawn(move || {
            let ordered = put_in_order(&mut entries, order, kind);
            if done.send((entries, ordered)).is_ok() {
                wake();
            }
        });
    }

    pub fn set_kind(&mut self, kind: KindOf) {
        self.others.iter_mut().for_each(|other| other.set_kind(kind));
        self.kind = kind;
        self.arrange(None, Put::InOrder);
    }

    fn passes(&self, e: &Entry) -> bool {
        (self.hidden || !e.hidden) && order::passes(&self.filter, &e.name)
    }

    /// Lists these entries, or again the ones there are, with the focus and the anchor on the
    /// entries they were on. If the focused one is not in a new listing the focus stays where it
    /// was in the list, so that the keys go on from there.
    fn arrange(&mut self, new: Option<Vec<Entry>>, put: Put) {
        self.arranged += 1;
        let path = |i: Option<usize>| Some(self.entries.get(i?)?.path.clone());
        let (focus, anchor) = (path(self.focus), path(self.anchor));
        // Only where the entry is gone: one that is hidden or filtered out has no place to keep.
        let place = self.focus.filter(|_| new.is_some());
        let other = new.is_some();
        if other {
            (self.sorting, self.newer) = (None, Newer::None); // of those there were
        }
        self.range = None;

        let huge = self.huge();
        let (ranks, old, rest) = (std::mem::take(&mut self.ranks), std::mem::take(&mut self.entries), std::mem::take(&mut self.rest));
        let mut all = match new {
            Some(new) => {
                if huge {
                    give_back(old, rest);
                }
                new
            }
            None => {
                let mut old: Vec<(usize, Entry)> = ranks.into_iter().zip(old).chain(rest).collect();
                old.sort_by_key(|(rank, _)| *rank);
                old.into_iter().map(|(_, e)| e).collect()
            }
        };
        match put {
            Put::So(ordered) => self.ordered = ordered,
            Put::InOrder if all.len() <= HUGE => self.ordered = order::arrange(&mut all, self.order(), self.kind),
            // Until `keep_ordered` has them so, they are listed as they come, or stay in the order they had.
            Put::InOrder if other || self.ordered.by.is_none() => self.ordered = Ordered { by: None, at: SystemTime::now(), heads: Vec::new() },
            Put::InOrder => {}
            // (Those in no order would have one at nearly each entry.)
            Put::AsTheyAre if other => {
                let group = if self.ordered.by.is_none() { GroupBy::None } else { self.group };
                self.ordered.heads = order::heads(&all, group, self.ordered.at, self.kind);
            }
            Put::AsTheyAre => {}
        }
        // More comes after these: what a search finds has no headings until it ends.
        if self.searching() {
            self.ordered.heads.clear();
        }
        self.filtered_out = 0;
        for (rank, e) in all.into_iter().enumerate() {
            if self.passes(&e) {
                self.ranks.push(rank);
                self.entries.push(e);
            } else {
                self.filtered_out += usize::from(self.hidden || !e.hidden);
                self.rest.push((rank, e));
            }
        }

        self.rows.clear();
        let mut heads = self.ordered.heads.iter().peekable();
        for (i, rank) in self.ranks.iter().enumerate() {
            // The last heading at or before it; one with nothing shown under it is passed over.
            let mut head = None;
            while let Some((_, title)) = heads.next_if(|(at, _)| at <= rank) {
                head = Some(title);
            }
            self.rows.extend(head.map(|title| Row::Header(title.clone())));
            self.rows.push(Row::Item(i));
        }

        let find = |path: Option<PathBuf>| path.and_then(|p| self.entries.iter().position(|e| e.path.as_os_str() == p.as_os_str()));
        let last = self.entries.len().checked_sub(1);
        (self.focus, self.anchor) = (find(focus).or(place.min(last)), find(anchor));
        self.selected.shown.take();
    }

    /// Plain: only this one. Ctrl: this one on or off. Shift: from the anchor to this one, with
    /// Ctrl beside what is selected.
    pub fn click(&mut self, i: usize, mods: Mods) {
        let Some(e) = self.entries.get(i) else { return };
        let before = self.range.take();
        if mods.shift {
            self.chosen();
            let from = *self.anchor.get_or_insert(self.focus.unwrap_or(i));
            let now = from.min(i)..from.max(i) + 1;
            // Only what is another than before is looked at: a range can be all of a huge folder.
            let had = match before {
                Some((had, alone)) if alone || mods.ctrl => had,
                _ => {
                    if !mods.ctrl {
                        self.selected.clear();
                    }
                    0..0
                }
            };
            // Many at once are not counted one by one, each of which moves all that come after it.
            if had.start.abs_diff(now.start) + had.end.abs_diff(now.end) > MANY {
                self.selected.shown.take();
            }
            if !mods.ctrl {
                had.clone().filter(|n| !now.contains(n)).for_each(|n| self.selected.take(n, &self.entries[n]));
            }
            now.clone().filter(|n| !had.contains(n)).for_each(|n| self.selected.put(n, &self.entries[n]));
            self.range = Some((now, !mods.ctrl));
        } else {
            let path = e.path.clone();
            self.chosen();
            if !mods.ctrl {
                self.selected.clear();
                self.range = Some((i..i + 1, true));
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
            (self.focus, self.roaming, self.choice) = (Some(to), true, next_choice());
        } else {
            self.click(to, mods);
        }
    }

    pub fn toggle_focused(&mut self) {
        if let Some(i) = self.focus {
            let roaming = self.roaming;
            self.click(i, Mods { ctrl: true, shift: false });
            self.roaming = roaming; // the next one can be toggled too
        }
    }

    /// Whether Ctrl and a key moved the focus last, and selected nothing.
    pub fn roaming(&self) -> bool {
        self.roaming
    }

    /// Puts the focus on a selected entry, if it is on none: on the first. False if nothing is selected.
    pub fn focus_selected(&mut self) -> bool {
        let focus = self.focus.filter(|&i| self.is_selected(i)).or_else(|| self.selected().first().copied());
        self.focus = focus.or(self.focus);
        focus.is_some()
    }

    pub fn focused(&self) -> Option<usize> {
        self.focus
    }

    pub fn is_selected(&self, i: usize) -> bool {
        self.entries.get(i).is_some_and(|e| self.selected.contains(&e.path))
    }

    /// The selected entries that are shown.
    pub fn selected(&self) -> Vec<usize> {
        self.selection().indices.clone()
    }

    /// The bytes of the files among them; None if there are only folders.
    pub fn selected_bytes(&self) -> Option<u64> {
        let shown = self.selection();
        (shown.files > 0).then(|| shown.bytes.try_into().unwrap_or(u64::MAX))
    }

    fn selection(&self) -> &Shown {
        self.selected.shown.get_or_init(|| {
            // After a plain click or step it is the focused one, and the others need not be looked at.
            let only = self.focus.filter(|&i| self.selected.len() == 1 && self.is_selected(i));
            let indices: Vec<usize> = match only {
                Some(i) => vec![i],
                None if self.selected.is_empty() => Vec::new(),
                None => {
                    looked_at(self.entries.len());
                    (0..self.entries.len()).filter(|&i| self.is_selected(i)).collect()
                }
            };
            let bytes = || indices.iter().filter_map(|&i| Shown::bytes_of(&self.entries[i]));
            let (files, bytes) = (bytes().count(), bytes().sum());
            Shown { rev: next_choice(), indices, files, bytes }
        })
    }

    /// Another number whenever the selected entries that are shown may be others than before: quick, where asking
    /// `selects` every frame is not.
    pub fn selection_rev(&self) -> u64 {
        self.selection().rev
    }

    /// Whether exactly these are the selected entries that are shown.
    pub fn selects(&self, paths: &HashSet<PathBuf>) -> bool {
        let shown = &self.selection().indices;
        looked_at(shown.len());
        shown.len() == paths.len() && shown.iter().all(|&i| paths.contains(&self.entries[i].path))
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

    /// Which of the items drawn a rubber band covers now; the others are as they were. `add` keeps what was selected
    /// when it began. True if that changed anything.
    pub fn band(&mut self, drawn: impl IntoIterator<Item = (usize, bool)>, add: bool) -> bool {
        let mut changed = self.band.is_none();
        let mut band = self.band.take().unwrap_or_else(|| {
            let before = if add { self.selected.paths.clone() } else { self.selected.clear(); HashSet::new() };
            Band { before, covered: HashSet::new() }
        });
        for (i, covers) in drawn {
            let Some(e) = self.entries.get(i).filter(|e| band.covered.contains(&e.path) != covers) else { continue };
            changed = true;
            if covers {
                band.covered.insert(e.path.clone());
                self.selected.put(i, e);
            } else {
                band.covered.remove(&e.path);
                if !band.before.contains(&e.path) {
                    self.selected.take(i, e);
                }
            }
        }
        if changed {
            self.chosen();
        }
        self.band = Some(band);
        changed
    }

    /// The rubber band was let go: the next `band` is another one.
    pub fn band_end(&mut self) {
        self.band = None;
    }

    /// Selects only these, as soon as a listing has them; until then the selection stays. It is no choice of the user's.
    pub fn select_paths(&mut self, paths: &[PathBuf]) {
        let choice = self.choice;
        self.chosen();
        self.pending = paths.to_vec();
        self.select_pending();
        self.choice = choice;
    }

    /// The number of the last choice the user made here, to be compared with `last_choice`.
    pub fn choice(&self) -> u64 {
        self.choice
    }

    /// Selects this one once it is listed, and shows hidden files if it is one of them: a path
    /// that was typed or given, which is to be seen.
    pub fn reveal(&mut self, path: PathBuf) {
        self.reveal_all(vec![path]);
    }

    pub fn reveal_all(&mut self, paths: Vec<PathBuf>) {
        self.chosen();
        (self.pending, self.reveal) = (paths, true);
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
        let (pending, reveal, choice) = (std::mem::take(&mut self.pending), self.reveal, self.choice);
        self.select_only(|e| wanted.contains(&e.path));
        self.choice = choice; // that was made when they were asked for
        if reveal {
            self.scroll = Scroll::Focus;
        }
        if found < pending.len() {
            (self.pending, self.found, self.reveal) = (pending, found, reveal); // the rest may be in the next listing
        }
    }

    fn select_only(&mut self, which: impl Fn(&Entry) -> bool) -> usize {
        self.chosen();
        let found: Vec<usize> = (0..self.entries.len()).filter(|&i| which(&self.entries[i])).collect();
        *self.selected = found.iter().map(|&i| self.entries[i].path.clone()).collect();
        if let Some(&first) = found.first() {
            (self.focus, self.anchor) = (Some(first), Some(first));
        }
        found.len()
    }

    /// A choice was made: it ends a rubber band, and what was still to be selected no longer is. (A menu opened for
    /// what is selected is one too.)
    pub fn chosen(&mut self) {
        (self.band, self.range, self.roaming, self.choice) = (None, None, false, next_choice());
        self.pending.clear();
        (self.found, self.reveal, self.to_focus) = (0, false, None);
    }

    /// The paths of all that is listed, shown or not.
    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.entries.iter().chain(self.rest.iter().map(|(_, e)| e)).map(|e| &e.path)
    }

    /// Whether anything listed is at this path, shown or not.
    pub fn lists(&self, path: &Path) -> bool {
        looked_at(self.entries.len() + self.rest.len());
        self.paths().any(|listed| listed == path)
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

    /// A rubber band over exactly these, all that is listed being in view.
    fn band(p: &mut Pane, hit: &[usize], add: bool) {
        p.band((0..p.entries.len()).map(|i| (i, hit.contains(&i))).collect::<Vec<_>>(), add);
    }

    fn became(p: &mut Pane, changes: &[(PathBuf, Option<Entry>)]) {
        drop(p.became(changes));
    }

    fn shown(p: &Pane) -> Vec<&str> {
        p.entries().iter().map(|e| e.name.to_str().unwrap()).collect()
    }

    #[test]
    fn history() {
        let mut p = Pane::new(folder("/a"));
        assert!(!p.back() && !p.jump(1));
        p.go(folder("/b"));
        p.go(folder("/c"));
        p.go(folder("/c")); // again: no step
        assert!(p.back() && p.back() && !p.back());
        assert_eq!(p.place(), &folder("/a"));
        assert!(p.jump(1));
        assert_eq!(p.place(), &folder("/b"));
        assert_eq!(p.history(), (vec![&folder("/a")], vec![&folder("/c")]));
        p.set_filter("x");
        p.go(folder("/d"));
        assert_eq!((p.filter(), p.loading()), ("", true));
        assert!(!p.jump(1));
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
        band(&mut p, &[1, 2], true);
        assert_eq!(p.selected(), [0, 1, 2]);
        band(&mut p, &[2], true); // drawn back
        assert_eq!(p.selected(), [0, 2]);
        p.band_end();
        band(&mut p, &[3], true); // another band keeps the first one's
        assert_eq!(p.selected(), [0, 2, 3]);
        p.band_end();
        band(&mut p, &[1], false);
        assert_eq!(p.selected(), [1]);
        band(&mut p, &[], false);
        assert!(p.selected().is_empty());
    }

    #[test]
    fn a_reload_during_a_band_forgets_what_is_gone() {
        let mut p = pane(&["a", "b", "c"]);
        p.click(0, NONE);
        band(&mut p, &[2], true);
        assert_eq!(p.selected(), [0, 2]);
        p.loaded(&folder("/d"), Ok(files(&["b", "c"])));
        p.loaded(&folder("/d"), Ok(files(&["a", "b", "c"])));
        band(&mut p, &[1], true); // the same band, drawn on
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
        assert_eq!(p.rows(), [header("Folders"), Row::Item(0), header("RS file"), Row::Item(1), Row::Item(2), header("TXT file"), Row::Item(3)]);
        assert_eq!((shown(&p), p.focused()), (vec!["d", "a.rs", "c.rs", "b.txt"], Some(1)));
        p.set_sort(Sort { descending: true, ..p.sort() });
        assert_eq!((shown(&p), p.focused(), p.selected()), (vec!["d", "c.rs", "a.rs", "b.txt"], Some(2), vec![2]));
    }

    #[test]
    fn the_groups_are_as_of_the_last_order() {
        let day = Duration::from_secs(24 * 3600);
        let old = |name: &str, days: u32| Entry { modified: Some(SystemTime::now() - days * day), ..Entry::bare(Path::new("/d").join(name), Kind::File) };
        let mut p = Pane::new(folder("/d"));
        p.loaded(&folder("/d"), Ok(vec![old("a", 0), old("b", 1), old("c", 0)]));
        p.set_group(GroupBy::Modified);
        let titles = |p: &Pane| p.rows().iter().filter_map(|row| if let Row::Header(title) = row { Some(title.clone()) } else { None }).collect::<Vec<_>>();
        assert_eq!(titles(&p), ["Today", "Yesterday"]);
        // After midnight they are still what they were, until the next order.
        p.ordered.heads[0].1 = "Of the day before".into();
        p.set_filter("");
        assert_eq!(titles(&p), ["Of the day before", "Yesterday"]);
        p.set_group(GroupBy::Modified);
        assert_eq!(titles(&p), ["Today", "Yesterday"]);
    }

    #[test]
    fn a_heading_is_there_while_anything_under_it_is() {
        let mut p = pane(&["a.rs", "b.txt", "c.md"]);
        p.set_group(GroupBy::Kind);
        let rows = |p: &Pane| p.rows().iter().map(|row| match row { Row::Header(title) => title.clone(), Row::Item(i) => shown(p)[*i].into() }).collect::<Vec<String>>();
        assert_eq!(rows(&p), ["MD file", "c.md", "RS file", "a.rs", "TXT file", "b.txt"]);
        p.set_filter("t");
        assert_eq!(rows(&p), ["TXT file", "b.txt"]);
        p.set_filter("");
        assert_eq!(rows(&p).len(), 6);
    }

    #[test]
    fn a_huge_folder_is_put_in_order_by_a_thread() {
        let entries = |n: usize| (0..n).map(|i| Entry { size: i as u64, ..Entry::bare(format!("/d/f{}", n - i).into(), Kind::File) }).collect::<Vec<_>>();
        let place = folder("/d");
        let (called, wake) = channel();
        let ready = |p: &mut Pane| {
            let called = called.clone();
            p.keep_ordered(&move || {
                let _ = called.send(());
            });
            p.sorting()
        };
        let in_order = |p: &Pane| p.entries().is_sorted_by_key(|e| e.size) && p.entries().len() == HUGE + 1;
        let mut p = Pane::new(place.clone());
        // Listed in its order, as the worker does it, it stays so and needs no thread.
        let mut listed = entries(HUGE + 1);
        let ordered = put_in_order(&mut listed, p.order(), p.kind);
        p.listed(&place, Ok(listed), Some(ordered));
        assert!(!ready(&mut p) && p.entries()[0].name == "f1");
        // Another order: until it is there they stay as they were, and what is selected and focused stays so.
        p.click(0, NONE);
        let by_size = Sort { key: SortKey::Size, ..p.sort() };
        p.set_sort(by_size);
        assert!(ready(&mut p) && p.entries()[0].name == "f1");
        wake.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(!ready(&mut p) && in_order(&p));
        assert_eq!((p.selected(), p.focused()), (vec![HUGE], Some(HUGE)));
        // Listed in an order that is no longer the pane's, or in none.
        p.listed(&place, Ok(entries(HUGE + 1)), None);
        assert!(ready(&mut p));
        // Asked for another one while the thread is at it: that comes next.
        p.set_sort(Sort { descending: true, ..by_size });
        p.set_group(GroupBy::Size);
        wake.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(ready(&mut p) && in_order(&p));
        wake.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(!ready(&mut p));
        assert_eq!((p.entries()[0].size, &p.rows()[0]), (0, &Row::Header("Empty".into())));
        assert_eq!((p.entries()[1].size, &p.rows()[2]), (HUGE as u64, &Row::Header("Small".into())));
        // Gone elsewhere meanwhile, what the thread has done is for nobody.
        p.set_sort(by_size);
        assert!(ready(&mut p));
        p.go(folder("/e"));
        assert_eq!((p.sorting(), p.entries().len()), (false, 0));
    }

    #[test]
    fn a_huge_search_that_ends_keeps_what_is_selected_in_view() {
        let mut p = Pane::new(folder("/d"));
        p.go(Place::Search { root: "/d".into(), text: "f".into(), contents: false });
        p.found((0..=HUGE).rev().map(|i| Entry::bare(format!("/d/f{i}").into(), Kind::File)).collect());
        p.click(0, NONE);
        let (called, wake) = channel();
        let done = move || {
            let _ = called.send(());
        };
        p.keep_ordered(&done);
        assert!(!p.sorting(), "not while it is still looking");
        p.ended(Ok(None));
        p.scroll = Scroll::Stay; // drawn
        p.keep_ordered(&done);
        wake.recv_timeout(Duration::from_secs(20)).unwrap();
        p.keep_ordered(&done);
        assert_eq!((shown(&p)[0], p.focused(), p.selected(), p.scroll), ("f0", Some(HUGE), vec![HUGE], Scroll::Focus));
    }

    #[test]
    fn what_is_selected_is_counted_with_its_bytes() {
        let mut p = pane(&["a/", "b", "c", ".d"]);
        assert_eq!((p.selected(), p.selected_bytes()), (vec![], None));
        p.click(0, NONE);
        assert_eq!((p.selected(), p.selected_bytes()), (vec![0], None), "a folder's are not known");
        p.select_all();
        assert_eq!((p.selected(), p.selected_bytes()), (vec![0, 1, 2], Some(0)));
        // Of the entries as they are now: another listing, an order, the filter and hidden files each change it.
        p.loaded(&folder("/d"), Ok(files(&["a/", "b", ".d"]).into_iter().map(|e| Entry { size: 7, ..e }).collect()));
        assert_eq!((p.selected(), p.selected_bytes()), (vec![0, 1], Some(7)));
        p.set_hidden(true);
        p.select_all();
        assert_eq!(p.selected_bytes(), Some(14));
        p.set_filter("b");
        assert_eq!((p.selected(), p.selected_bytes()), (vec![0], Some(7)));
    }

    #[test]
    fn what_a_search_finds_is_put_in_order_as_it_ends() {
        let place = Place::Search { root: "/d".into(), text: "x".into(), contents: false };
        let mut p = Pane::new(folder("/d"));
        p.go(place.clone());
        p.set_group(GroupBy::Kind);
        p.found(files(&["x9", ".x", "x1.txt"]));
        p.click(0, NONE);
        p.found(files(&["x2/", "x3.txt"]));
        assert_eq!((shown(&p), p.selected(), p.searching()), (vec!["x9", "x1.txt", "x2", "x3.txt"], vec![0], true));
        assert_eq!(p.rows(), [0, 1, 2, 3].map(Row::Item), "no headings yet");
        // An order chosen meanwhile is of what is there, and more comes after it; the filter holds for that too.
        p.set_sort(Sort { descending: true, ..p.sort() });
        p.set_filter("x");
        p.found(files(&["y", "x4"]));
        assert_eq!(shown(&p), ["x2", "x9", "x3.txt", "x1.txt", "x4"]);
        p.ended(Ok(Some("more".into())));
        assert_eq!((shown(&p), p.selected(), p.remark(), p.error()), (vec!["x2", "x9", "x4", "x3.txt", "x1.txt"], vec![1], Some("more"), None));
        assert_eq!(p.rows().len(), 8);
        p.set_filter("");
        assert_eq!(p.entries().len(), 6);
        // With nothing found, what it says is why.
        p.again(place);
        assert_eq!((p.entries().len(), p.remark(), p.searching(), p.history().0.len()), (0, None, true, 1));
        p.ended(Err("rg is not installed".into()));
        assert_eq!((p.error(), p.remark(), p.searching()), (Some("rg is not installed"), None, false));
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

    /// Files and folders of any folder, as `files` has those of `/d`.
    fn listing(of: &str, names: &[&str]) -> Vec<Entry> {
        files(names).into_iter().map(|e| Entry::bare(Path::new(of).join(&e.name), e.kind)).collect()
    }

    /// In the view of columns at `place`, home being `/h`, with every listing that it wants:
    /// `/h` has `a/`, `z` and `.hid/`, `/h/a` has `b/`, `c/` and `f`, `/h/a/b` has `x` and `y`, and every other folder nothing.
    fn columns(place: &str) -> Pane {
        let mut p = Pane::new(folder(place));
        p.view = View::Columns;
        fill(&mut p);
        p
    }

    fn fill(p: &mut Pane) {
        let mut wanted = vec![p.place().clone()];
        while let Some(place) = wanted.pop() {
            let of = place.folder().unwrap().to_str().unwrap().to_owned();
            let names: &[&str] = match &*of {
                "/h" => &["a/", "z", ".hid/"],
                "/h/a" => &["b/", "c/", "f"],
                "/h/a/b" => &["x", "y"],
                _ => &[],
            };
            p.loaded(&place, Ok(listing(&of, names)));
            wanted.extend(p.wanted("/h".as_ref()).into_iter().map(|(_, place)| place));
        }
    }

    /// The columns from the left, each with what is selected in it; the one with the focus in brackets.
    fn row(p: &mut Pane) -> String {
        let places = p.columns("/h".as_ref());
        let mut text = |place: &Place| {
            let on = place == p.place();
            let c = p.column(place).unwrap();
            let selected: Vec<_> = c.selected_paths().iter().map(|path| path.file_name().unwrap().to_str().unwrap().to_owned()).collect();
            let text = format!("{}:{}", place.title(), selected.join("+"));
            if on { format!("[{text}]") } else { text }
        };
        places.iter().map(&mut text).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_chain_from_home() {
        let chain = |place: Place| Pane::new(place).columns("/h".as_ref());
        assert_eq!(chain(folder("/h/a/b")), ["/h", "/h/a", "/h/a/b"].map(folder));
        assert_eq!(chain(folder("/h")), [folder("/h")]);
        assert_eq!(chain(folder("/hat/x")), ["/", "/hat", "/hat/x"].map(folder), "not under home");
        assert_eq!(chain(folder("/")), [folder("/")]);
        assert_eq!(chain(Place::Trash), [Place::Trash]);
        // Each shows where the next one is, and each is asked for once.
        let mut p = columns("/h/a/b");
        assert_eq!(row(&mut p), "h:a a:b [b:]");
        assert!(p.wanted("/h".as_ref()).is_empty());
        // One that is hidden selects nothing, and is not looked for again every time.
        let mut p = columns("/h/.hid");
        assert_eq!(row(&mut p), "h: [.hid:]");
        // What a pane is set to holds for all its columns.
        p.set_hidden(true);
        assert_eq!(p.column(&folder("/h")).unwrap().entries().len(), 3);
        assert_eq!(row(&mut p), "h:.hid [.hid:]");
        // In another view there are no others.
        p.view = View::List;
        assert!(p.wanted("/h".as_ref()).is_empty() && p.column(&folder("/h")).is_none());
    }

    #[test]
    fn selecting_a_folder_adds_its_column() {
        let mut p = columns("/h/a");
        p.click(0, NONE);
        assert_eq!(p.columns("/h".as_ref()), ["/h", "/h/a", "/h/a/b"].map(folder));
        let first = p.wanted("/h".as_ref());
        assert_eq!(first.iter().map(|(_, place)| place.clone()).collect::<Vec<_>>(), [folder("/h/a/b")]);
        // The next one selected takes its place with the worker too: only the last is still wanted.
        p.click(1, NONE);
        assert_eq!(p.wanted("/h".as_ref()), [(first[0].0, folder("/h/a/c"))]);
        p.click(0, CTRL);
        assert_eq!(p.columns("/h".as_ref()).len(), 2, "two are selected");
    }

    #[test]
    fn selecting_a_file_ends_the_chain() {
        let mut p = columns("/h/a");
        p.click(0, NONE);
        fill(&mut p);
        assert_eq!(row(&mut p), "h:a [a:b] b:");
        p.click(2, NONE);
        assert!(p.wanted("/h".as_ref()).is_empty());
        assert_eq!((row(&mut p), p.column(&folder("/h/a/b")).is_none()), ("h:a [a:f]".into(), true));
    }

    #[test]
    fn left_and_right_move_between_columns() {
        let mut p = columns("/h/a/b");
        let left = |p: &mut Pane| {
            let went = p.left_column("/h".as_ref());
            fill(p);
            (went, row(p))
        };
        p.click(1, NONE);
        assert_eq!(left(&mut p), (true, "h:a [a:b] b:".into()));
        assert_eq!(left(&mut p), (true, "[h:a] a:".into()), "a level more is not shown");
        assert_eq!(left(&mut p), (false, "[h:a] a:".into()), "the first");
        let right = |p: &mut Pane| {
            let went = p.right_column();
            fill(p);
            (went, row(p))
        };
        // Into it, onto its first entry; or onto the one that had the focus there.
        assert_eq!(right(&mut p), (true, "h:a [a:b] b:".into()));
        assert_eq!(right(&mut p), (true, "h:a a:b [b:x]".into()));
        p.click(1, NONE);
        assert_eq!(left(&mut p).1, "h:a [a:b] b:");
        assert_eq!(right(&mut p), (true, "h:a a:b [b:y]".into()));
        assert_eq!(right(&mut p), (false, "h:a a:b [b:y]".into()), "a file");
        // Every move is a step of the history.
        assert!(p.back());
        fill(&mut p);
        assert_eq!((p.place().clone(), row(&mut p)), (folder("/h/a"), "h:a [a:b] b:".into()));
    }

    #[test]
    fn another_column_takes_the_focus_with_all_it_shows() {
        let mut p = columns("/h/a/b");
        let id = p.id();
        p.set_filter("y");
        assert_eq!(p.column(&folder("/h/a")).unwrap().entries().len(), 3, "the filter is the focused column's");
        // At once, without a listing.
        p.column(&folder("/h/a")).unwrap().click(2, NONE);
        p.focus_column(&folder("/h/a"));
        assert_eq!((p.id(), p.loading(), shown(&p), p.selected(), p.filter()), (id, false, vec!["b", "c", "f"], vec![2], ""));
        assert_eq!(p.history().0, [&folder("/h/a/b")]);
        // Up and a place gone to by name do so too.
        assert!(p.up());
        assert_eq!((shown(&p), p.selected(), p.loading()), (vec!["a", "z"], vec![0], false));
        // An order holds for all.
        fill(&mut p);
        p.set_sort(Sort { descending: true, ..p.sort() });
        assert_eq!(shown(p.column(&folder("/h/a")).unwrap()), ["c", "b", "f"]);
    }

    #[test]
    fn only_ctrl_and_an_arrow_leave_space_to_the_selection() {
        let mut p = pane(&["a", "b", "c"]);
        assert!(!p.roaming());
        p.step(1, NONE);
        assert!(!p.roaming());
        p.step(1, CTRL);
        p.toggle_focused();
        assert!(p.roaming(), "again and again");
        p.step(1, BOTH);
        assert!(!p.roaming());
        p.step(-1, CTRL);
        p.click(0, NONE);
        assert!(!p.roaming());
    }

    #[test]
    fn what_is_looked_at_is_selected() {
        let mut p = pane(&["a", "b", "c"]);
        assert!(!p.focus_selected());
        p.click(0, NONE);
        p.click(1, CTRL);
        assert!(p.focus_selected());
        assert_eq!(p.focused(), Some(1));
        p.step(1, CTRL);
        assert!(p.focus_selected());
        assert_eq!((p.focused(), p.selected()), (Some(0), vec![0, 1]));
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

    #[test]
    fn a_place_that_nothing_watches_is_told_what_became_of_its_entries() {
        let day = |n: u64| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n * 86_400));
        let used = |name: &str, n: u64| Entry { deleted: day(n), ..Entry::bare(Path::new("/d").join(name), Kind::File) };
        let at = |name: &str| PathBuf::from("/d").join(name);
        let mut p = Pane::new(Place::Recent);
        p.loaded(&Place::Recent, Ok(vec![used("a", 4), used("b", 3), used(".c", 2), used("d", 1)]));
        p.click(1, NONE);
        // Gone: no longer listed, nor selected, the one that is not shown either. What is as it was stays.
        became(&mut p, &[(at("b"), None), (at(".c"), None), (at("a"), Some(used("a", 9))), (at("elsewhere"), None)]);
        assert_eq!((shown(&p), p.selected(), p.lists(&at(".c")), p.entries()[0].deleted), (vec!["a", "d"], vec![], false, day(4)));
        // There again: where it stood, with what was known of it.
        became(&mut p, &[(at("b"), Some(used("b", 9))), (at(".c"), Some(used(".c", 9)))]);
        assert_eq!((shown(&p), p.lists(&at(".c")), p.entries()[1].deleted), (vec!["a", "b", "d"], true, day(3)));
        // Another path: in its place, selected as it was, and when it was used is still said.
        p.click(2, NONE);
        became(&mut p, &[(at("d"), Some(Entry::bare(at("z"), Kind::File)))]);
        assert_eq!((shown(&p), p.selected(), p.focused(), p.entries()[2].deleted), (vec!["a", "b", "z"], vec![2], Some(2), day(1)));
        // Onto another that is listed: once.
        became(&mut p, &[(at("a"), Some(Entry::bare(at("b"), Kind::File)))]);
        assert_eq!(shown(&p), ["b", "z"]);
        // Read again, it is as the disk has it: nothing comes back that the listing does not have.
        became(&mut p, &[(at("z"), None)]);
        p.loaded(&Place::Recent, Ok(vec![used("b", 3)]));
        became(&mut p, &[(at("z"), Some(used("z", 1)))]);
        assert_eq!(shown(&p), ["b"]);
        // Told twice of one path, the last counts, for what is selected too: a move that ended beside what was in its way.
        p.loaded(&Place::Recent, Ok(vec![used("b", 3), used("in/b", 2)]));
        p.click(0, NONE);
        became(&mut p, &[(at("b"), Some(Entry::bare(at("in/b"), Kind::File))), (at("b"), Some(Entry::bare(at("in/b 2"), Kind::File))), (at("in/b 2"), Some(Entry::bare(at("in/b 2"), Kind::File)))]);
        assert_eq!(p.selected_paths(), [at("in/b 2")]);
        assert_eq!(p.entries().iter().map(|e| e.path.clone()).collect::<Vec<_>>(), [at("in/b 2"), at("in/b")]);
        // What is in a folder goes with it, comes back with it, and has its new path when it has one.
        p.loaded(&Place::Recent, Ok(vec![used("f/x", 5), used("f", 4), used("f/deep/y", 3), used("fz", 2)]));
        p.click(2, NONE);
        became(&mut p, &[(at("f"), None)]);
        assert_eq!((shown(&p), p.selected()), (vec!["fz"], vec![]));
        became(&mut p, &[(at("f"), Some(used("f", 9)))]);
        assert_eq!(shown(&p), ["x", "f", "y", "fz"]);
        p.click(2, NONE);
        became(&mut p, &[(at("f"), Some(Entry::bare(at("g"), Kind::Folder)))]);
        assert_eq!(p.entries().iter().map(|e| e.path.clone()).collect::<Vec<_>>(), [at("g/x"), at("g"), at("g/deep/y"), at("fz")]);
        assert_eq!((p.selected_paths(), p.entries()[2].deleted), (vec![at("g/deep/y")], day(3)));
        // A name's field that waits as it was has the new name, and one with another typed in it keeps that.
        for (typed, want) in [("fz", ("new", "new")), ("half", ("fz", "half"))] {
            p.loaded(&Place::Recent, Ok(vec![used("fz", 2)]));
            p.renaming = Some(Renaming { text: typed.into(), ..Renaming::new(at("fz"), "fz".into()) });
            became(&mut p, &[(at("fz"), Some(used("new", 9)))]);
            let name = p.renaming.take().unwrap();
            assert_eq!((name.path, (name.was.as_str(), name.text.as_str())), (at("new"), want));
        }
        // A folder is watched, and told nothing so.
        let mut p = pane(&["a", "b"]);
        became(&mut p, &[(at("a"), None)]);
        assert_eq!(shown(&p), ["a", "b"]);
    }

    #[test]
    fn what_was_taken_out_in_a_folder_that_moved_since_is_looked_for_in_its_new_place() {
        let at = |name: &str| PathBuf::from("/d").join(name);
        let bare = |name: &str| Entry::bare(at(name), Kind::File);
        let paths = |p: &Pane| p.entries().iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        let mut p = Pane::new(Place::Search { root: "/d".into(), text: "sub".into(), contents: false });
        p.found(vec![bare("sub"), bare("sub/subtle")]);
        p.ended(Ok(None));
        // The folder goes to the Trash and comes back: what was in it is to be looked at.
        assert!(p.became(&[(at("sub"), None)]).is_empty());
        assert_eq!(p.became(&[(at("sub"), Some(bare("sub")))]), [at("sub/subtle")]);
        // Before the worker looks, the folder is renamed: the answer says that nothing is at the old path, and comes
        // before what the rename's own end tells.
        assert!(p.became(&[(at("sub/subtle"), None)]).is_empty());
        assert_eq!(paths(&p), [at("sub")]);
        // The rename: the folder has its new path, and what was in it is asked about there.
        assert_eq!(p.became(&[(at("sub"), Some(bare("top")))]), [at("top/subtle")]);
        assert_eq!(paths(&p), [at("top")]);
        assert!(p.became(&[(at("top/subtle"), Some(bare("top/subtle")))]).is_empty());
        assert_eq!(paths(&p), [at("top"), at("top/subtle")]);
        // Taken out with its folder, which is then elsewhere: it comes back there with it.
        assert!(p.became(&[(at("top"), None)]).is_empty() && paths(&p).is_empty());
        assert_eq!(p.became(&[(at("top"), Some(bare("up")))]), [at("up")]);
        assert_eq!(p.became(&[(at("up"), Some(bare("up")))]), [at("up/subtle")]);
        assert_eq!(paths(&p), [at("up"), at("up/subtle")]);
    }

    #[test]
    fn what_comes_back_with_its_folder_is_to_be_looked_at() {
        let at = |name: &str| PathBuf::from("/d").join(name);
        let bare = |name: &str| Entry::bare(at(name), Kind::File);
        let mut p = Pane::new(Place::Search { root: "/d".into(), text: "x".into(), contents: false });
        p.found(vec![bare("x"), bare("x/old-x"), bare("x/new-x")]);
        p.ended(Ok(None));
        assert!(p.became(&[(at("x"), None)]).is_empty() && p.entries().is_empty());
        // Another folder of that name: whether what was in the old one is in it is not known.
        assert_eq!(p.became(&[(at("x"), Some(bare("x")))]), [at("x/new-x"), at("x/old-x")]);
        assert!(p.became(&[(at("x/old-x"), None), (at("x/new-x"), Some(bare("x/new-x")))]).is_empty());
        assert_eq!(shown(&p), ["new-x", "x"]);
    }

    #[test]
    fn a_running_search_has_no_headings_whatever_is_chosen_meanwhile() {
        let mut p = Pane::new(Place::Search { root: "/d".into(), text: "x".into(), contents: false });
        p.found(files(&["x9.rs", "x1.txt"]));
        p.set_group(GroupBy::Kind);
        p.found(files(&["x2/", "x3.rs"]));
        assert_eq!(p.rows(), [0, 1, 2, 3].map(Row::Item));
        p.set_kind(order::by_extension); // a description came
        p.found(files(&["x4.txt"]));
        assert_eq!(p.rows(), [0, 1, 2, 3, 4].map(Row::Item));
        p.ended(Ok(None));
        assert_eq!(p.rows().iter().filter(|row| matches!(row, Row::Header(_))).count(), 3);
    }

    #[test]
    fn what_is_in_no_order_has_no_headings() {
        let mut p = Pane::new(Place::Search { root: "/d".into(), text: "f".into(), contents: false });
        p.set_group(GroupBy::Kind);
        p.found((0..=HUGE).map(|i| Entry::bare(format!("/d/f{i}.{}", if i % 2 == 0 { "rs" } else { "txt" }).into(), Kind::File)).collect());
        p.ended(Ok(None));
        // Before the thread has them in order one of them gets another name.
        assert!(p.became(&[("/d/f0.rs".into(), Some(Entry::bare("/d/g.rs".into(), Kind::File)))]).is_empty());
        assert_eq!(p.rows().len(), HUGE + 1);
    }

    #[test]
    fn a_huge_folder_listed_in_another_order_stays_as_it_was_until_it_is_in_this_one_s() {
        let entries = |n: usize| (0..n).map(|i| Entry { size: i as u64, ..Entry::bare(format!("/d/f{}", n - i).into(), Kind::File) }).collect::<Vec<_>>();
        let place = folder("/d");
        let mut p = Pane::new(place.clone());
        let mut other = Pane::new(place.clone()); // which has it by name
        p.set_sort(Sort { key: SortKey::Size, ..p.sort() });
        let mut listed = entries(HUGE + 1);
        let ordered = put_in_order(&mut listed, p.order(), p.kind);
        p.listed(&place, Ok(listed), Some(ordered));
        p.click(3, NONE);
        let chosen = p.selected_paths();
        // One more came, and the listing is in the other pane's order.
        let mut listed = entries(HUGE + 2);
        let ordered = put_in_order(&mut listed, other.order(), other.kind);
        other.listed(&place, Ok(listed.clone()), Some(ordered.clone()));
        p.listed(&place, Ok(listed), Some(ordered));
        assert_eq!((other.entries().len(), p.entries().len(), p.sorting()), (HUGE + 2, HUGE + 1, true));
        assert!(p.entries().is_sorted_by_key(|e| e.size));
        let (called, wake) = channel();
        let done = move || {
            let _ = called.send(());
        };
        p.keep_ordered(&done);
        wake.recv_timeout(Duration::from_secs(20)).unwrap();
        p.keep_ordered(&done);
        assert!(p.entries().len() == HUGE + 2 && p.entries().is_sorted_by_key(|e| e.size) && !p.sorting());
        assert_eq!(p.selected_paths(), chosen);
    }

    #[test]
    fn a_folder_that_could_not_be_read_once_keeps_what_was_selected() {
        let mut p = pane(&["a", "b", "c"]);
        p.click(1, NONE);
        p.click(2, CTRL);
        p.loaded(&folder("/d"), Err("busy".into()));
        assert_eq!((p.selected(), p.error()), (vec![], Some("busy")));
        p.loaded(&folder("/d"), Err("busy".into()));
        p.loaded(&folder("/d"), Ok(files(&["b", "c", "d"])));
        assert_eq!((p.selected(), p.focused(), p.error()), (vec![0, 1], Some(1), None));
    }

    #[test]
    fn a_step_in_a_huge_folder_looks_only_at_what_it_changes() {
        let mut p = Pane::new(folder("/d"));
        p.loaded(&folder("/d"), Ok((0..4_000).map(|i| Entry { size: 1, ..Entry::bare(format!("/d/f{i}").into(), Kind::File) }).collect()));
        let work = |what: &mut dyn FnMut()| {
            let before = LOOKED_AT.get();
            what();
            LOOKED_AT.get() - before
        };
        p.click(0, NONE);
        assert_eq!(p.selected(), [0]);
        p.click(3_000, SHIFT);
        assert_eq!(p.selected().len(), 3_001);
        // A range grows, and shrinks, by a step at each end; what is counted of it follows.
        for (by, want) in [(1, 3_002), (1, 3_003), (-1, 3_002)] {
            assert!(work(&mut || p.step(by, SHIFT)) <= 2, "{by}");
            assert!(work(&mut || assert_eq!((p.selected().len(), p.selected_bytes()), (want, Some(want as u64)))) == 0);
        }
        p.step(-3_500, SHIFT); // to the anchor
        assert_eq!(p.selected(), [0]);
        // Over to the other side of the anchor.
        p.click(100, NONE);
        p.click(110, SHIFT);
        p.click(95, SHIFT);
        assert_eq!(p.selected(), (95..=100).collect::<Vec<_>>());
        // With Ctrl beside what there is.
        p.click(200, CTRL);
        p.click(203, BOTH);
        p.click(201, BOTH);
        assert_eq!(p.selected(), (95..=100).chain(200..=203).collect::<Vec<_>>());
        // A rubber band, held at the edge with all selected before.
        p.select_all();
        p.band([], true);
        for top in 0..3 {
            p.selected();
            assert!(work(&mut || assert!(p.band((top..top + 20).map(|i| (i, true)), true))) <= 20);
        }
        assert_eq!(p.selected().len(), 4_000);
    }

    #[test]
    fn a_huge_range_made_small_or_large_is_one_pass() {
        const N: usize = 200_000;
        let mut p = Pane::new(folder("/d"));
        // (Listed in the pane's order, as the worker does it.)
        let mut all: Vec<Entry> = (0..N).map(|i| Entry { size: 1, ..Entry::bare(format!("/d/f{i:06}").into(), Kind::File) }).collect();
        let ordered = put_in_order(&mut all, p.order(), p.kind);
        p.listed(&folder("/d"), Ok(all), Some(ordered));
        for (anchor, ends) in [(0, [N - 1, 0]), (N - 1, [0, N - 1]), (N / 2, [N - 1, 0])] {
            p.click(anchor, NONE);
            p.selected();
            for end in ends {
                let before = LOOKED_AT.get();
                p.click(end, SHIFT);
                assert_eq!((p.selected().len(), p.selected_bytes()), (anchor.abs_diff(end) + 1, Some(anchor.abs_diff(end) as u64 + 1)));
                let work = LOOKED_AT.get() - before;
                assert!(work <= 3 * N, "{anchor} to {end}: {work}");
            }
        }
    }
}
