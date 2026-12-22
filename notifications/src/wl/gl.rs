//! One EGL context and painter drawing whichever layer surface is open.
//! Cut down from ~/widgets/rustop/statusbar/src/wl/gl.rs (no popup, no capture).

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
    /// `None` while no layer surface exists.
    target: Option<Target>,
    painter: egui_glow::Painter,
    /// Texture updates made while no surface existed, applied at the next paint.
    pending: egui::TexturesDelta,
    surfaceless: bool,
}

fn err(what: &'static str) -> impl Fn(egl::Error) -> String {
    move |e| format!("{what}: {e}")
}

impl Gl {
    /// `conn` must outlive the returned value; so must `wl_surface` (see `close`).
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
        let t = target(&egl, display, config, context, wl_surface, w, h)?;
        // SAFETY: the context is current on this thread, the only thread that renders.
        let gl = unsafe {
            glow::Context::from_loader_function(|s| {
                egl.get_proc_address(s).map_or(std::ptr::null(), |f| f as *const _)
            })
        };
        let painter = match egui_glow::Painter::new(Arc::new(gl), "", None, false) {
            Ok(p) => p,
            Err(e) => {
                let _ = egl.make_current(display, None, None, None);
                let _ = egl.destroy_surface(display, t.surface);
                return Err(e.to_string());
            }
        };
        let exts = egl.query_string(Some(display), egl::EXTENSIONS).map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let surfaceless = exts.contains("EGL_KHR_surfaceless_context");
        Ok(Self { egl, display, config, context, target: Some(t), painter, pending: Default::default(), surfaceless })
    }

    pub fn has_target(&self) -> bool {
        self.target.is_some()
    }

    pub fn resize(&self, w: i32, h: i32) {
        if let Some(t) = &self.target {
            t.window.resize(w, h, 0, 0);
        }
    }

    /// Paints over a transparent background: the space between bubbles shows through.
    pub fn paint(&mut self, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
        self.pending.append(std::mem::take(tex));
        let Some(t) = &self.target else { return Ok(()) };
        self.egl.make_current(self.display, Some(t.surface), Some(t.surface), Some(self.context)).map_err(err("eglMakeCurrent"))?;
        self.painter.clear(size_px, [0.0; 4]);
        self.painter.paint_and_update_textures(size_px, ppp, prims, &mut self.pending);
        self.pending.clear();
        self.egl.swap_buffers(self.display, t.surface).map_err(err("eglSwapBuffers"))
    }

    /// Drops the EGL surface before its layer surface goes. Context and painter stay: the
    /// egui context sent its font atlas once, to this painter.
    pub fn close(&mut self) {
        if let Some(t) = self.target.take() {
            self.release();
            let _ = self.egl.destroy_surface(self.display, t.surface);
        }
    }

    /// Creates the EGL surface on a new layer `wl_surface` (which must outlive it).
    pub fn reopen(&mut self, wl_surface: &WlSurface, w: i32, h: i32) -> Result<(), String> {
        self.close();
        self.target = Some(target(&self.egl, self.display, self.config, self.context, wl_surface, w, h)?);
        Ok(())
    }

    /// Keeps the context current without a surface (EGL_KHR_surfaceless_context, in Mesa), so
    /// the surface can be destroyed; without the extension, the current surface stays.
    fn release(&self) {
        let s = if self.surfaceless { None } else { self.target.as_ref().map(|t| t.surface) };
        let _ = self.egl.make_current(self.display, s, s, Some(self.context));
    }
}

/// An EGL window surface on `wl_surface`, left current with swap interval 0.
fn target(egl: &egl::DynamicInstance<egl::EGL1_5>, display: egl::Display, config: egl::Config, context: egl::Context, wl_surface: &WlSurface, w: i32, h: i32) -> Result<Target, String> {
    let window = WlEglSurface::new(wl_surface.id(), w, h).map_err(|e| format!("wl_egl_window: {e}"))?;
    // SAFETY: `window` is a live wl_egl_window on the same wl_display; it outlives the EGL surface.
    let surface = unsafe {
        egl.create_platform_window_surface(display, config, window.ptr() as egl::NativeWindowType, &[egl::ATTRIB_NONE])
    }
    .map_err(err("eglCreatePlatformWindowSurface"))?;
    let current = egl.make_current(display, Some(surface), Some(surface), Some(context)).map_err(err("eglMakeCurrent"));
    // Never block in swap: sway sends no frame callbacks to a covered surface.
    if let Err(e) = current.and_then(|()| egl.swap_interval(display, 0).map_err(err("eglSwapInterval"))) {
        let _ = egl.destroy_surface(display, surface);
        return Err(e);
    }
    Ok(Target { surface, window })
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
