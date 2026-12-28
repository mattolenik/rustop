//! The file picker: the state of what it shows and answers ([`Model`]), and its view ([`Picker`]).

mod model;
pub mod places;
mod view;
mod worker;

pub use model::{Entry, Filter, Mode, Model, SortKey, list, matches, size_text};
pub use view::{Picked, Picker};

use std::path::{Component, Path, PathBuf};

/// The path from `/` on, without `.`, `..` or a slash at the end.
pub fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    // Only the disk knows where `..` leads after a link.
    if path.components().any(|c| c == Component::ParentDir)
        && let Ok(real) = path.canonicalize()
    {
        return real;
    }
    path.components().collect()
}
