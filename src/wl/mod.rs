//! Layer-shell surface, event loop and egui render loop.

mod capture;
mod gl;
pub mod input;

use crate::{clock, model::Update};
use capture::{Capture, CaptureState};
use gl::Gl;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    error::GlobalError,
    globals::{GlobalData, ProvidesBoundGlobal},
    foreign_toplevel_list::{ForeignToplevelList, ForeignToplevelListHandler},
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken, channel,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        protocols::{
            ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
            xdg::shell::client::{
                xdg_positioner::{Anchor as PopAnchor, ConstraintAdjustment, Gravity},
                xdg_wm_base::XdgWmBase,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgPositioner,
            popup::{Popup, PopupConfigure, PopupHandler},
        },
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
/// Hover time on a scratch icon before the preview opens, and time away before it closes.
const OPEN_DELAY: Duration = Duration::from_millis(300);
const CLOSE_DELAY: Duration = Duration::from_millis(200);
/// Popup width, the icon size shown without a thumbnail, and the height added for the title.
const POPUP_W: u32 = 420;
pub const PREVIEW_ICON: u32 = 96;
const TITLE_H: u32 = 28;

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

/// The open preview popup.
struct Preview {
    con_id: i64,
    anchor: egui::Rect,
    popup: Popup,
    capture: Option<Capture>,
    /// Thumbnail texture in the popup's egui context.
    thumb: Option<egui::TextureHandle>,
    /// Logical size: last requested, and last configured (`None` until the first configure).
    requested: (u32, u32),
    size: Option<(u32, u32)>,
    away_since: Option<Instant>,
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
        Duration::from_secs(clock::secs_to_next_minute(now.as_secs())) - Duration::from_nanos(now.subsec_nanos().into())
    })
}

/// `draw` draws the bar; `draw_popup(ctx, con_id, thumbnail)` draws the preview of window
/// `con_id`, returning false once that window is gone.
pub fn run(
    mut draw: impl FnMut(&egui::Context, &mut Frame) + 'static,
    mut draw_popup: impl FnMut(&egui::Context, i64, Option<&egui::TextureHandle>) -> bool + 'static,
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
        let preview_wake = app.update_preview(frame.hover_rect.take(), now, &qh);
        app.draw_preview(&popup_ctx, &mut draw_popup, raw_time(start));

        frames += 1;
        if frames == 1 {
            eprintln!("statusbar: first frame after {} ms", start.elapsed().as_millis());
        }
        if debug_frames {
            eprintln!("frame {frames}");
        }

        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        let wake = [(delay != Duration::MAX).then(|| delay.max(MIN_FRAME)), preview_wake].into_iter().flatten().min();
        arm_repaint(&handle, &mut repaint, wake);
    }
}

fn raw_time(start: Instant) -> Option<f64> {
    Some(start.elapsed().as_secs_f64())
}

/// Places a `w`x`h` popup centred under `anchor` (bar-surface coordinates), kept on screen.
/// xdg_wm_base for popups only (sctk's XdgShell also needs the toplevel-decoration handlers).
struct WmBase(XdgWmBase);

impl ProvidesBoundGlobal<XdgWmBase, 5> for WmBase {
    fn bound_global(&self) -> Result<XdgWmBase, GlobalError> {
        Ok(self.0.clone())
    }
}
impl ProvidesBoundGlobal<XdgWmBase, 6> for WmBase {
    fn bound_global(&self) -> Result<XdgWmBase, GlobalError> {
        Ok(self.0.clone())
    }
}

fn positioner(xdg: &WmBase, anchor: egui::Rect, (w, h): (u32, u32)) -> Option<XdgPositioner> {
    let pos = XdgPositioner::new(xdg).ok()?;
    pos.set_size(w as i32, h as i32);
    pos.set_anchor_rect(anchor.min.x as i32, anchor.min.y as i32, anchor.width().max(1.0) as i32, anchor.height().max(1.0) as i32);
    pos.set_anchor(PopAnchor::Bottom);
    pos.set_gravity(Gravity::Bottom);
    pos.set_constraint_adjustment(ConstraintAdjustment::SlideX | ConstraintAdjustment::FlipY);
    Some(pos)
}

/// Hover timing: given the open preview's con_id and when the pointer left it, and the icon now
/// hovered, says whether to close or open and when to look again.
fn hover_step(
    open: Option<(i64, &mut Option<Instant>)>,
    hovered: Option<i64>,
    on_popup: bool,
    hover_since: &mut Option<(i64, Instant)>,
    now: Instant,
) -> (HoverCmd, Option<Duration>) {
    if let Some((con_id, away_since)) = open {
        if hovered == Some(con_id) || (hovered.is_none() && on_popup) {
            *away_since = None;
            return (HoverCmd::Keep, None);
        }
        let away = now.duration_since(*away_since.get_or_insert(now));
        if away < CLOSE_DELAY {
            return (HoverCmd::Keep, Some(CLOSE_DELAY - away));
        }
        *hover_since = None;
        return (HoverCmd::Close, Some(Duration::ZERO)); // look again: another icon may be hovered
    }
    let Some(con_id) = hovered else {
        *hover_since = None;
        return (HoverCmd::Keep, None);
    };
    let since = match *hover_since {
        Some((c, t)) if c == con_id => t,
        _ => hover_since.insert((con_id, now)).1,
    };
    let held = now.duration_since(since);
    if held < OPEN_DELAY {
        return (HoverCmd::Keep, Some(OPEN_DELAY - held));
    }
    *hover_since = None;
    (HoverCmd::Open, None)
}

#[derive(Debug, PartialEq)]
enum HoverCmd {
    Keep,
    Open,
    Close,
}

impl App {
    fn capture(&mut self) -> Option<&mut Capture> {
        self.preview.as_mut()?.capture.as_mut()
    }

    /// Opens or closes the preview from this frame's hover; returns when to check again.
    fn update_preview(&mut self, hover: Option<(egui::Rect, i64, Option<String>)>, now: Instant, qh: &QueueHandle<Self>) -> Option<Duration> {
        let open = self.preview.as_mut().map(|p| (p.con_id, &mut p.away_since));
        let (cmd, wake) = hover_step(open, hover.as_ref().map(|h| h.1), self.on_popup, &mut self.hover_since, now);
        match (cmd, hover) {
            (HoverCmd::Close, _) => self.close_preview(),
            (HoverCmd::Open, Some((rect, con_id, ft_ident))) => self.open_preview(rect, con_id, ft_ident.as_deref(), qh),
            _ => {}
        }
        wake
    }

    fn open_preview(&mut self, anchor: egui::Rect, con_id: i64, ft_ident: Option<&str>, qh: &QueueHandle<Self>) {
        let requested = (POPUP_W, PREVIEW_ICON + TITLE_H);
        let Some(pos) = positioner(&self.xdg, anchor, requested) else { return };
        let surface = self.compositor.create_surface(qh);
        let Ok(popup) = Popup::from_surface(None, &pos, qh, surface, &self.xdg) else { return };
        self.layer.get_popup(popup.xdg_popup());
        popup.wl_surface().set_buffer_scale(self.scale);
        popup.wl_surface().commit();
        let capture = ft_ident.map(|id| Capture::start(id, &self.captures, &self.shm, qh));
        self.preview = Some(Preview { con_id, anchor, popup, capture, thumb: None, requested, size: None, away_since: None });
    }

    /// Ends the capture and destroys the popup (its EGL surface first).
    fn close_preview(&mut self) {
        if let Some(gl) = &mut self.gl {
            gl.close_popup();
        }
        self.preview = None;
        self.on_popup = false;
        self.dirty = true;
    }

    /// Takes the newest capture frame, resizes the popup to fit it, and draws it.
    fn draw_preview(
        &mut self,
        ctx: &egui::Context,
        draw_popup: &mut dyn FnMut(&egui::Context, i64, Option<&egui::TextureHandle>) -> bool,
        time: Option<f64>,
    ) {
        let Some(p) = &mut self.preview else { return };
        match p.capture.as_mut().map(|c| c.poll(Instant::now())) {
            Some(CaptureState::Frame(img)) => match &mut p.thumb {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => p.thumb = Some(ctx.load_texture("thumb", img, egui::TextureOptions::LINEAR)),
            },
            Some(CaptureState::Failed) => p.thumb = None,
            _ => {} // Pending/TimedOut keep the last frame, or the icon
        }
        let want = (POPUP_W, p.thumb.as_ref().map_or(PREVIEW_ICON, |t| t.resolution()[1] as u32) + TITLE_H);
        if want != p.requested
            && let Some(pos) = positioner(&self.xdg, p.anchor, want)
        {
            p.popup.reposition(&pos, 0);
            p.popup.wl_surface().commit();
            p.requested = want;
        }
        let (Some((w, h)), Some(gl)) = (p.size, &mut self.gl) else { return };
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
            max_texture_side: Some(2048),
            time,
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale as f32);
        let mut alive = true;
        let out = ctx.run_pass(raw, |ctx| alive = draw_popup(ctx, p.con_id, p.thumb.as_ref()));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut tex = out.textures_delta;
        let size_px = [w * self.scale as u32, h * self.scale as u32];
        if let Err(e) = gl.paint_popup(size_px, out.pixels_per_point, &prims, &mut tex) {
            eprintln!("statusbar: {e}");
        }
        if !alive {
            self.close_preview();
        }
    }

    fn resize_gl(&mut self) {
        let (Some(gl), Some((w, h))) = (&self.gl, self.size) else { return };
        gl.resize(w as i32 * self.scale, h as i32 * self.scale);
        self.dirty = true;
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &LayerSurface) {
        self.close_preview(); // its parent is gone
        self.gl = None;
        self.size = None;
        self.layer = create_layer(&self.compositor, &self.layer_shell, qh);
        self.layer.set_buffer_scale(self.scale as u32).ok();
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        let (w, h) = cfg.new_size;
        self.size = Some((w.max(1), if h == 0 { HEIGHT } else { h }));
        self.dirty = true;
        if self.gl.is_some() {
            return self.resize_gl();
        }
        let (w, h) = self.size.unwrap_or((1, HEIGHT));
        match Gl::new(&self.conn, self.layer.wl_surface(), w as i32 * self.scale, h as i32 * self.scale) {
            Ok(gl) => self.gl = Some(gl),
            Err(e) => eprintln!("statusbar: GL init failed: {e}"),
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

impl PopupHandler for App {
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup, cfg: PopupConfigure) {
        let (Some(p), Some(gl)) = (self.preview.as_mut().filter(|p| &p.popup == popup), &mut self.gl) else { return };
        let (w, h) = (cfg.width.max(1) as u32, cfg.height.max(1) as u32);
        let px = (w as i32 * self.scale, h as i32 * self.scale);
        let res = if p.size.is_some() {
            gl.resize_popup(px.0, px.1);
            Ok(())
        } else {
            gl.open_popup(popup.wl_surface(), px.0, px.1)
        };
        match res {
            Ok(()) => p.size = Some((w, h)),
            Err(e) => eprintln!("statusbar: popup GL: {e}"),
        }
        self.dirty = true;
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        if self.preview.as_ref().is_some_and(|p| &p.popup == popup) {
            self.close_preview();
        }
    }
}

impl ForeignToplevelListHandler for App {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelList {
        &mut self.captures.list
    }
    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: ExtForeignToplevelHandleV1) {}
    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: ExtForeignToplevelHandleV1) {}
    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>, handle: ExtForeignToplevelHandleV1) {
        if self.capture().is_some_and(|c| c.handle.as_ref() == Some(&handle)) {
            self.close_preview();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_opens_after_delay_and_closes_after_leaving() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut since = None;
        assert_eq!(hover_step(None, Some(7), false, &mut since, t0), (HoverCmd::Keep, Some(OPEN_DELAY)));
        assert_eq!(hover_step(None, Some(7), false, &mut since, ms(300)), (HoverCmd::Open, None));
        let mut away = None;
        // On the popup: stays open.
        assert_eq!(hover_step(Some((7, &mut away)), None, true, &mut since, ms(400)), (HoverCmd::Keep, None));
        // Off both: closes 200 ms later.
        assert_eq!(hover_step(Some((7, &mut away)), None, false, &mut since, ms(500)).0, HoverCmd::Keep);
        assert_eq!(hover_step(Some((7, &mut away)), Some(7), false, &mut since, ms(650)), (HoverCmd::Keep, None));
        assert_eq!(hover_step(Some((7, &mut away)), None, false, &mut since, ms(700)).0, HoverCmd::Keep);
        assert_eq!(hover_step(Some((7, &mut away)), None, false, &mut since, ms(900)).0, HoverCmd::Close);
    }
}
