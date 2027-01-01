//! What is done to files: copy, move, link, trash, restore, delete, new items, archives and permissions. An operation runs as a job
//! on a thread of its own, says how far it is, asks about what is in the way and what fails, can be paused
//! and cancelled, and answers with the operation that undoes it. No egui: the window draws what a `Job` says.

mod child;
pub(crate) mod copy;
mod run;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{names, rename, trash};

pub use run::run;

/// One thing the user asked for. The pairs are (from, to), where `to` is the whole path it gets.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Copy(Vec<(PathBuf, PathBuf)>),
    Move(Vec<(PathBuf, PathBuf)>),
    /// What undoes a move that merged folders: with the mode of each that went once it was empty, which it gets again
    /// when it is made anew for what goes back into it.
    MoveBack { pairs: Vec<(PathBuf, PathBuf)>, modes: Vec<(PathBuf, u32)> },
    /// (what the link leads to, the link's own path).
    Link(Vec<(PathBuf, PathBuf)>),
    Trash(Vec<PathBuf>),
    Restore(Vec<trash::Item>),
    /// A copy of each of these, at its `original`: the item stays in the Trash, and is known as a restore knows it.
    CopyOut(Vec<trash::Item>),
    /// For good.
    Delete(Vec<PathBuf>),
    /// These, which are all that was in the Trash when it was asked (`trash::everything`): what came since stays.
    EmptyTrash(Vec<trash::Item>),
    NewFolder(PathBuf),
    NewFile { path: PathBuf, template: Option<PathBuf> },
    /// Things of one folder into a new archive, whose name says the format.
    Compress { sources: Vec<PathBuf>, archive: PathBuf },
    /// `own_folder`: what is in it goes into a new folder named after it, unless that is one thing. Else it goes
    /// straight into `into`, and what is in the way is asked about.
    Extract { archive: PathBuf, into: PathBuf, own_folder: bool },
    /// (path, which permission bits to change, what they are to be), within `0o7777`: every other bit stays as the file
    /// has it when its turn comes.
    Chmod(Vec<(PathBuf, u32, u32)>),
    /// Several at once, each in its folder and in this order (`rename::order`). It asks nothing and ends at the first
    /// that fails: the next may need the name that one was to leave, and would find the file still there. Ended early,
    /// it takes back the ring it was in, so that nothing is left under a temporary name.
    Rename(Vec<(PathBuf, PathBuf)>),
    /// Some of what is in the Trash, for good.
    DeleteTrashed(Vec<trash::Item>),
}

/// Each source under its own name in `folder`.
pub fn into(sources: &[PathBuf], folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    sources.iter().filter_map(|source| Some((source.clone(), folder.join(source.file_name()?)))).collect()
}

/// "“a.txt”", or "3 items": what a title, a question or the status row is about. The name on one line, whatever is in it.
pub fn counted<'a>(mut paths: impl ExactSizeIterator<Item = &'a PathBuf>) -> String {
    match (paths.len(), paths.next()) {
        (1, Some(path)) => format!("“{}”", names::shown(path)),
        (n, _) => names::items(n as u64),
    }
}

impl Op {
    /// What it does, as it is done and once it is, and to what: ("Copying", "Copied", "3 items").
    fn words(&self) -> (&'static str, &'static str, String) {
        match self {
            Op::Copy(pairs) => ("Copying", "Copied", counted(pairs.iter().map(|(from, _)| from))),
            Op::Move(pairs) | Op::MoveBack { pairs, .. } => match &pairs[..] {
                [(from, to)] if from.parent() == to.parent() => ("Renaming", "Renamed", counted([from].into_iter())),
                _ => ("Moving", "Moved", counted(pairs.iter().map(|(from, _)| from))),
            },
            Op::Link(pairs) => ("Linking", "Linked", counted(pairs.iter().map(|(from, _)| from))),
            Op::Trash(paths) => ("Moving", "Moved", format!("{} to Trash", counted(paths.iter()))),
            Op::Restore(items) => ("Restoring", "Restored", counted(items.iter().map(|item| &item.original))),
            Op::CopyOut(items) => ("Copying", "Copied", counted(items.iter().map(|item| &item.original))),
            Op::Delete(paths) => ("Deleting", "Deleted", counted(paths.iter())),
            Op::EmptyTrash(_) => ("Emptying", "Emptied", "Trash".into()),
            Op::DeleteTrashed(items) => ("Deleting", "Deleted", counted(items.iter().map(|item| &item.original))),
            Op::NewFolder(path) | Op::NewFile { path, .. } => ("Making", "Made", counted([path].into_iter())),
            Op::Compress { sources, .. } => ("Compressing", "Compressed", counted(sources.iter())),
            Op::Extract { archive, .. } => ("Extracting", "Extracted", counted([archive].into_iter())),
            Op::Rename(pairs) => ("Renaming", "Renamed", counted(rename::items(pairs).into_iter())),
            Op::Chmod(changes) => ("Changing the permissions of", "Changed the permissions of", counted(changes.iter().map(|(path, ..)| path))),
        }
    }

    /// What a job of it is called: "Copying 3 items", "Moving “a.txt”".
    pub fn title(&self) -> String {
        let (doing, _, what) = self.words();
        format!("{doing} {what}")
    }

    /// What it takes from its place, each with the place it is to get, if it is to get one: for a list of them that
    /// nothing tells of the change. (Of a rename of several only what undoes it says where each went.)
    pub fn takes(&self) -> Vec<(PathBuf, Option<PathBuf>)> {
        match self {
            Op::Move(pairs) | Op::MoveBack { pairs, .. } => pairs.iter().map(|(from, to)| (from.clone(), Some(to.clone()))).collect(),
            Op::Trash(paths) | Op::Delete(paths) => paths.iter().map(|path| (path.clone(), None)).collect(),
            _ => Vec::new(),
        }
    }

    /// What it takes elsewhere piece by piece, and so needs to stay where it is until the job has ended. Not of a
    /// rename in one folder, which is over at once.
    pub fn needs(&self) -> Vec<&Path> {
        match self {
            Op::Copy(pairs) => pairs.iter().map(|(from, _)| from.as_path()).collect(),
            Op::Move(pairs) | Op::MoveBack { pairs, .. } => pairs.iter().filter(|(from, to)| from.parent() != to.parent()).map(|(from, _)| from.as_path()).collect(),
            Op::Restore(items) | Op::CopyOut(items) => items.iter().map(|item| item.file.as_path()).collect(),
            Op::Compress { sources, .. } => sources.iter().map(PathBuf::as_path).collect(),
            _ => Vec::new(),
        }
    }

    /// What it deletes for good, or can: of a move to the Trash, where there is none and the user says so.
    pub fn deletes(&self) -> Vec<&Path> {
        match self {
            Op::Trash(paths) | Op::Delete(paths) => paths.iter().map(PathBuf::as_path).collect(),
            Op::EmptyTrash(items) | Op::DeleteTrashed(items) => items.iter().map(|item| item.file.as_path()).collect(),
            _ => Vec::new(),
        }
    }

    /// Whether this would delete what `other` still takes elsewhere: the same thing, one in the other, or anything in a
    /// trash (`holds`) while something is taken out of one. What was not taken yet would then be in neither place.
    fn deletes_under(&self, other: &Op, holds: &dyn Fn(&Path) -> bool) -> bool {
        let (gone, needed) = (self.deletes(), other.needs());
        if gone.is_empty() || needed.is_empty() {
            return false;
        }
        let meet = |some: &[&Path], others: &[&Path]| {
            let some: HashSet<&Path> = some.iter().copied().collect();
            others.iter().any(|path| path.ancestors().any(|above| some.contains(above)))
        };
        gone.iter().any(|path| holds(path)) && needed.iter().any(|path| holds(path)) || meet(&gone, &needed) || meet(&needed, &gone)
    }

    /// Why this can't begin while `other`, a job of this title, runs, if it can't: one would delete what the other still
    /// needs, or both delete in a trash, which is one job's alone for that (`trash::busy`).
    pub fn waits_for(&self, other: &Op, title: &str, holds: &dyn Fn(&Path) -> bool) -> Option<String> {
        let empties = |op: &Op| op.deletes().iter().any(|path| holds(path));
        if empties(self) && empties(other) {
            return Some("Wait until what is being deleted has gone".into());
        }
        (self.deletes_under(other, holds) || other.deletes_under(self, holds)).then(|| format!("Wait until “{title}” has finished"))
    }

    /// What is said of it once it is done: "Copied 3 items".
    pub fn past(&self) -> String {
        let (_, did, what) = self.words();
        match self {
            Op::Move(pairs) | Op::MoveBack { pairs, .. } if let [(from, to)] = &pairs[..] && from.parent() == to.parent() => format!("{did} {what} to “{}”", names::shown(to)),
            _ => format!("{did} {what}"),
        }
    }

    /// The one thing that it puts somewhere, by the name it had.
    pub fn one(&self) -> Option<&OsStr> {
        match self {
            Op::Copy(pairs) | Op::Move(pairs) | Op::MoveBack { pairs, .. } | Op::Link(pairs) if let [(from, _)] = &pairs[..] => from.file_name(),
            // (In the Trash its name can be another.)
            Op::Restore(items) | Op::CopyOut(items) if let [item] = &items[..] => item.original.file_name(),
            _ => None,
        }
    }

    /// What is said of it when it ended and none of it was done: "Nothing was copied".
    pub fn undone(&self) -> String {
        match self {
            Op::Trash(_) => "Nothing was moved to Trash".into(),
            Op::EmptyTrash(_) => "The Trash was not emptied".into(),
            Op::Chmod(_) => "No permissions were changed".into(),
            _ => format!("Nothing was {}", self.words().1.to_lowercase()),
        }
    }
}

/// How far a job is. `files` counts everything dealt with, folders too; a total is None until it is counted.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub files: u64,
    pub files_total: Option<u64>,
    pub bytes: u64,
    pub bytes_total: Option<u64>,
    pub current: PathBuf,
    /// It is a job of one thing, and no folder: after a question about it there is no rest to answer for.
    pub alone: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    /// Something is at `to`. `merge`: both are folders, and Replace means "put what is in it into the other".
    /// `mixed`: one is a folder and the other is not, so Replace cannot be: answered with it, the thing is left out.
    /// An answer "for all the rest" is for the rest of its own kind: one for merging never replaces a file, and
    /// one for files never merges folders.
    Conflict { from: PathBuf, to: PathBuf, merge: bool, mixed: bool },
    /// Retry, Skip or Cancel.
    /// `helps`: trying again can end otherwise.
    Failed { path: PathBuf, error: String, helps: bool },
    /// Its file system has no Trash: Delete (for good), Skip or Cancel.
    NoTrash { path: PathBuf },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Replace,
    Skip,
    KeepBoth,
    Retry,
    Cancel,
    /// For good; only `Question::NoTrash` takes it.
    Delete,
}

/// How a job ended.
#[derive(Debug, Default)]
pub struct Done {
    /// What the user named that is now at its new place, replaced and merged ones too: to select.
    pub made: Vec<PathBuf>,
    /// What undoes it. What was replaced or skipped is not in it.
    pub inverse: Option<Op>,
    /// What was left out, and why.
    pub skipped: Vec<(PathBuf, String)>,
    /// How many files were overwritten.
    pub replaced: usize,
    /// How many got another name unasked, theirs being taken by something this same job had put there.
    pub kept: usize,
    /// Of an operation that does one thing to each of a list (Trash, Delete, Empty Trash, permissions): to how many it
    /// was done. What it left out or failed at is not among them.
    pub did: usize,
    /// How many of those a move to the Trash deleted for good, their file system having no Trash and the user having said so.
    pub deleted: usize,
    pub cancelled: bool,
    /// Why nothing was done, or, with `stopped`, why it went no further.
    pub refused: Option<String>,
    /// Of a rename of several that ended early.
    pub stopped: Option<Stopped>,
}

/// How far a rename of several got.
#[derive(Debug, PartialEq)]
pub struct Stopped {
    /// So many items have their new names, of so many.
    pub done: usize,
    pub of: usize,
    /// What is still to be done.
    pub rest: Op,
    /// An item that could not be taken back from its temporary name: what it was called, and where it is now.
    pub stranded: Option<(PathBuf, PathBuf)>,
}

/// What a job needs to know of the system.
pub struct Env {
    pub trash: trash::Roots,
}

/// The one a job reports to and asks.
pub trait Control {
    fn progress(&self, p: &Progress);
    /// Waits for the answer. The bool is "for all the rest" of that kind of question.
    fn ask(&self, q: Question) -> (Answer, bool);
    /// Waits while the job is paused. False when it is cancelled.
    fn wait_if_paused(&self) -> bool;
}

#[derive(Default)]
struct State {
    progress: Progress,
    question: Option<Question>,
    answer: Option<(Answer, bool)>,
    paused: bool,
    cancelled: bool,
    done: Option<Done>,
    /// When the window was last woken for progress.
    woke: Option<Instant>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the state, and lets the job's thread and the window know.
    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.changed.notify_all();
        (self.wake)();
    }
}

impl Control for Shared {
    fn progress(&self, p: &Progress) {
        let mut state = self.state();
        state.progress = p.clone();
        // A job of many small files reports each: the window need not draw for every one, only four times a second.
        if state.woke.is_none_or(|at| at.elapsed() >= Duration::from_millis(250)) {
            state.woke = Some(Instant::now());
            drop(state);
            (self.wake)();
        }
    }

    fn ask(&self, q: Question) -> (Answer, bool) {
        self.set(|state| (state.question, state.answer) = (Some(q), None));
        let mut state = self.state();
        while state.answer.is_none() && !state.cancelled {
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        state.question = None;
        state.answer.take().filter(|_| !state.cancelled).unwrap_or((Answer::Cancel, false))
    }

    fn wait_if_paused(&self) -> bool {
        let mut state = self.state();
        while state.paused && !state.cancelled {
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        !state.cancelled
    }
}

/// A running operation, as the window holds it. Dropped, it is cancelled.
pub struct Job {
    pub id: u64,
    pub title: String,
    shared: Arc<Shared>,
}

/// The stack of a job's thread. A copy calls itself for each folder in a folder, as deleting does (`trash::walk`), and
/// with the usual 2 MiB some 1 600 folders in each other ended the whole program, with every other job in it.
/// It is only set aside: memory is taken as far as it is used. A copy's paths end at 4096 bytes, long before this
/// does, and deleting has a limit of its own (`trash::DEEPEST`).
const STACK: usize = 64 << 20;

/// Runs `op` on a thread of its own. `wake` is called after every change the window can show.
pub fn start(op: Op, env: Env, wake: impl Fn() + Send + Sync + 'static) -> Job {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let shared = Arc::new(Shared { state: Mutex::default(), changed: Condvar::new(), wake: Box::new(wake) });
    let job = Job { id: NEXT.fetch_add(1, Ordering::Relaxed), title: op.title(), shared: shared.clone() };
    let ended = shared.clone();
    let work = move || {
        let work = std::panic::AssertUnwindSafe(|| run(op, &env, &*shared));
        // A job that never ends would stay in the window for ever. Not `refused`: some of it may be done.
        let done = std::panic::catch_unwind(work).unwrap_or_else(|_| {
            let why = "the operation stopped here on an error of the program's own; what it had done is not undone";
            Done { skipped: vec![(shared.state().progress.current.clone(), why.into())], ..Done::default() }
        });
        shared.set(|state| state.done = Some(done));
    };
    if let Err(e) = std::thread::Builder::new().name("job".into()).stack_size(STACK).spawn(work) {
        ended.set(|state| state.done = Some(Done { refused: Some(format!("It could not be started: {e}")), ..Done::default() }));
    }
    job
}

impl Job {
    pub fn progress(&self) -> Progress {
        self.shared.state().progress.clone()
    }

    /// What it is waiting to be answered.
    pub fn question(&self) -> Option<Question> {
        self.shared.state().question.clone()
    }

    /// With its answer the question is no longer one: the window does not ask it twice.
    pub fn answer(&self, a: Answer, for_all: bool) {
        self.shared.set(|state| (state.question, state.answer) = (None, Some((a, for_all))));
    }

    pub fn paused(&self) -> bool {
        self.shared.state().paused
    }

    pub fn set_paused(&self, p: bool) {
        self.shared.set(|state| state.paused = p);
    }

    /// It stops at the next piece, and answers with what it had done.
    pub fn cancel(&self) {
        self.shared.set(|state| state.cancelled = true);
    }

    /// How it ended, once.
    pub fn take_done(&mut self) -> Option<Done> {
        self.shared.state().done.take()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}
