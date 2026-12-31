//! Spike: drag and drop of files through `wl_data_device`, driven on winit's own Wayland
//! connection from a thread and an event queue of our own. `dnd_spike [DIR]` offers DIR's first
//! three entries to drag; the two zones take drops (one prefers move, one copy; elsewhere refuses).
//! Every Wayland event handled is printed to stderr.
//! SPIKE_NO_RESET=1: do not reset egui's pointer after start_drag (shows the stuck state).
//! SPIKE_INJECT_MOVE=1: feed the drag's position to egui as PointerMoved.
//! SPIKE_SRC_SWITCH_MS=N: N ms into a drag the source calls set_actions(copy) alone.
//! SPIKE_ASK=1: the source also allows ask, and the MOVE zone prefers ask (the target then picks copy after the drop).
//! SPIKE_ZOOM=F: egui zoom factor, to check surface coordinates -> points.
use eframe::egui;

macro_rules! log {
    ($($a:tt)*) => {{
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() % 1_000_000);
        eprintln!("[{t:06}] {}", format!($($a)*));
    }};
}

mod dnd {
    use eframe::egui;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use std::io::{Read, Write};
    use std::os::fd::{AsFd, AsRawFd};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use wayland_client::backend::{Backend, ObjectId};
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

    const URI_LIST: &str = "text/uri-list";

    /// What the UI thread hears. Positions are surface-local (logical pixels): divide by egui's zoom factor.
    #[derive(Debug)]
    #[allow(dead_code)] // read only by the printing of an event
    pub enum Event {
        /// A drag is over the window (enter and every motion). `own`: it is the drag we started.
        Over { pos: (f64, f64), mimes: Vec<String>, own: bool },
        Left,
        Dropped { pos: (f64, f64), uri_list: String, action: DndAction, own: bool },
        /// Our drag is over: the action the target took, None if nobody took it.
        DragEnded(Option<DndAction>),
    }

    struct Wl {
        conn: Connection,
        qh: QueueHandle<State>,
        manager: WlDataDeviceManager,
        device: WlDataDevice,
        surface: WlSurface,
    }

    struct Incoming {
        offer: WlDataOffer,
        serial: u32,
        pos: (f64, f64),
    }

    /// Both threads use this: the UI sends requests on the proxies, the Wayland thread fills them in.
    #[derive(Default)]
    struct Shared {
        wl: Option<Wl>,
        /// The last button press over our surface.
        press: Option<u32>,
        /// Our drag while it is in flight.
        source: Option<WlDataSource>,
        /// The drag over our surface.
        incoming: Option<Incoming>,
    }

    #[derive(Default)]
    struct OfferInfo {
        mimes: Vec<String>,
        action: DndAction2,
    }
    #[derive(Default)]
    struct DndAction2(Option<DndAction>);
    type OfferData = Mutex<OfferInfo>;

    struct State {
        shared: Arc<Mutex<Shared>>,
        tx: mpsc::Sender<Event>,
        ctx: egui::Context,
        surface: WlSurface,
        pointer: Option<WlPointer>,
        keyboard: Option<WlKeyboard>,
        selection: Option<WlDataOffer>,
        /// The pointer is over our surface (a client can have other surfaces).
        pointer_on_us: bool,
    }

    impl State {
        fn emit(&self, e: Event) {
            let _ = self.tx.send(e);
            self.ctx.request_repaint();
        }
    }

    pub struct Dnd {
        shared: Arc<Mutex<Shared>>,
        rx: mpsc::Receiver<Event>,
        wake: std::io::PipeWriter,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Dnd {
        /// None when the window is not a Wayland one.
        pub fn new(cc: &eframe::CreationContext) -> Option<Dnd> {
            let RawDisplayHandle::Wayland(d) = cc.display_handle().ok()?.as_raw() else { return None };
            let RawWindowHandle::Wayland(w) = cc.window_handle().ok()?.as_raw() else { return None };
            // SAFETY: winit's wl_display, alive until the event loop ends; `Drop` joins the thread
            // before that (eframe drops the App first).
            let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) });
            // SAFETY: winit's wl_surface, a live proxy of the same libwayland display.
            let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), w.surface.as_ptr().cast()) }.ok()?;
            let surface = WlSurface::from_id(&conn, id).ok()?;
            let shared = Arc::new(Mutex::new(Shared::default()));
            let (tx, rx) = mpsc::channel();
            let (wake_r, wake) = std::io::pipe().ok()?;
            let state = State {
                shared: shared.clone(),
                tx,
                ctx: cc.egui_ctx.clone(),
                surface,
                pointer: None,
                keyboard: None,
                selection: None,
                pointer_on_us: false,
            };
            let thread = std::thread::Builder::new().name("dnd".into()).spawn(move || run(conn, state, wake_r)).ok()?;
            Some(Dnd { shared, rx, wake, thread: Some(thread) })
        }

        pub fn poll(&self) -> Option<Event> {
            self.rx.try_recv().ok()
        }

        /// Starts a drag of `uri_list` (CRLF-separated file URIs). False if there is no press to start it from.
        pub fn start_drag(&self, uri_list: String, actions: DndAction) -> bool {
            let mut s = self.shared.lock().unwrap();
            let (Some(wl), Some(serial)) = (&s.wl, s.press) else {
                log!("start_drag: no wayland objects or no press serial yet");
                return false;
            };
            let src = wl.manager.create_data_source(&wl.qh, Src { uri_list, action: AtomicU32::new(0), finished: AtomicBool::new(false) });
            src.offer(URI_LIST.into());
            src.offer("text/plain;charset=utf-8".into());
            src.offer("text/plain".into());
            src.set_actions(actions);
            // No icon surface.
            wl.device.start_drag(Some(&src), &wl.surface, None, serial);
            let _ = wl.conn.flush();
            log!("-> start_drag serial={serial} actions={actions:?}");
            s.source = Some(src);
            true
        }

        /// The source changes what it allows while the drag is in flight. FOUND: a protocol error
        /// ("cannot set actions more than once") that ends the whole connection, winit's included. Never do this.
        pub fn set_source_actions(&self, actions: DndAction) {
            let s = self.shared.lock().unwrap();
            if let (Some(wl), Some(src)) = (&s.wl, &s.source) {
                src.set_actions(actions);
                let _ = wl.conn.flush();
                log!("-> source.set_actions({actions:?}) mid-drag");
            }
        }

        /// The target's answer for where the drag is now: the action it prefers, or None to refuse.
        pub fn respond(&self, action: Option<DndAction>) {
            let s = self.shared.lock().unwrap();
            let (Some(wl), Some(inc)) = (&s.wl, &s.incoming) else { return };
            match action {
                Some(a) => {
                    inc.offer.accept(inc.serial, Some(URI_LIST.into()));
                    inc.offer.set_actions(DndAction::Copy | DndAction::Move | DndAction::Ask, a);
                }
                None => {
                    inc.offer.accept(inc.serial, None);
                    inc.offer.set_actions(DndAction::empty(), DndAction::empty());
                }
            }
            let _ = wl.conn.flush();
            log!("-> offer.accept/set_actions preferred={action:?}");
        }
    }

    impl Drop for Dnd {
        fn drop(&mut self) {
            let _ = self.wake.write_all(b"x");
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    fn run(conn: Connection, mut state: State, wake: std::io::PipeReader) {
        let Ok((globals, mut queue)) = registry_queue_init::<State>(&conn) else {
            return log!("dnd: no registry");
        };
        let qh = queue.handle();
        // shortcut: the first seat only, bound once; a second seat or a replaced one is not followed.
        let (Ok(seat), Ok(manager)) = (globals.bind::<WlSeat, _, _>(&qh, 3..=7, ()), globals.bind::<WlDataDeviceManager, _, _>(&qh, 3..=3, ())) else {
            return log!("dnd: no wl_seat or wl_data_device_manager v3");
        };
        let device = manager.get_data_device(&seat, &qh, ());
        state.shared.lock().unwrap().wl =
            Some(Wl { conn: conn.clone(), qh: qh.clone(), manager, device: device.clone(), surface: state.surface.clone() });
        log!("dnd: thread up, seat v{} data_device_manager v3", seat.version());
        loop {
            if queue.dispatch_pending(&mut state).is_err() || queue.flush().is_err() {
                break log!("dnd: connection error");
            }
            // libwayland reads once every thread that prepared has come to read, so winit and we never lose events to each other.
            let Some(guard) = queue.prepare_read() else { continue };
            let mut fds = [
                libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: wake.as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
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
        // Our objects go before the display does.
        state.shared.lock().unwrap().wl = None;
        device.release();
        if let Some(p) = state.pointer.take() {
            p.release();
        }
        if let Some(k) = state.keyboard.take() {
            k.release();
        }
        seat.release();
        let _ = conn.flush();
        log!("dnd: thread down");
    }

    fn action(a: WEnum<DndAction>) -> DndAction {
        a.into_result().unwrap_or(DndAction::empty())
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(_: &mut State, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<State>) {}
    }
    delegate_noop!(State: WlDataDeviceManager);

    impl Dispatch<WlSeat, ()> for State {
        fn event(state: &mut State, seat: &WlSeat, ev: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<State>) {
            // The pointer comes and goes with the devices (a virtual pointer per click on the headless sway).
            if let wl_seat::Event::Capabilities { capabilities } = ev {
                let caps = capabilities.into_result().unwrap_or(wl_seat::Capability::empty());
                log!("wl_seat.capabilities {caps:?}");
                match (caps.contains(wl_seat::Capability::Pointer), &state.pointer) {
                    (true, None) => state.pointer = Some(seat.get_pointer(qh, ())),
                    (false, Some(p)) => {
                        p.release();
                        state.pointer = None;
                    }
                    _ => {}
                }
                match (caps.contains(wl_seat::Capability::Keyboard), &state.keyboard) {
                    (true, None) => state.keyboard = Some(seat.get_keyboard(qh, ())),
                    (false, Some(k)) => {
                        k.release();
                        state.keyboard = None;
                    }
                    _ => {}
                }
            }
        }
    }

    impl Dispatch<WlPointer, ()> for State {
        fn event(state: &mut State, _: &WlPointer, ev: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
            match ev {
                wl_pointer::Event::Enter { serial, surface, surface_x, surface_y } => {
                    state.pointer_on_us = surface == state.surface;
                    log!("wl_pointer.enter serial={serial} ours={} at {surface_x:.0},{surface_y:.0}", state.pointer_on_us);
                }
                wl_pointer::Event::Leave { serial, .. } => {
                    state.pointer_on_us = false;
                    log!("wl_pointer.leave serial={serial}");
                }
                wl_pointer::Event::Button { serial, button, state: s, .. } => {
                    log!("wl_pointer.button serial={serial} button={button:#x} {s:?}");
                    if s == WEnum::Value(wl_pointer::ButtonState::Pressed) && state.pointer_on_us {
                        state.shared.lock().unwrap().press = Some(serial);
                    }
                }
                _ => {}
            }
        }
    }

    impl Dispatch<WlKeyboard, ()> for State {
        fn event(state: &mut State, _: &WlKeyboard, ev: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
            let dragging = state.shared.lock().unwrap().source.is_some();
            match ev {
                wl_keyboard::Event::Enter { .. } => log!("wl_keyboard.enter (our drag in flight: {dragging})"),
                wl_keyboard::Event::Leave { .. } => log!("wl_keyboard.leave (our drag in flight: {dragging})"),
                wl_keyboard::Event::Key { key, state: s, .. } => log!("wl_keyboard.key {key} {s:?} (our drag in flight: {dragging})"),
                wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                    log!("wl_keyboard.modifiers depressed={mods_depressed:#x} (our drag in flight: {dragging})")
                }
                _ => {}
            }
        }
    }

    impl Dispatch<WlDataDevice, ()> for State {
        fn event(state: &mut State, _: &WlDataDevice, ev: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<State>) {
            let mut sh = state.shared.lock().unwrap();
            let own = sh.source.is_some();
            match ev {
                wl_data_device::Event::DataOffer { id } => log!("wl_data_device.data_offer {:?}", id.id()),
                wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                    let ours = surface == state.surface;
                    let mimes = id.as_ref().and_then(|o| o.data::<OfferData>()).map(|d| d.lock().unwrap().mimes.clone()).unwrap_or_default();
                    log!("wl_data_device.enter serial={serial} our_surface={ours} at {x:.1},{y:.1} own_drag={own} mimes={mimes:?}");
                    let Some(offer) = id else { return };
                    if !ours || !mimes.iter().any(|m| m == URI_LIST) {
                        return offer.destroy();
                    }
                    // An answer at once, so a drop before the UI's first frame is not refused; the UI refines it.
                    offer.accept(serial, Some(URI_LIST.into()));
                    offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Move);
                    sh.incoming = Some(Incoming { offer, serial, pos: (x, y) });
                    drop(sh);
                    state.emit(Event::Over { pos: (x, y), mimes, own });
                }
                wl_data_device::Event::Motion { x, y, .. } => {
                    let Some(inc) = &mut sh.incoming else { return };
                    inc.pos = (x, y);
                    let mimes = inc.offer.data::<OfferData>().map(|d| d.lock().unwrap().mimes.clone()).unwrap_or_default();
                    drop(sh);
                    state.emit(Event::Over { pos: (x, y), mimes, own });
                }
                wl_data_device::Event::Leave => {
                    log!("wl_data_device.leave");
                    if let Some(inc) = sh.incoming.take() {
                        inc.offer.destroy();
                        drop(sh);
                        state.emit(Event::Left);
                    }
                }
                wl_data_device::Event::Drop => {
                    let Some(inc) = sh.incoming.take() else { return log!("wl_data_device.drop with no offer") };
                    let act = inc.offer.data::<OfferData>().and_then(|d| d.lock().unwrap().action.0).unwrap_or(DndAction::empty());
                    log!("wl_data_device.drop at {:.1},{:.1} action={act:?} own_drag={own}", inc.pos.0, inc.pos.1);
                    drop(sh);
                    if act.is_empty() {
                        inc.offer.destroy();
                        return state.emit(Event::Left);
                    }
                    let Ok((r, w)) = std::io::pipe() else { return inc.offer.destroy() };
                    inc.offer.receive(URI_LIST.into(), w.as_fd());
                    drop(w); // ours closed, so EOF comes when the source closes its end
                    let _ = conn.flush();
                    let (tx, ctx, conn) = (state.tx.clone(), state.ctx.clone(), conn.clone());
                    // Read on a thread: the source may be slow, or be us (its `send` is dispatched by this thread).
                    std::thread::spawn(move || {
                        let mut text = String::new();
                        // shortcut: no size cap or timeout; use woodhouse's read_capped in the real module.
                        let ok = std::fs::File::from(std::os::fd::OwnedFd::from(r)).read_to_string(&mut text).is_ok();
                        let mut act = act;
                        if act == DndAction::Ask {
                            // Where the real program reads the modifiers or shows a menu; the answer goes out before finish.
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            act = DndAction::Copy;
                            inc.offer.set_actions(act, act);
                            log!("-> offer.set_actions({act:?}) after the drop (the action was ask)");
                        }
                        log!("read {} bytes of {URI_LIST} (ok={ok}); -> offer.finish, destroy", text.len());
                        inc.offer.finish();
                        inc.offer.destroy();
                        let _ = conn.flush();
                        let _ = tx.send(Event::Dropped { pos: inc.pos, uri_list: text, action: act, own });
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
            wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, OfferData::default()),
        ]);
    }

    impl Dispatch<WlDataOffer, OfferData> for State {
        fn event(_: &mut State, _: &WlDataOffer, ev: wl_data_offer::Event, data: &OfferData, _: &Connection, _: &QueueHandle<State>) {
            match ev {
                wl_data_offer::Event::Offer { mime_type } => data.lock().unwrap().mimes.push(mime_type),
                wl_data_offer::Event::SourceActions { source_actions } => log!("wl_data_offer.source_actions {:?}", action(source_actions)),
                wl_data_offer::Event::Action { dnd_action } => {
                    log!("wl_data_offer.action {:?}", action(dnd_action));
                    data.lock().unwrap().action.0 = Some(action(dnd_action));
                }
                _ => {}
            }
        }
    }

    /// A source's user data: the uri-list it serves, the last action the compositor told it, and
    /// whether `dnd_finished` came (wlroots sends `cancelled` after it, when it destroys the source).
    struct Src {
        uri_list: String,
        action: AtomicU32,
        finished: AtomicBool,
    }

    impl Dispatch<WlDataSource, Src> for State {
        fn event(state: &mut State, src: &WlDataSource, ev: wl_data_source::Event, data: &Src, _: &Connection, _: &QueueHandle<State>) {
            match ev {
                wl_data_source::Event::Target { mime_type } => log!("wl_data_source.target {mime_type:?}"),
                wl_data_source::Event::Send { mime_type, fd } => {
                    log!("wl_data_source.send {mime_type}");
                    let data = data.uri_list.clone();
                    // shortcut: a reader that never reads keeps this thread forever; use woodhouse's write_timed in the real module.
                    std::thread::spawn(move || std::fs::File::from(fd).write_all(data.as_bytes()));
                }
                wl_data_source::Event::Action { dnd_action } => {
                    log!("wl_data_source.action {:?}", action(dnd_action));
                    data.action.store(action(dnd_action).bits(), Ordering::SeqCst);
                }
                wl_data_source::Event::DndDropPerformed => log!("wl_data_source.dnd_drop_performed"),
                wl_data_source::Event::DndFinished => {
                    log!("wl_data_source.dnd_finished");
                    data.finished.store(true, Ordering::SeqCst);
                    src.destroy();
                    state.shared.lock().unwrap().source = None;
                    state.emit(Event::DragEnded(Some(DndAction::from_bits_truncate(data.action.load(Ordering::SeqCst)))));
                }
                wl_data_source::Event::Cancelled => {
                    log!("wl_data_source.cancelled (after dnd_finished: {})", data.finished.load(Ordering::SeqCst));
                    if data.finished.load(Ordering::SeqCst) {
                        return;
                    }
                    src.destroy();
                    state.shared.lock().unwrap().source = None;
                    state.emit(Event::DragEnded(None));
                }
                _ => {}
            }
        }
    }
}

use dnd::DndAction;
use egui::{Color32, Pos2, Rect, pos2, vec2};

struct App {
    dnd: Option<dnd::Dnd>,
    files: Vec<std::path::PathBuf>,
    /// Where a drag is over the window, in egui points, and whether it is our own.
    hover: Option<(Pos2, bool)>,
    answered: Option<Option<DndAction>>,
    status: String,
    last_drop: String,
    /// start_drag went out: egui must be told the button is up.
    reset: bool,
    gone: bool,
    seen: String,
    drag_started: Option<std::time::Instant>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// A file URI: every byte but the unreserved ones and '/' percent-encoded.
fn file_uri(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { s.push(b as char) } else { s.push_str(&format!("%{b:02X}")) }
    }
    s
}

const MOVE_ZONE: Rect = Rect { min: pos2(400.0, 60.0), max: pos2(800.0, 260.0) };
const COPY_ZONE: Rect = Rect { min: pos2(400.0, 280.0), max: pos2(800.0, 480.0) };

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.max_texture_side = Some(2048);
        if std::mem::take(&mut self.reset) && env("SPIKE_NO_RESET").is_none() {
            // The compositor took the pointer: the release will never come, so egui gets one from us.
            let pos = ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos())).unwrap_or_default();
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: ctx.input(|i| i.modifiers) });
            raw.events.push(egui::Event::PointerGone);
            log!("egui: injected PointerButton(released) + PointerGone");
        }
        if env("SPIKE_INJECT_MOVE").is_some() {
            if let Some((pos, _)) = self.hover {
                raw.events.push(egui::Event::PointerMoved(pos));
                self.gone = true;
            } else if std::mem::take(&mut self.gone) {
                raw.events.push(egui::Event::PointerGone);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let zoom = f64::from(ctx.zoom_factor());
        let points = |p: (f64, f64)| pos2((p.0 / zoom) as f32, (p.1 / zoom) as f32);
        while let Some(ev) = self.dnd.as_ref().and_then(dnd::Dnd::poll) {
            match ev {
                dnd::Event::Over { pos, own, .. } => self.hover = Some((points(pos), own)),
                dnd::Event::Left => (self.hover, self.answered) = (None, None),
                dnd::Event::Dropped { pos, uri_list, action, own } => {
                    (self.hover, self.answered) = (None, None);
                    let p = points(pos);
                    let zone = if MOVE_ZONE.contains(p) { "MOVE zone" } else if COPY_ZONE.contains(p) { "COPY zone" } else { "no zone" };
                    self.last_drop = format!("drop in {zone} at {p:?} action={action:?} own={own}: {uri_list:?}");
                    log!("ui: {}", self.last_drop);
                }
                dnd::Event::DragEnded(a) => {
                    self.drag_started = None;
                    self.status = format!("our drag ended: {a:?}");
                    log!("ui: {}", self.status);
                }
            }
        }
        // The target's answer follows the zone under the drag.
        if let Some((p, _)) = self.hover {
            let want = if MOVE_ZONE.contains(p) { Some(if env("SPIKE_ASK").is_some() { DndAction::Ask } else { DndAction::Move }) } else if COPY_ZONE.contains(p) { Some(DndAction::Copy) } else { None };
            if self.answered != Some(want) {
                log!("ui: drag at egui {p:?} (zoom {zoom}) -> {want:?}");
                self.answered = Some(want);
                if let Some(d) = &self.dnd {
                    d.respond(want);
                }
            }
        }
        if let (Some(t), Some(ms)) = (self.drag_started, env("SPIKE_SRC_SWITCH_MS").and_then(|s| s.parse::<u64>().ok())) {
            if t.elapsed().as_millis() as u64 >= ms {
                self.drag_started = None;
                if let Some(d) = &self.dnd {
                    d.set_source_actions(DndAction::Copy);
                }
            } else {
                ctx.request_repaint();
            }
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(format!("{} | {}", self.status, self.last_drop));
            for (i, f) in self.files.iter().enumerate() {
                let rect = Rect::from_min_size(pos2(20.0, 60.0 + 40.0 * i as f32), vec2(300.0, 30.0));
                let name = f.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let r = ui.put(rect, egui::Button::new(name).sense(egui::Sense::click_and_drag()));
                if r.drag_started() {
                    let mods = ui.input(|i| i.modifiers);
                    log!("egui: drag_started on {:?}, modifiers ctrl={} shift={}", f, mods.ctrl, mods.shift);
                    // Two files in one drag when the first is taken, to see a list arrive.
                    let list: String = self.files[i..].iter().take(2).map(|p| file_uri(p) + "\r\n").collect();
                    let ask = if env("SPIKE_ASK").is_some() { DndAction::Ask } else { DndAction::empty() };
                    let actions = if mods.ctrl { DndAction::Copy } else { DndAction::Copy | DndAction::Move | ask };
                    if self.dnd.as_ref().is_some_and(|d| d.start_drag(list, actions)) {
                        self.reset = true;
                        self.drag_started = Some(std::time::Instant::now());
                        ctx.request_repaint();
                    }
                }
            }
            let over = |z: Rect| self.hover.is_some_and(|(p, _)| z.contains(p));
            for (zone, name) in [(MOVE_ZONE, "MOVE zone"), (COPY_ZONE, "COPY zone")] {
                let r = ui.allocate_rect(zone, egui::Sense::hover());
                let fill = if over(zone) { Color32::from_rgb(40, 110, 60) } else { Color32::from_gray(50) };
                ui.painter().rect_filled(zone, 6.0, fill);
                let hov = if r.hovered() { " (egui hovered)" } else { "" };
                ui.painter().text(zone.center(), egui::Align2::CENTER_CENTER, format!("{name}{hov}"), egui::FontId::proportional(18.0), Color32::WHITE);
            }
            if let Some((p, own)) = self.hover {
                ui.painter().circle_filled(p, 8.0, if own { Color32::YELLOW } else { Color32::RED });
            }
        });

        // What egui believes about the pointer, printed when it changes.
        let seen = ctx.input(|i| {
            format!("any_down={} dragging={} has_pos={} ctrl={} shift={}", i.pointer.any_down(), i.pointer.is_decidedly_dragging(), i.pointer.latest_pos().is_some(), i.modifiers.ctrl, i.modifiers.shift)
        }) + &format!(" dragged_id={}", ctx.dragged_id().is_some());
        if seen != self.seen {
            log!("egui: {seen}");
            self.seen = seen;
        }
    }
}

fn main() -> eframe::Result {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let mut files: Vec<_> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    files.sort();
    files.truncate(3);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("dnd spike").with_app_id("me.olenik.app.dnd-spike"),
        ..Default::default()
    };
    eframe::run_native(
        "dnd spike",
        options,
        Box::new(move |cc| {
            if let Some(z) = env("SPIKE_ZOOM").and_then(|z| z.parse().ok()) {
                cc.egui_ctx.set_zoom_factor(z);
            }
            let dnd = dnd::Dnd::new(cc);
            log!("dnd: {}", if dnd.is_some() { "wayland handles taken" } else { "NOT a wayland window" });
            Ok(Box::new(App {
                dnd,
                files,
                hover: None,
                answered: None,
                status: "idle".into(),
                last_drop: String::new(),
                reset: false,
                gone: false,
                seen: String::new(),
                drag_started: None,
            }))
        }),
    )
}
