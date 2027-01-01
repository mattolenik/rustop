//! The threads that read the disk for the window, so that the UI never waits. A mount that hangs may take
//! for ever to answer: whatever names a folder or a file that can be on one is asked `Apart`, on a thread of its own,
//! so that it holds up nothing else; and never more than so many at once. A place that gave no answer is asked again
//! only after a while, and each time after twice as long: it may be mounted anew by then, and the thread that hung is
//! never heard of again.

use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::io::Read;
use std::mem::discriminant;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use rustop_common::icons;
use rustop_common::dialog::{files, picture};
use rustop_common::dialog::files::{Model, Roots, Sidebar, bookmark, edit_bookmarks, find, places};

use crate::entry::{self, Entry, Kind};
use crate::ipc::Request;
use crate::request;
use crate::mime;
use crate::names;
use crate::order::{self, Order, Ordered, Sort, SortKey};
use crate::pane::put_in_order;
use crate::place::{Place, nearest_existing};
use crate::recent;
use crate::rename;
use crate::trash;
use crate::ui::SILENT;
use crate::volumes;
use crate::clipboard::still_there;
#[cfg(not(test))]
use crate::clipboard as board;
// A test never touches the clipboard of the session it runs in.
#[cfg(test)]
use crate::clipboard::fake as board;

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    /// For a pane, by `Pane::id`, and in its order: of its listings only the last asked for counts.
    List(u64, Place, Order),
    /// How many entries each of these folders has, which came into a pane's view since its last `List`.
    Count(u64, Vec<PathBuf>),
    /// A pane is listed again: what was still to be counted for it no longer is. `Requests` sends it.
    Uncount(u64),
    /// What a MIME type is called.
    Describe(String),
    /// The first of these icons that a theme has.
    Icon(IconKey, Vec<String>),
    /// Complete a typed path.
    Complete(String),
    /// Where a typed path leads from `from`.
    Find { text: String, from: PathBuf },
    /// What a path given at launch is, whatever bytes it has.
    Locate(PathBuf),
    /// The folders in a folder.
    Folders(PathBuf),
    /// What the preview pane says of a file or folder beyond what is listed.
    Preview(PathBuf),
    Sidebar,
    Bookmarks(Edit),
    /// The files New file offers: those of the XDG Templates folder.
    Templates,
    /// The two things of a conflict, as its sheet shows them.
    Sides(PathBuf, PathBuf),
    /// What is on the clipboard.
    Clipboard,
    /// Put these files there, cut or copied.
    Hold(Vec<PathBuf>, bool),
    HoldText(String),
    /// What is on it, to be pasted into the one folder or the other.
    Paste(Option<PathBuf>, Option<PathBuf>),
    /// These were cut, and a job that was to move them has ended: only those still in their place stay on it.
    Release(Vec<PathBuf>),
    /// The text on it, for a text field: so numbered in the answer.
    Text(u64),
    /// What became of these, which a job took from their places: each with the place it was to get, if any.
    Became(Vec<(PathBuf, Option<PathBuf>)>),
    /// Whether these can be renamed so (from, to), all that a sheet of this number has, and in which order.
    Names(u64, Vec<(PathBuf, PathBuf)>),
    /// How much there is in the Trash.
    InTrash,
    /// What Empty Trash would delete.
    ToEmpty,
    /// What another launch or program asked for: what there is of it.
    Show(Request),
    /// Start another window, at this folder.
    NewWindow(Option<PathBuf>),
    /// What a drop from this folder into that one would meet. No folder: the things dragged are of several, or not known yet.
    Landing(Option<PathBuf>, PathBuf),
    /// The type that each of these files is opened by.
    Types(Vec<PathBuf>),
    /// The free and the total bytes of the volume a path is on.
    Space(PathBuf),
    /// Which of these, dropped on the bookmarks, are folders.
    AreFolders(Vec<PathBuf>),
    /// Watch a folder with this inotify descriptor: the watcher's own (`watch::Watcher`), which is told the answer.
    Watch(i32, PathBuf),
}

/// The files on the clipboard, if there are any, and whether they were cut.
pub type Held = Option<(Vec<PathBuf>, bool)>;

/// The places, bookmarks and mounted devices there are now, the last by this program's own table of mounts.
fn sidebar(roots: &Roots) -> Sidebar {
    let mut listed = files::sidebar(roots);
    // A folder that the file has twice is one row: by its path a row is known, and its name's field.
    let mut seen = HashSet::new();
    listed.bookmarks.retain(|mark| seen.insert(mark.path.clone()));
    Sidebar { devices: places::devices(&volumes::mount_table()), ..listed }
}

/// What an icon is known by: the first of its names, its pixels a side, and whether it is for a dark scheme.
pub type IconKey = (String, u32, bool);

/// A change of GTK's bookmarks, which the picker shares.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Add(PathBuf),
    Remove(PathBuf),
    /// Empty: the folder's own name again.
    Rename(PathBuf, String),
    /// To this place among them.
    Move(PathBuf, usize),
    /// These, which are folders (`Req::AreFolders`).
    AddFolders(Vec<PathBuf>),
}

/// A folder, and the name of the file in it if the path was one's.
pub type Found = Result<(PathBuf, Option<OsString>), String>;

pub enum Reply {
    /// With how they were put in order.
    Listed(Place, Result<Vec<Entry>, String>, Option<Ordered>),
    /// In place of a listing: the folder is not there. What the system says, and the nearest folder above it that is.
    Gone(Place, String, PathBuf),
    /// One for each folder that could be counted.
    Counted(PathBuf, u64),
    /// What a MIME type is called, if that is known.
    Described(String, String),
    /// None: no theme has it.
    Icon(IconKey, Option<egui::ColorImage>),
    /// For the text that was asked about: what it completed to, and the candidates.
    Completed(String, String, Vec<String>),
    /// For the text that was asked about.
    Found(String, Found),
    Located(PathBuf, Found),
    /// The folders in this one, by name.
    Folders(PathBuf, Result<Vec<Entry>, String>),
    Previewed(PathBuf, Facts),
    Sidebar(Sidebar),
    /// The bookmarks or the clipboard could not be changed.
    Failed(String),
    Templates(Vec<PathBuf>),
    /// For the two paths asked about: what is there now, the link and not what it leads to. None: it cannot be read.
    Sides(PathBuf, PathBuf, [Option<Side>; 2]),
    Clipboard(Held),
    /// What is on the clipboard, or that it doesn't answer; and which of those files still exist.
    Pasted(Option<PathBuf>, Option<PathBuf>, Result<Held, String>, Vec<PathBuf>),
    Text(u64, Option<String>),
    /// For each path asked about: what is there now, or where it was to go; None if it is at neither.
    Became(Vec<(PathBuf, Option<Entry>)>),
    /// `rename::order`'s pairs, or why they cannot be renamed so.
    Names(u64, Result<Vec<(PathBuf, PathBuf)>, Unfit>),
    /// How many things there are in the Trash, with those that are not listed. It also comes with the Trash's listing.
    InTrash(usize),
    ToEmpty(Vec<trash::Item>),
    /// With what was asked for.
    Shown(Request, request::Found),
    /// For the two folders asked about.
    Landing(Option<PathBuf>, PathBuf, Landing),
    /// For the files asked about, each one's type or why it cannot be opened.
    Types(Vec<PathBuf>, Vec<Result<String, String>>),
    Space(PathBuf, Option<(u64, u64)>),
    /// Of what was asked about, the folders.
    AreFolders(Vec<PathBuf>),
}

/// What the disk has against new names: those that something else has, and the items that are not there any more.
#[derive(Debug, Default, PartialEq)]
pub struct Unfit {
    pub taken: Vec<PathBuf>,
    pub gone: HashSet<PathBuf>,
    /// The first that could not be looked at, and why.
    pub error: Option<String>,
}

/// What a drop into a folder meets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    /// It is on the file system that the things come from.
    pub same_fs: bool,
    pub writable: bool,
}

fn landing(from: Option<&Path>, to: &Path) -> Landing {
    use std::os::unix::fs::MetadataExt;
    let device = |path: &Path| path.metadata().ok().map(|m| m.dev());
    Landing { same_fs: from.and_then(device).is_some_and(|from| Some(from) == device(to)), writable: crate::ops::copy::writable(to) }
}

/// One of the two things of a conflict.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub folder: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// So many templates at the most: they are a menu.
const TEMPLATES: usize = 50;

/// The regular files of the XDG Templates folder that are not hidden, by name. A link to a file is one.
fn templates(roots: &Roots) -> Vec<PathBuf> {
    let named = std::fs::read(roots.config.join("user-dirs.dirs")).unwrap_or_default();
    let Some(folder) = places::user_dir(&roots.home, &String::from_utf8_lossy(&named), "TEMPLATES") else { return Vec::new() };
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path());
    let shown = |path: &PathBuf| path.file_name().is_some_and(|name| !name.as_bytes().starts_with(b".")) && path.metadata().is_ok_and(|m| m.is_file());
    let mut files: Vec<PathBuf> = files.filter(shown).collect();
    files.sort_by(|a, b| rustop_common::natural(&a.to_string_lossy(), &b.to_string_lossy()));
    files.truncate(TEMPLATES);
    files
}

/// Of a file: how it begins, if it is text, and a picture's size. Of a folder: how many entries it
/// has, and the bytes free on its volume.
#[derive(Debug, Default, PartialEq)]
pub struct Facts {
    pub text: Option<String>,
    pub pixels: Option<[u32; 2]>,
    pub items: Option<u64>,
    pub free: Option<u64>,
}

/// So much of a text is shown.
const START: u64 = 4096;

fn facts(path: &Path) -> Facts {
    let Ok(meta) = std::fs::metadata(path) else { return Facts::default() };
    if meta.is_dir() {
        return Facts { items: entry::count(path), free: volumes::free(path).map(|(free, _)| free), ..Facts::default() };
    }
    // Reading a pipe or a device could go on for ever.
    if !meta.is_file() {
        return Facts::default();
    }
    let mime = path.file_name().and_then(|name| mime::Db::system().of_name(name)).unwrap_or_default();
    if mime.starts_with("image/") {
        // An svg has no size of its own here. (`f32` has every whole number that a side can be.)
        let pixels = (mime != "image/svg+xml").then(|| picture::size(path, u32::MAX).ok()).flatten();
        return Facts { pixels: pixels.map(|size| size.map(|side| side.round() as u32)), ..Facts::default() };
    }
    Facts { text: text(path, mime, START), ..Facts::default() }
}

/// How a file begins, so many bytes of it, if it is a text; `mime` is its type by its name.
pub fn text(path: &Path, mime: &str, most: u64) -> Option<String> {
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(most).read_to_end(&mut head)).ok()?;
    let text = match mime::sniff(&head[..head.len().min(START as usize)]) {
        "text/plain" | "text/x-shellscript" => true,
        // By its name a video (`.ts`) can be a text.
        "application/octet-stream" => mime.starts_with("text/") && !head.contains(&0),
        _ => false,
    };
    text.then(|| start_of(&head))
}

/// As it can be drawn: without a letter cut in half at the end, and without control characters.
fn start_of(head: &[u8]) -> String {
    let whole = match std::str::from_utf8(head) {
        Err(e) if e.error_len().is_none() => &head[..e.valid_up_to()],
        _ => head,
    };
    String::from_utf8_lossy(whole).replace(|c: char| c.is_control() && c != '\n' && c != '\t', "")
}

/// The way to the threads.
#[derive(Clone)]
pub struct Requests {
    /// The sidebar, the bookmarks and the templates.
    first: Sender<Req>,
    /// What became of a job's things: in their order, since the last said counts.
    became: Sender<Req>,
    counts: Sender<Req>,
    trash: Sender<Req>,
    types: Sender<Req>,
    /// Another program may take its time to hand over what it copied.
    clipboard: Sender<Req>,
    apart: Arc<Apart>,
}

impl Requests {
    pub fn send(&self, req: Req) {
        if let Req::List(pane, ..) = &req {
            self.send(Req::Uncount(*pane));
        }
        let to = match &req {
            Req::List(..) | Req::Complete(_) | Req::Find { .. } | Req::Locate(_) | Req::Folders(_) | Req::Preview(_) | Req::Sides(..) | Req::Names(..) | Req::Show(_) | Req::Landing(..) | Req::Types(_) | Req::Space(_) | Req::AreFolders(_) | Req::Watch(..) => return Apart::ask(&self.apart, req),
            Req::Count(..) | Req::Uncount(_) => &self.counts,
            Req::InTrash | Req::ToEmpty => &self.trash,
            Req::Describe(_) | Req::Icon(..) | Req::NewWindow(_) => &self.types,
            Req::Clipboard | Req::Hold(..) | Req::HoldText(_) | Req::Paste(..) | Req::Release(_) | Req::Text(_) => &self.clipboard,
            Req::Became(_) => &self.became,
            Req::Sidebar | Req::Bookmarks(_) | Req::Templates => &self.first,
        };
        // The threads end only with the window.
        let _ = to.send(req);
    }

    /// How many of what is asked apart have not answered.
    #[cfg(test)]
    pub fn unanswered(&self) -> usize {
        self.apart.running()
    }

    /// Reload: the place is read again though it gave no answer so often that it is no longer read by itself.
    pub fn anew(&self, place: &Place) {
        self.apart.asked().anew.push(place.clone());
    }

    /// Whether a place has given no answer so often that it is read again only when Reload asks.
    pub fn given_up(&self, place: &Place) -> bool {
        let asked = self.apart.asked();
        let of = |req: &Req| matches!(req, Req::List(_, other, _) if other == place);
        asked.running.iter().filter(|(req, ..)| of(req)).count() as u32 > RETRIES && !asked.anew.contains(place)
    }

    /// Whether a place is not even asked, since as many others as are asked at once give no answer.
    pub fn crowded_out(&self, place: &Place) -> bool {
        let of = |req: &Req| matches!(req, Req::List(_, other, _) if other == place);
        let asked = self.apart.asked();
        asked.waiting.iter().any(of) && !asked.running.iter().any(|(req, ..)| of(req))
    }
}

/// So many requests of one kind are answered at once; more wait until one of those is done. If they are all of mounts
/// that hang the others wait as long as they do, and what they are for says that it has no answer.
pub const AT_ONCE: usize = if cfg!(test) { 3 } else { 16 };

/// Of the paths that Tab completes three are asked about at a time, so that one under a path that hangs does not end
/// completing; and the last of the others waits.
fn at_once(req: &Req) -> usize {
    if matches!(req, Req::Complete(_)) { AT_ONCE.min(3) } else { AT_ONCE }
}

/// Answers each request on a thread of its own.
pub(crate) struct Apart {
    asked: Mutex<Asked>,
    answer: Box<Answer>,
}

/// Answers a request. Its second argument says whether the answer is still believed once it is there: not if a newer
/// request for the same place has answered meanwhile.
type Answer = dyn Fn(Req, &dyn Fn() -> bool) + Send + Sync;

#[derive(Default)]
struct Asked {
    /// Those with a thread that has not answered: since when, and the how-manieth it is of all.
    running: Vec<(Req, Instant, u64)>,
    waiting: Vec<Req>,
    begun: u64,
    /// Those of `running` that a newer request for the same place has passed: it has answered, and what the older one
    /// may still say (that a mount, since taken away and put back, can't be read) is not believed.
    passed: Vec<u64>,
    /// When `Apart::begin` is called next by itself, for a request that waits for a reading to be old enough.
    wakes: Option<Instant>,
    /// The places that Reload asked for: read once more, however often they gave no answer.
    anew: Vec<Place>,
}

/// A place that gives no answer is read again by itself so often, each time on a thread that may never end: with
/// the first, six threads of the sixteen there are for listings. After that only Reload reads it again.
const RETRIES: u32 = 5;

/// How old the last reading of a place must be before another is begun, with so many that have not answered: twice
/// as old each time, and a minute at the most, after which a place that is healthy again is read.
fn again_after(threads: u32) -> Duration {
    SILENT.saturating_mul(1 << threads.saturating_sub(1).min(8)).min(Duration::from_secs(60))
}

/// Whether the answer to one is that to the other: one listing is for all that show the place, and one with another order
/// puts it in that itself.
fn same(a: &Req, b: &Req) -> bool {
    matches!((a, b), (Req::List(_, a, _), Req::List(_, b, _)) if a == b) || a == b
}

/// Whether a request that waits is no longer wanted once the other is there: of a pane's listings, and of what is asked
/// about one thing at a time, the last counts.
fn outdated(old: &Req, new: &Req) -> bool {
    match (old, new) {
        (Req::List(a, ..), Req::List(b, ..)) => a == b,
        // Each of these is wanted, whatever is asked after it.
        (Req::Locate(_) | Req::Show(_) | Req::Landing(..) | Req::Types(_) | Req::Space(_) | Req::AreFolders(_) | Req::Watch(..), _) => same(old, new),
        _ => discriminant(old) == discriminant(new),
    }
}

impl Asked {
    fn add(&mut self, req: Req) {
        self.waiting.retain(|old| !outdated(old, &req));
        self.waiting.push(req);
    }

    /// The next one to be answered, and the how-manieth it is. While a place is still being read, a newer request for it
    /// waits, and gives no other thread to a mount that hangs: until the reading is `SILENT` old, when it is given up
    /// for a thread that will never answer; the third for a place waits twice as long after the second, and so on. The
    /// threads given up still count among those of their kind.
    /// `now`: the time, read once for this and for `due`: what is not old enough for the one is what the other wakes for.
    fn next(&mut self, now: Instant) -> Option<(Req, u64)> {
        let ready = |req: &Req| self.read_from(req).is_none_or(|from| from <= now) && !self.given_up(req) && self.running.iter().filter(|(other, ..)| discriminant(other) == discriminant(req)).count() < at_once(req);
        let req = self.waiting.remove(self.waiting.iter().position(ready)?);
        self.waiting.retain(|other| !same(other, &req));
        if let Req::List(_, place, _) = &req {
            self.anew.retain(|other| other != place);
        }
        self.begun += 1;
        self.running.push((req.clone(), now, self.begun));
        Some((req, self.begun))
    }

    /// Whether so many readings of its place have not answered that it is not read again by itself.
    fn given_up(&self, req: &Req) -> bool {
        let asked_anew = matches!(req, Req::List(_, place, _) if self.anew.contains(place));
        !asked_anew && self.running.iter().filter(|(other, ..)| same(other, req)).count() as u32 > RETRIES
    }

    /// From when a request may be begun though its place is still being read: once the last reading is old enough.
    /// None if the place is not being read.
    fn read_from(&self, req: &Req) -> Option<Instant> {
        let reading = self.running.iter().filter(|(other, ..)| same(other, req));
        let (threads, last) = reading.fold((0u32, None), |(threads, last): (u32, Option<Instant>), (_, since, _)| (threads + 1, last.max(Some(*since))));
        Some(last? + again_after(threads))
    }

    /// When the first of those that wait for a reading to be old enough may begin: nothing else would begin it then.
    fn due(&self, now: Instant) -> Option<Instant> {
        self.waiting.iter().filter(|req| !self.given_up(req)).filter_map(|req| self.read_from(req)).filter(|from| *from > now).min()
    }

    /// The one that began then has answered: the older readings of its place are passed.
    fn done(&mut self, req: &Req, nth: u64) {
        self.running.retain(|(.., other)| *other != nth);
        self.passed.retain(|other| *other != nth);
        let older = self.running.iter().filter(|(other, _, began)| same(other, req) && *began < nth).map(|(.., began)| *began);
        self.passed.extend(older);
    }

    /// Whether what that request has to say is still to be told.
    fn believed(&self, nth: u64) -> bool {
        !self.passed.contains(&nth)
    }
}

impl Apart {
    /// `answer` is called on a thread of its own for each request.
    pub(crate) fn new(answer: impl Fn(Req, &dyn Fn() -> bool) + Send + Sync + 'static) -> Arc<Apart> {
        Arc::new(Apart { asked: Mutex::default(), answer: Box::new(answer) })
    }

    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn ask(self: &Arc<Apart>, req: Req) {
        self.asked().add(req);
        self.begin();
    }

    /// How many have not answered.
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.asked().running.len()
    }

    fn begin(self: &Arc<Apart>) {
        let now = Instant::now();
        while let Some((req, nth)) = { self.asked().next(now) } {
            let apart = self.clone();
            std::thread::spawn(move || {
                (apart.answer)(req.clone(), &|| apart.asked().believed(nth));
                apart.asked().done(&req, nth);
                apart.begin();
            });
        }
        // What waits for a reading to be old enough begins then by itself: a Reload pressed a moment too early.
        let due = {
            let mut asked = self.asked();
            let due = asked.due(now).filter(|due| asked.wakes.is_none_or(|at| *due < at));
            asked.wakes = due.or(asked.wakes);
            due
        };
        if let Some(due) = due {
            let apart = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                apart.asked().wakes.take_if(|at| *at == due);
                apart.begin();
            });
        }
    }
}

pub fn spawn(ctx: egui::Context, roots: Roots) -> (Requests, Receiver<Reply>) {
    start(ctx, roots, answer)
}

pub(crate) fn start(ctx: egui::Context, roots: Roots, answer: fn(Req, &Roots) -> Vec<Reply>) -> (Requests, Receiver<Reply>) {
    let (reply_tx, replies) = channel();
    // False once the window is gone.
    let reply = move |req: Req, believed: &dyn Fn() -> bool| {
        // What makes the decoder of a picture panic, say, must not cost the others their answers.
        let answers = std::panic::catch_unwind(|| answer(req.clone(), &roots)).unwrap_or_else(|_| no_answer(req));
        // (A reading that was given up, and answers after a newer one has: what it says is of the place as it was.)
        believed() && answers.into_iter().all(|reply| {
            let sent = reply_tx.send(reply).is_ok();
            ctx.request_repaint();
            sent
        })
    };
    let thread = || {
        let (requests, waiting) = channel();
        let reply = reply.clone();
        std::thread::spawn(move || serve(&waiting, move |req| reply(req, &|| true)));
        requests
    };
    let (first, became, counts, trash, types, clipboard) = (thread(), thread(), thread(), thread(), thread(), thread());
    let apart = Apart::new(move |req, believed| {
        reply(req, believed);
    });
    (Requests { first, became, counts, trash, types, clipboard, apart }, replies)
}

/// Answers until the window is gone.
fn serve(requests: &Receiver<Req>, reply: impl Fn(Req) -> bool) {
    let mut queue = Queue::default();
    loop {
        // One at a time, so that what is asked meanwhile can come first, or in its place.
        requests.try_iter().for_each(|req| queue.add(req));
        let Some(req) = queue.next() else {
            let Ok(req) = requests.recv() else { return };
            queue.add(req);
            continue;
        };
        if !reply(req) {
            return;
        }
    }
}

/// For a request that made its thread panic: whoever waits for it hears that there is no answer.
fn no_answer(req: Req) -> Vec<Reply> {
    let why = || "Something went wrong in this program as it looked".to_string();
    vec![match req {
        Req::List(_, place, _) => Reply::Listed(place, Err(why()), None),
        Req::Icon(key, _) => Reply::Icon(key, None),
        Req::Complete(text) => Reply::Completed(text.clone(), text, Vec::new()),
        Req::Find { text, .. } => Reply::Found(text, Err(why())),
        Req::Locate(path) => Reply::Located(path, Err(why())),
        Req::Folders(dir) => Reply::Folders(dir, Err(why())),
        Req::Preview(path) => Reply::Previewed(path, Facts::default()),
        Req::Sides(from, to) => Reply::Sides(from, to, [None; 2]),
        Req::Text(nth) => Reply::Text(nth, None),
        Req::Paste(chosen, shown) => Reply::Pasted(chosen, shown, Err(why()), Vec::new()),
        Req::Names(sheet, _) => Reply::Names(sheet, Err(Unfit { error: Some(why()), ..Unfit::default() })),
        Req::Show(request) => Reply::Shown(request, request::Found { news: Some(why()), ..Default::default() }),
        Req::Landing(from, to) => Reply::Landing(from, to, Landing { same_fs: false, writable: false }),
        Req::Types(files) => {
            let types = files.iter().map(|_| Err(why())).collect();
            Reply::Types(files, types)
        }
        Req::Space(path) => Reply::Space(path, None),
        Req::AreFolders(_) => Reply::AreFolders(Vec::new()),
        // Nobody waits for these, or what they are of is asked about again.
        Req::Watch(..) | Req::Count(..) | Req::Uncount(_) | Req::Describe(_) | Req::Sidebar | Req::Templates | Req::Clipboard | Req::InTrash | Req::Became(_) => return Vec::new(),
        Req::Bookmarks(_) | Req::Hold(..) | Req::HoldText(_) | Req::Release(_) | Req::ToEmpty | Req::NewWindow(_) => Reply::Failed(why()),
    }]
}

pub(crate) fn answer(req: Req, roots: &Roots) -> Vec<Reply> {
    // One that does not answer has no files, as far as is known.
    let held = || Reply::Clipboard(board::get().unwrap_or_default());
    let located = |text: &str, from: &Path| find(text, from, &roots.home, false).map(|found| (found.folder, found.name));
    match req {
        Req::List(_, place, order) => {
            let listed = |place, mut result: Result<Vec<Entry>, String>| {
                let ordered = result.as_mut().ok().map(|entries| put_in_order(entries, order, mime::kind));
                Reply::Listed(place, result, ordered)
            };
            mime::Db::system(); // read here, before the window asks what type an entry is
            vec![match &place {
                Place::Folder(dir) => match entry::list(dir) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        let nearest = nearest_existing(dir);
                        Reply::Gone(place, e.to_string(), nearest)
                    }
                    result => listed(place, result.map_err(|e| e.to_string())),
                },
                Place::Recent => listed(place, recent::list(&rustop_common::data_dir().join("recently-used.xbel"))),
                Place::Trash => {
                    let roots = trash::Roots::of(roots);
                    let items = trash::list(&roots);
                    let all = items.len() + trash::leftovers(&roots, &items).len();
                    return vec![Reply::InTrash(all), listed(place, Ok(items.iter().filter_map(trash::Item::entry).collect()))];
                }
                // It has threads of its own.
                Place::Search { .. } => return Vec::new(),
            }]
        }
        Req::Count(_, dirs) => dirs.into_iter().filter_map(|dir| entry::count(&dir).map(|items| Reply::Counted(dir, items))).collect(),
        Req::Uncount(_) => Vec::new(),
        Req::Describe(mime) => mime::describe(&mime).map(|text| Reply::Described(mime, text)).into_iter().collect(),
        Req::Icon(key, names) => {
            let (px, dark) = (key.1, key.2);
            let roots = icons::icon_roots();
            let load = || names.iter().find_map(|name| icons::load(&icons::find_icon(name, &roots, &icons::themes(dark), px)?, px));
            vec![Reply::Icon(key, load())]
        }
        Req::Complete(text) => {
            let (full, candidates) = Model::complete(&text, &roots.home);
            vec![Reply::Completed(text, full, candidates)]
        }
        Req::Find { text, from } => {
            let found = located(&text, &from);
            vec![Reply::Found(text, found)]
        }
        Req::Locate(path) => {
            let found = located("", &path);
            vec![Reply::Located(path, found)]
        }
        Req::Folders(dir) => {
            let folders = entry::list(&dir).map_err(|e| e.to_string()).map(|mut entries| {
                entries.retain(|e| e.kind == Kind::Folder);
                let by_name = Sort { key: SortKey::Name, descending: false, folders_first: true };
                order::sort(&mut entries, by_name, order::by_extension);
                entries
            });
            vec![Reply::Folders(dir, folders)]
        }
        Req::Preview(path) => {
            let facts = facts(&path);
            vec![Reply::Previewed(path, facts)]
        }
        Req::Sidebar => vec![Reply::Sidebar(sidebar(roots))],
        Req::Bookmarks(edit) => {
            let file = roots.bookmarks();
            let done = match &edit {
                Edit::Add(folder) => bookmark(&file, folder, true),
                Edit::Remove(folder) => bookmark(&file, folder, false),
                Edit::Rename(folder, name) => edit_bookmarks(&file, |text| places::rename_bookmark(text, folder, name)),
                // By its path: another program may have changed the file since it was drawn.
                Edit::Move(folder, to) => edit_bookmarks(&file, |text| {
                    let all = places::bookmarks(text);
                    // Those that are rows, as `sidebar` has them.
                    let mut rows = (0..all.len()).filter(|&i| all[..i].iter().all(|before| before.path != all[i].path));
                    match (all.iter().position(|p| p.path == *folder), rows.nth(*to)) {
                        (Some(from), Some(to)) => places::move_bookmark(text, from, to),
                        _ => text.into(),
                    }
                }),
                // (Whether they are folders was looked at before, apart: this thread reads the sidebar too.)
                Edit::AddFolders(folders) => edit_bookmarks(&file, |text| folders.iter().fold(text.to_owned(), |text, folder| places::add_bookmark(&text, folder))),
            };
            done.err().map(Reply::Failed).into_iter().chain([Reply::Sidebar(sidebar(roots))]).collect()
        }
        Req::Templates => vec![Reply::Templates(templates(roots))],
        Req::Sides(from, to) => {
            let side = |path: &Path| path.symlink_metadata().ok().map(|m| Side { folder: m.is_dir(), size: m.len(), modified: m.modified().ok() });
            let sides = [side(&from), side(&to)];
            vec![Reply::Sides(from, to, sides)]
        }
        Req::Clipboard => vec![held()],
        Req::Hold(paths, cut) => match board::set(&paths, cut) {
            Ok(()) => vec![Reply::Clipboard(Some((paths, cut)))],
            Err(e) => vec![Reply::Failed(e), held()],
        },
        Req::HoldText(text) => {
            let failed = board::set_text(&text).err().map(Reply::Failed);
            failed.into_iter().chain([held()]).collect()
        }
        Req::Text(nth) => vec![Reply::Text(nth, board::get_text())],
        Req::Paste(chosen, shown) => {
            let held = board::get();
            let there = held.iter().flatten().flat_map(|(paths, _)| still_there(paths)).collect();
            vec![Reply::Pasted(chosen, shown, held, there)]
        }
        Req::Release(paths) => {
            let moved: HashSet<PathBuf> = paths.into_iter().collect();
            // Not if something else was put there meanwhile.
            let mut failed = None;
            if let Ok(Some((held, true))) = board::get()
                && held.iter().all(|path| moved.contains(path))
            {
                // By the disk, not by what the job says: a folder merged or cancelled half-way is still there.
                let left = still_there(&held);
                if left.is_empty() {
                    board::clear();
                } else if left.len() < held.len() {
                    failed = board::set(&left, true).err().map(Reply::Failed);
                }
            }
            failed.into_iter().chain([held()]).collect()
        }
        Req::Became(pairs) => {
            // Still where it was (left out, or put back), else where it was to go, if it got there. Where another of
            // them went is that one there now.
            let taken: HashSet<PathBuf> = pairs.iter().filter_map(|(_, to)| to.clone()).collect();
            let now = |(was, to): (PathBuf, Option<PathBuf>)| {
                let another = to.is_some() && taken.contains(&was);
                let entry = entry::read(&was).ok().filter(|_| !another).or_else(|| entry::read(&to?).ok());
                (was, entry)
            };
            vec![Reply::Became(pairs.into_iter().map(now).collect())]
        }
        Req::Names(sheet, pairs) => {
            let mut unfit = Unfit::default();
            let mut there = |path: &Path| match path.symlink_metadata() {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => {
                    unfit.error.get_or_insert_with(|| format!("“{}” can't be looked at: {}", names::one_line(path.file_name().unwrap_or_default()), names::reason(&e.to_string())));
                    true
                }
            };
            let all: HashSet<&PathBuf> = pairs.iter().map(|(from, _)| from).collect();
            let gone = all.iter().filter(|from| !there(from)).map(|from| from.to_path_buf()).collect();
            // (With an error that is what is said, and nothing is taken for something in the way.)
            let taken: Vec<PathBuf> = pairs.iter().filter(|(from, to)| !all.contains(to) && there(to) && !rename::itself(from, to)).map(|(_, to)| to.clone()).collect();
            unfit.gone = gone;
            if unfit.error.is_none() {
                unfit.taken = taken;
            }
            vec![Reply::Names(sheet, if unfit == Unfit::default() { Ok(rename::order(pairs)) } else { Err(unfit) })]
        }
        Req::InTrash => vec![Reply::InTrash(trash::everything(&trash::Roots::of(roots)).len())],
        Req::ToEmpty => vec![Reply::ToEmpty(trash::everything(&trash::Roots::of(roots)))],
        Req::Show(request) => vec![Reply::Shown(request.clone(), request::look(request))],
        Req::NewWindow(place) => request::new_window(place).err().map(Reply::Failed).into_iter().collect(),
        Req::Landing(from, to) => {
            let met = landing(from.as_deref(), &to);
            vec![Reply::Landing(from, to, met)]
        }
        Req::Types(files) => {
            let types = files.iter().map(|file| mime::to_open(file)).collect();
            vec![Reply::Types(files, types)]
        }
        Req::Space(path) => {
            let space = volumes::free(&path);
            vec![Reply::Space(path, space)]
        }
        Req::AreFolders(paths) => vec![Reply::AreFolders(paths.into_iter().filter(|path| path.is_dir()).collect())],
        // The watcher answers these itself.
        Req::Watch(..) => Vec::new(),
    }
}

/// What is still to do for one of the threads.
#[derive(Default)]
struct Queue {
    first: VecDeque<Req>,
    counts: VecDeque<(u64, PathBuf)>,
}

impl Queue {
    fn add(&mut self, req: Req) {
        match req {
            Req::Uncount(pane) => self.counts.retain(|(p, _)| *p != pane), // they were another listing's
            Req::Count(pane, dirs) => self.counts.extend(dirs.into_iter().map(|dir| (pane, dir))),
            req => {
                // Of these the last asked for counts; the others are each done.
                if matches!(req, Req::Sidebar | Req::Templates | Req::Clipboard | Req::InTrash | Req::ToEmpty) {
                    self.first.retain(|other| discriminant(other) != discriminant(&req));
                }
                self.first.push_back(req);
            }
        }
    }

    fn next(&mut self) -> Option<Req> {
        self.first.pop_front().or_else(|| self.counts.pop_front().map(|(pane, dir)| Req::Count(pane, vec![dir])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const BY_NAME: Order = Order { sort: Sort { key: SortKey::Name, descending: false, folders_first: true }, group: order::GroupBy::None };

    fn list(pane: u64, path: &str) -> Req {
        Req::List(pane, Place::Folder(path.into()), BY_NAME)
    }

    #[test]
    fn a_burst_is_done_in_order_and_only_what_is_still_wanted() {
        let count = |pane, path: &str| Req::Count(pane, vec![path.into()]);
        let add = |path: &str| Req::Bookmarks(Edit::Add(path.into()));
        let done = |reqs: Vec<Req>| {
            let mut queue = Queue::default();
            reqs.into_iter().for_each(|req| queue.add(req));
            std::iter::from_fn(|| queue.next()).collect::<Vec<_>>()
        };
        // Of the counts, those asked for since the pane was listed last.
        let burst = vec![count(1, "/a/x"), count(2, "/c/x"), Req::Uncount(1), count(1, "/b/x"), count(1, "/b/y")];
        assert_eq!(done(burst), [count(2, "/c/x"), count(1, "/b/x"), count(1, "/b/y")]);
        // Every type and icon.
        let types = vec![Req::Describe("a/b".into()), Req::Describe("a/c".into()), Req::Icon(("x".into(), 16, true), vec![]), Req::Icon(("y".into(), 16, true), vec![])];
        assert_eq!(done(types.clone()), types);
        // Every change is made.
        assert_eq!(done(vec![add("/a"), Req::Sidebar, add("/b"), Req::Sidebar]), [add("/a"), add("/b"), Req::Sidebar]);
    }

    #[test]
    fn one_listing_a_place_and_so_many_at_once() {
        let complete = |text: &str| Req::Complete(text.into());
        let mut asked = Asked::default();
        let begun = |asked: &mut Asked| std::iter::from_fn(|| asked.next(Instant::now())).map(|(req, _)| req).collect::<Vec<_>>();
        let done = |asked: &mut Asked, req: Req| {
            let nth = asked.running.iter().find(|(other, ..)| *other == req).unwrap().2;
            asked.done(&req, nth);
        };
        // Two that show one folder need it listed once; another pane's are its own.
        [list(1, "/a"), list(2, "/b"), list(1, "/c"), list(3, "/b")].into_iter().for_each(|req| asked.add(req));
        assert_eq!(begun(&mut asked), [list(2, "/b"), list(1, "/c")]);
        // Asked for again while it is read: once more after that, and no second thread meanwhile.
        [list(2, "/b"), list(4, "/b")].into_iter().for_each(|req| asked.add(req));
        assert_eq!(begun(&mut asked), []);
        done(&mut asked, list(2, "/b"));
        assert_eq!(begun(&mut asked), [list(2, "/b")]);
        // So many and no more, until one is done; a kind has its own number. The last asked of a pane is the one that waits.
        [list(5, "/d"), list(6, "/e"), list(6, "/f"), complete("/x")].into_iter().for_each(|req| asked.add(req));
        assert_eq!(begun(&mut asked), [list(5, "/d"), complete("/x")]);
        done(&mut asked, list(1, "/c"));
        assert_eq!(begun(&mut asked), [list(6, "/f")]);
        // Of what is typed three at a time, and then the last.
        for text in ["/xy", "/xyz"] {
            asked.add(complete(text));
            assert_eq!(begun(&mut asked), [complete(text)]);
        }
        [complete("/xyz1"), complete("/xyz12")].into_iter().for_each(|req| asked.add(req));
        assert_eq!(begun(&mut asked), []);
        done(&mut asked, complete("/x"));
        assert_eq!(begun(&mut asked), [complete("/xyz12")]);
        // Every path given at launch is looked at.
        [Req::Locate("/p".into()), Req::Locate("/q".into())].into_iter().for_each(|req| asked.add(req));
        assert_eq!(begun(&mut asked).len(), 2);
    }

    /// As on a mount that hangs: whatever names `/hangs` is never answered, and all else at once.
    fn hangs(req: Req, _: &Roots) -> Vec<Reply> {
        if format!("{req:?}").contains("/hangs") {
            loop {
                std::thread::park();
            }
        }
        match req {
            Req::List(_, place, _) => vec![Reply::Listed(place, Ok(Vec::new()), None)],
            Req::Landing(from, to) => vec![Reply::Landing(from, to, Landing { same_fs: true, writable: true })],
            Req::Show(request) => vec![Reply::Shown(request, Default::default())],
            Req::Complete(text) => vec![Reply::Completed(text.clone(), text, Vec::new())],
            Req::Preview(path) => vec![Reply::Previewed(path, Facts::default())],
            Req::InTrash => vec![Reply::InTrash(7)],
            Req::ToEmpty => vec![Reply::ToEmpty(Vec::new())],
            Req::Sidebar => vec![Reply::Sidebar(Sidebar::default())],
            _ => Vec::new(),
        }
    }

    fn nowhere() -> Roots {
        Roots { home: "/".into(), config: "/".into(), state: "/".into() }
    }

    #[test]
    fn what_hangs_holds_up_nothing_else() {
        let (requests, replies) = start(egui::Context::default(), nowhere(), hangs);
        let all = |folder: &str| {
            let at = |name: &str| PathBuf::from(folder).join(name);
            vec![Req::List(1, Place::Folder(at("a")), BY_NAME), Req::Count(1, vec![at("a")]), Req::Landing(None, at("a")), Req::Show(Request::Open(vec![at("a")])), Req::Complete(at("a").display().to_string()), Req::Preview(at("a")), Req::Became(vec![(at("a"), None)])]
        };
        all("/hangs").into_iter().for_each(|req| requests.send(req));
        std::thread::sleep(Duration::from_millis(50)); // each has begun
        let next = || replies.recv_timeout(Duration::from_secs(10)).expect("it waits for what hangs");
        for place in [Place::Folder("/a".into()), Place::Folder("/b".into()), Place::Trash, Place::Recent] {
            requests.send(Req::List(1, place.clone(), BY_NAME));
            assert!(matches!(next(), Reply::Listed(listed, ..) if listed == place));
        }
        requests.send(Req::InTrash);
        assert!(matches!(next(), Reply::InTrash(7)));
        requests.send(Req::ToEmpty);
        assert!(matches!(next(), Reply::ToEmpty(_)));
        requests.send(Req::Sidebar);
        assert!(matches!(next(), Reply::Sidebar(_)));
        for req in all("/ok") {
            let answered = matches!(req, Req::List(..) | Req::Landing(..) | Req::Show(_) | Req::Preview(_) | Req::Complete(_));
            requests.send(req);
            if answered {
                next();
            }
        }
        // Again and again the same folder: it has one thread, and the others are free for the rest.
        (0..50).for_each(|pane| requests.send(Req::List(pane, Place::Folder("/hangs/a".into()), BY_NAME)));
        assert_eq!(requests.apart.asked().running.iter().filter(|(req, ..)| matches!(req, Req::List(..))).count(), 1);
        requests.send(list(99, "/c"));
        assert!(matches!(next(), Reply::Listed(..)));
    }

    #[test]
    fn a_place_whose_reading_hung_is_read_again_once_that_is_long_ago() {
        // As a mount that hung when `/nas` was first read, and answers again after it was mounted anew.
        static HEALED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn nas(req: Req, roots: &Roots) -> Vec<Reply> {
            while format!("{req:?}").contains("/nas") && !HEALED.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::park();
            }
            hangs(req, roots)
        }
        let (requests, replies) = start(egui::Context::default(), nowhere(), nas);
        requests.send(list(1, "/nas"));
        std::thread::sleep(Duration::from_millis(50));
        HEALED.store(true, std::sync::atomic::Ordering::Relaxed);
        // Asked again at once, it waits for the reading that is under way: no second thread for a mount that may hang.
        requests.send(list(1, "/nas"));
        assert!(replies.recv_timeout(Duration::from_millis(200)).is_err());
        // Long after, that one is given up, and it is read again.
        requests.apart.asked().running.iter_mut().for_each(|(_, since, _)| *since = since.checked_sub(SILENT).unwrap());
        requests.send(list(1, "/nas"));
        assert!(matches!(replies.recv_timeout(Duration::from_secs(10)), Ok(Reply::Listed(place, ..)) if place == Place::Folder("/nas".into())));
        // The thread that hangs still counts among those of its kind; and each further one for the place waits twice as long.
        let mut asked = Asked::default();
        let begun = |asked: &mut Asked| std::iter::from_fn(|| asked.next(Instant::now())).map(|(req, _)| req).collect::<Vec<_>>();
        let older = |asked: &mut Asked, by: Duration| asked.running.iter_mut().for_each(|(_, since, _)| *since = since.checked_sub(by).unwrap());
        asked.add(list(1, "/nas"));
        assert_eq!(begun(&mut asked), [list(1, "/nas")]);
        older(&mut asked, SILENT);
        asked.add(list(1, "/nas"));
        assert_eq!(begun(&mut asked), [list(1, "/nas")]);
        asked.add(list(1, "/nas"));
        older(&mut asked, SILENT);
        assert_eq!(begun(&mut asked), []);
        older(&mut asked, SILENT);
        assert_eq!(begun(&mut asked), [list(1, "/nas")]);
        assert_eq!(asked.running.len(), 3);
        // One that answers takes only itself off.
        let last = asked.running[2].2;
        asked.done(&list(1, "/nas"), last);
        assert_eq!(asked.running.len(), 2);
        // What becomes old enough between the look for what may begin and the look for when to wake is not lost: both
        // go by one reading of the clock.
        let mut asked = Asked::default();
        asked.add(list(1, "/nas"));
        assert_eq!(begun(&mut asked).len(), 1);
        asked.add(list(1, "/nas"));
        let now = Instant::now();
        assert!(asked.next(now).is_none() && asked.due(now).is_some_and(|due| due > now));
        let due = asked.due(now).unwrap();
        assert!(asked.next(due).is_some() && asked.due(due).is_none());
        // Read again by itself five times, and then no more: only when Reload asks, once for that. (In a test three of
        // a kind run at once, so the readings that hang are put there by hand.)
        let hour = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap();
        let mut asked = Asked { running: (1..=RETRIES as u64).map(|nth| (list(1, "/nas"), hour, nth)).collect(), ..Default::default() };
        asked.add(list(1, "/nas"));
        assert!(!asked.given_up(&list(1, "/nas")) && begun(&mut asked).is_empty(), "the fifth time is the kind's to refuse, here");
        asked.running.push((list(1, "/nas"), hour, 6));
        let now = Instant::now();
        assert!(asked.given_up(&list(1, "/nas")) && asked.due(now).is_none() && asked.read_from(&list(1, "/nas")).is_some_and(|from| from <= now));
        asked.anew.push(Place::Folder("/nas".into()));
        assert!(!asked.given_up(&list(1, "/nas")) && !asked.given_up(&list(2, "/home")));
        // The window is told, for the pane to say so; and Reload is what asks anew.
        let nas = Place::Folder("/nas".into());
        asked.anew.clear();
        *requests.apart.asked() = asked;
        assert!(requests.given_up(&nas) && !requests.given_up(&Place::Folder("/home".into())));
        requests.anew(&nas);
        assert!(!requests.given_up(&nas));
    }

    #[test]
    fn a_request_that_waits_for_a_reading_begins_by_itself_and_within_a_minute() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let minute = Duration::from_secs(60);
        assert_eq!([1, 2, 3, 4, 9, 40].map(again_after), [SILENT, 2 * SILENT, 4 * SILENT, minute, minute, minute]);
        static HEALED: AtomicBool = AtomicBool::new(false);
        fn nas(req: Req, roots: &Roots) -> Vec<Reply> {
            while format!("{req:?}").contains("/early") && !HEALED.load(Ordering::Relaxed) {
                std::thread::park();
            }
            hangs(req, roots)
        }
        let (requests, replies) = start(egui::Context::default(), nowhere(), nas);
        requests.send(list(1, "/early"));
        std::thread::sleep(Duration::from_millis(50));
        HEALED.store(true, Ordering::Relaxed);
        // Reload is pressed a moment before the reading is old enough to be given up, and nothing else is asked or
        // answered after it: it is read when that moment has passed.
        let nearly = SILENT.checked_sub(Duration::from_millis(400)).unwrap();
        requests.apart.asked().running.iter_mut().for_each(|(_, since, _)| *since = since.checked_sub(nearly).unwrap());
        requests.send(list(1, "/early"));
        assert!(replies.recv_timeout(Duration::from_millis(150)).is_err(), "not before");
        assert!(matches!(replies.recv_timeout(Duration::from_secs(5)), Ok(Reply::Listed(place, ..)) if place == Place::Folder("/early".into())));
    }

    #[test]
    fn what_a_reading_says_after_a_newer_one_has_answered_is_not_believed() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        static LET_GO: AtomicBool = AtomicBool::new(false);
        static READINGS: AtomicUsize = AtomicUsize::new(0);
        // The first reading hangs, and says in the end that the place can't be read: it was mounted anew meanwhile.
        fn mounted_anew(req: Req, roots: &Roots) -> Vec<Reply> {
            if let Req::List(_, place, _) = &req
                && *place == Place::Folder("/back".into())
                && READINGS.fetch_add(1, Ordering::Relaxed) == 0
            {
                while !LET_GO.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return vec![Reply::Listed(place.clone(), Err("Stale file handle".into()), None)];
            }
            hangs(req, roots)
        }
        let (requests, replies) = start(egui::Context::default(), nowhere(), mounted_anew);
        requests.send(list(1, "/back"));
        std::thread::sleep(Duration::from_millis(50));
        requests.apart.asked().running.iter_mut().for_each(|(_, since, _)| *since = since.checked_sub(SILENT).unwrap());
        requests.send(list(1, "/back"));
        assert!(matches!(replies.recv_timeout(Duration::from_secs(5)), Ok(Reply::Listed(_, Ok(_), _))));
        LET_GO.store(true, Ordering::Relaxed);
        assert!(replies.recv_timeout(Duration::from_millis(300)).is_err(), "the old one's word does not replace the listing");
        assert_eq!((requests.apart.running(), requests.apart.asked().passed.len()), (0, 0));
        // One that nothing has passed is believed, whatever it says.
        requests.send(list(1, "/back"));
        assert!(matches!(replies.recv_timeout(Duration::from_secs(5)), Ok(Reply::Listed(..))));
    }

    #[test]
    fn a_panic_is_answered_and_the_thread_goes_on() {
        fn panics(req: Req, roots: &Roots) -> Vec<Reply> {
            if format!("{req:?}").contains("/hangs") {
                std::panic::resume_unwind(Box::new("said nowhere"));
            }
            hangs(req, roots)
        }
        let (requests, replies) = start(egui::Context::default(), nowhere(), panics);
        let next = || replies.recv_timeout(Duration::from_secs(10)).expect("no answer");
        requests.send(list(1, "/hangs"));
        assert!(matches!(next(), Reply::Listed(place, Err(_), None) if place == Place::Folder("/hangs".into())));
        requests.send(list(1, "/hangs"));
        assert!(matches!(next(), Reply::Listed(_, Err(_), None)));
        let icon = |name: &str| Req::Icon((name.into(), 16, true), Vec::new());
        requests.send(icon("/hangs"));
        assert!(matches!(next(), Reply::Icon(_, None)));
        requests.send(Req::Bookmarks(Edit::Add("/hangs".into())));
        assert!(matches!(next(), Reply::Failed(_)));
        requests.send(Req::Sidebar);
        assert!(matches!(next(), Reply::Sidebar(_)));
    }

    #[test]
    fn the_trash_lists_originals() {
        let dir = std::env::temp_dir().join(format!("file-explorer-worker-trash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let roots = Roots { home: dir.clone(), config: dir.join("config"), state: dir.join("state") };
        let trash = trash::Roots::of(&roots);
        assert_eq!(trash.home, dir.join("Trash"), "never the real one");
        let listing = |roots| {
            let mut replies = answer(Req::List(1, Place::Trash, BY_NAME), roots).into_iter();
            let (Some(Reply::InTrash(all)), Some(Reply::Listed(Place::Trash, Ok(mut entries), _))) = (replies.next(), replies.next()) else { panic!("no listing") };
            entries.sort_by(|a, b| a.origin.cmp(&b.origin));
            (all, entries)
        };
        assert_eq!(listing(&roots), (0, vec![]), "there is none yet");
        // Two of one name, one of them hidden no more.
        let paths = ["sub/.a.txt", ".a.txt"].map(|name| dir.join(name));
        for path in &paths {
            std::fs::write(path, "text").unwrap();
            trash::put(path, &trash, SystemTime::now()).unwrap();
        }
        std::fs::write(trash.home.join("files/stray"), "").unwrap();
        let (all, entries) = listing(&roots);
        assert_eq!((all, entries.len()), (3, 2), "what has no record is only counted");
        for (e, path) in entries.iter().zip([&paths[1], &paths[0]]) {
            assert_eq!((e.origin.as_ref(), e.name.to_str(), e.hidden, e.size, e.deleted.is_some()), (Some(path), Some(".a.txt"), false, 4, true));
            assert!(e.path.starts_with(trash.home.join("files")) && e.path.is_file());
        }
        let Reply::ToEmpty(items) = answer(Req::ToEmpty, &roots).remove(0) else { panic!("nothing to empty") };
        assert_eq!(items.len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_thread_answers() {
        let dir = std::env::temp_dir().join(format!("file-explorer-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub/deep")).unwrap();
        std::fs::write(dir.join("sub/f"), "").unwrap();
        std::fs::write(dir.join("a"), "").unwrap();
        let (requests, replies) = spawn(egui::Context::default(), Roots { home: dir.clone(), config: dir.join("config"), state: dir.join("state") });
        let ask = |req| {
            requests.send(req);
            replies.recv_timeout(Duration::from_secs(10)).unwrap()
        };

        let Reply::Listed(place, Ok(entries), Some(ordered)) = ask(Req::List(1, Place::Folder(dir.clone()), BY_NAME)) else { panic!("no listing") };
        assert_eq!((place, entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>()), (Place::Folder(dir.clone()), vec![OsString::from("sub"), "a".into()]));
        assert_eq!(ordered.by, Some(BY_NAME));
        let Reply::Gone(place, _, nearest) = ask(Req::List(1, Place::Folder(dir.join("missing/deeper")), BY_NAME)) else { panic!("a listing of nothing") };
        assert_eq!((place, nearest), (Place::Folder(dir.join("missing/deeper")), dir.clone()));
        // A file is no folder, but it is there.
        let Reply::Listed(Place::Folder(_), Err(_), None) = ask(Req::List(1, Place::Folder(dir.join("a")), BY_NAME)) else { panic!("a file was listed") };

        // What cannot be counted is left out.
        let Reply::Counted(counted, items) = ask(Req::Count(1, vec![dir.join("a"), dir.join("sub")])) else { panic!("no count") };
        assert_eq!((counted, items), (dir.join("sub"), 2));

        // An icon that no theme has is answered too, so that it is asked for once.
        let key = ("no-such-icon".to_string(), 16, true);
        let Reply::Icon(asked, None) = ask(Req::Icon(key.clone(), vec!["no-such-icon".into()])) else { panic!("an icon") };
        assert_eq!(asked, key);
        std::fs::write(dir.join("i.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><rect width=\"8\" height=\"8\"/></svg>").unwrap();
        let names = vec!["no-such-icon".into(), dir.join("i.svg").display().to_string()];
        let Reply::Icon(_, Some(image)) = ask(Req::Icon(key, names)) else { panic!("no icon") };
        assert_eq!(image.resolution(), [16, 16]);

        let text = format!("{}/s", dir.display());
        let Reply::Completed(asked, full, candidates) = ask(Req::Complete(text.clone())) else { panic!("no completion") };
        assert_eq!((asked, full, candidates), (text, format!("{}/sub/", dir.display()), vec!["sub/".to_string()]));

        let Reply::Found(_, found) = ask(Req::Find { text: "sub/f".into(), from: dir.clone() }) else { panic!("nothing found") };
        assert_eq!(found, Ok((dir.join("sub"), Some("f".into()))));
        let located = |path: PathBuf| match ask(Req::Locate(path.clone())) {
            Reply::Located(asked, found) if asked == path => found.ok(),
            _ => panic!("nothing located"),
        };
        assert_eq!(located(dir.join("sub")), Some((dir.join("sub"), None)));
        assert_eq!(located(dir.join("a")), Some((dir.clone(), Some("a".into()))));
        assert_eq!(located(dir.join("missing")), None);

        std::fs::create_dir(dir.join("Other")).unwrap();
        std::fs::create_dir(dir.join(".hidden")).unwrap();
        let Reply::Folders(of, Ok(folders)) = ask(Req::Folders(dir.clone())) else { panic!("no folders") };
        assert_eq!((of, folders.iter().map(|e| (e.name.to_str().unwrap(), e.hidden)).collect::<Vec<_>>()), (dir.clone(), vec![(".hidden", true), ("Other", false), ("sub", false)]));

        // The preview: a text's start, a picture's size, a folder's count and its volume.
        let about = |name: &str| match ask(Req::Preview(dir.join(name))) {
            Reply::Previewed(path, facts) if path == dir.join(name) => facts,
            _ => panic!("no facts"),
        };
        let text = |text: &str| Facts { text: Some(text.into()), ..Facts::default() };
        std::fs::write(dir.join("t.rs"), format!("a\r\n\tb{}ü", "x".repeat(4090))).unwrap(); // the ü is cut in half
        assert_eq!(about("t.rs"), text(&format!("a\n\tb{}", "x".repeat(4090))));
        std::fs::write(dir.join("script"), "#!/bin/sh").unwrap();
        assert_eq!(about("script"), text("#!/bin/sh"));
        std::fs::write(dir.join("latin.txt"), b"gr\xfc\xdfe\x01").unwrap();
        assert_eq!(about("latin.txt"), text("gr\u{fffd}\u{fffd}e"));
        std::fs::write(dir.join("video.ts"), b"G\0\x11").unwrap();
        std::fs::write(dir.join("p.pdf"), "%PDF-1.7").unwrap();
        for none in ["video.ts", "p.pdf", "a", "missing", "i.svg"] {
            assert_eq!(about(none), Facts::default(), "{none}");
        }
        crate::thumbs::write(&dir.join("p.png"), &egui::ColorImage::filled([30, 20], egui::Color32::RED), &crate::thumbs::Meta { uri: String::new(), mtime: 0, size: None }).unwrap();
        assert_eq!(about("p.png").pixels, Some([30, 20]));
        let folder = about("sub");
        assert_eq!((folder.items, folder.free.is_some(), folder.text), (Some(2), true, None));

        // Bookmarks: every edit answers with the sidebar as it is then.
        let edit = |edit| match ask(Req::Bookmarks(edit)) {
            Reply::Sidebar(bar) => bar.bookmarks.into_iter().map(|p| p.name).collect::<Vec<_>>().join(" "),
            _ => panic!("no sidebar"),
        };
        edit(Edit::Add("/x".into()));
        edit(Edit::Add("/y".into()));
        assert_eq!(edit(Edit::Add("/z".into())), "x y z");
        assert_eq!(edit(Edit::Rename("/y".into(), "Why".into())), "x Why z");
        assert_eq!(edit(Edit::Move("/z".into(), 0)), "z x Why");
        assert_eq!(edit(Edit::Move("/gone".into(), 0)), "z x Why");
        assert_eq!(edit(Edit::Remove("/x".into())), "z Why");
        assert_eq!(std::fs::read_to_string(dir.join("config/gtk-3.0/bookmarks")).unwrap(), "file:///z\nfile:///y Why\n");
        // Of what was dropped on them, the folders.
        let Reply::AreFolders(folders) = ask(Req::AreFolders(vec![dir.join("a"), dir.join("sub"), dir.join("missing"), "/".into()])) else { panic!("no folders") };
        assert_eq!(folders, [dir.join("sub"), PathBuf::from("/")]);
        assert_eq!(edit(Edit::AddFolders(vec![dir.join("sub"), "/z".into()])), "z Why sub");
        edit(Edit::Remove(dir.join("sub")));

        // What a drop into a folder meets: its own file system or another, and whether it can be written to.
        let met = |from: Option<&Path>, to: &Path| match ask(Req::Landing(from.map(Into::into), to.into())) {
            Reply::Landing(asked_from, asked_to, met) if asked_from.as_deref() == from && asked_to == to => (met.same_fs, met.writable),
            _ => panic!("no landing"),
        };
        assert_eq!(met(Some(&dir), &dir.join("sub")), (true, true));
        assert_eq!(met(None, &dir.join("sub")), (false, true), "from several folders, or from none that is known");
        assert_eq!(met(Some(&dir), Path::new("/proc")), (false, false));
        assert_eq!(met(Some(&dir.join("missing")), &dir.join("missing")), (false, false));

        // Templates: the files of the folder that `user-dirs.dirs` names, and none while it names none.
        let templates = || match ask(Req::Templates) {
            Reply::Templates(files) => files.iter().map(|file| file.strip_prefix(&dir).unwrap().display().to_string()).collect::<Vec<_>>(),
            _ => panic!("no templates"),
        };
        assert!(templates().is_empty());
        std::fs::create_dir_all(dir.join("Templates/a folder")).unwrap();
        for name in ["Text 10.txt", "Text 9.txt", ".hidden", "\u{ff}.odt"] {
            std::fs::write(dir.join("Templates").join(name), "").unwrap();
        }
        std::os::unix::fs::symlink("Text 9.txt", dir.join("Templates/link")).unwrap();
        std::os::unix::fs::symlink("nowhere", dir.join("Templates/broken")).unwrap();
        std::fs::write(dir.join("config/user-dirs.dirs"), "XDG_TEMPLATES_DIR=\"$HOME/Templates\"\n").unwrap();
        assert_eq!(templates(), ["Templates/link", "Templates/Text 9.txt", "Templates/Text 10.txt", "Templates/\u{ff}.odt"]);
        // Home itself is how the file says that there is no such folder.
        std::fs::write(dir.join("config/user-dirs.dirs"), "XDG_TEMPLATES_DIR=\"$HOME/\"\n").unwrap();
        assert!(templates().is_empty());

        // The two sides of a conflict: a link is itself, and what is not there is None.
        let Reply::Sides(from, to, [Some(link), None]) = ask(Req::Sides(dir.join("Templates/link"), dir.join("missing"))) else { panic!("no sides") };
        assert_eq!((from, to, link.folder, link.size), (dir.join("Templates/link"), dir.join("missing"), false, 10));
        let Reply::Sides(_, _, [Some(folder), Some(file)]) = ask(Req::Sides(dir.join("sub"), dir.join("script"))) else { panic!("no sides") };
        assert_eq!((folder.folder, file.folder, file.size, file.modified.is_some()), (true, false, 9, true));

        // New names: what is in the way, a broken link too, and what is gone; what is itself renamed away is neither.
        let names = |pairs: &[(&str, &str)]| match ask(Req::Names(7, pairs.iter().map(|(from, to)| (dir.join(from), dir.join(to))).collect())) {
            Reply::Names(7, found) => found,
            _ => panic!("no names"),
        };
        assert_eq!(names(&[("a", "script"), ("script", "new")]), Ok(vec![(dir.join("script"), dir.join("new")), (dir.join("a"), dir.join("script"))]));
        let unfit = names(&[("Templates/link", "Templates/broken"), ("missing", "new")]);
        assert_eq!(unfit, Err(Unfit { taken: vec![dir.join("Templates/broken")], gone: [dir.join("missing")].into(), error: None }));
        // Only capitals changed where both names are one file's (as on FAT; here by a hard link): not something else.
        std::fs::hard_link(dir.join("script"), dir.join("SCRIPT")).unwrap();
        assert!(names(&[("script", "SCRIPT")]).is_ok());
        // What cannot be looked at is neither gone nor in the way.
        let long = "x".repeat(300);
        let unfit = names(&[("script", &long)]).unwrap_err();
        assert!(unfit.taken.is_empty() && unfit.gone.is_empty() && unfit.error.unwrap().contains("can't be looked at: "));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
