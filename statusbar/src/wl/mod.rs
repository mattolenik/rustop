//! Layer-shell surface, event loop and egui render loop.

mod capture;
mod dmabuf;
mod gl;
mod menu;
mod preview;
pub use rustop_common::layer::input;

use crate::{clock, model::Update};
use gl::Gl;
pub use menu::MENU_SHADOW;
pub use preview::PREVIEW_ICON;
use preview::{Preview, WmBase};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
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
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};

pub const HEIGHT: u32 = 48;
/// The surface reaches this far below the bar: the height of the accent edge, the border on top
/// of the bar's popups. Sway resizes a floating window dragged by its border, and the pointer
/// crosses a popup's top one on its way from the bar; the bar takes the input there instead
/// (`set_input`), and draws nothing.
const STRIP: u32 = rustop_common::ACCENT_EDGE;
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
    /// A menu to open (or close): the rect it hangs from and its address, a tray item's or `ui::BAR_MENU`.
    pub menu: Option<(egui::Rect, String)>,
    /// Rearranging: the bar holds the keyboard, for Escape.
    pub keyboard: bool,
    /// `SwayState::popup_tops`: where the bar takes the input on the strip below it.
    pub popup_tops: Vec<(i32, i32)>,
    /// For the UI, set once at the start: the compositor offers `org_kde_kwin_appmenu_manager`.
    pub appmenu_offered: bool,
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
    menu: Option<menu::Menu>,
    layer: LayerSurface,
    conn: Connection,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// For the menu's popup grab: the seat, and the serial of the last button press on the bar.
    seat: Option<wl_seat::WlSeat>,
    press_serial: Option<u32>,
    /// A button pressed on the bar is still down: sway keeps sending us the pointer wherever it goes.
    held: bool,
    /// Logical size from the last configure; `None` until the first one.
    size: Option<(u32, u32)>,
    scale: i32,
    events: Vec<egui::Event>,
    /// Scratch icon under the pointer and since when, while no preview is open.
    hover_since: Option<(i64, Instant)>,
    on_popup: bool,
    /// The last bar pass's `Frame::keyboard`.
    rearranging: bool,
    /// The layer's keyboard interactivity is Exclusive.
    holds_keyboard: bool,
    /// The `Frame::popup_tops` in the layer's input region.
    popup_tops: Vec<(i32, i32)>,
    dirty: bool,
    /// Set by a handler that hit an unrecoverable error; `run` returns it.
    fatal: Option<String>,
    handle: LoopHandle<'static, App>,
    on_update: Box<dyn FnMut(Update) -> bool>,
}

fn create_layer(compositor: &CompositorState, shell: &LayerShell, qh: &QueueHandle<App>) -> LayerSurface {
    let surface = compositor.create_surface(qh);
    // shortcut: compositor picks the output (single output), add per-output bars for multi-head.
    let layer = shell.create_layer_surface(qh, surface, Layer::Top, Some("statusbar"), None);
    layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
    layer.set_size(0, HEIGHT + STRIP);
    layer.set_exclusive_zone(HEIGHT as i32);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    set_input(&layer, compositor, &[]);
    layer.commit();
    layer
}

/// The layer takes input on the bar, and on the strip below it only over the popups at `tops`
/// (x, width): elsewhere the strip lets the windows under it have theirs. Applied by the next commit.
fn set_input(layer: &LayerSurface, compositor: &CompositorState, tops: &[(i32, i32)]) {
    let Ok(region) = Region::new(compositor) else { return };
    region.add(0, 0, i32::MAX, HEIGHT as i32);
    for &(x, w) in tops {
        region.add(x, HEIGHT as i32, w, STRIP as i32);
    }
    layer.wl_surface().set_input_region(Some(region.wl_region()));
}

/// Time until the next clock check, or the `STATUSBAR_TICK_MS` test override.
fn next_tick(tick_override: Option<Duration>) -> Duration {
    tick_override.unwrap_or_else(|| until_minute(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()))
}

/// Time from epoch time `now` until just past the next wall-clock minute, capped at 5 s:
/// calloop timers run on CLOCK_MONOTONIC, so after a suspend or a time step an uncapped
/// timer could leave the clock up to a minute stale. Ticks that don't change the text don't redraw.
fn until_minute(now: Duration) -> Duration {
    // +50 ms: libc time() is coarse and can still report the old second right at the boundary.
    (Duration::from_secs(clock::secs_to_next_minute(now.as_secs())) - Duration::from_nanos(now.subsec_nanos().into()) + Duration::from_millis(50))
        .min(Duration::from_secs(5))
}

/// `draw` draws the bar; `draw_popup(ctx, con_id, thumbnail)` draws the preview of window
/// `con_id`, returning false once that window is gone; `draw_menu(ctx, addr)` draws the menu at
/// `addr` (a tray item's, or the bar's), returning the size it needs, or `None` to close it.
/// `on_update` also gets `Update::KeyboardReleased` when the bar gives back the keyboard.
pub fn run(
    mut draw: impl FnMut(&egui::Context, &mut Frame) + 'static,
    mut draw_popup: impl FnMut(&egui::Context, i64, Option<egui::load::SizedTexture>) -> bool + 'static,
    mut draw_menu: impl FnMut(&egui::Context, &str) -> Option<egui::Vec2> + 'static,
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
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let handle = event_loop.handle();
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm: Shm::bind(&globals, &qh).map_err(|e| e.to_string())?,
        xdg: WmBase(globals.bind(&qh, 5..=6, GlobalData).map_err(|e| e.to_string())?), // v5: WmBase only implements sctk's v5/v6 traits
        captures: capture::Globals::bind(&globals, &qh),
        compositor,
        layer_shell,
        conn: conn.clone(),
        gl: None,
        preview: None,
        menu: None,
        layer,
        pointer: None,
        keyboard: None,
        seat: None,
        press_serial: None,
        held: false,
        size: None,
        scale: 1,
        events: Vec::new(),
        hover_since: None,
        on_popup: false,
        rearranging: false,
        holds_keyboard: false,
        popup_tops: Vec::new(),
        dirty: true,
        fatal: None,
        handle: handle.clone(),
        on_update: Box::new(on_update),
    };

    WaylandSource::new(conn, queue).insert(handle.clone()).map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    let popup_ctx = egui::Context::default();
    for c in [&ctx, &popup_ctx] {
        crate::theme::fonts(c);
        rustop_common::apply(c);
        input::any_press_is_a_click(c, true);
    }
    let themed = [ctx.clone(), popup_ctx.clone()];
    handle
        .insert_source(updates, move |ev, _, app| {
            if let channel::Event::Msg(u) = ev {
                if u == Update::Theme {
                    themed.iter().for_each(rustop_common::apply);
                }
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

    let appmenu_offered = app.registry_state.globals_by_interface("org_kde_kwin_appmenu_manager").next().is_some();
    let mut frame = Frame { appmenu_offered, ..Default::default() };
    let mut frames = 0u64;
    let mut repaint: Option<RegistrationToken> = None;
    let mut last_draw: Option<Instant> = None;
    let mut paint_failing = false;
    loop {
        let res = event_loop.dispatch(None, &mut app);
        if res.is_err() || app.fatal.is_some() {
            app.gl = None; // tear down EGL while the display is still connected
        }
        if let Some(e) = app.fatal.take() {
            return Err(e);
        }
        if let Err(e) = res {
            // Exit 0 only when the compositor went away; a protocol error is our bug.
            return match app.conn.protocol_error() {
                Some(p) => Err(format!("wayland protocol error: {p}")),
                None => {
                    eprintln!("statusbar: wayland connection lost: {e}");
                    Ok(())
                }
            };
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
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h.saturating_sub(STRIP) as f32))),
            max_texture_side: Some(2048),
            time: raw_time(start),
            events: std::mem::take(&mut app.events),
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(app.scale as f32);
        let released = raw.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: false, .. }));
        let out = ctx.run_pass(raw, |ctx| draw(ctx, &mut frame));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut tex = out.textures_delta;
        let size_px = [w * app.scale as u32, h * app.scale as u32];
        let res = app.gl.as_mut().map_or(Ok(()), |gl| gl.paint(size_px, out.pixels_per_point, &prims, &mut tex));
        log_streak(&mut paint_failing, res);
        let now = Instant::now();
        if frame.popup_tops != app.popup_tops {
            set_input(&app.layer, &app.compositor, &frame.popup_tops);
            app.layer.commit();
            app.popup_tops.clone_from(&frame.popup_tops);
        }
        app.rearranging = frame.keyboard;
        match frame.menu.take() {
            Some((rect, addr)) => app.toggle_menu(rect, addr, &popup_ctx, &mut draw_menu, raw_time(start), &qh),
            // A click elsewhere on the bar closes the menu, as the grab does for a click off the bar.
            None if released => app.close_menu(),
            None => {}
        }
        // After the bar pass, not after the menu's: a click on Rearrange closes the menu before
        // the bar sees the mode, and the bar would give the keyboard back only to take it again.
        app.sync_keyboard();
        // The preview and the menu share the popup context and GL surface: one at a time.
        let hover = frame.hover_rect.take().filter(|_| app.menu.is_none());
        let hover_wake = app.update_preview(hover, now, &qh);
        let capture_wake = app.draw_preview(&popup_ctx, &mut draw_popup, raw_time(start));
        let menu_wake = app.draw_menu(&popup_ctx, &mut draw_menu, raw_time(start));

        frames += 1;
        if frames == 1 {
            eprintln!("statusbar: first frame after {} ms", start.elapsed().as_millis());
        }
        if debug_frames {
            eprintln!("frame {frames}");
        }

        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        let wake = [(delay != Duration::MAX).then(|| delay.max(MIN_FRAME)), hover_wake, capture_wake, menu_wake].into_iter().flatten().min();
        arm_repaint(&handle, &mut repaint, wake);
    }
}

/// Logs `res`'s error only when a streak of errors starts, not on every frame.
fn log_streak(failing: &mut bool, res: Result<(), String>) {
    if let Err(e) = &res
        && !*failing
    {
        eprintln!("statusbar: {e}");
    }
    *failing = res.is_err();
}

fn raw_time(start: Instant) -> Option<f64> {
    Some(start.elapsed().as_secs_f64())
}

/// Ends rearranging in the next bar pass.
pub(crate) fn escape() -> egui::Event {
    egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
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
        // The new layer starts without the keyboard, so the UI must stop rearranging too.
        if self.rearranging {
            self.events.push(escape());
            self.rearranging = false;
        }
        self.close_menu();
        if std::mem::take(&mut self.holds_keyboard) {
            self.dirty |= (self.on_update)(Update::KeyboardReleased);
        }
        // Keep the GL context and painters (egui won't resend its font atlas); only the
        // bar's EGL surface goes, before the layer's wl_surface does.
        if let Some(gl) = &mut self.gl {
            gl.close_bar();
        }
        self.size = None;
        // Recreate after a pause: with no output sway closes a new layer at once, and would loop.
        let qh = qh.clone();
        let res = self.handle.insert_source(Timer::from_duration(Duration::from_secs(1)), move |_, _, app| {
            app.layer = create_layer(&app.compositor, &app.layer_shell, &qh);
            app.popup_tops.clear(); // as the new layer's input region
            app.layer.set_buffer_scale(app.scale as u32).ok();
            TimeoutAction::Drop
        });
        if let Err(e) = res {
            self.fatal = Some(format!("layer recreate timer: {e}"));
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        let (w, h) = cfg.new_size;
        self.size = Some((w.max(1), if h == 0 { HEIGHT + STRIP } else { h }));
        self.dirty = true;
        let (w, h) = self.size.unwrap_or((1, HEIGHT + STRIP));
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
                Err(e) => self.fatal = Some(format!("GL init failed: {e}")),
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
                // On the strip over a popup's top border the pointer is off the bar: nothing
                // there is the bar's to click (egui would give a click this near to an item).
                // Not while a button pressed on the bar is held: a drag goes on below it.
                if ev.position.1 >= HEIGHT as f64 && !self.held && !matches!(ev.kind, PointerEventKind::Release { .. } | PointerEventKind::Leave { .. }) {
                    if matches!(ev.kind, PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. }) {
                        self.events.push(egui::Event::PointerGone);
                        self.dirty = true;
                    }
                    continue;
                }
                match ev.kind {
                    PointerEventKind::Press { serial, .. } => {
                        self.press_serial = Some(serial);
                        self.held = true;
                    }
                    PointerEventKind::Release { .. } | PointerEventKind::Leave { .. } => self.held = false,
                    _ => {}
                }
                self.events.extend(input::pointer_to_egui(ev));
                self.dirty = true;
            } else if let Some(m) = self.menu.as_mut().filter(|m| &ev.surface == m.popup.wl_surface()) {
                m.events.extend(input::pointer_to_egui(ev));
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
            self.seat = Some(seat.clone());
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(qh, menu::Keys));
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
    fn minute_timer_is_capped() {
        // 10.5 s into a minute: the minute is 49.55 s away, but the timer checks again in 5 s.
        assert_eq!(until_minute(Duration::from_millis(120_500)), Duration::from_secs(5));
        // Near the boundary it fires just after the minute.
        assert_eq!(until_minute(Duration::from_millis(178_000)), Duration::from_millis(2_050));
    }
}
