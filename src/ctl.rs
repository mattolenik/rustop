//! Control socket: `woodhouse apps|windows` clients talk to the resident daemon.
use crate::daemon::Msg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{self, BufRead, BufReader, Write};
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

/// Starts a daemon for this client's compositor; it inherits sway's env and stderr from us.
fn start_daemon() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).spawn();
    }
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
                for l in BufReader::new(conn).lines().map_while(Result::ok) {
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
