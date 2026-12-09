//! One EGL context, current without a surface while hidden, drawing the overlay while shown.

use egui_glow::glow;
use khronos_egl as egl;
use std::sync::Arc;
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
use wayland_egl::WlEglSurface;

const PLATFORM_WAYLAND_KHR: egl::Enum = 0x31D8;

/// An EGL window surface; `window` is dropped after `Gl` has destroyed `surface`.
struct Target {
    surface: egl::Surface,
    window: WlEglSurface,
}

pub struct Gl {
    egl: egl::DynamicInstance<egl::EGL1_5>,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    /// The overlay's EGL surface; `None` while hidden.
    target: Option<Target>,
    painter: egui_glow::Painter,
    /// Texture updates made while hidden (the font atlas at warm-up), applied at the next paint.
    pending: egui::TexturesDelta,
}

fn err(what: &'static str) -> impl Fn(egl::Error) -> String {
    move |e| format!("{what}: {e}")
}

impl Gl {
    /// EGL display and context, made current without a surface (EGL_KHR_surfaceless_context),
    /// so the painter exists before anything is shown. `conn` must outlive the returned value.
    pub fn new(conn: &Connection) -> Result<Gl, String> {
        // SAFETY: loads the system libEGL, which implements the EGL 1.5 ABI it advertises.
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }
            .map_err(|e| format!("load libEGL: {e}"))?;
        let native = conn.backend().display_ptr().cast();
        // SAFETY: `native` is the live wl_display of `conn`, which outlives this Gl.
        let display = unsafe { egl.get_platform_display(PLATFORM_WAYLAND_KHR, native, &[egl::ATTRIB_NONE]) }
            .map_err(err("eglGetPlatformDisplay"))?;
        egl.initialize(display).map_err(err("eglInitialize"))?;
        let exts = egl.query_string(Some(display), egl::EXTENSIONS).map_or(String::new(), |s| s.to_string_lossy().into_owned());
        if !exts.contains("EGL_KHR_surfaceless_context") {
            return Err("EGL_KHR_surfaceless_context missing".into());
        }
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
        egl.make_current(display, None, None, Some(context)).map_err(err("eglMakeCurrent"))?;
        // SAFETY: the context is current on this thread, the only thread that renders.
        let gl = unsafe {
            glow::Context::from_loader_function(|s| egl.get_proc_address(s).map_or(std::ptr::null(), |f| f as *const _))
        };
        let painter = egui_glow::Painter::new(Arc::new(gl), "", None, false).map_err(|e| e.to_string())?;
        Ok(Gl { egl, display, config, context, target: None, painter, pending: Default::default() })
    }

    /// Creates the EGL surface on `s` (which must outlive it, see `close`).
    pub fn open(&mut self, s: &WlSurface, w: i32, h: i32) -> Result<(), String> {
        self.close();
        let window = WlEglSurface::new(s.id(), w, h).map_err(|e| format!("wl_egl_window: {e}"))?;
        // SAFETY: `window` is a live wl_egl_window on the same wl_display; it outlives the EGL surface.
        let surface = unsafe {
            self.egl.create_platform_window_surface(self.display, self.config, window.ptr() as egl::NativeWindowType, &[egl::ATTRIB_NONE])
        }
        .map_err(err("eglCreatePlatformWindowSurface"))?;
        let current = self.egl.make_current(self.display, Some(surface), Some(surface), Some(self.context)).map_err(err("eglMakeCurrent"));
        // Never block in swap: the loop paces itself. The interval belongs to the current surface.
        if let Err(e) = current.and_then(|()| self.egl.swap_interval(self.display, 0).map_err(err("eglSwapInterval"))) {
            self.release();
            let _ = self.egl.destroy_surface(self.display, surface);
            return Err(e);
        }
        self.target = Some(Target { surface, window });
        Ok(())
    }

    pub fn resize(&self, w: i32, h: i32) {
        if let Some(t) = &self.target {
            t.window.resize(w, h, 0, 0);
        }
    }

    pub fn paint(&mut self, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
        self.pending.append(std::mem::take(tex));
        let Some(t) = &self.target else { return Ok(()) };
        self.egl.make_current(self.display, Some(t.surface), Some(t.surface), Some(self.context)).map_err(err("eglMakeCurrent"))?;
        // Transparent: the scrim's alpha shows the desktop through.
        self.painter.clear(size_px, [0.0, 0.0, 0.0, 0.0]);
        self.painter.paint_and_update_textures(size_px, ppp, prims, &mut self.pending);
        self.pending.clear();
        self.egl.swap_buffers(self.display, t.surface).map_err(err("eglSwapBuffers"))
    }

    /// Destroys the window target before its wl_surface goes; the context and painter
    /// (with the font atlas and icon textures egui sent once) stay.
    pub fn close(&mut self) {
        if let Some(t) = self.target.take() {
            self.release();
            let _ = self.egl.destroy_surface(self.display, t.surface);
        }
    }

    fn release(&self) {
        let _ = self.egl.make_current(self.display, None, None, Some(self.context));
    }
}

impl Drop for Gl {
    fn drop(&mut self) {
        self.release(); // the painter frees GL objects, which needs the context current
        self.painter.destroy();
        self.close();
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
    }
}
