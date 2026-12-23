use crate::model::{Model, Row};
use crate::sway_focus;
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Modifiers, Rect, Sense, Stroke, StrokeKind,
    WidgetInfo, pos2, text, vec2,
};
use std::cell::Cell;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;
use themed::proto::{self, Reply, Request};

pub const WIDTH: f32 = 400.0;
pub const HEIGHT: f32 = 640.0;
const ROW: f32 = 24.0;
const MARGIN: f32 = 8.0;
const CHIP: f32 = 12.0;

/// The answer to request number `.0`.
type Answer = (u64, io::Result<Reply>);

/// Sends requests off the UI thread, skipping all but the newest of those waiting.
/// Dropping the sender lets the thread send what is left and end.
fn worker(
    send: impl Fn(&Request) -> io::Result<Reply> + Send + 'static,
    done: impl Fn(Answer) + Send + 'static,
) -> (Sender<(u64, Request)>, JoinHandle<()>) {
    let (tx, rx): (_, Receiver<(u64, Request)>) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        while let Ok(mut next) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                next = newer;
            }
            done((next.0, send(&next.1)));
        }
    });
    (tx, thread)
}

pub struct App {
    model: Model,
    requests: Option<Sender<(u64, Request)>>,
    thread: Option<JoinHandle<()>>,
    answers: Receiver<Answer>,
    /// Numbers of the newest request sent and answered.
    sent: u64,
    answered: u64,
    /// The saved id the selection was last synced to.
    seen: String,
    offline: bool,
    /// A scroll to the selected row, still to do, and where it should land.
    scroll: Option<Option<Align>>,
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    /// The Detach button was used (one-way): the window is a column now, and only its
    /// Close button closes it.
    detached: Cell<bool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_theme::init(&cc.egui_ctx);
        let seen = rustop_theme::current_id();
        let (answer, answers) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let (requests, thread) = worker(proto::request, move |a| {
            // The receiver is gone only while closing.
            let _ = answer.send(a);
            ctx.request_repaint();
        });
        let mut app = App {
            model: Model::new(rustop_theme::schemes(), &seen),
            requests: Some(requests),
            thread: Some(thread),
            answers,
            sent: 0,
            answered: 0,
            seen,
            offline: false,
            scroll: Some(Some(Align::Center)),
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            detached: Cell::new(false),
        };
        // So "themed isn't running" shows before the first pick.
        app.send(Request::Get);
        app
    }

    fn send(&mut self, request: Request) {
        self.sent += 1;
        if let Some(tx) = &self.requests {
            // The worker only ends once this sender is dropped.
            let _ = tx.send((self.sent, request));
        }
    }

    /// Sends what one frame's input asks for; true if the popup should close.
    fn input(&mut self, escape: bool, steps: isize, click: Option<usize>) -> bool {
        let (ids, close) = self.model.frame(escape, steps, click);
        for id in ids {
            self.send(Request::Set(id));
        }
        close
    }

    /// Takes in answers, then follows the saved choice unless a pick is still on its way.
    fn sync(&mut self) {
        let mut failed = false;
        while let Ok((n, reply)) = self.answers.try_recv() {
            self.answered = n;
            self.offline = reply.is_err();
            if let Ok(Reply::Error(msg)) = &reply {
                eprintln!("theme-panel: {msg}");
            }
            failed = !matches!(reply, Ok(Reply::Current(_)));
        }
        if self.answered != self.sent {
            return;
        }
        let current = rustop_theme::current_id();
        // Only on a change: the watcher may not have reloaded our own pick yet.
        if failed || current != self.seen {
            let before = self.model.sel;
            self.model.sync(&current);
            if self.model.sel != before {
                self.scroll = Some(Some(Align::Center));
            }
            self.seen = current;
        }
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus).
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            let detached = self.detached.get();
            if sway_focus::closes_on_blur(click_to_focus, detached, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !detached {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }
}

fn row(ui: &mut egui::Ui, r: &Row, saved: bool) -> egui::Response {
    let t = rustop_theme::cur();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(egui::Role::RadioButton, true, saved, r.name.as_str())
    });
    let painter = ui.painter();
    let round = CornerRadius::same(4);
    if saved || response.hovered() {
        let fill = if saved { t.raised } else { t.surface };
        painter.rect_filled(rect, round, fill);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, round, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    if saved {
        painter.circle_filled(
            pos2(rect.left() + 10.0, rect.center().y),
            4.0,
            t.on(t.raised, t.accent),
        );
    }
    let strip = rect.right() - 6.0 - CHIP * r.swatch.len() as f32;
    let left = rect.left() + 22.0;
    let mut name =
        text::LayoutJob::simple_singleline(r.name.clone(), FontId::proportional(14.0), t.text);
    name.wrap = text::TextWrapping::truncate_at_width(strip - 8.0 - left);
    let name = painter.layout_job(name);
    painter.galley(
        pos2(left, rect.center().y - name.size().y / 2.0),
        name,
        t.text,
    );
    let chips = Rect::from_min_size(
        pos2(strip, rect.center().y - CHIP / 2.0),
        vec2(CHIP * r.swatch.len() as f32, CHIP),
    );
    for (i, &c) in r.swatch.iter().enumerate() {
        let min = chips.min + vec2(CHIP * i as f32, 0.0);
        painter.rect_filled(Rect::from_min_size(min, vec2(CHIP, CHIP)), 0.0, c);
    }
    // Keeps the background chip visible on a row of the same colour.
    let edge: Color32 = t.faint;
    painter.rect_stroke(chips, 0.0, Stroke::new(1.0, edge), StrokeKind::Outside);
    response
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        self.sync();
        // Detached, Escape does nothing: its restore comes with closing.
        let escape = !self.detached.get() && ctx.input(|i| i.key_pressed(Key::Escape));
        if self.input(escape, 0, None) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_theme::cur();
        let delta = ui.input_mut(|i| {
            i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                - i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize
        });
        if delta != 0 {
            // A row left focused would be what Enter picks, not the one just chosen.
            if let Some(id) = ui.memory(|m| m.focused()) {
                ui.memory_mut(|m| m.surrender_focus(id));
            }
            self.input(false, delta, None);
            self.scroll = Some(None);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(32.0); // the window buttons', so the title is centred beside them
                    ui.label(egui::RichText::new("Theme").size(17.0));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        rustop_theme::window_buttons(ui, "theme-panel", &self.detached);
                    });
                });
                if self.offline {
                    ui.colored_label(t.error, "themed isn't running");
                }
                let mut picked = None;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut group = None;
                        for (i, r) in self.model.rows.iter().enumerate() {
                            if group != Some(r.dark) {
                                group = Some(r.dark);
                                ui.add_space(4.0);
                                ui.colored_label(t.subtle, if r.dark { "Dark" } else { "Light" });
                                ui.add_space(2.0);
                            }
                            let saved = i == self.model.sel;
                            let response = row(ui, r, saved);
                            if response.gained_focus() {
                                response.scroll_to_me(None);
                            }
                            if saved && let Some(align) = self.scroll.take() {
                                response.scroll_to_me(align);
                            }
                            if response.clicked() {
                                picked = Some(i);
                            }
                        }
                    });
                self.input(false, 0, picked);
            });
        // After the rows, so Enter on a Tab-focused row picks it before closing.
        if !self.detached.get() && ui.input(|i| i.key_pressed(Key::Enter)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Waits for the last pick (or Escape's restore) to reach themed.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // The window is gone, so a refusal of that last request can only go to stderr.
        while let Ok((_, reply)) = self.answers.try_recv() {
            if let Ok(Reply::Error(msg)) = &reply {
                eprintln!("theme-panel: {msg}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_sends_the_newest_and_drains_on_close() {
        let (sent, log) = mpsc::channel();
        let (gate, wait) = mpsc::channel::<()>();
        let (tx, thread) = worker(
            move |r| {
                sent.send(r.clone()).unwrap();
                let _ = wait.recv();
                Ok(Reply::Error(String::new()))
            },
            |_| {},
        );
        let set = |id: &str| Request::Set(id.into());
        tx.send((1, set("a"))).unwrap();
        assert_eq!(log.recv().unwrap(), set("a"));
        // Queued while "a" is in flight.
        tx.send((2, set("b"))).unwrap();
        tx.send((3, set("c"))).unwrap();
        drop(tx);
        drop(gate);
        thread.join().unwrap();
        assert_eq!(log.iter().collect::<Vec<_>>(), [set("c")]);
    }
}
