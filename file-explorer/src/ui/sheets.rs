//! What is asked over the window, one sheet at a time, while the rest is dimmed and takes nothing:
//! what a job asks (`conflict`), whether to go on with something (`confirm`), a locked volume's password (`unlock`),
//! new names for several (`rename_many`), a pattern to select by (`pattern`), and an
//! archive's name (`compress`); what is known of files, with their permissions (`properties`); and the settings (`settings`).

mod confirm;
mod conflict;
mod unlock;
mod pattern;
mod rename_many;
mod compress;
mod properties;
mod settings;

use std::path::Path;

use eframe::egui::{self, Event, Key, Stroke};
use rustop_common::dialog::frame;
use rustop_common::{MARGIN, cur};

use super::App;
use super::jobs::Row;
use crate::ops::{Answer, Question};
use crate::pane::Renaming;
use crate::worker::{Req, Side};

pub use confirm::{Confirm, Then};
pub use conflict::Asked;
pub use unlock::Unlock;
pub use rename_many::RenameMany;
pub use compress::{Compress, Packs};
pub use properties::Properties;
pub use settings::Settings;

pub enum Sheet {
    Asked(Asked),
    Confirm(Confirm),
    Unlock(Unlock),
    RenameMany(RenameMany),
    /// With the pattern typed so far.
    Pattern(String),
    Compress(Compress),
    Properties(Properties),
    Settings(Settings),
}

/// A sheet's width, where the window has it, and the space around what is in it.
const WIDTH: f32 = 460.0;
const PAD: f32 = 16.0;
/// For so many seconds a sheet that has just come takes no answer: the second click of a double click, or an Enter
/// meant for the question before it, would land on it.
pub const GRACE: f64 = 0.4;

/// Whether the question before closing lies over another sheet. That one stays where it is meanwhile, under its own
/// number: what the worker answers for it still finds it, and what was typed in it is there when it is seen again.
// shortcut: kept in the context's data, as what Empty Trash waits with is; a field of `App` when `ui/mod.rs` is next changed.
fn closing_over() -> egui::Id {
    egui::Id::unique("file-explorer: the question before closing is over a sheet")
}

fn over_id() -> egui::Id {
    egui::Id::unique("file-explorer sheet over the window")
}

/// Whether a sheet lies over the window: for what is drawn under it, which has no other way of knowing.
pub fn over(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(over_id())).unwrap_or(false)
}

/// How far an arrow key scrolls what is in a sheet.
const STEP: f32 = 48.0;

/// The arrows scroll what a sheet has more of than fits, unless something in it has the keyboard.
fn arrows(ui: &mut egui::Ui) {
    if ui.memory(|m| m.focused().is_none()) {
        for (key, by) in [(Key::ArrowUp, STEP), (Key::ArrowDown, -STEP)] {
            if pressed(ui, key) {
                ui.scroll_with_delta(egui::vec2(0.0, by));
            }
        }
    }
}

/// Whether a key was pressed, which is then nothing else's. Not one held down: it would answer the next question too.
fn pressed(ui: &egui::Ui, key: Key) -> bool {
    ui.input_mut(|i| {
        let mut hit = false;
        i.events.retain(|event| match event {
            Event::Key { key: k, pressed: true, repeat, modifiers, .. } if *k == key && modifiers.is_none() => {
                hit |= !repeat;
                false
            }
            _ => true,
        });
        hit
    })
}

/// Whatever has the keyboard lets go of it.
pub fn unfocus(ctx: &egui::Context) {
    if let Some(widget) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(widget));
    }
}

/// What a sheet is about, after the icon of a question, a warning or an error: one that asks nothing has none.
fn head(ui: &mut egui::Ui, icon: Option<frame::Icon>, title: &str) {
    ui.horizontal_top(|ui| {
        if let Some(icon) = icon {
            frame::icon(ui, icon, 22.0);
        }
        ui.add(egui::Label::new(egui::RichText::new(title).size(15.0).color(cur().strong)).wrap());
    });
    ui.add_space(6.0);
}

/// A line under the question.
fn note(ui: &mut egui::Ui, text: &str, ink: egui::Color32) {
    if !text.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(text).color(ink)).wrap());
    }
}

/// A text field as wide as there is room, and whether Enter was pressed in it, which leaves it the keyboard.
fn field(ui: &mut egui::Ui, text: &mut String, hint: &str) -> (egui::Response, bool) {
    let field = egui::TextEdit::singleline(text).hint_text(hint).return_key(None).margin(egui::vec2(8.0, 5.0)).desired_width(f32::INFINITY);
    let field = ui
        .scope(|ui| {
            frame::outline(ui);
            ui.add(field)
        })
        .inner;
    let entered = field.has_focus() && pressed(ui, Key::Enter);
    (field, entered)
}

/// The keyboard is this field's whenever nothing in the sheet has it.
fn keyboard(ui: &egui::Ui, field: &egui::Response) {
    if field.enabled() && ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
}

/// The buttons of a sheet, and its keys: Escape is the first button's, which gives up; Enter is the
/// outlined one's, unless a button that Tab reached has the keyboard, which Enter then presses. Tab reaches the
/// first one first: keys meant for something else never land on the last, which is the one that can't be taken
/// back. Until the sheet is `ready` none of them answers it.
fn buttons(ui: &mut egui::Ui, labels: &[&str], outlined: usize, ready: bool) -> Option<usize> {
    buttons_if(ui, labels, &[], outlined, ready)
}

/// As `buttons`; one that `enabled` has false for is greyed out, and neither a click nor Enter presses it.
fn buttons_if(ui: &mut egui::Ui, labels: &[&str], enabled: &[bool], outlined: usize, ready: bool) -> Option<usize> {
    ui.add_space(12.0);
    let labels: Vec<String> = labels.iter().map(|label| label.to_string()).collect();
    let clicked = frame::button_row_from_first(ui, &labels, Some(outlined), enabled);
    let escape = pressed(ui, Key::Escape);
    let enter = ui.memory(|m| m.focused().is_none()) && pressed(ui, Key::Enter);
    match (ready, escape, enter) {
        (false, ..) => None,
        (_, true, _) => Some(0),
        (_, _, true) => Some(outlined).filter(|i| enabled.get(*i).copied().unwrap_or(true)),
        _ => clicked,
    }
}

impl App {
    /// Asks before something is done.
    pub(super) fn confirm(&mut self, confirm: Confirm) {
        self.open(Sheet::Confirm(confirm));
    }

    pub(super) fn open(&mut self, sheet: Sheet) {
        egui::Popup::close_all(&self.ctx); // a menu would lie over it, with the keys
        // Nothing of the sheet before it is this one's: it is another to egui, and the button that Tab reached
        // there does not have the keyboard here, where Enter is the outlined one's again.
        if let Some(widget) = self.ctx.memory(|m| m.focused()) {
            // A name's field has it again when the sheet is gone.
            self.cover_name();
            self.ctx.memory_mut(|m| m.surrender_focus(widget));
        }
        self.sheet_opened = (self.sheet_opened.0 + 1, self.ctx.input(|i| i.time));
        self.sheet = Some(sheet);
        // Said at once: a sheet can come before the panes of this frame are drawn (the window is asked to close,
        // or Ctrl+Q), and a name's field must not take the keyboard's going for its being left.
        self.ctx.data_mut(|d| d.insert_temp(over_id(), true));
        self.ctx.request_repaint();
    }

    /// The two things of a conflict have been looked at.
    pub(super) fn sided(&mut self, from: &Path, to: &Path, sides: [Option<Side>; 2]) {
        if let Some(Sheet::Asked(asked)) = &mut self.sheet
            && matches!(&asked.question, Question::Conflict { from: f, to: t, .. } if f == from && t == to)
        {
            asked.sides = Some(sides);
        }
    }

    /// A job that asks gets a sheet when none is open; a question that is no longer asked (its job was
    /// stopped) loses its sheet.
    fn asked(&mut self) {
        let asks = |app: &App, id: u64| app.jobs.iter().find(|row| row.job.id == id).and_then(Row::asks);
        if let Some(Sheet::Asked(asked)) = &self.sheet
            && asks(self, asked.job).as_ref() != Some(&asked.question)
        {
            self.sheet = None;
        }
        if self.sheet.is_some() || self.closing {
            return;
        }
        // The first that asks and need not wait for a name: the job that gives the name is asked about before one that
        // began to ask earlier, which would wait for it for ever.
        let asking: Vec<_> = self.jobs.iter().filter_map(|row| Some((row.job.id, row.job.title.clone(), row.asks()?))).collect();
        let Some((job, title, question)) = asking.into_iter().find(|(job, ..)| !self.names(Some(*job))) else { return };
        if let Question::Conflict { from, to, .. } = &question {
            self.ask(Req::Sides(from.clone(), to.clone()));
        }
        self.open(Sheet::Asked(Asked { job, title, question, for_all: false, sides: None }));
    }

    /// Whether a name is being typed in the tab shown, or is about to be: its field has the keyboard or gets it by
    /// itself, a job is giving it, or what is to be named is being made. What would come over the window by itself
    /// (a job's question, the question before the Trash is emptied) then waits until the name is given or left, as
    /// what another launch asks for does: Tab and Space are the name's, and would answer it. Not the question of the
    /// job `but`, if that is what the name itself waits for.
    pub(super) fn names(&mut self, but: Option<u64>) -> bool {
        let field = self.ctx.memory(|m| m.focused());
        let keyboard = field.and_then(|field| self.name_of(field)).and_then(|name| name.as_ref()).map(|name| name.path.clone());
        let typed = |name: &Renaming| match name.job {
            Some(job) => Some(job) != but,
            None => name.fresh || name.covered || Some(&name.path) == keyboard.as_ref(),
        };
        let made = self.to_rename.is_some() || self.jobs.iter().any(|row| row.names() && Some(row.job.id) != but);
        let named = |name: &Option<Renaming>| name.as_ref().is_some_and(typed);
        made || named(&self.sidebar.renaming) || self.tabs.shown().panes.iter().any(|pane| pane.all().any(|part| named(&part.renaming)))
    }

    fn answer(&mut self, job: u64, answer: Answer, for_all: bool) {
        if let Some(row) = self.jobs.iter().find(|row| row.job.id == job) {
            row.job.answer(answer, for_all);
        }
    }

    /// Whether the window asks whether to stop the jobs and close: as a sheet, or over another one.
    pub(super) fn asks_to_close(&self) -> bool {
        matches!(self.sheet, Some(Sheet::Confirm(Confirm { then: Then::Close, .. }))) || self.covered()
    }

    fn covered(&self) -> bool {
        self.ctx.data(|d| d.get_temp(closing_over())).unwrap_or(false)
    }

    /// The question before closing comes over the sheet that is open.
    pub(super) fn close_over(&mut self) {
        egui::Popup::close_all(&self.ctx);
        unfocus(&self.ctx);
        // (Its own moment in which it takes no answer.)
        self.sheet_opened.1 = self.ctx.input(|i| i.time);
        self.ctx.data_mut(|d| d.insert_temp(closing_over(), true));
        self.ctx.request_repaint();
    }

    /// Draws the sheet, if there is one, over all that was drawn, and does what it is answered with.
    pub(super) fn sheet(&mut self, ui: &egui::Ui) {
        self.ask_to_empty();
        self.asked();
        // The sheet under the question before closing went by itself (its job ended, or the worker answered and it
        // was done): the question is the sheet now. And with nothing running any more there is nothing to ask: the
        // question goes, unanswered, and what was under it is seen again.
        let now = self.ctx.input(|i| i.time);
        if self.covered() && (self.sheet.is_none() || self.running() == 0) {
            self.ctx.data_mut(|d| d.remove::<bool>(closing_over()));
            match self.sheet {
                None if self.running() > 0 => self.sheet = Some(Sheet::Confirm(self.stop_question())),
                // (The next key was the question's: for a moment the window takes none, nor does the sheet.)
                None => self.session.shown = Some(now),
                Some(_) => self.sheet_opened.1 = now,
            }
            unfocus(&self.ctx);
            self.ctx.request_repaint();
        }
        // So with the question as a sheet of its own: the jobs it was about have ended.
        if self.running() == 0 && matches!(&self.sheet, Some(Sheet::Confirm(Confirm { then: Then::Close, detail, .. })) if *detail == super::jobs::STOPPED) {
            (self.sheet, self.session.shown) = (None, Some(now));
        }
        let was = self.sheet.is_some();
        self.draw(ui);
        // Answered: the key that did it is nothing else's, whatever is drawn after the sheet in this frame. A button
        // that has the keyboard is pressed by Enter and Space without taking them from the frame's keys.
        if was && self.sheet.is_none() {
            ui.input_mut(|i| i.events.retain(|event| !matches!(event, Event::Key { .. } | Event::Text(_))));
        }
        let over = self.sheet.is_some();
        // Gone, however that came: nothing of it keeps the keyboard, which a name's field under it takes back from
        // nothing, in a frame that comes at once and not with the next key.
        if !over && self::over(ui.ctx()) {
            unfocus(ui.ctx());
            ui.ctx().request_repaint();
        }
        ui.data_mut(|d| d.insert_temp(over_id(), over));
    }

    fn draw(&mut self, ui: &egui::Ui) {
        let Some(sheet) = self.sheet.take() else { return };
        let (ctx, t) = (ui.ctx(), cur());
        let (nth, opened) = self.sheet_opened;
        let covered = self.covered();
        // (The question over a sheet is another to egui: the button that Tab reached under it is not its own.)
        let id = egui::Id::unique(("file-explorer sheet", nth, covered));
        let now = ctx.input(|i| i.time);
        // Whoever is typing when it comes is not answering it: each key begins the moment again.
        let typed = |event: &Event| matches!(event, Event::Key { pressed: true, .. } | Event::Text(_));
        if now - opened < GRACE && ctx.input(|i| i.events.iter().any(typed)) {
            self.sheet_opened.1 = now;
        }
        let mut ready = now - opened >= GRACE;
        // Nor does a press that began in that moment answer it, whenever it is let go.
        let early = id.with("pressed too early");
        let (pressed, released) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_released()));
        if pressed {
            ctx.data_mut(|d| d.insert_temp(early, !ready));
        }
        ready &= !ctx.data(|d| d.get_temp(early)).unwrap_or(false);
        if released {
            ctx.data_mut(|d| d.remove::<bool>(early));
        }
        // What is under it has no keyboard either: egui lets Tab reach nothing there, but a field that asks
        // for the keyboard by itself would get it.
        // (A menu that is open over a sheet is the sheet's own: none stays open when a sheet comes.)
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        if let Some(under) = ctx.memory(|m| m.focused()).filter(|widget| !egui::Popup::is_any_open(ctx) && ctx.read_response(*widget).is_none_or(|r| r.layer_id != layer)) {
            ctx.memory_mut(|m| m.surrender_focus(under));
        }
        let most = if matches!(sheet, Sheet::RenameMany(_)) { rename_many::WIDTH } else { WIDTH };
        let width = (ctx.content_rect().width() - 2.0 * MARGIN).min(most) - 2.0 * PAD;
        let frame = egui::Frame::new().fill(t.bg).stroke(Stroke::new(1.0, t.raised)).corner_radius(8.0).inner_margin(PAD);
        let modal = egui::Modal::new(id).backdrop_color(t.bg.gamma_multiply(0.7)).frame(frame);
        /// The sheet, so wide, with this in it.
        fn within<R>(modal: egui::Modal, ctx: &egui::Context, width: f32, inside: impl FnOnce(&mut egui::Ui) -> R) -> R {
            let sheet = |ui: &mut egui::Ui| {
                ui.set_width(width);
                inside(ui)
            };
            modal.show(ctx, sheet).inner
        }
        if covered {
            let question = self.stop_question();
            let answered = within(modal, ctx, width, |ui| confirm::show(ui, &question, ready));
            // Under it, as it was.
            self.sheet = Some(sheet);
            if let Some(stop) = answered {
                ctx.data_mut(|d| d.remove::<bool>(closing_over()));
                unfocus(ctx);
                if stop {
                    self.sheet = None;
                    self.stop_and_close();
                }
                // The sheet that is seen again takes no answer for a moment: the key was the question's.
                self.sheet_opened.1 = now;
                ctx.request_repaint();
            }
            return;
        }
        match sheet {
            Sheet::Asked(mut asked) => {
                let answered = within(modal, ctx, width, |ui| conflict::show(ui, &mut asked, ready));
                match answered {
                    Some((answer, for_all)) => self.answer(asked.job, answer, for_all),
                    None => self.sheet = Some(Sheet::Asked(asked)),
                }
            }
            Sheet::Confirm(confirm) => {
                let answered = within(modal, ctx, width, |ui| confirm::show(ui, &confirm, ready));
                match (answered, confirm.then) {
                    (None, then) => self.sheet = Some(Sheet::Confirm(Confirm { then, ..confirm })),
                    (Some(false), _) => {}
                    (Some(true), Then::Start(op)) => drop(self.start(op)),
                    (Some(true), Then::Close) => self.stop_and_close(),
                    (Some(true), Then::Open(files, how)) => self.open_now(files, how),
                }
            }
            Sheet::Unlock(mut unlock) => {
                let answered = within(modal, ctx, width, |ui| unlock::show(ui, &mut unlock, ready));
                // Sent, it stays until UDisks2 has answered; given up, it goes, and what was typed with it.
                if answered == Some(true) {
                    self.unlock(&mut unlock);
                }
                if answered != Some(false) {
                    self.sheet = Some(Sheet::Unlock(unlock));
                }
            }
            Sheet::RenameMany(mut many) => {
                let answered = within(modal, ctx, width, |ui| rename_many::show(ui, &mut many, ready));
                // It stays until the worker has looked at the disk.
                if answered == Some(true) {
                    self.ask_names(&mut many);
                }
                if answered != Some(false) {
                    self.sheet = Some(Sheet::RenameMany(many));
                }
            }
            Sheet::Pattern(mut pattern) => {
                let answered = within(modal, ctx, width, |ui| pattern::show(ui, &mut pattern, ready));
                match answered {
                    Some(true) => self.select_matching(&pattern),
                    Some(false) => {}
                    None => self.sheet = Some(Sheet::Pattern(pattern)),
                }
            }
            Sheet::Compress(mut compress) => {
                let answered = within(modal, ctx, width, |ui| compress::show(ui, &mut compress, ready));
                match answered {
                    Some(true) => self.make_archive(&compress),
                    Some(false) => {}
                    None => self.sheet = Some(Sheet::Compress(compress)),
                }
            }
            Sheet::Properties(mut of) => {
                let answered = within(modal, ctx, width, |ui| properties::show(ui, &mut of, &mut self.icons, ready));
                if let Some((mime, app)) = of.picked() {
                    self.set_default(mime, app);
                }
                match answered {
                    Some(true) => self.apply(&of),
                    Some(false) => {}
                    None => self.sheet = Some(Sheet::Properties(of)),
                }
            }
            Sheet::Settings(mut of) => {
                let mut new = self.settings.clone();
                let closed = within(modal, ctx, width, |ui| settings::show(ui, &mut of, &mut new, self.unsaved.as_deref(), ready));
                if new != self.settings {
                    self.choose(new);
                    ctx.request_repaint(); // what is under the sheet was drawn before
                }
                if !closed {
                    self.sheet = Some(Sheet::Settings(of));
                }
            }
        }
        if self.sheet.is_none() {
            ctx.request_repaint(); // what it was answered with shows in the next frame
        }
    }
}
