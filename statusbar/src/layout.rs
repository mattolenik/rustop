//! The bar's layout (kept in `rustop_common::bar`) and its edit state.

pub use rustop_common::bar::*;

/// The bar's layout and its edit state, owned by main.
#[derive(Debug, Default)]
pub struct Arrange { pub layout: Layout, pub on: bool, pub drag: Option<Drag> }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    pub item: Item,
    /// Pointer x minus the item's left edge at the press.
    pub grab: f32,
}
