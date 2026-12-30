//! The menus (a tray item's, or the bar's own): an xdg_popup under the click, with a pointer grab
//! so a click elsewhere closes it, as does Escape. It shares the GL popup surface with the
//! preview, so only one is open at a time.
//!
//! Sway gives its windows a shadow and an xdg popup none, so the surface is `MENU_SHADOW` larger
//! than the menu at the left, right and bottom (the top meets the bar), and the menu draws its own.

use super::{App, HEIGHT, preview::positioner};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    shell::{WaylandSurface, wlr_layer::KeyboardInteractivity, xdg::popup::Popup},
};
use std::time::Duration;
use wayland_client::{
    Connection, QueueHandle, WEnum,
    protocol::wl_keyboard::{Event, KeyState, WlKeyboard},
};

/// Room for the menu's shadow, in logical pixels: 1.4 times the largest `shadow_blur_radius` the
/// Windows page sets (60), which is how far the menu draws it.
pub const MENU_SHADOW: u32 = 84;

/// The surface that holds a `w`x`h` menu and its shadow.
pub(super) fn surface((w, h): (u32, u32)) -> (u32, u32) {
    (w + 2 * MENU_SHADOW, h + MENU_SHADOW)
}

/// The size asked for, its height held to what fits under the bar.
fn clamp((w, h): (u32, u32), limit: u32) -> (u32, u32) {
    (w, h.min(limit))
}

type Draw<'a> = &'a mut dyn FnMut(&egui::Context, &str) -> Option<egui::Vec2>;

/// One pass of the menu at `addr` on a surface of `size`: its output, and the menu size `draw` asks for.
fn pass(ctx: &egui::Context, draw: Draw, addr: &str, (w, h): (u32, u32), scale: i32, time: Option<f64>, events: Vec<egui::Event>) -> (egui::FullOutput, Option<(u32, u32)>) {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
        max_texture_side: Some(2048),
        time,
        events,
        ..Default::default()
    };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale as f32);
    let mut want = None;
    let out = ctx.run_pass(raw, |ctx| want = draw(ctx, addr));
    (out, want.map(|v| (v.x as u32, v.y as u32)))
}

/// evdev KEY_ESC; wl_keyboard sends evdev codes.
const KEY_ESC: u32 = 1;

/// User data for the seat's keyboard. The bar takes focus only while the menu is open or it is rearranging.
pub(super) struct Keys;

impl Dispatch2<WlKeyboard, App> for Keys {
    fn event(&self, app: &mut App, _: &WlKeyboard, ev: Event, _: &Connection, _: &QueueHandle<App>) {
        if let Event::Key { key: KEY_ESC, state: WEnum::Value(KeyState::Pressed), .. } = ev {
            if app.menu.is_some() {
                app.close_menu();
            } else if app.rearranging {
                app.events.push(super::escape());
                app.dirty = true;
            }
        }
    }
}

pub(super) struct Menu {
    pub(super) addr: String,
    anchor: egui::Rect,
    pub(super) popup: Popup,
    requested: (u32, u32),
    /// The menu's logical size (its surface is `surface` of it) from the last configure; `None` until the first one.
    pub(super) size: Option<(u32, u32)>,
    pub(super) events: Vec<egui::Event>,
    /// Texture updates from passes not yet painted (it paints only once sized to fit).
    tex: egui::TexturesDelta,
    paint_failing: bool,
}

impl App {
    /// The tallest menu that fits under the bar with its shadow; no limit while the output's size is not known.
    fn menu_limit(&self) -> u32 {
        // shortcut: the first output (single output), use the one the bar is on for multi-head.
        let info = self.output_state.outputs().next().and_then(|o| self.output_state.info(&o));
        info.and_then(|i| i.logical_size).map_or(u32::MAX, |(_, h)| (h as u32).saturating_sub(HEIGHT + MENU_SHADOW))
    }

    /// Opens the menu at `addr` (a tray item's, or the bar's) under `anchor`, or closes it if it is the one open.
    pub(super) fn toggle_menu(&mut self, anchor: egui::Rect, addr: String, ctx: &egui::Context, draw: Draw, time: Option<f64>, qh: &QueueHandle<Self>) {
        let same = self.menu.as_ref().is_some_and(|m| m.addr == addr);
        self.close_menu();
        if same {
            return;
        }
        self.close_preview();
        // Measured before the popup exists, so it opens at its size: a popup resized before its
        // first frame showed a corner of the menu until the next redraw.
        let (out, Some(requested)) = pass(ctx, draw, &addr, (1, 1), self.scale, time, Vec::new()) else { return };
        let requested = clamp(requested, self.menu_limit());
        let Some(pos) = positioner(&self.xdg, anchor, requested) else { return };
        let surface = self.compositor.create_surface(qh);
        let Ok(popup) = Popup::from_surface(None, &pos, qh, surface, &self.xdg) else { return };
        // Focus the bar before the grab: wlroots ignores focus changes during it and sends the
        // popup's keys to whatever had focus.
        self.hold_keyboard(true);
        self.layer.get_popup(popup.xdg_popup());
        if let (Some(seat), Some(serial)) = (&self.seat, self.press_serial) {
            popup.xdg_popup().grab(seat, serial);
        }
        popup.wl_surface().set_buffer_scale(self.scale);
        popup.wl_surface().commit();
        self.menu = Some(Menu { addr, anchor, popup, requested, size: None, events: Vec::new(), tex: out.textures_delta, paint_failing: false });
    }

    /// Destroys the popup (its EGL surface first). The bar pass this asks for gives the keyboard
    /// back, unless that pass starts rearranging (the menu's Rearrange row).
    pub(super) fn close_menu(&mut self) {
        if self.menu.is_none() {
            return;
        }
        if let Some(gl) = &mut self.gl {
            gl.close_popup();
        }
        self.menu = None;
        self.dirty = true;
    }

    /// The bar holds the keyboard while a menu is open or it is rearranging.
    pub(super) fn sync_keyboard(&mut self) {
        self.hold_keyboard(self.menu.is_some() || self.rearranging);
    }

    /// Takes or gives back the keyboard; a release goes to `on_update`, which refocuses a window
    /// (after a click in a popup sway's focus is on the workspace).
    fn hold_keyboard(&mut self, on: bool) {
        if on == self.holds_keyboard {
            return;
        }
        self.holds_keyboard = on;
        self.layer.set_keyboard_interactivity(if on { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None });
        self.layer.commit();
        if !on {
            self.dirty |= (self.on_update)(crate::model::Update::KeyboardReleased);
        }
    }

    /// Draws the open menu; `draw` returns the size the menu needs, or `None` to close it.
    /// Returns a wake after input: a click acts after its pass built the rows (and the bar
    /// drew), so both need another pass to show it. Closing wakes too, for the bar pass that
    /// gives back the keyboard.
    pub(super) fn draw_menu(&mut self, ctx: &egui::Context, draw: Draw, time: Option<f64>) -> Option<Duration> {
        let limit = self.menu_limit();
        let (Some(m), Some(gl)) = (&mut self.menu, &mut self.gl) else { return None };
        let (w, h) = surface(m.size?);
        let wake = (!m.events.is_empty()).then_some(super::MIN_FRAME);
        let (out, want) = pass(ctx, draw, &m.addr, (w, h), self.scale, time, std::mem::take(&mut m.events));
        m.tex.append(out.textures_delta);
        let Some(want) = want else {
            self.close_menu();
            return Some(super::MIN_FRAME);
        };
        let want = clamp(want, limit);
        if want != m.requested {
            // The menu changed while open. Paint nothing until the compositor sizes it: no frame at the wrong size.
            if let Some(pos) = positioner(&self.xdg, m.anchor, want) {
                m.popup.reposition(&pos, 0);
                m.popup.wl_surface().commit();
                m.requested = want;
            }
            return wake;
        }
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let size_px = [w * self.scale as u32, h * self.scale as u32];
        super::log_streak(&mut m.paint_failing, gl.paint_popup(size_px, out.pixels_per_point, &prims, &mut m.tex));
        wake
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_menu_is_held_to_the_room_under_the_bar() {
        assert_eq!(clamp((300, 2000), 1308), (300, 1308));
        assert_eq!(clamp((300, 500), 1308), (300, 500));
    }
}
