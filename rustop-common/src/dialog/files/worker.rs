//! The one thread that reads and writes files for the picker, so that the UI never waits.

use super::places::{self, Place};
use super::{Entry, Model, absolute, list};
use crate::dialog::picture;
use std::ffi::OsString;
use std::io;
use std::mem::discriminant;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

/// The most pixels a side a preview is loaded with: its pane at two pixels a point.
const PIXELS: u32 = 400;

/// The folders everything is found in.
#[derive(Clone)]
pub struct Roots {
    pub home: PathBuf,
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Roots {
    /// The folder shown when a dialog was last accepted: its path, byte for byte.
    pub fn last_folder(&self) -> PathBuf {
        self.state.join("rustop-dialog/last-folder")
    }

    /// GTK's.
    pub fn bookmarks(&self) -> PathBuf {
        self.config.join("gtk-3.0/bookmarks")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    List(PathBuf),
    Preview(PathBuf),
    Complete(String),
    /// Where a typed path leads from `folder`; with `new`, it may name a file that is not there yet.
    Find { text: String, folder: PathBuf, new: bool },
    /// What is at a path that would be saved to.
    Check(PathBuf),
    Sidebar,
    Bookmark { folder: PathBuf, add: bool },
    NewFolder(PathBuf),
}

pub enum Reply {
    Listed(PathBuf, io::Result<Vec<Entry>>),
    Preview(PathBuf, Result<Picture, String>),
    /// For the text that was asked about: it completed, and the candidates.
    Completed(String, String, Vec<String>),
    Found(String, Result<Found, String>),
    Checked(PathBuf, io::Result<There>),
    Sidebar(Sidebar),
    /// The bookmarks could not be changed.
    Failed(String),
    Made(PathBuf, io::Result<()>),
}

pub struct Picture {
    pub image: egui::ColorImage,
    /// The width and height of the file's own.
    pub size: [f32; 2],
}

#[derive(Debug, PartialEq)]
pub enum There {
    Nothing,
    File,
    Folder,
}

#[derive(Debug, PartialEq)]
pub struct Found {
    pub folder: PathBuf,
    /// Of the file in it, if the path was one's.
    pub name: Option<OsString>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sidebar {
    pub places: Vec<Place>,
    pub bookmarks: Vec<Place>,
    pub devices: Vec<Place>,
}

pub fn spawn(ctx: egui::Context, roots: Roots) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = channel::<Req>();
    let (reply_tx, reply_rx) = channel();
    std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            let reqs = std::iter::once(first).chain(req_rx.try_iter()).collect();
            for req in coalesce(reqs) {
                for reply in answer(req, &roots) {
                    if reply_tx.send(reply).is_err() {
                        return;
                    }
                }
                ctx.request_repaint();
            }
        }
    });
    (req_tx, reply_rx)
}

/// Of a burst, the last request of each kind, and everything that changes a file.
fn coalesce(reqs: Vec<Req>) -> Vec<Req> {
    let wanted = |(i, req): (usize, &Req)| {
        let writes = matches!(req, Req::Bookmark { .. } | Req::NewFolder(_));
        writes || !reqs[i + 1..].iter().any(|later| discriminant(later) == discriminant(req))
    };
    reqs.iter().enumerate().filter(|&(i, req)| wanted((i, req))).map(|(_, req)| req.clone()).collect()
}

fn answer(req: Req, roots: &Roots) -> Vec<Reply> {
    match req {
        Req::List(folder) => {
            let result = list(&folder);
            vec![Reply::Listed(folder, result)]
        }
        Req::Preview(path) => {
            // A decoder that panics on a broken file must not end the thread.
            let result = std::panic::catch_unwind(|| {
                let size = picture::size(&path, u32::MAX)?;
                Ok(Picture { image: picture::load(&path, PIXELS)?, size })
            });
            vec![Reply::Preview(path, result.unwrap_or_else(|_| Err("not a picture that can be read".into())))]
        }
        Req::Complete(text) => {
            let (full, candidates) = Model::complete(&text, &roots.home);
            vec![Reply::Completed(text, full, candidates)]
        }
        Req::Find { text, folder, new } => {
            let found = find_as(&text, &folder, &roots.home, new, false);
            vec![Reply::Found(text, found)]
        }
        Req::Check(path) => {
            let there = check(&path);
            vec![Reply::Checked(path, there)]
        }
        Req::Sidebar => vec![Reply::Sidebar(sidebar(roots))],
        Req::Bookmark { folder, add } => {
            let failed = bookmark(&roots.bookmarks(), &folder, add).err().map(Reply::Failed);
            failed.into_iter().chain([Reply::Sidebar(sidebar(roots))]).collect()
        }
        Req::NewFolder(path) => {
            let result = std::fs::create_dir(&path);
            vec![Reply::Made(path, result)]
        }
    }
}

fn check(path: &Path) -> io::Result<There> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(There::Nothing),
        Err(e) => Err(e),
        Ok(_) if path.is_dir() => Ok(There::Folder),
        // A link that leads nowhere too: it would be replaced.
        Ok(_) => Ok(There::File),
    }
}

/// Where a typed path leads from `folder`: a folder, or a file in one; with `new`, the file need
/// not be there yet. A link that leads nowhere is a file too, an item of its folder like any other. Blocks.
pub fn find(text: &str, folder: &Path, home: &Path, new: bool) -> Result<Found, String> {
    find_as(text, folder, home, new, true)
}

/// `broken`: whether a link that leads nowhere is something. For a picker that is to open what is chosen it is not.
fn find_as(text: &str, folder: &Path, home: &Path, new: bool, broken: bool) -> Result<Found, String> {
    let path = match text.strip_prefix('~') {
        Some("") => home.into(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => folder.join(text),
    };
    let path = absolute(&path);
    let there = std::fs::metadata(&path).or_else(|e| std::fs::symlink_metadata(&path).ok().filter(|_| broken).ok_or(e));
    if there.as_ref().is_ok_and(|m| m.is_dir()) {
        return Ok(Found { folder: path, name: None });
    }
    let file = path.parent().zip(path.file_name()).filter(|(parent, _)| !text.ends_with('/') && parent.is_dir());
    match (there, file) {
        (Err(e), _) if !new || e.kind() != io::ErrorKind::NotFound => Err(format!("{text}: {e}")),
        (_, Some((parent, name))) => Ok(Found { folder: parent.into(), name: Some(name.into()) }),
        _ => Err(format!("{text}: no such folder")),
    }
}

/// None if there is one that is not text: then it must stay as it is.
fn read_bookmarks(file: &Path) -> Option<String> {
    match std::fs::read(file) {
        Ok(bytes) => String::from_utf8(bytes).ok(),
        Err(e) => (e.kind() == io::ErrorKind::NotFound).then(String::new),
    }
}

/// Adds a folder to GTK's bookmarks file, or takes it out. Blocks, as `edit_bookmarks`.
pub fn bookmark(file: &Path, folder: &Path, add: bool) -> Result<(), String> {
    edit_bookmarks(file, |text| if add { places::add_bookmark(text, folder) } else { places::remove_bookmark(text, folder) })
}

/// Changes GTK's bookmarks file as `edit` says; one that can't be read stays as it is. Blocks.
pub fn edit_bookmarks(file: &Path, edit: impl FnOnce(&str) -> String) -> Result<(), String> {
    let shown = file.display();
    let text = read_bookmarks(file).ok_or_else(|| format!("{shown} can't be read, so it was not changed"))?;
    let new = edit(&text);
    if new == text {
        return Ok(());
    }
    // A link to it stays a link: one that leads nowhere is no place to write to.
    let target = match file.canonicalize() {
        Ok(target) => target,
        Err(_) if file.is_symlink() => return Err(format!("{shown} is a link that leads nowhere, so it was not changed")),
        Err(_) => file.into(),
    };
    crate::write_atomic(&target, new).map_err(|e| format!("{shown}: {e}"))
}

/// The places, bookmarks and mounted devices there are now. Blocks.
pub fn sidebar(roots: &Roots) -> Sidebar {
    // A mount point can hold any bytes, and the text is only looked at.
    let read = |path: &Path| std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    Sidebar {
        places: places::places(&roots.home, &read(&roots.config.join("user-dirs.dirs"))),
        bookmarks: places::bookmarks(&read_bookmarks(&roots.bookmarks()).unwrap_or_default()),
        devices: places::devices(&read("/proc/self/mountinfo".as_ref())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_request_of_a_kind_counts_and_every_change() {
        let list = |s: &str| Req::List(s.into());
        let add = |s: &str| Req::Bookmark { folder: s.into(), add: true };
        let burst = vec![list("/a"), add("/a"), Req::Sidebar, list("/b"), add("/b"), Req::Preview("/p".into())];
        assert_eq!(coalesce(burst), [add("/a"), Req::Sidebar, list("/b"), add("/b"), Req::Preview("/p".into())]);
    }

    #[test]
    fn typed_paths_and_bookmarks() {
        let root = std::env::temp_dir().join(format!("rustop-common-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub/deep")).unwrap();
        std::fs::write(root.join("sub/f.txt"), "").unwrap();
        let found = |text: &str, new| find(text, &root.join("sub"), &root, new);
        let is = |folder: &str, name: Option<&str>| Ok(Found { folder: absolute(&root.join(folder)), name: name.map(OsString::from) });
        assert_eq!(found("~", false), is("", None));
        assert_eq!(found("~/sub/", false), is("sub", None));
        assert_eq!(found("deep", false), is("sub/deep", None));
        assert_eq!(found("..", false).unwrap().folder, absolute(&root));
        assert_eq!(found("~/sub/f.txt", false), is("sub", Some("f.txt")));
        assert_eq!(found("~/sub/new.txt", true), is("sub", Some("new.txt")));
        for (text, new) in [("~/sub/new.txt", false), ("~/nope/new.txt", true), ("~/new/", true), ("~nobody", false)] {
            assert!(found(text, new).is_err(), "{text}");
        }
        // A link is an item of its folder wherever it leads: nowhere, or to a folder, which is gone into.
        std::os::unix::fs::symlink("nowhere", root.join("sub/broken")).unwrap();
        std::os::unix::fs::symlink("deep", root.join("sub/to-deep")).unwrap();
        assert_eq!(found("broken", false), is("sub", Some("broken")));
        assert_eq!(found("to-deep", false), is("sub/to-deep", None));
        assert!(found("broken/x", false).is_err());
        // The picker, asked for a file to open, takes a link that leads nowhere for no file: there is nothing to open.
        // (To be saved over it is something, as it always was.)
        let roots = Roots { home: root.clone(), config: root.join("config"), state: root.join("state") };
        let picked = |text: &str, new| match answer(Req::Find { text: text.into(), folder: root.join("sub"), new }, &roots).pop() {
            Some(Reply::Found(_, found)) => found,
            _ => panic!("no answer"),
        };
        assert_eq!(picked("broken", false), Err("broken: No such file or directory (os error 2)".into()));
        assert_eq!((picked("broken", true), picked("to-deep", false), picked("f.txt", false)), (is("sub", Some("broken")), is("sub/to-deep", None), is("sub", Some("f.txt"))));

        let file = root.join("config/gtk-3.0/bookmarks");
        bookmark(&file, "/a b".as_ref(), true).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"file:///a%20b\n");
        // A link to it, as a dotfiles folder has it, stays one.
        let link = root.join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        bookmark(&link, "/c".as_ref(), true).unwrap();
        bookmark(&link, "/a b".as_ref(), false).unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read(&file).unwrap(), b"file:///c\n");
        let gone = root.join("gone");
        let dangling = root.join("dangling");
        std::os::unix::fs::symlink(&gone, &dangling).unwrap();
        assert!(bookmark(&dangling, "/c".as_ref(), true).is_err());
        assert!(dangling.is_symlink() && !gone.exists());
        // One that is not text is neither shown nor written.
        std::fs::write(&file, b"file:///\xff\n").unwrap();
        assert!(bookmark(&file, "/d".as_ref(), true).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"file:///\xff\n");
        let roots = Roots { home: root.clone(), config: root.join("config"), state: root.join("state") };
        assert!(sidebar(&roots).bookmarks.is_empty());

        let there = |name: &str| check(&root.join(name)).unwrap();
        assert_eq!([there("sub/f.txt"), there("dangling"), there("sub"), there("nope")], [There::File, There::File, There::Folder, There::Nothing]);
        assert!(check(&root.join("sub/f.txt/x")).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
