//! The one thread that reads the disk for the window, so that the UI never waits.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::mem::discriminant;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use rustop_common::dialog::files::{Model, find};

use crate::entry::{self, Entry};
use crate::place::{Place, nearest_existing};

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    List(Place),
    /// How many entries each of these folders has.
    Count(Vec<PathBuf>),
    /// Complete a typed path.
    Complete(String),
    /// Where a typed path leads from `from`. An empty text asks about `from` itself, whatever bytes it has.
    Find { text: String, from: PathBuf },
}

pub enum Reply {
    Listed(Place, Result<Vec<Entry>, String>),
    /// In place of a listing: the folder is not there. What the system says, and the nearest folder above it that is.
    Gone(Place, String, PathBuf),
    /// One for each folder that could be counted.
    Counted(PathBuf, u64),
    /// For the text that was asked about: what it completed to, and the candidates.
    Completed(String, String, Vec<String>),
    /// For the text that was asked about: the folder, and the name of the file in it if the path was one's.
    Found(String, Result<(PathBuf, Option<OsString>), String>),
}

pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = channel::<Req>();
    let (reply_tx, reply_rx) = channel();
    std::thread::spawn(move || {
        let home = rustop_common::home_dir();
        // False once the window is gone.
        let send = |reply| {
            let sent = reply_tx.send(reply).is_ok();
            ctx.request_repaint();
            sent
        };
        // The folders still to count. One is counted at a time, so that a listing asked for meanwhile comes first.
        let mut counting: VecDeque<PathBuf> = VecDeque::new();
        loop {
            let waited = if counting.is_empty() {
                let Ok(req) = req_rx.recv() else { return };
                Some(req)
            } else {
                None
            };
            for req in coalesce(waited.into_iter().chain(req_rx.try_iter()).collect()) {
                let reply = match req {
                    Req::List(place) => {
                        counting.clear(); // they were another listing's
                        match &place {
                            Place::Folder(dir) => match entry::list(dir) {
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                    let nearest = nearest_existing(dir);
                                    Reply::Gone(place, e.to_string(), nearest)
                                }
                                result => Reply::Listed(place, result.map_err(|e| e.to_string())),
                            },
                            _ => Reply::Listed(place, Err("not built yet".into())),
                        }
                    }
                    Req::Count(dirs) => {
                        counting.extend(dirs);
                        continue;
                    }
                    Req::Complete(text) => {
                        let (full, candidates) = Model::complete(&text, &home);
                        Reply::Completed(text, full, candidates)
                    }
                    Req::Find { text, from } => {
                        let found = find(&text, &from, &home, false).map(|found| (found.folder, found.name));
                        Reply::Found(text, found)
                    }
                };
                if !send(reply) {
                    return;
                }
            }
            if let Some(dir) = counting.pop_front()
                && let Some(items) = entry::count(&dir)
                && !send(Reply::Counted(dir, items))
            {
                return;
            }
        }
    });
    (req_tx, reply_rx)
}

/// Of a burst: the last listing, completion and typed path asked for, and the folders to count
/// that were asked for after that listing, as one request at the end.
fn coalesce(reqs: Vec<Req>) -> Vec<Req> {
    let listing = reqs.iter().rposition(|req| matches!(req, Req::List(_)));
    let (mut wanted, mut count) = (Vec::new(), Vec::new());
    for (i, req) in reqs.iter().enumerate() {
        match req {
            Req::Count(dirs) if listing.is_none_or(|at| i > at) => count.extend(dirs.iter().cloned()),
            Req::Count(_) => {}
            req if reqs[i + 1..].iter().any(|later| discriminant(later) == discriminant(req)) => {}
            req => wanted.push(req.clone()),
        }
    }
    if !count.is_empty() {
        wanted.push(Req::Count(count));
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_last_listing_of_a_burst_counts() {
        let list = |path: &str| Req::List(Place::Folder(path.into()));
        let count = |paths: &[&str]| Req::Count(paths.iter().map(PathBuf::from).collect());
        let complete = |text: &str| Req::Complete(text.into());
        let find = |text: &str| Req::Find { text: text.into(), from: "/".into() };
        let burst = vec![list("/a"), count(&["/a/x"]), complete("/a"), find("a"), list("/b"), find("b"), complete("/b"), count(&["/b/x"]), count(&["/b/y", "/b/z"])];
        assert_eq!(coalesce(burst), [list("/b"), find("b"), complete("/b"), count(&["/b/x", "/b/y", "/b/z"])]);
        assert_eq!(coalesce(vec![count(&["/a/x"]), count(&["/a/y"])]), [count(&["/a/x", "/a/y"])]);
        assert_eq!(coalesce(vec![count(&["/a/x"]), list("/a")]), [list("/a")]);
    }

    #[test]
    fn the_thread_answers() {
        let dir = std::env::temp_dir().join(format!("file-explorer-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub/deep")).unwrap();
        std::fs::write(dir.join("sub/f"), "").unwrap();
        std::fs::write(dir.join("a"), "").unwrap();
        let (requests, replies) = spawn(egui::Context::default());
        let ask = |req| {
            requests.send(req).unwrap();
            replies.recv_timeout(Duration::from_secs(10)).unwrap()
        };

        let Reply::Listed(place, Ok(mut entries)) = ask(Req::List(Place::Folder(dir.clone()))) else { panic!("no listing") };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!((place, entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>()), (Place::Folder(dir.clone()), vec![OsString::from("a"), "sub".into()]));
        let Reply::Gone(place, _, nearest) = ask(Req::List(Place::Folder(dir.join("missing/deeper")))) else { panic!("a listing of nothing") };
        assert_eq!((place, nearest), (Place::Folder(dir.join("missing/deeper")), dir.clone()));
        // A file is no folder, but it is there.
        let Reply::Listed(Place::Folder(_), Err(_)) = ask(Req::List(Place::Folder(dir.join("a")))) else { panic!("a file was listed") };
        let Reply::Listed(Place::Trash, Err(e)) = ask(Req::List(Place::Trash)) else { panic!("the Trash is listed") };
        assert_eq!(e, "not built yet");

        // What cannot be counted is left out.
        let Reply::Counted(counted, items) = ask(Req::Count(vec![dir.join("a"), dir.join("sub")])) else { panic!("no count") };
        assert_eq!((counted, items), (dir.join("sub"), 2));

        let text = format!("{}/s", dir.display());
        let Reply::Completed(asked, full, candidates) = ask(Req::Complete(text.clone())) else { panic!("no completion") };
        assert_eq!((asked, full, candidates), (text, format!("{}/sub/", dir.display()), vec!["sub/".to_string()]));

        let Reply::Found(_, found) = ask(Req::Find { text: "sub/f".into(), from: dir.clone() }) else { panic!("nothing found") };
        assert_eq!(found, Ok((dir.join("sub"), Some("f".into()))));
        let itself = |path: PathBuf| match ask(Req::Find { text: String::new(), from: path }) {
            Reply::Found(text, found) => (text, found.ok()),
            _ => panic!("nothing found"),
        };
        assert_eq!(itself(dir.join("sub")), (String::new(), Some((dir.join("sub"), None))));
        assert_eq!(itself(dir.join("a")), (String::new(), Some((dir.clone(), Some("a".into())))));
        assert_eq!(itself(dir.join("missing")), (String::new(), None));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
