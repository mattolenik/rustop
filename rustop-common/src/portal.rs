//! Requests to the desktop's portal over D-Bus, and its folder chooser. They block, the chooser for
//! as long as its dialog is open: call them on a thread of their own. No egui here.

use crate::dialog::files::places::from_uri;
use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;
use zbus::blocking::{Connection, MessageIterator, connection::Builder};
use zbus::export::serde::Serialize;
use zbus::zvariant::{DynamicType, OwnedValue, Value};
use zbus::{MatchRule, message::Type};

pub const NAME: &str = "org.freedesktop.portal.Desktop";
pub const PATH: &str = "/org/freedesktop/portal/desktop";
/// The bus itself, which says whose a name is.
const BUS: &str = "org.freedesktop.DBus";

/// How long a call may take to return, the portal's own start included. A dialog's answer comes later, as a signal.
const CALL: Duration = Duration::from_secs(25);

/// A connection to the session bus on which no call waits forever.
pub fn session() -> Result<Connection, String> {
    let bus = Builder::session().and_then(|bus| bus.method_timeout(CALL).build());
    bus.map_err(|e| format!("no session bus: {e}"))
}

/// Calls a portal's method and waits for the answer to that request: 0 is done, 1 cancelled, 2 ended some other
/// way; and the results. `body` makes the arguments, whose options must have the `handle_token` it is given.
/// `limit` is for the answer: None where a person gives it.
pub fn request<B: Serialize + DynamicType>(bus: &Connection, interface: &str, method: &str, body: impl FnOnce(&str) -> B, limit: Option<Duration>) -> Result<(u32, HashMap<String, OwnedValue>), String> {
    let ask = || -> zbus::Result<_> {
        static ASKED: AtomicU32 = AtomicU32::new(0);
        let token = format!("rustop_{}_{}", std::process::id(), ASKED.fetch_add(1, Ordering::Relaxed));
        // The portal names the request after the caller and its token, so its answer is listened
        // for before the call is made and cannot be missed.
        let caller = bus.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
        let request = format!("{PATH}/request/{caller}/{token}");
        // And that the portal's name is no longer its own: one that ends with its dialog open never answers.
        let signal = || MatchRule::builder().msg_type(Type::Signal);
        let answered = signal().interface("org.freedesktop.portal.Request")?.member("Response")?.path(request.as_str())?.build();
        let owned = signal().sender(BUS)?.interface(BUS)?.member("NameOwnerChanged")?.arg(0, NAME)?.build();
        // The bus sends both for as long as these two live; they are read from all that comes, in the order it comes.
        let asked = (MessageIterator::for_match_rule(answered, bus, None)?, MessageIterator::for_match_rule(owned, bus, None)?);
        let all = MessageIterator::from(bus);
        let taken = bus.call_method(Some(NAME), PATH, Some(interface), method, &body(&token))?;
        // Which program took the request: only its answer counts (anybody can send a signal at this path), and it is
        // gone when the name is no longer that program's, whether nobody's or another's.
        let portal = taken.header().sender().map(|sender| sender.to_string()).unwrap_or_default();

        let wait = move || {
            let _asked = asked;
            for message in all {
                let message = message?;
                let header = message.header();
                let is = |from: &str, member: &str| header.message_type() == Type::Signal && header.interface().is_some_and(|i| i.as_str() == from) && header.member().is_some_and(|m| m.as_str() == member);
                let from_it = header.sender().is_some_and(|sender| sender.as_str() == portal);
                if is("org.freedesktop.portal.Request", "Response") && from_it && header.path().is_some_and(|path| path.as_str() == request) {
                    return Ok(message);
                }
                let gone = |(name, was, _): (String, String, String)| name == NAME && was == portal;
                if is(BUS, "NameOwnerChanged") && message.body().deserialize().is_ok_and(gone) {
                    return Err(zbus::Error::Failure("the portal went away".into()));
                }
            }
            Err(zbus::Error::Failure("the session bus went away".into()))
        };
        let answer = match limit {
            None => wait(),
            Some(limit) => {
                let (tx, rx) = channel();
                // shortcut: unanswered, this thread stays as long as the portal and the connection; read with a deadline if they add up.
                std::thread::spawn(move || tx.send(wait()));
                rx.recv_timeout(limit).map_err(|_| zbus::Error::Failure("the portal did not answer".into()))?
            }
        };
        answer?.body().deserialize()
    };
    ask().map_err(|e| e.to_string())
}

/// The folder picked in the portal's chooser, opened at `start`; None if it was cancelled.
pub fn choose_folder(title: &str, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    folder_on(&session()?, title, start)
}

fn folder_on(bus: &Connection, title: &str, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let body = |token: &str| {
        let mut options: HashMap<&str, Value> = HashMap::from([("handle_token", token.to_owned().into()), ("directory", true.into())]);
        if let Some(start) = start {
            let mut bytes = start.as_os_str().as_bytes().to_vec();
            bytes.push(0); // the portal wants the path as bytes with a zero at the end
            options.insert("current_folder", bytes.into());
        }
        // No parent window is named: rustop's dialogs are centred on the screen anyway.
        ("", title, options)
    };
    let (code, results) = request(bus, "org.freedesktop.portal.FileChooser", "OpenFile", body, None)?;
    if code != 0 {
        return Ok(None);
    }
    let uris = results.get("uris").and_then(|v| <Vec<String>>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
    Ok(uris.first().and_then(|uri| from_uri(uri)))
}

#[cfg(test)]
#[path = "../tests/bus/mod.rs"]
mod bus;

#[cfg(test)]
mod tests {
    use super::bus::Bus;
    use super::*;
    use std::sync::{Arc, Mutex};
    use zbus::zvariant::ObjectPath;

    /// The title and the options of each call.
    type Seen = Arc<Mutex<Vec<(String, HashMap<String, OwnedValue>)>>>;

    /// Stands in for xdg-desktop-portal: answers every OpenFile with `code` and `uris`, and
    /// keeps the options it was given.
    struct Portal {
        code: u32,
        uris: Vec<String>,
        seen: Seen,
    }

    #[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
    impl Portal {
        async fn open_file(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] bus: &zbus::Connection,
            _parent: &str,
            title: &str,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<zbus::zvariant::OwnedObjectPath> {
            let caller = header.sender().unwrap().trim_start_matches(':').replace('.', "_");
            let token = String::try_from(options["handle_token"].try_clone().unwrap()).unwrap();
            let path = ObjectPath::try_from(format!("/org/freedesktop/portal/desktop/request/{caller}/{token}")).unwrap();
            self.seen.lock().unwrap().push((title.to_owned(), options));
            let results: HashMap<&str, Value> = HashMap::from([("uris", self.uris.clone().into())]);
            if self.code != NEVER {
                bus.emit_signal(None::<&str>, &path, "org.freedesktop.portal.Request", "Response", &(self.code, results)).await?;
            }
            Ok(path.into())
        }
    }

    /// The code of a portal that takes a request and never answers it: its dialog stays open.
    const NEVER: u32 = u32::MAX;

    fn portal(bus: &Bus, code: u32, uris: &[&str]) -> (Connection, Seen) {
        let seen = Seen::default();
        let portal = Portal { code, uris: uris.iter().map(|u| u.to_string()).collect(), seen: seen.clone() };
        let served = Builder::address(bus.1.as_str()).unwrap().name(NAME).unwrap().serve_at(PATH, portal).unwrap().build().unwrap();
        (served, seen)
    }

    #[test]
    fn the_folder_picked_comes_back_as_a_path() {
        let bus = Bus::new();
        let (_portal, seen) = portal(&bus, 0, &["file:///pics/a%20b"]);
        assert_eq!(folder_on(&bus.connect(), "Open a folder", Some(Path::new("/start here"))).unwrap(), Some("/pics/a b".into()));

        let seen = seen.lock().unwrap();
        let (title, options) = &seen[0];
        assert_eq!(title, "Open a folder");
        assert_eq!(bool::try_from(&options["directory"]), Ok(true));
        assert_eq!(<Vec<u8>>::try_from(options["current_folder"].try_clone().unwrap()).unwrap(), b"/start here\0");
    }

    #[test]
    fn cancel_and_an_answer_without_a_folder_are_nothing() {
        let bus = Bus::new();
        let (_portal, seen) = portal(&bus, 1, &["file:///pics"]);
        assert_eq!(folder_on(&bus.connect(), "Open a folder", None).unwrap(), None);
        assert!(!seen.lock().unwrap()[0].1.contains_key("current_folder"));
        drop(_portal);
        let (_portal, _) = portal(&bus, 0, &[]);
        assert_eq!(folder_on(&bus.connect(), "Open a folder", None).unwrap(), None);
    }

    #[test]
    fn without_a_portal_it_is_an_error_not_a_wait() {
        let bus = Bus::new();
        assert!(folder_on(&bus.connect(), "Open a folder", None).is_err());
    }

    #[test]
    fn a_portal_that_goes_away_with_its_dialog_open_ends_the_wait() {
        let bus = Bus::new();
        let (portal, seen) = portal(&bus, NEVER, &[]);
        let (ours, (done, answered)) = (bus.connect(), channel());
        std::thread::spawn(move || done.send(folder_on(&ours, "Open a folder", None)));
        // It has the request, and its dialog is open: nobody limits how long a person takes.
        let begun = std::time::Instant::now();
        while seen.lock().unwrap().is_empty() {
            assert!(begun.elapsed() < Duration::from_secs(5), "it was never asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(answered.recv_timeout(Duration::from_millis(200)).is_err());
        drop(portal);
        let answer = answered.recv_timeout(Duration::from_secs(5)).expect("it waits for a portal that is gone");
        assert!(answer.unwrap_err().contains("went away"));
    }

    /// A portal that may be replaced and never answers, a caller that waits for its folder, and the request's path.
    fn waiting(bus: &Bus) -> (Connection, std::sync::mpsc::Receiver<Result<Option<PathBuf>, String>>, String) {
        let seen = Seen::default();
        let portal = Builder::address(bus.1.as_str()).unwrap().serve_at(PATH, Portal { code: NEVER, uris: vec![], seen: seen.clone() }).unwrap().build().unwrap();
        portal.request_name_with_flags(NAME, zbus::fdo::RequestNameFlags::AllowReplacement.into()).unwrap();
        let (ours, (done, answered)) = (bus.connect(), channel());
        let caller = ours.unique_name().unwrap().trim_start_matches(':').replace('.', "_");
        std::thread::spawn(move || done.send(folder_on(&ours, "Open a folder", None)));
        let begun = std::time::Instant::now();
        while seen.lock().unwrap().is_empty() {
            assert!(begun.elapsed() < Duration::from_secs(5), "it was never asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        let token = String::try_from(seen.lock().unwrap()[0].1["handle_token"].try_clone().unwrap()).unwrap();
        (portal, answered, format!("{PATH}/request/{caller}/{token}"))
    }

    #[test]
    fn a_portal_that_another_takes_the_place_of_ends_the_wait() {
        let bus = Bus::new();
        let (_portal, answered, _) = waiting(&bus);
        // The name goes from the one straight to the other: it is never nobody's.
        let other = bus.connect();
        other.request_name_with_flags(NAME, zbus::fdo::RequestNameFlags::ReplaceExisting.into()).unwrap();
        let answer = answered.recv_timeout(Duration::from_secs(5)).expect("it waits for a portal that is no longer the portal");
        assert!(answer.unwrap_err().contains("went away"));
    }

    #[test]
    fn only_the_portal_answers_a_request() {
        let bus = Bus::new();
        let (portal, answered, request) = waiting(&bus);
        // Anybody on the bus can send a signal at the request's path.
        let (other, picked) = (bus.connect(), HashMap::from([("uris", Value::from(vec!["file:///theirs"]))]));
        other.emit_signal(None::<&str>, request.as_str(), "org.freedesktop.portal.Request", "Response", &(0u32, &picked)).unwrap();
        assert!(answered.recv_timeout(Duration::from_millis(300)).is_err(), "somebody else's answer was taken");
        portal.emit_signal(None::<&str>, request.as_str(), "org.freedesktop.portal.Request", "Response", &(0u32, HashMap::from([("uris", Value::from(vec!["file:///its%20own"]))]))).unwrap();
        assert_eq!(answered.recv_timeout(Duration::from_secs(5)).unwrap(), Ok(Some("/its own".into())));
    }

    /// Asks the stand-in, which always answers, with this token instead of the one given.
    fn ask(bus: &Connection, token: Option<&str>, limit: Duration) -> Result<(u32, HashMap<String, OwnedValue>), String> {
        let body = |given: &str| ("", "", HashMap::from([("handle_token", Value::from(token.unwrap_or(given).to_owned()))]));
        request(bus, "org.freedesktop.portal.FileChooser", "OpenFile", body, Some(limit))
    }

    #[test]
    fn a_limit_ends_the_wait_for_an_answer() {
        let bus = Bus::new();
        let (_portal, _) = portal(&bus, 2, &[]);
        let bus = bus.connect();
        assert_eq!(ask(&bus, None, Duration::from_secs(10)).unwrap().0, 2);
        // The answer goes to another request.
        assert!(ask(&bus, Some("other"), Duration::from_millis(100)).unwrap_err().contains("did not answer"));
    }
}
