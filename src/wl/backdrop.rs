//! While the panel is open, a transparent layer surface under it covers the screen below the
//! bar, so a click anywhere else closes the panel. (Keyboard focus can't tell: sway takes an
//! on-demand layer surface's focus back as soon as it resizes.) It shows one transparent pixel
//! stretched by wp_viewporter, so it needs no screen-sized buffer.

use super::App;
use smithay_client_toolkit::{
    compositor::CompositorState,
    dispatch2::Dispatch2,
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface},
    },
};
use std::fs::File;
use std::os::fd::{AsFd, FromRawFd};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::GlobalList,
    protocol::{wl_buffer::WlBuffer, wl_shm::{self, WlShm}, wl_shm_pool::WlShmPool},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

/// User data for objects whose events we don't need.
pub struct Ignore;

impl Dispatch2<WlShm, App> for Ignore {
    fn event(&self, _: &mut App, _: &WlShm, _: <WlShm as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WlShmPool, App> for Ignore {
    fn event(&self, _: &mut App, _: &WlShmPool, _: <WlShmPool as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WlBuffer, App> for Ignore {
    fn event(&self, _: &mut App, _: &WlBuffer, _: <WlBuffer as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WpViewporter, App> for Ignore {
    fn event(&self, _: &mut App, _: &WpViewporter, _: <WpViewporter as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WpViewport, App> for Ignore {
    fn event(&self, _: &mut App, _: &WpViewport, _: <WpViewport as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

/// The viewporter and the one transparent pixel every backdrop shows.
pub struct Globals {
    viewporter: WpViewporter,
    pixel: WlBuffer,
}

impl Globals {
    /// `None` if sway lacks wl_shm or wp_viewporter (then the panel closes only by Escape or the bell).
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Option<Self> {
        let shm: WlShm = globals.bind(qh, 1..=1, Ignore).ok()?;
        let viewporter = globals.bind(qh, 1..=1, Ignore).ok()?;
        // SAFETY: memfd_create takes a NUL-terminated name and flags; a negative fd is checked.
        let fd = unsafe { libc::memfd_create(c"notifications-backdrop".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        // SAFETY: fd is a new descriptor that nothing else owns.
        let file = unsafe { File::from_raw_fd(fd) };
        file.set_len(4).ok()?; // one ARGB pixel, all zero: transparent
        let pool = shm.create_pool(file.as_fd(), 4, qh, Ignore);
        let pixel = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, qh, Ignore);
        pool.destroy(); // the buffer keeps the memory
        Some(Self { viewporter, pixel })
    }
}

pub struct Backdrop {
    viewport: WpViewport,
    pub layer: LayerSurface,
}

impl Backdrop {
    /// Create it before the panel: in one layer, sway stacks newer surfaces on top.
    pub fn new(g: &Globals, compositor: &CompositorState, shell: &LayerShell, qh: &QueueHandle<App>) -> Self {
        let surface = compositor.create_surface(qh);
        let viewport = g.viewporter.get_viewport(&surface, qh, Ignore);
        let layer = shell.create_layer_surface(qh, surface, Layer::Top, Some("notifications-backdrop"), None);
        // All edges, exclusive zone 0: the area below the bar, which stays clickable.
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        Self { viewport, layer }
    }

    /// Shows the pixel stretched over the configured size.
    pub fn configure(&self, g: &Globals, w: u32, h: u32) {
        self.viewport.set_destination(w.max(1) as i32, h.max(1) as i32);
        self.layer.wl_surface().attach(Some(&g.pixel), 0, 0);
        self.layer.commit();
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        self.viewport.destroy(); // before the surface, which `layer` destroys after this
    }
}
