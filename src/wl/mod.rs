//! Layer-shell surface, event loop and egui render loop.

mod capture;
mod dmabuf;
mod gl;
mod preview;
pub mod input;

use crate::{clock, model::Update};
use gl::Gl;
pub use preview::PREVIEW_ICON;
use preview::{Preview, WmBase};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    globals::GlobalData,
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
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_surface},
};

const HEIGHT: u32 = 48;
const MIN_FRAME: Duration = Duration::from_millis(16);

/// Replaces the pending repaint timer with one firing after `delay` (none if `None`).
fn arm_repaint(handle: &LoopHandle<App>, slot: &mut Option<RegistrationToken>, delay: Option<Duration>) {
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

/// Per-frame output of the bar UI.
#[derive(Default)]
pub struct Frame {
    /// Hovered scratchpad icon: its rect, con_id and foreign-toplevel identifier.
    pub hover_rect: Option<(egui::Rect, i64, Option<String>)>,
}


struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    xdg: WmBase,
    captures: capture::Globals,
    // Field order is drop order: EGL state, then its wl_surfaces, then the connection
    // (dropping the last Connection disconnects the display and destroys all proxies).
    gl: Option<Gl>,
    preview: Option<Preview>,
    layer: LayerSurface,
    conn: Connection,
    pointer: Option<wl_pointer::WlPointer>,
    /// Logical size from the last configure; `None` until the first one.
    size: Option<(u32, u32)>,
    scale: i32,
    events: Vec<egui::Event>,
    /// Scratch icon under the pointer and since when, while no preview is open.
    hover_since: Option<(i64, Instant)>,
    on_popup: bool,
    dirty: bool,
    on_update: Box<dyn FnMut(Update) -> bool>,
}

fn create_layer(compositor: &CompositorState, shell: &LayerShell, qh: &QueueHandle<App>) -> LayerSurface {
    let surface = compositor.create_surface(qh);
    // shortcut: compositor picks the output (single output), add per-output bars for multi-head.
    let layer = shell.create_layer_surface(qh, surface, Layer::Top, Some("statusbar"), None);
    layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
    layer.set_size(0, HEIGHT);
    layer.set_exclusive_zone(HEIGHT as i32);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.commit();
    layer
}

/// Time until the next wall-clock minute, or the `STATUSBAR_TICK_MS` test override.
fn next_tick(tick_override: Option<Duration>) -> Duration {
    tick_override.unwrap_or_else(|| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        // +50 ms: libc time() is coarse and can still report the old second right at the boundary.
        Duration::from_secs(clock::secs_to_next_minute(now.as_secs())) - Duration::from_nanos(now.subsec_nanos().into()) + Duration::from_millis(50)
    })
}

/// `draw` draws the bar; `draw_popup(ctx, con_id, thumbnail)` draws the preview of window
/// `con_id`, returning false once that window is gone.
pub fn run(
    mut draw: impl FnMut(&egui::Context, &mut Frame) + 'static,
    mut draw_popup: impl FnMut(&egui::Context, i64, Option<egui::load::SizedTexture>) -> bool + 'static,
    updates: channel::Channel<Update>,
    on_update: impl FnMut(Update) -> bool + 'static,
) -> Result<(), String> {
    let start = Instant::now(); // main only takes the lock before this
    // Test hook: print "frame N" per drawn frame (fullscreen-cover test).
    let debug_frames = std::env::var("STATUSBAR_DEBUG_FRAMES").is_ok_and(|v| v == "1");
    // Test hook: tick every N ms instead of on the minute.
    let tick_override = std::env::var("STATUSBAR_TICK_MS").ok().and_then(|v| v.parse().ok()).filter(|&ms: &u64| ms > 0).map(Duration::from_millis);

    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let layer = create_layer(&compositor, &layer_shell, &qh);
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm: Shm::bind(&globals, &qh).map_err(|e| e.to_string())?,
        xdg: WmBase(globals.bind(&qh, 3..=6, GlobalData).map_err(|e| e.to_string())?), // v3: reposition
        captures: capture::Globals::bind(&globals, &qh),
        compositor,
        layer_shell,
        conn: conn.clone(),
        gl: None,
        preview: None,
        layer,
        pointer: None,
        size: None,
        scale: 1,
        events: Vec::new(),
        hover_since: None,
        on_popup: false,
        dirty: true,
        on_update: Box::new(on_update),
    };

    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let handle = event_loop.handle();
    WaylandSource::new(conn, queue).insert(handle.clone()).map_err(|e| e.to_string())?;
    handle
        .insert_source(updates, |ev, _, app| {
            if let channel::Event::Msg(u) = ev {
                app.dirty |= (app.on_update)(u);
            }
        })
        .map_err(|e| e.to_string())?;
    handle
        .insert_source(Timer::from_duration(next_tick(tick_override)), move |_, _, app| {
            app.dirty |= (app.on_update)(Update::Tick);
            TimeoutAction::ToDuration(next_tick(tick_override))
        })
        .map_err(|e| e.to_string())?;

    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    let popup_ctx = egui::Context::default();
    crate::theme::apply(&popup_ctx);
    let mut frame = Frame::default();
    let mut frames = 0u64;
    let mut repaint: Option<RegistrationToken> = None;
    let mut last_draw: Option<Instant> = None;
    loop {
        if let Err(e) = event_loop.dispatch(None, &mut app) {
            eprintln!("statusbar: wayland connection lost: {e}");
            app.gl = None; // tear down EGL while the display is still connected
            return Ok(());
        }
        let (Some((w, h)), true, true) = (app.size, app.dirty, app.gl.is_some()) else { continue };
        // Pace to ~60 Hz without frame callbacks (sway withholds them while the bar is covered).
        let since = last_draw.map_or(MIN_FRAME, |t: Instant| t.elapsed());
        if since < MIN_FRAME {
            arm_repaint(&handle, &mut repaint, Some(MIN_FRAME - since));
            continue;
        }
        last_draw = Some(Instant::now());
        app.dirty = false;

        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
            max_texture_side: Some(2048),
            time: raw_time(start),
            events: std::mem::take(&mut app.events),
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(app.scale as f32);
        let out = ctx.run_pass(raw, |ctx| draw(ctx, &mut frame));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut tex = out.textures_delta;
        let size_px = [w * app.scale as u32, h * app.scale as u32];
        if let Some(Err(e)) = app.gl.as_mut().map(|gl| gl.paint(size_px, out.pixels_per_point, &prims, &mut tex)) {
            eprintln!("statusbar: {e}");
        }
        let now = Instant::now();
        let hover_wake = app.update_preview(frame.hover_rect.take(), now, &qh);
        let capture_wake = app.draw_preview(&popup_ctx, &mut draw_popup, raw_time(start));

        frames += 1;
        if frames == 1 {
            eprintln!("statusbar: first frame after {} ms", start.elapsed().as_millis());
        }
        if debug_frames {
            eprintln!("frame {frames}");
        }

        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        let wake = [(delay != Duration::MAX).then(|| delay.max(MIN_FRAME)), hover_wake, capture_wake].into_iter().flatten().min();
        arm_repaint(&handle, &mut repaint, wake);
    }
}

fn raw_time(start: Instant) -> Option<f64> {
    Some(start.elapsed().as_secs_f64())
}

impl App {
    fn resize_gl(&mut self) {
        let (Some(gl), Some((w, h))) = (&self.gl, self.size) else { return };
        gl.resize(w as i32 * self.scale, h as i32 * self.scale);
        self.dirty = true;
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &LayerSurface) {
        self.close_preview(); // its parent is gone
        // Keep the GL context and painters (egui won't resend its font atlas); only the
        // bar's EGL surface goes, before the layer's wl_surface does.
        if let Some(gl) = &mut self.gl {
            gl.close_bar();
        }
        self.size = None;
        self.layer = create_layer(&self.compositor, &self.layer_shell, qh);
        self.layer.set_buffer_scale(self.scale as u32).ok();
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        let (w, h) = cfg.new_size;
        self.size = Some((w.max(1), if h == 0 { HEIGHT } else { h }));
        self.dirty = true;
        let (w, h) = self.size.unwrap_or((1, HEIGHT));
        let (w, h) = (w as i32 * self.scale, h as i32 * self.scale);
        match &mut self.gl {
            Some(gl) if gl.has_bar() => self.resize_gl(),
            Some(gl) => {
                if let Err(e) = gl.reopen_bar(self.layer.wl_surface(), w, h) {
                    eprintln!("statusbar: GL surface failed: {e}");
                }
            }
            None => match Gl::new(&self.conn, self.layer.wl_surface(), w, h) {
                Ok(gl) => self.gl = Some(gl),
                Err(e) => eprintln!("statusbar: GL init failed: {e}"),
            },
        }
    }
}

impl CompositorHandler for App {
    // shortcut: integer buffer scale only, add wp_fractional_scale for fractional outputs.
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if factor != self.scale {
            self.scale = factor;
            self.layer.set_buffer_scale(factor as u32).ok();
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
            if &ev.surface == self.layer.wl_surface() {
                self.events.extend(input::pointer_to_egui(ev));
                self.dirty = true;
            } else if self.preview.as_ref().is_some_and(|p| &ev.surface == p.popup.wl_surface()) {
                match ev.kind {
                    PointerEventKind::Enter { .. } => self.on_popup = true,
                    PointerEventKind::Leave { .. } => self.on_popup = false,
                    _ => continue,
                }
                self.dirty = true;
            }
        }
    }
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
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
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

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(App);
delegate_dispatch2!(App);
