//! The desktop's folder chooser, asked of the XDG portal over D-Bus. It blocks for as long as
//! the dialog is open, so it is called on a thread of its own. No egui here.

use rustop_common::dialog::files::places::from_uri;
use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

const PORTAL: &str = "org.freedesktop.portal.Desktop";

/// The folder picked in the portal's chooser, opened at `start`; None if it was cancelled.
pub fn folder(start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let bus = Connection::session().map_err(|e| format!("no session bus: {e}"))?;
    folder_on(&bus, start).map_err(|e| e.to_string())
}

fn folder_on(bus: &Connection, start: Option<&Path>) -> zbus::Result<Option<PathBuf>> {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let token = format!("file_preview_{}_{}", std::process::id(), ASKED.fetch_add(1, Ordering::Relaxed));
    // The portal names the request after the caller and its token, so its answer is listened
    // for before the call is made and cannot be missed.
    let caller = bus.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let request = Proxy::new(bus, PORTAL, format!("/org/freedesktop/portal/desktop/request/{caller}/{token}"), "org.freedesktop.portal.Request")?;
    let mut answers = request.receive_signal("Response")?;

    let mut options: HashMap<&str, Value> = HashMap::from([("handle_token", token.as_str().into()), ("directory", true.into())]);
    if let Some(start) = start {
        let mut bytes = start.as_os_str().as_bytes().to_vec();
        bytes.push(0); // the portal wants the path as bytes with a zero at the end
        options.insert("current_folder", bytes.into());
    }
    // No parent window is named: rustop's dialogs are centred on the screen anyway.
    bus.call_method(Some(PORTAL), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.FileChooser"), "OpenFile", &("", "Open a folder", options))?;

    // shortcut: waits without a limit, so a portal that dies with its dialog open leaves the
    // viewer unable to ask again until it is restarted; watch the portal's name if that happens.
    let Some(answer) = answers.next() else { return Ok(None) };
    let (code, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize()?;
    // 0 is a choice; 1 is Cancel and 2 a dialog that ended some other way.
    if code != 0 {
        return Ok(None);
    }
    let uris = results.get("uris").and_then(|v| <Vec<String>>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
    Ok(uris.first().and_then(|uri| from_uri(uri)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use zbus::blocking::connection::Builder;
    use zbus::zvariant::ObjectPath;

    /// A private bus with no service files, so nothing installed can be started on it.
    struct Bus(Child, String);

    impl Bus {
        fn new() -> Bus {
            let config = concat!(env!("CARGO_MANIFEST_DIR"), "/../blueferry-panel/scripts/test-bus.conf");
            let mut child = Command::new("dbus-daemon")
                .arg(format!("--config-file={config}"))
                .args(["--nofork", "--print-address"])
                .env_clear()
                .stdout(Stdio::piped())
                .spawn()
                .expect("this test needs `dbus-daemon` on PATH");
            let mut address = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
            Bus(child, address.trim().to_owned())
        }

        fn connect(&self) -> Connection {
            Builder::address(self.1.as_str()).unwrap().build().unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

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
            bus.emit_signal(None::<&str>, &path, "org.freedesktop.portal.Request", "Response", &(self.code, results)).await?;
            Ok(path.into())
        }
    }

    fn portal(bus: &Bus, code: u32, uris: &[&str]) -> (Connection, Seen) {
        let seen = Seen::default();
        let portal = Portal { code, uris: uris.iter().map(|u| u.to_string()).collect(), seen: seen.clone() };
        let served = Builder::address(bus.1.as_str()).unwrap().name(PORTAL).unwrap().serve_at("/org/freedesktop/portal/desktop", portal).unwrap().build().unwrap();
        (served, seen)
    }

    #[test]
    fn the_folder_picked_comes_back_as_a_path() {
        let bus = Bus::new();
        let (_portal, seen) = portal(&bus, 0, &["file:///pics/a%20b"]);
        assert_eq!(folder_on(&bus.connect(), Some(Path::new("/start here"))).unwrap(), Some("/pics/a b".into()));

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
        assert_eq!(folder_on(&bus.connect(), None).unwrap(), None);
        assert!(!seen.lock().unwrap()[0].1.contains_key("current_folder"));
        drop(_portal);
        let (_portal, _) = portal(&bus, 0, &[]);
        assert_eq!(folder_on(&bus.connect(), None).unwrap(), None);
    }

    #[test]
    fn without_a_portal_it_is_an_error_not_a_wait() {
        let bus = Bus::new();
        assert!(folder_on(&bus.connect(), None).is_err());
    }
}
