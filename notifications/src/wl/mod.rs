//! The layer surface (bubbles or panel), event loop and egui render loop.
//! Adapted from ~/widgets/rustop/statusbar/src/wl/mod.rs.

mod backdrop;
mod gl;
use rustop_common::layer::input;

use crate::dbus::{self, Ctx};
use crate::store::{DISMISSED, Signal};
use crate::ui::{self, Act, Mode};
use gl::Gl;
use smithay_client_toolkit::{
    activation::{ActivationHandler, ActivationState, RequestData},
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken,
            ping::PingSource,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};

pub const WIDTH: u32 = 400;
/// Lines up with the bar's 10 px right margin; the top lands under the bar's exclusive zone.
const MARGIN_RIGHT: i32 = 10;
const MIN_FRAME: Duration = Duration::from_millis(16);

/// Replaces the pending wake-up timer with one firing after `delay` (none if `None`).
fn arm(handle: &LoopHandle<App>, slot: &mut Option<RegistrationToken>, delay: Option<Duration>) {
    if let Some(t) = slot.take() {
        handle.remove(t);
    }
    *slot = delay.and_then(|d| {
        handle
            .insert_source(Timer::from_duration(d), |_, _, app| {
                app.dirty = true;
                TimeoutAction::Drop
            })
            .ok()
    });
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    activation: Option<ActivationState>,
    backdrop_globals: Option<backdrop::Globals>,
    // Field order is drop order: EGL state, then its wl_surface, then the connection.
    gl: Option<Gl>,
    layer: Option<LayerSurface>,
    /// Under the panel while it is open: a click on it closes the panel.
    backdrop: Option<backdrop::Backdrop>,
    conn: Connection,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    seat: Option<wl_seat::WlSeat>,
    /// Serial of the last button press on our surface, for activation tokens.
    press_serial: Option<u32>,
    mode: Mode,
    /// Logical size from the last configure; `None` until the current layer's first one.
    size: Option<(u32, u32)>,
    /// Height the content asked for last, per mode, to create the next layer at.
    want_h: [u32; 3],
    scale: i32,
    events: Vec<egui::Event>,
    dirty: bool,
    /// After the compositor closed our layer (no output), don't recreate it before this.
    retry_at: Option<Instant>,
    fatal: Option<String>,
    ctx: Ctx,
}

fn create_layer(app: &App, qh: &QueueHandle<App>, mode: Mode) -> LayerSurface {
    let surface = app.compositor.create_surface(qh);
    // shortcut: compositor picks the output (single output), pick one per notification for multi-head.
    let layer = app.layer_shell.create_layer_surface(qh, surface, Layer::Top, Some("notifications"), None);
    layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
    layer.set_margin(0, MARGIN_RIGHT, 0, 0);
    layer.set_size(WIDTH, app.want_h[mode as usize].max(1));
    // The panel holds the keyboard while open, for Escape (sway drops an on-demand surface's
    // focus as soon as it resizes); the backdrop closes it on a click elsewhere. Bubbles never take it.
    layer.set_keyboard_interactivity(match mode {
        Mode::Panel => KeyboardInteractivity::Exclusive,
        _ => KeyboardInteractivity::None,
    });
    layer.set_buffer_scale(app.scale as u32).ok();
    layer.commit();
    layer
}

pub fn run(ctx: Ctx, wake: PingSource) -> Result<(), String> {
    let start = Instant::now();
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let handle = event_loop.handle();
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        layer_shell: LayerShell::bind(&globals, &qh).map_err(|e| e.to_string())?,
        activation: ActivationState::bind(&globals, &qh).ok(),
        backdrop_globals: backdrop::Globals::bind(&globals, &qh),
        gl: None,
        layer: None,
        backdrop: None,
        conn: conn.clone(),
        pointer: None,
        keyboard: None,
        seat: None,
        press_serial: None,
        mode: Mode::Hidden,
        size: None,
        want_h: [1; 3],
        scale: 1,
        events: Vec::new(),
        dirty: true,
        retry_at: None,
        fatal: None,
        ctx: ctx.clone(),
    };

    WaylandSource::new(conn, queue).insert(handle.clone()).map_err(|e| e.to_string())?;
    handle.insert_source(wake, |_, _, app| app.dirty = true).map_err(|e| e.to_string())?;

    let ectx = egui::Context::default();
    rustop_common::fonts(&ectx);
    // The watcher thread only flags and wakes: the loop restyles before it next draws.
    let restyle = Arc::new(AtomicBool::new(false));
    let (flag, ping) = (restyle.clone(), ctx.wake.clone());
    // Watch first, so a change made in between is not missed.
    rustop_common::watch(move || {
        flag.store(true, Ordering::Release);
        ping.ping();
    });
    rustop_common::apply(&ectx);
    // Labels would otherwise take the clicks meant for the card under them.
    ectx.all_styles_mut(|s| s.interaction.selectable_labels = false);
    rustop_common::layer::input::any_press_is_a_click(&ectx, true); // nothing here is dragged
    let mut textures = ui::Textures::default();
    let mut timer: Option<RegistrationToken> = None;
    let mut last_draw: Option<Instant> = None;
    let mut last_state = None;
    let mut hovered = None;
    let mut egui_wake: Option<Instant> = None;
    let mut first = true;
    loop {
        let res = event_loop.dispatch(None, &mut app);
        if res.is_err() || app.fatal.is_some() {
            app.gl = None; // tear down EGL while the display is still connected
        }
        if let Some(e) = app.fatal.take() {
            return Err(e);
        }
        if let Err(e) = res {
            return match app.conn.protocol_error() {
                Some(p) => Err(format!("wayland protocol error: {p}")),
                None => {
                    eprintln!("notifications: wayland connection lost: {e}");
                    Ok(())
                }
            };
        }

        if restyle.swap(false, Ordering::Acquire) {
            rustop_common::apply(&ectx);
            app.dirty = true;
        }

        let now = Instant::now();
        if egui_wake.is_some_and(|t| t <= now) {
            egui_wake = None;
            app.dirty = true;
        }
        let (store, deadline) = {
            let mut s = dbus::lock(&ctx.store);
            ctx.send(s.expire(now, hovered));
            (s.clone(), s.next_deadline())
        };
        if last_state != Some(store.state()) {
            last_state = Some(store.state());
            ctx.send(vec![Signal::State(store.state().0, store.state().1)]);
        }
        let mode = if store.panel {
            Mode::Panel
        } else if store.bubbles().next().is_some() {
            Mode::Bubbles
        } else {
            Mode::Hidden
        };
        if mode != app.mode && app.retry_at.is_none_or(|t| t <= now) {
            app.set_mode(mode, &qh);
        }

        let mut draw_wait = None;
        if let (Some((w, h)), true, true) = (app.size, app.dirty, app.gl.as_ref().is_some_and(Gl::has_target)) {
            // Pace to ~60 Hz without frame callbacks (sway withholds them from covered surfaces).
            let since = last_draw.map_or(MIN_FRAME, |t: Instant| t.elapsed());
            if since < MIN_FRAME {
                draw_wait = Some(MIN_FRAME - since);
            } else {
                last_draw = Some(now);
                app.dirty = false;
                let mut raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
                    max_texture_side: Some(2048),
                    time: Some(start.elapsed().as_secs_f64()),
                    events: std::mem::take(&mut app.events),
                    ..Default::default()
                };
                raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(app.scale as f32);
                let mut frame = ui::Frame::default();
                let out = ectx.run_pass(raw, |c| frame = ui::draw(c, &store, app.mode, &mut textures, crate::text::unix_now()));
                hovered = frame.hovered;
                app.apply(frame.acts, &qh);
                let want = (frame.height.ceil() as u32).max(1);
                app.want_h[app.mode as usize] = want;
                if let Some(layer) = &app.layer {
                    if app.mode == Mode::Bubbles {
                        // Clicks between and around bubbles go to the windows below.
                        if let Ok(region) = Region::new(&app.compositor) {
                            for r in &frame.regions {
                                region.add(r.left() as i32, r.top() as i32, r.width().ceil() as i32, r.height().ceil() as i32);
                            }
                            layer.wl_surface().set_input_region(Some(region.wl_region()));
                        }
                    }
                    if want != h {
                        layer.set_size(WIDTH, want);
                        layer.commit();
                    }
                }
                let prims = ectx.tessellate(out.shapes, out.pixels_per_point);
                let mut tex = out.textures_delta;
                let size_px = [w * app.scale as u32, h * app.scale as u32];
                if let Some(Err(e)) = app.gl.as_mut().map(|gl| gl.paint(size_px, out.pixels_per_point, &prims, &mut tex)) {
                    eprintln!("notifications: paint: {e}");
                }
                if first {
                    first = false;
                    eprintln!("notifications: first frame after {} ms", start.elapsed().as_millis());
                }
                let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
                egui_wake = (delay != Duration::MAX).then(|| now + delay.max(MIN_FRAME));
            }
        }
        let retry = app.retry_at.filter(|t| *t > now && mode != app.mode);
        let wake = [deadline, egui_wake, retry, draw_wait.map(|d| now + d)].into_iter().flatten().min();
        arm(&handle, &mut timer, wake.map(|t| t.saturating_duration_since(Instant::now())));
    }
}

impl App {
    fn set_mode(&mut self, mode: Mode, qh: &QueueHandle<Self>) {
        if let Some(gl) = &mut self.gl {
            gl.close();
        }
        self.size = None;
        self.events.clear();
        self.layer = None;
        self.backdrop = None;
        if mode == Mode::Panel {
            self.backdrop = self.backdrop_globals.as_ref().map(|g| backdrop::Backdrop::new(g, &self.compositor, &self.layer_shell, qh));
        }
        self.layer = (mode != Mode::Hidden).then(|| create_layer(self, qh, mode));
        self.mode = mode;
        self.retry_at = None;
        self.dirty = true;
    }

    fn apply(&mut self, acts: Vec<Act>, qh: &QueueHandle<Self>) {
        for a in acts {
            match a {
                Act::Invoke(id, key) => {
                    let surface = self.layer.as_ref().map(|l| l.wl_surface().clone());
                    match (&self.activation, &self.seat, self.press_serial, surface) {
                        // The token arrives in `new_token`, which invokes.
                        (Some(act), Some(seat), Some(serial), Some(surface)) => act.request_token(
                            qh,
                            RequestData { app_id: None, seat_and_serial: Some((seat.clone(), serial)), surface: Some(surface), udata: (id, key) },
                        ),
                        _ => self.ctx.with(|s| ((), s.invoke(id, &key, None))),
                    }
                }
                Act::Hide(id) => self.ctx.with(|s| ((), {
                    s.hide(id);
                    Vec::new()
                })),
                Act::Dismiss(id) => self.ctx.with(|s| ((), s.close(id, DISMISSED).unwrap_or_default())),
                Act::Clear => self.ctx.with(|s| ((), s.clear())),
                Act::ToggleDnd => self.ctx.with(|s| {
                    s.dnd = !s.dnd;
                    ((), Vec::new())
                }),
                Act::ClosePanel => self.close_panel(),
            }
        }
    }

    fn close_panel(&self) {
        self.ctx.with(|s| {
            s.set_panel(false);
            ((), Vec::new())
        })
    }

    fn resize_gl(&mut self) {
        let (Some(gl), Some((w, h))) = (&self.gl, self.size) else { return };
        gl.resize(w as i32 * self.scale, h as i32 * self.scale);
        self.dirty = true;
    }

    fn ours(&self, s: &wl_surface::WlSurface) -> bool {
        self.layer.as_ref().is_some_and(|l| l.wl_surface() == s)
    }
}

impl ActivationHandler for App {
    type RequestUdata = (u32, String);
    fn new_token(&mut self, token: String, data: &RequestData<(u32, String)>) {
        let (id, key) = &data.udata;
        self.ctx.with(|s| ((), s.invoke(*id, key, Some(token))));
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if !self.ours(layer.wl_surface()) {
            return;
        }
        if let Some(gl) = &mut self.gl {
            gl.close();
        }
        self.layer = None;
        self.size = None;
        self.mode = Mode::Hidden;
        // With no output sway closes a new layer at once: wait before the loop recreates it.
        self.retry_at = Some(Instant::now() + Duration::from_secs(1));
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        if let (Some(b), Some(g)) = (&self.backdrop, &self.backdrop_globals)
            && b.layer.wl_surface() == layer.wl_surface()
        {
            return b.configure(g, cfg.new_size.0, cfg.new_size.1);
        }
        if !self.ours(layer.wl_surface()) {
            return;
        }
        let (w, h) = cfg.new_size;
        self.size = Some((if w == 0 { WIDTH } else { w }, h.max(1)));
        let (w, h) = self.size.map_or((1, 1), |(w, h)| (w as i32 * self.scale, h as i32 * self.scale));
        self.dirty = true;
        match &mut self.gl {
            Some(gl) if gl.has_target() => self.resize_gl(),
            Some(gl) => {
                if let Err(e) = gl.reopen(layer.wl_surface(), w, h) {
                    eprintln!("notifications: GL surface failed: {e}");
                }
            }
            None => match Gl::new(&self.conn, layer.wl_surface(), w, h) {
                Ok(gl) => self.gl = Some(gl),
                Err(e) => self.fatal = Some(format!("GL init failed: {e}")),
            },
        }
    }
}

impl CompositorHandler for App {
    // shortcut: integer buffer scale only, add wp_fractional_scale for fractional outputs.
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, factor: i32) {
        if factor != self.scale && self.ours(s) {
            self.scale = factor;
            if let Some(l) = &self.layer {
                l.set_buffer_scale(factor as u32).ok();
            }
            self.resize_gl();
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            let on_backdrop = self.backdrop.as_ref().is_some_and(|b| b.layer.wl_surface() == &ev.surface);
            if on_backdrop && matches!(ev.kind, PointerEventKind::Press { .. }) {
                self.close_panel();
            }
            if !self.ours(&ev.surface) {
                continue;
            }
            if let PointerEventKind::Press { serial, .. } = ev.kind {
                self.press_serial = Some(serial);
            }
            self.events.extend(input::pointer_to_egui(ev));
            self.dirty = true;
        }
    }
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        if ev.keysym == Keysym::Escape && self.mode == Mode::Panel {
            self.close_panel();
        }
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: Modifiers, _: RawModifiers, _: u32) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        self.seat = Some(seat);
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

delegate_registry!(App);
delegate_dispatch2!(App);
