//! The file picker: what it shows and answers, without the drawing.

mod model;
pub mod places;

pub use model::{Entry, Filter, Mode, Model, SortKey, list, matches, size_text};
