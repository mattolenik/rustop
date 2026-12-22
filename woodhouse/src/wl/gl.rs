//! One EGL context, current without a surface while hidden, drawing the overlay while shown.
//! Also allocates the dma-bufs captures land in and shrinks them into thumbnails.

use super::dmabuf::*;
use egui::ColorImage;
use egui_glow::glow::{self, HasContext};
use khronos_egl as egl;
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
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
    /// dma-buf capture support, or why there is none.
    dmabuf: Result<Dmabuf, String>,
    /// `same_gpu` per capture device: it reads sysfs, and the answer doesn't change.
    same_gpu: HashMap<u64, bool>,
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
        let dmabuf = Dmabuf::new(&egl, display, &exts, painter.gl());
        match &dmabuf {
            Ok(_) => eprintln!("woodhouse: thumbnails: dma-buf, GPU downscale (surfaceless context while hidden)"),
            Err(e) => eprintln!("woodhouse: thumbnails: shm, CPU downscale: {e}"),
        }
        Ok(Gl { egl, display, config, context, target: None, painter, pending: Default::default(), dmabuf, same_gpu: HashMap::new() })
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
        let Some(t) = &self.target else {
            // Hidden: free now (dropped thumbnails must not hold GPU memory); uploads wait.
            let free = std::mem::take(&mut self.pending.free);
            self.pending.set.retain(|id, _| !free.contains(id));
            self.release();
            free.into_iter().for_each(|id| self.painter.free_texture(id));
            return Ok(());
        };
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

    /// Whether dma-buf capture is supported at all (else `new` logged why).
    pub fn has_dmabuf(&self) -> bool {
        self.dmabuf.is_ok()
    }

    /// Allocates a `w`x`h` dma-buf with exactly `modifier` on the device sway named (`dev`, a
    /// dev_t) for sway to capture into, and the half- and quarter-size dma-bufs `shrink`
    /// halves through. All three come from gbm, not GL: Mesa keeps freed GL buffers cached
    /// (still ours in fdinfo), but frees an imported dma-buf once it is released.
    pub fn alloc_capture(&mut self, dev: u64, w: u32, h: u32, fourcc: u32, modifier: u64) -> Result<CaptureBuf, String> {
        let rdev = self.dmabuf.as_ref().map_err(Clone::clone)?.rdev;
        if !*self.same_gpu.entry(dev).or_insert_with(|| same_gpu(dev, rdev)) {
            return Err(format!("capture device {dev:#x} is not on our render node's GPU ({rdev:#x})"));
        }
        let (fd, stride, offset) = self.gbm_alloc(w, h, fourcc, modifier)?;
        let mut layers = Vec::new();
        let sizes = [(w, h), ((w / 2).max(1), (h / 2).max(1)), ((w / 4).max(1), (h / 4).max(1))];
        for (i, (lw, lh)) in sizes.into_iter().enumerate() {
            let made = match i {
                0 => self.import(fd.as_fd(), (lw, lh), fourcc, modifier, stride, offset),
                _ => self.gbm_alloc(lw, lh, fourcc, modifier).and_then(|(f, st, o)| self.import(f.as_fd(), (lw, lh), fourcc, modifier, st, o)),
            };
            match made {
                Ok(l) => layers.push(l),
                Err(e) => {
                    layers.into_iter().for_each(|l| self.free_layer(l));
                    return Err(e);
                }
            }
        }
        let layers: [Layer; 3] = layers.try_into().map_err(|_| "three layers")?;
        Ok(CaptureBuf { fd, stride, offset, layers, size: (w, h), to: crate::thumbs::fit(w, h) })
    }

    /// A `w`x`h` gbm buffer with exactly `modifier`: its dma-buf fd, stride and offset.
    fn gbm_alloc(&self, w: u32, h: u32, fourcc: u32, modifier: u64) -> Result<(OwnedFd, u32, u32), String> {
        let d = self.dmabuf.as_ref().map_err(Clone::clone)?;
        // SAFETY: `d.dev` is a live gbm device; the bo is destroyed here, the fd keeps the memory.
        unsafe {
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
            Ok((fd, stride, offset))
        }
    }

    /// Imports a dma-buf as a texture with a complete framebuffer on it.
    fn import(&mut self, fd: BorrowedFd, (w, h): (u32, u32), fourcc: u32, modifier: u64, stride: u32, offset: u32) -> Result<Layer, String> {
        let target = self.dmabuf.as_ref().map_err(Clone::clone)?.image_target_texture;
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
        let gl = self.painter.gl().clone();
        // SAFETY: the context is current; the objects made here belong to the returned layer.
        let made = unsafe {
            gl.create_texture().and_then(|tex| match gl.create_framebuffer() {
                Ok(fbo) => Ok((tex, fbo)),
                Err(e) => {
                    gl.delete_texture(tex);
                    Err(e)
                }
            })
        };
        let (tex, fbo) = match made {
            Ok(t) => t,
            Err(e) => {
                let _ = self.egl.destroy_image(self.display, image);
                return Err(format!("GL: {e}"));
            }
        };
        let layer = Layer { image, tex, fbo };
        // SAFETY: as above.
        let complete = unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            target(glow::TEXTURE_2D, image.as_ptr());
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
            let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            ok
        };
        if !complete {
            self.free_layer(layer);
            return Err(format!("dma-buf {modifier:#x} is not a complete framebuffer"));
        }
        Ok(layer)
    }

    /// Waits for the capture's write to finish, then shrinks it on the GPU: linear blits to
    /// half size (exact 2x2 averages) while still at least twice `b.to`, alternating between
    /// the half- and quarter-size buffers, a last linear blit to `b.to`, and reads that back.
    pub fn shrink(&mut self, b: &CaptureBuf) -> Result<ColorImage, String> {
        wait_fence(b.fd.as_fd())?;
        self.release();
        let gl = self.painter.gl();
        let (tw, th) = (b.to.0 as i32, b.to.1 as i32);
        let (mut cur, mut next) = (0, 1);
        let (mut w, mut h) = (b.size.0 as i32, b.size.1 as i32);
        let mut px = vec![0u8; (tw * th * 4) as usize];
        // SAFETY: the context is current and the objects are live (owned by `b`).
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            let blit = |from: usize, to: usize, (w, h): (i32, i32), (nw, nh): (i32, i32)| {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(b.layers[from].fbo));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(b.layers[to].fbo));
                gl.blit_framebuffer(0, 0, w, h, 0, 0, nw, nh, glow::COLOR_BUFFER_BIT, glow::LINEAR);
            };
            while w >= 2 * tw && h >= 2 * th {
                blit(cur, next, (w, h), (w / 2, h / 2));
                (w, h) = (w / 2, h / 2);
                (cur, next) = (next, if next == 1 { 2 } else { 1 });
            }
            blit(cur, next, (w, h), (tw, th));
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(b.layers[next].fbo));
            gl.read_pixels(0, 0, tw, th, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if let Some(e) = Some(gl.get_error()).filter(|e| *e != glow::NO_ERROR) {
                return Err(format!("GL error {e:#x} shrinking a capture"));
            }
        }
        // Window content is opaque; an ARGB window's alpha would only darken the thumbnail.
        px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        Ok(ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &px))
    }

    /// Frees a buffer made by `alloc_capture` (its fd closes with it).
    pub fn free_capture(&mut self, b: CaptureBuf) {
        b.layers.into_iter().for_each(|l| self.free_layer(l));
        // SAFETY: the context is current (`free_layer`). Mesa frees a released dma-buf once
        // the GPU is done with it, checked at the next submission: let that be now.
        unsafe { self.painter.gl().finish() };
    }

    fn free_layer(&mut self, l: Layer) {
        self.release();
        let gl = self.painter.gl();
        // SAFETY: the context is current; these objects were made by `import`.
        unsafe {
            gl.delete_framebuffer(l.fbo);
            gl.delete_texture(l.tex);
        }
        let _ = self.egl.destroy_image(self.display, l.image);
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
