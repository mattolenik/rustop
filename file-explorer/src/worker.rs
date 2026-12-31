//! The one thread that reads the disk for the window, so that the UI never waits.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::mem::discriminant;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use rustop_common::dialog::files::{Model, Roots, Sidebar, bookmark, edit_bookmarks, find, places, sidebar};

use crate::entry::{self, Entry, Kind};
use crate::order::{self, Sort, SortKey};
use crate::place::{Place, nearest_existing};

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    /// For a pane, by `Pane::id`: of its listings only the last asked for counts.
    List(u64, Place),
    /// How many entries each of these folders has, which came into a pane's view since its last `List`.
    Count(u64, Vec<PathBuf>),
    /// Complete a typed path.
    Complete(String),
    /// Where a typed path leads from `from`.
    Find { text: String, from: PathBuf },
    /// What a path given at launch is, whatever bytes it has.
    Locate(PathBuf),
    /// The folders in a folder.
    Folders(PathBuf),
    Sidebar,
    Bookmarks(Edit),
}

/// A change of GTK's bookmarks, which the picker shares.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Add(PathBuf),
    Remove(PathBuf),
    /// Empty: the folder's own name again.
    Rename(PathBuf, String),
    /// To this place among them.
    Move(PathBuf, usize),
}

/// A folder, and the name of the file in it if the path was one's.
pub type Found = Result<(PathBuf, Option<OsString>), String>;

pub enum Reply {
    Listed(Place, Result<Vec<Entry>, String>),
    /// In place of a listing: the folder is not there. What the system says, and the nearest folder above it that is.
    Gone(Place, String, PathBuf),
    /// One for each folder that could be counted.
    Counted(PathBuf, u64),
    /// For the text that was asked about: what it completed to, and the candidates.
    Completed(String, String, Vec<String>),
    /// For the text that was asked about.
    Found(String, Found),
    Located(PathBuf, Found),
    /// The folders in this one, by name.
    Folders(PathBuf, Result<Vec<Entry>, String>),
    Sidebar(Sidebar),
    /// The bookmarks could not be changed.
    Failed(String),
}

pub fn spawn(ctx: egui::Context, roots: Roots) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = channel::<Req>();
    let (reply_tx, reply_rx) = channel();
    std::thread::spawn(move || {
        let mut queue = Queue::default();
        loop {
            // One at a time, so that what is asked meanwhile can come first, or in its place.
            req_rx.try_iter().for_each(|req| queue.add(req));
            let Some(req) = queue.next() else {
                let Ok(req) = req_rx.recv() else { return };
                queue.add(req);
                continue;
            };
            for reply in answer(req, &roots) {
                // Nobody takes it once the window is gone.
                if reply_tx.send(reply).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        }
    });
    (req_tx, reply_rx)
}

fn answer(req: Req, roots: &Roots) -> Vec<Reply> {
    let located = |text: &str, from: &Path| find(text, from, &roots.home, false).map(|found| (found.folder, found.name));
    match req {
        Req::List(_, place) => vec![match &place {
            Place::Folder(dir) => match entry::list(dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let nearest = nearest_existing(dir);
                    Reply::Gone(place, e.to_string(), nearest)
                }
                result => Reply::Listed(place, result.map_err(|e| e.to_string())),
            },
            _ => Reply::Listed(place, Err("not built yet".into())),
        }],
        Req::Count(_, dirs) => dirs.into_iter().filter_map(|dir| entry::count(&dir).map(|items| Reply::Counted(dir, items))).collect(),
        Req::Complete(text) => {
            let (full, candidates) = Model::complete(&text, &roots.home);
            vec![Reply::Completed(text, full, candidates)]
        }
        Req::Find { text, from } => {
            let found = located(&text, &from);
            vec![Reply::Found(text, found)]
        }
        Req::Locate(path) => {
            let found = located("", &path);
            vec![Reply::Located(path, found)]
        }
        Req::Folders(dir) => {
            let folders = entry::list(&dir).map_err(|e| e.to_string()).map(|mut entries| {
                entries.retain(|e| e.kind == Kind::Folder);
                let by_name = Sort { key: SortKey::Name, descending: false, folders_first: true };
                order::sort(&mut entries, by_name, order::by_extension);
                entries
            });
            vec![Reply::Folders(dir, folders)]
        }
        Req::Sidebar => vec![Reply::Sidebar(sidebar(roots))],
        Req::Bookmarks(edit) => {
            let file = roots.bookmarks();
            let done = match &edit {
                Edit::Add(folder) => bookmark(&file, folder, true),
                Edit::Remove(folder) => bookmark(&file, folder, false),
                Edit::Rename(folder, name) => edit_bookmarks(&file, |text| places::rename_bookmark(text, folder, name)),
                // By its path: another program may have changed the file since it was drawn.
                Edit::Move(folder, to) => edit_bookmarks(&file, |text| match places::bookmarks(text).iter().position(|p| p.path == *folder) {
                    Some(from) => places::move_bookmark(text, from, *to),
                    None => text.into(),
                }),
            };
            done.err().map(Reply::Failed).into_iter().chain([Reply::Sidebar(sidebar(roots))]).collect()
        }
    }
}

/// What is still to do.
#[derive(Default)]
struct Queue {
    /// Before the listings: these are quick.
    first: VecDeque<Req>,
    /// One a pane.
    lists: VecDeque<(u64, Place)>,
    counts: VecDeque<(u64, PathBuf)>,
}

impl Queue {
    fn add(&mut self, req: Req) {
        match req {
            Req::List(pane, place) => {
                self.lists.retain(|(p, _)| *p != pane);
                self.counts.retain(|(p, _)| *p != pane); // they were another listing's
                self.lists.push_back((pane, place));
            }
            Req::Count(pane, dirs) => self.counts.extend(dirs.into_iter().map(|dir| (pane, dir))),
            req => {
                // Of these the last asked for counts; the others are each done.
                if !matches!(req, Req::Locate(_) | Req::Bookmarks(_)) {
                    self.first.retain(|other| discriminant(other) != discriminant(&req));
                }
                self.first.push_back(req);
            }
        }
    }

    fn next(&mut self) -> Option<Req> {
        if let Some(req) = self.first.pop_front() {
            return Some(req);
        }
        if let Some((pane, place)) = self.lists.pop_front() {
            self.lists.retain(|(_, other)| *other != place); // one listing is for all that show it
            return Some(Req::List(pane, place));
        }
        self.counts.pop_front().map(|(pane, dir)| Req::Count(pane, vec![dir]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_burst_is_done_in_order_and_only_what_is_still_wanted() {
        let list = |pane, path: &str| Req::List(pane, Place::Folder(path.into()));
        let count = |pane, path: &str| Req::Count(pane, vec![path.into()]);
        let complete = |text: &str| Req::Complete(text.into());
        let find = |text: &str| Req::Find { text: text.into(), from: "/".into() };
        let add = |path: &str| Req::Bookmarks(Edit::Add(path.into()));
        let done = |reqs: Vec<Req>| {
            let mut queue = Queue::default();
            reqs.into_iter().for_each(|req| queue.add(req));
            std::iter::from_fn(|| queue.next()).collect::<Vec<_>>()
        };
        // The last listing of a pane counts, and the counts asked for after it.
        let burst = vec![list(1, "/a"), count(1, "/a/x"), complete("/a"), find("a"), list(1, "/b"), find("b"), complete("/b"), count(1, "/b/x"), count(1, "/b/y")];
        assert_eq!(done(burst), [find("b"), complete("/b"), list(1, "/b"), count(1, "/b/x"), count(1, "/b/y")]);
        // Another pane's are its own, but two that show one folder need it listed once.
        let burst = vec![list(1, "/a"), list(2, "/b"), count(2, "/b/x"), list(1, "/c"), list(3, "/b")];
        assert_eq!(done(burst), [list(2, "/b"), list(1, "/c"), count(2, "/b/x")]);
        // Every change is made, and every path given at launch looked at.
        let burst = vec![add("/a"), Req::Sidebar, Req::Locate("/p".into()), add("/b"), Req::Locate("/q".into()), Req::Sidebar];
        assert_eq!(done(burst), [add("/a"), Req::Locate("/p".into()), add("/b"), Req::Locate("/q".into()), Req::Sidebar]);
    }

    #[test]
    fn the_thread_answers() {
        let dir = std::env::temp_dir().join(format!("file-explorer-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub/deep")).unwrap();
        std::fs::write(dir.join("sub/f"), "").unwrap();
        std::fs::write(dir.join("a"), "").unwrap();
        let (requests, replies) = spawn(egui::Context::default(), Roots { home: dir.clone(), config: dir.join("config"), state: dir.join("state") });
        let ask = |req| {
            requests.send(req).unwrap();
            replies.recv_timeout(Duration::from_secs(10)).unwrap()
        };

        let Reply::Listed(place, Ok(mut entries)) = ask(Req::List(1, Place::Folder(dir.clone()))) else { panic!("no listing") };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!((place, entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>()), (Place::Folder(dir.clone()), vec![OsString::from("a"), "sub".into()]));
        let Reply::Gone(place, _, nearest) = ask(Req::List(1, Place::Folder(dir.join("missing/deeper")))) else { panic!("a listing of nothing") };
        assert_eq!((place, nearest), (Place::Folder(dir.join("missing/deeper")), dir.clone()));
        // A file is no folder, but it is there.
        let Reply::Listed(Place::Folder(_), Err(_)) = ask(Req::List(1, Place::Folder(dir.join("a")))) else { panic!("a file was listed") };
        let Reply::Listed(Place::Trash, Err(e)) = ask(Req::List(1, Place::Trash)) else { panic!("the Trash is listed") };
        assert_eq!(e, "not built yet");

        // What cannot be counted is left out.
        let Reply::Counted(counted, items) = ask(Req::Count(1, vec![dir.join("a"), dir.join("sub")])) else { panic!("no count") };
        assert_eq!((counted, items), (dir.join("sub"), 2));

        let text = format!("{}/s", dir.display());
        let Reply::Completed(asked, full, candidates) = ask(Req::Complete(text.clone())) else { panic!("no completion") };
        assert_eq!((asked, full, candidates), (text, format!("{}/sub/", dir.display()), vec!["sub/".to_string()]));

        let Reply::Found(_, found) = ask(Req::Find { text: "sub/f".into(), from: dir.clone() }) else { panic!("nothing found") };
        assert_eq!(found, Ok((dir.join("sub"), Some("f".into()))));
        let located = |path: PathBuf| match ask(Req::Locate(path.clone())) {
            Reply::Located(asked, found) if asked == path => found.ok(),
            _ => panic!("nothing located"),
        };
        assert_eq!(located(dir.join("sub")), Some((dir.join("sub"), None)));
        assert_eq!(located(dir.join("a")), Some((dir.clone(), Some("a".into()))));
        assert_eq!(located(dir.join("missing")), None);

        std::fs::create_dir(dir.join("Other")).unwrap();
        std::fs::create_dir(dir.join(".hidden")).unwrap();
        let Reply::Folders(of, Ok(folders)) = ask(Req::Folders(dir.clone())) else { panic!("no folders") };
        assert_eq!((of, folders.iter().map(|e| (e.name.to_str().unwrap(), e.hidden)).collect::<Vec<_>>()), (dir.clone(), vec![(".hidden", true), ("Other", false), ("sub", false)]));

        // Bookmarks: every edit answers with the sidebar as it is then.
        let edit = |edit| match ask(Req::Bookmarks(edit)) {
            Reply::Sidebar(bar) => bar.bookmarks.into_iter().map(|p| p.name).collect::<Vec<_>>().join(" "),
            _ => panic!("no sidebar"),
        };
        edit(Edit::Add("/x".into()));
        edit(Edit::Add("/y".into()));
        assert_eq!(edit(Edit::Add("/z".into())), "x y z");
        assert_eq!(edit(Edit::Rename("/y".into(), "Why".into())), "x Why z");
        assert_eq!(edit(Edit::Move("/z".into(), 0)), "z x Why");
        assert_eq!(edit(Edit::Move("/gone".into(), 0)), "z x Why");
        assert_eq!(edit(Edit::Remove("/x".into())), "z Why");
        assert_eq!(std::fs::read_to_string(dir.join("config/gtk-3.0/bookmarks")).unwrap(), "file:///z\nfile:///y Why\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
