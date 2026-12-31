//! What is asked over the window, one sheet at a time, while the rest is dimmed and takes nothing:
//! what a job asks (`conflict`), and whether to go on with something (`confirm`).

mod confirm;
mod conflict;

use std::path::Path;

use eframe::egui::{self, Key, Modifiers, Stroke};
use rustop_common::dialog::frame;
use rustop_common::{MARGIN, cur};

use super::App;
use crate::ops::{Answer, Question};
use crate::worker::{Req, Side};

pub use confirm::{Confirm, Then};
pub use conflict::Asked;

pub enum Sheet {
    Asked(Asked),
    Confirm(Confirm),
}

/// A sheet's width, where the window has it, and the space around what is in it.
const WIDTH: f32 = 460.0;
const PAD: f32 = 16.0;

/// The icon and the question of a sheet.
fn head(ui: &mut egui::Ui, icon: frame::Icon, title: &str) {
    ui.horizontal_top(|ui| {
        frame::icon(ui, icon, 22.0);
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

/// The buttons of a sheet, and its keys: Escape is the first button's, which gives up; Enter is the
/// outlined one's, unless a button that Tab reached has the keyboard, which Enter then presses.
fn buttons(ui: &mut egui::Ui, labels: &[&str], outlined: usize) -> Option<usize> {
    ui.add_space(12.0);
    let labels: Vec<String> = labels.iter().map(|label| label.to_string()).collect();
    let clicked = frame::button_row(ui, &labels, Some(outlined), &[]);
    let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    if pressed(Key::Escape) {
        return Some(0);
    }
    if ui.memory(|m| m.focused().is_none()) && pressed(Key::Enter) {
        return Some(outlined);
    }
    clicked
}

impl App {
    /// Asks before something is done.
    pub(super) fn confirm(&mut self, confirm: Confirm) {
        self.open(Sheet::Confirm(confirm));
    }

    fn open(&mut self, sheet: Sheet) {
        egui::Popup::close_all(&self.ctx); // a menu would lie over it, with the keys
        self.sheet = Some(sheet);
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
        let asks = |app: &App, id: u64| app.jobs.iter().find(|row| row.job.id == id).and_then(|row| row.job.question());
        if let Some(Sheet::Asked(asked)) = &self.sheet
            && asks(self, asked.job).as_ref() != Some(&asked.question)
        {
            self.sheet = None;
        }
        if self.sheet.is_some() || self.closing {
            return;
        }
        let Some((job, title, question)) = self.jobs.iter().find_map(|row| Some((row.job.id, row.job.title.clone(), row.job.question()?))) else { return };
        if let Question::Conflict { from, to, .. } = &question {
            self.ask(Req::Sides(from.clone(), to.clone()));
        }
        self.open(Sheet::Asked(Asked { job, title, question, for_all: false, sides: None }));
    }

    fn answer(&mut self, job: u64, answer: Answer, for_all: bool) {
        if let Some(row) = self.jobs.iter().find(|row| row.job.id == job) {
            row.job.answer(answer, for_all);
        }
    }

    /// Draws the sheet, if there is one, over all that was drawn, and does what it is answered with.
    pub(super) fn sheet(&mut self, ui: &egui::Ui) {
        self.asked();
        let Some(sheet) = self.sheet.take() else { return };
        let (ctx, t) = (ui.ctx(), cur());
        let id = egui::Id::unique("file-explorer sheet");
        // What is under it has no keyboard either: egui lets Tab reach nothing there, but a field that asks
        // for the keyboard by itself would get it.
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        if let Some(under) = ctx.memory(|m| m.focused()).filter(|widget| ctx.read_response(*widget).is_none_or(|r| r.layer_id != layer)) {
            ctx.memory_mut(|m| m.surrender_focus(under));
        }
        let width = (ctx.content_rect().width() - 2.0 * MARGIN).min(WIDTH) - 2.0 * PAD;
        let frame = egui::Frame::new().fill(t.bg).stroke(Stroke::new(1.0, t.raised)).corner_radius(8.0).inner_margin(PAD);
        let modal = egui::Modal::new(id).backdrop_color(t.bg.gamma_multiply(0.7)).frame(frame);
        match sheet {
            Sheet::Asked(mut asked) => {
                let answered = modal.show(ctx, |ui| {
                    ui.set_width(width);
                    conflict::show(ui, &mut asked)
                });
                match answered.inner {
                    Some((answer, for_all)) => self.answer(asked.job, answer, for_all),
                    None => self.sheet = Some(Sheet::Asked(asked)),
                }
            }
            Sheet::Confirm(confirm) => {
                let answered = modal.show(ctx, |ui| {
                    ui.set_width(width);
                    confirm::show(ui, &confirm)
                });
                match (answered.inner, confirm.then) {
                    (None, then) => self.sheet = Some(Sheet::Confirm(Confirm { then, ..confirm })),
                    (Some(false), _) => {}
                    (Some(true), Then::Start(op)) => drop(self.start(op)),
                    (Some(true), Then::Close) => self.stop_and_close(),
                }
            }
        }
        if self.sheet.is_none() {
            ctx.request_repaint(); // what it was answered with shows in the next frame
        }
    }
}
