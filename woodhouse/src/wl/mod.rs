//! The overlay: a layer surface made on demand on the output under the pointer, keyboard and
//! pointer input, and the egui loop that drives the daemon. Window thumbnails: `thumbs`.

mod capture;
mod clip;
mod dmabuf;
mod gl;
use rustop_common::layer::input;
mod keyboard;
mod thumbs;

use crate::daemon::{Daemon, Effect, Msg, View};
use crate::sway::ipc::Commander;
use crate::{actions, icons, theme, ui};
use capture::{Capture, Pool};
use egui::{ColorImage, TextureHandle, TextureOptions};
use gl::Gl;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken, channel,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shm::Shm,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_buffer::WlBuffer, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};
use wayland_protocols::wp::{
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1 as PixelManager,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

const MIN_FRAME: Duration = Duration::from_millis(16);
/// How long the output probes wait for `wl_pointer.enter` before using sway's focused output.
const PROBE_WAIT: Duration = Duration::from_millis(100);

/// Replaces the pending timer in `slot` with one firing after `delay` (none if `None`); it
/// wakes the loop, and asks for a repaint if `repaint`.
fn arm(handle: &LoopHandle<App>, slot: &mut Option<RegistrationToken>, delay: Option<Duration>, repaint: bool) {
    if let Some(t) = slot.take() {
        handle.remove(t);
    }
    *slot = delay.and_then(|d| {
        handle
            .insert_source(Timer::from_duration(d), move |_, _, app| {
                app.dirty |= repaint;
                TimeoutAction::Drop
            })
            .ok()
    });
}

/// A transparent full-output surface that asks "is the pointer here?".
struct Probe {
    layer: LayerSurface,
    output: wl_output::WlOutput,
    viewport: WpViewport,
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.viewport.destroy(); // before `layer` destroys the wl_surface
    }
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    /// Viewporter and a transparent single-pixel buffer for probes; `None`: no probing.
    probe_kit: Option<(WpViewporter, WlBuffer)>,
    // Field order is drop order: EGL state, then its wl_surfaces, then the connection.
    gl: Gl,
    layer: Option<LayerSurface>,
    probes: Vec<Probe>,
    /// A 1x1 surface mapped after the probes and destroyed at once (see `show`).
    kick: Option<LayerSurface>,
    conn: Connection,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    probe_timer: Option<RegistrationToken>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    mods: Modifiers,
    /// Logical size from the visible surface's last configure; `None` while it has none.
    size: Option<(u32, u32)>,
    scale: i32,
    /// Name of the output the overlay is mapped on; the switcher outlines the window only there.
    mapped_output: Option<String>,
    events: Vec<egui::Event>,
    dirty: bool,
    exit: bool,
    /// When the current show was requested, until its first frame is drawn.
    shown_at: Option<Instant>,
    daemon: Daemon,
    commander: Commander,
    /// For the paste worker's reply.
    tx: channel::Sender<Msg>,
    watch_poke: mpsc::Sender<()>,
    icon_req: mpsc::Sender<String>,
    image_req: mpsc::Sender<(u64, std::path::PathBuf)>,
    requested: icons::Requests,
    /// Icons loaded but not yet textures (that needs the egui pass).
    pending_icons: Vec<(String, ColorImage)>,
    icons: HashMap<String, TextureHandle>,
    ctx: egui::Context,
    captures: capture::Globals,
    clip: clip::Clip,
    /// The file worker's requests.
    files: mpsc::Sender<crate::files::Request>,
    pool: Pool,
    /// The one-shot capture running while hidden.
    oneshot: Option<Capture>,
    /// The live captures while shown, and windows whose capture failed during this show.
    live: Vec<Capture>,
    dead: HashSet<i64>,
    /// The latest thumbnail of each window, and their textures while shown.
    cache: HashMap<i64, ColorImage>,
    thumbs: HashMap<i64, TextureHandle>,
}

/// Runs until the compositor or sway goes away (`Ok`) or a protocol error (`Err`).
pub fn run(daemon: Daemon, updates: channel::Channel<Msg>, tx: channel::Sender<Msg>, watch_poke: mpsc::Sender<()>, icon_req: mpsc::Sender<String>, image_req: mpsc::Sender<(u64, std::path::PathBuf)>) -> Result<(), String> {
    let start = Instant::now();
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let probe_kit = match (globals.bind::<WpViewporter, _, _>(&qh, 1..=1, Ignore), globals.bind::<PixelManager, _, _>(&qh, 1..=1, Ignore)) {
        (Ok(v), Ok(m)) => {
            let buf = m.create_u32_rgba_buffer(0, 0, 0, 0, &qh, Ignore);
            m.destroy();
            Some((v, buf))
        }
        _ => {
            eprintln!("woodhouse: no viewporter or single-pixel buffer; showing on sway's focused output");
            None
        }
    };
    let files_tx = crate::files::spawn(tx.clone(), std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default());
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let handle = event_loop.handle();
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        layer_shell: LayerShell::bind(&globals, &qh).map_err(|e| e.to_string())?,
        probe_kit,
        gl: Gl::new(&conn).map_err(|e| format!("GL init failed: {e}"))?,
        layer: None,
        probes: Vec::new(),
        kick: None,
        conn: conn.clone(),
        qh: qh.clone(),
        handle: handle.clone(),
        probe_timer: None,
        pointer: None,
        keyboard: None,
        mods: Modifiers::default(),
        size: None,
        scale: 1,
        mapped_output: None,
        events: Vec::new(),
        dirty: false,
        exit: false,
        shown_at: None,
        daemon,
        commander: Commander::new("woodhouse"),
        tx,
        watch_poke,
        icon_req,
        image_req,
        requested: icons::Requests::default(),
        pending_icons: Vec::new(),
        icons: HashMap::new(),
        ctx: egui::Context::default(),
        captures: capture::Globals::bind(&globals, &qh),
        clip: clip::Clip::bind(&globals, &qh),
        files: files_tx,
        pool: Pool::new(Shm::bind(&globals, &qh).map_err(|e| e.to_string())?),
        oneshot: None,
        live: Vec::new(),
        dead: HashSet::new(),
        cache: HashMap::new(),
        thumbs: HashMap::new(),
    };
    // The toplevel list, before sway's first snapshot asks for captures by identifier.
    queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    if let Some(seat) = app.seat_state.seats().next() {
        app.clip.attach(&seat, &qh);
    }
    WaylandSource::new(conn, queue).insert(handle.clone()).map_err(|e| e.to_string())?;
    handle
        .insert_source(updates, |ev, _, app| {
            if let channel::Event::Msg(m) = ev {
                app.on_msg(m);
            }
        })
        .map_err(|e| e.to_string())?;

    let ctx = app.ctx.clone();
    theme::apply(&ctx);
    // Watch first, so a change made in between is not missed.
    let theme_tx = app.tx.clone();
    rustop_common::watch(move || {
        let _ = theme_tx.send(Msg::Theme);
    });
    rustop_common::apply(&ctx);
    // Warm-up: build the font atlas now, not on the first show; Gl keeps it for the first paint.
    let out = ctx.run_pass(raw_input((1920, 1080), 1, start, Vec::new()), |ctx| {
        ui::launcher(ctx, &mut app.daemon, &app.icons, &HashMap::new());
    });
    let _ = app.gl.paint([1, 1], 1.0, &[], &mut { out.textures_delta });
    eprintln!("woodhouse: ready after {} ms", start.elapsed().as_millis());

    let mut repaint: Option<RegistrationToken> = None;
    let mut thumb_timer: Option<RegistrationToken> = None;
    let mut last_draw: Option<Instant> = None;
    let mut paint_failing = false;
    let mut shows = 0u64;
    loop {
        let res = event_loop.dispatch(None, &mut app);
        if app.exit {
            return Ok(());
        }
        if let Err(e) = res {
            // Exit 0 only when the compositor went away; a protocol error is our bug.
            return match app.conn.protocol_error() {
                Some(p) => Err(format!("wayland protocol error: {p}")),
                None => {
                    eprintln!("woodhouse: wayland connection lost: {e}");
                    Ok(())
                }
            };
        }
        let wake = app.pump_thumbs();
        arm(&handle, &mut thumb_timer, wake, false);
        let (Some((w, h)), true) = (app.size, app.dirty) else { continue };
        // Pace to ~60 Hz without frame callbacks.
        let since = last_draw.map_or(MIN_FRAME, |t: Instant| t.elapsed());
        if since < MIN_FRAME {
            arm(&handle, &mut repaint, Some(MIN_FRAME - since), true);
            continue;
        }
        last_draw = Some(Instant::now());
        app.dirty = false;

        let raw = raw_input((w, h), app.scale, start, next_batch(&mut app.events));
        app.ensure_textures();
        let mut fx = Vec::new();
        let out = ctx.run_pass(raw, |ctx| {
            for (key, img) in app.pending_icons.drain(..) {
                let tex = ctx.load_texture(format!("icon:{key}"), img, TextureOptions::LINEAR);
                app.icons.insert(key, tex);
            }
            fx = match app.daemon.view() {
                View::Launcher => ui::launcher(ctx, &mut app.daemon, &app.icons, &app.thumbs),
                View::Switcher => ui::switcher(ctx, &mut app.daemon, &app.icons, &app.thumbs, app.mapped_output.as_deref()),
                View::Hidden => Vec::new(),
            };
        });
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut tex = out.textures_delta;
        let size_px = [w * app.scale as u32, h * app.scale as u32];
        log_streak(&mut paint_failing, app.gl.paint(size_px, out.pixels_per_point, &prims, &mut tex));
        if let Some(t) = app.shown_at.take() {
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if shows == 0 || ms > 50.0 {
                eprintln!("woodhouse: first frame {ms:.1} ms after the request");
            }
            shows += 1;
        }
        app.apply(fx);
        // The pass may have moved the selection or page: upload what it now shows, draw it next frame.
        let uploaded = app.ensure_textures();
        app.dirty |= uploaded;
        if let Some(r) = app.daemon.take_file_request() {
            let _ = app.files.send(r);
        }
        if let Some(r) = app.daemon.take_image_request() {
            let _ = app.image_req.send(r);
        }

        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        let wake = next_wake(delay, uploaded || !app.events.is_empty()).filter(|_| app.layer.is_some());
        arm(&handle, &mut repaint, wake, true);
    }
}

fn raw_input((w, h): (u32, u32), scale: i32, start: Instant, events: Vec<egui::Event>) -> egui::RawInput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
        max_texture_side: Some(4096),
        time: Some(start.elapsed().as_secs_f64()),
        events,
        focused: true,
        ..Default::default()
    };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale as f32);
    raw
}

/// One pass's events: up to the first key press that typed nothing (Enter, Esc, arrows…)
/// after typed text. The UI takes keys before the TextEdit applies text, so this keeps
/// "fi" + Enter in order; the rest stays queued for the next pass.
fn next_batch(events: &mut Vec<egui::Event>) -> Vec<egui::Event> {
    let mut typed = false;
    let cut = (0..events.len())
        .find(|&i| match &events[i] {
            egui::Event::Text(_) => {
                typed = true;
                false
            }
            egui::Event::Key { pressed: true, .. } => typed && !matches!(events.get(i + 1), Some(egui::Event::Text(_))),
            _ => false,
        })
        .unwrap_or(events.len());
    let rest = events.split_off(cut);
    std::mem::replace(events, rest)
}

/// When to draw again: egui's requested delay (`Duration::MAX`: none) or, sooner, the next
/// frame when events wait in the queue.
fn next_wake(delay: Duration, queued: bool) -> Option<Duration> {
    let egui = (delay != Duration::MAX).then(|| delay.max(MIN_FRAME));
    [egui, queued.then_some(MIN_FRAME)].into_iter().flatten().min()
}

/// Logs `res`'s error only when a streak of errors starts, not on every frame.
fn log_streak(failing: &mut bool, res: Result<(), String>) {
    if let Err(e) = &res
        && !*failing
    {
        eprintln!("woodhouse: {e}");
    }
    *failing = res.is_err();
}

impl App {
    fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Icon(name, small, big) => {
                if small.is_none() {
                    self.requested.missing(name.clone());
                }
                self.pending_icons.extend(big.map(|i| (ui::big_key(&name), i)));
                self.pending_icons.extend(small.map(|i| (name, i)));
            }
            // One clipboard image at a time, the selected entry's; a late one for another is dropped.
            Msg::ClipImage(id, _) if self.daemon.selected_clip() != Some(id) => self.daemon.image_dropped(),
            Msg::ClipImage(id, img) => {
                self.icons.retain(|k, _| !k.starts_with("clip:"));
                self.pending_icons.push((ui::clip_key(id), img));
                self.dirty = true;
            }
            Msg::Paste(t) if self.daemon.view() == View::Launcher => self.push(vec![egui::Event::Paste(t)]),
            Msg::Paste(_) => {}
            // While hidden there is nothing to redraw; the next show draws with the new visuals.
            Msg::Theme => {
                rustop_common::apply(&self.ctx);
                self.dirty |= self.daemon.view() != View::Hidden;
                return;
            }
            m => {
                let new_names = matches!(m, Msg::Apps(_) | Msg::Sway(_));
                if matches!(m, Msg::Apps(_)) {
                    self.requested.retry(); // the new .desktop files may come with icons
                }
                let sway = matches!(m, Msg::Sway(_));
                let fx = self.daemon.on_msg(m);
                if new_names {
                    self.request_icons();
                }
                if sway {
                    self.prune_thumbs();
                }
                self.apply(fx);
            }
        }
        self.dirty = true;
    }

    /// Asks the loader once for every app's icon and every window's (missing ones again after a retry).
    fn request_icons(&mut self) {
        let d = &self.daemon;
        let apps = d.apps().iter().filter_map(|a| a.icon.clone());
        for name in apps.chain(d.snapshot().wins.iter().map(|w| ui::win_icon(w, d.apps()))) {
            if self.requested.ask(&name) {
                let _ = self.icon_req.send(name);
            }
        }
    }

    fn apply(&mut self, fx: Vec<Effect>) {
        for e in fx {
            match e {
                Effect::Show => self.show(),
                Effect::Hide => self.hide(),
                Effect::Sway(cmd) => self.commander.run(cmd),
                Effect::Shell(cmd, cwd) => actions::spawn_shell(&cmd, cwd.as_deref()),
                Effect::Argv(argv) => actions::spawn_argv(&argv),
                Effect::Copy(d) => self.clip.copy(d, &self.qh),
                Effect::CopyFile(p, kind) => self.clip.copy_file(&p, &kind, &self.qh),
                Effect::Exit => self.exit = true,
            }
        }
    }

    fn show(&mut self) {
        self.dirty = true;
        self.show_thumbs();
        if self.layer.is_some() {
            // A view change on the open surface. Its keyboard focus makes `mods` current: a quick
            // Alt+Tab from the launcher may have released Alt before the switcher arrived.
            if self.daemon.view() == View::Switcher && !self.mods.alt {
                let fx = self.daemon.on_alt(false);
                self.apply(fx);
            }
            return;
        }
        if !self.probes.is_empty() {
            return;
        }
        let _ = self.watch_poke.send(());
        self.shown_at = Some(Instant::now());
        let outputs: Vec<_> = self.output_state.outputs().collect();
        // Probe only when it can tell: several outputs and a pointer that could enter one.
        let Some((viewporter, _)) = self.probe_kit.as_ref().filter(|_| outputs.len() > 1 && self.pointer.is_some()) else {
            let o = if outputs.len() == 1 { outputs.into_iter().next() } else { self.focused_output() };
            return self.map(o);
        };
        for output in outputs {
            let surface = self.compositor.create_surface(&self.qh);
            let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some("woodhouse-probe"), Some(&output));
            layer.set_anchor(Anchor::all());
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            let viewport = viewporter.get_viewport(layer.wl_surface(), &self.qh, Ignore);
            layer.commit();
            self.probes.push(Probe { layer, output, viewport });
        }
        // Sway sends no wl_pointer.enter to a surface mapped under a still cursor, but it
        // rebases the cursor when a layer surface unmaps: map this one after the probes, then
        // destroy it at once, and the probe under the cursor gets its enter.
        let surface = self.compositor.create_surface(&self.qh);
        let kick = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some("woodhouse-probe"), self.probes.first().map(|p| &p.output));
        kick.set_anchor(Anchor::TOP | Anchor::LEFT);
        kick.set_size(1, 1);
        kick.set_keyboard_interactivity(KeyboardInteractivity::None);
        kick.commit();
        self.kick = Some(kick);
        let timer = self.handle.insert_source(Timer::from_duration(PROBE_WAIT), |_, _, app| {
            app.probe_timer = None;
            let o = app.focused_output();
            eprintln!("woodhouse: no pointer enter on the probes; using sway's focused output");
            app.end_probe(o);
            TimeoutAction::Drop
        });
        match timer {
            Ok(t) => self.probe_timer = Some(t),
            Err(e) => {
                eprintln!("woodhouse: probe timer: {e}");
                let o = self.focused_output();
                self.end_probe(o);
            }
        }
    }

    fn end_probe(&mut self, o: Option<wl_output::WlOutput>) {
        if let Some(t) = self.probe_timer.take() {
            self.handle.remove(t);
        }
        self.probes.clear();
        self.kick = None;
        if self.daemon.view() != View::Hidden {
            self.map(o);
        }
    }

    /// Sway's focused output, else the first one.
    fn focused_output(&self) -> Option<wl_output::WlOutput> {
        let want = self.daemon.snapshot().focused_output.as_deref();
        let named = |o: &wl_output::WlOutput| want.is_some() && self.output_state.info(o).and_then(|i| i.name).as_deref() == want;
        self.output_state.outputs().find(named).or_else(|| self.output_state.outputs().next())
    }

    /// Creates the visible surface on `o` (`None`: the compositor picks).
    fn map(&mut self, o: Option<wl_output::WlOutput>) {
        self.mapped_output = o.as_ref().and_then(|o| self.output_state.info(o)).and_then(|i| i.name);
        self.scale = o.as_ref().and_then(|o| self.output_state.info(o)).map_or(1, |i| i.scale_factor.max(1));
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some("woodhouse"), o.as_ref());
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let _ = layer.set_buffer_scale(self.scale as u32);
        layer.commit();
        self.layer = Some(layer);
    }

    fn hide(&mut self) {
        if let Some(t) = self.probe_timer.take() {
            self.handle.remove(t);
        }
        self.probes.clear();
        self.kick = None;
        self.gl.close(); // before the wl_surface goes
        self.hide_thumbs();
        self.layer = None;
        self.size = None;
        self.events.clear();
        self.shown_at = None;
    }

    fn is_visible(&self, s: &wl_surface::WlSurface) -> bool {
        self.layer.as_ref().is_some_and(|l| l.wl_surface() == s)
    }

    fn key(&mut self, ev: KeyEvent, pressed: bool) {
        if pressed && self.daemon.view() == View::Launcher && keyboard::is_paste(ev.keysym, self.mods) {
            return self.paste();
        }
        self.push(keyboard::to_egui(&ev, self.mods, pressed));
    }

    /// Reads the clipboard on a worker thread; the text comes back as `Msg::Paste`.
    fn paste(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let child = std::process::Command::new("wl-paste")
                .args(["-n", "--type", "text"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();
            let mut child = match child {
                Ok(c) => c,
                Err(e) => return eprintln!("woodhouse: wl-paste: {e}"),
            };
            let out = child.stdout.take().and_then(|o| rustop_common::pipe::read_capped(o.into(), crate::clipboard::MAX_TEXT, clip::READ_TIMEOUT_MS));
            if out.is_none() {
                drop(child.kill()); // over the cap or stalled
            }
            let ok = child.wait().is_ok_and(|s| s.success());
            if let (Some(out), true) = (out, ok) {
                drop(tx.send(Msg::Paste(keyboard::paste_text(&out))));
            } // else: empty clipboard, no text in it, or too big
        });
    }

    fn push(&mut self, events: Vec<egui::Event>) {
        if self.layer.is_some() {
            self.events.extend(events);
            self.dirty = true;
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface) {
        if self.is_visible(l.wl_surface()) {
            let fx = self.daemon.hide();
            self.apply(fx);
        } else {
            self.probes.retain(|p| p.layer.wl_surface() != l.wl_surface());
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        let (w, h) = (cfg.new_size.0.max(1), cfg.new_size.1.max(1));
        if let (Some(p), Some((_, buf))) = (self.probes.iter().find(|p| p.layer.wl_surface() == l.wl_surface()), &self.probe_kit) {
            p.viewport.set_destination(w as i32, h as i32);
            l.wl_surface().attach(Some(buf), 0, 0);
            l.commit();
            return;
        }
        if self.kick.as_ref().is_some_and(|k| k.wl_surface() == l.wl_surface()) {
            if let Some((_, buf)) = &self.probe_kit {
                l.wl_surface().attach(Some(buf), 0, 0);
                l.commit();
            }
            self.kick = None; // destroyed right after its map, in the same flush
            return;
        }
        if !self.is_visible(l.wl_surface()) {
            return;
        }
        let first = self.size.is_none();
        self.size = Some((w, h));
        self.dirty = true;
        let (pw, ph) = (w as i32 * self.scale, h as i32 * self.scale);
        if !first {
            return self.gl.resize(pw, ph);
        }
        if let Err(e) = self.gl.open(l.wl_surface(), pw, ph) {
            eprintln!("woodhouse: GL surface failed: {e}");
            let fx = self.daemon.hide();
            self.apply(fx);
        }
    }
}

impl CompositorHandler for App {
    // shortcut: integer buffer scale only, add wp_fractional_scale for fractional outputs.
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, factor: i32) {
        if factor == self.scale || !self.is_visible(s) {
            return;
        }
        self.scale = factor;
        s.set_buffer_scale(factor);
        if let Some((w, h)) = self.size {
            self.gl.resize(w as i32 * factor, h as i32 * factor);
        }
        self.dirty = true;
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            if let Some(p) = self.probes.iter().find(|p| p.layer.wl_surface() == &ev.surface) {
                if matches!(ev.kind, PointerEventKind::Enter { .. }) {
                    let o = p.output.clone();
                    return self.end_probe(Some(o));
                }
            } else if self.is_visible(&ev.surface) {
                self.events.extend(input::pointer_to_egui(ev));
                self.dirty = true;
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        self.key(ev, true);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        self.push(keyboard::repeat(&ev, self.mods));
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        self.key(ev, false);
    }
    /// Sent after every keyboard enter too, so a quick Alt+Tab (Alt already up) switches at once.
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, mods: Modifiers, _: RawModifiers, _: u32) {
        self.mods = mods;
        if self.daemon.view() == View::Switcher {
            let fx = self.daemon.on_alt(mods.alt);
            self.apply(fx);
        }
        self.dirty = true;
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.clip.attach(&seat, qh);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            // Client-side repeat (sctk's calloop timer), so held arrows repeat.
            let repeat = Box::new(|app: &mut App, _: &wl_keyboard::WlKeyboard, ev: KeyEvent| {
                let events = keyboard::repeat(&ev, app.mods);
                app.push(events);
            });
            self.keyboard = self.seat_state.get_keyboard_with_repeat(qh, &seat, None, self.handle.clone(), repeat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
        if cap == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

/// User data for the probe objects, which have no events we need.
struct Ignore;

impl Dispatch2<WpViewporter, App> for Ignore {
    fn event(&self, _: &mut App, _: &WpViewporter, _: <WpViewporter as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WpViewport, App> for Ignore {
    fn event(&self, _: &mut App, _: &WpViewport, _: <WpViewport as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<PixelManager, App> for Ignore {
    fn event(&self, _: &mut App, _: &PixelManager, _: <PixelManager as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WlBuffer, App> for Ignore {
    fn event(&self, _: &mut App, _: &WlBuffer, _: <WlBuffer as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

delegate_registry!(App);
delegate_dispatch2!(App);

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key};

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }
    fn text(t: &str) -> Event {
        Event::Text(t.into())
    }

    #[test]
    fn typed_text_lands_before_a_later_enter() {
        let mut q = vec![key(Key::F), text("f"), key(Key::I), text("i"), key(Key::Enter), key(Key::ArrowDown)];
        assert_eq!(next_batch(&mut q), [key(Key::F), text("f"), key(Key::I), text("i")]);
        assert_eq!(q, [key(Key::Enter), key(Key::ArrowDown)]);
        assert_eq!(next_batch(&mut q), [key(Key::Enter), key(Key::ArrowDown)]);
        assert!(q.is_empty());
    }

    #[test]
    fn queued_events_wake_on_the_next_frame() {
        assert_eq!(next_wake(Duration::from_millis(500), true), Some(MIN_FRAME));
        assert_eq!(next_wake(Duration::from_millis(500), false), Some(Duration::from_millis(500)));
        assert_eq!(next_wake(Duration::MAX, false), None);
        assert_eq!(next_wake(Duration::ZERO, false), Some(MIN_FRAME));
    }

    #[test]
    fn keys_before_text_stay_in_one_pass() {
        let mut q = vec![key(Key::Escape), key(Key::F), text("f")];
        assert_eq!(next_batch(&mut q).len(), 3);
        assert!(q.is_empty());
    }
}
