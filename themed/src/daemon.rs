//! The only writer of the choice and of the scheme in effect, served over a Unix socket.

use crate::choice::{self, Choice, Mode, choice_file, effective};
use crate::proto::{Info, Reply, Request, State};
use rustop_theme::{Scheme, schemes_in, write_id};
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const MAX_LINE: usize = 4096;

/// Held from reading the choice to writing it: one writer at a time, and `write_id` names its
/// temp file by pid, so concurrent writes in one process would collide.
static WRITING: Mutex<()> = Mutex::new(());

/// Day is 07:00 to 19:00.
pub fn day_by_clock(now_local_secs_of_day: u32) -> bool {
    (7 * 3600..19 * 3600).contains(&now_local_secs_of_day)
}

/// Seconds since local midnight at `now`; noon if the time cannot be converted.
fn local_secs_of_day(now: libc::time_t) -> u32 {
    // SAFETY: `tm` is plain data that `localtime_r` fills; both pointers outlive the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
        return 12 * 3600;
    }
    (tm.tm_hour * 3600 + tm.tm_min * 60 + tm.tm_sec) as u32
}

fn is_day() -> bool {
    // SAFETY: a null pointer only asks for the return value.
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    day_by_clock(local_secs_of_day(now))
}

/// What `c` puts into effect; its picks must name schemes in `all`, as `choice` ensures.
fn state_of(c: &Choice, all: &[Scheme], day: bool) -> State {
    let id = effective(c, day);
    let scheme = all.iter().find(|s| s.id == id).expect("picks are checked");
    State {
        light_id: c.light.clone(),
        dark_id: c.dark.clone(),
        mode: c.mode.as_str().into(),
        day: (c.mode == Mode::Auto).then_some(day),
        id: scheme.id.clone(),
        name: scheme.name.clone(),
        dark: scheme.is_dark(),
    }
}

/// Saves the choice and writes the scheme in effect for the apps; call with `WRITING` held.
/// Every change goes through here.
fn put_into_effect(
    choice_path: &Path,
    saved: &Path,
    all: &[Scheme],
    c: &Choice,
    day: bool,
) -> Result<State, String> {
    let now = state_of(c, all, day);
    let failed = |path: &Path, e: io::Error| {
        let error = format!("write {}: {e}", path.display());
        eprintln!("themed: {error}");
        error
    };
    choice::save(choice_path, c).map_err(|e| failed(choice_path, e))?;
    // Rewritten even when unchanged: that is how the apps and the picker hear of a change.
    write_id(saved, &now.id).map_err(|e| failed(saved, e))?;
    Ok(now)
}

/// Loads the choice, applies `change` to it and puts the result into effect.
fn apply(
    saved: &Path,
    all: &[Scheme],
    change: impl FnOnce(Choice) -> Result<Choice, String>,
) -> Result<State, String> {
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = choice_file(saved);
    let new = change(choice::load(&path, saved, all))?;
    put_into_effect(&path, saved, all, &new, is_day())
}

/// Migrates or repairs the choice and writes both files.
pub fn ensure_valid(state: &Path, user: &Path) -> Result<State, String> {
    apply(state, &schemes_in(user), Ok)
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
    let applied = match req {
        Request::List => return Reply::Schemes(all.iter().map(info).collect()),
        Request::Get => {
            let c = choice::load(&choice_file(state), state, &all);
            Ok(state_of(&c, &all, is_day()))
        }
        Request::Set(id) => apply(state, &all, |c| choice::from_scheme(&c, &id, &all)),
        Request::Choose { light, dark, mode } => apply(state, &all, |c| {
            let (light, dark) = (light.as_deref(), dark.as_deref());
            choice::changed(&c, light, dark, mode.as_deref(), &all)
        }),
    };
    applied.map_or_else(Reply::Error, Reply::Current)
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
            assert_eq!(
                ensure_valid(&dir.state(), &dir.user()).unwrap().id,
                DEFAULT_ID
            );
            assert_eq!(read_id(&dir.state()).as_deref(), Some(DEFAULT_ID));
        }
    }

    #[test]
    fn keeps_a_valid_saved_scheme() {
        let dir = Temp::new("valid");
        std::fs::create_dir_all(dir.0.join("state")).unwrap();
        std::fs::write(dir.state(), "twilight\n\n").unwrap();
        assert_eq!(
            ensure_valid(&dir.state(), &dir.user()).unwrap().id,
            "twilight"
        );
        assert_eq!(read_id(&dir.state()).as_deref(), Some("twilight"));
    }

    #[test]
    fn day_is_seven_to_nineteen() {
        for (secs, day) in [
            (0, false),
            (7 * 3600 - 1, false),
            (7 * 3600, true),
            (19 * 3600 - 1, true),
            (19 * 3600, false),
        ] {
            assert_eq!(day_by_clock(secs), day, "{secs}");
        }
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
    fn concurrent_chooses_never_mix() {
        let (dir, sock) = served("many");
        let wanted = [
            ("solarized-light", "twilight", "light", "solarized-light"),
            (
                "atelier-cave-light",
                "solarized-dark",
                "dark",
                "solarized-dark",
            ),
        ];
        for _ in 0..20 {
            std::thread::scope(|s| {
                for (light, dark, mode, effective) in wanted {
                    let sock = &sock;
                    s.spawn(move || {
                        for _ in 0..10 {
                            let req = Request::Choose {
                                light: Some(light.into()),
                                dark: Some(dark.into()),
                                mode: Some(mode.into()),
                            };
                            assert_eq!(current(sock, req).0, effective);
                        }
                    });
                }
            });
            let text = std::fs::read(choice_file(&dir.state())).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&text).unwrap();
            let saved = read_id(&dir.state()).unwrap();
            let got = (&v["light"], &v["dark"], &v["mode"], saved.as_str());
            assert!(
                wanted
                    .iter()
                    .any(|w| got == (&w.0.into(), &w.1.into(), &w.2.into(), w.3)),
                "{got:?}"
            );
        }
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
