//! The portals this program alone uses. Each call blocks until the person has answered the dialog it opens: on a
//! thread of its own.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rustop_common::portal::{NAME, PATH, request, session};
use zbus::blocking::Connection;
use zbus::export::serde::Serialize;
use zbus::zvariant::{DynamicType, Fd, Value};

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

/// Tells the portal which program this is. What asks a portal here does it first anyway.
pub fn register() {
    let _ = bus();
}

fn register_on(bus: &Connection) {
    // Refused without the .desktop file installed, and unknown to older portals: they work without it.
    let _ = bus.call_method(Some(NAME), PATH, Some("org.freedesktop.host.portal.Registry"), "Register", &(ID, HashMap::<&str, Value>::new()));
}

/// Asks with which application to open it, and has it opened. Cancelling is no error.
pub fn open_with_chooser(path: &Path) -> Result<(), String> {
    open_on(&bus()?, path)
}

fn open_on(bus: &Connection, path: &Path) -> Result<(), String> {
    let fd = named(path)?;
    ask(bus, "OpenURI", "OpenFile", |token| ("", Fd::from(fd), options(token, "ask", true.into())))
}

/// A new e-mail with these files attached, in the person's mail program.
pub fn email(paths: &[PathBuf]) -> Result<(), String> {
    email_on(&bus()?, paths)
}

fn email_on(bus: &Connection, paths: &[PathBuf]) -> Result<(), String> {
    let fds = paths.iter().map(|path| named(path).map(Fd::from)).collect::<Result<Vec<_>, _>>()?;
    ask(bus, "Email", "ComposeEmail", |token| ("", options(token, "attachment_fds", fds.into())))
}

/// The print dialog for a PDF.
pub fn print(path: &Path) -> Result<(), String> {
    print_on(&bus()?, path)
}

fn print_on(bus: &Connection, path: &Path) -> Result<(), String> {
    // It is read from this descriptor, unlike the others.
    let fd = OwnedFd::from(File::open(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    ask(bus, "Print", "Print", |token| ("", title, Fd::from(fd), HashMap::from([("handle_token", Value::from(token.to_owned()))])))
}

/// A descriptor that names the file and cannot read it. A link is followed: the portal refuses one of the link itself.
fn named(path: &Path) -> Result<OwnedFd, String> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(path);
    file.map(OwnedFd::from).map_err(|e| format!("{}: {e}", path.display()))
}

fn options<'a>(token: &str, name: &'a str, value: Value<'a>) -> HashMap<&'a str, Value<'a>> {
    HashMap::from([("handle_token", token.to_owned().into()), (name, value)])
}

fn ask<B: Serialize + DynamicType>(bus: &Connection, portal: &str, method: &str, body: impl FnOnce(&str) -> B) -> Result<(), String> {
    match request(bus, &format!("org.freedesktop.portal.{portal}"), method, body, None)?.0 {
        0 | 1 => Ok(()),
        _ => Err("The desktop could not do that".into()),
    }
}

#[cfg(test)]
#[path = "../../rustop-common/tests/bus/mod.rs"]
mod bus;

#[cfg(test)]
mod tests {
    use super::bus::Bus;
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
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
                if header.member().unwrap() == "Register" {
                    served.reply(&header, &()).unwrap();
                } else {
                    let caller = header.sender().unwrap().trim_start_matches(':').replace('.', "_");
                    let body = message.body();
                    let body: Structure = body.deserialize().unwrap();
                    // The options are the last argument of each.
                    let Some(Value::Dict(options)) = body.fields().last() else { panic!("no options: {body:?}") };
                    let token: String = options.get(&"handle_token").unwrap().unwrap();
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
            open_on(&bus.connect(), &dir.join(name)).unwrap();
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
        assert_eq!(open_on(&bus.connect(), &dir.join("b")), Ok(()));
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
        for result in [open_on(&bus, &file), email_on(&bus, std::slice::from_ref(&file)), print_on(&bus, &file)] {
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
}
