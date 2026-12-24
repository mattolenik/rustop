//! woodhouse's capture buffers; the dma-buf support itself is `rustop_common::layer::dmabuf`.

use egui_glow::glow;
use khronos_egl as egl;
pub(super) use rustop_common::layer::dmabuf::*;
use std::os::fd::OwnedFd;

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
