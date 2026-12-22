use crate::worker::{self, Reply, Req};
use crate::{sway_focus, theme};
use eframe::egui::{self, Align, Align2, Color32, FontId, Label, Layout, RichText, Sense, vec2};
use signal_panel::wire::{self, Chat, Message, Status, Store};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

const MARGIN: f32 = 12.0;
const GAP: f32 = 6.0;
const HEADER: f32 = 28.0;
const ROW_H: f32 = 46.0;
/// The widest a message bubble's text gets.
const BUBBLE: f32 = 250.0;
// shortcut: a conversation shows its newest messages only, all laid out on every frame;
// lay out just the visible ones (and load older on scroll) if more are wanted.
const SHOWN: usize = 200;
pub const WIDTH: f32 = 380.0;
/// The sway rule sizes the window the same.
pub const HEIGHT: f32 = 520.0;

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    tx: Sender<Req>,
    rx: Receiver<Reply>,
    /// The conversations; None until signald has sent its log.
    store: Option<Store>,
    /// signal-cli as signald has it; Err: why signald can't be reached. None until either is known.
    status: Option<Result<Status, String>>,
    /// Key of the conversation shown; None shows the list.
    open: Option<String>,
    /// The reply being typed, and the conversation it belongs to.
    draft: String,
    draft_key: String,
    /// A message is on its way out.
    sending: bool,
    send_error: Option<String>,
    focus_input: bool,
    /// The conversation and newest message signald was last told were read, so it is told once.
    marked: Option<(String, i64)>,
}

/// The open conversation as one frame draws it.
struct View {
    key: String,
    name: String,
    /// The newest `SHOWN`, each with the name to put over it (empty: none).
    messages: Vec<(Message, String)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        cc.egui_ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            tx,
            rx,
            store: None,
            status: None,
            open: None,
            draft: String::new(),
            draft_key: String::new(),
            sending: false,
            send_error: None,
            focus_input: false,
            marked: None,
        }
    }

    fn connected(&self) -> bool {
        matches!(self.status, Some(Ok(Status::Connected)))
    }

    /// Why nothing can be sent or received just now, if so.
    fn trouble(&self) -> Option<&str> {
        match &self.status {
            Some(Err(e)) | Some(Ok(Status::Failed(e))) => Some(e),
            _ => None,
        }
    }

    fn open_chat(&self) -> Option<&Chat> {
        self.store.as_ref()?.chat(self.open.as_ref()?)
    }

    fn view(&self) -> Option<View> {
        let (store, c) = (self.store.as_ref()?, self.open_chat()?);
        let tail = &c.messages[c.messages.len().saturating_sub(SHOWN)..];
        let label = |m: &Message| if c.group && !m.outgoing { store.sender_name(m).to_owned() } else { String::new() };
        Some(View { key: c.key.clone(), name: store.name(c).to_owned(), messages: tail.iter().map(|m| (m.clone(), label(m))).collect() })
    }

    fn show_chat(&mut self, key: String) {
        if self.draft_key != key {
            self.draft.clear();
            self.draft_key = key.clone();
        }
        self.send_error = None;
        self.focus_input = true;
        self.open = Some(key);
    }

    fn on_reply(&mut self, r: Reply) {
        match r {
            Reply::Loaded(store) => self.store = Some(store),
            Reply::Status(status) => {
                // signald went away with a message on its way: whether it went out is unknown.
                // (When only signal-cli stops, signald answers the send itself.)
                if status.is_err() && std::mem::take(&mut self.sending) {
                    self.send_error = Some("signald stopped: check the phone before sending again".into());
                }
                self.status = Some(status);
            }
            Reply::Event(ev) => {
                if let Some(store) = &mut self.store {
                    store.apply(&ev);
                }
            }
            Reply::Sent(res) => {
                // The message itself arrives as an event, like any other.
                self.sending = false;
                self.focus_input = true;
                match res {
                    Ok(()) => self.draft.clear(),
                    Err(e) => self.send_error = Some(e),
                }
            }
        }
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus)
    /// and nothing typed or being sent would be lost.
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let now = Instant::now();
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, now);
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            let keep = self.sending || !self.draft.is_empty();
            if sway_focus::closes_on_blur(click_to_focus, keep, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !keep {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }

    /// Reading a conversation has signald mark it read: here, on my other devices, and to
    /// the senders if the account sends read receipts. signald only does that while
    /// signal-cli is up, so it isn't asked before.
    fn mark_read(&mut self) {
        if !self.focused || !self.connected() {
            return;
        }
        let Some(c) = self.open_chat().filter(|c| c.unread()) else { return };
        let mark = (c.key.clone(), c.last_ts());
        if self.marked.as_ref() != Some(&mark) {
            let _ = self.tx.send(Req::Read(mark.0.clone()));
            self.marked = Some(mark);
        }
    }

    /// Escape goes back one level: typed text, then the conversation, then the window.
    fn escape(&mut self, ctx: &egui::Context) {
        if self.sending {
            // Stay to show whether the message went out.
        } else if self.open.is_some() && !self.draft.is_empty() {
            self.draft.clear();
        } else if self.open.take().is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        match (self.trouble(), &self.status) {
            (Some(e), _) => header(ui, e, theme::RED),
            (None, Some(Ok(Status::Connected))) => header(ui, "Connected", theme::GREEN),
            (None, _) => header(ui, "Connecting…", theme::OVERLAY0),
        }
        let Some(store) = &self.store else { return };
        let chats = store.recent();
        if chats.is_empty() {
            // signal-cli keeps no history: only what has arrived since signald first ran is here.
            ui.label(RichText::new("No messages yet").color(theme::OVERLAY0));
        }
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for c in chats {
                if row(ui, c, store.name(c)).clicked() {
                    clicked = Some(c.key.clone());
                }
            }
        });
        if let Some(key) = clicked {
            self.show_chat(key);
        }
    }

    fn chat(&mut self, ui: &mut egui::Ui, v: &View) {
        ui.horizontal(|ui| {
            ui.set_height(HEADER);
            if ui.button("‹").on_hover_text("Back (Esc)").clicked() {
                self.open = None;
            }
            ui.add(Label::new(RichText::new(&v.name).size(17.0)).truncate());
        });
        // Bottom up: the reply field keeps its place and the messages take the rest.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.composer(ui, v);
            if let Some(e) = self.send_error.as_deref().or(self.trouble()) {
                ui.add(Label::new(RichText::new(e).size(12.5).color(theme::RED)).wrap());
            }
            egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    for (m, sender) in &v.messages {
                        bubble(ui, m, sender);
                    }
                });
            });
        });
    }

    fn composer(&mut self, ui: &mut egui::Ui, v: &View) {
        let ready = self.connected() && !self.sending;
        let hint = match (self.sending, self.connected(), self.trouble()) {
            (true, _, _) => "Sending…",
            (_, true, _) => "Message",
            (_, _, Some(_)) => "Not connected",
            _ => "Connecting…",
        };
        let field = egui::TextEdit::singleline(&mut self.draft).hint_text(hint).desired_width(f32::INFINITY);
        let resp = ui.add_enabled(ready, field);
        if resp.changed() {
            self.send_error = None;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.focus_input = true;
            if !self.draft.trim().is_empty() {
                // The draft stays in the field until signald says it went out.
                self.send_error = None;
                self.sending = true;
                let _ = self.tx.send(Req::Send { key: v.key.clone(), body: self.draft.clone() });
            }
        }
        if self.focus_input && ready {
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
        while let Ok(r) = self.rx.try_recv() {
            self.on_reply(r);
        }
        self.tick(ctx);
        self.mark_read();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.escape(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                match self.view() {
                    Some(v) => self.chat(ui, &v),
                    None => {
                        self.open = None;
                        self.list(ui);
                    }
                }
            });
    }
}

/// The title, with one line of status at the right.
fn header(ui: &mut egui::Ui, status: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.set_height(HEADER);
        ui.label(RichText::new("Signal").size(17.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(Label::new(RichText::new(status).size(12.5).color(color)).truncate()).on_hover_text(status);
        });
    });
}

/// One conversation: unread dot, name and time, then the newest message.
fn row(ui: &mut egui::Ui, c: &Chat, name: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, theme::SURFACE0);
    }
    let (top, bottom) = (rect.top() + 14.0, rect.bottom() - 13.0);
    if c.unread() {
        p.circle_filled(egui::pos2(rect.left() + 8.0, top), 3.5, theme::BLUE);
    }
    let right = rect.right() - 8.0;
    let time = p.text(
        egui::pos2(right, top),
        Align2::RIGHT_CENTER,
        wire::when(c.last_ts(), false),
        FontId::proportional(11.5),
        theme::OVERLAY0,
    );
    let x = rect.left() + 18.0;
    clipped(ui, egui::pos2(x, top), time.left() - 8.0 - x, name, 14.5, theme::TEXT);
    if let Some(m) = c.messages.last() {
        let body = m.body.split_whitespace().collect::<Vec<_>>().join(" ");
        let preview = if m.outgoing { format!("You: {body}") } else { body };
        clipped(ui, egui::pos2(x, bottom), right - x, &preview, 12.5, theme::OVERLAY0);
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

/// One message: mine on the right, theirs on the left under `sender` (in a group), with
/// the reactions it got after the time.
fn bubble(ui: &mut egui::Ui, m: &Message, sender: &str) {
    const PAD: i8 = 9;
    let reactions: Vec<&str> = m.reactions.iter().map(|(_, emoji)| emoji.as_str()).collect();
    let foot = format!("{}  {}", wire::when(m.ts, true), reactions.join(" "));
    let foot = foot.trim_end();
    let width = |text: &str, size: f32| {
        ui.fonts_mut(|f| f.layout(text.to_owned(), FontId::proportional(size), theme::TEXT, BUBBLE)).size().x
    };
    // Measured first: a bubble on the right has to know its width to start there.
    let inner = width(&m.body, 13.5).max(width(foot, 10.5)).max(width(sender, 11.5));
    let fill = if m.outgoing { theme::SURFACE1 } else { theme::SURFACE0 };
    ui.horizontal(|ui| {
        if m.outgoing {
            ui.add_space((ui.available_width() - inner - 2.0 * f32::from(PAD)).max(0.0));
        }
        egui::Frame::new().fill(fill).corner_radius(8.0).inner_margin(egui::Margin::symmetric(PAD, 6)).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_max_width(inner);
                ui.spacing_mut().item_spacing.y = 2.0;
                if !sender.is_empty() {
                    ui.label(RichText::new(sender).size(11.5).color(theme::BLUE));
                }
                ui.add(Label::new(RichText::new(&m.body).size(13.5)).wrap());
                ui.label(RichText::new(foot).size(10.5).color(theme::OVERLAY0));
            });
        });
    });
}
