//! One EGL context drawing the layer surface and, while open, the preview popup.
//! Each surface has its own egui context, so each gets its own painter (texture ids differ).
//! Also allocates the dma-buf a capture lands in and samples it into a mipmapped texture.

use egui_glow::glow::{self, HasContext};
use khronos_egl as egl;
use super::dmabuf::*;
use std::{
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
    sync::Arc,
};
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
    /// Texture updates made while a surface was missing, applied at its next paint.
    bar_pending: egui::TexturesDelta,
    popup_pending: egui::TexturesDelta,
    surfaceless: bool,
    /// dma-buf capture support, or why there is none.
    dmabuf: Result<Dmabuf, String>,
    thumb: Option<Thumb>,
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
        let painters = egui_glow::Painter::new(gl.clone(), "", None, false)
            .and_then(|p| Ok((p, egui_glow::Painter::new(gl, "", None, false)?)));
        let (painter, popup_painter) = match painters {
            Ok(p) => p,
            Err(e) => {
                let _ = egl.make_current(display, None, None, None);
                let _ = egl.destroy_surface(display, bar.surface);
                return Err(e.to_string());
            }
        };
        let exts = egl.query_string(Some(display), egl::EXTENSIONS).map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let surfaceless = exts.contains("EGL_KHR_surfaceless_context");
        let dmabuf = Dmabuf::new(&egl, display, &exts, popup_painter.gl());
        if let Err(e) = &dmabuf {
            eprintln!("statusbar: capture: no dma-buf, shm only: {e}");
        }
        Ok(Self {
            egl, display, config, context, bar: Some(bar), popup: None, painter, popup_painter,
            bar_pending: Default::default(), popup_pending: Default::default(), surfaceless, dmabuf, thumb: None,
        })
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
        self.bar_pending.append(std::mem::take(tex));
        let Some(t) = &self.bar else { return Ok(()) };
        draw(&self.egl, self.display, self.context, t, &mut self.painter, size_px, ppp, prims, &mut self.bar_pending)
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
    /// Without the extension the bar's surface is made current instead.
    fn release(&self) {
        let s = if self.surfaceless { None } else { self.bar.as_ref().map(|t| t.surface) };
        let _ = self.egl.make_current(self.display, s, s, Some(self.context));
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
        self.popup_pending.append(std::mem::take(tex));
        let Some(t) = &self.popup else { return Ok(()) };
        draw(&self.egl, self.display, self.context, t, &mut self.popup_painter, size_px, ppp, prims, &mut self.popup_pending)
    }

    /// Allocates a `w`x`h` dma-buf with exactly `modifier` on the device sway named (`dev`, a
    /// dev_t), and the texture it is sampled into; returns its fd, stride and offset for a wl_buffer.
    pub fn alloc_thumb(&mut self, dev: u64, w: u32, h: u32, fourcc: u32, modifier: u64) -> Result<(BorrowedFd<'_>, u32, u32), String> {
        self.free_thumb();
        let d = self.dmabuf.as_ref().map_err(Clone::clone)?;
        if !same_gpu(dev, d.rdev) {
            return Err(format!("capture device {dev:#x} is not on our render node's GPU ({:#x})", d.rdev));
        }
        // SAFETY: `d.dev` is a live gbm device; the bo is destroyed here, the fd keeps the memory.
        let (fd, stride, offset) = unsafe {
            let bo = (d.gbm.bo_create_with_modifiers2)(d.dev, w, h, fourcc, &modifier, 1, GBM_BO_USE_RENDERING);
            if bo.is_null() {
                return Err(format!("gbm_bo_create_with_modifiers2 {w}x{h} {modifier:#x} failed"));
            }
            let (planes, fd) = ((d.gbm.bo_get_plane_count)(bo), (d.gbm.bo_get_fd)(bo));
            let (stride, offset) = ((d.gbm.bo_get_stride)(bo), (d.gbm.bo_get_offset)(bo, 0));
            (d.gbm.bo_destroy)(bo);
            if fd < 0 {
                return Err("gbm_bo_get_fd failed".into());
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if planes != 1 {
                return Err(format!("{planes} planes for {modifier:#x}"));
            }
            (fd, stride, offset)
        };
        let attrs = [
            egl::WIDTH as usize, w as usize, egl::HEIGHT as usize, h as usize,
            LINUX_DRM_FOURCC_EXT, fourcc as usize,
            DMA_BUF_PLANE0_FD_EXT, fd.as_raw_fd() as usize,
            DMA_BUF_PLANE0_OFFSET_EXT, offset as usize,
            DMA_BUF_PLANE0_PITCH_EXT, stride as usize,
            DMA_BUF_PLANE0_MODIFIER_LO_EXT, (modifier & 0xffff_ffff) as usize,
            DMA_BUF_PLANE0_MODIFIER_HI_EXT, (modifier >> 32) as usize,
            egl::ATTRIB_NONE,
        ];
        // SAFETY: NO_CONTEXT and a null client buffer are what EGL_LINUX_DMA_BUF_EXT takes.
        let image = unsafe {
            self.egl.create_image(self.display, egl::Context::from_ptr(egl::NO_CONTEXT), LINUX_DMA_BUF_EXT, egl::ClientBuffer::from_ptr(std::ptr::null_mut()), &attrs)
        }
        .map_err(err("eglCreateImage(dma-buf)"))?;
        self.release();
        let gl = self.popup_painter.gl().clone();
        let (mw, mh) = ((w / 2).max(1), (h / 2).max(1));
        // SAFETY: the context is current; every object made here is owned by `thumb` (the mip
        // texture by the painter) and freed in `free_thumb`.
        let complete = unsafe {
            fn new<T>(r: Result<T, String>) -> Result<T, String> {
                r.map_err(|e| format!("GL: {e}"))
            }
            let src = new(gl.create_texture())?;
            gl.bind_texture(glow::TEXTURE_2D, Some(src));
            (d.image_target_texture)(glow::TEXTURE_2D, image.as_ptr());
            let mip = new(gl.create_texture())?;
            gl.bind_texture(glow::TEXTURE_2D, Some(mip));
            gl.tex_storage_2d(glow::TEXTURE_2D, (32 - mw.max(mh).leading_zeros()) as i32, glow::RGBA8, mw as i32, mh as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let (read, write) = (new(gl.create_framebuffer())?, new(gl.create_framebuffer())?);
            self.thumb = Some(Thumb { fd, image, src, mip, read, write, id: self.popup_painter.register_native_texture(mip), size: (w, h) });
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(read));
            gl.framebuffer_texture_2d(glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(src), 0);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(write));
            gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(mip), 0);
            let complete = [glow::READ_FRAMEBUFFER, glow::DRAW_FRAMEBUFFER].map(|f| gl.check_framebuffer_status(f) == glow::FRAMEBUFFER_COMPLETE);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            complete == [true, true]
        };
        if !complete {
            self.free_thumb();
            return Err(format!("dma-buf {modifier:#x} is not a complete framebuffer"));
        }
        let t = self.thumb.as_ref().expect("set above");
        Ok((t.fd.as_fd(), stride, offset))
    }

    /// Waits for the capture's write to finish, then downscales it on the GPU: a linear blit to
    /// half size (an exact 2x2 average) and a mipmap chain, sampled LINEAR_MIPMAP_LINEAR by egui.
    pub fn read_thumb(&mut self) -> Result<egui::TextureId, String> {
        let t = self.thumb.as_ref().ok_or("no dma-buf allocated")?;
        wait_fence(t.fd.as_fd())?;
        self.release();
        let gl = self.popup_painter.gl();
        let (w, h) = (t.size.0 as i32, t.size.1 as i32);
        // SAFETY: the context is current and the objects are live (owned by `thumb`).
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(t.read));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(t.write));
            gl.blit_framebuffer(0, 0, w, h, 0, 0, (w / 2).max(1), (h / 2).max(1), glow::COLOR_BUFFER_BIT, glow::LINEAR);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, Some(t.mip));
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.bind_texture(glow::TEXTURE_2D, None);
            // Submit the read before the next frame request lets sway write the buffer again.
            gl.flush();
        }
        Ok(t.id)
    }

    /// Whether dma-buf capture is supported at all (else `new` logged why).
    pub fn has_dmabuf(&self) -> bool {
        self.dmabuf.is_ok()
    }

    /// The registered texture of the current dma-buf capture.
    pub fn thumb_id(&self) -> Option<egui::TextureId> {
        self.thumb.as_ref().map(|t| t.id)
    }

    /// Frees the capture's dma-buf and textures (the popup closed, or the capture fell back to shm).
    pub fn free_thumb(&mut self) {
        let Some(t) = self.thumb.take() else { return };
        self.release();
        let gl = self.popup_painter.gl().clone();
        // SAFETY: the context is current; these objects were made by `alloc_thumb`.
        unsafe {
            gl.delete_framebuffer(t.read);
            gl.delete_framebuffer(t.write);
            gl.delete_texture(t.src);
        }
        self.popup_painter.free_texture(t.id); // deletes the mip texture
        let _ = self.egl.destroy_image(self.display, t.image);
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
    let current = egl.make_current(display, Some(surface), Some(surface), Some(context)).map_err(err("eglMakeCurrent"));
    // Never block in swap: sway sends no frame callbacks to a covered surface (see design doc).
    // The interval belongs to the surface current at the call, so set it for each one.
    if let Err(e) = current.and_then(|()| egl.swap_interval(display, 0).map_err(err("eglSwapInterval"))) {
        let _ = egl.destroy_surface(display, surface);
        return Err(e);
    }
    Ok(Target { surface, window })
}

#[allow(clippy::too_many_arguments)]
fn draw(egl: &egl::DynamicInstance<egl::EGL1_5>, display: egl::Display, context: egl::Context, t: &Target, painter: &mut egui_glow::Painter, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String> {
    egl.make_current(display, Some(t.surface), Some(t.surface), Some(context)).map_err(err("eglMakeCurrent"))?;
    // Transparent: each surface paints its own background, and shows what is behind the rest
    // (the bar's strip over the popups' top borders, a menu's corners and shadow).
    painter.clear(size_px, [0.0; 4]);
    painter.paint_and_update_textures(size_px, ppp, prims, tex);
    tex.clear();
    egl.swap_buffers(display, t.surface).map_err(err("eglSwapBuffers"))
}

impl Drop for Gl {
    fn drop(&mut self) {
        self.release(); // painters free GL objects, which needs the context current
        self.free_thumb();
        self.painter.destroy();
        self.popup_painter.destroy();
        self.close_popup();
        self.close_bar();
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
    }
}
