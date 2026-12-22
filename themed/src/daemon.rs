//! The only writer of the saved choice, served over a Unix socket.

use crate::proto::{Info, Reply, Request};
use rustop_theme::{DEFAULT_ID, Scheme, read_id, schemes_in, write_id};
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const MAX_LINE: usize = 4096;

/// `write_id` names its temp file by pid, so concurrent writes in one process would collide.
static WRITING: Mutex<()> = Mutex::new(());

/// The saved id if it names a scheme in `all`, else the default.
fn in_force(state: &Path, all: &[Scheme]) -> String {
    read_id(state)
        .filter(|id| all.iter().any(|s| s.id == *id))
        .unwrap_or_else(|| DEFAULT_ID.into())
}

/// Writes the default over a missing, empty or unknown choice; returns the id in force.
pub fn ensure_valid(state: &Path, user: &Path) -> io::Result<String> {
    let id = in_force(state, &schemes_in(user));
    if read_id(state).as_ref() != Some(&id) {
        write_id(state, &id)?;
    }
    Ok(id)
}

pub fn serve(listener: UnixListener, state: PathBuf, user: PathBuf) {
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let (state, user) = (state.clone(), user.clone());
                std::thread::spawn(move || answer(stream, &state, &user));
            }
            Err(e) => {
                eprintln!("themed: accept: {e}");
                // Out of descriptors, `accept` fails at once until one is closed.
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn answer(stream: UnixStream, state: &Path, user: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    let read = BufReader::new(&stream)
        .take(MAX_LINE as u64 + 1)
        .read_line(&mut line);
    let reply = match read {
        Err(e) => Reply::Error(format!("bad request: {e}")),
        Ok(_) if line.trim_end_matches('\n').len() > MAX_LINE => {
            Reply::Error("request too long".into())
        }
        Ok(_) => match Request::parse(&line) {
            Ok(req) => handle(req, state, user),
            Err(e) => Reply::Error(format!("bad request: {e}")),
        },
    };
    let _ = (&stream).write_all(format!("{}\n", reply.to_value()).as_bytes());
}

fn info(s: &Scheme) -> Info {
    Info {
        id: s.id.clone(),
        name: s.name.clone(),
        dark: s.is_dark(),
    }
}

fn handle(req: Request, state: &Path, user: &Path) -> Reply {
    let all = schemes_in(user);
    let current = |id: &str| match all.iter().find(|s| s.id == id) {
        Some(s) => Reply::Current(info(s)),
        None => Reply::Error(format!("no scheme \"{id}\"")),
    };
    match req {
        Request::Get => current(&in_force(state, &all)),
        Request::List => Reply::Schemes(all.iter().map(info).collect()),
        Request::Set(id) => {
            let reply = current(&id);
            if matches!(reply, Reply::Current(_)) {
                let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
                if let Err(e) = write_id(state, &id) {
                    let error = format!("write {}: {e}", state.display());
                    eprintln!("themed: {error}");
                    return Reply::Error(error);
                }
            }
            reply
        }
    }
}

/// Tells systemd the service is up; does nothing outside a `Type=notify` unit.
pub fn notify_ready() {
    if let Some(path) = std::env::var_os("NOTIFY_SOCKET")
        && let Err(e) = notify_ready_to(&path)
    {
        eprintln!("themed: notify: {e}");
    }
}

/// A leading `@` names an abstract socket.
fn notify_ready_to(path: &OsStr) -> io::Result<()> {
    let addr = match path.as_bytes().strip_prefix(b"@") {
        Some(name) => SocketAddr::from_abstract_name(name)?,
        None => SocketAddr::from_pathname(path)?,
    };
    UnixDatagram::unbound()?.send_to_addr(b"READY=1", &addr)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Reply, Request, request_at};
    use rustop_theme::{DEFAULT_ID, read_id};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    /// Short, because socket paths are limited to about 107 bytes.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("td-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn state(&self) -> PathBuf {
            self.0.join("state/theme")
        }
        /// Never created, so only the built-ins are visible.
        fn user(&self) -> PathBuf {
            self.0.join("no-user-schemes")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn served(name: &str) -> (Temp, PathBuf) {
        let dir = Temp::new(name);
        let sock = dir.0.join("s");
        let listener = UnixListener::bind(&sock).unwrap();
        ensure_valid(&dir.state(), &dir.user()).unwrap();
        let (state, user) = (dir.state(), dir.user());
        std::thread::spawn(move || serve(listener, state, user));
        (dir, sock)
    }

    fn current(sock: &std::path::Path, req: Request) -> (String, bool) {
        match request_at(sock, &req).unwrap() {
            Reply::Current(i) => (i.id, i.dark),
            other => panic!("{other:?}"),
        }
    }

    fn raw(sock: &std::path::Path, bytes: &[u8]) -> String {
        let mut s = UnixStream::connect(sock).unwrap();
        s.write_all(bytes).unwrap();
        let mut reply = String::new();
        BufReader::new(&s).read_line(&mut reply).unwrap();
        match Reply::from_value(&serde_json::from_str(&reply).unwrap()) {
            Some(Reply::Error(e)) => e,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn repairs_missing_empty_and_unknown() {
        let dir = Temp::new("repair");
        for before in [None, Some(""), Some("no-such\n")] {
            if let Some(text) = before {
                std::fs::write(dir.state(), text).unwrap();
            }
            assert_eq!(ensure_valid(&dir.state(), &dir.user()).unwrap(), DEFAULT_ID);
            assert_eq!(read_id(&dir.state()).as_deref(), Some(DEFAULT_ID));
        }
    }

    #[test]
    fn leaves_a_valid_choice_alone() {
        let dir = Temp::new("valid");
        std::fs::create_dir_all(dir.0.join("state")).unwrap();
        std::fs::write(dir.state(), "twilight\n\n").unwrap();
        assert_eq!(ensure_valid(&dir.state(), &dir.user()).unwrap(), "twilight");
        assert_eq!(std::fs::read(dir.state()).unwrap(), b"twilight\n\n");
    }

    #[test]
    fn get_set_list_round_trip() {
        let (dir, sock) = served("round");
        assert_eq!(current(&sock, Request::Get), (DEFAULT_ID.into(), true));
        let light = ("solarized-light".into(), false);
        assert_eq!(
            current(&sock, Request::Set("solarized-light".into())),
            light
        );
        assert_eq!(read_id(&dir.state()).as_deref(), Some("solarized-light"));
        assert_eq!(current(&sock, Request::Get), light);
        let Reply::Schemes(all) = request_at(&sock, &Request::List).unwrap() else {
            panic!()
        };
        assert_eq!(all.len(), 33);
        assert!(all.iter().any(|i| i.id == "twilight"));
    }

    #[test]
    fn concurrent_sets_all_succeed() {
        let (dir, sock) = served("many");
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..25 {
                        current(&sock, Request::Set("twilight".into()));
                    }
                });
            }
        });
        assert_eq!(read_id(&dir.state()).as_deref(), Some("twilight"));
    }

    #[test]
    fn get_after_a_bad_hand_edit_reports_the_default() {
        let (dir, sock) = served("edit");
        std::fs::write(dir.state(), "no-such\n").unwrap();
        assert_eq!(current(&sock, Request::Get).0, DEFAULT_ID);
    }

    #[test]
    fn unknown_id_changes_nothing() {
        let (dir, sock) = served("unknown");
        assert_eq!(
            request_at(&sock, &Request::Set("nope".into())).unwrap(),
            Reply::Error("no scheme \"nope\"".into())
        );
        assert_eq!(read_id(&dir.state()).as_deref(), Some(DEFAULT_ID));
    }

    #[test]
    fn bad_and_oversized_requests() {
        let (_dir, sock) = served("bad");
        assert!(raw(&sock, b"hello\n").starts_with("bad request: "));
        assert!(raw(&sock, b"{\"get\":\"current\",\"x\":1}\n").starts_with("bad request: "));
        assert_eq!(raw(&sock, &[b'a'; 5000]), "request too long");
    }

    #[test]
    fn silent_client_does_not_block_others() {
        let (_dir, sock) = served("silent");
        let _silent = UnixStream::connect(&sock).unwrap();
        let start = Instant::now();
        current(&sock, Request::Get);
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn ready_is_sent_after_bind() {
        let dir = Temp::new("ready");
        let path = dir.0.join("notify");
        let got = |socket: UnixDatagram| {
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut buf = [0; 64];
            let n = socket.recv(&mut buf).unwrap();
            buf[..n].to_vec()
        };
        let file = UnixDatagram::bind(&path).unwrap();
        notify_ready_to(path.as_os_str()).unwrap();
        assert_eq!(got(file), b"READY=1");

        use std::os::linux::net::SocketAddrExt;
        let name = format!("themed-test-{}", std::process::id());
        let addr = std::os::unix::net::SocketAddr::from_abstract_name(&name).unwrap();
        let abstract_socket = UnixDatagram::bind_addr(&addr).unwrap();
        notify_ready_to(format!("@{name}").as_ref()).unwrap();
        assert_eq!(got(abstract_socket), b"READY=1");
    }
}
