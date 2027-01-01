use crate::pictures::{self, Pic, Pics};
use crate::worker::{self, Reply, Req};
use rustop_common::{colour_emoji, dialog::markup, emoji, links};
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Align, Align2, Color32, FontId, Galley, Label, Layout, RichText, Sense, Stroke, Vec2, vec2};
use signal_panel::wire::{self, Chat, Entry, Image, Message, Quote, Status, Store, Tally};
use std::cell::Cell;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// For `<NAME>-detach`.
const NAME: &str = "signal-panel";
const MARGIN: f32 = 12.0;
const GAP: f32 = 6.0;
const HEADER: f32 = 32.0; // the window buttons'
const ROW_H: f32 = 46.0;
/// The widest a message bubble's text gets.
const BUBBLE: f32 = 250.0;
/// The tallest a picture in one gets.
const PICTURE_H: f32 = 320.0;
/// How tall the picture waiting to be sent is shown.
const ATTACHED_H: f32 = 64.0;
// shortcut: a conversation shows its newest messages only, all laid out on every frame;
// lay out just the visible ones (and load older on scroll) if more are wanted.
const SHOWN: usize = 200;
/// The buttons beside a bubble, squares.
const SIDE: f32 = 24.0;
/// The bar at the left of a quote, and the space after it.
const QUOTE_BAR: f32 = 3.0;
const QUOTE_GAP: f32 = 6.0;
/// The tallest a quoted picture gets.
const THUMB_H: f32 = 40.0;
/// How long the original of a quote is lit after a jump to it, in seconds.
const LIT: f64 = 1.2;
/// Stands in for an emoji that egui has no glyph for.
const NO_GLYPH: &str = "•";
const COMMON: [&str; 6] = ["❤️", "👍", "👎", "😂", "😮", "😢"];
const PICKER_W: f32 = 336.0;
/// A row of the picker's results, and how tall the list of them is.
const EMOJI_H: f32 = 36.0;
const EMOJIS_H: f32 = 5.0 * EMOJI_H;
pub const WIDTH: f32 = 380.0;
/// The sway rule's height is `HEIGHT` plus the border's 3 px.
pub const HEIGHT: f32 = 520.0;

pub struct App {
    /// None in the tests: it asks sway.
    focus: Option<rustop_common::Focus>,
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
    /// The picture to go with it, and whether it was pasted: then its file is the panel's
    /// own, deleted once sent. One chosen in the file browser is never touched.
    // shortcut: one picture a message; make this a list if more are wanted.
    attached: Option<(PathBuf, bool)>,
    /// The file browser is open.
    browsing: bool,
    /// How many pictures have been pasted: each gets a file name of its own.
    pastes: u32,
    /// The key of the conversation a message is on its way out to.
    sending: Option<String>,
    send_error: Option<String>,
    /// The `ts` of the message the draft answers.
    replying: Option<i64>,
    /// The `ts` of the message a click on a quote goes to, for the frame that scrolls there.
    jump: Option<i64>,
    /// The message it went to, and when that stops being lit, in egui's time.
    lit: Option<(i64, f64)>,
    /// The emoji picker, while it is open.
    reacting: Option<Picker>,
    /// Reactions on their way out.
    unanswered: usize,
    /// Links the portal has not answered for yet: it may be asking with which program.
    opening: usize,
    /// Who a conversation can be started with, from signald.
    directory: Vec<Entry>,
    /// The new-message view's search text; None while that view isn't shown.
    picking: Option<String>,
    /// Who was picked there, while the conversation with them has no message yet.
    fresh: Option<Entry>,
    focus_input: bool,
    /// The conversation and newest message signald was last told were read, so it is told once.
    marked: Option<(String, i64)>,
    /// The open conversation's pictures.
    pics: Pics,
    /// The Detach button was used (one-way): the window is a column now, and only its
    /// Close button closes it.
    detached: Cell<bool>,
}

/// The emoji picker for one message.
struct Picker {
    /// The message's `ts`.
    ts: i64,
    text: String,
    /// What `text` finds, searched for only when it changes.
    found: Vec<&'static str>,
}

impl Picker {
    fn new(ts: i64) -> Picker {
        Picker { ts, text: String::new(), found: find("") }
    }
}

/// Only emoji with a word that starts as typed: Enter sends the first to someone, so a loose
/// match is no match here.
fn find(text: &str) -> Vec<&'static str> {
    emoji::search(text, &|_| 0).into_iter().map(|(e, _)| e).filter(|e| emoji::distance(text, e) < 3).collect()
}

/// Whether picking `emoji` takes my reaction back: it is the one I have there.
fn toggle(tallies: &[Tally], emoji: &str) -> bool {
    tallies.iter().any(|t| t.mine && wire::same_emoji(&t.emoji, emoji))
}

/// What Escape does next in a conversation or a view.
#[derive(Debug, PartialEq)]
enum Step {
    ClosePicker,
    /// Nothing, to show whether the message went out.
    Stay,
    DropQuote,
    DropDraft,
    Back,
}

fn step(picker: bool, sending: bool, quote: bool, draft: bool) -> Step {
    match (picker, sending, quote, draft) {
        (true, ..) => Step::ClosePicker,
        (_, true, ..) => Step::Stay,
        (_, _, true, _) => Step::DropQuote,
        (.., true) => Step::DropDraft,
        _ => Step::Back,
    }
}

/// A quote as it is drawn.
#[derive(Debug, PartialEq)]
struct Quoted {
    /// Its first line: who is quoted.
    name: String,
    text: String,
    photo: bool,
    /// The quoted picture, where the original is here.
    picture: Option<Image>,
    /// The original's `ts`, if it is among the messages shown: a click goes there.
    target: Option<i64>,
}

/// The quote `q` in conversation `c`, of which `shown` are the messages on screen.
fn quoted(store: &Store, c: &Chat, shown: &[Message], q: &Quote) -> Quoted {
    let original = c.named(q.ts);
    Quoted {
        name: store.quoted_name(c, q),
        text: q.text.clone(),
        photo: q.photo,
        picture: original.filter(|_| q.photo).and_then(|m| m.images.first()).cloned(),
        target: original.map(|m| m.ts).filter(|ts| shown.iter().any(|m| m.ts == *ts)),
    }
}

/// The open conversation as one frame draws it.
struct View {
    key: String,
    name: String,
    /// The newest `SHOWN`.
    messages: Vec<Shown>,
    /// What the draft answers, if the original is still here.
    replying: Option<Quoted>,
}

/// A message as it is drawn.
struct Shown {
    m: Message,
    /// The name to put over it (empty: none).
    sender: String,
    tallies: Vec<Tally>,
    quote: Option<Quoted>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        colour_emoji::colour_emoji(&cc.egui_ctx);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        App { focus: Some(rustop_common::Focus::new()), ..App::with(&cc.egui_ctx, tx, rx) }
    }

    fn with(ctx: &egui::Context, tx: Sender<Req>, rx: Receiver<Reply>) -> App {
        App {
            focus: None,
            tx,
            rx,
            store: None,
            status: None,
            open: None,
            draft: String::new(),
            draft_key: String::new(),
            attached: None,
            browsing: false,
            pastes: 0,
            sending: None,
            send_error: None,
            replying: None,
            jump: None,
            lit: None,
            reacting: None,
            unanswered: 0,
            opening: 0,
            directory: Vec::new(),
            picking: None,
            fresh: None,
            focus_input: false,
            marked: None,
            // Twice the points they are drawn at, to stay sharp on a scaled output.
            pics: Pics::new(ctx.clone(), [2 * BUBBLE as u32, 2 * PICTURE_H as u32]),
            detached: Cell::new(false),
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
        let store = self.store.as_ref()?;
        let Some(c) = self.open_chat() else {
            // Picked in the new-message view: a conversation that begins with what is sent.
            let e = self.fresh.as_ref().filter(|e| Some(&e.key) == self.open.as_ref())?;
            return Some(View { key: e.key.clone(), name: e.name.clone(), messages: Vec::new(), replying: None });
        };
        let tail = &c.messages[c.messages.len().saturating_sub(SHOWN)..];
        let label = |m: &Message| if c.group && !m.outgoing { store.sender_name(m).to_owned() } else { String::new() };
        let shown = |m: &Message| Shown { m: m.clone(), sender: label(m), tallies: store.tally(m), quote: m.quote.as_ref().map(|q| quoted(store, c, tail, q)) };
        let replying = self.replying.and_then(|ts| c.messages.iter().find(|m| m.ts == ts)).map(|m| {
            let who = if m.outgoing { "yourself" } else { store.sender_name(m) };
            Quoted { name: format!("Replying to {who}"), text: m.body.clone(), photo: !m.images.is_empty(), picture: m.images.first().cloned(), target: None }
        });
        Some(View { key: c.key.clone(), name: store.name(c).to_owned(), messages: tail.iter().map(shown).collect(), replying })
    }

    /// Drops the picture waiting to be sent, and its file if that was pasted.
    fn detach(&mut self) {
        if let Some((file, true)) = self.attached.take() {
            let _ = std::fs::remove_file(file);
        }
    }

    /// A picture pasted or chosen takes the place of the one before.
    fn attach(&mut self, file: PathBuf, pasted: bool) {
        self.detach();
        self.send_error = None;
        self.attached = Some((file, pasted));
        // The conversation was left meanwhile.
        if self.open.is_none() {
            self.detach();
        }
        // Enter sends it, wherever the keys went before.
        self.focus_input = true;
    }

    /// Ctrl+V with a picture on the clipboard, in a conversation: the worker fetches it.
    fn paste(&mut self, text: String) {
        self.pastes += 1;
        let to = rustop_common::runtime_dir().join(format!("signal-panel-{}-{}.png", std::process::id(), self.pastes));
        let _ = self.tx.send(Req::Paste { to, text });
    }

    fn show_chat(&mut self, key: String) {
        if self.draft_key != key {
            self.draft.clear();
            self.detach();
            self.replying = None;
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
                // signald went away with something on its way: whether it went out is unknown.
                // (When only signal-cli stops, signald answers the request itself.)
                if status.is_err() && std::mem::take(&mut self.unanswered) > 0 {
                    self.send_error = Some("signald stopped: check the phone before reacting again".into());
                }
                if status.is_err() && self.sending.take().is_some() {
                    self.send_error = Some("signald stopped: check the phone before sending again".into());
                }
                self.status = Some(status);
            }
            Reply::Event(ev) => {
                if let Some(store) = &mut self.store {
                    store.apply(&ev);
                }
            }
            Reply::Directory(entries) => self.directory = entries,
            Reply::Sent(res) => {
                // The message itself arrives as an event, like any other.
                let asked = self.sending.take();
                self.focus_input = true;
                match res {
                    Ok(chat) => {
                        self.draft.clear();
                        self.detach();
                        self.replying = None;
                        // A number becomes the person's own key with the first message: follow it.
                        if asked.is_some() && self.open == asked {
                            self.draft_key = chat.clone();
                            self.open = Some(chat);
                        }
                    }
                    Err(e) => self.send_error = Some(e),
                }
            }
            Reply::Reacted(res) => {
                // One that couldn't be written is answered after signald's end has zeroed the count.
                self.unanswered = self.unanswered.saturating_sub(1);
                if let Err(e) = res {
                    self.send_error = Some(e);
                }
            }
            Reply::Opened(res) => {
                self.opening -= 1;
                if let Err(e) = res {
                    self.send_error = Some(e);
                }
            }
            Reply::Pasted(Ok(file)) => self.attach(file, true),
            // Not a picture after all: the text goes where a paste would have put it, or near.
            Reply::Pasted(Err(text)) if !text.is_empty() => self.draft.push_str(&text),
            Reply::Pasted(Err(_)) => self.send_error = Some("Can't paste the picture: wl-paste gave none".into()),
            Reply::Picked(picked) => {
                self.browsing = false;
                self.focus_input = true;
                match picked {
                    Ok(Some(file)) => self.attach(file, false),
                    Ok(None) => {}
                    Err(e) => self.send_error = Some(e),
                }
            }
        }
    }

    /// Closes after focus is lost, but only when sway focuses on click (see `rustop_common::Focus`)
    /// and nothing typed or being sent would be lost.
    fn tick(&mut self, ctx: &egui::Context) {
        let keep = self.detached.get() || self.opening > 0 || self.unanswered > 0 || self.reacting.as_ref().is_some_and(|p| !p.text.is_empty()) || self.sending.is_some() || !self.draft.is_empty() || self.attached.is_some() || self.browsing || self.picking.as_ref().is_some_and(|t| !t.is_empty());
        if let Some(focus) = &mut self.focus {
            focus.tick(ctx, keep);
        }
    }

    /// Reading a conversation has signald mark it read: here, on my other devices, and to
    /// the senders if the account sends read receipts. signald only does that while
    /// signal-cli is up, so it isn't asked before.
    fn mark_read(&mut self) {
        if !self.focus.as_ref().is_some_and(|f| f.focused()) || !self.connected() {
            return;
        }
        let Some(c) = self.open_chat().filter(|c| c.unread()) else { return };
        let mark = (c.key.clone(), c.last_ts());
        if self.marked.as_ref() != Some(&mark) {
            let _ = self.tx.send(Req::Read(mark.0.clone()));
            self.marked = Some(mark);
        }
    }

    /// Escape goes back one level: the emoji picker, the quote, typed text and a pasted picture, then the
    /// conversation or the new-message view, then the window.
    fn escape(&mut self, ctx: &egui::Context) {
        let open = self.open.is_some();
        match step(self.reacting.is_some(), self.sending.is_some(), open && self.replying.is_some(), open && (!self.draft.is_empty() || self.attached.is_some())) {
            Step::ClosePicker => {
                self.reacting = None;
                self.focus_input = true;
            }
            Step::Stay => {}
            Step::DropQuote => {
                self.replying = None;
                self.focus_input = true;
            }
            Step::DropDraft => {
                self.draft.clear();
                self.detach();
            }
            Step::Back => {
                if let Some(text) = &mut self.picking {
                    if text.is_empty() {
                        self.picking = None;
                    } else {
                        text.clear();
                    }
                } else if self.open.take().is_none() && !self.detached.get() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let new = match (self.trouble(), &self.status) {
            (Some(e), _) => header(ui, e, t.error, &self.detached),
            (None, Some(Ok(Status::Connected))) => header(ui, "Connected", t.ok, &self.detached),
            (None, _) => header(ui, "Connecting…", t.dim, &self.detached),
        };
        if new {
            self.start_picking();
        }
        let Some(store) = &self.store else { return };
        let chats = store.recent();
        if chats.is_empty() {
            // signal-cli keeps no history: only what has arrived since signald first ran is here.
            ui.label(RichText::new("No messages yet").color(t.dim));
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

    fn start_picking(&mut self) {
        self.picking = Some(String::new());
        self.focus_input = true;
    }

    /// The new-message view: a search field over everyone and every group signald lists.
    /// Enter takes the first row.
    fn pick(&mut self, ui: &mut egui::Ui, mut text: String) {
        let mut back = false;
        ui.horizontal(|ui| {
            ui.set_height(HEADER);
            back = rustop_common::back_button(ui).clicked();
            ui.label(RichText::new("New message").size(17.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| rustop_common::window_buttons(ui, NAME, &self.detached));
        });
        let t = rustop_common::cur();
        let field = egui::TextEdit::singleline(&mut text).hint_text("Name or +number").desired_width(f32::INFINITY);
        let resp = ui
            .scope(|ui| {
                // At rest a field has a button's fill; the outline tells them apart.
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.raised);
                ui.add(field)
            })
            .inner;
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if self.focus_input || enter {
            resp.request_focus();
            self.focus_input = false;
        }
        // A number typed in full that no one listed has: signald asks Signal whose it is
        // when the first message is sent.
        let typed = wire::phone(&text).filter(|n| !self.directory.iter().any(|e| &e.number == n));
        let typed = typed.map(|n| Entry { key: n.clone(), name: n.clone(), group: false, number: n });
        let rows: Vec<&Entry> = typed.iter().chain(wire::search(&self.directory, &text)).collect();
        if rows.is_empty() {
            let why = if self.directory.is_empty() { "No contacts from signal-cli yet" } else { "No one by that name" };
            ui.label(RichText::new(why).color(t.dim));
        }
        let mut chosen = rows.first().filter(|_| enter).map(|e| (*e).clone());
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for e in rows {
                let detail = if e.group { "Group" } else if e.key == e.name { "Find on Signal" } else { &e.number };
                if entry_row(ui, &e.name, detail).clicked() {
                    chosen = Some(e.clone());
                }
            }
        });
        match chosen {
            Some(e) => {
                self.show_chat(e.key.clone());
                self.fresh = Some(e);
            }
            None if back => {}
            None => self.picking = Some(text),
        }
    }

    fn chat(&mut self, ui: &mut egui::Ui, v: &View) {
        ui.horizontal(|ui| {
            ui.set_height(HEADER);
            if rustop_common::back_button(ui).clicked() {
                self.open = None;
            }
            // The buttons first, at the right; the name gets the width left of them.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                rustop_common::window_buttons(ui, NAME, &self.detached);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(RichText::new(&v.name).size(17.0)).truncate()));
            });
        });
        let now = ui.input(|i| i.time);
        let jump = self.jump.take();
        if jump.is_some() {
            self.lit = jump.map(|ts| (ts, now + LIT));
        }
        self.lit = self.lit.filter(|(_, until)| now < *until);
        if let Some((_, until)) = self.lit {
            ui.ctx().request_repaint_after_secs((until - now) as f32);
        }
        // Bottom up: the reply field keeps its place and the messages take the rest.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.composer(ui, v);
            // The original was deleted: what is typed may mean something else without it. Only now, so that Enter in
            // this same frame still names it, for signald to refuse; and not before a message on its way is answered.
            if self.sending.is_none() && v.replying.is_none() && self.replying.take().is_some() {
                // Below an error already there, which may say that the message went out after all.
                let gone = "The message you were answering is gone";
                self.send_error = Some(self.send_error.take().map_or_else(|| gone.into(), |e| format!("{e}\n{gone}")));
            }
            self.attachment(ui);
            self.reply_bar(ui, v);
            if let Some(e) = self.send_error.as_deref().or(self.trouble()) {
                ui.add(Label::new(RichText::new(e).size(12.5).color(rustop_common::cur().error)).wrap());
            }
            // Where the picker's button is, while it is open.
            let mut anchor = None;
            egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    for shown in &v.messages {
                        let m = &shown.m;
                        let is_open = |p: &Option<Picker>| p.as_ref().is_some_and(|p| p.ts == m.ts);
                        let (connected, open) = (self.connected(), is_open(&self.reacting));
                        // An id of its own, or a chip that comes or goes would change those below it.
                        let can = Can { react: connected, reply: connected && self.sending.is_none() };
                        let (clicked, button, bubble) = ui.push_id((m.ts, &m.sender), |ui| message(ui, shown, &mut self.pics, can, open)).inner;
                        if jump == Some(m.ts) {
                            ui.scroll_to_rect(bubble, Some(Align::Center));
                        }
                        if self.lit.is_some_and(|(ts, _)| ts == m.ts) {
                            ui.painter().rect_stroke(bubble, 8.0, Stroke::new(2.0, rustop_common::cur().accent), egui::StrokeKind::Inside);
                        }
                        match clicked {
                            Some(Clicked::Picture(name)) => self.send_error = view_picture(&name).err(),
                            Some(Clicked::Link(url)) => {
                                self.send_error = None;
                                self.opening += 1;
                                let _ = self.tx.send(Req::Open(url));
                            }
                            Some(Clicked::Chip(emoji)) => self.react(v, m.ts, &emoji),
                            Some(Clicked::React) => {
                                self.reacting = (!open).then(|| Picker::new(m.ts));
                                self.focus_input = true;
                            }
                            Some(Clicked::Reply) => {
                                self.replying = Some(m.ts);
                                self.focus_input = true;
                                ui.ctx().request_repaint();
                            }
                            Some(Clicked::Quote(ts)) => {
                                self.jump = Some(ts);
                                ui.ctx().request_repaint();
                            }
                            None => {}
                        }
                        if is_open(&self.reacting) {
                            anchor = button;
                        }
                    }
                });
            });
            self.picker(ui, v, anchor);
        });
    }

    /// Reacts to the message `ts` with `emoji`, or takes that back if it is what I have there.
    fn react(&mut self, v: &View, ts: i64, emoji: &str) {
        let remove = v.messages.iter().any(|s| s.m.ts == ts && toggle(&s.tallies, emoji));
        self.send_error = None;
        self.unanswered += 1;
        let _ = self.tx.send(Req::React { key: v.key.clone(), ts, emoji: emoji.to_owned(), remove });
    }

    /// The emoji picker at its button: the common ones, and a search over all of them. Enter
    /// takes the first that a search found. Without the button the message is gone, or signal-cli, and it closes.
    fn picker(&mut self, ui: &mut egui::Ui, v: &View, anchor: Option<egui::Rect>) {
        let Some(mut p) = self.reacting.take() else { return };
        let Some(mut anchor) = anchor else {
            self.focus_input = true;
            return;
        };
        // Started where its width fits: egui then only chooses between below and above, and
        // doesn't cover the button.
        anchor.min.x = anchor.min.x.min(ui.ctx().content_rect().right() - MARGIN - PICKER_W).max(MARGIN);
        let t = rustop_common::cur();
        let mut chosen = None;
        let popup = egui::Popup::new(egui::Id::unique(("react", p.ts)), ui.ctx().clone(), anchor, ui.layer_id()).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let popup = popup.width(PICKER_W).show(|ui| {
            ui.set_width(PICKER_W - ui.spacing().window_margin.sum().x);
            ui.spacing_mut().item_spacing.y = GAP;
            ui.columns(COMMON.len(), |columns| {
                for (ui, e) in columns.iter_mut().zip(COMMON) {
                    // Padded, the glyph would be wider than its column.
                    ui.spacing_mut().button_padding.x = 0.0;
                    let resp = ui.add_sized(vec2(ui.available_width(), 42.0), egui::Button::new(RichText::new(e).size(30.0)));
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, emoji::name(e)));
                    if resp.on_hover_text(emoji::name(e)).clicked() {
                        chosen = Some(e);
                    }
                }
            });
            // At rest a field has a button's fill; the outline tells them apart.
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.raised);
            let resp = ui.add(egui::TextEdit::singleline(&mut p.text).hint_text("Search emoji").desired_width(f32::INFINITY));
            if resp.changed() {
                p.found = find(&p.text);
            }
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // With nothing typed, Enter was meant for something else.
            if enter && !p.text.trim().is_empty() {
                chosen = p.found.first().copied();
            }
            if self.focus_input || enter {
                resp.request_focus();
                self.focus_input = false;
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            // Another search starts at its first result.
            egui::ScrollArea::vertical().id_salt(&p.text).max_height(EMOJIS_H).min_scrolled_height(EMOJIS_H).auto_shrink(false).show_rows(ui, EMOJI_H, p.found.len().max(1), |ui, rows| {
                if p.found.is_empty() {
                    ui.label(RichText::new("No emoji by that name").color(t.dim));
                }
                for e in p.found.get(rows).unwrap_or_default() {
                    if emoji_row(ui, e).clicked() {
                        chosen = Some(e);
                    }
                }
            });
        });
        if let Some(e) = chosen {
            self.react(v, p.ts, e);
            self.focus_input = true;
        } else if popup.is_some_and(|popup| !popup.response.should_close()) {
            self.reacting = Some(p);
        }
    }

    /// What the next message answers, and a button to drop that.
    fn reply_bar(&mut self, ui: &mut egui::Ui, v: &View) {
        let Some(q) = &v.replying else { return };
        let laid = lay_quote(ui, q, ui.available_width() - SIDE, rustop_common::cur().bg, &self.pics);
        // A row of a given height, for the same reason as the picture's below it.
        let row = vec2(ui.available_width(), laid.size.y);
        let drop = ui
            .allocate_ui_with_layout(row, Layout::right_to_left(Align::Min), |ui| {
                let resp = ui.add_enabled(self.sending.is_none(), egui::Button::new("×")).on_hover_text("Don't quote it (Esc)");
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, self.sending.is_none(), "Don't quote it"));
                draw_quote(ui, q, laid, ui.available_width(), &mut self.pics);
                resp.clicked()
            })
            .inner;
        if drop {
            self.replying = None;
            self.focus_input = true;
        }
    }

    /// The picture that goes out with the next message, small, and a button to drop it.
    fn attachment(&mut self, ui: &mut egui::Ui) {
        let Some((file, _)) = &self.attached else { return };
        // A full path is taken as it is: joined to the attachments directory, it stays itself.
        let pic = self.pics.get(&file.to_string_lossy());
        let size = match pic {
            Pic::Ready(texture) => texture.resolution_vec2() * (ATTACHED_H / texture.resolution_vec2().y).min(1.0),
            _ => Vec2::splat(ATTACHED_H),
        };
        // The row's height is given: one that grows wouldn't grow upwards, off the reply field.
        let remove = ui
            .allocate_ui_with_layout(vec2(ui.available_width(), size.y), Layout::left_to_right(Align::Max), |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                match pic {
                    Pic::Ready(texture) => egui::Image::from_texture((texture.id(), size)).corner_radius(6.0).paint_at(ui, rect),
                    _ => drop(ui.painter().rect_filled(rect, 6.0, rustop_common::cur().surface)),
                }
                ui.button("×").on_hover_text("Don't send the picture (Esc)").clicked()
            })
            .inner;
        // The file browser lists by name; what is in the file shows only now.
        if matches!(pic, Pic::Failed) {
            let name = file.file_name().unwrap_or(file.as_os_str()).to_string_lossy();
            self.send_error = Some(format!("{name} isn't a picture that can be sent"));
        }
        if remove || matches!(pic, Pic::Failed) {
            self.detach();
            self.focus_input = true;
        }
    }

    fn composer(&mut self, ui: &mut egui::Ui, v: &View) {
        let ready = self.connected() && self.sending.is_none();
        let hint = match (self.sending.is_some(), self.connected(), self.trouble()) {
            (true, _, _) => "Sending…",
            (_, true, _) if self.attached.is_some() => "Caption",
            (_, true, _) => "Message",
            (_, _, Some(_)) => "Not connected",
            _ => "Connecting…",
        };
        let field = egui::TextEdit::singleline(&mut self.draft).hint_text(hint).desired_width(f32::INFINITY);
        let outline = Stroke::new(1.0, rustop_common::cur().raised);
        let browsing = self.browsing;
        // A row of a given height, for the same reason as the picture's above it.
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let (browse, resp) = ui
            .allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                let browse = ui.add_enabled(!browsing, egui::Button::new("+")).on_hover_text("Attach a picture (or paste one: Ctrl+V)").clicked();
                // At rest a field has a button's fill; the outline tells them apart.
                ui.visuals_mut().widgets.inactive.bg_stroke = outline;
                (browse, ui.add_enabled(ready, field))
            })
            .inner;
        if browse {
            self.browsing = true;
            let _ = self.tx.send(Req::Browse);
        }
        if resp.changed() {
            self.send_error = None;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.focus_input = true;
            if !self.draft.trim().is_empty() || self.attached.is_some() {
                // The draft and the picture stay until signald says they went out.
                self.send_error = None;
                self.sending = Some(v.key.clone());
                let pictures = self.attached.iter().map(|(file, _)| file.to_string_lossy().into_owned()).collect();
                let _ = self.tx.send(Req::Send { key: v.key.clone(), body: self.draft.clone(), pictures, quote: self.replying });
            }
        }
        // While the picker is open the keys are its search field's.
        if self.focus_input && ready && self.reacting.is_none() {
            resp.request_focus();
            self.focus_input = false;
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
        // A picture pasted into a conversation is attached, not typed. The clipboard is read
        // again off this thread (`worker::paste_picture` says why).
        if self.open.is_some() && self.picking.is_none() && self.reacting.is_none() {
            i.events.retain(|e| {
                let text = match e {
                    egui::Event::PasteImage(_) => "",
                    egui::Event::Paste(text) if text.contains("<img") => text,
                    _ => return true,
                };
                self.paste(text.to_owned());
                false
            });
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.detach();
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(r) = self.rx.try_recv() {
            self.on_reply(r);
        }
        self.pics.poll(ctx);
        self.tick(ctx);
        self.mark_read();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.escape(ctx);
        }
        // From the list only: in a conversation the keys belong to the reply.
        if self.open.is_none() && self.picking.is_none() && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::N)) {
            self.start_picking();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(rustop_common::cur().bg).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                if let Some(text) = self.picking.take() {
                    return self.pick(ui, text);
                }
                match self.view() {
                    Some(v) => self.chat(ui, &v),
                    None => {
                        self.open = None;
                        self.reacting = None;
                        self.pics.clear();
                        self.list(ui);
                    }
                }
            });
    }
}

/// The title and the new-message button, with one line of status and the window buttons at
/// the right. True when the new-message button was clicked.
fn header(ui: &mut egui::Ui, status: &str, color: Color32, detached: &Cell<bool>) -> bool {
    ui.horizontal(|ui| {
        ui.set_height(HEADER);
        ui.label(RichText::new("Signal").size(17.0));
        let new = ui.button("+").on_hover_text("New message (Ctrl+N)").clicked();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            rustop_common::window_buttons(ui, NAME, detached);
            ui.add(Label::new(RichText::new(status).size(12.5).color(color)).truncate()).on_hover_text(status);
        });
        new
    })
    .inner
}

/// One person or group in the new-message view: the name, and under it what it is.
fn entry_row(ui: &mut egui::Ui, name: &str, detail: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if ui.is_rect_visible(rect) {
        let t = rustop_common::cur();
        let fill = if resp.hovered() { t.surface } else { t.bg };
        if resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, fill);
        }
        let (x, width) = (rect.left() + 18.0, rect.width() - 26.0);
        rustop_common::clipped(ui, egui::pos2(x, rect.top() + 14.0), width, name, 14.5, t.text);
        rustop_common::clipped(ui, egui::pos2(x, rect.bottom() - 13.0), width, detail, 12.5, t.on(fill, t.dim));
    }
    resp
}

/// Whether `e` is drawn in colour, or egui has a glyph for every part of it.
fn has_glyphs(ui: &egui::Ui, e: &str) -> bool {
    let font = FontId::proportional(14.5);
    colour_emoji::draws(e) || emoji::drawable(e, |c| ui.fonts_mut(|f| f.has_glyph(&font, c)))
}

/// One emoji in the picker: the glyph and its name.
fn emoji_row(ui: &mut egui::Ui, e: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), EMOJI_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, emoji::name(e)));
    let t = rustop_common::cur();
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, 6.0, t.surface);
    }
    let glyph = if has_glyphs(ui, e) { e } else { NO_GLYPH };
    ui.painter().text(egui::pos2(rect.left() + 24.0, rect.center().y), Align2::CENTER_CENTER, glyph, FontId::proportional(28.0), t.text);
    let x = rect.left() + 52.0;
    rustop_common::clipped(ui, egui::pos2(x, rect.center().y), rect.right() - 6.0 - x, emoji::name(e), 13.5, t.text);
    resp
}

/// One conversation: unread dot, name and time, then the newest message.
fn row(ui: &mut egui::Ui, c: &Chat, name: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let t = rustop_common::cur();
    let fill = if resp.hovered() { t.surface } else { t.bg };
    let dim = t.on(fill, t.dim);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, fill);
    }
    let (top, bottom) = (rect.top() + 14.0, rect.bottom() - 13.0);
    if c.unread() {
        p.circle_filled(egui::pos2(rect.left() + 8.0, top), 3.5, t.on(fill, t.accent));
    }
    let right = rect.right() - 8.0;
    let time = p.text(
        egui::pos2(right, top),
        Align2::RIGHT_CENTER,
        wire::when(c.last_ts(), false),
        FontId::proportional(11.5),
        dim,
    );
    let x = rect.left() + 18.0;
    rustop_common::clipped(ui, egui::pos2(x, top), time.left() - 8.0 - x, name, 14.5, t.text);
    if let Some(m) = c.messages.last() {
        let body = if m.body.is_empty() && !m.images.is_empty() { "Photo".to_owned() } else { m.body.split_whitespace().collect::<Vec<_>>().join(" ") };
        let preview = if m.outgoing { format!("You: {body}") } else { body };
        rustop_common::clipped(ui, egui::pos2(x, bottom), right - x, &preview, 12.5, dim);
    }
    resp
}

/// Shows a picture whole, in whatever the desktop opens pictures with.
fn view_picture(name: &str) -> Result<(), String> {
    let viewer = Command::new("xdg-open").arg(pictures::path(name)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut viewer = viewer.map_err(|e| format!("Can't open the picture: xdg-open: {e}"))?;
    // Waited for, so that it doesn't stay behind as a zombie.
    std::thread::spawn(move || viewer.wait());
    Ok(())
}

/// The size a picture is drawn at: its own, a pixel to the point, scaled down to fit a
/// bubble. Until it is decoded its size is what the sender said, so that the conversation
/// doesn't jump when it arrives.
fn picture_size(i: &Image, pic: Option<&Pic>) -> Vec2 {
    let own = match pic {
        Some(Pic::Ready(texture)) => texture.resolution_vec2(),
        _ if i.size[0] >= 1.0 && i.size[1] >= 1.0 => Vec2::from(i.size),
        _ => Vec2::splat(BUBBLE),
    };
    own * (BUBBLE / own.x).min(PICTURE_H / own.y).min(1.0)
}

/// What was clicked in a message.
enum Clicked {
    /// Its id.
    Picture(String),
    Link(String),
    /// A reaction's emoji.
    Chip(String),
    /// The button for the picker.
    React,
    /// The button that answers the message.
    Reply,
    /// A quote: its original's `ts`.
    Quote(i64),
}

/// What can be done to a message just now.
#[derive(Clone, Copy)]
struct Can {
    react: bool,
    /// Not while a message is on its way: a refused one would be tried again with another quote.
    reply: bool,
}

/// One message with its reactions, and the buttons beside it. Returns what was clicked, where
/// the picker's button is (None while there is none), and where the bubble is.
fn message(ui: &mut egui::Ui, shown: &Shown, pics: &mut Pics, can: Can, open: bool) -> (Option<Clicked>, Option<egui::Rect>, egui::Rect) {
    ui.spacing_mut().item_spacing.y = 3.0;
    let Shown { m, tallies, .. } = shown;
    let (mut clicked, bubble) = bubble(ui, shown, pics);
    if !tallies.is_empty() && let Some(emoji) = chips(ui, m.outgoing, tallies, can.react) {
        clicked = Some(Clicked::Chip(emoji));
    }
    let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), ui.min_rect().y_range());
    let near = ui.rect_contains_pointer(row);
    // On no layout: shown or not, nothing moves. The first is next to the bubble.
    let place = |n: f32| {
        let side = if m.outgoing { bubble.left() - (n + 1.0) * (4.0 + SIDE) } else { bubble.right() + 4.0 + n * (4.0 + SIDE) };
        egui::Rect::from_min_size(egui::pos2(side, bubble.center().y - SIDE / 2.0), Vec2::splat(SIDE))
    };
    let react = can.react.then(|| place(0.0));
    if let Some(rect) = react && side_button(ui, rect, "☺", "React", near, open) {
        clicked = Some(Clicked::React);
    }
    if can.reply && side_button(ui, place(1.0), "↩", "Reply", near, false) {
        clicked = Some(Clicked::Reply);
    }
    (clicked, react, bubble)
}

/// A button beside a bubble, drawn while the pointer is `near`, it has the focus or what it
/// opens is `open`; Tab reaches it always. True when it was clicked.
fn side_button(ui: &egui::Ui, rect: egui::Rect, glyph: &str, name: &str, near: bool, open: bool) -> bool {
    let resp = ui.interact(rect, ui.scope_id().with(name), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if near || resp.has_focus() || open {
        let look = ui.style().interact_selectable(&resp, open);
        ui.painter().rect(rect, 5.0, look.weak_bg_fill, look.bg_stroke, egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(20.0), rustop_common::cur().text);
    }
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    resp.on_hover_text(name).clicked()
}

/// A quote's lines and picture, measured.
struct LaidQuote {
    name: Arc<Galley>,
    text: Option<Arc<Galley>>,
    /// The picture's file and the size it is drawn at.
    thumb: Option<(String, Vec2)>,
    size: Vec2,
}

/// Lays the quote out within `width`, to be drawn on `fill`.
fn lay_quote(ui: &egui::Ui, q: &Quoted, width: f32, fill: Color32, pics: &Pics) -> LaidQuote {
    let t = rustop_common::cur();
    let thumb = q.picture.as_ref().filter(|i| !matches!(pics.peek(&i.id), Some(Pic::Failed))).map(|i| {
        let size = picture_size(i, pics.peek(&i.id));
        // A panorama leaves room for the text.
        (i.id.clone(), size * (THUMB_H / size.y).min(2.0 * THUMB_H / size.x).min(1.0))
    });
    let left = QUOTE_BAR + QUOTE_GAP + thumb.as_ref().map_or(0.0, |(_, size)| size.x + QUOTE_GAP);
    let lines = |text: String, size: f32, color: Color32, max_rows: usize| {
        let mut job = LayoutJob::simple(text, FontId::proportional(size), color, 0.0);
        job.wrap = TextWrapping { max_width: width - left, max_rows, ..Default::default() };
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let name = lines(q.name.clone(), 11.5, t.on(fill, t.blue), 1);
    // Two lines are all there is: none of them for a blank one.
    let words = q.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = match (q.photo && thumb.is_none(), words.is_empty()) {
        (true, true) => "Photo".to_owned(),
        (true, false) => format!("Photo · {words}"),
        _ => words,
    };
    let text = (!text.is_empty()).then(|| lines(text, 12.5, t.on(fill, t.dim), 2));
    let text_size = text.as_ref().map_or(Vec2::ZERO, |text| text.size());
    let height = (name.size().y + text_size.y).max(thumb.as_ref().map_or(0.0, |(_, size)| size.y));
    LaidQuote { size: vec2(left + name.size().x.max(text_size.x), height), name, text, thumb }
}

/// Draws the quote `width` wide. True when it was clicked, which it can be if its original is shown.
fn draw_quote(ui: &mut egui::Ui, q: &Quoted, laid: LaidQuote, width: f32, pics: &mut Pics) -> bool {
    let t = rustop_common::cur();
    let links = q.target.is_some();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, laid.size.y), if links { Sense::click() } else { Sense::hover() });
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect.with_max_x(rect.left() + QUOTE_BAR), 1.5, t.accent);
        let mut at = rect.min + vec2(QUOTE_BAR + QUOTE_GAP, 0.0);
        if let Some((file, size)) = &laid.thumb {
            let place = egui::Rect::from_min_size(at, *size);
            match pics.get(file) {
                Pic::Ready(texture) => egui::Image::from_texture((texture.id(), *size)).corner_radius(3.0).paint_at(ui, place),
                _ => drop(ui.painter().rect_filled(place, 3.0, t.bg)),
            }
            at.x += size.x + QUOTE_GAP;
        }
        let below = at + vec2(0.0, laid.name.size().y);
        ui.painter().galley(at, laid.name, t.text);
        if let Some(text) = laid.text {
            ui.painter().galley(below, text, t.text);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(rect.expand(3.0), 4.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
    }
    resp.widget_info(|| match links {
        true => egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Go to the message by {}", q.name)),
        false => egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{}: {}", q.name, q.text)),
    });
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    links && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A message's reactions under its bubble, one chip an emoji. Returns the emoji clicked.
fn chips(ui: &mut egui::Ui, outgoing: bool, tallies: &[Tally], connected: bool) -> Option<String> {
    const EMOJI: f32 = 26.0;
    const COUNT: f32 = 14.0;
    const ROUND: f32 = 9.0;
    let t = rustop_common::cur();
    ui.spacing_mut().item_spacing = Vec2::splat(4.0);
    ui.spacing_mut().button_padding = vec2(7.0, 1.0);
    // Where the colour font can't draw it: without its skin tone, or in the parts it is joined from, an emoji still says what it is;
    // the box egui draws for a glyph it lacks doesn't.
    // A heart may come without the mark that makes it an emoji and not text.
    let coloured = |e: &str| [e.to_owned(), format!("{e}\u{fe0f}")].into_iter().find(|e| colour_emoji::draws(e));
    let plain = |e: &str| e.replace(|c| matches!(c, '\u{200d}' | '\u{1f3fb}'..='\u{1f3ff}'), "");
    let parts: Vec<String> = tallies.iter().map(|tally| coloured(&tally.emoji).unwrap_or_else(|| plain(&tally.emoji))).collect();
    let drawn: Vec<bool> = parts.iter().map(|parts| has_glyphs(ui, parts)).collect();
    let texts: Vec<LayoutJob> = tallies
        .iter()
        .zip(parts.iter().zip(&drawn))
        .map(|(tally, (parts, drawn))| {
            let glyph = if *drawn { parts } else { NO_GLYPH };
            // The button's own colour, which greys with it.
            let format = |size| TextFormat { font_id: FontId::proportional(size), color: Color32::PLACEHOLDER, valign: Align::Center, ..Default::default() };
            let mut job = LayoutJob::default();
            job.append(glyph, 0.0, format(EMOJI));
            if tally.who.len() > 1 {
                job.append(&tally.who.len().to_string(), 5.0, format(COUNT));
            }
            job
        })
        .collect();
    // Measured first, as the bubble is: on the right the row has to know where to start.
    let chip = |text: &LayoutJob| ui.fonts_mut(|f| f.layout_job(text.clone())).size().x + 2.0 * 7.0 + 4.0;
    let width = (texts.iter().map(chip).sum::<f32>() - 4.0).ceil().min(BUBBLE);
    let mut clicked = None;
    ui.horizontal_top(|ui| {
        if outgoing {
            ui.add_space((ui.available_width() - width).max(0.0));
        }
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
            for ((tally, text), drawn) in tallies.iter().zip(texts).zip(drawn) {
                let button = egui::Button::new(text).corner_radius(ROUND);
                let (names, name) = (tally.who.join("\n"), emoji::name(&tally.emoji));
                let tip = if drawn { names } else { format!("{name}\n{names}") };
                let resp = ui.add_enabled(connected, button).on_hover_text(&tip).on_disabled_hover_text(&tip);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, connected, format!("{name}: {}", tally.who.join(", "))));
                // Painted over it: as the button's own it would make the chip larger.
                if tally.mine {
                    ui.painter().rect_stroke(resp.rect, ROUND, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
                }
                if resp.clicked() {
                    clicked = Some(tally.emoji.clone());
                }
            }
        });
    });
    clicked
}

/// A message's bubble: mine on the right, theirs on the left under `sender` (in a group).
/// Returns the quote, picture or link in it that was clicked, and where the bubble is.
fn bubble(ui: &mut egui::Ui, shown: &Shown, pics: &mut Pics) -> (Option<Clicked>, egui::Rect) {
    const PAD: i8 = 9;
    let Shown { m, sender, quote, .. } = shown;
    let t = rustop_common::cur();
    // A picture that can't be read is named after the text, as other attachments are.
    let (unread, drawn): (Vec<&Image>, Vec<&Image>) = m.images.iter().partition(|i| matches!(pics.peek(&i.id), Some(Pic::Failed)));
    let named: Vec<String> = unread.iter().map(|i| format!("[{}]", i.name)).collect();
    let body = [m.body.as_str()].into_iter().chain(named.iter().map(String::as_str)).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
    let sizes: Vec<Vec2> = drawn.iter().map(|i| picture_size(i, pics.peek(&i.id))).collect();
    let mut clicked = None;
    let foot = wire::when(m.ts, true);
    let width = |text: &str, size: f32| {
        ui.fonts_mut(|f| f.layout(text.to_owned(), FontId::proportional(size), t.text, BUBBLE)).size().x
    };
    let fill = if m.outgoing { t.raised } else { t.surface };
    let body = links::spans(&body, t.on(fill, t.accent));
    // Measured first: a bubble on the right has to know its width to start there.
    let body_width = ui.fonts_mut(|f| f.layout_job(markup::job(&body, 13.5, t.text, BUBBLE))).size().x;
    let quote = quote.as_ref().map(|q| (q, lay_quote(ui, q, BUBBLE, fill, pics)));
    let inner = sizes.iter().map(|size| size.x).chain(quote.iter().map(|(_, laid)| laid.size.x)).fold(body_width.max(width(&foot, 10.5)).max(width(sender, 11.5)), f32::max);
    let rect = ui.horizontal(|ui| {
        if m.outgoing {
            ui.add_space((ui.available_width() - inner - 2.0 * f32::from(PAD)).max(0.0));
        }
        egui::Frame::new().fill(fill).corner_radius(8.0).inner_margin(egui::Margin::symmetric(PAD, 6)).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_max_width(inner);
                ui.spacing_mut().item_spacing.y = 2.0;
                if !sender.is_empty() {
                    ui.label(RichText::new(sender).size(11.5).color(t.on(fill, t.blue)));
                }
                if let Some((q, laid)) = quote {
                    if draw_quote(ui, q, laid, inner, pics) {
                        clicked = q.target.map(Clicked::Quote);
                    }
                    ui.add_space(2.0);
                }
                for (i, size) in drawn.iter().zip(sizes) {
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    // Decoded once it has been scrolled to.
                    if ui.is_rect_visible(rect) {
                        match pics.get(&i.id) {
                            Pic::Ready(texture) => egui::Image::from_texture((texture.id(), size)).corner_radius(6.0).paint_at(ui, rect),
                            _ => drop(ui.painter().rect_filled(rect, 6.0, t.bg)),
                        }
                    }
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Picture {}", i.name)));
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open").clicked() {
                        clicked = Some(Clicked::Picture(i.id.clone()));
                    }
                }
                if !body.is_empty() && let (_, Some(url)) = markup::clickable(ui, &body, 13.5, true) {
                    clicked = Some(Clicked::Link(url.to_owned()));
                }
                ui.label(RichText::new(foot).size(10.5).color(t.on(fill, t.dim)));
            });
        }).response.rect
    }).inner;
    (clicked, rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picking_my_own_reaction_removes_it() {
        let tally = |emoji: &str, mine| Tally { emoji: emoji.into(), who: vec!["A name".into()], mine };
        let tallies = [tally("❤️", true), tally("👍", false)];
        assert!(toggle(&tallies, "❤️"));
        assert!(toggle(&tallies, "❤"), "the variation selector makes no difference");
        assert!(!toggle(&tallies, "👍"), "someone else's");
        assert!(!toggle(&tallies, "😂"));
    }

    #[test]
    fn escape_drops_the_quote_before_the_draft() {
        assert_eq!(step(true, true, true, true), Step::ClosePicker);
        assert_eq!(step(false, true, true, true), Step::Stay);
        assert_eq!(step(false, false, true, true), Step::DropQuote);
        assert_eq!(step(false, false, false, true), Step::DropDraft);
        assert_eq!(step(false, false, false, false), Step::Back);
    }

    #[test]
    fn a_quote_leads_to_its_original_only_where_that_is_shown() {
        let mut store = Store::default();
        for (ts, pictures) in [(1, json!([{"contentType": "image/png", "id": "a.png"}])), (2, json!([])), (3, json!([]))] {
            store.apply(&json!({"sent": {"chat": "x", "ts": ts, "body": "hi", "attachments": pictures}}));
        }
        // An edit: the quote may name that, and the original is still the message first sent at 2.
        store.apply(&json!({"envelope": {"syncMessage": {"sentMessage": {"destinationNumber": "x", "editMessage": {"targetSentTimestamp": 2, "dataMessage": {"timestamp": 9, "message": "ho"}}}}}}));
        let c = store.chat("x").unwrap();
        let of = |ts, photo| quoted(&store, c, &c.messages[1..], &Quote { ts, photo, text: "hi".into(), ..Default::default() });
        assert_eq!((of(2, false).target, of(9, false).target), (Some(2), Some(2)));
        assert_eq!(of(7, true), Quoted { name: "You".into(), text: "hi".into(), photo: true, picture: None, target: None }, "not here");
        let older = of(1, true);
        assert_eq!((older.target, older.picture.unwrap().id.as_str()), (None, "a.png"), "here, but not shown");
    }

    /// A panel without a window or signald, in a conversation with two messages from Alex, 1 and 2.
    struct Rig {
        ctx: egui::Context,
        app: App,
        asked: Receiver<Req>,
    }

    impl Rig {
        fn new() -> Rig {
            let ctx = egui::Context::default();
            let (tx, asked) = std::sync::mpsc::channel();
            let mut app = App::with(&ctx, tx, std::sync::mpsc::channel().1);
            app.on_reply(Reply::Loaded(Store::default()));
            app.on_reply(Reply::Status(Ok(Status::Connected)));
            let mut rig = Rig { ctx, app, asked };
            for (who, ts) in [("alex", 1), ("alex", 2), ("sam", 1)] {
                rig.receive(who, ts, json!({"message": "shall I?"}));
            }
            rig.app.show_chat("alex".into());
            rig
        }

        fn receive(&mut self, who: &str, ts: i64, mut data: serde_json::Value) {
            data["timestamp"] = json!(ts);
            self.app.on_reply(Reply::Event(json!({"envelope": {"sourceUuid": who, "sourceName": who, "timestamp": ts, "dataMessage": data}})));
        }

        fn delete(&mut self, ts: i64) {
            self.receive("alex", 9, json!({"remoteDelete": {"timestamp": ts}}));
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(WIDTH, HEIGHT)));
            let v = self.app.view().unwrap();
            self.ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| self.app.chat(ui, &v)).textures_delta.clear();
        }

        /// Types "yes" in answer to `ts`, with a picture.
        fn answer(&mut self, ts: i64) {
            self.app.replying = Some(ts);
            self.app.attached = Some(("/nowhere.png".into(), false));
            self.app.focus_input = true;
            self.frame(vec![]);
            self.frame(vec![egui::Event::Text("yes".into())]);
            assert_eq!(self.app.draft, "yes");
        }

        /// The quote of the message that Enter sends.
        fn enter(&mut self) -> Option<i64> {
            self.app.focus_input = true;
            self.frame(vec![]);
            self.press_enter()
        }

        fn press_enter(&mut self) -> Option<i64> {
            self.frame(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            match self.asked.try_iter().collect::<Vec<_>>().as_slice() {
                [Req::Send { body, pictures, quote, .. }] if body == "yes" && pictures.len() == 1 => *quote,
                other => panic!("not one send of what was typed: {other:?}"),
            }
        }

        fn refuse(&mut self) {
            self.app.on_reply(Reply::Sent(Err("no".into())));
            self.frame(vec![]);
        }

        /// The quote, whether what was typed and the picture are still there, and the error shown.
        fn state(&self) -> (Option<i64>, bool, Option<&str>) {
            (self.app.replying, self.app.draft == "yes" && self.app.attached.is_some(), self.app.send_error.as_deref())
        }
    }

    const GONE: Option<&str> = Some("The message you were answering is gone");
    const GONE_TOO: Option<&str> = Some("no\nThe message you were answering is gone");

    #[test]
    fn a_reply_keeps_its_quote_until_it_is_out() {
        let mut rig = Rig::new();
        rig.answer(1);
        assert_eq!(rig.enter(), Some(1));
        rig.refuse();
        assert_eq!(rig.state(), (Some(1), true, Some("no")));
        assert_eq!(rig.enter(), Some(1), "tried again");
        rig.app.on_reply(Reply::Sent(Ok("alex".into())));
        rig.frame(vec![]);
        assert_eq!(rig.state(), (None, false, None));

        rig.answer(1);
        rig.app.show_chat("sam".into());
        rig.frame(vec![]);
        assert_eq!(rig.state(), (None, false, None), "another conversation, which has a message 1 too");
    }

    #[test]
    fn a_reply_says_when_its_original_is_gone() {
        // While it is typed.
        let mut rig = Rig::new();
        rig.answer(1);
        rig.delete(1);
        rig.frame(vec![]);
        assert_eq!(rig.state(), (None, true, GONE));

        // As Enter is pressed: signald refuses it.
        rig.app.replying = Some(2);
        rig.app.focus_input = true;
        rig.frame(vec![]);
        rig.delete(2);
        assert_eq!(rig.press_enter(), Some(2));
        assert_eq!(rig.state(), (Some(2), true, None), "nothing is said before the answer");
        rig.refuse();
        assert_eq!(rig.state(), (None, true, GONE_TOO));
        assert_eq!(rig.enter(), None, "after the notice");

        // While it is on its way, refused for another reason, or sent.
        for sent in [false, true] {
            let mut rig = Rig::new();
            rig.answer(1);
            assert_eq!(rig.enter(), Some(1));
            rig.delete(1);
            rig.frame(vec![]);
            assert_eq!(rig.state(), (Some(1), true, None));
            if sent {
                rig.app.on_reply(Reply::Sent(Ok("alex".into())));
                rig.frame(vec![]);
                assert_eq!(rig.state(), (None, false, None));
            } else {
                rig.refuse();
                assert_eq!(rig.state(), (None, true, GONE_TOO));
            }
        }
    }

    #[test]
    fn a_new_conversation_has_nothing_gone() {
        let mut rig = Rig::new();
        rig.answer(1);
        rig.app.show_chat("dana".into());
        rig.app.fresh = Some(Entry { key: "dana".into(), name: "Dana".into(), group: false, number: String::new() });
        rig.frame(vec![]);
        assert_eq!(rig.state(), (None, false, None));
    }

    #[test]
    fn the_bar_shows_one_message_even_where_two_have_the_same_time() {
        let mut rig = Rig::new();
        for who in ["ann", "bob"] {
            rig.receive(who, 5, json!({"message": format!("by {who}"), "groupInfo": {"groupId": "g"}}));
        }
        rig.app.show_chat("g".into());
        rig.app.replying = Some(5);
        let bar = rig.app.view().unwrap().replying.unwrap();
        assert_eq!((bar.name.as_str(), bar.text.as_str()), ("Replying to ann", "by ann"), "the one signald quotes");
    }

    #[test]
    fn the_search_finds_what_was_typed_and_nothing_loose() {
        assert!(find("").len() > 1000, "everything, until something is typed");
        assert_eq!(find("fire")[0], "🔥");
        assert_eq!(find("sick"), Vec::<&str>::new(), "six o'clock has the letters, not the word");
    }
}
