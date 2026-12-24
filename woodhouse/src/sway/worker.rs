//! Background thread: a Sway snapshot at start and after every window/workspace event.
use super::ipc::{Conn, GET_CONFIG, GET_TREE, SUBSCRIBE, socket_path};
use crate::daemon::Msg;
use crate::windows::{corner_radius, snapshot};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io;
use std::path::{Path, PathBuf};

pub fn spawn(tx: Sender<Msg>) {
    spawn_at(socket_path().unwrap_or_default(), tx);
}

fn spawn_at(path: PathBuf, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        if let Err(e) = session(&path, &tx) {
            eprintln!("woodhouse: sway ipc: {e}");
        }
        let _ = tx.send(Msg::SwayGone);
    });
}

fn tree(q: &mut Conn) -> io::Result<crate::windows::Snapshot> {
    let (_, body) = q.request(GET_TREE, "")?;
    let v = serde_json::from_slice(&body).map_err(io::Error::other)?;
    let mut s = snapshot(&v);
    // Fetched with every snapshot, so a `swaymsg reload` is picked up too.
    let (_, body) = q.request(GET_CONFIG, "")?;
    let c: serde_json::Value = serde_json::from_slice(&body).map_err(io::Error::other)?;
    // The settings app keeps its Windows page in a file the config includes: its line is the later one.
    let settings = std::fs::read_to_string(rustop_common::windows_conf()).unwrap_or_default();
    s.corner_radius = corner_radius(&format!("{}\n{settings}", c["config"].as_str().unwrap_or("")));
    Ok(s)
}

fn session(path: &Path, tx: &Sender<Msg>) -> io::Result<()> {
    let mut q = Conn::connect(path)?;
    let mut ev = Conn::connect(path)?;
    ev.request(SUBSCRIBE, r#"["window","workspace"]"#)?;
    loop {
        if tx.send(Msg::Sway(tree(&mut q)?)).is_err() {
            return Ok(());
        }
        ev.read_msg()?; // blocks until sway reports a change
        while ev.pending()? {
            ev.read_msg()?; // a burst of events needs only one snapshot
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sway::ipc::{decode_header, encode};
    use crate::test_util::drain;
    use smithay_client_toolkit::reexports::calloop::channel;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn serve(mut s: UnixStream, snapshots: Arc<AtomicUsize>) {
        let tree = include_str!("../../tests/fixtures/tree.json");
        loop {
            let mut h = [0u8; 14];
            if s.read_exact(&mut h).is_err() {
                return;
            }
            let (len, kind) = decode_header(&h).unwrap();
            let mut body = vec![0; len as usize];
            s.read_exact(&mut body).unwrap();
            if kind == SUBSCRIBE {
                s.write_all(&encode(SUBSCRIBE, br#"{"success":true}"#))
                    .unwrap();
                s.write_all(&encode(0x8000_0003, b"{}")).unwrap(); // one window event
                // hold the connection open until the event's snapshot was served
                while snapshots.load(Ordering::SeqCst) < 2 {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return; // then close
            }
            s.write_all(&encode(kind, tree.as_bytes())).unwrap();
            if kind == GET_CONFIG {
                snapshots.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    #[test]
    fn worker_sends_snapshot_then_gone() {
        let path =
            std::env::temp_dir().join(format!("woodhouse-worker-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).unwrap();
        let snapshots = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let n = snapshots.clone();
                std::thread::spawn(move || serve(s, n));
            }
        });
        let (tx, rx) = channel::channel();
        spawn_at(path.clone(), tx);
        let got = drain(rx, 3, Duration::from_secs(2));
        let _ = std::fs::remove_file(&path);
        assert!(
            matches!(got[..], [Msg::Sway(_), Msg::Sway(_), Msg::SwayGone]),
            "{got:?}"
        );
    }
}
