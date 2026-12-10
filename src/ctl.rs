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

/// `woodhouse dmenu` takes at most this many lines, and bytes, from stdin.
pub const MAX_DMENU_ITEMS: usize = 50_000;
const MAX_DMENU_BYTES: usize = 8 << 20;
/// The daemon keeps at most this many bytes of a dmenu line (whatever the client sent).
pub const MAX_DMENU_LINE: usize = 4096;

/// `l` cut to `MAX_DMENU_LINE` bytes, on a char boundary.
fn cap_line(mut l: String) -> String {
    if l.len() > MAX_DMENU_LINE {
        let mut end = MAX_DMENU_LINE;
        while !l.is_char_boundary(end) {
            end -= 1;
        }
        l.truncate(end);
    }
    l
}

/// Where the daemon answers a dmenu: the chosen line, or None (cancelled).
pub struct Reply(pub std::sync::mpsc::Sender<Option<String>>);

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

impl PartialEq for Reply {
    fn eq(&self, _: &Reply) -> bool {
        false
    }
}

/// A script's menu: pick one of `items`.
#[derive(Debug, PartialEq)]
pub struct Dmenu {
    pub prompt: String,
    pub items: Vec<String>,
    pub reply: Reply,
}

/// stdin's lines (invalid UTF-8 replaced), capped at `MAX_DMENU_ITEMS` and `MAX_DMENU_BYTES`.
pub fn items(input: &[u8]) -> Vec<String> {
    let input = &input[..input.len().min(MAX_DMENU_BYTES)];
    String::from_utf8_lossy(input).lines().take(MAX_DMENU_ITEMS).map(str::to_string).collect()
}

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

/// Shows `input`'s lines in the launcher and waits: the chosen line, or None if cancelled.
pub fn dmenu(path: &Path, prompt: &str, input: &[u8]) -> io::Result<Option<String>> {
    dmenu_with(path, prompt, input, start_daemon)
}

fn dmenu_with(path: &Path, prompt: &str, input: &[u8], start: impl FnOnce()) -> io::Result<Option<String>> {
    let mut stream = connect(path, start)?;
    let mut out = format!("dmenu\t{}\n", prompt.replace(['\n', '\r'], " "));
    for i in items(input) {
        out.push_str(&i);
        out.push('\n');
    }
    stream.write_all(out.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    Ok(answer.strip_suffix('\n').map(str::to_string))
}

/// Connects and writes the command line.
fn send_with(path: &Path, cmd: Cmd, start: impl FnOnce()) -> io::Result<()> {
    writeln!(connect(path, start)?, "{}", line(cmd))
}

/// Connects, running `start` once after the first failure, then retrying every 50 ms for up to 2 s.
fn connect(path: &Path, start: impl FnOnce()) -> io::Result<UnixStream> {
    let stream = match UnixStream::connect(path) {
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
    Ok(stream)
}

/// Reads a dmenu's items, hands it to the daemon, and writes back its answer (a line, or
/// nothing when cancelled). A client that went away just misses the answer.
fn serve_dmenu(first: String, lines: std::io::Lines<BufReader<UnixStream>>, mut conn: UnixStream, tx: &Sender<Msg>) {
    let prompt = first.strip_prefix("dmenu\t").unwrap_or("").to_string();
    let items = lines.map_while(Result::ok).take(MAX_DMENU_ITEMS).map(cap_line).collect();
    let (rtx, rrx) = std::sync::mpsc::channel();
    if tx.send(Msg::Dmenu(Dmenu { prompt, items, reply: Reply(rtx) })).is_err() {
        return;
    }
    if let Ok(Some(answer)) = rrx.recv() {
        let _ = writeln!(conn, "{answer}");
    }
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
                let mut lines = BufReader::new(match conn.try_clone() {
                    Ok(c) => c,
                    Err(_) => return,
                })
                .lines();
                if let Some(Ok(first)) = lines.next() {
                    if first == "dmenu" || first.starts_with("dmenu\t") {
                        return serve_dmenu(first, lines, conn, &tx);
                    }
                    match parse(first.trim()) {
                        Some(c) => drop(tx.send(Msg::Ctl(c))),
                        None => eprintln!("woodhouse: unknown command {first}"),
                    }
                }
                for l in lines.map_while(Result::ok) {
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

    /// A daemon stand-in: answers every dmenu with `answer`, after checking what it got.
    fn fake_daemon(p: &Path, answer: Option<&'static str>) -> std::thread::JoinHandle<Dmenu> {
        let (tx, rx) = channel::channel();
        listen(p, tx).unwrap();
        std::thread::spawn(move || {
            let got = drain(rx, 1, Duration::from_secs(2));
            let Some(Msg::Dmenu(d)) = got.into_iter().next() else { panic!("no dmenu") };
            let _ = d.reply.0.send(answer.map(str::to_string));
            d
        })
    }

    #[test]
    fn dmenu_roundtrip() {
        let p = sock("dmenu");
        let daemon = fake_daemon(&p, Some("b"));
        let got = dmenu_with(&p, "pick one", b"a\nb\n\xffc\n", || panic!("must not start")).unwrap();
        assert_eq!(got.as_deref(), Some("b"));
        let d = daemon.join().unwrap();
        assert_eq!((d.prompt.as_str(), d.items.as_slice()), ("pick one", &["a".to_string(), "b".into(), "\u{fffd}c".into()][..]));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn dmenu_cancel_is_none() {
        let p = sock("dmenu-cancel");
        let _daemon = fake_daemon(&p, None);
        assert_eq!(dmenu_with(&p, "", b"a\n", || panic!("must not start")).unwrap(), None);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn dmenu_client_gone_does_not_hang_the_server() {
        let p = sock("dmenu-gone");
        let (tx, rx) = channel::channel();
        listen(&p, tx).unwrap();
        let mut c = UnixStream::connect(&p).unwrap();
        c.write_all(b"dmenu\tx\na\n").unwrap();
        c.shutdown(std::net::Shutdown::Write).unwrap();
        let got = drain(rx, 1, Duration::from_secs(2));
        drop(c); // the script was killed
        let Some(Msg::Dmenu(d)) = got.into_iter().next() else { panic!("no dmenu") };
        d.reply.0.send(Some("a".into())).unwrap(); // the answer goes nowhere, quietly
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn dmenu_server_caps_line_length() {
        assert_eq!(cap_line("x".repeat(10_000)).len(), MAX_DMENU_LINE);
        assert_eq!(cap_line("é".repeat(5_000)).chars().count(), MAX_DMENU_LINE / 2, "cut on a char boundary");
    }

    #[test]
    fn dmenu_input_is_capped() {
        let many: Vec<u8> = (0..60_000).flat_map(|i| format!("{i}\n").into_bytes()).collect();
        assert_eq!(items(&many).len(), MAX_DMENU_ITEMS);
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
