//! The picker's state: the folder shown, what of it is listed, what is selected.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Open,
    OpenMany,
    Save,
    Folder,
    Folders,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: OsString,
    pub dir: bool,
    pub hidden: bool,
    /// Bytes, or the item count for a folder (`u64::MAX`: unknown).
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
}

/// Reads a folder. Blocks: call it on a worker thread.
pub fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let entry = |found: std::fs::DirEntry| {
        let path = found.path();
        // A link counts as what it points to; a broken one is an empty file.
        let target = std::fs::metadata(&path);
        let broken = target.is_err();
        let meta = target.or_else(|_| path.symlink_metadata()).ok();
        let dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size = if dir {
            std::fs::read_dir(&path).map_or(u64::MAX, |d| d.count() as u64)
        } else {
            meta.as_ref().filter(|_| !broken).map_or(0, |m| m.len())
        };
        let name = found.file_name();
        let hidden = name.as_encoded_bytes().starts_with(b".");
        Entry { name, dir, hidden, size, modified: meta.and_then(|m| m.modified().ok()) }
    };
    Ok(std::fs::read_dir(dir)?.filter_map(Result::ok).map(entry).collect())
}

/// Case-insensitive glob: `*`, `?`, `[abc]`, `[a-z]`. An empty pattern list matches everything.
pub fn matches(patterns: &[String], name: &OsStr) -> bool {
    let globs: Vec<Glob> = patterns.iter().map(|p| Glob::new(p)).collect();
    any(&globs, &name.to_string_lossy().to_lowercase())
}

/// A pattern in lower case, ready to be compared with many names.
enum Glob {
    /// `*.png`: by far the most common, and much faster than the rest.
    End(String),
    Any(Vec<char>),
}

impl Glob {
    fn new(pattern: &str) -> Glob {
        let pattern = pattern.to_lowercase();
        match pattern.strip_prefix('*').filter(|end| !end.contains(['*', '?', '['])) {
            Some(end) => Glob::End(end.into()),
            None => Glob::Any(pattern.chars().collect()),
        }
    }
}

/// `name` is in lower case.
fn any(globs: &[Glob], name: &str) -> bool {
    let mut chars = None;
    globs.is_empty()
        || globs.iter().any(|g| match g {
            Glob::End(end) => name.ends_with(end.as_str()),
            Glob::Any(pattern) => glob(pattern, chars.get_or_insert_with(|| name.chars().collect::<Vec<_>>())),
        })
}

fn glob(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // After the last `*`, and how much of the name it has taken so far.
    let mut star = None;
    while n < name.len() {
        if pattern.get(p) == Some(&'*') {
            p += 1;
            star = Some((p, n));
        } else if let Some(used) = one(&pattern[p..], name[n]) {
            p += used;
            n += 1;
        } else if let Some((after, taken)) = star {
            (p, n) = (after, taken + 1);
            star = Some((after, taken + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// How much of the pattern's start stands for `c`, if it does.
fn one(pattern: &[char], c: char) -> Option<usize> {
    match *pattern.first()? {
        '?' => Some(1),
        '[' if let Some(end) = pattern.iter().skip(2).position(|&x| x == ']').map(|i| i + 2) => {
            let set = &pattern[1..end];
            let mut i = 0;
            while i < set.len() {
                let range = set.get(i + 1) == Some(&'-') && i + 2 < set.len();
                let to = if range { set[i + 2] } else { set[i] };
                if (set[i]..=to).contains(&c) {
                    return Some(end + 1);
                }
                i += if range { 3 } else { 1 };
            }
            None
        }
        x => (x == c).then_some(1),
    }
}

/// "640 kB", "3.2 MB", "12 items" (decimal units, one decimal from MB up). Empty for a folder
/// that could not be counted.
pub fn size_text(e: &Entry) -> String {
    match (e.dir, e.size) {
        (true, u64::MAX) => String::new(),
        (true, 1) => "1 item".into(),
        (true, n) => format!("{n} items"),
        (false, n @ ..1000) => format!("{n} B"),
        (false, n @ ..999_500) => format!("{:.0} kB", n as f64 / 1e3),
        (false, n) => {
            let mut value = n as f64 / 1e6;
            let mut unit = 0;
            while value >= 999.95 {
                value /= 1e3;
                unit += 1;
            }
            format!("{value:.1} {}", ["MB", "GB", "TB", "PB", "EB"][unit])
        }
    }
}

/// Without case (the caller lowercases), and a run of digits as the number it writes.
fn natural(mut a: &str, mut b: &str) -> Ordering {
    fn digits(s: &str) -> (&str, &str) {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        (s[..end].trim_start_matches('0'), &s[end..])
    }
    loop {
        let (Some(x), Some(y)) = (a.chars().next(), b.chars().next()) else { return a.len().cmp(&b.len()) };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let ((n, rest_a), (m, rest_b)) = (digits(a), digits(b));
            (a, b) = (rest_a, rest_b);
            n.len().cmp(&m.len()).then_with(|| n.cmp(m))
        } else {
            (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            x.cmp(&y)
        };
        if order.is_ne() {
            return order;
        }
    }
}

pub struct Model {
    mode: Mode,
    folder: PathBuf,
    entries: Vec<Entry>,
    /// Per entry, its name in lower case, for sorting and the typed text.
    lower: Vec<String>,
    error: Option<String>,
    filters: Vec<Filter>,
    /// Per filter, its patterns.
    globs: Vec<Vec<Glob>>,
    filter: usize,
    typed: String,
    show_hidden: bool,
    /// The key, and whether it is reversed.
    sort: (SortKey, bool),
    selection: HashSet<OsString>,
    history: Vec<PathBuf>,
    /// The entries' indexes as sorted, and of those the ones listed.
    order: Vec<usize>,
    shown: Vec<usize>,
}

impl Model {
    pub fn new(mode: Mode, folder: PathBuf, filters: Vec<Filter>, filter: usize) -> Model {
        let mut model = Model {
            mode,
            folder,
            entries: Vec::new(),
            lower: Vec::new(),
            error: None,
            globs: filters.iter().map(|f| f.patterns.iter().map(|p| Glob::new(p)).collect()).collect(),
            filters,
            filter: 0,
            typed: String::new(),
            show_hidden: false,
            sort: (SortKey::Name, false),
            selection: HashSet::new(),
            history: Vec::new(),
            order: Vec::new(),
            shown: Vec::new(),
        };
        model.set_filter(filter);
        model
    }

    /// In another folder, as if it had been made there.
    pub fn restart(&mut self, folder: PathBuf) {
        self.history.clear();
        self.folder = folder;
        self.clear();
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn filters(&self) -> &[Filter] {
        &self.filters
    }

    pub fn filter(&self) -> usize {
        self.filter
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// The key, and whether it is reversed.
    pub fn sort(&self) -> (SortKey, bool) {
        self.sort
    }

    pub fn can_back(&self) -> bool {
        !self.history.is_empty()
    }

    /// Shows another folder, which is empty until `loaded`.
    pub fn go(&mut self, folder: PathBuf) {
        if folder != self.folder {
            self.history.push(std::mem::replace(&mut self.folder, folder));
        }
        self.clear();
    }

    pub fn back(&mut self) -> bool {
        let Some(folder) = self.history.pop() else { return false };
        self.folder = folder;
        self.clear();
        true
    }

    pub fn up(&mut self) -> bool {
        let Some(parent) = self.folder.parent().filter(|p| !p.as_os_str().is_empty()) else { return false };
        self.go(parent.into());
        true
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.lower.clear();
        self.error = None;
        self.typed.clear();
        self.selection.clear();
        self.arrange();
    }

    /// What `list` answered for `folder`; dropped if another one is shown by now.
    pub fn loaded(&mut self, folder: &Path, result: io::Result<Vec<Entry>>) {
        if folder != self.folder {
            return;
        }
        (self.entries, self.error) = match result {
            Ok(entries) => (entries, None),
            Err(e) => (Vec::new(), Some(format!("Can't read this folder: {e}"))),
        };
        self.lower = self.entries.iter().map(|e| e.name.to_string_lossy().to_lowercase()).collect();
        self.arrange();
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_typed(&mut self, text: &str) {
        if self.typed != text {
            self.typed = text.into();
            self.refilter();
        }
    }

    pub fn set_filter(&mut self, index: usize) {
        self.filter = index.min(self.filters.len().saturating_sub(1));
        self.refilter();
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.refilter();
    }

    /// Whether hidden files are shown.
    pub fn hidden(&self) -> bool {
        self.show_hidden
    }

    /// Again on the same key: the other direction.
    pub fn sort_by(&mut self, key: SortKey) {
        self.sort = (key, self.sort == (key, false));
        self.arrange();
    }

    fn arrange(&mut self) {
        let (key, reversed) = self.sort;
        let (entries, lower) = (&self.entries, &self.lower);
        let name = |a: usize, b: usize| natural(&lower[a], &lower[b]).then_with(|| entries[a].name.cmp(&entries[b].name));
        self.order = (0..entries.len()).collect();
        self.order.sort_by(|&a, &b| {
            let (x, y) = (&entries[a], &entries[b]);
            y.dir.cmp(&x.dir).then_with(|| {
                // A folder's size is a count: by size, folders stay in the order of their names.
                if key == SortKey::Size && x.dir {
                    return name(a, b);
                }
                let order = match key {
                    SortKey::Name => Ordering::Equal,
                    SortKey::Size => x.size.cmp(&y.size),
                    SortKey::Modified => x.modified.cmp(&y.modified),
                }
                .then_with(|| name(a, b));
                if reversed { order.reverse() } else { order }
            })
        });
        self.refilter();
    }

    fn refilter(&mut self) {
        let typed = self.typed.to_lowercase();
        let globs = self.globs.get(self.filter).map_or(&[][..], Vec::as_slice);
        let folders_only = matches!(self.mode, Mode::Folder | Mode::Folders);
        let listed = |&i: &usize| {
            let e = &self.entries[i];
            (self.show_hidden || !e.hidden) && self.lower[i].contains(&typed) && (e.dir || (!folders_only && any(globs, &self.lower[i])))
        };
        self.shown = self.order.iter().copied().filter(listed).collect();
    }

    /// What the list shows: folders first, then by the sort; files must match the filter's patterns
    /// (in Folder and Folders modes no files at all); everything must contain the typed text (any case).
    pub fn visible(&self) -> Vec<&Entry> {
        self.shown.iter().map(|&i| &self.entries[i]).collect()
    }

    /// Selects only `name`; with `add`, where several may be chosen, turns it on or off beside
    /// the others.
    pub fn select(&mut self, name: &OsStr, add: bool) {
        if !(add && matches!(self.mode, Mode::OpenMany | Mode::Folders)) {
            self.selection.clear();
        } else if self.selection.remove(name) {
            return;
        }
        self.selection.insert(name.into());
    }

    pub fn is_selected(&self, name: &OsStr) -> bool {
        self.selection.contains(name)
    }

    pub fn select_none(&mut self) {
        self.selection.clear();
    }

    /// The selected entries that are listed, in the order listed.
    pub fn chosen(&self) -> impl Iterator<Item = &Entry> {
        self.shown.iter().map(|&i| &self.entries[i]).filter(|e| self.selection.contains(&e.name))
    }

    /// Where the chosen entries are.
    pub fn selected(&self) -> Vec<PathBuf> {
        self.chosen().map(|e| self.folder.join(&e.name)).collect()
    }

    /// The answer if the user accepts now. Save: folder + `name` (None if `name` is empty, contains
    /// '/' or is `.` or `..`). Folder with nothing selected: the folder shown. Open with no file
    /// selected: None, so that Open on a folder is for the view to enter it.
    pub fn answer(&self, name: &OsStr) -> Option<Vec<PathBuf>> {
        let paths: Vec<PathBuf> = match self.mode {
            Mode::Save => return (!["", ".", ".."].iter().any(|bad| name == *bad) && !name.as_encoded_bytes().contains(&b'/')).then(|| vec![self.folder.join(name)]),
            Mode::Open | Mode::OpenMany => self.chosen().filter(|e| !e.dir).map(|e| self.folder.join(&e.name)).collect(),
            Mode::Folder | Mode::Folders => {
                let paths = self.selected();
                if paths.is_empty() { vec![self.folder.clone()] } else { paths }
            }
        };
        (!paths.is_empty()).then_some(paths)
    }

    /// Completes a typed path: (the text extended to the longest common prefix, the candidates).
    /// Only an absolute path or one from `~` is completed. Reads the folder.
    pub fn complete(typed: &str, home: &Path) -> (String, Vec<String>) {
        let unchanged = || (typed.to_string(), Vec::new());
        let text = if typed == "~" { "~/" } else { typed };
        let Some(slash) = text.rfind('/') else { return unchanged() };
        let (head, last) = text.split_at(slash + 1);
        let dir = match head.strip_prefix("~/") {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None if head.starts_with('/') => head.into(),
            None => return unchanged(),
        };
        let Ok(found) = std::fs::read_dir(dir) else { return unchanged() };
        // A name that is not UTF-8 cannot be typed, so it is not offered.
        let names: Vec<(String, bool)> = found
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path().is_dir())))
            .filter(|(name, _)| last.starts_with('.') || !name.starts_with('.'))
            .collect();
        let starting = |fold: fn(&str) -> String| {
            let start = fold(last);
            names.iter().filter(|(name, _)| fold(name).starts_with(&start)).collect::<Vec<_>>()
        };
        let mut found = starting(str::to_string);
        if found.is_empty() {
            found = starting(str::to_lowercase);
        }
        found.sort_by(|(a, _), (b, _)| natural(&a.to_lowercase(), &b.to_lowercase()).then_with(|| a.cmp(b)));
        let candidates: Vec<String> = found.iter().map(|(name, dir)| if *dir { format!("{name}/") } else { name.clone() }).collect();
        let Some(first) = candidates.first() else { return unchanged() };
        let common = candidates.iter().fold(first.as_str(), |common, other| {
            let differ = common.char_indices().zip(other.chars()).find(|((_, a), b)| a != b);
            let end = differ.map_or(common.len().min(other.len()), |((at, _), _)| at);
            &common[..end]
        });
        // Found without case, the names may share less than was typed: keep what was typed then.
        let text = if common.chars().count() >= last.chars().count() { format!("{head}{common}") } else { typed.to_string() };
        (text, candidates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    /// sub/ (2 items), .hid (5 bytes), b.png (3), A.txt (10); removed on drop.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("rustop-common-files-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub/inner")).unwrap();
        for (name, size) in [("sub/x", 1), (".hid", 5), ("b.png", 3), ("A.txt", 10)] {
            fs::write(dir.join(name), vec![0; size]).unwrap();
        }
        Dir(dir)
    }

    fn open(mode: Mode, dir: &Path, filters: Vec<Filter>) -> Model {
        let mut m = Model::new(mode, dir.into(), filters, 0);
        m.loaded(dir, list(dir));
        m
    }

    fn names(m: &Model) -> Vec<String> {
        m.visible().iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
    }

    fn entry(name: &str, dir: bool, size: u64) -> Entry {
        Entry { name: name.into(), dir, hidden: false, size, modified: None }
    }

    #[test]
    fn globs_ignore_case() {
        let p = vec!["*.png".to_string(), "*.jp?g".to_string(), "[a-c]*.txt".to_string()];
        for yes in ["x.PNG", "y.jpeg", "b.txt"] {
            assert!(matches(&p, yes.as_ref()), "{yes}");
        }
        for no in ["x.gif", "d.txt", "png"] {
            assert!(!matches(&p, no.as_ref()), "{no}");
        }
        assert!(matches(&[], "anything".as_ref()));
        assert!(matches(&["a[1".into()], "A[1".as_ref()));
        assert!(matches(&["*a*b".into()], "xaybzab".as_ref()));
    }

    #[test]
    fn listing_sorting_filtering() {
        let t = fixture("listing");
        let filters = vec![
            Filter { name: "Pictures".into(), patterns: vec!["*.png".into()] },
            Filter { name: "All".into(), patterns: vec![] },
        ];
        let mut m = open(Mode::Open, &t.0, filters);
        assert_eq!(names(&m), ["sub", "b.png"]);
        m.set_filter(1);
        assert_eq!(names(&m), ["sub", "A.txt", "b.png"]);
        assert!(!m.hidden());
        m.toggle_hidden();
        assert!(m.hidden());
        assert_eq!(names(&m), ["sub", ".hid", "A.txt", "b.png"]);
        m.sort_by(SortKey::Size);
        assert_eq!(names(&m), ["sub", "b.png", ".hid", "A.txt"]);
        m.sort_by(SortKey::Size);
        assert_eq!(names(&m), ["sub", "A.txt", ".hid", "b.png"]);
        m.sort_by(SortKey::Size);
        m.set_typed("TX");
        assert_eq!(names(&m), ["A.txt"]);
        assert_eq!(size_text(m.visible()[0]), "10 B");
        assert_eq!(size_text(&list(&t.0).unwrap().into_iter().find(|e| e.dir).unwrap()), "2 items");
    }

    #[test]
    fn names_sort_by_number_and_without_case() {
        let mut m = Model::new(Mode::Open, "/x".into(), vec![], 0);
        let all = ["file10", "File2", "file1", "b", "A"].map(|n| entry(n, false, 0));
        m.loaded("/x".as_ref(), Ok(all.into_iter().chain([entry("z", true, 0)]).collect()));
        assert_eq!(names(&m), ["z", "A", "b", "file1", "File2", "file10"]);
        m.sort_by(SortKey::Name);
        assert_eq!(names(&m), ["z", "file10", "File2", "file1", "b", "A"]);
    }

    #[test]
    fn sizes_as_text() {
        for (size, text) in [(999, "999 B"), (640_000, "640 kB"), (999_999, "1.0 MB"), (3_200_000, "3.2 MB"), (8_100_000_000, "8.1 GB")] {
            assert_eq!(size_text(&entry("f", false, size)), text);
        }
        assert_eq!(size_text(&entry("d", true, 1)), "1 item");
        assert_eq!(size_text(&entry("d", true, u64::MAX)), "");
    }

    #[test]
    fn answers_by_mode() {
        let t = fixture("answers");
        let dir = &t.0;
        let mut m = open(Mode::Open, dir, vec![]);
        assert_eq!(m.answer("".as_ref()), None);
        m.select("A.txt".as_ref(), false);
        assert_eq!(m.answer("".as_ref()), Some(vec![dir.join("A.txt")]));
        m.select("b.png".as_ref(), true); // one file only
        assert_eq!(m.selected(), [dir.join("b.png")]);
        m.select("sub".as_ref(), false); // a folder is not a file to open
        assert_eq!(m.answer("".as_ref()), None);

        let mut many = open(Mode::OpenMany, dir, vec![]);
        many.select("b.png".as_ref(), false);
        many.select("A.txt".as_ref(), true);
        assert_eq!(many.answer("".as_ref()), Some(vec![dir.join("A.txt"), dir.join("b.png")]));
        many.set_typed("png"); // what is filtered out is not answered
        assert_eq!(many.answer("".as_ref()), Some(vec![dir.join("b.png")]));
        many.set_typed("");
        many.select("A.txt".as_ref(), true); // again: off
        assert_eq!(many.selected(), [dir.join("b.png")]);

        let s = Model::new(Mode::Save, dir.clone(), vec![], 0);
        assert_eq!(s.answer("new.pdf".as_ref()), Some(vec![dir.join("new.pdf")]));
        for bad in ["", "a/b", ".", ".."] {
            assert_eq!(s.answer(bad.as_ref()), None, "{bad}");
        }

        let mut f = open(Mode::Folder, dir, vec![]);
        assert_eq!(names(&f), ["sub"]);
        assert_eq!(f.answer("".as_ref()), Some(vec![dir.clone()]));
        f.select("sub".as_ref(), false);
        assert_eq!(f.answer("".as_ref()), Some(vec![dir.join("sub")]));
    }

    #[test]
    fn history() {
        let mut m = Model::new(Mode::Open, "/a/b".into(), vec![], 0);
        assert!(!m.back() && !m.can_back());
        m.set_typed("q");
        assert!(m.up());
        assert_eq!((m.folder(), m.typed()), (Path::new("/a"), ""));
        assert!(m.up() && !m.up());
        assert!(m.back() && m.back());
        assert_eq!(m.folder(), Path::new("/a/b"));
        assert!(!m.back());
    }

    #[test]
    fn odd_names_and_unreadable_folders() {
        let t = fixture("odd");
        let dir = &t.0;
        let odd = OsString::from_vec(vec![0xff, b'.', b'p', b'n', b'g']);
        fs::write(dir.join(&odd), b"").unwrap();
        std::os::unix::fs::symlink("sub", dir.join("to-sub")).unwrap();
        std::os::unix::fs::symlink("gone", dir.join("broken")).unwrap();
        let mut m = open(Mode::Open, dir, vec![]);
        let by = |name: &str| m.visible().into_iter().find(|e| e.name == name).map(|e| (e.dir, e.size));
        assert_eq!((by("to-sub"), by("broken")), (Some((true, 2)), Some((false, 0))));
        m.select(&odd, false);
        assert_eq!(m.answer("".as_ref()), Some(vec![dir.join(&odd)]));
        m.go("/nonexistent/x".into());
        m.loaded("/nonexistent/x".as_ref(), list("/nonexistent/x".as_ref()));
        assert!(m.error().unwrap().starts_with("Can't read this folder"));
        assert!(m.visible().is_empty());
    }

    #[test]
    fn a_late_answer_for_another_folder_is_dropped() {
        let t = fixture("late");
        let mut m = Model::new(Mode::Open, t.0.clone(), vec![], 0);
        m.go(t.0.join("sub"));
        m.loaded(&t.0, list(&t.0));
        assert!(m.visible().is_empty());
    }

    #[test]
    fn completion() {
        let t = fixture("complete");
        let home = &t.0;
        for d in ["Documents", "Downloads", ".dots"] {
            fs::create_dir(home.join(d)).unwrap();
        }
        let got = |typed: &str| Model::complete(typed, home);
        let both = vec!["Documents/".to_string(), "Downloads/".to_string()];
        assert_eq!(got("~/Do"), ("~/Do".into(), both.clone()));
        assert_eq!(got("~/do"), ("~/Do".into(), both));
        assert_eq!(got("~/Doc"), ("~/Documents/".into(), vec!["Documents/".into()]));
        assert_eq!(got("~/a"), ("~/A.txt".into(), vec!["A.txt".into()])); // case only as a fallback
        assert_eq!(got("~/.d"), ("~/.dots/".into(), vec![".dots/".into()]));
        assert!(got("~").1.iter().all(|c| !c.starts_with('.')));
        let absolute = format!("{}/su", home.display());
        assert_eq!(got(&absolute).0, format!("{}/sub/", home.display()));
        for unchanged in ["~/nope/x", "~/zzz", "relative", ""] {
            assert_eq!(got(unchanged), (unchanged.to_string(), vec![]));
        }
    }

    #[test]
    fn twenty_thousand_files() {
        let entries: Vec<Entry> = (0..20_000).map(|i| entry(&format!("f{i}.txt"), false, i)).collect();
        let mut m = Model::new(Mode::Open, "/x".into(), vec![], 0);
        m.loaded("/x".as_ref(), Ok(entries));
        let t = std::time::Instant::now();
        m.set_typed("1999");
        assert_eq!(m.visible().len(), 12); // f1999, f11999, f19990-f19999
        assert!(t.elapsed() < std::time::Duration::from_millis(200));
    }

    #[test]
    fn many_patterns_refilter_quickly() {
        let entries: Vec<Entry> = (0..20_000).map(|i| entry(&format!("Picture {i}.EXT{}", i % 40), false, i)).collect();
        let patterns = |range: std::ops::Range<u32>| range.map(|i| format!("*.Ext{i}")).collect();
        let filters = vec![Filter { name: "a".into(), patterns: patterns(50..80) }, Filter { name: "b".into(), patterns: patterns(10..40) }];
        let mut m = Model::new(Mode::Open, "/x".into(), filters, 0);
        m.loaded("/x".as_ref(), Ok(entries));
        assert!(m.visible().is_empty());
        let t = std::time::Instant::now();
        m.set_filter(1);
        let took = t.elapsed();
        assert_eq!(m.visible().len(), 15_000);
        assert!(took < std::time::Duration::from_millis(200), "{took:?}");
    }
}
