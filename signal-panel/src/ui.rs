use crate::pictures::{self, Pic, Pics};
use crate::worker::{self, Reply, Req};
use rustop_common::{dialog::markup, links};
use eframe::egui::{self, Align, Align2, Color32, FontId, Label, Layout, RichText, Sense, Stroke, Vec2, vec2};
use signal_panel::wire::{self, Chat, Entry, Image, Message, Status, Store};
use std::cell::Cell;
use std::path::PathBuf;
use std::process::{Command, Stdio};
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
pub const WIDTH: f32 = 380.0;
/// The sway rule's height is `HEIGHT` plus the border's 3 px.
pub const HEIGHT: f32 = 520.0;

pub struct App {
    focus: rustop_common::Focus,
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

/// The open conversation as one frame draws it.
struct View {
    key: String,
    name: String,
    /// The newest `SHOWN`, each with the name to put over it (empty: none).
    messages: Vec<(Message, String)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        App {
            focus: rustop_common::Focus::new(),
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
            opening: 0,
            directory: Vec::new(),
            picking: None,
            fresh: None,
            focus_input: false,
            marked: None,
            // Twice the points they are drawn at, to stay sharp on a scaled output.
            pics: Pics::new(cc.egui_ctx.clone(), [2 * BUBBLE as u32, 2 * PICTURE_H as u32]),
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
            return Some(View { key: e.key.clone(), name: e.name.clone(), messages: Vec::new() });
        };
        let tail = &c.messages[c.messages.len().saturating_sub(SHOWN)..];
        let label = |m: &Message| if c.group && !m.outgoing { store.sender_name(m).to_owned() } else { String::new() };
        Some(View { key: c.key.clone(), name: store.name(c).to_owned(), messages: tail.iter().map(|m| (m.clone(), label(m))).collect() })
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
                        // A number becomes the person's own key with the first message: follow it.
                        if asked.is_some() && self.open == asked {
                            self.draft_key = chat.clone();
                            self.open = Some(chat);
                        }
                    }
                    Err(e) => self.send_error = Some(e),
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
        let keep = self.detached.get() || self.opening > 0 || self.sending.is_some() || !self.draft.is_empty() || self.attached.is_some() || self.browsing || self.picking.as_ref().is_some_and(|t| !t.is_empty());
        self.focus.tick(ctx, keep);
    }

    /// Reading a conversation has signald mark it read: here, on my other devices, and to
    /// the senders if the account sends read receipts. signald only does that while
    /// signal-cli is up, so it isn't asked before.
    fn mark_read(&mut self) {
        if !self.focus.focused() || !self.connected() {
            return;
        }
        let Some(c) = self.open_chat().filter(|c| c.unread()) else { return };
        let mark = (c.key.clone(), c.last_ts());
        if self.marked.as_ref() != Some(&mark) {
            let _ = self.tx.send(Req::Read(mark.0.clone()));
            self.marked = Some(mark);
        }
    }

    /// Escape goes back one level: typed text and a pasted picture, then the conversation or
    /// the new-message view, then the window.
    fn escape(&mut self, ctx: &egui::Context) {
        if self.sending.is_some() {
            // Stay to show whether the message went out.
        } else if let Some(text) = &mut self.picking {
            if text.is_empty() {
                self.picking = None;
            } else {
                text.clear();
            }
        } else if self.open.is_some() && (!self.draft.is_empty() || self.attached.is_some()) {
            self.draft.clear();
            self.detach();
        } else if self.open.take().is_none() && !self.detached.get() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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
        // Bottom up: the reply field keeps its place and the messages take the rest.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.composer(ui, v);
            self.attachment(ui);
            if let Some(e) = self.send_error.as_deref().or(self.trouble()) {
                ui.add(Label::new(RichText::new(e).size(12.5).color(rustop_common::cur().error)).wrap());
            }
            egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    for (m, sender) in &v.messages {
                        match bubble(ui, m, sender, &mut self.pics) {
                            Some(Clicked::Picture(name)) => self.send_error = view_picture(&name).err(),
                            Some(Clicked::Link(url)) => {
                                self.send_error = None;
                                self.opening += 1;
                                let _ = self.tx.send(Req::Open(url));
                            }
                            None => {}
                        }
                    }
                });
            });
        });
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
                let _ = self.tx.send(Req::Send { key: v.key.clone(), body: self.draft.clone(), pictures });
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
        // A picture pasted into a conversation is attached, not typed. The clipboard is read
        // again off this thread (`worker::paste_picture` says why).
        if self.open.is_some() && self.picking.is_none() {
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
}

/// One message: mine on the right, theirs on the left under `sender` (in a group), with
/// the reactions it got after the time. Returns the picture or link in it that was clicked.
fn bubble(ui: &mut egui::Ui, m: &Message, sender: &str, pics: &mut Pics) -> Option<Clicked> {
    const PAD: i8 = 9;
    let t = rustop_common::cur();
    // A picture that can't be read is named after the text, as other attachments are.
    let (unread, drawn): (Vec<&Image>, Vec<&Image>) = m.images.iter().partition(|i| matches!(pics.peek(&i.id), Some(Pic::Failed)));
    let named: Vec<String> = unread.iter().map(|i| format!("[{}]", i.name)).collect();
    let body = [m.body.as_str()].into_iter().chain(named.iter().map(String::as_str)).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
    let sizes: Vec<Vec2> = drawn.iter().map(|i| picture_size(i, pics.peek(&i.id))).collect();
    let mut clicked = None;
    let reactions: Vec<&str> = m.reactions.iter().map(|(_, emoji)| emoji.as_str()).collect();
    let foot = format!("{}  {}", wire::when(m.ts, true), reactions.join(" "));
    let foot = foot.trim_end();
    let width = |text: &str, size: f32| {
        ui.fonts_mut(|f| f.layout(text.to_owned(), FontId::proportional(size), t.text, BUBBLE)).size().x
    };
    let fill = if m.outgoing { t.raised } else { t.surface };
    let body = links::spans(&body, t.on(fill, t.accent));
    // Measured first: a bubble on the right has to know its width to start there.
    let body_width = ui.fonts_mut(|f| f.layout_job(markup::job(&body, 13.5, t.text, BUBBLE))).size().x;
    let inner = sizes.iter().map(|size| size.x).fold(body_width.max(width(foot, 10.5)).max(width(sender, 11.5)), f32::max);
    ui.horizontal(|ui| {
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
        });
    });
    clicked
}
