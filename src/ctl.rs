//! Control socket: `woodhouse apps|windows` clients talk to the resident daemon.
use crate::daemon::Msg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Apps,
    Windows,
    WindowsPrev,
    Clipboard,
}

const CMDS: [(Cmd, &str); 4] = [
    (Cmd::Clipboard, "clipboard"),
    (Cmd::Apps, "apps"),
    (Cmd::Windows, "windows"),
    (Cmd::WindowsPrev, "windows-prev"),
];

pub fn parse(line: &str) -> Option<Cmd> {
    CMDS.iter().find(|(_, l)| *l == line).map(|(c, _)| *c)
}

pub fn line(cmd: Cmd) -> &'static str {
    CMDS.iter().find(|(c, _)| *c == cmd).map_or("", |(_, l)| l)
}

pub fn socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("woodhouse-{}.sock", display_tag(&std::env::var("WAYLAND_DISPLAY").unwrap_or_default())))
}

/// The compositor's name for socket and lock files: `WAYLAND_DISPLAY` may be an absolute path.
pub fn display_tag(display: &str) -> &str {
    display.rsplit('/').next().unwrap_or(display)
}

/// Sway's `exec` line for the daemon, or None when the path can't be single-quoted safely.
fn sway_exec(exe: &Path) -> Option<String> {
    let p = exe.to_str().filter(|p| !p.contains('\''))?;
    Some(format!("exec '{p}' daemon"))
}

/// Starts a daemon for this client's compositor. Sway is asked to spawn it so it outlives the
/// client's terminal; otherwise it is spawned detached from us.
fn start_daemon() {
    let Ok(exe) = std::env::current_exe() else { return };
    if let (Some(cmd), Some(sock)) = (sway_exec(&exe), crate::sway::ipc::socket_path()) {
        use crate::sway::ipc::{Conn, RUN_COMMAND};
        if Conn::connect(&sock).and_then(|mut c| c.request(RUN_COMMAND, &cmd)).is_ok() {
            return;
        }
    }
    let _ = Command::new(exe).arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).current_dir("/").spawn();
}

pub fn send(path: &Path, cmd: Cmd) -> io::Result<()> {
    send_with(path, cmd, start_daemon)
}

/// Connects (running `start` once after the first failure, then retrying
/// every 50 ms for up to 2 s) and writes the command line.
fn send_with(path: &Path, cmd: Cmd, start: impl FnOnce()) -> io::Result<()> {
    let mut stream = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(_) => {
            start();
            let end = Instant::now() + Duration::from_secs(2);
            loop {
                match UnixStream::connect(path) {
                    Ok(s) => break s,
                    Err(e) if Instant::now() >= end => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        }
    };
    writeln!(stream, "{}", line(cmd))
}

/// Control lines are short; a client sending more is cut off.
const MAX_CMD_BYTES: u64 = 256;

pub fn listen(path: &Path, tx: Sender<Msg>) -> io::Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let conn = match conn {
                Ok(c) => c,
                Err(e) => {
                    // EMFILE and friends repeat at once: don't spin on them.
                    eprintln!("woodhouse: accept failed: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
            };
            let tx = tx.clone();
            // One thread per connection so a silent client blocks nobody.
            std::thread::spawn(move || {
                let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
                for l in BufReader::new((&conn).take(MAX_CMD_BYTES)).lines().map_while(Result::ok) {
                    match parse(l.trim()) {
                        Some(c) => {
                            let _ = tx.send(Msg::Ctl(c));
                        }
                        None => eprintln!("woodhouse: unknown command {l}"),
                    }
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::drain;
    use smithay_client_toolkit::reexports::calloop::channel;

    fn sock(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("woodhouse-{name}-{}.sock", std::process::id()))
    }

    #[test]
    fn display_tag_is_a_file_name() {
        assert_eq!(display_tag("wayland-1"), "wayland-1");
        assert_eq!(display_tag("/run/user/1000/x/run/wayland-1"), "wayland-1");
        assert_eq!(display_tag(""), "");
    }

    #[test]
    fn parse_roundtrip() {
        for (c, _) in CMDS {
            assert_eq!(parse(line(c)), Some(c));
        }
        assert_eq!(parse("bogus"), None);
    }

    #[test]
    fn listen_delivers() {
        let p = sock("deliver");
        let (tx, rx) = channel::channel();
        listen(&p, tx).unwrap();
        send_with(&p, Cmd::Windows, || panic!("must not start")).unwrap();
        let got = drain(rx, 1, Duration::from_secs(2));
        assert_eq!(got, vec![Msg::Ctl(Cmd::Windows)]);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn sway_exec_quotes_or_refuses() {
        assert_eq!(sway_exec(Path::new("/home/u/.local/bin/woodhouse")), Some("exec '/home/u/.local/bin/woodhouse' daemon".into()));
        assert_eq!(sway_exec(Path::new("/tmp/it's/woodhouse")), None);
    }

    #[test]
    fn endless_line_is_cut_off() {
        let p = sock("endless");
        let (tx, _rx) = channel::channel();
        listen(&p, tx).unwrap();
        let mut c = UnixStream::connect(&p).unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done_tx.send(c.write_all(&[b'x'; 1 << 20]));
        });
        let r = done_rx.recv_timeout(Duration::from_secs(3)).expect("write blocked");
        assert!(r.is_err());
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stale_socket_replaced() {
        let p = sock("stale");
        drop(UnixListener::bind(&p).unwrap()); // leaves the file behind
        let (tx, rx) = channel::channel();
        listen(&p, tx).unwrap();
        // A silent client must not block a later one.
        let _idle = UnixStream::connect(&p).unwrap();
        send_with(&p, Cmd::WindowsPrev, || panic!("must not start")).unwrap();
        assert_eq!(drain(rx, 1, Duration::from_secs(2)), vec![Msg::Ctl(Cmd::WindowsPrev)]);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn send_retries_after_start() {
        let p = sock("retry");
        let _ = std::fs::remove_file(&p);
        let (tx, rx) = channel::channel();
        let p2 = p.clone();
        send_with(&p, Cmd::Apps, move || listen(&p2, tx).unwrap()).unwrap();
        assert_eq!(drain(rx, 1, Duration::from_secs(2)), vec![Msg::Ctl(Cmd::Apps)]);
        let _ = std::fs::remove_file(p);
    }
}
