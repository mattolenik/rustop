//! The file picker: the state of what it shows and answers ([`Model`]), and its view ([`Picker`]).

mod model;
pub mod places;
mod view;
mod worker;

pub use model::{Entry, Filter, Mode, Model, SortKey, bytes_text, items_text, list, matches, size_text};
pub use view::{PathField, PathKey, Picked, Picker, arrow, crumbs, date_text, icon, icon_in, nearest, place_row, section_title, select_text, local_time, part, parts, unix_seconds};
pub use worker::{Found, Roots, Sidebar, bookmark, edit_bookmarks, find, sidebar};

use std::path::{Component, Path, PathBuf};

/// The path from `/` on, without `.`, `..` or a slash at the end. Only the text counts, as for
/// `cd ..` in a shell: asking the disk could wait for ever on a mount that hangs.
pub fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(out.pop()),
            part => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_paths() {
        let is = |path: &str, want: &str| assert_eq!(absolute(path.as_ref()).as_os_str(), want, "{path}");
        is("/a/./b/", "/a/b");
        is("/nonexistent/x/../../a", "/a");
        is("/../..", "/");
        let here = std::env::current_dir().unwrap();
        assert_eq!((absolute("x/..".as_ref()), absolute("./".as_ref())), (here.clone(), here));
    }
}
