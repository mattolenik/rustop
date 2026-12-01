//! EGL context on the layer surface plus the egui_glow painter.

use egui_glow::glow;
use khronos_egl as egl;
use std::sync::Arc;
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
use wayland_egl::WlEglSurface;

const PLATFORM_WAYLAND_KHR: egl::Enum = 0x31D8;

pub struct Gl {
    egl: egl::DynamicInstance<egl::EGL1_5>,
    display: egl::Display,
    context: egl::Context,
    surface: egl::Surface,
    // Dropped after `Drop::drop` has destroyed the EGL surface that uses it.
    window: WlEglSurface,
    painter: egui_glow::Painter,
}

fn err(what: &'static str) -> impl Fn(egl::Error) -> String {
    move |e| format!("{what}: {e}")
}

impl Gl {
    /// `conn` must outlive the returned value; `wl_surface` must outlive it too.
    pub fn new(conn: &Connection, wl_surface: &WlSurface, w: i32, h: i32) -> Result<Self, String> {
        // SAFETY: loads the system libEGL, which implements the EGL 1.5 ABI it advertises.
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }
            .map_err(|e| format!("load libEGL: {e}"))?;
        let native = conn.backend().display_ptr().cast();
        // SAFETY: `native` is the live wl_display of `conn`, which outlives this Gl.
        let display = unsafe { egl.get_platform_display(PLATFORM_WAYLAND_KHR, native, &[egl::ATTRIB_NONE]) }
            .map_err(err("eglGetPlatformDisplay"))?;
        egl.initialize(display).map_err(err("eglInitialize"))?;
        egl.bind_api(egl::OPENGL_ES_API).map_err(err("eglBindAPI"))?;
        let attrs = [
            egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 8,
            egl::SURFACE_TYPE, egl::WINDOW_BIT,
            egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT,
            egl::NONE,
        ];
        let config = egl
            .choose_first_config(display, &attrs)
            .map_err(err("eglChooseConfig"))?
            .ok_or("no RGBA8888 GLES3 EGL config")?;
        let context = egl
            .create_context(display, config, None, &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE])
            .map_err(err("eglCreateContext"))?;
        let window = WlEglSurface::new(wl_surface.id(), w, h).map_err(|e| format!("wl_egl_window: {e}"))?;
        // SAFETY: `window` is a live wl_egl_window on the same wl_display; it outlives the EGL surface (see Drop).
        let surface = unsafe {
            egl.create_platform_window_surface(display, config, window.ptr() as egl::NativeWindowType, &[egl::ATTRIB_NONE])
        }
        .map_err(err("eglCreatePlatformWindowSurface"))?;
        egl.make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(err("eglMakeCurrent"))?;
        // Never block in swap: sway sends no frame callbacks to a covered surface (see design doc).
        egl.swap_interval(display, 0).map_err(err("eglSwapInterval"))?;
        // SAFETY: the context is current on this thread, the only thread that renders.
        let gl = unsafe {
            glow::Context::from_loader_function(|s| {
                egl.get_proc_address(s).map_or(std::ptr::null(), |f| f as *const _)
            })
        };
        let painter = egui_glow::Painter::new(Arc::new(gl), "", None, false).map_err(|e| e.to_string())?;
        Ok(Self { egl, display, context, surface, window, painter })
    }

    pub fn resize(&self, w: i32, h: i32) {
        self.window.resize(w, h, 0, 0);
    }

    pub fn paint(&mut self, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
        self.painter.clear(size_px, [0.0, 0.0, 0.0, 1.0]);
        self.painter.paint_and_update_textures(size_px, ppp, prims, tex);
        self.egl.swap_buffers(self.display, self.surface).map_err(err("eglSwapBuffers"))
    }
}

impl Drop for Gl {
    fn drop(&mut self) {
        self.painter.destroy();
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_surface(self.display, self.surface);
        let _ = self.egl.destroy_context(self.display, self.context);
    }
}
