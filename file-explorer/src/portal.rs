//! The portals this program alone uses. Each call blocks, those with a dialog until the person has answered it: on a
//! thread of its own.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rustop_common::portal::{NAME, PATH, request, session};
use zbus::blocking::Connection;
use zbus::export::serde::Serialize;
use zbus::zvariant::{DynamicType, Fd, OwnedObjectPath, Value};

/// The name of its `.desktop` file, by which the portal knows a program.
const ID: &str = "me.olenik.file-explorer";

/// The one connection for all of these, since a program is registered by its connection, and before anything is asked on it.
fn bus() -> Result<Connection, String> {
    static BUS: Mutex<Option<Connection>> = Mutex::new(None);
    let mut kept = BUS.lock().unwrap_or_else(PoisonError::into_inner);
    connected(&mut kept, session)
}

/// The connection kept, or a new one if there is none or the bus has closed it.
fn connected(kept: &mut Option<Connection>, connect: impl FnOnce() -> Result<Connection, String>) -> Result<Connection, String> {
    if let Some(bus) = kept.as_ref().filter(|bus| !bus.is_closed()) {
        return Ok(bus.clone());
    }
    let bus = connect()?;
    // shortcut: a portal that is restarted no longer knows the program; register again when its name changes owner if that matters.
    register_on(&bus);
    Ok(kept.insert(bus).clone())
}

/// Tells the portal which program this is, once the program starts: on a thread, since it waits for the bus. (What asks
/// a portal later does it first on a connection that is new.)
pub fn register() {
    let _ = bus();
}

fn register_on(bus: &Connection) {
    // Refused without the .desktop file installed, and unknown to older portals: they work without it.
    let _ = bus.call_method(Some(NAME), PATH, Some("org.freedesktop.host.portal.Registry"), "Register", &(ID, HashMap::<&str, Value>::new()));
}

/// Asks with which application to open it, and has it opened. False if that was cancelled.
pub fn open_with_chooser(path: &Path) -> Result<bool, String> {
    open_on(&bus()?, path)
}

fn open_on(bus: &Connection, path: &Path) -> Result<bool, String> {
    let fd = named(path)?;
    ask(bus, "OpenURI", "OpenFile", |token| ("", Fd::from(fd), options(token, "ask", true.into())))
}

/// A new e-mail with these files attached, in the person's mail program.
pub fn email(paths: &[PathBuf]) -> Result<(), String> {
    email_on(&bus()?, paths)
}

fn email_on(bus: &Connection, paths: &[PathBuf]) -> Result<(), String> {
    let fds = paths.iter().map(|path| named(path).map(Fd::from)).collect::<Result<Vec<_>, _>>()?;
    ask(bus, "Email", "ComposeEmail", |token| ("", options(token, "attachment_fds", fds.into()))).map(drop)
}

/// The print dialog for a PDF.
pub fn print(path: &Path) -> Result<(), String> {
    print_on(&bus()?, path)
}

fn print_on(bus: &Connection, path: &Path) -> Result<(), String> {
    // It is read from this descriptor, unlike the others.
    let fd = OwnedFd::from(File::open(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    ask(bus, "Print", "Print", |token| ("", title, Fd::from(fd), HashMap::from([("handle_token", Value::from(token.to_owned()))]))).map(drop)
}

/// A descriptor that names the file and cannot read it. A link is followed: the portal refuses one of the link itself.
fn named(path: &Path) -> Result<OwnedFd, String> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(path);
    file.map(OwnedFd::from).map_err(|e| format!("{}: {e}", path.display()))
}

fn options<'a>(token: &str, name: &'a str, value: Value<'a>) -> HashMap<&'a str, Value<'a>> {
    HashMap::from([("handle_token", token.to_owned().into()), (name, value)])
}

/// False if the person cancelled it.
fn ask<B: Serialize + DynamicType>(bus: &Connection, portal: &str, method: &str, body: impl FnOnce(&str) -> B) -> Result<bool, String> {
    match request(bus, &format!("org.freedesktop.portal.{portal}"), method, body, None)?.0 {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err("The desktop could not do that".into()),
    }
}

/// Sleep and logout are held off as long as this lives.
pub struct Inhibited {
    bus: Connection,
    request: OwnedObjectPath,
}

/// Holds off sleep and logout, for a reason the person may be shown. None if the desktop cannot.
pub fn inhibit(reason: &str) -> Option<Inhibited> {
    inhibit_on(&bus().ok()?, reason)
}

fn inhibit_on(bus: &Connection, reason: &str) -> Option<Inhibited> {
    const LOGOUT: u32 = 1;
    const SUSPEND: u32 = 4;
    // Not through `request`: no answer follows, the request itself is what holds.
    let body = ("", SUSPEND | LOGOUT, HashMap::from([("reason", Value::from(reason))]));
    let answer = bus.call_method(Some(NAME), PATH, Some("org.freedesktop.portal.Inhibit"), "Inhibit", &body).ok()?;
    Some(Inhibited { bus: bus.clone(), request: answer.body().deserialize().ok()? })
}

impl Drop for Inhibited {
    fn drop(&mut self) {
        // Without waiting for an answer: it may be the window's thread that drops it.
        let close = zbus::Message::method_call(&self.request, "Close")
            .and_then(|m| m.destination(NAME))
            .and_then(|m| m.interface("org.freedesktop.portal.Request"))
            .and_then(|m| m.with_flags(zbus::message::Flags::NoReplyExpected))
            .and_then(|m| m.build(&()));
        let _ = close.and_then(|close| self.bus.send(&close));
    }
}

/// Shows a notification, in place of an earlier one with this id.
pub fn notify(id: &str, title: &str, body: &str) {
    if let Ok(bus) = bus() {
        notify_on(&bus, id, title, body);
    }
}

fn notify_on(bus: &Connection, id: &str, title: &str, body: &str) {
    // Without a portal for it there is nobody to tell.
    let notification = HashMap::from([("title", Value::from(title)), ("body", Value::from(body))]);
    let _ = bus.call_method(Some(NAME), PATH, Some("org.freedesktop.portal.Notification"), "AddNotification", &(id, notification));
}

/// Whether the end of a job is worth a notification: it was slow, and the person is looking elsewhere.
pub fn worth_notifying(took: Duration, focused: bool) -> bool {
    took > Duration::from_secs(10) && !focused
}

/// The Documents portal, which hands files to sandboxed programs.
const DOCUMENTS: &str = "org.freedesktop.portal.Documents";

fn transfer<B: Serialize + DynamicType>(bus: &Connection, method: &str, body: &B) -> Result<zbus::Message, String> {
    let path = "/org/freedesktop/portal/documents";
    bus.call_method(Some(DOCUMENTS), path, Some("org.freedesktop.portal.FileTransfer"), method, body).map_err(|e| e.to_string())
}

/// A key with which another program, sandboxed or not, can get these files once. It holds as long as this program runs.
pub fn transfer_key(paths: &[PathBuf]) -> Result<String, String> {
    // The portal ends a transfer when the connection it was begun on closes: so on the one that is kept.
    transfer_key_on(&bus()?, paths)
}

fn transfer_key_on(bus: &Connection, paths: &[PathBuf]) -> Result<String, String> {
    let begun = transfer(bus, "StartTransfer", &(HashMap::from([("writable", Value::from(false)), ("autostop", true.into())]),))?;
    let key: String = begun.body().deserialize().map_err(|e| e.to_string())?;
    // A bus takes few descriptors in one message, often 16.
    let added = paths.chunks(16).try_for_each(|paths| {
        let fds = paths.iter().map(|path| named(path).map(Fd::from)).collect::<Result<Vec<_>, _>>()?;
        transfer(bus, "AddFiles", &(&key, fds, HashMap::<&str, Value>::new())).map(drop)
    });
    if added.is_err() {
        let _ = transfer(bus, "StopTransfer", &(&key,));
    }
    added.map(|()| key)
}

/// The files another program's key is for.
pub fn transfer_files(key: &str) -> Result<Vec<PathBuf>, String> {
    transfer_files_on(&bus()?, key)
}

fn transfer_files_on(bus: &Connection, key: &str) -> Result<Vec<PathBuf>, String> {
    // GTK sends its key with the zero that ends it, which D-Bus does not allow in a text.
    let key = key.trim_end_matches(['\0', '\n', '\r']);
    let files = transfer(bus, "RetrieveFiles", &(key, HashMap::<&str, Value>::new()))?;
    let files: Vec<String> = files.body().deserialize().map_err(|e| e.to_string())?;
    Ok(files.into_iter().map(PathBuf::from).collect())
}

#[cfg(test)]
#[path = "../../rustop-common/tests/bus/mod.rs"]
pub mod bus;

#[cfg(test)]
mod tests {
    use super::bus::Bus;
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::sync::mpsc::{Receiver, channel};
    use zbus::blocking::MessageIterator;
    use zbus::zvariant::{ObjectPath, OwnedFd, OwnedValue, Structure};
    use zbus::{Message, message::Type};

    type Options = HashMap<String, OwnedValue>;

    /// Stands in for xdg-desktop-portal: answers every request with `code`, and gives the calls to the test.
    fn portal(bus: &Bus, code: u32) -> Receiver<Message> {
        let served = bus.connect();
        let messages = MessageIterator::from(&served);
        served.request_name(NAME).unwrap();
        let (seen, calls) = channel();
        std::thread::spawn(move || {
            for message in messages.flatten().filter(|m| m.message_type() == Type::MethodCall) {
                let header = message.header();
                if ["Register", "AddNotification", "Close"].contains(&header.member().unwrap().as_str()) {
                    served.reply(&header, &()).unwrap();
                } else {
                    let caller = header.sender().unwrap().trim_start_matches(':').replace('.', "_");
                    let body = message.body();
                    let body: Structure = body.deserialize().unwrap();
                    // The options are the last argument of each.
                    let Some(Value::Dict(options)) = body.fields().last() else { panic!("no options: {body:?}") };
                    // Not every request names itself.
                    let token = options.get::<_, String>(&"handle_token").unwrap().unwrap_or("unnamed".into());
                    let path = ObjectPath::try_from(format!("{PATH}/request/{caller}/{token}")).unwrap();
                    served.reply(&header, &path).unwrap();
                    let results: HashMap<&str, Value> = HashMap::new();
                    served.emit_signal(None::<&str>, &path, "org.freedesktop.portal.Request", "Response", &(code, results)).unwrap();
                }
                if seen.send(message.clone()).is_err() {
                    return;
                }
            }
        });
        calls
    }

    fn next(calls: &Receiver<Message>) -> Message {
        calls.recv_timeout(Duration::from_secs(5)).expect("a call")
    }

    /// The interface and the method of a call.
    fn method(call: &Message) -> String {
        format!("{}.{}", call.header().interface().unwrap(), call.header().member().unwrap())
    }

    /// A folder with `a.pdf`, `b` and a link to the first.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("file-explorer-portal-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.pdf"), "%PDF").unwrap();
        fs::write(dir.join("b"), "b").unwrap();
        std::os::unix::fs::symlink("a.pdf", dir.join("link")).unwrap();
        dir
    }

    /// The file a descriptor is of, by its number, and its flags.
    fn opened(fd: &impl AsRawFd) -> (u64, i32) {
        let number = fs::metadata(format!("/proc/self/fd/{}", fd.as_raw_fd())).unwrap().ino();
        // SAFETY: only asks for the flags of an open descriptor.
        (number, unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) })
    }

    fn number(path: &Path) -> u64 {
        fs::metadata(path).unwrap().ino()
    }

    #[test]
    fn open_with_chooser_sends_the_descriptor_and_ask() {
        let (bus, dir) = (Bus::new(), folder("open"));
        let calls = portal(&bus, 0);
        for name in ["a.pdf", "link"] {
            assert_eq!(open_on(&bus.connect(), &dir.join(name)), Ok(true));
            let call = next(&calls);
            assert_eq!(method(&call), "org.freedesktop.portal.OpenURI.OpenFile");
            let (window, fd, options): (String, OwnedFd, Options) = call.body().deserialize().unwrap();
            assert_eq!((window.as_str(), bool::try_from(&options["ask"])), ("", Ok(true)));
            let (file, flags) = opened(&fd);
            // The file a link leads to: the portal refuses a descriptor of the link itself.
            assert_eq!(file, number(&dir.join("a.pdf")));
            assert_eq!(flags & (libc::O_PATH | libc::O_NOFOLLOW), libc::O_PATH);
        }
        assert!(open_on(&bus.connect(), &dir.join("gone")).unwrap_err().contains("gone"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cancelled_chooser_is_not_an_error() {
        let (bus, dir) = (Bus::new(), folder("cancel"));
        let _calls = portal(&bus, 1);
        assert_eq!(open_on(&bus.connect(), &dir.join("b")), Ok(false));
        assert_eq!(email_on(&bus.connect(), &[dir.join("b")]), Ok(()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_answer_that_it_failed_is_an_error() {
        let (bus, dir) = (Bus::new(), folder("failed"));
        let _calls = portal(&bus, 2);
        assert!(open_on(&bus.connect(), &dir.join("b")).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_portal_is_an_error_text() {
        let (bus, dir) = (Bus::new(), folder("none"));
        let (bus, file) = (bus.connect(), dir.join("a.pdf"));
        // Refused, which is no trouble.
        register_on(&bus);
        for result in [open_on(&bus, &file).map(drop), email_on(&bus, std::slice::from_ref(&file)), print_on(&bus, &file)] {
            assert!(result.unwrap_err().contains(NAME));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_connection_that_closed_is_made_anew() {
        let (first, second) = (Bus::new(), Bus::new());
        let mut kept = None;
        let one = connected(&mut kept, || Ok(first.connect())).unwrap();
        let again = connected(&mut kept, || panic!("it is still open")).unwrap();
        assert_eq!(again.server_guid(), one.server_guid());
        drop(first);
        // Nobody asks anything on it: it notices by itself.
        let begun = std::time::Instant::now();
        while !one.is_closed() {
            assert!(begun.elapsed() < Duration::from_secs(5), "it never notices");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(connected(&mut kept, || Err("no bus".into())).is_err());
        let new = connected(&mut kept, || Ok(second.connect())).unwrap();
        assert!(!new.is_closed() && new.server_guid() != one.server_guid());
    }

    #[test]
    fn registers_as_the_program() {
        let bus = Bus::new();
        let calls = portal(&bus, 0);
        register_on(&bus.connect());
        let call = next(&calls);
        assert_eq!(method(&call), "org.freedesktop.host.portal.Registry.Register");
        let (id, _): (String, Options) = call.body().deserialize().unwrap();
        assert_eq!(id, "me.olenik.file-explorer");
    }

    #[test]
    fn a_connection_is_registered_first_and_once() {
        let (bus, dir) = (Bus::new(), folder("first"));
        let calls = portal(&bus, 0);
        // As `register` does when the program starts, and whatever asks a portal after it.
        let mut kept = None;
        let ours = connected(&mut kept, || Ok(bus.connect())).unwrap();
        let again = connected(&mut kept, || panic!("it is kept")).unwrap();
        assert_eq!(open_on(&again, &dir.join("b")), Ok(true));
        let seen = [next(&calls), next(&calls)].map(|call| (method(&call), call.header().sender().unwrap().to_string()));
        let name = ours.unique_name().unwrap().to_string();
        assert_eq!(seen, [("org.freedesktop.host.portal.Registry.Register".into(), name.clone()), ("org.freedesktop.portal.OpenURI.OpenFile".into(), name)]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn email_attaches() {
        let (bus, dir) = (Bus::new(), folder("email"));
        let calls = portal(&bus, 0);
        let files = [dir.join("a.pdf"), dir.join("b")];
        email_on(&bus.connect(), &files).unwrap();
        let call = next(&calls);
        assert_eq!(method(&call), "org.freedesktop.portal.Email.ComposeEmail");
        let body = call.body();
        let (_, options): (String, HashMap<String, Value>) = body.deserialize().unwrap();
        let Value::Array(fds) = &options["attachment_fds"] else { panic!("{options:?}") };
        let fds = fds.iter().map(|fd| if let Value::Fd(fd) = fd { opened(fd).0 } else { panic!("{fd:?}") });
        assert_eq!(fds.collect::<Vec<_>>(), files.map(|file| number(&file)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn print_sends_the_pdf() {
        let (bus, dir) = (Bus::new(), folder("print"));
        let calls = portal(&bus, 0);
        print_on(&bus.connect(), &dir.join("a.pdf")).unwrap();
        let call = next(&calls);
        assert_eq!(method(&call), "org.freedesktop.portal.Print.Print");
        let (_, title, fd, _): (String, String, OwnedFd, Options) = call.body().deserialize().unwrap();
        // It is read from the descriptor, so one that only names the file would not do.
        let mut text = String::new();
        fs::File::from(std::os::fd::OwnedFd::from(fd)).read_to_string(&mut text).unwrap();
        assert_eq!((title.as_str(), text.as_str()), ("a.pdf", "%PDF"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn inhibits_while_a_job_runs_and_releases() {
        let bus = Bus::new();
        let calls = portal(&bus, 0);
        let held = inhibit_on(&bus.connect(), "Copying files").unwrap();
        let call = next(&calls);
        assert_eq!(method(&call), "org.freedesktop.portal.Inhibit.Inhibit");
        let (window, flags, options): (String, u32, Options) = call.body().deserialize().unwrap();
        assert_eq!((window.as_str(), flags, <&str>::try_from(&options["reason"])), ("", 5, Ok("Copying files")));
        assert!(calls.recv_timeout(Duration::from_millis(100)).is_err());
        let request = held.request.clone();
        drop(held);
        let call = next(&calls);
        assert_eq!(method(&call), "org.freedesktop.portal.Request.Close");
        assert_eq!(call.header().path().unwrap().as_str(), request.as_str());
        // From the one who asked, or the portal refuses it.
        assert!(request.contains(&call.header().sender().unwrap().trim_start_matches(':').replace('.', "_")));
    }

    #[test]
    fn a_notification_has_its_id_title_and_body() {
        let bus = Bus::new();
        let calls = portal(&bus, 0);
        notify_on(&bus.connect(), "job-1", "Copied 230 items", "to Backup");
        let call = next(&calls);
        assert_eq!(method(&call), "org.freedesktop.portal.Notification.AddNotification");
        let (id, options): (String, Options) = call.body().deserialize().unwrap();
        assert_eq!((id.as_str(), <&str>::try_from(&options["title"]), <&str>::try_from(&options["body"])), ("job-1", Ok("Copied 230 items"), Ok("to Backup")));
    }

    #[test]
    fn notifies_only_when_unfocused_and_slow() {
        let (quick, slow) = (Duration::from_secs(10), Duration::from_millis(10_001));
        assert!(worth_notifying(slow, false));
        assert!(!worth_notifying(slow, true) && !worth_notifying(quick, false) && !worth_notifying(quick, true));
    }

    #[test]
    fn without_a_portal_nothing_is_held_and_nobody_told() {
        let bus = Bus::new();
        assert!(inhibit_on(&bus.connect(), "Copying files").is_none());
        notify_on(&bus.connect(), "job-1", "Copied", "");
    }

    /// Stands in for the Documents portal: the options and the numbers of the files of each transfer, by its key.
    #[derive(Default)]
    struct Documents(Vec<(Options, Vec<Vec<u64>>)>);

    #[zbus::interface(name = "org.freedesktop.portal.FileTransfer")]
    impl Documents {
        fn start_transfer(&mut self, options: Options) -> String {
            self.0.push((options, vec![]));
            (self.0.len() - 1).to_string()
        }

        fn add_files(&mut self, key: &str, fds: Vec<OwnedFd>, _options: Options) {
            assert!(fds.iter().all(|fd| opened(fd).1 & libc::O_PATH != 0));
            self.0[key.parse::<usize>().unwrap()].1.push(fds.iter().map(|fd| opened(fd).0).collect());
        }

        fn retrieve_files(&self, key: &str, _options: Options) -> zbus::fdo::Result<Vec<String>> {
            if key == "theirs" { Ok(vec!["/run/user/1000/doc/ab/a b".into(), "/ü".into()]) } else { Err(zbus::fdo::Error::AccessDenied("Invalid transfer".into())) }
        }

        fn stop_transfer(&mut self, key: &str) {
            self.0[key.parse::<usize>().unwrap()].1.clear();
        }
    }

    const FILES: &str = "/org/freedesktop/portal/documents";

    fn documents(bus: &Bus) -> Connection {
        let served = bus.connect();
        served.object_server().at(FILES, Documents::default()).unwrap();
        served.request_name(DOCUMENTS).unwrap();
        served
    }

    #[test]
    fn a_transfer_adds_sixteen_files_a_call() {
        let (bus, dir) = (Bus::new(), folder("transfer"));
        let served = documents(&bus);
        let files: Vec<_> = (0..33).map(|n| dir.join(format!("{n}"))).collect();
        files.iter().for_each(|file| fs::write(file, "").unwrap());
        let ours = bus.connect();
        assert_eq!(transfer_key_on(&ours, &files), Ok("0".into()));
        // One that is gone: said, and the transfer is ended.
        assert!(transfer_key_on(&ours, &[files.clone(), vec![dir.join("gone")]].concat()).unwrap_err().contains("gone"));
        let seen = served.object_server().interface::<_, Documents>(FILES).unwrap();
        let seen = seen.get();
        let (options, added) = &seen.0[0];
        assert_eq!((bool::try_from(&options["writable"]), bool::try_from(&options["autostop"])), (Ok(false), Ok(true)));
        assert_eq!(added.iter().map(Vec::len).collect::<Vec<_>>(), [16, 16, 1]);
        assert_eq!(added.concat(), files.iter().map(|file| number(file)).collect::<Vec<_>>());
        assert!(seen.0[1].1.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_gives_its_files() {
        let bus = Bus::new();
        let served = documents(&bus);
        let ours = bus.connect();
        let files = Ok(vec![PathBuf::from("/run/user/1000/doc/ab/a b"), "/ü".into()]);
        assert_eq!(transfer_files_on(&ours, "theirs"), files);
        // As GTK sends it.
        assert_eq!(transfer_files_on(&ours, "theirs\0"), files);
        assert!(transfer_files_on(&ours, "other").unwrap_err().contains("Invalid transfer"));
        drop(served);
        assert!(transfer_files_on(&bus.connect(), "theirs").is_err());
    }
}
