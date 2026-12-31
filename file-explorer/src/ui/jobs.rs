//! The operations in the window: the commands that start one, what its end does, undo and redo, and
//! the strip above the status row, a row a job.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, Sense, ViewportCommand, pos2, vec2};
use rustop_common::dialog::files::{arrow, bytes_text};
use rustop_common::dialog::progress;
use rustop_common::{MARGIN, cur};

use super::App;
use super::sheets::{Confirm, Then};
use crate::names;
use crate::ops::{self, Answer, Done, Env, Job, Op, Progress, Question};
use crate::place::Place;
use crate::worker::Req;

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
    /// What is said of it once it is done: "Copied 3 items".
    past: String,
    /// It moves things to the Trash, which an undo says if it could not.
    trashes: bool,
    /// It puts things at a place, so with nothing there it did nothing.
    makes: bool,
    /// What it makes is put into rename: New folder and New file.
    rename: bool,
    started: Instant,
    /// When it had how many bytes, over the last three seconds.
    samples: VecDeque<(Instant, u64)>,
    /// How it ended, if with anything left out or refused: it stays to say so, until dismissed.
    ended: Option<Ended>,
}

struct Ended {
    refused: Option<String>,
    skipped: Vec<(PathBuf, String)>,
}

/// A name on one line, whatever is in it.
pub fn shown(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// "“a.txt”", or "3 items".
fn counted(paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("“{}”", shown(one)),
        _ => format!("{} items", paths.len()),
    }
}

impl App {
    /// Runs `op` as a job. The answer is the job's id.
    pub(super) fn start(&mut self, op: Op) -> u64 {
        self.begin(op, Whose::New)
    }

    fn begin(&mut self, op: Op, whose: Whose) -> u64 {
        if whose == Whose::New {
            self.redo.clear();
        }
        let (past, trashes) = (op.past(), matches!(op, Op::Trash(_)));
        let makes = matches!(op, Op::Copy(_) | Op::Move(_) | Op::Link(_) | Op::Restore(_));
        let ctx = self.ctx.clone();
        // The trashes are looked up for each job: what is mounted changes.
        let job = ops::start(op, Env { trash: (self.trash)() }, move || ctx.request_repaint());
        let id = job.id;
        self.jobs.push(Row { job, whose, past, trashes, makes, rename: false, started: Instant::now(), samples: VecDeque::new(), ended: None });
        id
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
        let (stack, nothing) = if whose == Whose::Undo { (&mut self.undo, "Nothing to undo") } else { (&mut self.redo, "Nothing to redo") };
        match stack.pop() {
            Some(op) => drop(self.begin(op, whose)),
            None => self.say(nothing.into()),
        }
    }

    /// Makes a folder or a file at once in the folder shown, under the first of `name(1)`, `name(2)`, … that
    /// nothing there has, and has it put into rename.
    pub(super) fn make(&mut self, name: impl Fn(u32) -> OsString, op: impl FnOnce(PathBuf) -> Op) {
        let pane = self.tabs.pane();
        // Not in the Trash, in Recent or among what a search found.
        let Some(folder) = pane.place().folder() else { return };
        // By the listing, not the disk: this is the UI's thread. If the name is taken after all, the job says so.
        let Some(name) = (1..).map(name).find(|name| !pane.has_name(name)) else { return };
        let id = self.start(op(folder.join(name)));
        if let Some(row) = self.jobs.iter_mut().find(|row| row.job.id == id) {
            row.rename = true;
        }
    }

    pub(super) fn new_file(&mut self, template: Option<PathBuf>) {
        match template.as_deref().and_then(Path::file_name).map(ToOwned::to_owned) {
            Some(like) => self.make(|n| names::both(&like, n, false), |path| Op::NewFile { path, template }),
            None => self.make(|n| names::fresh("New file", n), |path| Op::NewFile { path, template: None }),
        }
    }

    /// A copy of each selected item beside it, or a link to it: the job finds the names.
    pub(super) fn beside(&mut self, op: fn(Vec<(PathBuf, PathBuf)>) -> Op) {
        let pane = self.tabs.pane();
        let paths = pane.selected_paths();
        if !paths.is_empty() && pane.place().folder().is_some() {
            self.start(op(paths.into_iter().map(|path| (path.clone(), path)).collect()));
        }
    }

    /// What is selected, copied or moved into the folder of the pane without the focus.
    pub(super) fn across(&mut self, op: fn(Vec<(PathBuf, PathBuf)>) -> Op) {
        let pane = self.tabs.pane();
        let paths = pane.selected_paths();
        let to = self.tabs.other().and_then(|other| other.place().folder());
        // What is in the Trash is restored, not moved out of it.
        if let Some(to) = to.filter(|_| !paths.is_empty() && *pane.place() != Place::Trash) {
            self.start(op(ops::into(&paths, to)));
        }
    }

    /// What is selected, or none of it in the Trash: what is there is deleted or restored there.
    fn to_remove(&self) -> Vec<PathBuf> {
        let pane = self.tabs.pane();
        if *pane.place() == Place::Trash { Vec::new() } else { pane.selected_paths() }
    }

    pub(super) fn trash(&mut self) {
        let paths = self.to_remove();
        if paths.is_empty() {
            return;
        }
        let title = format!("Move {} to Trash?", counted(&paths));
        let op = Op::Trash(paths);
        if self.settings.confirm_trash {
            self.confirm(Confirm { title, detail: "", no: "Cancel", yes: "Move to Trash", enter_is_yes: true, then: Then::Start(op) });
        } else {
            self.start(op);
        }
    }

    /// For good, which is always asked first.
    pub(super) fn delete(&mut self) {
        let paths = self.to_remove();
        if !paths.is_empty() {
            let title = format!("Delete {} for good?", counted(&paths));
            self.confirm(Confirm { title, detail: "This cannot be undone.", no: "Cancel", yes: "Delete", enter_is_yes: true, then: Then::Start(Op::Delete(paths)) });
        }
    }

    /// The window is to close while jobs run: asks whether to stop them.
    pub(super) fn stop_first(&mut self) {
        let title = match self.running() {
            1 => "1 operation is still running".into(),
            n => format!("{n} operations are still running"),
        };
        self.confirm(Confirm { title, detail: "Stopped, each leaves what it has done so far.", no: "Keep working", yes: "Stop them and close", enter_is_yes: false, then: Then::Close });
    }

    /// Stops every job; the window closes once they have ended, each having cleared up after itself.
    pub(super) fn stop_and_close(&mut self) {
        self.closing = true;
        self.jobs.iter().for_each(|row| row.job.cancel());
        self.ctx.request_repaint();
    }

    /// Once a frame, before anything is drawn: what the jobs have to say, and what the window is asked.
    pub(super) fn jobs_frame(&mut self, ui: &egui::Ui) {
        // Closed by sway while jobs run: asked first. Asked to close again while they are being stopped, it closes.
        if ui.input(|i| i.viewport().close_requested()) && self.running() > 0 && !self.closing {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
            self.stop_first();
        }
        let now = Instant::now();
        let (mut ended, mut moving) = (Vec::new(), false);
        for row in self.jobs.iter_mut().filter(|row| row.ended.is_none()) {
            if let Some(done) = row.job.take_done() {
                ended.push((row.job.id, done));
                continue;
            }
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
        ended.into_iter().for_each(|(id, done)| self.finished(id, done));
        if moving {
            ui.ctx().request_repaint_after(EVERY);
        }
        if self.closing && self.running() == 0 {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        self.rename_made();
        // The templates are read as a menu opens, which may be the one that lists them.
        let menus = egui::Popup::is_any_open(ui.ctx());
        if !std::mem::replace(&mut self.menus, menus) && menus {
            self.ask(Req::Templates);
        }
    }

    /// A job has ended: what it made is selected, what undoes it is kept, and the status row says what happened.
    fn finished(&mut self, id: u64, mut done: Done) {
        let Some(i) = self.jobs.iter().position(|row| row.job.id == id) else { return };
        // What it made is selected in every pane that shows the folder it is in.
        for pane in self.tabs.panes_mut() {
            let here: Vec<PathBuf> = done.made.iter().filter(|path| pane.place().folder().is_some_and(|folder| path.parent() == Some(folder))).cloned().collect();
            if !here.is_empty() {
                pane.select_paths(&here);
            }
        }
        let row = &self.jobs[i];
        let news = news(row, &done);
        if row.rename && let [made] = &done.made[..] {
            self.to_rename = Some((made.clone(), Instant::now()));
        }
        // An undo's own inverse does it again, and the other way round.
        let stack = if row.whose == Whose::Undo { &mut self.redo } else { &mut self.undo };
        stack.extend(done.inverse.take());
        if stack.len() > KEPT {
            stack.remove(0);
        }
        // A name that could not be changed is said at its field, which is still there.
        if self.rename_ended(id, &done) {
            self.jobs.remove(i);
        } else {
            if let Some(news) = news {
                self.say(news);
            }
            if done.refused.is_some() || !done.skipped.is_empty() {
                self.jobs[i].ended = Some(Ended { refused: done.refused, skipped: done.skipped });
            } else {
                self.jobs.remove(i);
            }
        }
        // What it changed is read again in the tab shown; another tab is when it is shown.
        self.list(|_| true);
    }
}

/// What the status row says of a job that ended; nothing of one that did nothing because the user said so.
fn news(row: &Row, done: &Done) -> Option<String> {
    let who = match row.whose {
        Whose::New => "",
        Whose::Undo => "Undo: ",
        Whose::Redo => "Redo: ",
    };
    if let Some(refused) = &done.refused {
        return Some(format!("{who}{refused}"));
    }
    if done.cancelled {
        return Some(format!("{who}{} was cancelled", row.job.title));
    }
    // An undo that could not do all of it says what is left, and why.
    if let (true, [(path, why), more @ ..]) = (row.whose != Whose::New, &done.skipped[..]) {
        let what = if more.is_empty() { format!("“{}”", shown(path)) } else { format!("“{}” and {} more", shown(path), more.len()) };
        let could_not = if row.trashes { format!("could not move {what} to Trash") } else { format!("left out {what}") };
        return Some(format!("{}{could_not}: {why}", who.replace(": ", " ")));
    }
    if row.makes && done.made.is_empty() && done.skipped.is_empty() {
        return None;
    }
    let mut text = format!("{who}{}", row.past);
    if done.replaced > 0 {
        text += &format!(" · {} replaced, which Undo does not bring back", done.replaced);
    }
    if !done.skipped.is_empty() {
        text += &format!(" · {} left out", done.skipped.len());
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

/// "14 of 230 · big.iso · 82 MB/s · 0:41 left": which one it is at, its name if `named`, and how fast; the
/// time left only once the total is known.
fn line(p: &Progress, speed: Option<u64>, paused: bool, named: bool) -> String {
    let mut parts = Vec::new();
    // It is at the one after those dealt with. A merge can deal with more than were counted.
    match p.files_total {
        Some(total) if total > 1 => parts.push(format!("{} of {total}", (p.files + 1).min(total))),
        None if p.files > 0 => parts.push(format!("{} done", p.files)),
        _ => {}
    }
    if named && p.current.file_name().is_some() {
        parts.push(shown(&p.current));
    }
    if paused {
        parts.push("Paused".into());
    } else if let Some(speed) = speed.filter(|speed| *speed > 0) {
        parts.push(format!("{}/s", bytes_text(speed)));
        if let Some(total) = p.bytes_total {
            parts.push(format!("{} left", clock(total.saturating_sub(p.bytes) / speed)));
        }
    }
    parts.join(" · ")
}

/// How much of it is done, once that can be said: of the bytes where there are any, else of the things.
fn fraction(p: &Progress) -> Option<f32> {
    match (p.bytes_total, p.files_total) {
        (Some(bytes), _) if bytes > 0 => Some(p.bytes as f32 / bytes as f32),
        (_, Some(files)) if files > 0 => Some(p.files as f32 / files as f32),
        _ => None,
    }
}

impl Row {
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
        let lay = |ui: &egui::Ui, strong: &str, rest: &str, ink: egui::Color32| {
            let mut job = egui::text::LayoutJob::default();
            job.append(strong, 0.0, egui::TextFormat::simple(egui::FontId::proportional(TEXT), ink));
            job.append(rest, 12.0, egui::TextFormat::simple(egui::FontId::proportional(TEXT), t.subtle));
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
                    n => format!("{n} items were left out"),
                };
                let words = match &ended.refused {
                    Some(refused) => lay(ui, refused, "", t.error),
                    None => lay(ui, &self.job.title, &left_out, t.error),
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
            let mut words = lay(ui, &self.job.title, &line(&p, speed, paused, true), t.text);
            // Without room for all of it the name goes: how fast it is and how long it takes say more.
            if words.elided {
                words = lay(ui, &self.job.title, &line(&p, speed, paused, false), t.text);
            }
            put(ui, words);
        });
        if let Some(ended) = &self.ended {
            let lines = egui::ScrollArea::vertical().id_salt(self.job.id).max_height(LINES as f32 * LINE).auto_shrink(false);
            let space = egui::UiBuilder::new().max_rect(rect.shrink2(vec2(MARGIN, 0.0)).translate(vec2(0.0, ROW)).with_max_y(rect.bottom() + self.height() - ROW - UNDER));
            ui.scope_builder(space, |ui| {
                lines.show_rows(ui, LINE, ended.skipped.len(), |ui, range| {
                    for (path, why) in &ended.skipped[range] {
                        let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::hover());
                        rustop_common::clipped(ui, line.left_center(), line.width(), &format!("{}: {why}", shown(path)), TEXT, t.subtle);
                        response.on_hover_text(path.display().to_string());
                    }
                });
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
    fn a_row_s_words() {
        let p = |files, files_total, bytes, bytes_total, current: &str| Progress { files, files_total, bytes, bytes_total, current: current.into() };
        let mb = 1_000_000;
        assert_eq!(line(&p(13, Some(230), 500 * mb, Some(3862 * mb), "/a/big.iso"), Some(82 * mb), false, true), "14 of 230 · big.iso · 82.0 MB/s · 0:41 left");
        assert_eq!(line(&p(13, Some(230), 500 * mb, Some(3862 * mb), "/a/big.iso"), Some(82 * mb), false, false), "14 of 230 · 82.0 MB/s · 0:41 left");
        // Until it is counted there is neither a total nor a time.
        assert_eq!(line(&p(13, None, 500 * mb, None, "/a/big.iso"), Some(82 * mb), false, true), "13 done · big.iso · 82.0 MB/s");
        assert_eq!(line(&p(0, None, 0, None, ""), None, false, true), "");
        // One thing has no count; a move within a file system and a deletion have no speed.
        assert_eq!(line(&p(0, Some(1), 0, Some(0), "/a/x\ny"), None, false, true), "x y");
        assert_eq!(line(&p(250, Some(230), 0, Some(0), "/a/b"), None, true, true), "230 of 230 · b · Paused");
        assert_eq!([clock(0), clock(41), clock(725), clock(3723)], ["0:00", "0:41", "12:05", "1:02:03"]);

        assert_eq!(fraction(&p(1, Some(4), 50, Some(200), "")), Some(0.25));
        assert_eq!(fraction(&p(1, Some(4), 0, Some(0), "")), Some(0.25), "renames have no bytes");
        assert_eq!(fraction(&p(1, None, 50, None, "")), None);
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
