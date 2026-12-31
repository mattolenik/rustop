//! What a pane shows.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Folder(PathBuf),
    Trash,
    Recent,
    Search { root: PathBuf, text: String, contents: bool },
}

impl Place {
    pub fn title(&self) -> String {
        let name = |path: &Path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        match self {
            Place::Folder(path) => name(path),
            Place::Trash => "Trash".into(),
            Place::Recent => "Recent".into(),
            Place::Search { root, text, .. } => format!("\"{text}\" in {}", name(root)),
        }
    }

    /// The folder whose entries are shown; a search has none, since its results are from many.
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Place::Folder(path) => Some(path),
            _ => None,
        }
    }

    /// Where Up leads: from a search, to the folder searched.
    pub fn parent(&self) -> Option<Place> {
        match self {
            Place::Folder(path) => path.parent().map(|p| Place::Folder(p.into())),
            Place::Search { root, .. } => Some(Place::Folder(root.clone())),
            Place::Trash | Place::Recent => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_and_parent() {
        let folder = |p: &str| Place::Folder(p.into());
        let search = Place::Search { root: "/a/b".into(), text: "x".into(), contents: false };
        for (place, title, parent) in [
            (folder("/"), "/", None),
            (folder("/a"), "a", Some(folder("/"))),
            (folder("/a/b"), "b", Some(folder("/a"))),
            (Place::Trash, "Trash", None),
            (Place::Recent, "Recent", None),
            (search, "\"x\" in b", Some(folder("/a/b"))),
        ] {
            assert_eq!((place.title().as_str(), place.parent()), (title, parent));
        }
    }
}
