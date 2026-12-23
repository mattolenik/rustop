//! The scratchpad hover preview: popup placement, hover timing, and drawing the capture.

use super::{App, capture::{Capture, CaptureState}};
use egui::load::SizedTexture;
use smithay_client_toolkit::{
    compositor::Region,
    error::GlobalError,
    foreign_toplevel_list::{ForeignToplevelList, ForeignToplevelListHandler},
    globals::ProvidesBoundGlobal,
    reexports::protocols::{
        ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        xdg::shell::client::{
            xdg_positioner::{Anchor as PopAnchor, ConstraintAdjustment, Gravity},
            xdg_wm_base::XdgWmBase,
        },
    },
    shell::xdg::{
        XdgPositioner,
        popup::{Popup, PopupConfigure, PopupHandler},
    },
};
use std::time::{Duration, Instant};
use wayland_client::{Connection, QueueHandle};

/// Hover time on a scratch icon before the preview opens, and time away before it closes.
const OPEN_DELAY: Duration = Duration::from_millis(300);
const CLOSE_DELAY: Duration = Duration::from_millis(200);
/// Popup width, the icon size shown without a thumbnail, and the height added for the title.
const POPUP_W: u32 = 420;
pub const PREVIEW_ICON: u32 = 96;
const TITLE_H: u32 = 28;

/// The open preview popup.
pub(super) struct Preview {
    pub(super) con_id: i64,
    pub(super) anchor: egui::Rect,
    pub(super) popup: Popup,
    pub(super) capture: Option<Capture>,
    /// The thumbnail shown, and the texture an shm frame is uploaded to (a dma-buf frame's
    /// texture belongs to `Gl`).
    pub(super) thumb: Option<SizedTexture>,
    pub(super) shm_tex: Option<egui::TextureHandle>,
    /// Logical size: last requested, and last configured (`None` until the first configure).
    pub(super) requested: (u32, u32),
    pub(super) size: Option<(u32, u32)>,
    pub(super) away_since: Option<Instant>,
    pub(super) paint_failing: bool,
}

/// xdg_wm_base for popups only (sctk's XdgShell also needs the toplevel-decoration handlers).
pub(super) struct WmBase(pub(super) XdgWmBase);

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

/// Places a `w`x`h` popup centred under `anchor` (bar-surface coordinates), kept on screen.
pub(super) fn positioner(xdg: &WmBase, anchor: egui::Rect, (w, h): (u32, u32)) -> Option<XdgPositioner> {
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
    pub(super) fn capture(&mut self) -> Option<&mut Capture> {
        self.preview.as_mut()?.capture.as_mut()
    }

    /// Opens or closes the preview from this frame's hover; returns when to check again.
    pub(super) fn update_preview(&mut self, hover: Option<(egui::Rect, i64, Option<String>)>, now: Instant, qh: &QueueHandle<Self>) -> Option<Duration> {
        let open = self.preview.as_mut().map(|p| (p.con_id, &mut p.away_since));
        let (cmd, wake) = hover_step(open, hover.as_ref().map(|h| h.1), self.on_popup, &mut self.hover_since, now);
        match (cmd, hover) {
            (HoverCmd::Close, _) => self.close_preview(),
            (HoverCmd::Open, Some((rect, con_id, ft_ident))) => self.open_preview(rect, con_id, ft_ident.as_deref(), qh),
            _ => {}
        }
        wake
    }

    pub(super) fn open_preview(&mut self, anchor: egui::Rect, con_id: i64, ft_ident: Option<&str>, qh: &QueueHandle<Self>) {
        let requested = (POPUP_W, PREVIEW_ICON + TITLE_H);
        let Some(pos) = positioner(&self.xdg, anchor, requested) else { return };
        let surface = self.compositor.create_surface(qh);
        let Ok(popup) = Popup::from_surface(None, &pos, qh, surface, &self.xdg) else { return };
        self.layer.get_popup(popup.xdg_popup());
        popup.wl_surface().set_buffer_scale(self.scale);
        popup.wl_surface().commit();
        let capture = ft_ident.map(|id| Capture::start(id, &self.captures, &self.shm, qh));
        self.preview = Some(Preview { con_id, anchor, popup, capture, thumb: None, shm_tex: None, requested, size: None, away_since: None, paint_failing: false });
    }

    /// Ends the capture and destroys the popup (its EGL surface and the capture's GL side first).
    pub(super) fn close_preview(&mut self) {
        if self.preview.is_none() {
            return; // the GL popup surface may be the menu's
        }
        if let Some(gl) = &mut self.gl {
            gl.free_thumb();
            gl.close_popup();
        }
        self.preview = None;
        self.on_popup = false;
        self.dirty = true;
    }

    /// Takes the newest capture frame, resizes the popup to fit it, and draws it; returns when
    /// the capture next needs a draw (to send its paced frame request).
    pub(super) fn draw_preview(
        &mut self,
        ctx: &egui::Context,
        draw_popup: &mut dyn FnMut(&egui::Context, i64, Option<SizedTexture>) -> bool,
        time: Option<f64>,
    ) -> Option<Duration> {
        let Some(p) = &mut self.preview else { return None };
        let now = Instant::now();
        let state = p.capture.as_mut().map(|c| c.poll(now, self.gl.as_mut()));
        let wake = p.capture.as_ref().and_then(|c| c.wake(now));
        match state {
            Some(CaptureState::Frame(img)) => {
                match &mut p.shm_tex {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => p.shm_tex = Some(ctx.load_texture("thumb", img, egui::TextureOptions::LINEAR)),
                }
                p.thumb = p.shm_tex.as_ref().map(SizedTexture::from_handle);
            }
            Some(CaptureState::Texture(t)) => p.thumb = Some(t),
            Some(CaptureState::Failed) => (p.thumb, p.shm_tex) = (None, None),
            _ => {} // Pending/TimedOut keep the last frame, or the icon
        }
        // A dma-buf texture freed by a fallback or reallocation must not be drawn.
        if p.thumb.is_some_and(|t| matches!(t.id, egui::TextureId::User(_)) && self.gl.as_ref().and_then(|gl| gl.thumb_id()) != Some(t.id)) {
            p.thumb = None;
        }
        let want = (POPUP_W, p.thumb.map_or(PREVIEW_ICON, |t| t.size.y as u32) + TITLE_H);
        if want != p.requested
            && let Some(pos) = positioner(&self.xdg, p.anchor, want)
        {
            p.popup.reposition(&pos, 0);
            p.popup.wl_surface().commit();
            p.requested = want;
        }
        let (Some((w, h)), Some(gl)) = (p.size, &mut self.gl) else { return wake };
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
            max_texture_side: Some(2048),
            time,
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale as f32);
        let mut alive = true;
        let out = ctx.run_pass(raw, |ctx| alive = draw_popup(ctx, p.con_id, p.thumb));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut tex = out.textures_delta;
        let size_px = [w * self.scale as u32, h * self.scale as u32];
        super::log_streak(&mut p.paint_failing, gl.paint_popup(size_px, out.pixels_per_point, &prims, &mut tex));
        if !alive {
            self.close_preview();
        }
        wake
    }
}

impl PopupHandler for App {
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup, cfg: PopupConfigure) {
        let (w, h) = (cfg.width.max(1) as u32, cfg.height.max(1) as u32);
        let (size, (sw, sh)) = match (&mut self.preview, &mut self.menu) {
            (Some(p), _) if &p.popup == popup => (&mut p.size, (w, h)),
            (_, Some(m)) if &m.popup == popup => {
                // Sway places the menu, not its shadow, and clicks on the shadow fall through
                // (and so close it). Both apply with the next frame, the first at this size.
                let x = super::menu::MENU_SHADOW as i32;
                popup.xdg_surface().set_window_geometry(x, 0, w as i32, h as i32);
                if let Ok(r) = Region::new(&self.compositor) {
                    r.add(x, 0, w as i32, h as i32);
                    popup.wl_surface().set_input_region(Some(r.wl_region()));
                }
                (&mut m.size, super::menu::surface((w, h)))
            }
            _ => return,
        };
        let Some(gl) = &mut self.gl else { return };
        let px = (sw as i32 * self.scale, sh as i32 * self.scale);
        let res = if size.is_some() {
            gl.resize_popup(px.0, px.1);
            Ok(())
        } else {
            gl.open_popup(popup.wl_surface(), px.0, px.1)
        };
        match res {
            Ok(()) => *size = Some((w, h)),
            Err(e) => eprintln!("statusbar: popup GL: {e}"),
        }
        self.dirty = true;
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        if self.preview.as_ref().is_some_and(|p| &p.popup == popup) {
            self.close_preview();
        }
        if self.menu.as_ref().is_some_and(|m| &m.popup == popup) {
            self.close_menu();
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
