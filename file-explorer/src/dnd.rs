//! Drag and drop of files through `wl_data_device`, which winit 0.30 does not have on Wayland: driven on
//! the window's own connection, from a thread and an event queue of this module's. A protocol error on
//! that connection ends the window, so every request here is guarded by what was heard before it.
//!
//! What sway does, which this goes by: while a drag is in flight no key reaches any program, and when it
//! ends sway gives the window with the keyboard its focus anew, with the keys held then; `cancelled` comes
//! after `dnd_finished`, and `leave` after `drop`; a seat's pointer comes and goes with its devices.

use std::collections::VecDeque;
use std::os::fd::{AsFd, AsRawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use rustop_common::pipe::{read_capped, write_timed};
use wayland_client::backend::{Backend, ObjectId, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
pub use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::WlDataDeviceManager,
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_keyboard::{self, WlKeyboard},
    wl_pointer::{self, WlPointer},
    wl_registry::WlRegistry,
    wl_seat::{self, WlSeat},
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};

use crate::clipboard::{self, URI_LIST};
use crate::portal;

/// The portal's types: a key with which the files are had from it, for a program in a sandbox. The second is the older name.
const TRANSFER: &str = "application/vnd.portal.filetransfer";
const FILES: &str = "application/vnd.portal.files";
/// What a drag of ours offers.
const OFFERED: [&str; 5] = [URI_LIST, "text/plain;charset=utf-8", "text/plain", TRANSFER, FILES];
/// What a drop is read as, the first that is offered.
const READ: [&str; 3] = [URI_LIST, TRANSFER, FILES];
/// How many bytes of a drop are taken, and how long its source may go silent, or a reader of ours.
const MOST: usize = 16 << 20;
const LIMIT_MS: i32 = 2000;
/// How long the keys held are waited for after a drop.
const KEYS: Duration = Duration::from_millis(100);
/// Shift and Ctrl among a keyboard's modifiers: the same bits in every keymap.
const SHIFT: u32 = 1;
const CTRL: u32 = 4;

/// What a drop does with the files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drop {
    Copy,
    Move,
    Link,
}

/// What a drop does by the keys held: a move on one file system and a copy across, unless they say otherwise.
pub fn action(same_fs: bool, ctrl: bool, shift: bool) -> Drop {
    match (ctrl, shift) {
        (true, true) => Drop::Link,
        (true, false) => Drop::Copy,
        (false, true) => Drop::Move,
        (false, false) if same_fs => Drop::Move,
        (false, false) => Drop::Copy,
    }
}

impl Drop {
    /// What the source is told: a link leaves its files where they are, as a copy does.
    pub fn told(self) -> DndAction {
        if self == Drop::Move { DndAction::Move } else { DndAction::Copy }
    }
}

/// What becomes of a drop into a folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    Do(Drop),
    /// A copy where a move is the rule, or what the keys ask for: no key could be seen while it could still be agreed
    /// with the source, which has no way of being asked.
    CopyUnseen,
    /// The user is asked, in a menu where it was let go.
    Ask,
    /// Nothing, and why if that is worth saying.
    Refuse(Option<&'static str>),
}

/// What a drop does: by the keys held as it is let go, which are None where they cannot be known (the window does not
/// have the keyboard); by whether it stays on its file system; and within what its source allows. Nothing is ever moved
/// without the keys being known, unless the source allows nothing else; and what a key asks for is not done another way.
///
/// `agreed` is what the source was told, and the status row said, while the drag was held: None while that is still
/// being made up. Once it is let go, no more is done than that: a copy or a link that was agreed on is never a move,
/// whatever keys arrive then.
pub fn decide(keys: Option<(bool, bool)>, same_fs: bool, actions: DndAction, agreed: Option<Drop>) -> Decision {
    match (by_keys(keys, same_fs, actions), agreed) {
        (Decision::Do(Drop::Move) | Decision::Ask, Some(Drop::Copy)) => Decision::CopyUnseen,
        (Decision::Do(Drop::Move) | Decision::Ask, Some(Drop::Link)) => Decision::Do(Drop::Link),
        (decision, _) => decision,
    }
}

fn by_keys(keys: Option<(bool, bool)>, same_fs: bool, actions: DndAction) -> Decision {
    let (copy, moved, ask) = (actions.contains(DndAction::Copy), actions.contains(DndAction::Move), actions.contains(DndAction::Ask));
    match keys {
        Some((ctrl, shift)) if ctrl || shift => match action(same_fs, ctrl, shift) {
            wanted if actions.contains(wanted.told()) => Decision::Do(wanted),
            _ if moved => Decision::Refuse(Some("These can only be moved")),
            _ if copy => Decision::Refuse(Some("These can only be copied")),
            _ => Decision::Refuse(None),
        },
        // No key is held, or none could be seen: the rule, or what the source allows in its place.
        _ => match (action(same_fs, false, false), copy, moved) {
            (_, false, false) => Decision::Refuse(None),
            (Drop::Move, true, true) if keys.is_none() => if ask { Decision::Ask } else { Decision::CopyUnseen },
            (Drop::Move, _, true) | (_, false, true) => Decision::Do(Drop::Move),
            (_, true, _) => Decision::Do(Drop::Copy),
        },
    }
}

/// What is sent for a drop whose files were read, once the window says what it did with them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Finish {
    /// `set_actions` with it, then `finish`: what was agreed on was to ask, and this is the answer.
    Chosen(DndAction),
    /// `finish`: what was agreed on was done.
    Done,
    /// Only `destroy`: nothing was done, or not what was agreed on, which can no longer be changed. To the source it is
    /// as if the drop was not taken, so it deletes nothing of its own for a move that was none.
    NotTaken,
}

/// By what was agreed on as it was let go, what the source allows, and what was done.
fn finishing(agreed: DndAction, allowed: DndAction, done: Option<DndAction>) -> Finish {
    match done.filter(|done| (*done == DndAction::Copy || *done == DndAction::Move) && allowed.contains(*done)) {
        Some(done) if agreed == DndAction::Ask => Finish::Chosen(done),
        Some(done) if agreed == done => Finish::Done,
        _ => Finish::NotTaken,
    }
}

/// What becomes of a drag as it is let go over the window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LetGo {
    /// The window's last answer was not to take it.
    Refused,
    /// Its source has not heard of the window's last answer yet, and will hear of it after the drop: what was agreed
    /// on is not what the source ends up with. Nothing is taken: a copy made here could be ended as a move there, and
    /// the source delete its files.
    TooSoon,
    /// This was agreed on, and is what the source knows.
    Agreed(DndAction),
}

/// `asked`: the action that the window's last answer put first, none if it refused; `told`: the one the compositor
/// has told of. They differ for the moment in which an answer is on its way, and the compositor (wlroots) still acts on
/// one that reaches it after the drop. Where what was agreed on is to ask, the last word is said with `finish` anyway.
fn let_go(asked: DndAction, told: DndAction) -> LetGo {
    match () {
        // (Nor is it taken before anything was agreed on at all, as ever: a source from before actions were said
        // never agrees on one.)
        _ if asked.is_empty() || told.is_empty() => LetGo::Refused,
        _ if told != asked && told != DndAction::Ask => LetGo::TooSoon,
        _ => LetGo::Agreed(told),
    }
}

/// What a drag of ours allows, by the keys held as it starts: no key is seen again until it ends.
fn offered(ctrl: bool, shift: bool) -> DndAction {
    match (ctrl, shift) {
        (true, _) => DndAction::Copy,
        (false, true) => DndAction::Move,
        (false, false) => DndAction::Copy | DndAction::Move | DndAction::Ask,
    }
}

/// The local files in a list of URIs.
pub fn uri_list_in(data: &[u8]) -> Vec<PathBuf> {
    clipboard::decode(&|_| Some(data.to_vec()), &[URI_LIST.into()]).map(|(paths, _)| paths).unwrap_or_default()
}

/// The files in one of the forms the clipboard has too.
fn plain(mime: &str, paths: &[PathBuf]) -> Option<Vec<u8>> {
    clipboard::encode(paths, false).into_iter().find(|(m, _)| *m == mime).map(|(_, data)| data)
}

/// What a drag's source sends as `mime`. It asks the portal: not for the UI's thread, nor the connection's.
fn sent(mime: &str, paths: &[PathBuf]) -> Option<Vec<u8>> {
    match mime {
        // (Without the zero that GTK ends its key with: GTK adds one itself, and Qt takes it for a letter.)
        TRANSFER | FILES => portal::transfer_key(paths).ok().map(String::into_bytes),
        mime => plain(mime, paths),
    }
}

/// The files that a source sends as `mime`, read to the end. It blocks, for `LIMIT_MS` at the most between two pieces.
fn read(from: std::io::PipeReader, mime: &str) -> Vec<PathBuf> {
    read_capped(from.into(), MOST, LIMIT_MS).map(|data| received(mime, &data)).unwrap_or_default()
}

/// The files of a drop that was read as `mime`. As `sent`.
fn received(mime: &str, data: &[u8]) -> Vec<PathBuf> {
    match mime {
        TRANSFER | FILES => std::str::from_utf8(data).ok().and_then(|key| portal::transfer_files(key).ok()).unwrap_or_default(),
        _ => uri_list_in(data),
    }
}

/// A drop that waits for `Dnd::finish`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropId(pub(crate) u64);

/// What the window hears. Positions are in egui's points.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A drag is over the window: as it enters, and as it moves. `own`: it is the one this window started;
    /// `files`: it has files to give; `actions`: what its source allows.
    Over { pos: egui::Pos2, own: bool, files: bool, actions: DndAction },
    /// Which files the drag over the window has: a moment after it entered, once its source has said.
    Files(Vec<PathBuf>),
    Left,
    /// It was let go over the window, there: said at once, before its files and the keys are known. `agreed` is what
    /// the compositor had agreed on with its source by then, which can be older than the window's last answer. `id` is
    /// the drop's, whose `Dropped` follows: another drag can be let go here before that.
    LetGo { id: DropId, pos: egui::Pos2, own: bool, agreed: DndAction },
    /// It was let go over the window before its source had heard what the window last answered: nothing is taken of
    /// it, and it is over.
    TooSoon,
    /// What was let go: its files (none: it had none after all, and is over), and the keys held (Ctrl, Shift) as they
    /// arrive right after that. None if they do not: the window does not have the keyboard.
    Dropped { id: DropId, pos: egui::Pos2, paths: Vec<PathBuf>, keys: Option<(bool, bool)>, actions: DndAction },
    /// Our own drag is no longer in flight: it was let go somewhere, or given up.
    Ended,
    /// The source of a drag of ours with these files has ended, which can be long after the drag: whoever took its
    /// drop has finished, and if `moved` says that it moves the files away; or nobody took it.
    Finished { paths: Vec<PathBuf>, moved: bool },
}

/// What a test's stand-in was asked to tell the compositor.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Start(Vec<PathBuf>, bool, bool),
    Accept(Option<DndAction>),
    Finish(DropId, Option<DndAction>),
}

pub struct Dnd {
    /// The compositor's side. A test's stand-in has none: what it would be told is only noted.
    live: Option<Live>,
    ctx: egui::Context,
    /// What was heard and not yet polled.
    events: VecDeque<Event>,
    /// A drag began: egui is to be told that the button is up, which the compositor never says.
    release: bool,
    /// Where a drag over the window went since egui was last told, and whether it left.
    moved: Option<egui::Pos2>,
    gone: bool,
    #[cfg(test)]
    pub told: Vec<Told>,
}

impl Dnd {
    /// None when the display is not Wayland's: then nothing drags, and nothing else changes.
    pub fn new(cc: &eframe::CreationContext) -> Option<Dnd> {
        let RawDisplayHandle::Wayland(display) = cc.display_handle().ok()?.as_raw() else { return None };
        let RawWindowHandle::Wayland(window) = cc.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: winit's wl_display, alive until the event loop ends; `Live`'s drop joins the thread
        // before that (eframe drops the App first), and nothing is sent once that thread has ended.
        let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) });
        // SAFETY: winit's wl_surface, a live proxy of the same display.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface.as_ptr().cast()) }.ok()?;
        let surface = WlSurface::from_id(&conn, id).ok()?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = mpsc::channel();
        let (woken, wake) = std::io::pipe().ok()?;
        let state = State { shared: shared.clone(), tx, ctx: cc.egui_ctx.clone(), surface, pointer: None, keyboard: None, selection: None, pointer_on_us: false, keys: Arc::default() };
        let thread = std::thread::Builder::new().name("dnd".into()).spawn(move || run(conn, state, woken)).ok()?;
        Some(Dnd::with(&cc.egui_ctx, Some(Live { shared, rx, wake, thread: Some(thread) })))
    }

    fn with(ctx: &egui::Context, live: Option<Live>) -> Dnd {
        Dnd {
            live,
            ctx: ctx.clone(),
            events: VecDeque::new(),
            release: false,
            moved: None,
            gone: false,
            #[cfg(test)]
            told: Vec::new(),
        }
    }

    /// For a window without a screen: it hears what `feed` says, and notes what it is asked.
    #[cfg(test)]
    pub fn standin(ctx: &egui::Context) -> Dnd {
        Dnd::with(ctx, None)
    }

    #[cfg(test)]
    pub fn feed(&mut self, event: Event) {
        self.hear(event);
    }

    fn hear(&mut self, event: Event) {
        match &event {
            Event::Over { pos, .. } => (self.moved, self.gone) = (Some(*pos), false),
            Event::Left => (self.moved, self.gone) = (None, true),
            // (Let go over the window, the pointer is still there, and the compositor says so itself.)
            Event::LetGo { .. } | Event::TooSoon => self.moved = None,
            Event::Files(_) | Event::Dropped { .. } | Event::Ended | Event::Finished { .. } => {}
        }
        self.events.push_back(event);
    }

    fn listen(&mut self) {
        let heard: Vec<Event> = self.live.iter().flat_map(|live| live.rx.try_iter()).collect();
        heard.into_iter().for_each(|event| self.hear(event));
    }

    /// Starts a drag of these files from the last press on the window: as a list of URIs, as text and through the
    /// portal, with the actions that the keys held allow (Ctrl: copy only; Shift: move only). False if it cannot be.
    pub fn start(&mut self, paths: &[PathBuf], ctrl: bool, shift: bool) -> bool {
        #[cfg(test)]
        self.told.push(Told::Start(paths.to_vec(), ctrl, shift));
        let started = !paths.is_empty() && self.live.as_ref().map_or(cfg!(test), |live| live.start(paths, ctrl, shift));
        self.release |= started;
        started
    }

    /// For `eframe::App::raw_input_hook`. After `start`: the button's release, which never comes from the compositor,
    /// and the pointer gone. While a drag is over the window: the pointer where the drag is.
    pub fn raw_input(&mut self, raw: &mut egui::RawInput) {
        self.listen();
        if std::mem::take(&mut self.release) {
            let (pos, modifiers) = self.ctx.input(|i| (i.pointer.interact_pos().or(i.pointer.latest_pos()).unwrap_or_default(), i.modifiers));
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers });
            raw.events.push(egui::Event::PointerGone);
        }
        // Once each: an event a frame would have the window drawn for ever.
        if let Some(pos) = self.moved.take() {
            raw.events.push(egui::Event::PointerMoved(pos));
        } else if std::mem::take(&mut self.gone) {
            raw.events.push(egui::Event::PointerGone);
        }
    }

    pub fn poll(&mut self) -> Option<Event> {
        self.listen();
        self.events.pop_front()
    }

    /// What letting go here would do, to be said whenever it changes; None refuses it.
    pub fn accept(&mut self, action: Option<DndAction>) {
        #[cfg(test)]
        self.told.push(Told::Accept(action));
        if let Some(live) = &self.live {
            live.accept(action);
        }
    }

    /// What was done with a drop; None if nothing was.
    pub fn finish(&mut self, id: DropId, action: Option<DndAction>) {
        #[cfg(test)]
        self.told.push(Told::Finish(id, action));
        if let Some(live) = &self.live {
            live.finish(id, action);
        }
    }
}

/// The thread on the window's connection, and what it shares with the window. Dropped, it wakes the thread and waits for it.
struct Live {
    shared: Arc<Mutex<Shared>>,
    rx: mpsc::Receiver<Event>,
    wake: std::io::PipeWriter,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::ops::Drop for Live {
    fn drop(&mut self) {
        use std::io::Write;
        let _ = self.wake.write_all(b"x");
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Wl {
    conn: Connection,
    qh: QueueHandle<State>,
    manager: WlDataDeviceManager,
    device: WlDataDevice,
    surface: WlSurface,
}

/// The drag over the window.
struct Incoming {
    offer: WlDataOffer,
    serial: u32,
    pos: egui::Pos2,
    /// What it is read as, if it has files.
    mime: Option<&'static str>,
    /// What its source allows.
    actions: DndAction,
    /// The action that the last answer put first; none: it was not to take it.
    asked: DndAction,
    /// Its files, once they are read.
    paths: Option<Vec<PathBuf>>,
    /// It is the drag this window started.
    own: bool,
}

/// A drop whose files were read, until the window says what it did with them.
struct Parked {
    id: u64,
    offer: WlDataOffer,
    /// What was agreed on as it was let go.
    action: DndAction,
    actions: DndAction,
}

/// Both threads use this: the window sends requests on the proxies, the connection's thread fills them in. No
/// request is sent but with this locked and `wl` there: once the thread has ended the connection may be gone.
#[derive(Default)]
struct Shared {
    wl: Option<Wl>,
    /// The last press on the window, until a drag is started from it.
    press: Option<u32>,
    /// A drag of our own is in flight: from its start until it is let go or given up.
    dragging: bool,
    incoming: Option<Incoming>,
    parked: Vec<Parked>,
    drops: u64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Live {
    fn start(&self, paths: &[PathBuf], ctrl: bool, shift: bool) -> bool {
        let mut sh = lock(&self.shared);
        // One at a time; and a press starts one drag.
        if sh.dragging {
            return false;
        }
        let Some(serial) = sh.press.take() else { return false };
        let Some(wl) = &sh.wl else { return false };
        let source = wl.manager.create_data_source(&wl.qh, Source { paths: paths.to_vec(), flying: AtomicBool::new(true), ended: AtomicBool::new(false), moved: AtomicBool::new(false) });
        OFFERED.iter().for_each(|mime| source.offer((*mime).into()));
        // Once: a second time is a protocol error.
        source.set_actions(offered(ctrl, shift));
        // No icon: sway shows none without a surface of its own.
        wl.device.start_drag(Some(&source), &wl.surface, None, serial);
        let _ = wl.conn.flush();
        sh.dragging = true;
        true
    }

    fn accept(&self, action: Option<DndAction>) {
        let mut sh = lock(&self.shared);
        let Shared { wl: Some(wl), incoming: Some(inc), .. } = &mut *sh else { return };
        // One action, and one that the source has: anything else is a protocol error, or agreed on as none.
        let action = action.filter(|a| (*a == DndAction::Copy || *a == DndAction::Move) && inc.actions.contains(*a));
        match (action, inc.mime) {
            (Some(action), Some(mime)) => {
                inc.offer.accept(inc.serial, Some(mime.into()));
                // Where the source lets us ask, the last word is said after the drop: only then are the keys known.
                let preferred = if inc.actions.contains(DndAction::Ask) { DndAction::Ask } else { action };
                inc.offer.set_actions(DndAction::Copy | DndAction::Move | DndAction::Ask, preferred);
                inc.asked = preferred;
            }
            _ => {
                inc.offer.accept(inc.serial, None);
                inc.offer.set_actions(DndAction::empty(), DndAction::empty());
                inc.asked = DndAction::empty();
            }
        }
        let _ = wl.conn.flush();
    }

    fn finish(&self, id: DropId, action: Option<DndAction>) {
        let mut sh = lock(&self.shared);
        let Some(at) = sh.parked.iter().position(|parked| parked.id == id.0) else { return };
        let parked = sh.parked.remove(at);
        let Some(wl) = &sh.wl else { return };
        match finishing(parked.action, parked.actions, action) {
            Finish::Chosen(action) => {
                parked.offer.set_actions(action, action);
                parked.offer.finish();
            }
            Finish::Done => parked.offer.finish(),
            Finish::NotTaken => {}
        }
        parked.offer.destroy();
        let _ = wl.conn.flush();
    }
}

/// The modifiers the keyboard last told of, how often it told, and whether the window has it.
#[derive(Default)]
struct Keys {
    held: AtomicU32,
    told: AtomicU32,
    ours: AtomicBool,
}

struct State {
    shared: Arc<Mutex<Shared>>,
    tx: mpsc::Sender<Event>,
    ctx: egui::Context,
    surface: WlSurface,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    /// The clipboard's offer, which a data device gets too: kept only to be destroyed for the next.
    selection: Option<WlDataOffer>,
    /// The pointer is over our surface.
    pointer_on_us: bool,
    keys: Arc<Keys>,
}

impl State {
    fn emit(&self, event: Event) {
        // The window is gone if nobody takes it.
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }

    /// Asks an offer's source for its data as `mime`: the end of the pipe to read it from, on a thread of its own, since
    /// the source may be slow, or be us, whose `send` the connection's thread dispatches.
    fn receive(&self, offer: &WlDataOffer, mime: &str, conn: &Connection) -> Option<std::io::PipeReader> {
        let (from, to) = std::io::pipe().ok()?;
        offer.receive(mime.into(), to.as_fd());
        let _ = conn.flush();
        Some(from) // ours of the other end is closed here, so the end comes when the source closes its own
    }

    /// Surface coordinates are egui's points but for its zoom.
    fn points(&self, x: f64, y: f64) -> egui::Pos2 {
        let zoom = f64::from(self.ctx.zoom_factor());
        egui::pos2((x / zoom) as f32, (y / zoom) as f32)
    }
}

fn run(conn: Connection, mut state: State, woken: std::io::PipeReader) {
    let Ok((globals, mut queue)) = registry_queue_init::<State>(&conn) else { return };
    let qh = queue.handle();
    // shortcut: the first seat only, bound once; a second seat or a replaced one is not followed.
    // (A seat is released from its version 5 on.)
    let (Ok(seat), Ok(manager)) = (globals.bind::<WlSeat, _, _>(&qh, 5..=7, ()), globals.bind::<WlDataDeviceManager, _, _>(&qh, 3..=3, ())) else { return };
    let device = manager.get_data_device(&seat, &qh, ());
    lock(&state.shared).wl = Some(Wl { conn: conn.clone(), qh: qh.clone(), manager, device: device.clone(), surface: state.surface.clone() });
    loop {
        // (A socket that is full for the moment is no end of the connection: what is left goes out with the next flush.)
        let full = |e: &WaylandError| matches!(e, WaylandError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock);
        if queue.dispatch_pending(&mut state).is_err() || queue.flush().is_err_and(|e| !full(&e)) {
            break;
        }
        // libwayland reads once every thread that prepared has come to read, so winit and we never lose events to each other.
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [
            libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: woken.as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: two valid pollfds for the duration of the call.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if fds[1].revents != 0 {
            break;
        }
        if n > 0 && fds[0].revents & libc::POLLIN != 0 {
            let _ = guard.read();
        } else if fds[0].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            break;
        }
    }
    // From here on nobody sends anything; our objects go before the display does.
    let mut sh = lock(&state.shared);
    sh.wl = None;
    device.release();
    if let Some(pointer) = state.pointer.take() {
        pointer.release();
    }
    if let Some(keyboard) = state.keyboard.take() {
        keyboard.release();
    }
    seat.release();
    let _ = conn.flush();
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut State, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<State>) {}
}
delegate_noop!(State: WlDataDeviceManager);

impl Dispatch<WlSeat, ()> for State {
    fn event(state: &mut State, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<State>) {
        // The pointer and the keyboard come and go with the devices: asked for before there is one, they are a protocol error.
        let wl_seat::Event::Capabilities { capabilities } = event else { return };
        let has = capabilities.into_result().unwrap_or(wl_seat::Capability::empty());
        match (has.contains(wl_seat::Capability::Pointer), &state.pointer) {
            (true, None) => state.pointer = Some(seat.get_pointer(qh, ())),
            (false, Some(pointer)) => {
                pointer.release();
                (state.pointer, state.pointer_on_us) = (None, false);
            }
            _ => {}
        }
        match (has.contains(wl_seat::Capability::Keyboard), &state.keyboard) {
            (true, None) => state.keyboard = Some(seat.get_keyboard(qh, ())),
            (false, Some(keyboard)) => {
                keyboard.release();
                state.keyboard = None;
                state.keys.held.store(0, Ordering::SeqCst);
                state.keys.ours.store(false, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut State, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_pointer::Event::Enter { surface, .. } => state.pointer_on_us = surface == state.surface,
            wl_pointer::Event::Leave { .. } => state.pointer_on_us = false,
            // A drag is started with the serial of the press it began with.
            wl_pointer::Event::Button { serial, state: WEnum::Value(pressed), .. } if state.pointer_on_us => {
                lock(&state.shared).press = (pressed == wl_pointer::ButtonState::Pressed).then_some(serial);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(state: &mut State, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                state.keys.held.store(mods_depressed, Ordering::SeqCst);
                state.keys.told.fetch_add(1, Ordering::SeqCst);
            }
            wl_keyboard::Event::Enter { surface, .. } => state.keys.ours.store(surface == state.surface, Ordering::SeqCst),
            // Another window's keys are not ours to know.
            wl_keyboard::Event::Leave { .. } => {
                state.keys.held.store(0, Ordering::SeqCst);
                state.keys.ours.store(false, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

/// What an offer said of itself before it entered: its types, what its source allows, and what was agreed on last.
#[derive(Default)]
struct Offered {
    mimes: Vec<String>,
    actions: Option<DndAction>,
    action: Option<DndAction>,
}

fn known(action: WEnum<DndAction>) -> DndAction {
    action.into_result().unwrap_or(DndAction::empty())
}

impl Dispatch<WlDataOffer, Mutex<Offered>> for State {
    fn event(_: &mut State, _: &WlDataOffer, event: wl_data_offer::Event, said: &Mutex<Offered>, _: &Connection, _: &QueueHandle<State>) {
        let mut said = lock(said);
        match event {
            wl_data_offer::Event::Offer { mime_type } => said.mimes.push(mime_type),
            wl_data_offer::Event::SourceActions { source_actions } => said.actions = Some(known(source_actions)),
            wl_data_offer::Event::Action { dnd_action } => said.action = Some(known(dnd_action)),
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(state: &mut State, _: &WlDataDevice, event: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<State>) {
        let mut sh = lock(&state.shared);
        match event {
            wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                let own = sh.dragging;
                let Some(offer) = id else { return };
                // (A client can have other surfaces; this one has none.)
                if surface != state.surface {
                    return offer.destroy();
                }
                let (mime, actions) = match offer.data::<Mutex<Offered>>().map(lock) {
                    // (A source that does not say what it allows is one from before that could be said: its files are copied.)
                    Some(said) => (READ.into_iter().find(|mime| said.mimes.iter().any(|offered| offered == mime)), said.actions.unwrap_or(DndAction::Copy)),
                    None => (None, DndAction::empty()),
                };
                let pos = state.points(x, y);
                // Which files they are is asked at once: whether a drop moves or copies them depends on where they come
                // from, and its source is to hear what will be done while that can still be agreed on.
                let reads = mime.and_then(|mime| Some((mime, state.receive(&offer, mime, conn)?)));
                // Nothing is answered yet: the window says what a drop would do where it is, and until then it is not taken.
                if let Some(stale) = sh.incoming.replace(Incoming { offer, serial, pos, mime, actions, asked: DndAction::empty(), paths: None, own }) {
                    stale.offer.destroy();
                }
                drop(sh);
                state.emit(Event::Over { pos, own, files: mime.is_some(), actions });
                if let Some((mime, from)) = reads {
                    let (shared, tx, ctx) = (state.shared.clone(), state.tx.clone(), state.ctx.clone());
                    std::thread::spawn(move || {
                        let paths = read(from, mime);
                        // Unless it has left meanwhile, or was let go.
                        let mut sh = lock(&shared);
                        if let Some(inc) = sh.incoming.as_mut().filter(|inc| inc.serial == serial) {
                            inc.paths = Some(paths.clone());
                            let _ = tx.send(Event::Files(paths));
                            ctx.request_repaint();
                        }
                    });
                }
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                let pos = state.points(x, y);
                let Some(inc) = &mut sh.incoming else { return };
                inc.pos = pos;
                let over = Event::Over { pos, own: inc.own, files: inc.mime.is_some(), actions: inc.actions };
                drop(sh);
                state.emit(over);
            }
            wl_data_device::Event::Leave => {
                // (After a drop there is none: the offer is then with whoever reads it.)
                if let Some(inc) = sh.incoming.take() {
                    inc.offer.destroy();
                    drop(sh);
                    state.emit(Event::Left);
                }
            }
            wl_data_device::Event::Drop => {
                let Some(inc) = sh.incoming.take() else { return };
                drop(sh);
                let mut inc = inc;
                let told = inc.offer.data::<Mutex<Offered>>().and_then(|said| lock(said).action).unwrap_or(DndAction::empty());
                let (action, mime) = match (let_go(inc.asked, told), inc.mime) {
                    (LetGo::Agreed(action), Some(mime)) => (action, mime),
                    // Destroyed without `finish`, the offer was not taken: its source hears that it was cancelled.
                    (fate, _) => {
                        inc.offer.destroy();
                        return state.emit(if fate == LetGo::TooSoon { Event::TooSoon } else { Event::Left });
                    }
                };
                // Where it was let go is said at once: what is under that place may change before the rest is known.
                let id = {
                    let mut sh = lock(&state.shared);
                    sh.drops += 1;
                    sh.drops
                };
                state.emit(Event::LetGo { id: DropId(id), pos: inc.pos, own: inc.own, agreed: action });
                // Read now if it was let go before its files were.
                let known = inc.paths.take();
                let reads = if known.is_none() { state.receive(&inc.offer, mime, conn) } else { None };
                let (shared, tx, ctx, keys) = (state.shared.clone(), state.tx.clone(), state.ctx.clone(), state.keys.clone());
                let (told, ours) = (keys.told.load(Ordering::SeqCst), keys.ours.load(Ordering::SeqCst));
                std::thread::spawn(move || {
                    let dropped = Instant::now();
                    let paths = known.or_else(|| reads.map(|from| read(from, mime))).unwrap_or_default();
                    // The keys held come with the focus that sway gives anew when a drag ends, to the window that has
                    // the keyboard: another never hears of them.
                    while ours && keys.told.load(Ordering::SeqCst) == told && dropped.elapsed() < KEYS {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let held = (keys.told.load(Ordering::SeqCst) != told).then(|| keys.held.load(Ordering::SeqCst));
                    let mut sh = lock(&shared);
                    // The window is gone, and the connection may be.
                    if sh.wl.is_none() {
                        return;
                    }
                    // Without files it is over, which the window hears as a drop of none.
                    if paths.is_empty() {
                        inc.offer.destroy();
                        sh.wl.iter().for_each(|wl| drop(wl.conn.flush()));
                    } else {
                        sh.parked.push(Parked { id, offer: inc.offer, action, actions: inc.actions });
                    }
                    let keys = held.map(|held| (held & CTRL != 0, held & SHIFT != 0));
                    drop(sh);
                    let _ = tx.send(Event::Dropped { id: DropId(id), pos: inc.pos, paths, keys, actions: inc.actions });
                    ctx.request_repaint();
                });
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut state.selection, id) {
                    old.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Mutex::<Offered>::default()),
    ]);
}

/// A drag of ours: its files, whether it is still in flight, and whether its source has been destroyed.
struct Source {
    paths: Vec<PathBuf>,
    flying: AtomicBool,
    ended: AtomicBool,
    /// The action it was last told of is a move.
    moved: AtomicBool,
}

impl Source {
    /// It is no longer in flight, if it was: another can begin, and what comes over the window is no longer it.
    fn landed(&self, state: &State) {
        if self.flying.swap(false, Ordering::SeqCst) {
            lock(&state.shared).dragging = false;
            state.emit(Event::Ended);
        }
    }
}

impl Dispatch<WlDataSource, Source> for State {
    fn event(state: &mut State, source: &WlDataSource, event: wl_data_source::Event, data: &Source, _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                let paths = data.paths.clone();
                // On a thread of its own: a reader that never reads must not hold up the connection, nor the portal.
                std::thread::spawn(move || {
                    if let Some(bytes) = sent(&mime_type, &paths) {
                        let _ = write_timed(fd, &bytes, LIMIT_MS);
                    }
                });
            }
            // Let go over something that takes it: whoever that is may take its time to finish, and may still ask
            // for the files, so the source lives on; the drag is over.
            wl_data_source::Event::DndDropPerformed => data.landed(state),
            wl_data_source::Event::Action { dnd_action } => data.moved.store(known(dnd_action) == DndAction::Move, Ordering::SeqCst),
            // wlroots sends `cancelled` after `dnd_finished`: the first of them is the source's end, and nothing is
            // sent after it.
            end @ (wl_data_source::Event::DndFinished | wl_data_source::Event::Cancelled) => {
                if data.ended.swap(true, Ordering::SeqCst) {
                    return;
                }
                source.destroy();
                data.landed(state);
                // Finished, and as a move: the files are whoever took them's to move away. Which drag it was is said
                // by its files: another may have begun since.
                let moved = matches!(end, wl_data_source::Event::DndFinished) && data.moved.load(Ordering::SeqCst);
                state.emit(Event::Finished { paths: data.paths.clone(), moved });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn a_drop_before_its_source_heard_the_last_answer_is_not_taken() {
        let (none, copy, moved, ask) = (DndAction::empty(), DndAction::Copy, DndAction::Move, DndAction::Ask);
        for (asked, told, fate) in [
            (copy, copy, LetGo::Agreed(copy)),
            (moved, moved, LetGo::Agreed(moved)),
            (ask, ask, LetGo::Agreed(ask)),
            // The pointer reached a folder where the answer is to move, and was let go before the compositor told of
            // that: it tells the source after the drop, which then ends with "move" for what would be a copy here.
            (moved, copy, LetGo::TooSoon),
            (copy, moved, LetGo::TooSoon),
            (ask, copy, LetGo::TooSoon),
            // Nothing was agreed on yet.
            (copy, none, LetGo::Refused),
            // The window refused it where it was let go, whatever was agreed on before.
            (none, copy, LetGo::Refused),
            (none, none, LetGo::Refused),
            // To ask is agreed on: the last word is said with `finish`.
            (copy, ask, LetGo::Agreed(ask)),
        ] {
            assert_eq!(let_go(asked, told), fate, "asked {asked:?}, told {told:?}");
        }
    }

    #[test]
    fn the_action_for_the_keys() {
        for (same_fs, ctrl, shift, does) in [
            (true, false, false, Drop::Move),
            (false, false, false, Drop::Copy),
            (true, true, false, Drop::Copy),
            (false, true, false, Drop::Copy),
            (true, false, true, Drop::Move),
            (false, false, true, Drop::Move),
            (true, true, true, Drop::Link),
            (false, true, true, Drop::Link),
        ] {
            assert_eq!(action(same_fs, ctrl, shift), does, "same file system: {same_fs}, Ctrl: {ctrl}, Shift: {shift}");
        }
    }

    #[test]
    fn what_becomes_of_a_drop() {
        use Decision::{Ask, CopyUnseen, Do, Refuse};
        let (copy, moved, ask) = (DndAction::Copy, DndAction::Move, DndAction::Ask);
        let all = copy | moved | ask;
        const NONE: Option<(bool, bool)> = Some((false, false));
        const CTRL: Option<(bool, bool)> = Some((true, false));
        const SHIFT: Option<(bool, bool)> = Some((false, true));
        const BOTH: Option<(bool, bool)> = Some((true, true));
        const UNSEEN: Option<(bool, bool)> = None;
        let only_copied = Refuse(Some("These can only be copied"));
        let only_moved = Refuse(Some("These can only be moved"));
        for (keys, same_fs, actions, becomes) in [
            // The keys are known and the source allows all: the rule, or what the keys say.
            (NONE, true, all, Do(Drop::Move)),
            (NONE, false, all, Do(Drop::Copy)),
            (CTRL, true, all, Do(Drop::Copy)),
            (SHIFT, false, all, Do(Drop::Move)),
            (BOTH, true, all, Do(Drop::Link)),
            // With no key held, what the source allows stands in for the rule: it was narrowed by a key as it began.
            (NONE, true, copy, Do(Drop::Copy)),
            (NONE, false, moved, Do(Drop::Move)),
            (NONE, true, copy | moved, Do(Drop::Move)),
            // What a key asks for and the source does not allow is not done another way.
            (CTRL, true, moved, only_moved),
            (BOTH, false, moved | ask, only_moved),
            (SHIFT, true, copy, only_copied),
            (SHIFT, false, copy | ask, only_copied),
            (CTRL, false, copy, Do(Drop::Copy)),
            (SHIFT, true, moved, Do(Drop::Move)),
            (BOTH, true, copy, Do(Drop::Link)),
            // The keys could not be seen: where the rule is a move the user is asked, if the source can be; else it is
            // a copy, which loses nothing.
            (UNSEEN, true, all, Ask),
            (UNSEEN, true, copy | moved, CopyUnseen),
            // Where the rule is a copy anyway, or the source allows one thing only, there is nothing to ask.
            (UNSEEN, false, all, Do(Drop::Copy)),
            (UNSEEN, false, copy | moved, Do(Drop::Copy)),
            (UNSEEN, true, copy, Do(Drop::Copy)),
            (UNSEEN, true, copy | ask, Do(Drop::Copy)),
            (UNSEEN, true, moved, Do(Drop::Move)),
            (UNSEEN, true, moved | ask, Do(Drop::Move)),
            (UNSEEN, false, moved, Do(Drop::Move)),
            // A source that allows nothing, or only to be asked.
            (NONE, true, DndAction::empty(), Refuse(None)),
            (CTRL, true, ask, Refuse(None)),
            (UNSEEN, true, ask, Refuse(None)),
        ] {
            assert_eq!(decide(keys, same_fs, actions, None), becomes, "keys {keys:?}, same file system: {same_fs}, allowed {actions:?}");
            // Let go, with a move agreed on, it is the same: a move may become anything.
            assert_eq!(decide(keys, same_fs, actions, Some(Drop::Move)), becomes, "a move agreed; keys {keys:?}, same file system: {same_fs}, allowed {actions:?}");
        }
        // Let go with a copy or a link agreed on, it is never a move, whatever keys arrive then and whatever the rule:
        // the copy is made, and said to be one; where the keys ask for a copy or a link, that.
        for (keys, same_fs, actions, agreed, becomes) in [
            (NONE, true, copy | moved, Drop::Copy, CopyUnseen),
            (NONE, true, all, Drop::Copy, CopyUnseen),
            (SHIFT, true, copy | moved, Drop::Copy, CopyUnseen),
            (SHIFT, false, all, Drop::Copy, CopyUnseen),
            (UNSEEN, true, all, Drop::Copy, CopyUnseen),
            (UNSEEN, true, copy | moved, Drop::Copy, CopyUnseen),
            (NONE, true, all, Drop::Link, Do(Drop::Link)),
            (SHIFT, true, all, Drop::Link, Do(Drop::Link)),
            (NONE, false, all, Drop::Copy, Do(Drop::Copy)),
            (CTRL, true, all, Drop::Copy, Do(Drop::Copy)),
            (BOTH, true, all, Drop::Copy, Do(Drop::Link)),
            (CTRL, true, all, Drop::Link, Do(Drop::Copy)),
            (NONE, true, copy, Drop::Copy, Do(Drop::Copy)),
            (SHIFT, true, copy, Drop::Copy, only_copied),
            (NONE, true, DndAction::empty(), Drop::Copy, Refuse(None)),
        ] {
            assert_eq!(decide(keys, same_fs, actions, Some(agreed)), becomes, "agreed {agreed:?}; keys {keys:?}, same file system: {same_fs}, allowed {actions:?}");
        }
        // So whatever is agreed on, and whatever comes after: only an agreed move is ever a move.
        for agreed in [Drop::Copy, Drop::Link] {
            for keys in [NONE, CTRL, SHIFT, BOTH, UNSEEN] {
                for same_fs in [true, false] {
                    for actions in [all, copy | moved, copy, moved, moved | ask, copy | ask] {
                        assert_ne!(decide(keys, same_fs, actions, Some(agreed)), Do(Drop::Move), "{agreed:?} {keys:?} {same_fs} {actions:?}");
                        assert_ne!(decide(keys, same_fs, actions, Some(agreed)), Ask, "{agreed:?} {keys:?} {same_fs} {actions:?}");
                    }
                }
            }
        }
        assert_eq!([Drop::Copy, Drop::Move, Drop::Link].map(|drop| drop.told()), [copy, moved, copy]);
        // What a drag of ours allows: the keys held as it starts.
        assert_eq!([offered(false, false), offered(true, false), offered(false, true), offered(true, true)], [all, copy, moved, copy]);
    }

    #[test]
    fn what_a_drop_s_source_is_told() {
        let (copy, moved, ask, none) = (DndAction::Copy, DndAction::Move, DndAction::Ask, DndAction::empty());
        let all = copy | moved | ask;
        for (agreed, allowed, done, sent) in [
            // What was agreed on was done.
            (copy, all, Some(copy), Finish::Done),
            (moved, copy | moved, Some(moved), Finish::Done),
            // It was left open: the answer is said first.
            (ask, all, Some(copy), Finish::Chosen(copy)),
            (ask, all, Some(moved), Finish::Chosen(moved)),
            // Nothing was done; or something else than agreed on, which is never passed off as that.
            (moved, all, None, Finish::NotTaken),
            (ask, all, None, Finish::NotTaken),
            (moved, copy | moved, Some(copy), Finish::NotTaken),
            (copy, copy | moved, Some(moved), Finish::NotTaken),
            // What would be a protocol error is not sent: an action the source does not have, none, two, or "ask" itself.
            (ask, copy | ask, Some(moved), Finish::NotTaken),
            (ask, all, Some(ask), Finish::NotTaken),
            (ask, all, Some(copy | moved), Finish::NotTaken),
            (copy, all, Some(none), Finish::NotTaken),
            (none, all, Some(copy), Finish::NotTaken),
            (none, all, Some(none), Finish::NotTaken),
        ] {
            assert_eq!(finishing(agreed, allowed, done), sent, "agreed {agreed:?}, allowed {allowed:?}, done {done:?}");
        }
        // `decide` never makes a move of what was agreed on as a copy: so a move that was made is always said to its
        // source, and what it hears as not taken has lost nothing.
        for (agreed, allowed) in [(moved, moved), (moved, copy | moved), (moved, all), (ask, all), (ask, moved | ask)] {
            assert_ne!(finishing(agreed, allowed, Some(moved)), Finish::NotTaken, "agreed {agreed:?}, allowed {allowed:?}");
        }
    }

    #[test]
    fn uri_list_out_and_uri_list_in() {
        let odd: PathBuf = OsStr::from_bytes(b"/\xff\n%-x").into();
        let paths = vec!["/a b".into(), odd, "/-rf".into()];
        let list = plain(URI_LIST, &paths).unwrap();
        assert_eq!(list, b"file:///a%20b\r\nfile:///%FF%0A%25-x\r\nfile:///-rf\r\n");
        assert_eq!(uri_list_in(&list), paths);
        // What is no local file is left out, and a list of none is no files.
        assert_eq!(uri_list_in(b"#comment\r\nhttps://a/b\r\nfile:///c\n"), [PathBuf::from("/c")]);
        assert!(uri_list_in(b"https://a/b\r\n").is_empty());
        assert!(uri_list_in(b"").is_empty());
        // As text: the paths themselves, a line each.
        assert_eq!(sent("text/plain", &["/a b".into(), "/c".into()]), Some(b"/a b\n/c".to_vec()));
        assert_eq!(sent("image/png", &paths), None);
    }

    #[test]
    fn egui_hears_of_the_release_and_of_where_the_drag_is() {
        let ctx = egui::Context::default();
        let mut dnd = Dnd::standin(&ctx);
        let events = |dnd: &mut Dnd| {
            let mut raw = egui::RawInput::default();
            dnd.raw_input(&mut raw);
            raw.events
        };
        assert!(events(&mut dnd).is_empty());
        assert!(!dnd.start(&[], false, false), "nothing to drag");
        assert!(dnd.start(&["/a".into()], true, false));
        let released = events(&mut dnd);
        assert!(matches!(released[..], [egui::Event::PointerButton { pressed: false, button: egui::PointerButton::Primary, .. }, egui::Event::PointerGone]), "{released:?}");
        assert!(events(&mut dnd).is_empty(), "once");

        let over = |x: f32| Event::Over { pos: egui::pos2(x, 5.0), own: true, files: true, actions: DndAction::Copy };
        dnd.feed(over(1.0));
        dnd.feed(over(2.0));
        assert_eq!(events(&mut dnd), [egui::Event::PointerMoved(egui::pos2(2.0, 5.0))]);
        assert!(events(&mut dnd).is_empty(), "a drag that stands still is no event");
        dnd.feed(over(3.0));
        dnd.feed(Event::Left);
        assert_eq!(events(&mut dnd), [egui::Event::PointerGone]);
        assert!(events(&mut dnd).is_empty());
        // Everything heard is there to be polled, in its order.
        dnd.feed(Event::Files(vec!["/a".into()]));
        assert!(events(&mut dnd).is_empty(), "nothing of the pointer");
        assert_eq!(std::iter::from_fn(|| dnd.poll()).collect::<Vec<_>>(), [over(1.0), over(2.0), over(3.0), Event::Left, Event::Files(vec!["/a".into()])]);
        assert_eq!(dnd.told, [Told::Start(vec![], false, false), Told::Start(vec!["/a".into()], true, false)]);
    }
}
