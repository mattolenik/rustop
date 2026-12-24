//! What the layer-shell programs (the bar, notifications, woodhouse) share below their own
//! Wayland state: pointer input for egui, dma-buf capture support, and a test helper.

pub mod dmabuf;
pub mod input;
pub mod test_util;
