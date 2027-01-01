//! Drags in the window: what is dragged out of it, where things can be dropped in it, and what a drop there
//! does. `dnd` speaks to the compositor; the views say where their targets are while a drag is over the window.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Id, Pos2, Rect, Stroke, StrokeKind};
use rustop_common::cur;

use super::act::counted;
use super::jobs::shown;
use super::menu::{self, MenuItem, item};
use super::trashed::UNCHANGED;
use super::{App, FAILED, title};
use crate::cmd::Cmd;
use crate::dnd::{self, Decision, Dnd, DndAction, Drop, DropId, Event};
use crate::ops::{self, Op};
use crate::place::Place;
use crate::trash::{self, Item};
use crate::worker::{Landing, Req};

/// How far a press on an item moves before it is a drag, in points.
const START: f32 = 6.0;
/// How long a drag is held over a folder or a tab before that opens, in seconds.
const HOLD: f64 = 0.7;
/// How long a drop waits to hear what it meets where it was let go: on a mount that hangs, for ever.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// Why a drop was a copy where a move is the rule, after "Copied x, ".
const UNSEEN: &str = "not moved: the keys held could not be seen";
const AGREED: &str = "not moved: a copy was agreed on";
/// How long another program has to move away what it took out of the Trash, for the records to go with it.
const GONE_WITHIN: Duration = Duration::from_secs(10);

/// Where things can be dropped.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A folder among the items of the pane, or the column, with this id.
    Item(u64, PathBuf),
    Crumb(PathBuf),
    /// A place, a bookmark or a mounted volume in the sidebar.
    Place(PathBuf),
    Trash,
    /// The heading of the bookmarks.
    Bookmarks,
    /// Which tab, and its folder if it shows one.
    Tab(usize, Option<PathBuf>),
    /// A pane's or a column's view, wherever no folder is under the pointer: the folder shown.
    Pane(PathBuf),
    /// One of the things dragged, which takes nothing: its row lies over the view, which would take a copy of it.
    Dragged,
}

impl Target {
    /// The folder a drop on it goes into.
    fn folder(&self) -> Option<&Path> {
        match self {
            Target::Item(_, folder) | Target::Crumb(folder) | Target::Place(folder) | Target::Pane(folder) => Some(folder),
            Target::Tab(_, folder) => folder.as_deref(),
            Target::Trash | Target::Bookmarks | Target::Dragged => None,
        }
    }
}

/// What a drop does.
#[derive(Clone, Debug, PartialEq)]
enum Does {
    /// With a reason it is a copy where a move is the rule, and that is why.
    Into(Drop, PathBuf, Option<&'static str>),
    /// Into the folder, as a menu is answered when it is let go.
    Ask(PathBuf),
    /// Out of the Trash's listing into the folder: each under the name it had, and its record goes with it.
    Restore(PathBuf),
    Trash,
    Bookmark,
}

impl Does {
    /// What the source is told of it. A bookmark leaves the folder where it is, as a copy does. What is to be asked is
    /// answered with "ask", which `Dnd::accept` does wherever the source has it.
    fn told(&self) -> DndAction {
        match self {
            Does::Into(drop, ..) => drop.told(),
            Does::Trash | Does::Ask(_) | Does::Restore(_) => DndAction::Move,
            Does::Bookmark => DndAction::Copy,
        }
    }

    /// What is agreed on with it while the drag is held: let go, the drop takes no more from its source than this. To
    /// ask is to agree that it may be a move.
    fn agreed(&self) -> Drop {
        match self {
            Does::Into(drop, ..) => *drop,
            Does::Trash | Does::Ask(_) | Does::Restore(_) => Drop::Move,
            Does::Bookmark => Drop::Copy,
        }
    }

    /// For the status row, while the drag is held there.
    fn says(&self, paths: &[PathBuf], home: &Path) -> String {
        let what = counted(paths);
        let name = |folder: &Path| title(&Place::Folder(folder.into()), home);
        match self {
            Does::Into(Drop::Copy, to, _) => format!("Copying {what} to “{}”", name(to)),
            Does::Into(Drop::Move, to, _) => format!("Moving {what} to “{}”", name(to)),
            Does::Into(Drop::Link, to, _) => format!("Linking {what} in “{}”", name(to)),
            Does::Ask(to) => format!("Dropping {what} into “{}”…", name(to)),
            Does::Restore(to) => format!("Restoring {what} to “{}”", name(to)),
            Does::Trash => format!("Moving {what} to Trash"),
            Does::Bookmark => format!("Adding {what} to Bookmarks"),
        }
    }
}

/// What a drop of `paths` on a target does, from a source that allows `actions`; or why it does nothing, where that is
/// worth saying. `keys` are Ctrl and Shift as it is let go: None if they cannot be known. `agreed` is None while the
/// drag is held, and once it is let go what was agreed on until then (`dnd::decide`).
fn judge(target: &Target, paths: &[PathBuf], from_trash: bool, keys: Option<(bool, bool)>, actions: DndAction, met: Landing, agreed: Option<Drop>) -> Result<Does, Option<String>> {
    let to = match target {
        // What is there already is not moved there; and to the source it is a move, so not where a copy was agreed on.
        Target::Trash => return if actions.contains(DndAction::Move) && !from_trash && !matches!(agreed, Some(Drop::Copy | Drop::Link)) { Ok(Does::Trash) } else { Err(None) },
        // To the source it is a copy.
        Target::Bookmarks => return if actions.contains(DndAction::Copy) { Ok(Does::Bookmark) } else { Err(None) },
        target => target.folder().ok_or(None)?,
    };
    // Not into itself, nor into anything inside it.
    if paths.iter().any(|path| to.starts_with(path)) {
        return Err(None);
    }
    if !met.writable {
        return Err(Some(format!("Nothing can be put into “{}”: it can't be written to", shown(to))));
    }
    // What the Trash lists is only ever moved out of it, which is a restore to another place; its drag allows nothing else.
    if from_trash {
        return Ok(Does::Restore(to.to_owned()));
    }
    let decision = dnd::decide(keys, met.same_fs, actions, agreed);
    // Where the things are already, a move does nothing: none is made, and none is asked about or made up for by copies.
    let there = paths.iter().all(|path| path.parent() == Some(to));
    match decision {
        Decision::Refuse(why) => Err(why.map(Into::into)),
        Decision::Do(Drop::Move) | Decision::Ask | Decision::CopyUnseen if there => Err(None),
        Decision::Do(how) => Ok(Does::Into(how, to.to_owned(), None)),
        // The keys were not seen; or they were, and came too late for what had been agreed on with the source.
        Decision::CopyUnseen => Ok(Does::Into(Drop::Copy, to.to_owned(), Some(if keys.is_none() { UNSEEN } else { AGREED }))),
        Decision::Ask => Ok(Does::Ask(to.to_owned())),
    }
}

/// The trashed things among `trashed` that are dragged, each with the place it gets in `to` under the name it had.
fn restored(trashed: &[Item], dragged: &[PathBuf], to: &Path) -> Vec<Item> {
    let dragged: HashSet<&PathBuf> = dragged.iter().collect();
    let there = |item: &Item| Item { original: to.join(item.original.file_name().unwrap_or_default()), ..item.clone() };
    trashed.iter().filter(|item| dragged.contains(&item.file)).map(there).collect()
}

/// The folder that all of these are in: the first one's, unless another is elsewhere, as what a search found can be.
fn folder_of(paths: &[PathBuf]) -> Option<PathBuf> {
    let folder = paths.first()?.parent()?;
    paths.iter().all(|path| path.parent() == Some(folder)).then(|| folder.to_owned())
}

/// A drag that began in this window, while it is in flight.
struct Own {
    paths: Arc<[PathBuf]>,
    /// The keys held as it began: none is seen again until it is let go.
    keys: (bool, bool),
    from_trash: bool,
    /// Something of it lies in a trash: looked at once, not in every frame.
    lying: bool,
}

/// A drag that is over the window.
struct Over {
    pos: Pos2,
    own: bool,
    files: bool,
    actions: DndAction,
    /// Which files it has, once its source has said; and whether any of them lies in a trash.
    paths: Option<Arc<[PathBuf]>>,
    lying: bool,
}

/// Where a drag was let go, as the window was then: its files and the keys come a moment later.
struct LetGo {
    target: Option<Target>,
    from_trash: bool,
    /// What was agreed on with its source until then, if anything.
    agreed: Option<Drop>,
    /// What it took out of the Trash's listing, if it is this window's own drag out of that.
    trashed: Vec<Item>,
}

/// A drag of ours out of the Trash's listing, from its start until its source has ended or it is let go over this
/// window: what it took, with where each was, and which record each had as it began (read on a thread of its own).
struct Out {
    paths: Arc<[PathBuf]>,
    items: Vec<Item>,
    records: std::thread::JoinHandle<Vec<trash::Record>>,
}

/// What was let go over the window, until it is known what becomes of it.
pub(super) struct Dropped {
    id: DropId,
    target: Target,
    pos: Pos2,
    paths: Vec<PathBuf>,
    from_trash: bool,
    keys: Option<(bool, bool)>,
    actions: DndAction,
    agreed: Drop,
    lying: bool,
    trashed: Vec<Item>,
}

/// A drop whose menu is open.
struct Asking {
    let_go: Dropped,
    to: PathBuf,
    /// It is to be opened.
    new: bool,
}

#[derive(Default)]
pub struct Drags {
    /// None where the display is not Wayland's: then nothing drags.
    pub dnd: Option<Dnd>,
    own: Option<Own>,
    over: Option<Over>,
    /// What the compositor was last told a drop would do, and what that is to the window.
    answered: Option<Option<DndAction>>,
    agreed: Option<Drop>,
    /// What can open that the drag is held over, and since when by egui's clock; None once it has opened.
    held: Option<(Target, Option<f64>)>,
    /// What a drop from one folder into another meets, as far as the worker has said, for as long as the drag lasts.
    landings: HashMap<(Option<PathBuf>, PathBuf), Option<Landing>>,
    /// The drops that were let go here and whose files and keys are still to come, each by its own number: another
    /// drag can be let go here before a slow source has sent the files of the one before.
    let_go: Vec<(DropId, LetGo)>,
    /// The drops that wait for the worker to say what they meet, and since when.
    pub(super) waiting: Vec<(Instant, Dropped)>,
    asking: Option<Asking>,
    /// What the status row says while a drag is held over something.
    pub says: Option<String>,
    /// Our drags out of the Trash's listing whose sources have not ended, the oldest first: one can still wait for
    /// whoever took it while the next is in flight.
    out: Vec<Out>,
}

impl Drags {
    /// A drag is in flight or over the window, or one that was let go here is not yet done with: its files, its keys
    /// or the worker are still to come, or its menu is still to be answered.
    pub(super) fn busy(&self) -> bool {
        self.own.is_some() || self.over.is_some() || !self.let_go.is_empty() || !self.waiting.is_empty() || self.asking.is_some()
    }

    /// No drag out of the Trash waits for its source to end.
    #[cfg(test)]
    pub(super) fn out_is_empty(&self) -> bool {
        self.out.is_empty()
    }

    /// Nothing is asked of the worker that it has not answered, and no drop waits for it.
    #[cfg(test)]
    pub(super) fn settled(&self) -> bool {
        self.waiting.is_empty() && self.landings.values().all(Option::is_some)
    }
}

/// Where the views said things can be dropped, in the frame being drawn: the later lies over the earlier.
#[derive(Clone, Default)]
struct Spots(Arc<Mutex<Vec<(Rect, Target)>>>);

impl Spots {
    fn all(&self) -> MutexGuard<'_, Vec<(Rect, Target)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn spots_id() -> Id {
    Id::unique("file-explorer drop targets")
}

fn dragged_id() -> Id {
    Id::unique("file-explorer dragged")
}

/// Whether something is dragged over the window: the views then say where it can be dropped.
pub fn active(ctx: &egui::Context) -> bool {
    spots(ctx).is_some()
}

fn spots(ctx: &egui::Context) -> Option<Spots> {
    ctx.data(|d| d.get_temp(spots_id()))
}

/// A view says that things can be dropped on what it drew at `rect`, as far as that is seen (`Response::interact_rect`).
pub fn offer(ctx: &egui::Context, rect: Rect, target: impl FnOnce() -> Option<Target>) {
    if let Some(spots) = spots(ctx)
        && rect.is_positive()
        && let Some(target) = target()
    {
        spots.all().push((rect, target));
    }
}

/// The items that are being dragged, out of this window or over it: for the views, which draw them faint and have
/// them take nothing.
pub fn dragged(ctx: &egui::Context) -> Arc<HashSet<PathBuf>> {
    ctx.data(|d| d.get_temp(dragged_id())).unwrap_or_default()
}

/// Whether the press that an item is dragged by has moved far enough to be a drag, for the first time.
pub fn begins(ui: &egui::Ui) -> bool {
    let id = Id::unique("file-explorer drag's press");
    let press = ui.input(|i| Some((i.pointer.press_start_time()?, i.pointer.interact_pos()? - i.pointer.press_origin()?)));
    let Some((pressed, _)) = press.filter(|(_, moved)| moved.length() >= START) else { return false };
    ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(id, f64::NAN), pressed)) != pressed
}

impl App {
    /// Starts a drag of these items, with the keys held now. Nothing follows the pointer: sway shows no icon without a
    /// surface for it, so the items are drawn faint while it lasts.
    pub(super) fn drag(&mut self, paths: Vec<PathBuf>, from_trash: bool) {
        // Not from under a sheet or Quick Look.
        if self.sheet.is_some() || self.quick.is_some() {
            return;
        }
        // Out of the Trash's listing things are only moved: restored, to where they are dropped. Out of a trashed folder,
        // and what a search found in a trash, only copied: what is in the Trash is not changed.
        let keys = match (from_trash, self.in_trash()) {
            (true, _) => (false, true),
            (false, true) => (true, false),
            (false, false) => self.ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift)),
        };
        // (All that is selected in a Trash of thousands can be dragged: each is looked up, not looked for.)
        let dragged: HashSet<&PathBuf> = paths.iter().collect();
        let listed = self.tabs.shown().panes.iter().filter(|pane| from_trash && *pane.place() == Place::Trash).flat_map(|pane| pane.entries());
        let items: Vec<Item> = listed.filter(|e| dragged.contains(&e.path)).filter_map(Item::of).collect();
        let lying = from_trash || paths.iter().any(|path| self.holds(path));
        if self.drags.dnd.as_mut().is_some_and(|dnd| dnd.start(&paths, keys.0, keys.1)) {
            let paths: Arc<[PathBuf]> = paths.into();
            if !items.is_empty() {
                let noted = items.clone();
                let records = std::thread::spawn(move || trash::records(noted));
                self.drags.out.push(Out { paths: paths.clone(), items, records });
            }
            self.drags.own = Some(Own { paths, keys, from_trash, lying });
            self.show_dragged();
            self.ctx.request_repaint();
        }
    }

    /// Tells the views which items are dragged: our own while that drag is in flight, else those over the window.
    fn show_dragged(&self) {
        let drags = &self.drags;
        let paths = drags.own.as_ref().map(|own| &own.paths).or(drags.over.as_ref().and_then(|over| over.paths.as_ref()));
        self.ctx.data_mut(|d| match paths {
            Some(paths) => drop(d.insert_temp(dragged_id(), Arc::new(paths.iter().cloned().collect::<HashSet<_>>()))),
            None => drop(d.remove_temp::<Arc<HashSet<PathBuf>>>(dragged_id())),
        });
    }

    /// Once a frame, before anything is drawn: what the compositor said of drags since the last.
    pub(super) fn drags_begin(&mut self) {
        while let Some(event) = self.drags.dnd.as_mut().and_then(Dnd::poll) {
            match event {
                // (Where it goes says nothing new of which files it has.)
                Event::Over { pos, own, files, actions } => {
                    let (paths, lying) = self.drags.over.take().map_or((None, false), |over| (over.paths, over.lying));
                    self.drags.over = Some(Over { pos, own, files, actions, paths, lying });
                    continue;
                }
                Event::Files(paths) => {
                    let lying = paths.iter().any(|path| self.holds(path));
                    if let Some(over) = &mut self.drags.over {
                        (over.paths, over.lying) = (Some(paths.into()), lying);
                    }
                }
                Event::Left => self.drag_left(),
                Event::TooSoon => {
                    self.drag_left();
                    self.say("Nothing was dropped: let go a moment later".into());
                    self.news = FAILED;
                }
                // What it was let go over is settled now: the window may change under that place before the files and
                // the keys are there, and nothing opens any more for being held.
                Event::LetGo { id, pos, own, agreed } => {
                    // Ours is still the one in flight: its end is said after this.
                    let ours = self.drags.own.as_ref().filter(|_| own);
                    let from_trash = ours.is_some_and(|own| own.from_trash);
                    // Let go here, what it took out of the Trash is restored by this drop, and its source's end is
                    // nothing more to wait for.
                    let out = ours.and_then(|own| self.drags.out.iter().rposition(|out| Arc::ptr_eq(&out.paths, &own.paths)));
                    let trashed = out.map(|at| self.drags.out.remove(at).items).unwrap_or_default();
                    // The compositor's word counts: the window's last answer may not have reached the source, and
                    // where that still had a copy agreed on, no move was.
                    let narrowed = |ours: Drop| if agreed == DndAction::Copy && ours == Drop::Move { Drop::Copy } else { ours };
                    self.drags.let_go.push((id, LetGo { target: self.target_at(pos), from_trash, agreed: self.drags.agreed.take().map(narrowed), trashed }));
                    let drags = &mut self.drags;
                    (drags.over, drags.answered, drags.held, drags.says) = (None, None, None, None);
                }
                Event::Dropped { id, pos, paths, keys, actions } => {
                    self.dropped(id, pos, paths, keys, actions);
                    // (Unless another drag has come over the window meanwhile, whose own they are now.)
                    if self.drags.over.is_none() {
                        self.drags.landings.clear();
                    }
                }
                Event::Ended => self.drags.own = None,
                Event::Finished { paths, moved } => self.source_ended(&paths, moved),
            }
            self.show_dragged();
        }
        self.give_up_unanswered();
        // The views say where their targets are only while there is a drag to drop on them.
        self.ctx.data_mut(|d| match self.drags.over {
            Some(_) => drop(d.insert_temp(spots_id(), Spots::default())),
            None => drop(d.remove_temp::<Spots>(spots_id())),
        });
    }

    /// The source of our drag with these files has ended. If that was a drag out of the Trash's listing which another
    /// program took as a move, the files leave their records behind as it moves them away: those are forgotten once
    /// their files are gone, so that the Trash counts nothing that is not there. (Let go over this window it was a
    /// restore, which takes the record with it, and is no longer among `out`.)
    fn source_ended(&mut self, paths: &[PathBuf], moved: bool) {
        // The oldest with these files: the sources end in the order of their drags, if two are of the same files.
        let Some(at) = self.drags.out.iter().position(|out| *out.paths == *paths) else { return };
        let out = self.drags.out.remove(at);
        if moved {
            // shortcut: a program that takes longer than this to move them leaves the records, which Empty Trash clears; watch the trash's `files` if that is met.
            std::thread::spawn(move || trash::forget_gone(out.records.join().unwrap_or_default(), GONE_WITHIN));
        }
    }

    /// The drag that was over the window has left it. (Drops that were let go here go on: `let_go`.)
    fn drag_left(&mut self) {
        let drags = &mut self.drags;
        (drags.over, drags.answered, drags.agreed, drags.held, drags.says) = (None, None, None, None, None);
        drags.landings.clear();
    }

    /// What can be dropped on at `pos`, as the views said in the frame drawn last: nothing under a sheet or Quick Look.
    pub(super) fn target_at(&self, pos: Pos2) -> Option<Target> {
        self.spot_at(pos).map(|(_, target)| target)
    }

    fn spot_at(&self, pos: Pos2) -> Option<(Rect, Target)> {
        if self.sheet.is_some() || self.quick.is_some() {
            return None;
        }
        let spots = spots(&self.ctx)?;
        spots.all().iter().rev().find(|(rect, _)| rect.contains(pos)).cloned()
    }

    /// What a drop from `from` into `to` meets, once the worker has said: the disk is not asked on this thread.
    fn landing(&mut self, from: Option<PathBuf>, to: &Path) -> Option<Landing> {
        let key = (from, to.to_owned());
        if let Some(met) = self.drags.landings.get(&key) {
            return *met;
        }
        self.ask(Req::Landing(key.0.clone(), key.1.clone()));
        self.drags.landings.insert(key, None);
        None
    }

    /// The worker's answer: for the drag that is held there, and for a drop that waits for it.
    pub(super) fn landed(&mut self, from: Option<PathBuf>, to: PathBuf, met: Landing) {
        let (met_now, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.drags.waiting).into_iter().partition(|(_, let_go)| let_go.target.folder() == Some(to.as_path()) && folder_of(&let_go.paths) == from);
        self.drags.waiting = waiting;
        met_now.into_iter().for_each(|(_, let_go)| self.land(let_go, met));
        if let Some(known) = self.drags.landings.get_mut(&(from, to)) {
            *known = Some(met);
        }
    }

    /// What the status row says of the drag, from the next frame on.
    fn says(&mut self, says: Option<String>) {
        if says != self.drags.says {
            self.drags.says = says;
            self.ctx.request_repaint(); // the status row was drawn before
        }
    }

    /// Once a frame, when it is drawn: what a drop would do where the drag is now is said to the compositor and in the
    /// status row, and its target is outlined. Held over a folder or a tab for a moment, the drag opens it.
    pub(super) fn drags_end(&mut self) {
        let Some(over) = &self.drags.over else { return };
        let (pos, files, actions) = (over.pos, over.files, over.actions);
        let ours = self.drags.own.as_ref().filter(|_| over.own);
        // Whether it is known yet which files they are.
        let known = ours.is_some() || over.paths.is_some();
        let (paths, from_trash, keys, lying) = match ours {
            Some(own) => (own.paths.clone(), own.from_trash, Some(own.keys), own.lying),
            // Another program's: no key is seen while it is held, and whether any will be when it is let go is
            // whether this window has the keyboard, which does not change while a drag lasts.
            None => (over.paths.clone().unwrap_or_default(), false, self.ctx.input(|i| i.focused).then_some((false, false)), over.lying),
        };
        let spot = self.spot_at(pos).filter(|_| files);
        let hold = spot.as_ref().map(|(_, target)| target).filter(|target| match target {
            // Not one that is dragged, or in one: it would be gone into with the things that came out of it.
            Target::Item(_, folder) => !paths.iter().any(|path| folder.starts_with(path)),
            Target::Tab(i, _) => *i != self.tabs.active(),
            _ => false,
        });
        let now = self.ctx.input(|i| i.time);
        // Since when it is held over this very one, if it is, and has not opened it yet.
        let since = self.drags.held.as_ref().filter(|(held, _)| Some(held) == hold).map(|(_, since)| *since);
        match (hold, since) {
            (Some(_), Some(None)) => {}
            (Some(_), Some(Some(since))) if since + HOLD > now => self.ctx.request_repaint_after(Duration::from_secs_f64(since + HOLD - now)),
            (Some(target), Some(Some(_))) => {
                self.drags.held = Some((target.clone(), None));
                self.open_held(target.clone());
            }
            (Some(target), None) => {
                self.drags.held = Some((target.clone(), Some(now)));
                self.ctx.request_repaint_after(Duration::from_secs_f64(HOLD));
            }
            (None, _) => self.drags.held = None,
        }

        let verdict = match &spot {
            None => Err(None),
            // For a moment it is not known which files another program drags, and then what they would meet in a
            // folder: until it is, what was answered before stands, and nothing is said. A drop in that moment waits
            // for the worker.
            Some(_) if !known => return self.says(None),
            Some((_, target)) => {
                let met = match target.folder().map(Path::to_owned) {
                    Some(to) => match self.landing(folder_of(&paths), &to) {
                        Some(met) => met,
                        None => return self.says(None),
                    },
                    None => Landing { same_fs: false, writable: true },
                };
                self.verdict(target, &paths, (from_trash, lying), keys, actions, met, None)
            }
        };
        let answer = verdict.as_ref().ok().map(Does::told);
        self.drags.agreed = verdict.as_ref().ok().map(Does::agreed);
        if self.drags.answered != Some(answer) {
            self.drags.answered = Some(answer);
            if let Some(dnd) = &mut self.drags.dnd {
                dnd.accept(answer);
            }
        }
        self.says(match &verdict {
            Ok(does) => Some(does.says(&paths, &self.roots.home)),
            Err(why) => why.clone(),
        });
        if let (Ok(_), Some((rect, _))) = (verdict, spot) {
            // Over what the window drew, and under its menus and sheets.
            let over_all = self.ctx.layer_painter(egui::LayerId::background());
            over_all.rect_stroke(rect, 5.0, Stroke::new(2.0, cur().accent), StrokeKind::Inside);
        }
    }

    /// A drag was held over a folder or a tab: it is shown, so that things can be dropped on what is in it.
    fn open_held(&mut self, target: Target) {
        match target {
            Target::Tab(i, _) => self.obey(Cmd::Tab(i)),
            Target::Item(id, folder) => {
                let panes = &self.tabs.shown().panes;
                if let Some(i) = panes.iter().position(|pane| pane.all().any(|part| part.id() == id)) {
                    self.focus_pane(i);
                    self.obey(Cmd::Go(Place::Folder(folder)));
                }
            }
            _ => {}
        }
        self.ctx.request_repaint();
    }

    /// What was let go over the window is there, with its files and the keys.
    fn dropped(&mut self, id: DropId, pos: Pos2, paths: Vec<PathBuf>, keys: Option<(bool, bool)>, actions: DndAction) {
        // It goes to what it was let go over then, whatever is at that place now; and only if something was agreed on
        // with its source by then. (Without files it is over, and nothing waits to be finished.)
        let let_go = self.drags.let_go.iter().position(|(drop, _)| *drop == id).map(|at| self.drags.let_go.remove(at).1);
        if paths.is_empty() {
            return;
        }
        let Some(LetGo { target: Some(target), from_trash, agreed: Some(agreed), trashed }) = let_go else { return self.finish_drop(id, None) };
        let to = target.folder().map(Path::to_owned);
        let lying = from_trash || paths.iter().any(|path| self.holds(path));
        let let_go = Dropped { id, target, pos, paths, from_trash, keys, actions, agreed, lying, trashed };
        match to {
            None => self.land(let_go, Landing { same_fs: false, writable: true }),
            Some(to) => match self.landing(folder_of(&let_go.paths), &to) {
                Some(met) => self.land(let_go, met),
                None => self.drags.waiting.push((Instant::now(), let_go)),
            },
        }
    }

    /// A drop is not taken where the folder it was let go over gives no answer: its source and the window would wait with it.
    fn give_up_unanswered(&mut self) {
        let (late, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.drags.waiting).into_iter().partition(|(since, _)| since.elapsed() >= ANSWER_WITHIN);
        if let Some(left) = waiting.iter().map(|(since, _)| ANSWER_WITHIN.saturating_sub(since.elapsed())).min() {
            self.ctx.request_repaint_after(left);
        }
        self.drags.waiting = waiting;
        for (_, let_go) in late {
            self.finish_drop(let_go.id, None);
            let to = let_go.target.folder().map(shown).unwrap_or_default();
            self.say(format!("Nothing was dropped: “{to}” does not answer"));
            self.news = FAILED;
        }
    }

    /// `judge`, and the Trash's rules: nothing is put into a trashed folder, nothing in a trash is a bookmark, and what
    /// lies in one is restored by the drag that took it out of the listing, or copied, and moved in no other way.
    /// `lying`: something of what is dragged lies in a trash, which is looked at once for a drag and not here.
    #[allow(clippy::too_many_arguments)]
    fn verdict(&self, target: &Target, paths: &[PathBuf], (from_trash, lying): (bool, bool), keys: Option<(bool, bool)>, actions: DndAction, met: Landing, agreed: Option<Drop>) -> Result<Does, Option<String>> {
        if target.folder().is_some_and(|folder| self.holds(folder)) {
            return Err(Some(UNCHANGED.into()));
        }
        if lying && *target == Target::Bookmarks {
            return Err(Some("What is in the Trash can't be a bookmark".into()));
        }
        match judge(target, paths, from_trash, keys, actions, met, agreed)? {
            // shortcut: so a drag out of another window's Trash is refused, onto this one's Trash too: only the window it began in knows where the things were; read their records here if that is missed.
            Does::Into(Drop::Move, ..) | Does::Ask(_) | Does::Trash if lying => Err(Some("What is in the Trash is moved by Restore, or by a drag in the window that shows it".into())),
            does => Ok(does),
        }
    }

    /// What a drop is for, now that it is known what it meets: done, asked about in a menu, or refused.
    fn land(&mut self, let_go: Dropped, met: Landing) {
        // A sheet came after it was let go, while its files, its keys or the worker were awaited: nothing is done
        // under it, no other question takes its place, and no menu opens over it.
        if self.sheet.is_some() || self.quick.is_some() {
            return self.give_up(let_go.id);
        }
        match self.verdict(&let_go.target, &let_go.paths, (let_go.from_trash, let_go.lying), let_go.keys, let_go.actions, met, Some(let_go.agreed)) {
            Err(why) => {
                self.finish_drop(let_go.id, None);
                why.into_iter().for_each(|why| self.say(why));
            }
            Ok(Does::Ask(to)) => {
                // One menu at a time: the one before is given up, and that is said.
                if let Some(earlier) = self.drags.asking.replace(Asking { let_go, to, new: true }) {
                    self.give_up(earlier.let_go.id);
                }
                self.ctx.request_repaint();
            }
            Ok(does) => self.carry_out(does, let_go),
        }
    }

    /// A drop is not taken because something else took its place: a sheet over the window, or the menu of the next
    /// drop. Its source hears that it was not taken, and the status row says so.
    fn give_up(&mut self, id: DropId) {
        self.finish_drop(id, None);
        self.say("Nothing was dropped: something else came up first".into());
        self.news = FAILED;
    }

    /// Does it as a job like any command's. Its source hears that it was taken only if a job has begun: not while the
    /// Trash still asks first, nor when the window is closing and starts none.
    fn carry_out(&mut self, does: Does, let_go: Dropped) {
        let Dropped { id, paths, trashed, .. } = let_go;
        let told = does.told();
        let job = match does {
            Does::Into(how, to, why) => {
                let pairs = ops::into(&paths, &to);
                let job = self.start(match how {
                    Drop::Copy => Op::Copy(pairs),
                    Drop::Move => Op::Move(pairs),
                    Drop::Link => Op::Link(pairs),
                });
                // Why it is no move is said with what was done.
                if let (Some(why), Some(row)) = (why, self.jobs.iter_mut().find(|row| row.job.id == job)) {
                    row.past = format!("{}, {why}", row.past);
                }
                job
            }
            // A restore to another place than each was in: a plain move would leave its record in the Trash.
            Does::Restore(to) => {
                let items = restored(&trashed, &paths, &to);
                if items.is_empty() {
                    self.say("Nothing was restored: it is no longer in the Trash".into());
                    self.news = FAILED;
                    0
                } else {
                    self.start(Op::Restore(items))
                }
            }
            Does::Trash => self.trash_these(paths),
            Does::Bookmark => {
                // Those of them that are folders: looked at apart, where a mount that hangs holds up nothing else.
                self.ask(Req::AreFolders(paths));
                return self.finish_drop(id, Some(told));
            }
            Does::Ask(_) => 0,
        };
        self.finish_drop(id, (job != 0).then_some(told));
    }

    /// The menu of a drop that asks what to do, where it was let go. (It is only asked where the source allows both a
    /// move and a copy: so all three are always there.)
    pub(super) fn drop_menu(&mut self, ui: &egui::Ui, cmds: &mut Vec<Cmd>) {
        let Some(asking) = &mut self.drags.asking else { return };
        let id = Id::unique("file-explorer drop menu");
        let open = std::mem::take(&mut asking.new).then_some(egui::SetOpenCommand::Bool(true));
        let does = |label: &str, how: Drop| item(label, Cmd::DropAs(Some(how)));
        // Where "here" is: the folder it was let go over, whatever the window shows by now.
        let into = format!("Into “{}”", title(&Place::Folder(asking.to.clone()), &self.roots.home));
        let heading = MenuItem::Cmd { label: into, cmd: Cmd::DropAs(None), enabled: false, on: None, one: false };
        let items = [heading, MenuItem::Separator, does("Move here", Drop::Move), does("Copy here", Drop::Copy), does("Link here", Drop::Link), MenuItem::Separator, item("Cancel", Cmd::DropAs(None))];
        let before = cmds.len();
        egui::Popup::new(id, ui.ctx().clone(), asking.let_go.pos, ui.layer_id())
            .kind(egui::PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .style(egui::containers::menu::menu_style)
            .open_memory(open)
            .show(|ui| menu::show(ui, &items, cmds));
        // Closed without an answer, by Escape or a click elsewhere: given up.
        if cmds.len() == before && !egui::Popup::is_id_open(ui.ctx(), id) {
            cmds.push(Cmd::DropAs(None));
        }
    }

    /// The menu's answer.
    pub(super) fn drop_as(&mut self, how: Option<Drop>) {
        let Some(Asking { let_go, to, .. }) = self.drags.asking.take() else { return };
        match how {
            Some(how) => self.carry_out(Does::Into(how, to, None), let_go),
            // Closed by a sheet that came, as every menu is: nobody said Cancel, so it is said.
            None if self.sheet.is_some() => self.give_up(let_go.id),
            None => self.finish_drop(let_go.id, None),
        }
    }

    fn finish_drop(&mut self, id: DropId, action: Option<DndAction>) {
        if let Some(dnd) = &mut self.drags.dnd {
            dnd.finish(id, action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: DndAction = DndAction::all();
    const HERE: Landing = Landing { same_fs: true, writable: true };
    const AWAY: Landing = Landing { same_fs: false, writable: true };
    const NO_KEYS: Option<(bool, bool)> = Some((false, false));
    const CTRL: Option<(bool, bool)> = Some((true, false));
    const UNSEEN_WHY: &str = super::UNSEEN;
    const UNSEEN: Option<(bool, bool)> = None;

    fn paths(all: &[&str]) -> Vec<PathBuf> {
        all.iter().map(PathBuf::from).collect()
    }

    fn into(drop: Drop, to: &str) -> Result<Does, Option<String>> {
        Ok(Does::Into(drop, to.into(), None))
    }

    #[test]
    fn what_a_drop_does() {
        let dragged = paths(&["/a/f", "/a/d"]);
        let on = |target: Target, keys, actions, met| judge(&target, &dragged, false, keys, actions, met, None);
        // Whatever kind of target a folder is: a move on its own file system, a copy onto another.
        for target in [Target::Item(1, "/b".into()), Target::Crumb("/b".into()), Target::Place("/b".into()), Target::Tab(2, Some("/b".into())), Target::Pane("/b".into())] {
            assert_eq!(on(target.clone(), NO_KEYS, ALL, HERE), into(Drop::Move, "/b"), "{target:?}");
            assert_eq!(on(target, NO_KEYS, ALL, AWAY), into(Drop::Copy, "/b"));
        }
        let pane = || Target::Pane("/b".into());
        assert_eq!(on(pane(), CTRL, ALL, HERE), into(Drop::Copy, "/b"));
        assert_eq!(on(pane(), Some((false, true)), ALL, AWAY), into(Drop::Move, "/b"));
        assert_eq!(on(pane(), Some((true, true)), ALL, HERE), into(Drop::Link, "/b"));
        // Only what the source allows: its files are not moved away if it said they are to be copied, and what a
        // key asks for is not done another way, which is said.
        assert_eq!(on(pane(), NO_KEYS, DndAction::Copy, HERE), into(Drop::Copy, "/b"));
        assert_eq!(on(pane(), CTRL, DndAction::Move, HERE), Err(Some("These can only be moved".into())));
        assert_eq!(on(pane(), NO_KEYS, DndAction::empty(), HERE), Err(None));
        // The keys could not be seen: a menu asks where the source can be asked, else it is a copy and says so.
        assert_eq!(on(pane(), UNSEEN, ALL, HERE), Ok(Does::Ask("/b".into())));
        assert_eq!(on(pane(), UNSEEN, DndAction::Copy | DndAction::Move, HERE), Ok(Does::Into(Drop::Copy, "/b".into(), Some(UNSEEN_WHY))));
        assert_eq!(on(pane(), UNSEEN, ALL, AWAY), into(Drop::Copy, "/b"));

        // Where they are already a move does nothing, and none is asked about or made up for; a copy on its empty
        // space makes copies.
        for (keys, actions) in [(NO_KEYS, ALL), (UNSEEN, ALL), (UNSEEN, DndAction::Copy | DndAction::Move)] {
            assert_eq!(on(Target::Pane("/a".into()), keys, actions, HERE), Err(None), "{keys:?} {actions:?}");
        }
        assert_eq!(on(Target::Pane("/a".into()), CTRL, ALL, HERE), into(Drop::Copy, "/a"));
        // The rows of the things dragged take nothing, whatever the keys.
        for keys in [NO_KEYS, CTRL, Some((true, true)), UNSEEN] {
            assert_eq!(on(Target::Dragged, keys, ALL, HERE), Err(None));
        }
        // Not into a folder that is dragged, nor into one inside it; a name that only begins like it is another.
        for inside in ["/a/d", "/a/d/deep/er"] {
            assert_eq!(on(Target::Item(1, inside.into()), CTRL, ALL, HERE), Err(None), "{inside}");
        }
        assert_eq!(on(Target::Item(1, "/a/dd".into()), NO_KEYS, ALL, HERE), into(Drop::Move, "/a/dd"));
        // Where nothing can be written, which is said.
        let read_only = on(Target::Place("/b\nc".into()), NO_KEYS, ALL, Landing { same_fs: true, writable: false });
        assert_eq!(read_only, Err(Some("Nothing can be put into “b c”: it can't be written to".into())));
        // A tab that shows no folder takes nothing.
        assert_eq!(on(Target::Tab(1, None), NO_KEYS, ALL, HERE), Err(None));

        // The Trash takes what may be moved, whatever keys are held or seen; the bookmarks take anything.
        assert_eq!(on(Target::Trash, Some((true, true)), ALL, AWAY), Ok(Does::Trash));
        assert_eq!(on(Target::Trash, UNSEEN, ALL, HERE), Ok(Does::Trash));
        assert_eq!(on(Target::Trash, NO_KEYS, DndAction::Copy, HERE), Err(None));
        assert_eq!(on(Target::Bookmarks, NO_KEYS, DndAction::Copy, HERE), Ok(Does::Bookmark));
        assert_eq!(on(Target::Bookmarks, NO_KEYS, DndAction::Move, HERE), Err(None), "nor what may only be moved");

        // Out of the Trash's listing things are restored to where they are dropped, whatever the keys and the disk;
        // and not put into it again.
        let trashed = paths(&["/t/files/f"]);
        for keys in [CTRL, NO_KEYS, UNSEEN] {
            assert_eq!(judge(&pane(), &trashed, true, keys, DndAction::Move, AWAY, None), Ok(Does::Restore("/b".into())));
        }
        assert_eq!(judge(&Target::Trash, &trashed, true, NO_KEYS, ALL, HERE, None), Err(None));

        // Once it is let go, no more is taken from its source than was agreed on while it was held: where that was a
        // copy, it is one whatever keys come then, and the Trash takes nothing.
        let let_go = |target: Target, keys, agreed| judge(&target, &dragged, false, keys, DndAction::Copy | DndAction::Move, HERE, Some(agreed));
        for keys in [NO_KEYS, Some((false, true)), UNSEEN] {
            // Why it is no move: the keys were not seen, or they were and a copy had been agreed on by then.
            let why = if keys.is_none() { UNSEEN_WHY } else { AGREED };
            assert_eq!(let_go(pane(), keys, Drop::Copy), Ok(Does::Into(Drop::Copy, "/b".into(), Some(why))), "{keys:?}");
            assert_eq!(let_go(Target::Trash, keys, Drop::Copy), Err(None));
            assert_eq!(let_go(Target::Trash, keys, Drop::Link), Err(None));
            assert_eq!(let_go(Target::Trash, keys, Drop::Move), Ok(Does::Trash));
        }
        // A move that was agreed on can still be less: a copy, if Ctrl is seen then.
        assert_eq!(let_go(pane(), NO_KEYS, Drop::Move), into(Drop::Move, "/b"));
        assert_eq!(let_go(pane(), CTRL, Drop::Move), into(Drop::Copy, "/b"));
        assert_eq!(let_go(Target::Bookmarks, NO_KEYS, Drop::Move), Ok(Does::Bookmark));
    }

    #[test]
    fn what_is_told_and_said() {
        let home = Path::new("/home/me");
        let said = |does: Does, dragged: &[&str]| does.says(&paths(dragged), home);
        let into = |drop: Drop, to: &str| Does::Into(drop, to.into(), None);
        assert_eq!(said(into(Drop::Move, "/b"), &["/a/f", "/a/g", "/a/h"]), "Moving 3 items to “b”");
        assert_eq!(said(into(Drop::Copy, "/home/me"), &["/a/f"]), "Copying “f” to “Home”");
        assert_eq!(said(into(Drop::Link, "/b"), &["/a/f"]), "Linking “f” in “b”");
        assert_eq!(said(Does::Ask("/b".into()), &["/a/f", "/a/g"]), "Dropping 2 items into “b”…");
        assert_eq!(said(Does::Trash, &["/a/f", "/a/g"]), "Moving 2 items to Trash");
        assert_eq!(said(Does::Bookmark, &["/a/d"]), "Adding “d” to Bookmarks");
        assert_eq!(said(Does::Restore("/b".into()), &["/t/files/f"]), "Restoring “f” to “b”");
        let all = || [into(Drop::Copy, "/b"), into(Drop::Move, "/b"), into(Drop::Link, "/b"), Does::Ask("/b".into()), Does::Trash, Does::Bookmark, Does::Restore("/b".into())];
        assert_eq!(all().map(|does| does.told()), [DndAction::Copy, DndAction::Move, DndAction::Copy, DndAction::Move, DndAction::Move, DndAction::Copy, DndAction::Move]);
        assert_eq!(all().map(|does| does.agreed()), [Drop::Copy, Drop::Move, Drop::Link, Drop::Move, Drop::Move, Drop::Copy, Drop::Move]);
    }

    #[test]
    fn what_a_drag_out_of_the_trash_restores() {
        let item = |n: u32| Item { info: format!("/t/info/{n}.trashinfo").into(), file: format!("/t/files/{n}").into(), original: format!("/was/in {n}/name {n}").into(), deleted: None, record: None };
        // Those that are dragged, each to the folder under the name it had; and twenty thousand of them at once.
        let trashed: Vec<Item> = (0..20_000).map(item).collect();
        let dragged: Vec<PathBuf> = trashed.iter().skip(1).map(|item| item.file.clone()).chain(["/t/files/other".into()]).collect();
        let begun = std::time::Instant::now();
        let items = restored(&trashed, &dragged, Path::new("/to"));
        assert_eq!((items.len(), &items[0]), (19_999, &Item { original: "/to/name 1".into(), ..item(1) }));
        assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
    }

    #[test]
    fn the_folder_of_what_is_dragged() {
        assert_eq!(folder_of(&paths(&["/a/f", "/a/g"])), Some("/a".into()));
        assert_eq!(folder_of(&paths(&["/a/f", "/b/g"])), None, "of several: a copy, wherever it goes");
        assert_eq!(folder_of(&[]), None);
        assert_eq!(folder_of(&paths(&["/"])), None);
    }
}
