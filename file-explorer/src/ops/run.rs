//! Each operation, from its first question to what undoes it.

use std::collections::{HashMap, HashSet};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

use super::{Answer, Control, Done, Env, Op, Progress, Question, Stopped, child, copy};
use crate::{archive, names, names::shown, rename, trash};

/// The whole of an operation, on the caller's thread.
pub fn run(op: Op, env: &Env, control: &dyn Control) -> Done {
    let mut run = Run { env, control, how: How::Copy, progress: Progress::default(), done: Done::default(), fresh: Vec::new(), own: HashSet::new(), own_at: HashSet::new(), made: HashSet::new(), parents: HashSet::new(), emptied: Vec::new(), anew: Vec::new(), unpacked: false, inside: 0, whole: true, stops: false, for_all: [None; 4], totals: None, held: None, taken: None };
    // The window lets no such job begin beside one of its own (`App::must_wait`); this is for those of another window.
    let (needs, deletes) = (op.needs(), op.deletes());
    let busy = trash::busy(&env.trash.home, if deletes.is_empty() { &needs } else { &deletes }, !deletes.is_empty());
    let Ok(_busy) = busy else {
        run.done.refused = Some("The Trash is in use by another window of Files: try again when it has finished".into());
        return run.done;
    };
    let cleaned = |paths: Vec<PathBuf>| paths.iter().map(|path| clean(path)).collect::<Vec<_>>();
    let (op, modes) = if let Op::MoveBack { pairs, modes } = op { (Op::Move(pairs), modes) } else { (op, Vec::new()) };
    match op {
        Op::Copy(pairs) => {
            run.transfer(How::Copy, pairs, |_| None);
            run.undone_by_trash();
        }
        Op::Link(pairs) => {
            run.transfer(How::Link, pairs, |_| None);
            run.undone_by_trash();
        }
        Op::Move(mut pairs) => {
            // (What stays where it is takes nothing in it along.)
            let going = |(from, to): &(PathBuf, PathBuf)| Some(clean(from)).filter(|from| copy::real(from) != copy::real(&clean(to)));
            let going: HashSet<PathBuf> = pairs.iter().filter_map(going).collect();
            pairs.retain(|(from, _)| !lies_in(&clean(from), &going));
            run.transfer(How::Move, pairs, |_| None);
            // The last first: names shifted along (b to c, then a to b) go back without one in the other's way.
            let back: Vec<_> = std::mem::take(&mut run.fresh).into_iter().rev().map(|(from, to)| (to, from)).collect();
            let merged = std::mem::take(&mut run.emptied);
            run.done.inverse = (!back.is_empty()).then_some(if merged.is_empty() { Op::Move(back) } else { Op::MoveBack { pairs: back, modes: merged } });
            // Only now that all is in them, and the deepest first: a mode can keep the job itself out.
            let modes: HashMap<PathBuf, u32> = modes.into_iter().collect();
            for folder in run.anew.iter().rev() {
                modes.get(folder).map(|mode| chmod(folder, *mode));
            }
        }
        Op::MoveBack { .. } => {} // a move by now
        Op::Rename(pairs) => run.rename(pairs),
        Op::Restore(mut items) => {
            // The shallowest first: a folder goes back before what was thrown away out of it, which then goes into it,
            // and is not put into a folder made for it that the folder itself then finds in its way.
            items.sort_by_key(|item| item.original.components().count());
            let pairs = items.iter().map(|item| (item.file.clone(), item.original.clone())).collect();
            // A restore is a move out of the Trash: what is left of an item there keeps its record.
            run.transfer(How::Move, pairs, |i| items.get(i));
            run.undone_by_trash();
        }
        Op::CopyOut(items) => {
            let pairs = items.iter().map(|item| (item.file.clone(), item.original.clone())).collect();
            run.transfer(How::Copy, pairs, |i| items.get(i));
            run.undone_by_trash();
        }
        Op::Trash(paths) => run.trash(&outermost(cleaned(paths))),
        Op::Delete(paths) => run.each(&outermost(cleaned(paths)), |path| path, |run, path| trash::delete(path, &mut |at| run.step(at))),
        // What came since it was asked stays, as Empty Trash says; of one thing that was to go, it is said.
        Op::EmptyTrash(items) => run.remove(&items, false),
        Op::DeleteTrashed(items) => run.remove(&items, true),
        Op::NewFolder(path) => run.made(&clean(&path), fs::create_dir(clean(&path))),
        Op::NewFile { path, template } => run.made(&clean(&path), new_file(&clean(&path), template.as_deref())),
        Op::Compress { sources, archive } => run.compress(&cleaned(sources), &clean(&archive)),
        Op::Extract { archive, into, own_folder } => run.extract(&clean(&archive), &clean(&into), own_folder),
        Op::Chmod(changes) => run.chmod(changes),
    }
    run.done
}

/// The path without a slash or a dot at its end: with either the system follows a link, and takes what the
/// link leads to for the thing that was named.
fn clean(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Whether it lies in one of these, and so goes where that one goes: among what a search found, a folder and something
/// in it can both be chosen, and the second would be looked for where it no longer is.
fn lies_in(path: &Path, outer: &HashSet<PathBuf>) -> bool {
    path.ancestors().skip(1).any(|above| outer.contains(above))
}

/// These without what lies in another of them.
fn outermost(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let all: HashSet<PathBuf> = paths.iter().cloned().collect();
    paths.into_iter().filter(|path| !lies_in(path, &all)).collect()
}

/// Which thing it is, by whatever path and in whatever capitals its file system takes for the same name.
fn id(meta: &fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

/// Whether the two are one thing, by whatever paths.
fn same(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    id(a) == id(b)
}

/// Whether it is the same file with the same bytes, as far as can be told without reading it: saved again, it is not.
fn unchanged(then: &fs::Metadata, now: &fs::Metadata) -> bool {
    (id(now), now.len(), now.mtime(), now.mtime_nsec()) == (id(then), then.len(), then.mtime(), then.mtime_nsec())
}

/// Whether what the system reads at `path`, every link followed, is `there` or lies in it.
fn reads_into(path: &Path, there: &fs::Metadata) -> bool {
    fs::canonicalize(path).is_ok_and(|real| real.ancestors().any(|at| fs::metadata(at).is_ok_and(|at| same(&at, there))))
}

/// Whether the way the system takes through `text`, read in `folder`, comes by the thing that is `at` (`id`). Gone
/// name by name as the system goes, every link on the way read and gone through in its turn: where two paths end
/// does not say what they pass. Nothing is opened, and it ends: after forty links, as the system's own way does.
fn passes_through(text: &Path, folder: &Path, at: (u64, u64)) -> bool {
    // (Whole, so that `..` is the folder above and no text's.)
    let Ok(mut here) = fs::canonicalize(folder) else { return false };
    // The names yet to come, the next one last.
    let mut names: Vec<OsString> = Vec::new();
    let read = |names: &mut Vec<OsString>, text: &Path| names.extend(text.components().rev().map(|part| part.as_os_str().to_owned()));
    read(&mut names, text);
    let mut links = 0;
    while let Some(name) = names.pop() {
        match name.as_bytes() {
            b"/" => here = "/".into(),
            b"." => {}
            b".." => drop(here.pop()),
            _ => {
                let next = here.join(&name);
                // Nothing of that name: the way ends here.
                let Ok(meta) = next.symlink_metadata() else { return false };
                if id(&meta) == at {
                    return true;
                }
                if meta.is_symlink() {
                    links += 1;
                    let Some(text) = fs::read_link(&next).ok().filter(|_| links <= 40) else { return false };
                    read(&mut names, &text);
                } else if meta.is_dir() {
                    here = next;
                } else {
                    return false; // a file, which nothing is in
                }
            }
        }
    }
    false
}

/// Whether `to` is only another spelling of the name of the thing at `from`, in its own folder: the thing is found
/// under it, and the folder has no such name of its own (which would be a second name of one file, where capitals
/// make another name).
fn respelled(from: &Path, meta: &fs::Metadata, to: &Path) -> bool {
    let (Some(folder), Some(name)) = (to.parent(), to.file_name()) else { return false };
    from != to
        && from.parent() == Some(folder)
        && to.symlink_metadata().is_ok_and(|there| same(&there, meta))
        && fs::read_dir(folder).is_ok_and(|mut names| !names.any(|entry| entry.is_ok_and(|entry| entry.file_name() == name)))
}

/// Gives a thing its own name in another spelling (`respelled`). By way of a name beside it: asked to rename a thing
/// to a name that is the thing's already, the system does nothing and calls that done.
fn respell(from: &Path, to: &Path) -> io::Result<()> {
    respell_by(from, to, &trash::rename_new)
}

/// The same with this to rename by. The name between the two has an ending of its own (`.renaming`): what is left
/// under it is no unfinished copy that can be thrown away, but the thing itself.
pub(super) fn respell_by(from: &Path, to: &Path, rename: &dyn Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
    let between = copy::beside(to, "renaming");
    rename(from, &between)?;
    let Err(failed) = rename(&between, to) else { return Ok(()) };
    // Back under the name it had, if it cannot have the new one. If not even that, it is said where it is now:
    // that is the only place it is, and nothing is to be tried again over it.
    match rename(&between, from) {
        Ok(()) => Err(failed),
        Err(_) => Err(io::Error::new(ErrorKind::Unsupported, format!("it could be given neither its new name nor its old one back: it is now “{}”, a hidden name in the same folder, at {}. Rename that", shown(&between), between.display()))),
    }
}

/// A path as a number, for a set of many, and in small letters: where capitals make no other name (FAT, exFAT), nor here.
fn folded(path: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    path.to_string_lossy().to_lowercase().hash(&mut hasher);
    hasher.finish()
}

/// An empty file, or the template's copy, new as of now. Never over what is there.
fn new_file(path: &Path, template: Option<&Path>) -> io::Result<()> {
    let Some(template) = template else {
        return fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop);
    };
    // A template can be a link to one.
    copy::file(&fs::canonicalize(template)?, path, false, false, &mut |_| true)?;
    let _ = fs::OpenOptions::new().write(true).open(path).and_then(|file| file.set_modified(SystemTime::now()));
    Ok(())
}

/// Sets the permission bits. Fails for a link, whose target it would otherwise be.
fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: a C string that outlives the call.
    match unsafe { libc::fchmodat(libc::AT_FDCWD, path.as_ptr(), mode & 0o7777, libc::AT_SYMLINK_NOFOLLOW) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Makes the folder the user's to change, as moving it elsewhere needs. Anything but a folder is left as it is.
fn open_up(folder: &Path) -> io::Result<()> {
    let meta = folder.symlink_metadata()?;
    if meta.is_dir() && meta.mode() & 0o700 != 0o700 { chmod(folder, meta.mode() | 0o700) } else { Ok(()) }
}

/// Deletes a folder of the job's own, also one with folders in it that nothing may be taken out of.
fn discard(folder: &Path) {
    let mut todo = vec![folder.to_owned()];
    while let Some(folder) = todo.pop() {
        let _ = open_up(&folder);
        todo.extend(fs::read_dir(&folder).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
    }
    let _ = fs::remove_dir_all(folder);
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Copy,
    Move,
    Link,
}

/// What the user decided about one thing whose name is taken.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// Nothing is to be there.
    Fresh,
    /// Over the file that is there.
    Over,
    /// Into the folder that is there.
    Merge,
}

struct Run<'a> {
    env: &'a Env,
    control: &'a dyn Control,
    how: How,
    progress: Progress,
    done: Done,
    /// (from, to) of what is at a place where nothing was, and is not in a folder that is itself in here:
    /// what undoing takes back.
    fresh: Vec<(PathBuf, PathBuf)>,
    /// What this job put where the user's things go (`id`), and where (`folded`). None of it is replaced or merged
    /// into by the rest of the job, whatever was answered "for all the rest": that was said of what was there before.
    /// By its place, since the file there can be another by now (saved over by its program), and since some file
    /// systems give a file another number when they read it again (FAT); by what it is, for another name of it.
    // shortcut: a name in other capitals than one the job placed counts as that one also where capitals make another name, so it gets a second name unasked; ask the folder whether it folds them if that is ever met.
    own: HashSet<(u64, u64)>,
    own_at: HashSet<u64>,
    /// The folders this job made. None is gone into as something to copy: by another path to it (a mount of a
    /// folder in what is copied) the copy would be copied into itself without end.
    made: HashSet<(u64, u64)>,
    /// The folders this job made for something to go into, its own being gone (`trash::with_parents`). A folder that
    /// then comes to one of them by its name goes into it, and nothing is asked: it is no folder of the user's.
    parents: HashSet<(u64, u64)>,
    /// The folders that a merge took away once they were empty, with the mode each had: for what undoes it.
    emptied: Vec<(PathBuf, u32)>,
    /// Those of `parents` by their paths, one in another after that one.
    anew: Vec<PathBuf>,
    /// What is moved is the job's own, unpacked a moment ago, and not the user's.
    unpacked: bool,
    /// How many folders that this job made the work is in.
    inside: u32,
    /// Whether everything so far got to its place.
    whole: bool,
    /// Whatever would be asked ends the job instead.
    stops: bool,
    /// The answers given "for all the rest", by `kind`.
    for_all: [Option<Answer>; 4],
    /// The count, when it is done.
    totals: Option<Receiver<(u64, u64)>>,
    /// While something is taken out of a trash, which is held open: the way to its folder, and the path that is said for it.
    held: Option<(PathBuf, PathBuf)>,
    /// That trash and the item: looked at again before each thing of it is moved, since a question or a pause comes between.
    taken: Option<(trash::Held, trash::Item)>,
}

fn kind(q: &Question) -> usize {
    match q {
        Question::Conflict { merge: false, .. } => 0,
        Question::Failed { .. } => 1,
        Question::NoTrash { .. } => 2,
        // Its own: "merge them all" says nothing about the files in them, nor "replace them all" about folders.
        Question::Conflict { merge: true, .. } => 3,
    }
}

impl Run<'_> {
    fn report(&mut self) {
        if let Some((files, bytes)) = self.totals.as_ref().and_then(|totals| totals.try_recv().ok()) {
            (self.progress.files_total, self.progress.bytes_total) = (Some(files), Some(bytes));
        }
        match &self.held {
            None => self.control.progress(&self.progress),
            Some(_) => self.control.progress(&Progress { current: self.said(&self.progress.current), ..self.progress.clone() }),
        }
    }

    /// The path that is said for one: of what is in a trash held open, that in the trash.
    fn said(&self, path: &Path) -> PathBuf {
        let inside = self.held.as_ref().and_then(|(way, files)| Some(files.join(path.strip_prefix(way).ok()?)));
        inside.unwrap_or_else(|| path.into())
    }

    /// Waits while paused. False once the job is cancelled.
    fn go_on(&mut self) -> bool {
        self.done.cancelled |= !self.control.wait_if_paused();
        !self.done.cancelled
    }

    /// Asks, unless the answer for all of its kind was given before.
    fn ask(&mut self, q: Question) -> Answer {
        let kind = kind(&q);
        if let Some(answer) = self.for_all[kind] {
            return answer;
        }
        let q = match q {
            Question::Conflict { from, to, merge, mixed } => Question::Conflict { from: self.said(&from), to, merge, mixed },
            Question::Failed { path, error, helps } => Question::Failed { path: self.said(&path), error: self.worded(error), helps },
            q => q,
        };
        let (answer, all) = self.control.ask(q);
        match answer {
            Answer::Cancel => self.done.cancelled = true,
            // Trying again for ever is no answer.
            Answer::Retry => {}
            _ if all => self.for_all[kind] = Some(answer),
            _ => {}
        }
        answer
    }

    /// The same of a path in an error's words.
    fn worded(&self, text: String) -> String {
        match &self.held {
            Some((way, files)) => text.replace(&*way.to_string_lossy(), &files.to_string_lossy()),
            None => text,
        }
    }

    fn skip(&mut self, path: &Path, why: String) {
        self.done.skipped.push((self.said(path), self.worded(why)));
    }

    /// Asks about what failed (`ErrorKind::InvalidInput`: trying again can only fail again). True to try again; skipped, it is on the list.
    fn failed(&mut self, path: &Path, error: &io::Error) -> bool {
        self.failed_at(path, path, error.to_string(), error.kind() != ErrorKind::InvalidInput)
    }

    /// The same of something that could not be put at `to` because the folder there can't be written to: the question
    /// is about that place and names the folder, and what is left out is the thing.
    fn failed_there(&mut self, from: &Path, to: &Path, error: &io::Error) -> bool {
        let folder = to.parent().unwrap_or(to);
        self.failed_at(to, from, format!("“{}” can't be written to: {}", shown(folder), names::reason(&error.to_string())), true)
    }

    fn failed_at(&mut self, path: &Path, left_out: &Path, error: String, helps: bool) -> bool {
        match self.ask(Question::Failed { path: path.into(), error: error.clone(), helps }) {
            Answer::Retry => true,
            Answer::Cancel => false,
            _ => {
                self.skip(left_out, error);
                false
            }
        }
    }

    /// Copies, moves or links each pair, having refused what cannot be. `trashed` has
    /// the item that a pair takes out of a trash: that is looked at, and held open, when it is the pair's turn.
    fn transfer<'a>(&mut self, how: How, mut pairs: Vec<(PathBuf, PathBuf)>, trashed: impl Fn(usize) -> Option<&'a trash::Item>) {
        self.how = how;
        self.progress.alone = matches!(&pairs[..], [(from, _)] if !from.symlink_metadata().is_ok_and(|at| at.is_dir()));
        // Before anything is touched.
        for (from, to) in &mut pairs {
            (*from, *to) = (clean(from), clean(to));
            let (real_from, real_to) = (copy::real(from), copy::real(to));
            // (Not by its place if that is its own destination in other capitals: it is then what finds itself in the
            // way, or another file does that has the name, and either is for `place` to tell. By what it is, still.)
            if real_from != real_to && folded(&real_from) == folded(&real_to) {
                self.own.extend(real_from.symlink_metadata().map(|at| id(&at)));
            } else {
                self.source(&real_from);
            }
            // The folder itself among those `to` is in, by inode: two mounts of one folder have two paths.
            let within = |folder: fs::Metadata| folder.is_dir() && real_to.ancestors().skip(1).any(|above| fs::metadata(above).is_ok_and(|above| same(&above, &folder)));
            let leaves = || from.symlink_metadata().is_ok_and(|link| link.is_symlink() && passes_through(to.parent().unwrap_or(to), Path::new("/"), id(&link)));
            if real_from == real_to {
                *to = from.clone(); // told apart by this below
            } else if how == How::Move && leaves() {
                *to = real_to; // the way there goes with the link: what it was moved to is found, and undone, by the real one
            } else if how != How::Link && from.symlink_metadata().is_ok_and(within) {
                let verb = if how == How::Copy { "copied" } else { "moved" };
                self.done.refused = Some(format!("“{}” can't be {verb} into itself", shown(from)));
                return;
            }
        }

        // A move within a file system is one rename, whatever is in the folder.
        // (The folder it goes to may be yet to be made: then the nearest one that is there says which file system it is.)
        let crosses = |from: &Path, to: &Path| from.symlink_metadata().map(|m| m.dev()).ok() != to.ancestors().skip(1).find_map(|above| fs::metadata(above).ok()).map(|m| m.dev());
        let whole = |(from, to): &(PathBuf, PathBuf)| how == How::Copy || (how == How::Move && crosses(from, to));
        let sources: Vec<(PathBuf, bool)> = pairs.iter().map(|pair| (pair.0.clone(), whole(pair))).collect();
        let (counted, totals) = channel();
        self.totals = Some(totals);
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (sources, stop) = (&sources, &stop);
            // Counted while the work has begun: the bar is honest once this is done.
            scope.spawn(move || copy::count(sources, stop).map(|total| counted.send(total)));
            for (i, (from, to)) in pairs.iter().enumerate() {
                if self.done.cancelled || self.done.refused.is_some() {
                    break;
                }
                if how == How::Move && from == to {
                    self.progress.files += 1; // onto itself, a move is nothing to do
                    continue;
                }
                // A copy where it is already (Duplicate, and Paste where it was copied) and a link beside what it
                // leads to get a name of their own: a link at the thing's own place would take the thing away.
                let folder = from.symlink_metadata().is_ok_and(|m| m.is_dir());
                let name = |n| if how == How::Copy { names::copy(to.file_name().unwrap_or_default(), n, folder) } else { names::link(to.file_name().unwrap_or_default(), n, folder) };
                let to = if from == to { names::free(to.parent().unwrap_or(to), name) } else { to.clone() };
                let Some(item) = trashed(i) else {
                    let at = self.item(from, &to, None);
                    self.done.made.extend(at);
                    continue;
                };
                self.take_out(item, &to);
            }
            // A job that did all of it waits for the count, which has no more to walk than the job had, to end
            // on the whole of it. One that ends early does not wait for a count of what it never touched.
            stop.store(self.done.cancelled || !self.whole, Ordering::Relaxed);
        });
        self.report();
    }

    /// Something this job is made of or from. A job never replaces or merges into one of its own sources, whether it
    /// is in its place already or a later pair is to take it away: in the way, it is as what the job put there itself.
    fn source(&mut self, path: &Path) {
        self.own.extend(path.symlink_metadata().map(|at| id(&at)));
        self.own_at.insert(folded(path));
    }

    /// Deletes each item in its trash for good. `say_gone`: one that is no longer there is said.
    fn remove(&mut self, items: &[trash::Item], say_gone: bool) {
        // Told of by where each was: its name in the Trash can be another.
        self.each(items, |item| &item.original, |run, item| {
            if !trash::remove(item, &mut |at| run.step(at))? && say_gone {
                run.skip(&item.original, trash::GONE.into());
            }
            Ok(())
        });
        trash::forget_sizes(items);
    }

    /// Moves an item out of its trash.
    fn take_out(&mut self, item: &trash::Item, to: &Path) {
        let (held, way) = loop {
            let found = trash::Held::of(item).and_then(|held| held.map(|held| held.files().map(|files| (held, files))).transpose());
            match found {
                Ok(Some(held)) => break held,
                // Restored, deleted or emptied since: what has its name there by now is another's, and nothing to try again.
                Ok(None) => self.skip(&item.original, trash::GONE.into()),
                Err(e) if self.failed(&item.file, &e) => continue,
                Err(_) => {}
            }
            self.whole = false;
            self.progress.files += 1;
            return self.report();
        };
        let from = way.0.join(item.file.file_name().unwrap_or_default());
        (self.held, self.taken) = (Some(way), Some((held, item.clone())));
        let at = self.item(&from, to, None);
        self.done.made.extend(at);
        // (The last thing it was at is said by its own path, also once the trash is let go.)
        self.progress.current = self.said(&self.progress.current);
        self.held = None;
        // Its record goes if its file has gone, and if it is its record still.
        if let Some((held, item)) = self.taken.take() && from.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) && held.has(&item) {
            held.forget(&item);
        }
    }

    /// Renames each pair in turn, up to the first that cannot be.
    fn rename(&mut self, mut pairs: Vec<(PathBuf, PathBuf)>) {
        self.stops = true;
        pairs.iter_mut().for_each(|(from, to)| (*from, *to) = (clean(from), clean(to)));
        pairs.retain(|(from, to)| from != to); // so that each one done is one in `fresh`
        self.transfer(How::Move, pairs.clone(), |_| None);
        // Said of the item by the name it had, not by a temporary one.
        if let (Some(why), Some((at, _))) = (&self.done.refused, pairs.get(self.fresh.len())) {
            let at = self.fresh.iter().rev().find(|(_, to)| to == at).map_or(at, |(from, _)| from);
            self.done.refused = Some(format!("Renaming stopped at “{}”: {why}", shown(at)));
        }
        let stranded = self.take_back(&pairs);
        let rest = pairs.split_off(self.fresh.len());
        if !rest.is_empty() {
            let (left, done) = (rename::items(&rest).len(), rename::items(&pairs));
            // One that is stranded is among those left, by its temporary name.
            let of = left + done.len() - usize::from(stranded.is_some());
            self.done.stopped = Some(Stopped { done: of - left, of, rest: Op::Rename(rest), stranded });
        }
        let back: Vec<_> = std::mem::take(&mut self.fresh).into_iter().rev().map(|(from, to)| (to, from)).collect();
        // Not a temporary name that a later pair took it from.
        let mut left = HashSet::new();
        self.done.made = back.iter().filter_map(|(to, from)| {
            let there = !left.contains(to);
            left.insert(from);
            there.then(|| to.clone())
        }).collect();
        self.done.inverse = (!back.is_empty()).then_some(Op::Rename(back));
    }

    /// If a ring of `pairs` is done only in part, takes its steps back, the last first. The answer is what is left
    /// under the ring's temporary name, if one cannot be: what it was called, and where it is.
    fn take_back(&mut self, pairs: &[(PathBuf, PathBuf)]) -> Option<(PathBuf, PathBuf)> {
        let to_come: HashSet<&PathBuf> = pairs[self.fresh.len()..].iter().map(|(from, _)| from).collect();
        // Only a temporary name is one that something went to and is yet to leave. The last to go there: a ring done
        // before can have had the same one.
        let start = self.fresh.iter().rposition(|(_, to)| to_come.contains(to))?;
        while self.fresh.len() > start {
            let (from, to) = &self.fresh[self.fresh.len() - 1];
            // Gone meanwhile, there is nothing to take back.
            if trash::rename_new(to, from).is_err_and(|e| e.kind() != ErrorKind::NotFound) {
                return Some(self.fresh[start].clone());
            }
            self.fresh.pop();
        }
        None
    }

    /// What was made goes to the Trash to undo it: undoing never deletes.
    fn undone_by_trash(&mut self) {
        let made: Vec<PathBuf> = std::mem::take(&mut self.fresh).into_iter().map(|(_, to)| to).collect();
        self.done.inverse = (!made.is_empty()).then_some(Op::Trash(made));
    }

    /// One thing to `to`, counted whatever becomes of it. Where it is now, if it got anywhere.
    /// `above` is the mount of the folder it is in; none for what the user named.
    fn item(&mut self, from: &Path, to: &Path, above: Option<u64>) -> Option<PathBuf> {
        let at = self.go_on().then(|| self.place(from, to, above)).flatten();
        self.whole &= at.is_some();
        self.progress.files += 1;
        self.report();
        at
    }

    /// Puts one thing at `to`, asking about what is in the way and what fails.
    fn place(&mut self, from: &Path, to: &Path, above: Option<u64>) -> Option<PathBuf> {
        let (mut to, mut way, mut kept) = (to.to_owned(), Way::Fresh, false);
        // What Replace was said of, and which kind of question that was.
        let mut replaces: Option<(fs::Metadata, usize)> = None;
        loop {
            self.progress.current = from.into();
            // Said before anything is done to it: a job that fails here on an error of the program's own is said to have stopped here.
            self.report();
            // (First: of what is gone from a trash that is the reason, not that its file is not found.)
            let meta = self.held_still().and_then(|()| from.symlink_metadata());
            let folder = meta.as_ref().is_ok_and(|m| m.is_dir());
            let put = meta.and_then(|meta| {
                if folder && self.made.contains(&id(&meta)) {
                    return Err(io::Error::new(ErrorKind::Unsupported, "it is a folder that this operation made itself, by another path"));
                }
                // A job goes into nothing that is mounted in what it was sent to.
                if folder && let Some(mount) = above && trash::mount_at(from)? != mount {
                    return Err(io::Error::new(ErrorKind::Unsupported, "something is mounted here, which is left alone"));
                }
                match way {
                    // The thing itself is what has the new name, in other capitals, where the file system takes both
                    // for one name (FAT, exFAT, a folder that folds them): renamed, which replaces nothing.
                    Way::Fresh if self.how == How::Move && respelled(from, &meta, &to) => respell(from, &to).map(|()| self.placed(from, &to, false)),
                    Way::Fresh if to.symlink_metadata().is_ok() => Err(ErrorKind::AlreadyExists.into()),
                    Way::Merge => self.merge(from, &meta, &to),
                    // The folder it goes to is made if it is gone: where a trashed thing was, and where what undoes
                    // a merged move puts things back, the folder they came from having gone once it was empty.
                    _ if above.is_none() && self.how == How::Move => {
                        let missing: Vec<&Path> = to.ancestors().skip(1).take_while(|folder| folder.symlink_metadata().is_err()).collect();
                        trash::with_parents(&to, || self.put(from, &meta, &to, way == Way::Over))?;
                        self.parents.extend(missing.iter().filter_map(|folder| folder.symlink_metadata().ok()).map(|made| id(&made)));
                        self.anew.extend(missing.iter().rev().map(|folder| folder.to_path_buf()));
                        Ok(())
                    }
                    _ => self.put(from, &meta, &to, way == Way::Over),
                }
            });
            match put {
                Ok(()) => {
                    self.done.kept += usize::from(kept);
                    return Some(to);
                }
                Err(_) if self.done.cancelled => return None,
                Err(e) if self.stops => {
                    self.done.refused = Some(match e.kind() {
                        // (Two names of one file, where capitals make another name.)
                        ErrorKind::AlreadyExists if rename::itself(from, &to) => format!("“{}” is this same file here, whose name can't be changed in its capitals alone", shown(&to)),
                        ErrorKind::AlreadyExists => format!("“{}” is taken", shown(&to)),
                        _ => e.to_string(),
                    });
                    return None;
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists && way == Way::Fresh => {
                    let there = to.symlink_metadata();
                    let onto = there.as_ref().is_ok_and(|m| m.is_dir());
                    let merge = self.how != How::Link && folder && onto;
                    // Replacing is one rename, which takes no folder away.
                    let mixed = !merge && (onto || (folder && self.how != How::Link));
                    // In the way is what this job put there: two of one name, from two folders or in other capitals.
                    // Both are the user's, so both are kept, and that is said at the end; nothing is asked.
                    // (Another name of the very thing that comes is not: that is asked about, and then refused.)
                    let own = |there: &fs::Metadata| self.own.contains(&id(there)) && !from.symlink_metadata().is_ok_and(|from| same(&from, there));
                    kept = self.own_at.contains(&folded(&to)) || self.own_at.contains(&folded(&copy::real(&to))) || there.as_ref().is_ok_and(own);
                    let question = Question::Conflict { from: from.into(), to: to.clone(), merge, mixed };
                    // (An answer given before, for all the rest, is no question that stands open.)
                    let (kind, waits) = (kind(&question), !kept && self.for_all[kind(&question)].is_none());
                    let made_for_it = merge && there.as_ref().is_ok_and(|there| self.parents.contains(&id(there)));
                    let answer = if kept {
                        Answer::KeepBoth
                    } else if made_for_it {
                        Answer::Replace
                    } else {
                        self.ask(question)
                    };
                    match answer {
                        Answer::Replace if merge => way = Way::Merge,
                        // An answer for all gets here too.
                        Answer::Replace if mixed => {
                            self.skip(from, "a folder and a file can't replace each other".into());
                            return None;
                        }
                        // Saved by its program while the question stood open, it is not what was asked about: asked
                        // again, with what is there now (and if nothing is, there is nothing to ask).
                        // shortcut: between this look and the replacing there is still an instant, as in `copy`.
                        Answer::Replace if waits && !to.symlink_metadata().is_ok_and(|now| there.as_ref().is_ok_and(|then| unchanged(then, &now))) => self.for_all[kind] = None,
                        Answer::Replace => (way, replaces) = (Way::Over, there.ok().map(|there| (there, kind))),
                        Answer::KeepBoth => to = names::free(to.parent()?, |n| names::both(to.file_name().unwrap_or_default(), n, folder)),
                        _ => return None,
                    }
                }
                // Nothing to try again.
                Err(e) if e.kind() == ErrorKind::Unsupported => {
                    self.skip(from, e.to_string());
                    return None;
                }
                Err(e) => {
                    let again = if copy::is_there(&e) { self.failed_there(from, &to, &e) } else { self.failed(from, &e) };
                    if !again {
                        return None;
                    }
                    // A Replace that failed is tried again after another question stood open: what is in the way is
                    // looked at again first, and if it is no longer what Replace was said of, that is asked anew.
                    if let Some((_, kind)) = replaces.take_if(|(then, _)| !to.symlink_metadata().is_ok_and(|now| unchanged(then, &now))) {
                        (way, self.for_all[kind]) = (Way::Fresh, None);
                    }
                }
            }
        }
    }

    /// Fails (`trash::GONE`) if what is being taken out of a trash is no longer the item that was looked at: restored
    /// or deleted by another program while this waited, its name in the Trash can be another thing's. Asked again after
    /// every wait, before anything is moved, copied or removed there.
    fn held_still(&self) -> io::Result<()> {
        match &self.taken {
            Some((held, item)) if !held.has(item) => Err(io::Error::new(ErrorKind::Unsupported, trash::GONE)),
            _ => Ok(()),
        }
    }

    /// Puts one thing where nothing is, or over the file there if `over`.
    fn put(&mut self, from: &Path, meta: &fs::Metadata, to: &Path, over: bool) -> io::Result<()> {
        // Nothing is replaced by what is, or leads to, itself. Every replacing of the engine comes through here.
        if over && let Ok(at) = to.symlink_metadata() {
            // One file by two names or two mounts: a link over it, or its original removed, would take the file away.
            if same(&at, meta) {
                return Err(io::Error::new(ErrorKind::InvalidInput, "it is this file itself, by another path"));
            }
            // A link is not put in the place of what it leads to or into, nor is one made there: it would lead to
            // itself, and what it led to would be out of reach. Both are read as the system reads them, every link
            // followed, whatever their text: the link where it is, and as it would be read from the new place (out of
            // an archive or a trash it leads nowhere yet).
            if meta.is_symlink() || self.how == How::Link {
                let placed = || fs::read_link(from).ok().zip(to.parent()).map(|(text, folder)| folder.join(text)).filter(|_| self.how != How::Link);
                // (From where it is, and from where it would be: out of an archive or a trash it leads nowhere yet.)
                let ways: Vec<PathBuf> = [from.to_owned()].into_iter().chain(placed()).collect();
                let there = fs::metadata(to).ok();
                let is_it = there.as_ref().is_some_and(|there| ways.iter().any(|way| fs::metadata(way).is_ok_and(|it| same(&it, there))));
                let ends_in = there.as_ref().is_some_and(|there| ways.iter().any(|way| reads_into(way, there)));
                // Nor in the place of what its way only passes: a link there that leads on elsewhere, or nowhere (a
                // drive that is not mounted), or a file that its text names as if it were a folder. Where the way
                // ends does not say that. Of a link that is made it is the way to the thing; of one that is copied
                // or moved, the way its own text takes, from where it is and from where it would be.
                let folder = |path: &Path| path.parent().unwrap_or(path).to_owned();
                let passes = |text: &Path, path: &Path| passes_through(text, &folder(path), id(&at));
                let passes = match fs::read_link(from) {
                    _ if self.how == How::Link => passes(from, to),
                    Ok(text) => passes(&text, from) || passes(&text, to),
                    Err(_) => false,
                };
                if ends_in || passes {
                    let name = shown(from);
                    return Err(io::Error::new(ErrorKind::InvalidInput, match self.how {
                        How::Link => format!("the link to “{name}” would lead to, or through, what it replaces"),
                        _ if is_it => format!("“{name}” is a link to what it would replace"),
                        _ if ends_in => format!("“{name}” leads into what it would replace"),
                        _ => format!("“{name}” leads through what it would replace"),
                    }));
                }
            }
        }
        match self.how {
            How::Link => copy::link(from, to, over)?,
            // In a folder this job made on another file system there is nothing to rename.
            How::Move if self.inside == 0 => {
                let renamed = if over { fs::rename(from, to) } else { trash::rename_new(from, to) };
                match renamed {
                    // Not one of several: a copy asks about each thing in a folder.
                    Err(e) if e.kind() == ErrorKind::CrossesDevices && !self.stops => {
                        // Its folders are taken away one by one below, which must not reach into a mount. All of it is
                        // looked through before a byte is copied: that can be paused and cancelled like the rest.
                        trash::no_mounts(from, &mut |at| self.step(at))?;
                        self.held_still()?;
                        return self.copy(from, meta, to, over);
                    }
                    // A rename fails alike for the folder it takes from and the one it puts into: the system is asked which.
                    Err(e) if e.kind() == ErrorKind::PermissionDenied && to.parent().is_some_and(|folder| !copy::writable(folder)) => return Err(copy::there(e)),
                    renamed => renamed?,
                }
            }
            _ => return self.copy(from, meta, to, over),
        }
        self.placed(from, to, over);
        Ok(())
    }

    fn placed(&mut self, from: &Path, to: &Path, over: bool) {
        // (In a folder that it made nothing is in anything's way.)
        if self.inside == 0 {
            self.own.extend(to.symlink_metadata().map(|at| id(&at)));
            self.own_at.insert(folded(to));
        }
        // (Nothing in `fresh` is ever replaced by the job: its place is the job's own, so what comes there is kept beside it.)
        if over {
            self.done.replaced += 1;
        } else if self.inside == 0 {
            self.fresh.push((from.into(), to.into()));
        }
    }

    /// Copies one thing. In a move the original then goes: a file once its copy is whole, a folder once it is empty.
    fn copy(&mut self, from: &Path, meta: &fs::Metadata, to: &Path, over: bool) -> io::Result<()> {
        let kind = meta.file_type();
        if kind.is_dir() {
            return self.folder(from, meta, to);
        } else if kind.is_symlink() {
            copy::link(&fs::read_link(from)?, to, over)?;
        } else if kind.is_file() {
            // In a move the original goes next: its copy is on the disk first.
            copy::file(from, to, over, self.how == How::Move, &mut |bytes| {
                self.progress.bytes = self.progress.bytes.saturating_add(bytes);
                self.report();
                self.go_on()
            })?;
        } else {
            return Err(copy::special(kind));
        }
        if self.how == How::Move {
            // Saved again while it was copied (an editor puts a new file there, or writes on), it is no longer what the
            // copy is of: taken away, the newer one would be gone from both places.
            // shortcut: between this look and the removal there is still an instant; nothing on Linux removes a file only if it is unchanged.
            match from.symlink_metadata() {
                Ok(now) if !unchanged(meta, &now) => self.skip(from, "it changed while it was copied: it stays where it was, and the copy is not of what it is now".into()),
                // shortcut: the folder the copy is in is not synced before the original goes, so a power cut in that moment can still lose the new name; sync the folder too if that must not be.
                _ => {
                    if let Err(e) = fs::remove_file(from) {
                        self.skip(from, format!("it was copied, but the original can't be removed: {e}"));
                    }
                }
            }
        }
        self.placed(from, to, over);
        Ok(())
    }

    /// Copies a folder to where nothing is: what is in it, then its mode and times.
    fn folder(&mut self, from: &Path, meta: &fs::Metadata, to: &Path) -> io::Result<()> {
        // Read before anything is made: one that cannot be read leaves nothing to try again over.
        let (names, mount) = (copy::names_in(from)?, trash::mount_at(from)?);
        fs::DirBuilder::new().mode(0o700).create(to).map_err(copy::there)?;
        self.made.extend(to.symlink_metadata().map(|at| id(&at)));
        self.placed(from, to, false);
        self.inside += 1;
        self.children(from, to, &names, mount);
        self.inside -= 1;
        if !self.done.cancelled {
            if let Ok(folder) = fs::File::open(to) {
                copy::keep(&folder, meta);
            }
            // (What was in it took its time: a trashed folder is the one that was looked at, or it stays.)
            if self.how == How::Move && self.held_still().is_ok() {
                let _ = fs::remove_dir(from); // what was skipped stays in it
            }
        }
        Ok(())
    }

    /// Puts what is in `from` into the folder that is at `to`.
    fn merge(&mut self, from: &Path, meta: &fs::Metadata, to: &Path) -> io::Result<()> {
        // One folder by two paths: emptied into itself, a move would then take its empty folders away.
        if to.symlink_metadata().is_ok_and(|at| same(&at, meta)) {
            return Err(io::Error::new(ErrorKind::InvalidInput, "it is this folder itself, by another path"));
        }
        // (One that nothing may be taken out of goes in a moment, and the folder there has its own mode.)
        if self.unpacked {
            open_up(from)?;
        }
        let (names, mount) = (copy::names_in(from)?, trash::mount_at(from)?);
        self.children(from, to, &names, mount);
        // (What was skipped stays in it, and so does the folder.)
        if self.how == How::Move && !self.done.cancelled && self.held_still().is_ok() && fs::remove_dir(from).is_ok() {
            self.emptied.push((from.into(), meta.mode() & 0o7777));
        }
        Ok(())
    }

    // shortcut: each is reached by the folder's path, so another folder put in its place meanwhile (while a question stands open, say) has its things moved or copied instead; hold the folders open, as `trash::Held` does, if that must not be.
    fn children(&mut self, from: &Path, to: &Path, names: &[OsString], mount: u64) {
        for name in names {
            if self.done.cancelled {
                return;
            }
            self.item(&from.join(name), &to.join(name), Some(mount));
        }
    }

    /// Says where a long deletion is, and waits while paused. False once the job is cancelled.
    fn step(&mut self, at: &Path) -> bool {
        self.progress.current = at.into();
        self.report();
        self.go_on()
    }

    /// Does `act` to each thing, asking about what fails.
    fn each<T>(&mut self, things: &[T], path: impl Fn(&T) -> &Path, mut act: impl FnMut(&mut Self, &T) -> io::Result<()>) {
        (self.progress.files_total, self.progress.alone) = (Some(things.len() as u64), things.len() == 1);
        for thing in things {
            self.progress.current = path(thing).into();
            self.report();
            let left_out = self.done.skipped.len();
            while self.go_on() {
                match act(self, thing) {
                    Err(e) if !self.done.cancelled && self.failed(path(thing), &e) => {}
                    done => {
                        // Done to it, unless `act` said why not.
                        self.done.did += usize::from(done.is_ok() && !self.done.cancelled && self.done.skipped.len() == left_out);
                        break;
                    }
                }
            }
            if self.done.cancelled {
                return;
            }
            self.progress.files += 1;
        }
        self.report();
    }

    fn trash(&mut self, paths: &[PathBuf]) {
        let mut items = Vec::new();
        self.each(paths, |path| path, |run, path| match trash::put(path, &run.env.trash, SystemTime::now()) {
            Ok(item) => {
                items.push(item);
                Ok(())
            }
            // Never copied to a trash elsewhere: the user says whether it goes for good. Not what has
            // something mounted in it (`ResourceBusy`): that fails like anything else.
            Err(e) if e.kind() == ErrorKind::CrossesDevices => match run.ask(Question::NoTrash { path: path.clone() }) {
                Answer::Delete => match trash::delete(path, &mut |at| run.step(at)) {
                    // Stopped half-way: what is gone is neither here nor in the Trash, where it will be looked for.
                    Err(e) if e.kind() == ErrorKind::Interrupted && e.to_string() == trash::IN_PART => {
                        run.skip(path, e.to_string());
                        Ok(())
                    }
                    deleted => deleted.map(|()| run.done.deleted += 1),
                },
                Answer::Cancel => Ok(()),
                _ => {
                    run.skip(path, "its file system has no Trash".into());
                    Ok(())
                }
            },
            Err(e) => Err(e),
        });
        self.done.inverse = (!items.is_empty()).then_some(Op::Restore(items));
    }

    fn made(&mut self, path: &Path, made: io::Result<()>) {
        match made {
            Ok(()) => {
                self.done.made.push(path.into());
                self.done.inverse = Some(Op::Trash(vec![path.into()]));
            }
            Err(e) => self.done.refused = Some(format!("“{}” can't be made: {}", shown(path), names::reason(&e.to_string()))),
        }
    }

    fn chmod(&mut self, changes: Vec<(PathBuf, u32, u32)>) {
        let changes: Vec<_> = changes.iter().map(|(path, mask, bits)| (clean(path), *mask, *bits)).collect();
        // Rights are given from the outermost in, and only then taken away from the deepest out, in whatever order the
        // things were named: a folder that is shut keeps the job from what is in it until it is opened, and one that
        // is to be shut must be the last of all that is in it. So each change is two steps: what it gives, and what it takes.
        let part = |i: usize, given: bool| if given { changes[i].1 & changes[i].2 } else { changes[i].1 & !changes[i].2 };
        let depth = |i: &usize| changes[*i].0.components().count();
        let (mut gives, mut takes): (Vec<usize>, Vec<usize>) = ((0..changes.len()).collect(), (0..changes.len()).collect());
        gives.sort_by_key(depth);
        takes.sort_by_key(|i| std::cmp::Reverse(depth(i)));
        let steps = gives.into_iter().map(|i| (i, true)).chain(takes.into_iter().map(|i| (i, false)));
        let steps: Vec<(&Path, usize, bool)> = steps.filter(|&(i, given)| part(i, given) != 0).map(|(i, given)| (&*changes[i].0, i, given)).collect();
        // The mode each had when it was first come to.
        let mut was: HashMap<usize, u32> = HashMap::new();
        // What was left out, as a set that is brought up to date at each step: there can be very many.
        let mut left_out: (HashSet<PathBuf>, usize) = Default::default();
        fn known(left_out: &mut (HashSet<PathBuf>, usize), skipped: &[(PathBuf, String)]) {
            left_out.0.extend(skipped[left_out.1..].iter().map(|(path, _)| path.clone()));
            left_out.1 = skipped.len();
        }
        self.each(&steps, |(path, ..)| path, |run, &(path, i, given)| {
            // Left out at its first step, it is not asked about again at its second.
            known(&mut left_out, &run.done.skipped);
            if left_out.0.contains(path) {
                return Ok(());
            }
            let meta = path.symlink_metadata()?;
            if meta.is_symlink() {
                run.skip(path, "a link has no permissions of its own".into());
                return Ok(());
            }
            chmod(path, if given { meta.mode() | part(i, true) } else { meta.mode() & !part(i, false) })?;
            was.entry(i).or_insert(meta.mode());
            Ok(())
        });
        // Each thing once, whatever its steps.
        known(&mut left_out, &self.done.skipped);
        self.done.did = (0..changes.len()).filter(|i| was.contains_key(i) && !left_out.0.contains(&changes[*i].0)).count();
        // (The last first, as they were named: what undoes it finds its own order.)
        let old: Vec<_> = (0..changes.len()).rev().filter_map(|i| Some((changes[i].0.clone(), changes[i].1, was.get(&i)? & changes[i].1))).collect();
        self.done.inverse = (!old.is_empty()).then_some(Op::Chmod(old));
    }

    fn compress(&mut self, sources: &[PathBuf], to: &Path) {
        let name = to.file_name().unwrap_or_default();
        let Some(format) = archive::format(name) else {
            self.done.refused = Some(format!("“{}” can't be made: its name must end in {}", names::one_line(name), archive::FORMATS.join(", ")));
            return;
        };
        if archive::compress(sources, to).is_none() {
            self.done.refused = Some("Only what is in one folder can be compressed together".into());
            return;
        }
        sources.iter().for_each(|source| self.source(&copy::real(source)));
        self.by_way_of(to, to, |run, part| {
            // Counted, and nothing mounted gone into, before `bsdtar` goes through it all.
            let (mut bytes, mut text) = (0u64, true);
            for source in sources {
                let mut seen = |at: &Path| {
                    text &= at.file_name().is_none_or(|name| name.to_str().is_some());
                    bytes = bytes.saturating_add(at.symlink_metadata().map_or(0, |m| if m.is_file() { m.len() } else { 0 }));
                    run.step(at)
                };
                if seen(source) {
                    trash::no_mounts(source, &mut seen).map_err(|e| io::Error::other(format!("{}: {e}", source.file_name().unwrap_or_default().display())))?;
                }
            }
            run.progress.bytes_total = Some(bytes);
            let made = part.join(format!("archive{format}"));
            // A zip says of a name that it is UTF-8, and cannot be unpacked where that is not true.
            let locale = if !text && format == ".zip" { child::BYTES } else { child::TEXT };
            for left_out in run.bsdtar(&archive::compress(sources, &made).unwrap_or_default(), locale)? {
                run.skip(to, left_out);
            }
            Ok(vec![(made, to.into())])
        });
        self.undone_by_trash();
    }

    fn extract(&mut self, from: &Path, into: &Path, own_folder: bool) {
        let name = archive::folder_name(from.file_name().unwrap_or_default());
        self.source(&copy::real(from));
        self.by_way_of(from, &into.join(&name), |run, part| {
            run.progress.bytes_total = Some(fs::metadata(from)?.len());
            for warning in run.bsdtar(&archive::extract(from, part), child::TEXT)? {
                run.skip(from, warning);
            }
            open_up(part)?;
            let found = copy::names_in(part)?;
            for name in &found {
                open_up(&part.join(name))?;
            }
            let free = |name: &OsStr, folder| names::free(into, |n| names::both(name, n, folder));
            Ok(match &found[..] {
                _ if !own_folder => found.iter().map(|name| (part.join(name), into.join(name))).collect(),
                [one] => vec![(part.join(one), free(one, part.join(one).symlink_metadata()?.is_dir()))],
                _ => vec![(part.into(), free(&name, true))],
            })
        });
    }

    /// Has `make` fill a hidden folder beside `beside`, then moves what it answers with to where it goes: nothing
    /// that is not whole gets there. `path` is what a failure is about.
    fn by_way_of(&mut self, path: &Path, beside: &Path, mut make: impl FnMut(&mut Self, &Path) -> io::Result<Vec<(PathBuf, PathBuf)>>) {
        while self.go_on() {
            self.progress = Progress { current: path.into(), alone: true, ..Progress::default() };
            self.report();
            let (part, left_out) = (copy::part(beside), self.done.skipped.len());
            let made = fs::create_dir(&part).and_then(|()| make(self, &part).inspect_err(|_| discard(&part)));
            match made {
                Ok(pairs) => {
                    (self.progress, self.unpacked) = (Progress::default(), true);
                    self.transfer(How::Move, pairs, |_| None);
                    return discard(&part);
                }
                Err(e) if self.done.cancelled || !self.failed(path, &e) => return,
                // What was complained of is complained of again.
                Err(_) => self.done.skipped.truncate(left_out),
            }
        }
    }

    /// Runs it, and answers with what it complained of and yet went on to a good end.
    fn bsdtar(&mut self, argv: &[OsString], locale: &str) -> io::Result<Vec<String>> {
        let current = self.progress.current.clone();
        child::run(argv, locale, &mut |read| {
            // It also reads its libraries: never more than there is.
            self.progress.bytes = self.progress.bytes_total.map_or(0, |total| read.min(total));
            self.step(&current)
        })
    }
}
