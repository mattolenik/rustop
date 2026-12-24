use crate::wire::{self, Thread, Tone};
use crate::worker::{self, Reply, Req, Snapshot};
use crate::setup::Setup;
use crate::sway_focus;
use eframe::egui::{self, Align, Align2, Color32, FontId, Label, Layout, RichText, Sense, Stroke, vec2};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

/// For `<NAME>-detach`.
const NAME: &str = "blueferry-panel";
const MARGIN: f32 = 12.0;
const GAP: f32 = 6.0;
const HEADER: f32 = 32.0; // the window buttons'
const ROW_H: f32 = 46.0;
/// The widest a message bubble's text gets.
const BUBBLE: f32 = 250.0;
pub const WIDTH: f32 = 380.0;
/// The sway rule sizes the window the same.
pub const HEIGHT: f32 = 520.0;

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    tx: Sender<Req>,
    rx: Receiver<Reply>,
    /// The last answer; None until the worker's first reply.
    snap: Option<Result<Snapshot, String>>,
    /// First-run setup, shown instead of the conversations while no iPhone is configured.
    setup: Option<Setup>,
    /// Key of the conversation shown; None shows the list.
    open: Option<String>,
    /// The reply being typed, and the conversation it belongs to.
    draft: String,
    draft_key: String,
    sending: bool,
    send_error: Option<String>,
    focus_input: bool,
    /// The keyring was asked once already to unlock the history; after that it's a button.
    unlock_tried: bool,
    unlocking: bool,
    unlock_error: Option<String>,
    /// The conversation and its last message already marked read, so a mark that
    /// fails isn't repeated on every refresh.
    marked: Option<(String, String)>,
    last_refresh: Option<Instant>,
    /// The Detach button was used (one-way): the window is a column now, and only its
    /// Close button closes it.
    detached: Cell<bool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        let _ = tx.send(Req::Refresh);
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            tx,
            rx,
            snap: None,
            setup: None,
            open: None,
            draft: String::new(),
            draft_key: String::new(),
            sending: false,
            send_error: None,
            focus_input: false,
            unlock_tried: false,
            unlocking: false,
            unlock_error: None,
            marked: None,
            last_refresh: Some(Instant::now()),
            detached: Cell::new(false),
        }
    }

    fn threads(&self) -> &[Thread] {
        match &self.snap {
            Some(Ok(Snapshot { threads: Ok(t), .. })) => t,
            _ => &[],
        }
    }

    fn open_thread(&self) -> Option<&Thread> {
        let key = self.open.as_ref()?;
        self.threads().iter().find(|t| &t.key == key)
    }

    fn show_thread(&mut self, key: String) {
        if self.draft_key != key {
            self.draft.clear();
            self.draft_key = key.clone();
        }
        self.send_error = None;
        self.focus_input = true;
        self.open = Some(key);
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus)
    /// and nothing typed or being sent would be lost. Refreshes on regaining focus.
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let now = Instant::now();
        let in_setup = self.setup.as_ref().is_some_and(|s| !s.finished());
        // Not during setup: each refresh would ask systemd to start a daemon that can't yet.
        if focused && !self.focused && !in_setup && refocus_due(self.last_refresh, now) {
            self.last_refresh = Some(now);
            let _ = self.tx.send(Req::Refresh);
        }
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, now);
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            // The keyring's prompt takes the focus while it asks.
            let keep = self.detached.get() || self.sending || self.unlocking || !self.draft.is_empty() || self.pairing();
            if sway_focus::closes_on_blur(click_to_focus, keep, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !keep {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }

    /// The daemon's reason while its encrypted history is locked.
    fn locked(&self) -> Option<&str> {
        match &self.snap {
            Some(Ok(s)) if s.status.storage == "locked" => Some(&s.status.storage_detail),
            _ => None,
        }
    }

    fn unlock(&mut self) {
        self.unlock_tried = true;
        self.unlocking = true;
        self.unlock_error = None;
        let _ = self.tx.send(Req::Unlock);
    }

    fn pairing(&self) -> bool {
        self.setup.as_ref().is_some_and(Setup::busy)
    }

    /// Reading a conversation marks it read (on the iPhone too), once per newest message.
    fn mark_read(&mut self) {
        let Some(t) = self.open_thread().filter(|t| t.unread()) else { return };
        let mark = (t.key.clone(), t.last_ts.clone());
        if self.focused && self.marked.as_ref() != Some(&mark) {
            let _ = self.tx.send(Req::MarkRead(mark.0.clone()));
            self.marked = Some(mark);
        }
    }

    /// Escape goes back one level: typed text, then the conversation, then the window.
    fn escape(&mut self, ctx: &egui::Context) {
        if self.sending || self.pairing() {
            // Stay to show whether the message went out, or how the pairing ends.
        } else if self.open.is_some() && !self.draft.is_empty() {
            self.draft.clear();
        } else if self.open.take().is_none() && !self.detached.get() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn setup(&mut self, ui: &mut egui::Ui, mut setup: Setup) {
        let t = rustop_common::cur();
        if setup.finished() {
            header(ui, "Paired", t.ok, &self.detached);
        } else {
            header(ui, "Not set up", t.warn, &self.detached);
        }
        let (reqs, leave) = setup.show(ui);
        for req in reqs {
            let _ = self.tx.send(req);
        }
        if leave {
            let _ = self.tx.send(Req::Refresh);
        } else {
            self.setup = Some(setup);
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let pal = rustop_common::cur();
        let (text, color) = match &self.snap {
            None => ("Loading…".to_owned(), pal.dim),
            Some(Err(e)) => (e.clone(), pal.error),
            Some(Ok(s)) => {
                let (text, tone) = wire::status_line(&s.status);
                (text, tone_color(tone))
            }
        };
        if self.unlocking {
            header(ui, "Unlocking history…", pal.warn, &self.detached);
        } else {
            header(ui, &text, color, &self.detached);
        }
        if let Some(why) = self.locked().filter(|_| !self.unlocking).map(str::to_owned) {
            let why = if why.is_empty() { "The saved history is locked until the desktop keyring opens it.".to_owned() } else { why };
            ui.add(Label::new(RichText::new(why).size(12.5).color(pal.dim)).wrap());
            if let Some(e) = &self.unlock_error {
                ui.add(Label::new(RichText::new(e).size(12.5).color(pal.error)).wrap());
            }
            if ui.button("Unlock history").clicked() {
                self.unlock();
            }
        }
        match &self.snap {
            Some(Ok(Snapshot { threads: Err(e), .. })) => {
                ui.add(Label::new(RichText::new(e).color(pal.error)).wrap());
            }
            Some(Ok(_)) if self.threads().is_empty() && self.locked().is_none() => {
                ui.label(RichText::new("No conversations yet").color(pal.dim));
            }
            _ => {}
        }
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for t in self.threads() {
                if row(ui, t).clicked() {
                    clicked = Some(t.key.clone());
                }
            }
        });
        if let Some(key) = clicked {
            self.show_thread(key);
        }
    }

    fn thread(&mut self, ui: &mut egui::Ui, t: &Thread) {
        let pal = rustop_common::cur();
        ui.horizontal(|ui| {
            ui.set_height(HEADER);
            if back_button(ui).clicked() {
                self.open = None;
            }
            // The buttons first, at the right; the name gets the width left of them.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                rustop_common::window_buttons(ui, NAME, &self.detached);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(RichText::new(&t.name).size(17.0)).truncate()));
            });
        });
        // Bottom up: the reply field keeps its place and the messages take the rest.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.composer(ui, t);
            if let Some(e) = &self.send_error {
                ui.add(Label::new(RichText::new(e).size(12.5).color(pal.error)).wrap());
            }
            egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    for m in &t.messages {
                        bubble(ui, m);
                    }
                });
            });
        });
    }

    fn composer(&mut self, ui: &mut egui::Ui, t: &Thread) {
        let pal = rustop_common::cur();
        if !t.can_reply {
            let why = if t.is_group { "Group conversation: reply on the iPhone" } else { "Reply on the iPhone" };
            ui.label(RichText::new(why).size(12.5).color(pal.dim));
            return;
        }
        let hint = if self.sending { "Sending…" } else { "Message" };
        let field = egui::TextEdit::singleline(&mut self.draft).hint_text(hint).desired_width(f32::INFINITY);
        let resp = ui
            .scope(|ui| {
                // At rest a field has a button's fill; the outline tells them apart.
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, pal.raised);
                ui.add_enabled(!self.sending, field)
            })
            .inner;
        if resp.changed() {
            self.send_error = None;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.focus_input = true;
            if !self.draft.trim().is_empty() {
                // The draft stays in the field until the daemon says it went out.
                self.sending = true;
                self.send_error = None;
                let _ = self.tx.send(Req::Send { key: t.key.clone(), body: self.draft.clone() });
            }
        }
        if self.focus_input && !self.sending {
            resp.request_focus();
            self.focus_input = false;
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        for r in self.rx.try_iter() {
            match r {
                Reply::Snapshot(s) => {
                    // The daemon answers: setup is over, unless its last screen is still up.
                    if s.is_ok() && self.setup.as_ref().is_some_and(|s| !s.busy() && !s.finished()) {
                        self.setup = None;
                    }
                    self.snap = Some(s);
                }
                Reply::Unlocked(res) => {
                    self.unlocking = false;
                    self.unlock_error = res.err();
                }
                Reply::Unconfigured => {
                    if self.setup.is_none() {
                        self.setup = Some(Setup::default());
                        let _ = self.tx.send(Req::Compat);
                    }
                }
                r @ (Reply::Compat(_) | Reply::Devices(_) | Reply::Pair(_)) => {
                    let next = self.setup.as_mut().map(|s| s.on_reply(r)).unwrap_or_default();
                    for req in next {
                        let _ = self.tx.send(req);
                    }
                }
                Reply::Sent(res) => {
                    self.sending = false;
                    self.focus_input = true;
                    match res {
                        Ok(()) => self.draft.clear(),
                        Err(e) => self.send_error = Some(e),
                    }
                }
            }
        }
        // Locked history is unlocked without being asked, once: after a dismissed prompt it's the button.
        if self.locked().is_some() && !self.unlock_tried {
            self.unlock();
        }
        self.tick(ctx);
        self.mark_read();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.escape(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let pal = rustop_common::cur();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                if let Some(setup) = self.setup.take() {
                    return self.setup(ui, setup);
                }
                // A conversation that left the list (deleted, or the daemon went away) closes.
                match self.open_thread().cloned() {
                    Some(t) => self.thread(ui, &t),
                    None => {
                        self.open = None;
                        self.list(ui);
                    }
                }
            });
    }
}

/// The title, with one line of status and the window buttons at the right.
fn header(ui: &mut egui::Ui, status: &str, color: Color32, detached: &Cell<bool>) {
    ui.horizontal(|ui| {
        ui.set_height(HEADER);
        ui.label(RichText::new("Messages").size(17.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            rustop_common::window_buttons(ui, NAME, detached);
            ui.add(Label::new(RichText::new(status).size(12.5).color(color)).truncate()).on_hover_text(status);
        });
    });
}

fn tone_color(t: Tone) -> Color32 {
    let pal = rustop_common::cur();
    match t {
        Tone::Good => pal.ok,
        Tone::Warn => pal.warn,
        Tone::Bad => pal.error,
    }
}

/// The back button: a chevron drawn in the middle of the button, not a font glyph, which
/// sits off-centre and thin.
fn back_button(ui: &mut egui::Ui) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(vec2(26.0, 22.0)));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Back"));
    let ink = ui.style().interact(&resp).fg_stroke.color;
    let c = resp.rect.center();
    let points = vec![c + vec2(2.5, -5.0), c + vec2(-2.5, 0.0), c + vec2(2.5, 5.0)];
    ui.painter().add(egui::Shape::line(points, Stroke::new(2.0, ink)));
    resp.on_hover_text("Back (Esc)")
}

/// One conversation: unread dot, name and time, then the newest message.
fn row(ui: &mut egui::Ui, t: &Thread) -> egui::Response {
    let pal = rustop_common::cur();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let fill = if resp.hovered() { pal.surface } else { pal.bg };
    let dim = pal.on(fill, pal.dim);
    p.rect_filled(rect, 6.0, fill);
    let (top, bottom) = (rect.top() + 14.0, rect.bottom() - 13.0);
    if t.unread() {
        p.circle_filled(egui::pos2(rect.left() + 8.0, top), 3.5, pal.on(fill, pal.accent));
    }
    let right = rect.right() - 8.0;
    let time = p.text(
        egui::pos2(right, top),
        Align2::RIGHT_CENTER,
        wire::when(&t.last_ts, false),
        FontId::proportional(11.5),
        dim,
    );
    let x = rect.left() + 18.0;
    clipped(ui, egui::pos2(x, top), time.left() - 8.0 - x, &t.name, 14.5, pal.text);
    if let Some(m) = t.messages.last() {
        let body = m.body.split_whitespace().collect::<Vec<_>>().join(" ");
        let preview = if m.outgoing { format!("You: {body}") } else { body };
        clipped(ui, egui::pos2(x, bottom), right - x, &preview, 12.5, dim);
    }
    resp
}

/// One line of text, vertically centred on `at` and cut off with … at `width`.
fn clipped(ui: &egui::Ui, at: egui::Pos2, width: f32, text: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(egui::pos2(at.x, at.y - galley.size().y / 2.0), galley, color);
}

/// One message: mine on the right, theirs on the left with the sender's name in a group.
fn bubble(ui: &mut egui::Ui, m: &wire::Message) {
    let t = rustop_common::cur();
    const PAD: i8 = 9;
    let time = wire::when(&m.timestamp, true);
    let width = |text: &str, size: f32| {
        ui.fonts_mut(|f| f.layout(text.to_owned(), FontId::proportional(size), t.text, BUBBLE)).size().x
    };
    // Measured first: a bubble on the right has to know its width to start there.
    let inner = width(&m.body, 13.5).max(width(&time, 10.5)).max(width(&m.sender, 11.5));
    let fill = if m.outgoing { t.raised } else { t.surface };
    ui.horizontal(|ui| {
        if m.outgoing {
            ui.add_space((ui.available_width() - inner - 2.0 * f32::from(PAD)).max(0.0));
        }
        egui::Frame::new().fill(fill).corner_radius(8.0).inner_margin(egui::Margin::symmetric(PAD, 6)).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_max_width(inner);
                ui.spacing_mut().item_spacing.y = 2.0;
                if !m.sender.is_empty() {
                    ui.label(RichText::new(&m.sender).size(11.5).color(t.on(fill, t.blue)));
                }
                ui.add(Label::new(RichText::new(&m.body).size(13.5)).wrap());
                ui.label(RichText::new(time).size(10.5).color(t.on(fill, t.dim)));
            });
        });
    });
}

/// Refocus refreshes at most this often; the daemon's change signals do the rest.
const REFOCUS_EVERY: Duration = Duration::from_secs(10);

fn refocus_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= REFOCUS_EVERY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refocus_rate_limited() {
        let t = Instant::now();
        assert!(refocus_due(None, t));
        assert!(!refocus_due(Some(t), t + Duration::from_secs(9)));
        assert!(refocus_due(Some(t), t + Duration::from_secs(10)));
    }
}
