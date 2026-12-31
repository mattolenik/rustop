//! Drags in the window: what is dragged out of it, where things can be dropped in it, and what a drop there
//! does. `dnd` speaks to the compositor; the views say where their targets are while a drag is over the window.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use eframe::egui::{self, Id, Pos2, Rect, Stroke, StrokeKind};
use rustop_common::cur;

use super::act::counted;
use super::jobs::shown;
use super::sheets::{Confirm, Then};
use super::{App, title};
use crate::cmd::Cmd;
use crate::dnd::{self, Dnd, DndAction, Drop, DropId, Event};
use crate::ops::{self, Op};
use crate::place::Place;
use crate::worker::{Edit, Landing, Req};

/// How far a press on an item moves before it is a drag, in points.
const START: f32 = 6.0;
/// How long a drag is held over a folder or a tab before that opens, in seconds.
const HOLD: f64 = 0.7;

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
}

impl Target {
    /// The folder a drop on it goes into.
    fn folder(&self) -> Option<&Path> {
        match self {
            Target::Item(_, folder) | Target::Crumb(folder) | Target::Place(folder) | Target::Pane(folder) => Some(folder),
            Target::Tab(_, folder) => folder.as_deref(),
            Target::Trash | Target::Bookmarks => None,
        }
    }
}

/// What a drop does.
#[derive(Clone, Debug, PartialEq)]
enum Does {
    Into(Drop, PathBuf),
    Trash,
    Bookmark,
}

impl Does {
    /// What the source is told of it. A bookmark leaves the folder where it is, as a copy does.
    fn told(&self) -> DndAction {
        match self {
            Does::Into(drop, _) => drop.told(),
            Does::Trash => DndAction::Move,
            Does::Bookmark => DndAction::Copy,
        }
    }

    /// For the status row, while the drag is held there.
    fn says(&self, paths: &[PathBuf], home: &Path) -> String {
        let what = counted(paths);
        let name = |folder: &Path| title(&Place::Folder(folder.into()), home);
        match self {
            Does::Into(Drop::Copy, to) => format!("Copying {what} to “{}”", name(to)),
            Does::Into(Drop::Move, to) => format!("Moving {what} to “{}”", name(to)),
            Does::Into(Drop::Link, to) => format!("Linking {what} in “{}”", name(to)),
            Does::Trash => format!("Moving {what} to Trash"),
            Does::Bookmark => format!("Adding {what} to Bookmarks"),
        }
    }
}

/// What a drop of `paths` on a target does, with these keys held, from a source that allows `actions`; or why it
/// does nothing, where that is worth saying.
fn judge(target: &Target, paths: &[PathBuf], from_trash: bool, (ctrl, shift): (bool, bool), actions: DndAction, met: Landing) -> Result<Does, Option<String>> {
    let to = match target {
        // What is there already is not moved there; and to the source it is a move.
        Target::Trash => return if actions.contains(DndAction::Move) && !from_trash { Ok(Does::Trash) } else { Err(None) },
        Target::Bookmarks => return Ok(Does::Bookmark),
        target => target.folder().ok_or(None)?,
    };
    // Not into itself, nor into anything inside it.
    if paths.iter().any(|path| to.starts_with(path)) {
        return Err(None);
    }
    if !met.writable {
        return Err(Some(format!("Nothing can be put into “{}”: it can't be written to", shown(to))));
    }
    // What is in the Trash is only ever moved out of it.
    let wanted = if from_trash { Drop::Move } else { dnd::action(met.same_fs, ctrl, shift) };
    let drop = wanted.within(actions).ok_or(None)?;
    // It is there already.
    if drop == Drop::Move && paths.iter().all(|path| path.parent() == Some(to)) {
        return Err(None);
    }
    Ok(Does::Into(drop, to.to_owned()))
}

/// The folder that all of these are in: the first one's, unless another is elsewhere, as what a search found can be.
fn folder_of(paths: &[PathBuf]) -> Option<PathBuf> {
    let folder = paths.first()?.parent()?;
    paths.iter().all(|path| path.parent() == Some(folder)).then(|| folder.to_owned())
}

/// A drag that began in this window.
struct Own {
    paths: Vec<PathBuf>,
    /// The keys held as it began: none is seen again until it is let go.
    keys: (bool, bool),
    from_trash: bool,
}

/// A drag that is over the window.
struct Over {
    pos: Pos2,
    own: bool,
    files: bool,
    actions: DndAction,
    /// Which files it has, once its source has said.
    paths: Option<Vec<PathBuf>>,
}

/// What was let go over the window, until it is known what it meets where it landed.
struct Dropped {
    id: DropId,
    target: Target,
    paths: Vec<PathBuf>,
    from_trash: bool,
    keys: (bool, bool),
    actions: DndAction,
}

#[derive(Default)]
pub struct Drags {
    /// None where the display is not Wayland's: then nothing drags.
    pub dnd: Option<Dnd>,
    own: Option<Own>,
    over: Option<Over>,
    /// What the compositor was last told a drop would do.
    answered: Option<Option<DndAction>>,
    /// What can open that the drag is held over, and since when by egui's clock; None once it has opened.
    held: Option<(Target, Option<f64>)>,
    /// What a drop from one folder into another meets, as far as the worker has said, for as long as the drag lasts.
    landings: HashMap<(Option<PathBuf>, PathBuf), Option<Landing>>,
    waiting: Option<Dropped>,
    /// What the status row says while a drag is held over something.
    pub says: Option<String>,
}

impl Drags {
    /// Nothing is asked of the worker that it has not answered, and no drop waits for it.
    #[cfg(test)]
    pub(super) fn settled(&self) -> bool {
        self.waiting.is_none() && self.landings.values().all(Option::is_some)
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

/// The items that are being dragged out of this window: for the views, which draw them faint.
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
        let keys = if from_trash { (false, true) } else { self.ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift)) };
        if self.drags.dnd.as_mut().is_some_and(|dnd| dnd.start(&paths, keys.0, keys.1)) {
            self.ctx.data_mut(|d| d.insert_temp(dragged_id(), Arc::new(paths.iter().cloned().collect::<HashSet<_>>())));
            self.drags.own = Some(Own { paths, keys, from_trash });
            self.ctx.request_repaint();
        }
    }

    /// Once a frame, before anything is drawn: what the compositor said of drags since the last.
    pub(super) fn drags_begin(&mut self) {
        while let Some(event) = self.drags.dnd.as_mut().and_then(Dnd::poll) {
            match event {
                Event::Over { pos, own, files, actions } => {
                    let paths = self.drags.over.take().and_then(|over| over.paths);
                    self.drags.over = Some(Over { pos, own, files, actions, paths });
                }
                Event::Files(paths) => {
                    if let Some(over) = &mut self.drags.over {
                        over.paths = Some(paths);
                    }
                }
                Event::Left => self.drag_left(),
                Event::Dropped { id, pos, paths, own, ctrl, shift, actions } => {
                    self.dropped(id, pos, paths, own, (ctrl, shift), actions);
                    self.drag_left();
                }
                Event::Ended => {
                    self.drags.own = None;
                    self.ctx.data_mut(|d| d.remove_temp::<Arc<HashSet<PathBuf>>>(dragged_id()));
                }
            }
        }
        // The views say where their targets are only while there is a drag to drop on them.
        self.ctx.data_mut(|d| match self.drags.over {
            Some(_) => drop(d.insert_temp(spots_id(), Spots::default())),
            None => drop(d.remove_temp::<Spots>(spots_id())),
        });
    }

    fn drag_left(&mut self) {
        let drags = &mut self.drags;
        (drags.over, drags.answered, drags.held, drags.says) = (None, None, None, None);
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
        if let Some(let_go) = self.drags.waiting.take_if(|let_go| let_go.target.folder() == Some(to.as_path()) && folder_of(&let_go.paths) == from) {
            self.land(let_go, met);
        }
        if let Some(known) = self.drags.landings.get_mut(&(from, to)) {
            *known = Some(met);
        }
    }

    /// Once a frame, when it is drawn: what a drop would do where the drag is now is said to the compositor and in the
    /// status row, and its target is outlined. Held over a folder or a tab for a moment, the drag opens it.
    pub(super) fn drags_end(&mut self) {
        let Some(Over { pos, own, files, actions, paths: theirs }) = &self.drags.over else { return };
        let (pos, own, files, actions, theirs) = (*pos, *own, *files, *actions, theirs.clone());
        let theirs_unknown = theirs.is_none();
        let spot = self.spot_at(pos).filter(|_| files);
        let hold = spot.as_ref().map(|(_, target)| target).filter(|target| match target {
            Target::Item(..) => true,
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

        let ours = self.drags.own.as_ref().filter(|_| own);
        let (paths, from_trash, keys) = match (ours, theirs) {
            (Some(own), _) => (own.paths.clone(), own.from_trash, own.keys),
            (None, Some(theirs)) => (theirs, false, (false, false)),
            (None, None) => (Vec::new(), false, (false, false)),
        };
        let verdict = match &spot {
            None => Err(None),
            // For a moment it is not known which files another program drags, and then what they would meet in a
            // folder: until it is, what was answered before stands. A drop in that moment waits for the worker.
            Some(_) if paths.is_empty() && theirs_unknown => return,
            Some((_, target)) => {
                let met = match target.folder().map(Path::to_owned) {
                    Some(to) => match self.landing(folder_of(&paths), &to) {
                        Some(met) => met,
                        None => return,
                    },
                    None => Landing { same_fs: false, writable: true },
                };
                judge(target, &paths, from_trash, keys, actions, met)
            }
        };
        let answer = verdict.as_ref().ok().map(Does::told);
        if self.drags.answered != Some(answer) {
            self.drags.answered = Some(answer);
            if let Some(dnd) = &mut self.drags.dnd {
                dnd.accept(answer);
            }
        }
        let says = match &verdict {
            Ok(does) => Some(does.says(&paths, &self.roots.home)),
            Err(why) => why.clone(),
        };
        if says != self.drags.says {
            self.drags.says = says;
            self.ctx.request_repaint(); // the status row was drawn before
        }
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

    /// Something was let go over the window.
    fn dropped(&mut self, id: DropId, pos: Pos2, paths: Vec<PathBuf>, own: bool, keys: (bool, bool), actions: DndAction) {
        let Some(target) = self.target_at(pos) else { return self.finish_drop(id, None) };
        let from_trash = own && self.drags.own.as_ref().is_some_and(|own| own.from_trash);
        let to = target.folder().map(Path::to_owned);
        let let_go = Dropped { id, target, paths, from_trash, keys, actions };
        match to {
            None => self.land(let_go, Landing { same_fs: false, writable: true }),
            Some(to) => match self.landing(folder_of(&let_go.paths), &to) {
                Some(met) => self.land(let_go, met),
                // shortcut: a drop into a folder on a mount that does not answer waits for ever, and the program
                // it came from with it; give it up after a time if such a mount is ever dropped on.
                None => {
                    if let Some(earlier) = self.drags.waiting.replace(let_go) {
                        self.finish_drop(earlier.id, None);
                    }
                }
            },
        }
    }

    /// Does what a drop is for, as a job like any command's, and says so to its source.
    fn land(&mut self, let_go: Dropped, met: Landing) {
        let Dropped { id, target, paths, from_trash, keys, actions } = let_go;
        let does = match judge(&target, &paths, from_trash, keys, actions, met) {
            Ok(does) => does,
            Err(why) => {
                self.finish_drop(id, None);
                return why.into_iter().for_each(|why| self.say(why));
            }
        };
        self.finish_drop(id, Some(does.told()));
        match does {
            Does::Into(how, to) => {
                let pairs = ops::into(&paths, &to);
                self.start(match how {
                    Drop::Copy => Op::Copy(pairs),
                    Drop::Move => Op::Move(pairs),
                    Drop::Link => Op::Link(pairs),
                });
            }
            // Asked first if the command is.
            Does::Trash if self.settings.confirm_trash => {
                let title = format!("Move {} to Trash?", counted(&paths));
                self.confirm(Confirm { title, detail: "", no: "Cancel", yes: "Move to Trash", enter_is_yes: true, then: Then::Start(Op::Trash(paths)) });
            }
            Does::Trash => drop(self.start(Op::Trash(paths))),
            Does::Bookmark => self.ask(Req::Bookmarks(Edit::AddFolders(paths))),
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
    const NO_KEYS: (bool, bool) = (false, false);

    fn paths(all: &[&str]) -> Vec<PathBuf> {
        all.iter().map(PathBuf::from).collect()
    }

    fn into(drop: Drop, to: &str) -> Result<Does, Option<String>> {
        Ok(Does::Into(drop, to.into()))
    }

    #[test]
    fn what_a_drop_does() {
        let dragged = paths(&["/a/f", "/a/d"]);
        let on = |target: Target, keys, actions, met| judge(&target, &dragged, false, keys, actions, met);
        // Whatever kind of target a folder is: a move on its own file system, a copy onto another.
        for target in [Target::Item(1, "/b".into()), Target::Crumb("/b".into()), Target::Place("/b".into()), Target::Tab(2, Some("/b".into())), Target::Pane("/b".into())] {
            assert_eq!(on(target.clone(), NO_KEYS, ALL, HERE), into(Drop::Move, "/b"), "{target:?}");
            assert_eq!(on(target, NO_KEYS, ALL, AWAY), into(Drop::Copy, "/b"));
        }
        let pane = || Target::Pane("/b".into());
        assert_eq!(on(pane(), (true, false), ALL, HERE), into(Drop::Copy, "/b"));
        assert_eq!(on(pane(), (false, true), ALL, AWAY), into(Drop::Move, "/b"));
        assert_eq!(on(pane(), (true, true), ALL, HERE), into(Drop::Link, "/b"));
        // Only what the source allows: its files are not moved away if it said they are to be copied.
        assert_eq!(on(pane(), NO_KEYS, DndAction::Copy, HERE), into(Drop::Copy, "/b"));
        assert_eq!(on(pane(), (true, false), DndAction::Move, HERE), into(Drop::Move, "/b"));
        assert_eq!(on(pane(), NO_KEYS, DndAction::empty(), HERE), Err(None));

        // Where they are already a move does nothing, and a copy makes copies.
        assert_eq!(on(Target::Pane("/a".into()), NO_KEYS, ALL, HERE), Err(None));
        assert_eq!(on(Target::Pane("/a".into()), (true, false), ALL, HERE), into(Drop::Copy, "/a"));
        // Not into a folder that is dragged, nor into one inside it; a name that only begins like it is another.
        for inside in ["/a/d", "/a/d/deep/er"] {
            assert_eq!(on(Target::Item(1, inside.into()), (true, false), ALL, HERE), Err(None), "{inside}");
        }
        assert_eq!(on(Target::Item(1, "/a/dd".into()), NO_KEYS, ALL, HERE), into(Drop::Move, "/a/dd"));
        // Where nothing can be written, which is said.
        let read_only = on(Target::Place("/b\nc".into()), NO_KEYS, ALL, Landing { same_fs: true, writable: false });
        assert_eq!(read_only, Err(Some("Nothing can be put into “b c”: it can't be written to".into())));
        // A tab that shows no folder takes nothing.
        assert_eq!(on(Target::Tab(1, None), NO_KEYS, ALL, HERE), Err(None));

        // The Trash takes what may be moved, whatever keys are held; the bookmarks take anything.
        assert_eq!(on(Target::Trash, (true, true), ALL, AWAY), Ok(Does::Trash));
        assert_eq!(on(Target::Trash, NO_KEYS, DndAction::Copy, HERE), Err(None));
        assert_eq!(on(Target::Bookmarks, NO_KEYS, DndAction::Copy, HERE), Ok(Does::Bookmark));

        // Out of the Trash things are moved, whatever the keys and the disk; and not into it again.
        let trashed = paths(&["/t/files/f"]);
        assert_eq!(judge(&pane(), &trashed, true, (true, false), ALL, AWAY), into(Drop::Move, "/b"));
        assert_eq!(judge(&Target::Trash, &trashed, true, NO_KEYS, ALL, HERE), Err(None));

    }

    #[test]
    fn what_is_told_and_said() {
        let home = Path::new("/home/me");
        let said = |does: Does, dragged: &[&str]| does.says(&paths(dragged), home);
        assert_eq!(said(Does::Into(Drop::Move, "/b".into()), &["/a/f", "/a/g", "/a/h"]), "Moving 3 items to “b”");
        assert_eq!(said(Does::Into(Drop::Copy, "/home/me".into()), &["/a/f"]), "Copying “f” to “Home”");
        assert_eq!(said(Does::Into(Drop::Link, "/b".into()), &["/a/f"]), "Linking “f” in “b”");
        assert_eq!(said(Does::Trash, &["/a/f", "/a/g"]), "Moving 2 items to Trash");
        assert_eq!(said(Does::Bookmark, &["/a/d"]), "Adding “d” to Bookmarks");
        let told = [Does::Into(Drop::Copy, "/b".into()), Does::Into(Drop::Move, "/b".into()), Does::Into(Drop::Link, "/b".into()), Does::Trash, Does::Bookmark].map(|does| does.told());
        assert_eq!(told, [DndAction::Copy, DndAction::Move, DndAction::Copy, DndAction::Move, DndAction::Copy]);
    }

    #[test]
    fn the_folder_of_what_is_dragged() {
        assert_eq!(folder_of(&paths(&["/a/f", "/a/g"])), Some("/a".into()));
        assert_eq!(folder_of(&paths(&["/a/f", "/b/g"])), None, "of several: a copy, wherever it goes");
        assert_eq!(folder_of(&[]), None);
        assert_eq!(folder_of(&paths(&["/"])), None);
    }
}
