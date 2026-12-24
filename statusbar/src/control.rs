//! The bar's socket: what other programs tell this bar. So far one thing, from the settings app:
//! which item to highlight, while the pointer is over its name there. A message is one line
//! (`rustop_common::bar::highlight_line`); a connection that closes takes its highlight with it,
//! so the bar is never left lit by a program that went away.
use crate::layout::{self, Item};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

/// Listens at `path` and calls `on_highlight` from a thread for every message, and with `None`
/// when a connection ends. The caller holds the bar's lock, so a socket file left at `path`
/// belongs to no one and is replaced.
pub fn spawn(path: PathBuf, on_highlight: impl Fn(Option<Item>) + Send + Clone + 'static) {
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => return eprintln!("statusbar: not listening at {}: {e}", path.display()),
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tell = on_highlight.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    // A line this bar does not know is skipped: a newer program may say more.
                    if let Some(item) = layout::parse_highlight(&line) {
                        tell(item);
                    }
                }
                tell(None);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn messages_arrive_and_a_closed_connection_clears() {
        let dir = std::env::temp_dir().join(format!("statusbar-control-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bar.sock");
        std::fs::write(&path, "stale").unwrap(); // left by a bar that was killed
        let (tx, rx) = mpsc::channel();
        spawn(path.clone(), move |h| tx.send(h).unwrap());
        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let mut s = UnixStream::connect(&path).unwrap();
        s.write_all(layout::highlight_line(Some(Item::Cpu)).as_bytes()).unwrap();
        assert_eq!(next(), Some(Item::Cpu));
        s.write_all(b"something else\n").unwrap();
        s.write_all(layout::highlight_line(None).as_bytes()).unwrap();
        assert_eq!(next(), None);
        s.write_all(layout::highlight_line(Some(Item::Clock)).as_bytes()).unwrap();
        assert_eq!(next(), Some(Item::Clock));
        drop(s);
        assert_eq!(next(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
