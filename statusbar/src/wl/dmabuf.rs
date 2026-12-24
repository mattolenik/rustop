//! The bar's capture buffer; the dma-buf support itself is `rustop_common::layer::dmabuf`.

use egui_glow::glow;
use khronos_egl as egl;
pub(super) use rustop_common::layer::dmabuf::*;
use std::os::fd::OwnedFd;

/// One capture buffer: the dma-buf, its EGL image and texture, and the half-size mipmapped copy
/// egui samples (registered as `id`).
pub(super) struct Thumb {
    pub(super) fd: OwnedFd,
    pub(super) image: egl::Image,
    pub(super) src: glow::Texture,
    pub(super) mip: glow::Texture,
    pub(super) read: glow::Framebuffer,
    pub(super) write: glow::Framebuffer,
    pub(super) id: egui::TextureId,
    pub(super) size: (u32, u32),
}
