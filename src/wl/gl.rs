//! One EGL context drawing the layer surface and, while open, the preview popup.
//! Each surface has its own egui context, so each gets its own painter (texture ids differ).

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
    /// `None` between a layer `closed` and the new layer's first configure.
    bar: Option<Target>,
    popup: Option<Target>,
    painter: egui_glow::Painter,
    popup_painter: egui_glow::Painter,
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
        let bar = target(&egl, display, config, context, wl_surface, w, h)?;
        // SAFETY: the context is current on this thread, the only thread that renders.
        let gl = unsafe {
            glow::Context::from_loader_function(|s| {
                egl.get_proc_address(s).map_or(std::ptr::null(), |f| f as *const _)
            })
        };
        let gl = Arc::new(gl);
        let painter = egui_glow::Painter::new(gl.clone(), "", None, false).map_err(|e| e.to_string())?;
        let popup_painter = egui_glow::Painter::new(gl, "", None, false).map_err(|e| e.to_string())?;
        Ok(Self { egl, display, config, context, bar: Some(bar), popup: None, painter, popup_painter })
    }

    pub fn has_bar(&self) -> bool {
        self.bar.is_some()
    }

    pub fn resize(&self, w: i32, h: i32) {
        if let Some(t) = &self.bar {
            t.window.resize(w, h, 0, 0);
        }
    }

    pub fn paint(&mut self, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
        let Some(t) = &self.bar else { return Ok(()) };
        draw(&self.egl, self.display, self.context, t, &mut self.painter, size_px, ppp, prims, tex)
    }

    /// Drops the bar's EGL surface before its layer surface goes. The context and painters
    /// stay: the egui contexts sent their font atlas and textures once, to these painters.
    pub fn close_bar(&mut self) {
        if let Some(t) = self.bar.take() {
            self.release();
            let _ = self.egl.destroy_surface(self.display, t.surface);
        }
    }

    /// Creates the bar's EGL surface on a new layer `wl_surface` (which must outlive it).
    pub fn reopen_bar(&mut self, wl_surface: &WlSurface, w: i32, h: i32) -> Result<(), String> {
        self.close_bar();
        self.bar = Some(target(&self.egl, self.display, self.config, self.context, wl_surface, w, h)?);
        Ok(())
    }

    /// Keeps the context current without any surface (EGL_KHR_surfaceless_context, in Mesa),
    /// so a surface can be destroyed; each paint makes its own surface current again.
    fn release(&self) {
        let _ = self.egl.make_current(self.display, None, None, Some(self.context));
    }

    /// Creates the popup's EGL surface on `wl_surface` (which must outlive it, see `close_popup`).
    pub fn open_popup(&mut self, wl_surface: &WlSurface, w: i32, h: i32) -> Result<(), String> {
        self.close_popup();
        self.popup = Some(target(&self.egl, self.display, self.config, self.context, wl_surface, w, h)?);
        Ok(())
    }

    pub fn resize_popup(&self, w: i32, h: i32) {
        if let Some(t) = &self.popup {
            t.window.resize(w, h, 0, 0);
        }
    }

    pub fn close_popup(&mut self) {
        if let Some(t) = self.popup.take() {
            self.release();
            let _ = self.egl.destroy_surface(self.display, t.surface);
        }
    }

    /// Paints the popup; the popup painter keeps its textures across opens, as its egui context does.
    pub fn paint_popup(&mut self, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
        let Some(t) = &self.popup else { return Ok(()) };
        draw(&self.egl, self.display, self.context, t, &mut self.popup_painter, size_px, ppp, prims, tex)
    }
}

/// An EGL window surface on `wl_surface`, left current with swap interval 0.
fn target(egl: &egl::DynamicInstance<egl::EGL1_5>, display: egl::Display, config: egl::Config, context: egl::Context, wl_surface: &WlSurface, w: i32, h: i32) -> Result<Target, String> {
    let window = WlEglSurface::new(wl_surface.id(), w, h).map_err(|e| format!("wl_egl_window: {e}"))?;
    // SAFETY: `window` is a live wl_egl_window on the same wl_display; it outlives the EGL surface (see Drop).
    let surface = unsafe {
        egl.create_platform_window_surface(display, config, window.ptr() as egl::NativeWindowType, &[egl::ATTRIB_NONE])
    }
    .map_err(err("eglCreatePlatformWindowSurface"))?;
    egl.make_current(display, Some(surface), Some(surface), Some(context)).map_err(err("eglMakeCurrent"))?;
    // Never block in swap: sway sends no frame callbacks to a covered surface (see design doc).
    // The interval belongs to the surface current at the call, so set it for each one.
    egl.swap_interval(display, 0).map_err(err("eglSwapInterval"))?;
    Ok(Target { surface, window })
}

#[allow(clippy::too_many_arguments)]
fn draw(egl: &egl::DynamicInstance<egl::EGL1_5>, display: egl::Display, context: egl::Context, t: &Target, painter: &mut egui_glow::Painter, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
    egl.make_current(display, Some(t.surface), Some(t.surface), Some(context)).map_err(err("eglMakeCurrent"))?;
    painter.clear(size_px, [0.0, 0.0, 0.0, 1.0]);
    painter.paint_and_update_textures(size_px, ppp, prims, tex);
    egl.swap_buffers(display, t.surface).map_err(err("eglSwapBuffers"))
}

impl Drop for Gl {
    fn drop(&mut self) {
        self.release(); // painters free GL objects, which needs the context current
        self.painter.destroy();
        self.popup_painter.destroy();
        self.close_popup();
        self.close_bar();
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
    }
}
