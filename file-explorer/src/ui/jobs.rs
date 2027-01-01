//! The operations in the window: starting one, what its end does, undo and redo, and the strip above
//! the status row, a row a job. The commands that start them are in `act`.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, Sense, ViewportCommand, pos2, vec2};
use rustop_common::dialog::files::{arrow, bytes_text};
use rustop_common::dialog::progress;
use rustop_common::{MARGIN, cur};

use super::App;
use super::sheets::{Confirm, Then};
use crate::names;
pub use crate::names::shown;
use crate::pane::last_choice;
use crate::ops::{self, Answer, Done, Env, Job, Op, Progress, Question};
use crate::place::Place;
use crate::portal::worth_notifying;
use crate::trash;
use crate::worker::Req;

/// What the question before closing says under its title: by this it is known as that question.
pub(super) const STOPPED: &str = "Stopped, each leaves what it has done so far.";
/// So many operations can be undone, and as many done again.
const KEPT: usize = 50;
/// How often the strip is drawn again while a job runs.
const EVERY: Duration = Duration::from_millis(250);
/// A job that is done sooner than this never has a row: a rename would make the strip flash.
const SOON: Duration = Duration::from_millis(300);
/// What the speed is taken over.
const SPEED_OVER: Duration = Duration::from_secs(3);
/// A job's row; under one that ended, a line for each thing left out, so many in view at once.
const ROW: f32 = 34.0;
const LINE: f32 = 20.0;
const LINES: usize = 3;
/// Under the last of those lines.
const UNDER: f32 = 4.0;
/// The bar's width: a part of the row's, within these.
const BAR: std::ops::RangeInclusive<f32> = 60.0..=160.0;
const TEXT: f32 = 12.0;

/// Whose a job is: the user's own, or what undoes or does again one of those.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Whose {
    New,
    Undo,
    Redo,
}

/// A job in the strip.
pub struct Row {
    pub(super) job: Job,
    whose: Whose,
    /// What is said of it once it is done: "Copied 3 items"; and if none of it was: "Nothing was copied".
    past: String,
    undone: String,
    /// Why it did that and not something else, said after it.
    pub(super) why: String,
    /// It moves things to the Trash, which an undo says if it could not.
    trashes: bool,
    /// It puts things at a place, so with nothing there it did nothing.
    makes: bool,
    /// One for each thing it was given, so what it made can be counted against those: not an archive, or what was in one.
    each: bool,
    /// It does one thing to each of a list, and says to how many (`Done::did`).
    counts: bool,
    /// What it makes is put into rename: New folder and New file.
    pub(super) rename: bool,
    /// The folder it makes that in.
    pub(super) makes_in: Option<PathBuf>,
    pub(super) started: Instant,
    /// When it had how many bytes, over the last three seconds.
    samples: VecDeque<(Instant, u64)>,
    /// How it ended, if with anything left out or refused: it stays to say so, until dismissed.
    ended: Option<Ended>,
    /// Of an undo or a redo: the operation itself and where it was on its stack, to which it goes back if it is
    /// given up before it did anything.
    again: Option<(Op, usize)>,
    /// A new operation began while this one ran: what would do an undo again is no longer kept.
    outdated: bool,
    /// It moves what was cut, which is these: when it ends, the clipboard is left with those still in their place.
    pub(super) cut: Option<Vec<PathBuf>>,
    /// What it does: what may not begin while it runs is told by that, and at its end what it took from its place.
    op: Op,
    /// These go into the folder it makes, as another job.
    pub(super) fill: Vec<PathBuf>,
    /// The folder it fills, whose name is typed once it has ended.
    pub(super) filled: Option<PathBuf>,
    /// The name of the folder it puts things into, for the notification.
    into: Option<String>,
    /// The last choice that was made in a pane as it began: what it makes is selected only where none was since.
    pub(super) choice: u64,
}

struct Ended {
    refused: Option<String>,
    skipped: Vec<(PathBuf, String)>,
    /// What it did, said as done: `done_title`.
    title: String,
}

/// What a job that has ended with things left out is called in its row: what it did, in the past, and of so many
/// things how many, where it put fewer at their place than it was given ("Copied 0 of 4 items").
fn done_title(past: &str, makes: bool, made: usize) -> String {
    let made = names::count(made as u64);
    // "Copied 4 items": what it did, and to how many.
    match past.split_once(' ').and_then(|(did, what)| Some((did, what.strip_suffix(" items")?))) {
        Some((did, of)) if makes && made != of => format!("{did} {made} of {of} items"),
        None if makes && made == "0" => format!("Nothing was {}", past.split(' ').next().unwrap_or_default().to_lowercase()),
        _ => past.into(),
    }
}

/// What it did, and under which name the one thing is there, if that is not the name it had: what it was called with
/// "Keep both", a duplicate's, a link's.
fn past(row: &Row, done: &Done) -> String {
    let named = match (&done.made[..], row.op.one()) {
        // (A rename says the name that was asked for.)
        ([made], Some(was)) if made.file_name() != Some(was) && !row.past.ends_with(&format!("to “{}”", shown(made))) => format!(" as “{}”", shown(made)),
        _ => String::new(),
    };
    let why = if row.why.is_empty() { String::new() } else { format!(", {}", row.why) };
    format!("{}{named}{why}", row.past)
}

/// What the row of a job that ended with things left out calls it. None of it done is never called done: as the
/// status row has it (`news`).
fn ended_title(row: &Row, done: &Done) -> String {
    if done.cancelled {
        return format!("{} was cancelled", row.job.title);
    }
    if row.counts && done.did == done.deleted || row.makes && !row.each && done.made.is_empty() {
        return row.undone.clone();
    }
    done_title(&past(row, done), row.each, done.made.len())
}

/// A line of what a job left out: "“a.txt”: permission denied".
pub(super) fn left_out(path: &Path, why: &str) -> String {
    format!("“{}”: {}", shown(path), names::reason(why))
}

/// Where each thing of a rename of several went, from what undoes that: one that went through a temporary name is one.
// shortcut: something renamed together with the folder it is in is looked for in the folder's old place, so a search's results lose it until Reload; put the folder's new name into its path if that is met.
fn went(back: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut first: HashMap<&PathBuf, &PathBuf> = HashMap::new(); // by where it is now, where it was at first
    for (now, was) in back.iter().rev() {
        let at_first = first.remove(was).unwrap_or(was);
        first.insert(now, at_first);
    }
    first.into_iter().map(|(now, was)| (was.clone(), Some(now.clone()))).collect()
}

impl App {
    /// Runs `op` as a job. The answer is the job's id.
    pub(super) fn start(&mut self, op: Op) -> u64 {
        self.begin(op, Whose::New)
    }

    fn begin(&mut self, op: Op, whose: Whose) -> u64 {
        // None begins while the window waits for the others to stop: it would hold the window, and nobody would
        // see what it asks. 0 is no job's id.
        if self.closing {
            return 0;
        }
        // Here every job begins, also one whose question was answered long after it was asked.
        if let Some(why) = self.must_wait(&op) {
            self.say(why);
            return 0;
        }
        if whose == Whose::New {
            self.redo.clear();
            // Nor does an undo that still runs put anything there when it ends.
            self.jobs.iter_mut().for_each(|row| row.outdated = true);
        }
        let was_at = if whose == Whose::Undo { self.undo.len() } else { self.redo.len() };
        let again = (whose != Whose::New).then(|| (op.clone(), was_at));
        let ctx = self.ctx.clone();
        // The trashes are looked up for each job: what is mounted changes.
        let env = Env { trash: trash::Roots::of(&self.roots) };
        let row = Row::of(op, whose, again, |op| ops::start(op, env, move || ctx.request_repaint()));
        let id = row.job.id;
        self.jobs.push(row);
        id
    }

    /// Why `op` may not begin yet: nothing is deleted for good that a running job, paused or asking too, still takes
    /// elsewhere, nor is anything taken from under one that deletes it.
    // shortcut: by the paths alone, so one thing reached by two paths is not known for it, nor what another window deletes outside the Trash (there see `trash::busy`); compare inodes on the job's thread if that is ever met.
    pub(super) fn must_wait(&self, op: &Op) -> Option<String> {
        let holds = trash::holds(&self.trash_home);
        self.jobs.iter().filter(|row| row.ended.is_none()).find_map(|row| op.waits_for(&row.op, &row.job.title, &holds))
    }

    /// How many jobs have not ended.
    pub(super) fn running(&self) -> usize {
        self.jobs.iter().filter(|row| row.ended.is_none()).count()
    }

    pub(super) fn undo(&mut self) {
        self.again(Whose::Undo);
    }

    pub(super) fn redo(&mut self) {
        self.again(Whose::Redo);
    }

    /// Runs what undoes the last operation, or what does the last one undone again.
    fn again(&mut self, whose: Whose) {
        // One at a time: the next may need what this one is still putting back.
        if self.jobs.iter().any(|row| row.ended.is_none() && row.whose != Whose::New) {
            return self.say("Still busy with the last one".into());
        }
        // Nothing begins while the window waits to close: the operation stays where it is.
        if self.closing {
            return;
        }
        // What has to wait stays where it is, too.
        let next = if whose == Whose::Undo { self.undo.last() } else { self.redo.last() };
        if let Some(why) = next.and_then(|op| self.must_wait(op)) {
            return self.say(why);
        }
        let (stack, nothing) = if whose == Whose::Undo { (&mut self.undo, "Nothing to undo") } else { (&mut self.redo, "Nothing to redo") };
        match stack.pop() {
            Some(op) => drop(self.begin(op, whose)),
            None => self.say(nothing.into()),
        }
    }

    /// The window is to close while jobs run: asks whether to stop them.
    pub(super) fn stop_first(&mut self) {
        // Asked already, it is the one question still.
        if self.asks_to_close() {
            return;
        }
        match self.sheet {
            None => self.confirm(self.stop_question()),
            // A sheet that is open stays, under this question: a name half typed in it is not lost to "Keep working".
            Some(_) => self.close_over(),
        }
    }

    /// Whether to stop the jobs and close, with how many there are now.
    pub(super) fn stop_question(&self) -> Confirm {
        let title = match self.running() {
            1 => "1 operation is still running".into(),
            n => format!("{} operations are still running", names::count(n as u64)),
        };
        Confirm { title, detail: STOPPED, no: "Keep working", yes: "Stop them and close", enter_is_yes: false, then: Then::Close }
    }

    /// Stops every job; the window closes once they have ended, each having cleared up after itself.
    pub(super) fn stop_and_close(&mut self) {
        self.closing = true;
        self.jobs.iter().for_each(|row| row.job.cancel());
        self.ctx.request_repaint();
    }

    /// Also while the window is hidden. Does what the end of each job that has ended is to do. Sleep is held off while any runs.
    pub(super) fn jobs_end(&mut self, ctx: &egui::Context) {
        let ended: Vec<(u64, Done)> = self.jobs.iter_mut().filter(|row| row.ended.is_none()).filter_map(|row| Some((row.job.id, row.job.take_done()?))).collect();
        // Of a hidden window only the viewport is as it is now.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(i.focused));
        ended.into_iter().for_each(|(id, done)| self.finished(id, done, focused));
        let busy = self.running() > 0;
        self.session.keep_awake(busy);
        // Closed by sway while jobs run: asked first, once the window is seen. Asked to close again while they are being
        // stopped, it closes.
        let asked = ctx.input(|i| i.viewport().close_requested());
        if asked && busy && !self.closing {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.close_asked = true;
        }
        // Closed while it was hidden, it goes if by now they have ended with nothing to say.
        let goes = !busy && (self.closing || self.close_asked && self.jobs.is_empty());
        if goes {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.refuse(goes || asked && !busy);
    }

    /// Once a frame, before anything is drawn: what the jobs have to say, and what the window is asked.
    pub(super) fn jobs_frame(&mut self, ui: &egui::Ui) {
        let (now, mut moving) = (Instant::now(), false);
        self.jobs_end(ui.ctx());
        if std::mem::take(&mut self.close_asked) && self.running() > 0 {
            self.stop_first();
        }
        for row in self.jobs.iter_mut().filter(|row| row.ended.is_none()) {
            let asks = row.job.question();
            // An undo never deletes: what cannot go to a Trash stays where it is, and that is said at the end.
            if row.whose != Whose::New && matches!(asks, Some(Question::NoTrash { .. })) {
                row.job.answer(Answer::Skip, true);
            }
            // Waiting, it wakes the window itself when that is over.
            if row.job.paused() || asks.is_some() {
                row.samples.clear();
                continue;
            }
            moving = true;
            if row.samples.back().is_none_or(|(at, _)| now.duration_since(*at) >= EVERY / 2) {
                row.samples.push_back((now, row.job.progress().bytes));
            }
            while row.samples.front().is_some_and(|(at, _)| now.duration_since(*at) > SPEED_OVER) {
                row.samples.pop_front();
            }
        }
        if moving {
            ui.ctx().request_repaint_after(EVERY);
        }
        self.rename_made();
        // The templates are read as a menu opens, which may be the one that lists them; and whether there is something to paste.
        let menus = egui::Popup::is_any_open(ui.ctx());
        if !std::mem::replace(&mut self.menus, menus) && menus {
            self.ask(Req::Templates);
            self.ask(Req::Clipboard);
        }
    }

    /// A job has ended: what it made is selected, what undoes it is kept, and the status row says what happened.
    fn finished(&mut self, id: u64, mut done: Done, focused: bool) {
        let Some(i) = self.jobs.iter().position(|row| row.job.id == id) else { return };
        // What it made is selected in every pane that shows the folder it is in, in a column of one too: beside the
        // column with the focus it is what has the focus there, for when that is gone into. Not where the user has
        // chosen something since the job began: the next key is for that.
        let mut folders: Vec<&Path> = done.made.iter().filter_map(|path| path.parent()).collect();
        folders.dedup();
        // Not under Quick Look, which shows what is selected, and is to go on showing that.
        let looked_into = self.quick.as_ref().map(|_| self.tabs.pane().id());
        let since = self.jobs[i].choice;
        for pane in self.tabs.panes_mut().filter(|pane| Some(pane.id()) != looked_into) {
            for folder in &folders {
                if let Some(column) = pane.column(&Place::Folder(folder.to_path_buf())).filter(|column| column.choice() <= since) {
                    let here: Vec<PathBuf> = done.made.iter().filter(|path| path.parent() == Some(folder)).cloned().collect();
                    column.select_paths(&here);
                }
            }
        }
        // A search and Recent are watched by nothing: what became of the things it took from their places, or put
        // back there, is looked at for them. Where a move really put each is in what undoes it.
        if self.tabs.panes_mut().any(|pane| matches!(pane.place(), Place::Search { .. } | Place::Recent)) {
            let mut touched = self.jobs[i].op.takes();
            if let Some(Op::Rename(back)) = &done.inverse {
                // What it made can have the path that another had: it is told of only as what went there.
                touched.extend(went(back));
            } else {
                if let Some(Op::Move(back) | Op::MoveBack { pairs: back, .. }) = &done.inverse {
                    touched.extend(back.iter().map(|(now, was)| (was.clone(), Some(now.clone()))));
                }
                touched.extend(done.made.iter().map(|path| (path.clone(), None)));
            }
            self.ask(Req::Became(touched));
        }
        let row = &mut self.jobs[i];
        // Cancelled or refused before it did anything, an undo is still to be undone, and a redo to be done again. Not
        // one of which all was skipped: that gives it up, and it would be in the way of every undo before it.
        let nothing = done.inverse.is_none() && done.made.is_empty() && done.replaced == 0;
        let given_up = (done.cancelled || done.refused.is_some()) && nothing;
        let news = news(row, &done, given_up);
        if worth_notifying(row.started.elapsed(), focused)
            && !done.cancelled
            && let Some(news) = &news
        {
            // "Copied 230 items to Backup"; or what it was, and how it failed.
            let whole = done.refused.is_none() && done.stopped.is_none() && done.skipped.is_empty();
            let (title, text) = match &row.into {
                _ if !whole => (row.job.title.clone(), news.clone()),
                Some(into) => (format!("{news} to “{into}”"), String::new()),
                None => (news.clone(), String::new()),
            };
            // Another window of the program counts its jobs too.
            self.session.tell(format!("job-{}-{id}", std::process::id()), title, text);
        }
        let (fill, filled) = (std::mem::take(&mut row.fill), row.filled.take());
        let mut into = None;
        if row.rename && let [made] = &done.made[..] {
            if !fill.is_empty() {
                into = Some(made.clone());
            } else if self.keys.to_be_named(id, made) {
                self.to_rename = Some((made.clone(), Instant::now()));
            }
        }
        // Filled, or as far as it was: its name comes last, since what is on its way into it goes by the name it has.
        if let Some(folder) = filled.filter(|folder| self.keys.to_be_named(id, folder)) {
            self.to_rename = Some((folder, Instant::now()));
        }
        // Of a rename of several the part that was not come to stays where the whole of it was.
        let stranded = done.stopped.as_ref().is_some_and(|stopped| stopped.stranded.is_some());
        if done.stopped.is_some() {
            done.refused = (done.refused.is_some() || stranded).then(|| news.clone().unwrap_or_default());
        }
        let rest = done.stopped.take().map(|stopped| stopped.rest);
        let back = row.again.take().and_then(|(op, at)| Some((if given_up { op } else { rest? }, at)));
        // A window that is closing stays, to say what a file is called now.
        self.closing &= !stranded;
        let cut = row.cut.take();
        let (whose, outdated) = (row.whose, row.outdated);
        let inverse = done.inverse.take();
        // The status row offers to undo what the user just did.
        let undoable = whose == Whose::New && inverse.is_some();
        // An undo's own inverse does it again, and the other way round. Given up, it goes back where it was on its
        // own stack: under whatever was done since, which is to be undone before it.
        let (own, other) = if whose == Whose::Undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        // Nothing is to be done again once a new operation has begun.
        if whose != Whose::Undo || !outdated {
            other.extend(inverse);
        }
        if let Some((op, at)) = back.filter(|_| whose == Whose::Undo || !outdated) {
            own.insert(at.min(own.len()), op);
        }
        for (whose, stack) in [(Whose::Undo, &mut self.undo), (Whose::Redo, &mut self.redo)] {
            if stack.len() > KEPT {
                stack.remove(0);
                // The place that a running one goes back to is one further down with the rest.
                for (_, at) in self.jobs.iter_mut().filter(|row| row.whose == whose).filter_map(|row| row.again.as_mut()) {
                    *at = at.saturating_sub(1);
                }
            }
        }
        if let Some(paths) = cut {
            self.ask(Req::Release(paths));
        }
        // A name that could not be changed is said at its field, which is still there.
        if self.rename_ended(id, &done) {
            self.jobs.remove(i);
        } else {
            if let Some(news) = news {
                self.say(news);
                self.offers_undo = undoable;
            }
            if done.refused.is_some() || !done.skipped.is_empty() {
                let title = ended_title(&self.jobs[i], &done);
                self.jobs[i].ended = Some(Ended { refused: done.refused, skipped: done.skipped, title });
            } else {
                self.jobs.remove(i);
            }
        }
        // What it changed is read again in the tab shown; another tab is when it is shown. Not Recent, which would
        // lose what was renamed: the file that says what was used knows the old name.
        self.list(|pane| *pane.place() != Place::Recent);
        // A volume is fuller or emptier now: the free space of the status row and the devices' bars.
        self.ask(Req::Sidebar);
        self.ask(Req::InTrash);
        // Last: a new job, with the other one's end on the stack before it.
        if let Some(folder) = into {
            let id = self.start(Op::Move(ops::into(&fill, &folder)));
            if let Some(row) = self.jobs.iter_mut().find(|row| row.job.id == id) {
                row.filled = Some(folder);
            }
        }
    }
}

/// What the status row says of a job that ended; nothing of one that did nothing because the user said so.
/// `given_up`: it was cancelled before it did anything.
fn news(row: &Row, done: &Done, given_up: bool) -> Option<String> {
    let who = match row.whose {
        Whose::New => "",
        Whose::Undo => "Undo: ",
        Whose::Redo => "Redo: ",
    };
    // (As every count is written: `names::count`.)
    let count = |n: usize| names::count(n as u64);
    if let Some(stopped) = &done.stopped {
        let (all, left) = (format!("{} of {}", count(stopped.done), count(stopped.of)), count(stopped.of - stopped.done));
        let far = match row.whose {
            Whose::New => format!("{all} were renamed"),
            Whose::Undo => format!("{all} were put back, {left} left to undo"),
            Whose::Redo if row.outdated => format!("{all} were renamed again"),
            Whose::Redo => format!("{all} were renamed again, {left} left to redo"),
        };
        // First, since a narrow window cuts off the end.
        let stranded = stopped.stranded.as_ref().map(|(was, now)| format!("“{}” is now called “{}”. ", shown(was), shown(now))).unwrap_or_default();
        let why = done.refused.clone().unwrap_or_else(|| format!("{} was cancelled", row.job.title));
        return Some(format!("{who}{stranded}{why}. {far}"));
    }
    if let Some(refused) = &done.refused {
        return Some(format!("{who}{refused}"));
    }
    let mut text = match (done.cancelled, row.whose) {
        // shortcut: of an undo stopped half-way, the half that is done can be done again and the other half is
        // forgotten; take what was done out of the operation and keep the rest, if that is ever missed.
        (true, Whose::Undo) if !given_up => "Undo was cancelled part-way: what is left can no longer be undone".into(),
        (true, Whose::Redo) if !given_up => "Redo was cancelled part-way: what is left can no longer be done again".into(),
        (true, _) => format!("{who}{} was cancelled", row.job.title),
        // An undo that could not do all of it says what is left, and why.
        (false, Whose::Undo | Whose::Redo) if !done.skipped.is_empty() => {
            let (path, why) = &done.skipped[0];
            let what = if done.skipped.len() == 1 { format!("“{}”", shown(path)) } else { format!("“{}” and {} more", shown(path), count(done.skipped.len() - 1)) };
            let could_not = if row.trashes { format!("could not move {what} to Trash") } else { format!("left out {what}") };
            return Some(format!("{}{could_not}: {}", who.replace(": ", " "), names::reason(why)));
        }
        (false, _) if row.makes && done.made.is_empty() && done.skipped.is_empty() => return None,
        // None of it was done, which is never said as done: "Nothing was copied", "Nothing was moved to Trash".
        (false, _) if row.makes && done.made.is_empty() || row.counts && done.did == done.deleted => {
            let mut text = format!("{who}{}", row.undone);
            if done.deleted > 0 {
                text += &format!(" · {} deleted for good", count(done.deleted));
            }
            if !done.skipped.is_empty() {
                text += &format!("{} {} left out", if done.deleted > 0 { " ·" } else { ":" }, count(done.skipped.len()));
            }
            return Some(text);
        }
        (false, whose) => match (whose, past(row, done)) {
            (Whose::New, past) => past,
            // What it did, as what was undone: "Undone: moved “a.txt”".
            (whose, past) => format!("{}{}{}", if whose == Whose::Undo { "Undone: " } else { "Redone: " }, past[..1].to_lowercase(), &past[1..]),
        },
    };
    if done.replaced > 0 {
        text += &format!(" · {} replaced, which Undo does not bring back", count(done.replaced));
    }
    // (Of one thing its name is said.)
    if done.kept > 0 && row.op.one().is_none() {
        text += &format!(" · {} kept under another name", count(done.kept));
    }
    // (In the Trash they will be looked for.)
    if done.deleted > 0 {
        text += &format!(" · {} deleted for good", count(done.deleted));
    }
    let in_part = done.skipped.iter().filter(|(_, why)| why == trash::IN_PART).count();
    if in_part > 0 {
        text += &format!(" · {} deleted for good in part", count(in_part));
    }
    if done.skipped.len() > in_part {
        text += &format!(" · {} left out", count(done.skipped.len() - in_part));
    }
    Some(text)
}

/// Bytes a second over what the samples cover; none until they cover a moment, and none while nothing moves.
fn speed(samples: &VecDeque<(Instant, u64)>) -> Option<u64> {
    let ((from, first), (to, last)) = (samples.front()?, samples.back()?);
    let secs = to.duration_since(*from).as_secs_f64();
    (secs >= 0.1 && last > first).then(|| ((last - first) as f64 / secs) as u64)
}

/// "0:41", "12:05", "1:02:03".
fn clock(secs: u64) -> String {
    match secs / 3600 {
        0 => format!("{}:{:02}", secs / 60, secs % 60),
        hours => format!("{hours}:{:02}:{:02}", secs / 60 % 60, secs % 60),
    }
}

/// "14 of 230 · big.iso · 82 MB/s · 0:41 left": which one it is at, its name if `named`, and how fast, or why it
/// `stands` still; the time left only once the things are counted.
fn line(p: &Progress, speed: Option<u64>, stands: Option<&str>, named: bool) -> String {
    let mut parts = Vec::new();
    // It is at the one after those dealt with. A merge can deal with more than were counted.
    match p.files_total {
        Some(total) if total > 1 => parts.push(format!("{} of {}", names::count((p.files + 1).min(total)), names::count(total))),
        None if p.files > 0 => parts.push(format!("{} done", names::count(p.files))),
        _ => {}
    }
    if named && p.current.file_name().is_some() {
        parts.push(shown(&p.current));
    }
    if let Some(why) = stands {
        parts.push(why.into());
    } else if let Some(speed) = speed.filter(|speed| *speed > 0) {
        parts.push(format!("{}/s", bytes_text(speed)));
        // Not of an archive, which has no count of its things: how much of it was read says little of how long
        // unpacking or packing many small files still takes.
        if let (Some(total), Some(_)) = (p.bytes_total, p.files_total) {
            parts.push(format!("{} left", clock(total.saturating_sub(p.bytes) / speed)));
        }
    }
    parts.join(" · ")
}

/// How much of it is done, once that can be said: of the bytes where there are any, else of the things.
fn fraction(p: &Progress) -> Option<f32> {
    match (p.bytes_total, p.files_total) {
        // An archive that is read to its end is not unpacked yet, nor packed: how far that is, is not known.
        (Some(bytes), None) if p.bytes >= bytes => None,
        (Some(bytes), _) if bytes > 0 => Some(p.bytes as f32 / bytes as f32),
        (_, Some(files)) if files > 0 => Some(p.files as f32 / files as f32),
        _ => None,
    }
}

impl Row {
    /// The row of `op`, which `start` runs as a job.
    fn of(op: Op, whose: Whose, again: Option<(Op, usize)>, start: impl FnOnce(Op) -> Job) -> Row {
        let (past, undone, trashes) = (op.past(), op.undone(), matches!(op, Op::Trash(_)));
        let each = matches!(op, Op::Copy(_) | Op::Move(_) | Op::MoveBack { .. } | Op::Link(_) | Op::Restore(_) | Op::CopyOut(_));
        let makes = each || matches!(op, Op::Compress { .. } | Op::Extract { .. });
        let counts = matches!(op, Op::Trash(_) | Op::Delete(_) | Op::DeleteTrashed(_) | Op::EmptyTrash(_) | Op::Chmod(_));
        let into = match &op {
            Op::Copy(pairs) | Op::Move(pairs) | Op::MoveBack { pairs, .. } | Op::Link(pairs) => pairs.first().filter(|(from, to)| from.parent() != to.parent()).and_then(|(_, to)| to.parent()).map(shown),
            Op::CopyOut(items) => items.first().and_then(|item| item.original.parent()).map(shown),
            _ => None,
        };
        let makes_in = if let Op::NewFolder(path) | Op::NewFile { path, .. } = &op { path.parent().map(Path::to_owned) } else { None };
        Row { op: op.clone(), job: start(op), whose, past, undone, why: String::new(), trashes, makes, each, counts, rename: false, makes_in, started: Instant::now(), samples: VecDeque::new(), ended: None, again, outdated: false, cut: None, fill: Vec::new(), filled: None, into, choice: last_choice() }
    }

    /// It runs, and what it makes is then given a name by the user.
    pub fn names(&self) -> bool {
        (self.rename || self.filled.is_some()) && self.ended.is_none()
    }

    /// What it asks the user. Not what an undo cannot trash: that is answered here, and never with Delete.
    pub(super) fn asks(&self) -> Option<Question> {
        self.job.question().filter(|question| self.whose == Whose::New || !matches!(question, Question::NoTrash { .. }))
    }

    fn shown(&self) -> bool {
        self.ended.is_some() || self.job.paused() || self.started.elapsed() >= SOON
    }

    fn height(&self) -> f32 {
        let lines = self.ended.as_ref().map_or(0, |ended| ended.skipped.len().min(LINES));
        ROW + if lines > 0 { lines as f32 * LINE + UNDER } else { 0.0 }
    }

    /// True when it is dismissed.
    fn draw(&mut self, ui: &mut egui::Ui) -> bool {
        let t = cur();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let cross: [&[(f32, f32)]; 2] = [&[(-4.0, -4.0), (4.0, 4.0)], &[(-4.0, 4.0), (4.0, -4.0)]];
        let mut dismissed = false;
        // One line in the room that is left: what it is called, and the rest fainter, cut off with … at the end.
        let lay = |ui: &egui::Ui, strong: &str, rest: &str, [ink, fainter]: [egui::Color32; 2]| {
            let mut job = egui::text::LayoutJob::default();
            job.append(strong, 0.0, egui::TextFormat::simple(egui::FontId::proportional(TEXT), ink));
            job.append(rest, 12.0, egui::TextFormat::simple(egui::FontId::proportional(TEXT), fainter));
            job.wrap = egui::text::TextWrapping::truncate_at_width(ui.available_width().max(10.0));
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let put = |ui: &egui::Ui, words: std::sync::Arc<egui::Galley>| {
            let room = ui.available_rect_before_wrap();
            ui.painter().galley(pos2(room.left(), room.center().y - words.size().y / 2.0), words, t.text);
        };
        let inside = egui::UiBuilder::new().max_rect(rect.shrink2(vec2(MARGIN, 0.0))).layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(inside, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(ended) = &self.ended {
                dismissed = arrow(ui, "Dismiss", true, &cross).clicked();
                let left_out = match ended.skipped.len() {
                    1 => "1 item was left out".into(),
                    n => format!("{} were left out", names::items(n as u64)),
                };
                // It has ended: what it did is said as done, and only what went wrong is in the error's colour.
                let words = match &ended.refused {
                    Some(refused) => lay(ui, refused, "", [t.error, t.subtle]),
                    None => lay(ui, &ended.title, &left_out, [t.text, t.error]),
                };
                return put(ui, words);
            }
            if arrow(ui, "Cancel", true, &cross).clicked() {
                self.job.cancel();
            }
            let paused = self.job.paused();
            let (tip, glyph): (_, &[&[(f32, f32)]]) = match paused {
                true => ("Resume", &[&[(-3.0, -5.0), (5.0, 0.0), (-3.0, 5.0), (-3.0, -5.0)]]),
                false => ("Pause", &[&[(-3.0, -5.0), (-3.0, 5.0)], &[(3.0, -5.0), (3.0, 5.0)]]),
            };
            if arrow(ui, tip, true, glyph).clicked() {
                self.job.set_paused(!paused);
            }
            let p = self.job.progress();
            // A bar that is not known how far it is moves by itself, which a job that waits does not: the count
            // may be done by then, but the job only says so with the next thing it does.
            let waits = paused || self.job.question().is_some();
            let done = fraction(&p).or(waits.then_some(0.0));
            let bar = (rect.width() * 0.15).clamp(*BAR.start(), *BAR.end());
            ui.allocate_ui(vec2(bar, 8.0), |ui| progress::bar(ui, done));
            ui.add_space(6.0);
            let speed = speed(&self.samples);
            // (Its question can wait with it: for a name that is being typed.)
            let stands = if paused { Some("Paused") } else { self.asks().map(|_| "Waiting for an answer") };
            // (Not the name that the title has already: an archive being unpacked is all that is known of that.)
            let named = !self.job.title.contains(&format!("“{}”", shown(&p.current)));
            let mut words = lay(ui, &self.job.title, &line(&p, speed, stands, named), [t.text, t.subtle]);
            // Without room for all of it the name goes: how fast it is and how long it takes say more.
            if words.elided {
                words = lay(ui, &self.job.title, &line(&p, speed, stands, false), [t.text, t.subtle]);
            }
            put(ui, words);
        });
        if let Some(ended) = &self.ended {
            let lines = egui::ScrollArea::vertical().id_salt(self.job.id).max_height(LINES as f32 * LINE).auto_shrink(false);
            let space = egui::UiBuilder::new().max_rect(rect.shrink2(vec2(MARGIN, 0.0)).translate(vec2(0.0, ROW)).with_max_y(rect.bottom() + self.height() - ROW - UNDER));
            ui.scope_builder(space, |ui| {
                let out = lines.show_rows(ui, LINE, ended.skipped.len(), |ui, range| {
                    for (path, why) in &ended.skipped[range] {
                        let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::hover());
                        rustop_common::clipped(ui, line.left_center(), line.width(), &left_out(path, why), TEXT, t.subtle);
                        response.on_hover_text(path.display().to_string());
                    }
                });
                super::menu::more_lines(ui, &out); // there are more of them than the lines shown
            });
            ui.advance_cursor_after_rect(rect.with_max_y(rect.bottom() + self.height() - ROW));
        }
        dismissed
    }
}

/// How high the strip is: nothing while no job has a row, and `most` at the most.
pub fn height(rows: &[Row], most: f32) -> f32 {
    rows.iter().filter(|row| row.shown()).map(Row::height).sum::<f32>().min(most.max(0.0))
}

/// A row a job: what it is called and how far it is, with Pause and Cancel; one that ended with something
/// left out says what, until it is dismissed.
pub fn show(ui: &mut egui::Ui, rows: &mut Vec<Row>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut dismissed = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for row in rows.iter_mut().filter(|row| row.shown()) {
            if row.draw(ui) {
                dismissed = Some(row.job.id);
            }
        }
    });
    rows.retain(|row| Some(row.job.id) != dismissed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_that_ended_is_called_by_what_it_did() {
        for (past, makes, made, want) in [
            ("Copied 4 items", true, 0, "Copied 0 of 4 items"),
            ("Copied 4 items", true, 3, "Copied 3 of 4 items"),
            // (A file in one of the four folders was left out: the four are there.)
            ("Copied 4 items", true, 4, "Copied 4 items"),
            ("Moved 12,345 items", true, 12_000, "Moved 12,000 of 12,345 items"),
            ("Copied “a.txt”", true, 0, "Nothing was copied"),
            ("Copied “a.txt”", true, 1, "Copied “a.txt”"),
            ("Deleted 4 items", false, 0, "Deleted 4 items"),
            ("Moved 3 items to Trash", false, 0, "Moved 3 items to Trash"),
            ("Extracted “tree.zip”", false, 0, "Extracted “tree.zip”"),
        ] {
            assert_eq!(done_title(past, makes, made), want);
        }
    }

    /// The row of `op`, whose job is one that copies nothing.
    fn row(op: Op, whose: Whose) -> Row {
        Row::of(op, whose, None, |op| {
            let mut job = ops::start(Op::Copy(Vec::new()), Env { trash: trash::Roots { home: "/nonexistent".into(), mountinfo: String::new() } }, || {});
            job.title = op.title();
            job
        })
    }

    #[test]
    fn a_row_that_stays_calls_the_job_as_the_status_row_did() {
        let paths = |names: &[&str]| names.iter().map(|name| PathBuf::from(format!("/nonexistent/{name}"))).collect::<Vec<_>>();
        let left_out = |n: usize| vec![(PathBuf::from("/nonexistent/a"), "Permission denied (os error 13)".to_string()); n];
        let title = |op: Op, done: Done| ended_title(&row(op, Whose::New), &done);
        let three = ["a", "b", "c"];
        // What puts each thing at a place: of how many.
        assert_eq!(title(Op::Copy(ops::into(&paths(&three), "/nonexistent/to".as_ref())), Done { made: paths(&["a"]), skipped: left_out(2), ..Done::default() }), "Copied 1 of 3 items");
        // An archive is one thing made of several, and what comes out of one is not counted: neither is "1 of 3".
        let archive = || Op::Compress { sources: paths(&three), archive: "/nonexistent/a.zip".into() };
        assert_eq!(title(archive(), Done { made: paths(&["a.zip"]), skipped: left_out(1), ..Done::default() }), "Compressed 3 items");
        assert_eq!(title(archive(), Done { skipped: left_out(1), ..Done::default() }), "Nothing was compressed");
        assert_eq!(title(Op::Extract { archive: "/nonexistent/a.zip".into(), into: "/nonexistent".into(), own_folder: true }, Done { skipped: left_out(1), ..Done::default() }), "Nothing was extracted");
        // What does one thing to each of a list: done to none, it is not called done.
        assert_eq!(title(Op::Trash(paths(&three)), Done { did: 2, skipped: left_out(1), ..Done::default() }), "Moved 3 items to Trash");
        assert_eq!(title(Op::Trash(paths(&three)), Done { skipped: left_out(3), ..Done::default() }), "Nothing was moved to Trash");
        assert_eq!(title(Op::Trash(paths(&three)), Done { did: 1, deleted: 1, skipped: left_out(2), ..Done::default() }), "Nothing was moved to Trash");
        assert_eq!(title(Op::Delete(paths(&three)), Done { skipped: left_out(3), ..Done::default() }), "Nothing was deleted");
        // Cancelled, it is called that, whatever was done and left out by then.
        assert_eq!(title(Op::Copy(ops::into(&paths(&three), "/nonexistent/to".as_ref())), Done { cancelled: true, made: paths(&["a"]), skipped: left_out(1), ..Done::default() }), "Copying 3 items was cancelled");
        assert_eq!(title(Op::EmptyTrash(Vec::new()), Done { skipped: left_out(4), ..Done::default() }), "The Trash was not emptied");
    }

    #[test]
    fn a_row_s_words() {
        let p = |files, files_total, bytes, bytes_total, current: &str| Progress { files, files_total, bytes, bytes_total, current: current.into(), ..Progress::default() };
        let mb = 1_000_000;
        assert_eq!(line(&p(13, Some(230), 500 * mb, Some(3862 * mb), "/a/big.iso"), Some(82 * mb), None, true), "14 of 230 · big.iso · 82.0 MB/s · 0:41 left");
        assert_eq!(line(&p(13, Some(230), 500 * mb, Some(3862 * mb), "/a/big.iso"), Some(82 * mb), None, false), "14 of 230 · 82.0 MB/s · 0:41 left");
        // Of an archive there is the rate, and no time: what was read of it is not what takes the time. Read to its
        // end, it is not known how far it is.
        assert_eq!(line(&p(0, None, 40 * mb, Some(50 * mb), "/a/tree.zip"), Some(12 * mb), None, false), "12.0 MB/s");
        assert_eq!([fraction(&p(0, None, 40 * mb, Some(50 * mb), "")), fraction(&p(0, None, 50 * mb, Some(50 * mb), "")), fraction(&p(3, Some(4), 50 * mb, Some(50 * mb), ""))], [Some(0.8), None, Some(1.0)]);
        // From ten thousand up a count has its digits in threes.
        assert_eq!(line(&p(115_108, Some(200_201), 0, Some(0), "/a/f0994.txt"), None, Some("Paused"), true), "115,109 of 200,201 · f0994.txt · Paused");
        // Until it is counted there is neither a total nor a time.
        assert_eq!(line(&p(13, None, 500 * mb, None, "/a/big.iso"), Some(82 * mb), None, true), "13 done · big.iso · 82.0 MB/s");
        assert_eq!(line(&p(0, None, 0, None, ""), None, None, true), "");
        // One thing has no count; a move within a file system and a deletion have no speed.
        assert_eq!(line(&p(0, Some(1), 0, Some(0), "/a/x\ny"), None, None, true), "x y");
        assert_eq!(line(&p(250, Some(230), 0, Some(0), "/a/b"), None, Some("Paused"), true), "230 of 230 · b · Paused");
        assert_eq!([clock(0), clock(41), clock(725), clock(3723)], ["0:00", "0:41", "12:05", "1:02:03"]);

        assert_eq!(fraction(&p(1, Some(4), 50, Some(200), "")), Some(0.25));
        assert_eq!(fraction(&p(1, Some(4), 0, Some(0), "")), Some(0.25), "renames have no bytes");
        assert_eq!(fraction(&p(1, None, 50, None, "")), None);
    }

    /// What is said of `op` when it ended so. Nothing of it is done: the row's job is one that copies nothing.
    fn said(op: Op, whose: Whose, done: Done) -> Option<String> {
        let row = row(op, whose);
        let nothing = done.inverse.is_none() && done.made.is_empty() && done.replaced == 0 && done.skipped.is_empty();
        news(&row, &done, (done.cancelled || done.refused.is_some()) && nothing)
    }

    #[test]
    fn what_is_said_of_a_job_that_did_all_some_or_none_of_it() {
        let paths = |names: &[&str]| names.iter().map(|name| PathBuf::from(format!("/nonexistent/{name}"))).collect::<Vec<_>>();
        let pairs = |names: &[&str]| ops::into(&paths(names), "/nonexistent/to".as_ref());
        let left_out = |n: usize| vec![(PathBuf::from("/nonexistent/a"), "Permission denied (os error 13)".to_string()); n];
        let (one, three) = (["a"], ["a", "b", "c"]);
        let say = |op: Op, done: Done| said(op, Whose::New, done).unwrap_or_default();
        // What puts things at a place: all, some, none.
        for (op, did, none) in [(Op::Copy as fn(_) -> _, "Copied", "copied"), (Op::Move, "Moved", "moved"), (Op::Link, "Linked", "linked")] {
            assert_eq!(say(op(pairs(&three)), Done { made: paths(&three), ..Done::default() }), format!("{did} 3 items"));
            assert_eq!(say(op(pairs(&three)), Done { made: paths(&one), skipped: left_out(2), ..Done::default() }), format!("{did} 3 items · 2 left out"));
            assert_eq!(say(op(pairs(&three)), Done { skipped: left_out(3), ..Done::default() }), format!("Nothing was {none}: 3 left out"));
            // Skipped by the user's own answer, there is nothing to say.
            assert_eq!(say(op(pairs(&three)), Done::default()), "");
        }
        assert_eq!(say(Op::Copy(pairs(&three)), Done { made: paths(&three), replaced: 1, kept: 1, ..Done::default() }), "Copied 3 items · 1 replaced, which Undo does not bring back · 1 kept under another name");
        // A copy out of the Trash is said as a copy is.
        let out = || Op::CopyOut(paths(&three).into_iter().map(|original| trash::Item { info: PathBuf::new(), file: PathBuf::new(), original, deleted: None, record: None }).collect());
        assert_eq!(say(out(), Done { made: paths(&three), ..Done::default() }), "Copied 3 items");
        assert_eq!(say(out(), Done { made: paths(&one), skipped: left_out(2), ..Done::default() }), "Copied 3 items · 2 left out");
        assert_eq!(say(out(), Done { skipped: left_out(3), ..Done::default() }), "Nothing was copied: 3 left out");
        assert_eq!(say(out(), Done::default()), "");
        let archive = || Op::Compress { sources: paths(&three), archive: "/nonexistent/a.zip".into() };
        assert_eq!(say(archive(), Done { made: paths(&["a.zip"]), skipped: left_out(1), ..Done::default() }), "Compressed 3 items · 1 left out");
        assert_eq!(say(archive(), Done { skipped: left_out(1), ..Done::default() }), "Nothing was compressed: 1 left out");
        let unpack = || Op::Extract { archive: "/nonexistent/a.zip".into(), into: "/nonexistent".into(), own_folder: true };
        assert_eq!(say(unpack(), Done { made: paths(&["a"]), ..Done::default() }), "Extracted “a.zip”");
        assert_eq!(say(unpack(), Done { skipped: left_out(1), ..Done::default() }), "Nothing was extracted: 1 left out");
        // What does one thing to each of a list. The Trash: moved there, left where it was, or deleted for good.
        let trash = |names: &[&str]| Op::Trash(paths(names));
        assert_eq!(say(trash(&three), Done { did: 3, ..Done::default() }), "Moved 3 items to Trash");
        assert_eq!(say(trash(&three), Done { did: 2, skipped: left_out(1), ..Done::default() }), "Moved 3 items to Trash · 1 left out");
        assert_eq!(say(trash(&one), Done { skipped: left_out(1), ..Done::default() }), "Nothing was moved to Trash: 1 left out");
        assert_eq!(say(trash(&one), Done { did: 1, deleted: 1, ..Done::default() }), "Nothing was moved to Trash · 1 deleted for good");
        assert_eq!(say(trash(&three), Done { did: 2, deleted: 1, skipped: left_out(1), ..Done::default() }), "Moved 3 items to Trash · 1 deleted for good · 1 left out");
        assert_eq!(say(trash(&three), Done { did: 1, deleted: 1, skipped: left_out(2), ..Done::default() }), "Nothing was moved to Trash · 1 deleted for good · 2 left out");
        assert_eq!(say(Op::Delete(paths(&three)), Done { did: 3, ..Done::default() }), "Deleted 3 items");
        assert_eq!(say(Op::Delete(paths(&three)), Done { did: 1, skipped: left_out(2), ..Done::default() }), "Deleted 3 items · 2 left out");
        assert_eq!(say(Op::Delete(paths(&one)), Done { skipped: left_out(1), ..Done::default() }), "Nothing was deleted: 1 left out");
        assert_eq!(say(Op::EmptyTrash(Vec::new()), Done { did: 4, ..Done::default() }), "Emptied Trash");
        assert_eq!(say(Op::EmptyTrash(Vec::new()), Done { did: 3, skipped: left_out(1), ..Done::default() }), "Emptied Trash · 1 left out");
        assert_eq!(say(Op::EmptyTrash(Vec::new()), Done { skipped: left_out(4), ..Done::default() }), "The Trash was not emptied: 4 left out");
        let modes = |names: &[&str]| Op::Chmod(paths(names).into_iter().map(|path| (path, 0o777, 0o644)).collect());
        assert_eq!(say(modes(&one), Done { did: 1, ..Done::default() }), "Changed the permissions of “a”");
        assert_eq!(say(modes(&three), Done { did: 2, skipped: left_out(1), ..Done::default() }), "Changed the permissions of 3 items · 1 left out");
        assert_eq!(say(modes(&one), Done { skipped: left_out(1), ..Done::default() }), "No permissions were changed: 1 left out");
        // From ten thousand up every count has its digits in threes, as everywhere.
        let many: Vec<PathBuf> = (0..12_000).map(|n| PathBuf::from(format!("/nonexistent/{n}"))).collect();
        assert_eq!(say(Op::Copy(ops::into(&many, "/nonexistent/to".as_ref())), Done { made: paths(&one), replaced: 10_000, kept: 11_000, skipped: left_out(11_999), ..Done::default() }), "Copied 12,000 items · 10,000 replaced, which Undo does not bring back · 11,000 kept under another name · 11,999 left out");
        assert_eq!(say(Op::Trash(many.clone()), Done { did: 10_500, deleted: 10_500, skipped: left_out(1500), ..Done::default() }), "Nothing was moved to Trash · 10,500 deleted for good · 1500 left out");
        assert_eq!(say(Op::Trash(many.clone()), Done { did: 12_000, deleted: 10_500, ..Done::default() }), "Moved 12,000 items to Trash · 10,500 deleted for good");
        assert_eq!(say(Op::Delete(many.clone()), Done { skipped: left_out(12_000), ..Done::default() }), "Nothing was deleted: 12,000 left out");
        assert_eq!(said(Op::Move(ops::into(&many, "/nonexistent/to".as_ref())), Whose::Undo, Done { skipped: left_out(12_000), ..Done::default() }).unwrap_or_default(), "Undo left out “a” and 11,999 more: permission denied");
        // What makes one thing does, or says why not.
        assert_eq!(say(Op::NewFolder("/nonexistent/New folder".into()), Done { made: paths(&["New folder"]), ..Done::default() }), "Made “New folder”");
        assert_eq!(say(Op::NewFolder("/nonexistent/New folder".into()), Done { refused: Some("“New folder” can't be made: permission denied".into()), ..Done::default() }), "“New folder” can't be made: permission denied");
        // Cancelled, and what an undo could not do.
        assert_eq!(say(trash(&three), Done { did: 1, cancelled: true, ..Done::default() }), "Moving 3 items to Trash was cancelled");
        let in_part = vec![(PathBuf::from("/nonexistent/a"), trash::IN_PART.to_string())];
        assert_eq!(say(trash(&one), Done { cancelled: true, skipped: in_part.clone(), ..Done::default() }), "Moving “a” to Trash was cancelled · 1 deleted for good in part");
        assert_eq!(say(trash(&three), Done { did: 1, cancelled: true, skipped: [in_part, left_out(1)].concat(), ..Done::default() }), "Moving 3 items to Trash was cancelled · 1 deleted for good in part · 1 left out");
        let undo = |op: Op, done: Done| said(op, Whose::Undo, done).unwrap_or_default();
        assert_eq!(undo(trash(&one), Done { did: 1, ..Done::default() }), "Undone: moved “a” to Trash");
        assert_eq!(said(Op::Copy(pairs(&three)), Whose::Redo, Done { made: paths(&three), ..Done::default() }).unwrap_or_default(), "Redone: copied 3 items");
        // One thing by the name it got, and a rename by both.
        assert_eq!(say(Op::Copy(pairs(&one)), Done { made: paths(&["to/a 2"]), ..Done::default() }), "Copied “a” as “a 2”");
        assert_eq!(say(Op::Copy(pairs(&one)), Done { made: paths(&["to/a 2"]), kept: 1, ..Done::default() }), "Copied “a” as “a 2”");
        let renamed = || Op::Move(vec![("/nonexistent/a".into(), "/nonexistent/b".into())]);
        assert_eq!(say(renamed(), Done { made: paths(&["b"]), ..Done::default() }), "Renamed “a” to “b”");
        assert_eq!(undo(renamed(), Done { made: paths(&["b"]), ..Done::default() }), "Undone: renamed “a” to “b”");
        assert_eq!(undo(trash(&one), Done { skipped: left_out(1), ..Done::default() }), "Undo could not move “a” to Trash: permission denied");
        assert_eq!(undo(Op::Move(pairs(&three)), Done { made: paths(&one), skipped: left_out(2), ..Done::default() }), "Undo left out “a” and 1 more: permission denied");
    }

    #[test]
    fn the_speed_is_over_what_the_samples_cover() {
        let start = Instant::now();
        let samples = |all: &[(u64, u64)]| all.iter().map(|(ms, bytes)| (start + Duration::from_millis(*ms), *bytes)).collect::<VecDeque<_>>();
        assert_eq!(speed(&samples(&[])), None);
        assert_eq!(speed(&samples(&[(0, 5)])), None);
        assert_eq!(speed(&samples(&[(0, 0), (500, 1000), (2000, 3000)])), Some(1500));
        assert_eq!(speed(&samples(&[(0, 7), (2000, 7)])), None, "nothing moves");
        assert_eq!(speed(&samples(&[(0, 0), (1, 1000)])), None, "too short a time to say");
    }
}
