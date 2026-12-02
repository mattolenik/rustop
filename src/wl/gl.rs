//! One EGL context drawing the layer surface and, while open, the preview popup.
//! Each surface has its own egui context, so each gets its own painter (texture ids differ).
//! Also allocates the dma-buf a capture lands in and samples it into a mipmapped texture.

use egui_glow::glow::{self, HasContext};
use khronos_egl as egl;
use std::{
    ffi::{CStr, c_void},
    fs::File,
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
        let painter = egui_glow::Painter::new(gl.clone(), "", None, false).map_err(|e| e.to_string())?;
        let popup_painter = egui_glow::Painter::new(gl, "", None, false).map_err(|e| e.to_string())?;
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

const GBM_BO_USE_RENDERING: u32 = 1 << 2;
const LINUX_DMA_BUF_EXT: egl::Enum = 0x3270;
const LINUX_DRM_FOURCC_EXT: usize = 0x3271;
const DMA_BUF_PLANE0_FD_EXT: usize = 0x3272;
const DMA_BUF_PLANE0_OFFSET_EXT: usize = 0x3273;
const DMA_BUF_PLANE0_PITCH_EXT: usize = 0x3274;
const DMA_BUF_PLANE0_MODIFIER_LO_EXT: usize = 0x3443;
const DMA_BUF_PLANE0_MODIFIER_HI_EXT: usize = 0x3444;
const DEVICE_EXT: egl::Int = 0x322C;
const DRM_RENDER_NODE_FILE_EXT: egl::Int = 0x3377;

/// The libgbm calls used, loaded at runtime so a missing libgbm means shm, not a failed start.
struct Gbm {
    create_device: unsafe extern "C" fn(i32) -> *mut c_void,
    device_destroy: unsafe extern "C" fn(*mut c_void),
    bo_create_with_modifiers2: unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u64, u32, u32) -> *mut c_void,
    bo_get_plane_count: unsafe extern "C" fn(*mut c_void) -> i32,
    bo_get_fd: unsafe extern "C" fn(*mut c_void) -> i32,
    bo_get_stride: unsafe extern "C" fn(*mut c_void) -> u32,
    bo_get_offset: unsafe extern "C" fn(*mut c_void, i32) -> u32,
    bo_destroy: unsafe extern "C" fn(*mut c_void),
}

/// What dma-buf capture needs: gbm on our EGL display's render node, and the import entry point.
/// EGL_MESA_image_dma_buf_export can't be used to allocate: radeonsi exports GL textures with
/// DRM_FORMAT_MOD_INVALID (measured), so the modifier couldn't be chosen.
struct Dmabuf {
    gbm: Gbm,
    dev: *mut c_void,
    /// The render node (kept open for the gbm device) and its dev_t.
    _node: File,
    rdev: u64,
    image_target_texture: unsafe extern "C" fn(u32, *const c_void),
}

/// One capture buffer: the dma-buf, its EGL image and texture, and the half-size mipmapped copy
/// egui samples (registered as `id`).
struct Thumb {
    fd: OwnedFd,
    image: egl::Image,
    src: glow::Texture,
    mip: glow::Texture,
    read: glow::Framebuffer,
    write: glow::Framebuffer,
    id: egui::TextureId,
    size: (u32, u32),
}

impl Dmabuf {
    fn new(egl: &egl::DynamicInstance<egl::EGL1_5>, display: egl::Display, exts: &str, gl: &glow::Context) -> Result<Self, String> {
        let client = egl.query_string(None, egl::EXTENSIONS).map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let has = |list: &str, ext: &str| list.split(' ').any(|e| e == ext);
        let missing = [
            (has(&client, "EGL_EXT_device_query"), "EGL_EXT_device_query"),
            (has(exts, "EGL_EXT_image_dma_buf_import"), "EGL_EXT_image_dma_buf_import"),
            (has(exts, "EGL_EXT_image_dma_buf_import_modifiers"), "EGL_EXT_image_dma_buf_import_modifiers"),
            (gl.supported_extensions().contains("GL_OES_EGL_image"), "GL_OES_EGL_image"),
        ];
        if let Some((_, ext)) = missing.iter().find(|(ok, _)| !ok) {
            return Err(format!("{ext} missing"));
        }
        let proc = |name: &str| egl.get_proc_address(name).map(|f| f as *const c_void).ok_or(format!("no {name}"));
        // SAFETY: the signatures are those of EGL_EXT_device_query and GL_OES_EGL_image.
        let (query_display, query_device, image_target_texture) = unsafe {
            (
                std::mem::transmute::<*const c_void, unsafe extern "C" fn(*mut c_void, egl::Int, *mut egl::Attrib) -> egl::Boolean>(proc("eglQueryDisplayAttribEXT")?),
                std::mem::transmute::<*const c_void, unsafe extern "C" fn(*mut c_void, egl::Int) -> *const std::ffi::c_char>(proc("eglQueryDeviceStringEXT")?),
                std::mem::transmute::<*const c_void, unsafe extern "C" fn(u32, *const c_void)>(proc("glEGLImageTargetTexture2DOES")?),
            )
        };
        let mut device: egl::Attrib = 0;
        // SAFETY: `display` is initialised; the returned string is owned by EGL.
        let node = unsafe {
            if query_display(display.as_ptr(), DEVICE_EXT, &mut device) == egl::FALSE {
                return Err("eglQueryDisplayAttribEXT(EGL_DEVICE_EXT) failed".into());
            }
            let s = query_device(device as *mut c_void, DRM_RENDER_NODE_FILE_EXT);
            if s.is_null() {
                return Err("no DRM render node for the EGL device".into());
            }
            CStr::from_ptr(s).to_string_lossy().into_owned()
        };
        let file = File::options().read(true).write(true).open(&node).map_err(|e| format!("{node}: {e}"))?;
        let rdev = std::os::unix::fs::MetadataExt::rdev(&file.metadata().map_err(|e| format!("{node}: {e}"))?);
        let gbm = Gbm::load()?;
        // SAFETY: `file` is an open render node and stays open as long as the device.
        let dev = unsafe { (gbm.create_device)(file.as_raw_fd()) };
        if dev.is_null() {
            return Err(format!("gbm_create_device({node}) failed"));
        }
        Ok(Self { gbm, dev, _node: file, rdev, image_target_texture })
    }
}

impl Drop for Dmabuf {
    fn drop(&mut self) {
        // SAFETY: created in `new`; every bo was destroyed right after export.
        unsafe { (self.gbm.device_destroy)(self.dev) }
    }
}

impl Gbm {
    fn load() -> Result<Self, String> {
        // SAFETY: dlopen/dlsym with NUL-terminated names; libgbm is never unloaded, and each symbol
        // is transmuted to its signature in gbm.h.
        unsafe {
            let lib = libc::dlopen(c"libgbm.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if lib.is_null() {
                return Err("libgbm.so.1 not found".into());
            }
            fn sym<T>(lib: *mut c_void, name: &CStr) -> Result<T, String> {
                // SAFETY: see `load`.
                let p = unsafe { libc::dlsym(lib, name.as_ptr()) };
                if p.is_null() { Err(format!("libgbm has no {name:?}")) } else { Ok(unsafe { std::mem::transmute_copy(&p) }) }
            }
            Ok(Self {
                create_device: sym(lib, c"gbm_create_device")?,
                device_destroy: sym(lib, c"gbm_device_destroy")?,
                bo_create_with_modifiers2: sym(lib, c"gbm_bo_create_with_modifiers2")?,
                bo_get_plane_count: sym(lib, c"gbm_bo_get_plane_count")?,
                bo_get_fd: sym(lib, c"gbm_bo_get_fd")?,
                bo_get_stride: sym(lib, c"gbm_bo_get_stride")?,
                bo_get_offset: sym(lib, c"gbm_bo_get_offset")?,
                bo_destroy: sym(lib, c"gbm_bo_destroy")?,
            })
        }
    }
}

/// Whether two DRM nodes (dev_t) are the same GPU. The protocol may name the primary node instead
/// of the render node, so compare the devices behind them in sysfs.
fn same_gpu(a: u64, b: u64) -> bool {
    let dev = |d: u64| std::fs::canonicalize(format!("/sys/dev/char/{}:{}/device", libc::major(d), libc::minor(d))).ok();
    a == b || dev(a).is_some_and(|p| Some(p) == dev(b))
}

/// `struct dma_buf_export_sync_file` from linux/dma-buf.h.
#[repr(C)]
struct ExportSyncFile {
    flags: u32,
    fd: i32,
}
/// linux/dma-buf.h: `_IOWR(DMA_BUF_BASE ('b'), 2, struct dma_buf_export_sync_file)`.
const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: u64 = 0xC000_0000 | (size_of::<ExportSyncFile>() as u64) << 16 | (b'b' as u64) << 8 | 2;
/// linux/dma-buf.h: `DMA_BUF_SYNC_READ`, the fences a reader waits for (the writes).
const DMA_BUF_SYNC_READ: u32 = 1;

/// Waits up to 100 ms for the writes pending on the dma-buf `buf` (its implicit fence).
fn wait_fence(buf: BorrowedFd) -> Result<(), String> {
    let mut arg = ExportSyncFile { flags: DMA_BUF_SYNC_READ, fd: -1 };
    // SAFETY: `arg` matches the ioctl's struct; on success the kernel gives us a new sync_file fd.
    if unsafe { libc::ioctl(buf.as_raw_fd(), DMA_BUF_IOCTL_EXPORT_SYNC_FILE as _, &mut arg) } != 0 {
        return Err(format!("DMA_BUF_IOCTL_EXPORT_SYNC_FILE: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: a fresh fd we own.
    let sync = unsafe { OwnedFd::from_raw_fd(arg.fd) };
    let mut p = libc::pollfd { fd: sync.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: one valid pollfd.
    match unsafe { libc::poll(&mut p, 1, 100) } {
        1 => Ok(()),
        0 => Err("capture fence not signalled after 100 ms".into()),
        _ => Err(format!("poll(sync_file): {}", std::io::Error::last_os_error())),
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
    painter.clear(size_px, [0.0, 0.0, 0.0, 1.0]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_sync_file_ioctl_number() {
        assert_eq!(DMA_BUF_IOCTL_EXPORT_SYNC_FILE, 0xC008_6202); // as computed by linux/dma-buf.h
    }

    #[test]
    fn same_gpu_by_dev_t_or_sysfs() {
        assert!(same_gpu(libc::makedev(226, 128), libc::makedev(226, 128)));
        assert!(!same_gpu(libc::makedev(4095, 1), libc::makedev(4095, 2))); // no such nodes
    }
}
