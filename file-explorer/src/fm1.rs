//! `org.freedesktop.FileManager1`, by which other programs show a file in its folder.

use std::path::PathBuf;

use rustop_common::dialog::files::places::from_uri;
use rustop_common::portal::session;
use zbus::blocking::Connection;
use zbus::fdo::{self, RequestNameFlags};

use crate::ipc::Request;

const PATH: &str = "/org/freedesktop/FileManager1";
const NAMES: [&str; 2] = ["org.freedesktop.FileManager1", "me.olenik.FileExplorer"];

struct FileManager<T, W> {
    take: T,
    wake: W,
}

impl<T: Fn(Request) -> bool, W: Fn()> FileManager<T, W> {
    /// What is not a local file is left out, and nothing is asked for if nothing remains.
    fn ask(&self, request: fn(Vec<PathBuf>) -> Request, uris: &[String]) -> fdo::Result<()> {
        let paths: Vec<_> = uris.iter().filter_map(|uri| from_uri(uri)).collect();
        if paths.is_empty() {
            return Ok(());
        }
        if !(self.take)(request(paths)) {
            return Err(fdo::Error::Failed("The window is closing".into()));
        }
        (self.wake)();
        Ok(())
    }
}

// The second argument of each is a startup id, which nothing here uses.
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl<T: Fn(Request) -> bool + Send + Sync + 'static, W: Fn() + Send + Sync + 'static> FileManager<T, W> {
    fn show_folders(&self, uris: Vec<String>, _startup_id: String) -> fdo::Result<()> {
        self.ask(Request::Open, &uris)
    }

    fn show_items(&self, uris: Vec<String>, _startup_id: String) -> fdo::Result<()> {
        self.ask(Request::Select, &uris)
    }

    fn show_item_properties(&self, uris: Vec<String>, _startup_id: String) -> fdo::Result<()> {
        self.ask(Request::Properties, &uris)
    }
}

/// Answers on the session bus as long as the program runs; without a bus, nothing. Returns at once. `take` says
/// whether a request will be shown; the caller is told if not.
pub fn serve(take: impl Fn(Request) -> bool + Send + Sync + 'static, wake: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        if let Ok(bus) = session()
            && serve_on(&bus, take, wake).is_ok()
        {
            // Dropped, it would close.
            std::mem::forget(bus);
        }
    });
}

fn serve_on(bus: &Connection, take: impl Fn(Request) -> bool + Send + Sync + 'static, wake: impl Fn() + Send + Sync + 'static) -> zbus::Result<()> {
    // Before the names: a call comes as soon as they are there.
    bus.object_server().at(PATH, FileManager { take, wake })?;
    for name in NAMES {
        // Another file manager that has it keeps it, and this one does not wait for it either.
        let _ = bus.request_name_with_flags(name, RequestNameFlags::DoNotQueue.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::bus::Bus;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
    use zbus::blocking::fdo::DBusProxy;

    /// It serves on a bus of its own; the requests it was sent, and a word for each time it woke the window.
    fn served(bus: &Bus) -> (Connection, Receiver<Request>, Receiver<()>) {
        let ((to, requests), (woken, wakes)) = (channel(), channel());
        let served = bus.connect();
        serve_on(&served, move |request| to.send(request).is_ok(), move || woken.send(()).unwrap()).unwrap();
        (served, requests, wakes)
    }

    fn call(bus: &Bus, name: &str, method: &str, uris: &[&str]) {
        bus.connect().call_method(Some(name), PATH, Some(NAMES[0]), method, &(uris, "")).unwrap();
    }

    /// The one request a call leads to.
    fn asked(method: &str, uris: &[&str]) -> Request {
        let bus = Bus::new();
        let (_served, requests, wakes) = served(&bus);
        call(&bus, NAMES[0], method, uris);
        wakes.recv_timeout(Duration::from_secs(5)).expect("the window is woken");
        let request = requests.try_recv().unwrap();
        assert!(requests.try_recv().is_err());
        request
    }

    #[test]
    fn show_items_arrives_as_a_select_request() {
        assert_eq!(asked("ShowItems", &["file:///a%20b/c", "file:///d"]), Request::Select(vec!["/a b/c".into(), "/d".into()]));
    }

    #[test]
    fn show_folders_as_open() {
        assert_eq!(asked("ShowFolders", &["file:///a"]), Request::Open(vec!["/a".into()]));
    }

    #[test]
    fn properties() {
        assert_eq!(asked("ShowItemProperties", &["file:///a"]), Request::Properties(vec!["/a".into()]));
    }

    #[test]
    fn uris_that_are_not_local_files_are_dropped() {
        assert_eq!(asked("ShowItems", &["sftp://host/a", "file:///b", "/c", "file://host/d", ""]), Request::Select(vec!["/b".into()]));
        let bus = Bus::new();
        let (_served, requests, wakes) = served(&bus);
        call(&bus, NAMES[0], "ShowFolders", &["trash:///"]);
        call(&bus, NAMES[0], "ShowFolders", &[]);
        // The calls have been answered, so what they asked for would be here.
        assert!(requests.try_recv().is_err() && wakes.try_recv().is_err());
    }

    #[test]
    fn a_call_that_will_not_be_shown_is_an_error() {
        let bus = Bus::new();
        let (_served, requests, wakes) = served(&bus);
        drop(requests); // the window is gone
        let refused = bus.connect().call_method(Some(NAMES[0]), PATH, Some(NAMES[0]), "ShowItems", &(vec!["file:///a"], ""));
        let refused = refused.unwrap_err();
        assert!(refused.to_string().contains("closing"), "{refused:?}");
        assert!(wakes.try_recv().is_err());
    }

    #[test]
    fn a_taken_name_is_not_fought_for() {
        let bus = Bus::new();
        let other = bus.connect();
        other.request_name_with_flags(NAMES[0], RequestNameFlags::AllowReplacement.into()).unwrap();
        let (served, requests, _wakes) = served(&bus);
        let owner = |name: &str| DBusProxy::new(&other).unwrap().get_name_owner(name.try_into().unwrap()).ok();
        assert_eq!(owner(NAMES[0]).as_ref(), other.unique_name());
        // Its own name works all the same.
        assert_eq!(owner(NAMES[1]).as_ref(), served.unique_name());
        call(&bus, NAMES[1], "ShowFolders", &["file:///a"]);
        assert_eq!(requests.try_recv(), Ok(Request::Open(vec!["/a".into()])));
        other.release_name(NAMES[0]).unwrap();
        assert_eq!(owner(NAMES[0]), None);
    }
}
