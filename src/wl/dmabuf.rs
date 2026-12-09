//! dma-buf capture support: gbm allocation on our render node, the EGL import entry points,
//! and the implicit-fence wait. `Gl` owns these and does the GL side.

use egui_glow::glow::{self, HasContext};
use khronos_egl as egl;
use std::{
    ffi::{CStr, c_void},
    fs::File,
    os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
};

pub(super) const GBM_BO_USE_RENDERING: u32 = 1 << 2;
pub(super) const LINUX_DMA_BUF_EXT: egl::Enum = 0x3270;
pub(super) const LINUX_DRM_FOURCC_EXT: usize = 0x3271;
pub(super) const DMA_BUF_PLANE0_FD_EXT: usize = 0x3272;
pub(super) const DMA_BUF_PLANE0_OFFSET_EXT: usize = 0x3273;
pub(super) const DMA_BUF_PLANE0_PITCH_EXT: usize = 0x3274;
pub(super) const DMA_BUF_PLANE0_MODIFIER_LO_EXT: usize = 0x3443;
pub(super) const DMA_BUF_PLANE0_MODIFIER_HI_EXT: usize = 0x3444;
pub(super) const DEVICE_EXT: egl::Int = 0x322C;
pub(super) const DRM_RENDER_NODE_FILE_EXT: egl::Int = 0x3377;

/// The libgbm calls used, loaded at runtime so a missing libgbm means shm, not a failed start.
pub(super) struct Gbm {
    pub(super) create_device: unsafe extern "C" fn(i32) -> *mut c_void,
    pub(super) device_destroy: unsafe extern "C" fn(*mut c_void),
    pub(super) bo_create_with_modifiers2: unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u64, u32, u32) -> *mut c_void,
    pub(super) bo_get_plane_count: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) bo_get_fd: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) bo_get_stride: unsafe extern "C" fn(*mut c_void) -> u32,
    pub(super) bo_get_offset: unsafe extern "C" fn(*mut c_void, i32) -> u32,
    pub(super) bo_destroy: unsafe extern "C" fn(*mut c_void),
}

/// What dma-buf capture needs: gbm on our EGL display's render node, and the import entry point.
/// EGL_MESA_image_dma_buf_export can't be used to allocate: radeonsi exports GL textures with
/// DRM_FORMAT_MOD_INVALID (measured), so the modifier couldn't be chosen.
pub(super) struct Dmabuf {
    pub(super) gbm: Gbm,
    pub(super) dev: *mut c_void,
    /// The render node (kept open for the gbm device) and its dev_t.
    pub(super) _node: File,
    pub(super) rdev: u64,
    pub(super) image_target_texture: unsafe extern "C" fn(u32, *const c_void),
}

/// A dma-buf imported as a GL texture, with a framebuffer on it. Invariant: freed only by
/// `Gl::free_layer`/`free_capture` with the context current; a plain drop leaks the GL objects.
/// (No asserting Drop: buffers still in the pool at exit drop with the process.)
pub(super) struct Layer {
    pub(super) image: egl::Image,
    pub(super) tex: glow::Texture,
    pub(super) fbo: glow::Framebuffer,
}

/// The GL side of one dma-buf capture buffer: the dma-buf sway captures into (layer 0) and
/// half- and quarter-size dma-bufs `Gl::shrink` halves through; `to` is the thumbnail size.
pub struct CaptureBuf {
    pub(super) fd: OwnedFd,
    pub(super) stride: u32,
    pub(super) offset: u32,
    pub(super) layers: [Layer; 3],
    pub(super) size: (u32, u32),
    pub(super) to: (u32, u32),
}

impl Dmabuf {
    pub(super) fn new(egl: &egl::DynamicInstance<egl::EGL1_5>, display: egl::Display, exts: &str, gl: &glow::Context) -> Result<Self, String> {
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
pub(super) fn same_gpu(a: u64, b: u64) -> bool {
    let dev = |d: u64| std::fs::canonicalize(format!("/sys/dev/char/{}:{}/device", libc::major(d), libc::minor(d))).ok();
    a == b || dev(a).is_some_and(|p| Some(p) == dev(b))
}

/// `struct dma_buf_export_sync_file` from linux/dma-buf.h.
#[repr(C)]
pub(super) struct ExportSyncFile {
    pub(super) flags: u32,
    pub(super) fd: i32,
}
/// linux/dma-buf.h: `_IOWR(DMA_BUF_BASE ('b'), 2, struct dma_buf_export_sync_file)`.
pub(super) const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: u64 = 0xC000_0000 | (size_of::<ExportSyncFile>() as u64) << 16 | (b'b' as u64) << 8 | 2;
/// linux/dma-buf.h: `DMA_BUF_SYNC_READ`, the fences a reader waits for (the writes).
pub(super) const DMA_BUF_SYNC_READ: u32 = 1;

/// Waits up to 100 ms for the writes pending on the dma-buf `buf` (its implicit fence).
pub(super) fn wait_fence(buf: BorrowedFd) -> Result<(), String> {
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
