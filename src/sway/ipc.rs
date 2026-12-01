//! sway IPC (i3-ipc framing) client, the event worker and the command runner.
#![allow(dead_code)] // consumers arrive in later tasks; drop in Task 11
use super::tree;
use crate::model::{ScratchWin, SwayState, Update};
use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const MAGIC: &[u8; 6] = b"i3-ipc";
pub const RUN_COMMAND: u32 = 0;
pub const GET_WORKSPACES: u32 = 1;
pub const SUBSCRIBE: u32 = 2;
pub const GET_TREE: u32 = 4;
pub const GET_BINDING_STATE: u32 = 12;
const EVENT_BIT: u32 = 0x8000_0000;
const EV_MODE: u32 = EVENT_BIT | 2;

pub fn encode(kind: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(14 + payload.len());
    v.extend_from_slice(MAGIC);
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(payload);
    v
}

pub fn decode_header(buf: &[u8; 14]) -> Option<(u32, u32)> {
    if &buf[..6] != MAGIC {
        return None;
    }
    Some((
        u32::from_le_bytes(buf[6..10].try_into().ok()?),
        u32::from_le_bytes(buf[10..14].try_into().ok()?),
    ))
}

pub struct Conn(UnixStream);

impl Conn {
    pub fn connect(path: &Path) -> io::Result<Conn> {
        UnixStream::connect(path).map(Conn)
    }

    fn read_msg(&mut self) -> io::Result<(u32, Vec<u8>)> {
        let mut h = [0u8; 14];
        self.0.read_exact(&mut h)?;
        let (len, kind) = decode_header(&h)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad ipc magic"))?;
        let mut body = vec![0; len as usize];
        self.0.read_exact(&mut body)?;
        Ok((kind, body))
    }

    pub fn request(&mut self, kind: u32, payload: &str) -> io::Result<(u32, Vec<u8>)> {
        self.0.write_all(&encode(kind, payload.as_bytes()))?;
        self.read_msg()
    }

    pub fn read_event(&mut self) -> io::Result<(u32, Vec<u8>)> {
        self.read_msg()
    }

    fn json(&mut self, kind: u32) -> io::Result<Value> {
        let (_, b) = self.request(kind, "")?;
        serde_json::from_slice(&b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SWAYSOCK") {
        return Some(p.into());
    }
    let out = std::process::Command::new("sway").arg("--get-socketpath").output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    Some(s.trim().into()).filter(|p: &PathBuf| !p.as_os_str().is_empty())
}

pub fn spawn_worker(tx: Sender<Update>) {
    let Some(path) = socket_path() else {
        eprintln!("statusbar: no sway socket");
        return;
    };
    spawn_worker_at(path, tx, Duration::from_millis(200));
}

fn spawn_worker_at(path: PathBuf, tx: Sender<Update>, backoff: Duration) {
    std::thread::spawn(move || {
        let mut delay = backoff;
        let mut mode = String::from("default");
        let mut prev: Vec<ScratchWin> = Vec::new();
        // session only returns Ok when the receiver is gone
        while let Err(e) = session(&path, &tx, &mut mode, &mut prev, &mut delay, backoff) {
            eprintln!("statusbar: sway ipc: {e}; retrying in {delay:?}");
            std::thread::sleep(delay);
            delay = (delay * 2).min(Duration::from_secs(5));
        }
    });
}

fn snapshot(q: &mut Conn, mode: &str, prev: &mut Vec<ScratchWin>) -> io::Result<SwayState> {
    let ws = q.json(GET_WORKSPACES)?;
    let t = q.json(GET_TREE)?;
    *prev = tree::stable_order(prev, tree::scratch(&t));
    Ok(SwayState {
        workspaces: tree::workspaces(&ws),
        mode: mode.to_string(),
        title: tree::focused_title(&t),
        scratch: prev.clone(),
    })
}

fn session(
    path: &Path,
    tx: &Sender<Update>,
    mode: &mut String,
    prev: &mut Vec<ScratchWin>,
    delay: &mut Duration,
    initial: Duration,
) -> io::Result<()> {
    let mut q = Conn::connect(path)?;
    let mut ev = Conn::connect(path)?;
    ev.request(SUBSCRIBE, r#"["workspace","window","mode"]"#)?;
    *mode = q.json(GET_BINDING_STATE)?["name"].as_str().unwrap_or("default").to_string();
    *delay = initial; // connected: reset backoff
    if tx.send(Update::Sway(snapshot(&mut q, mode, prev)?)).is_err() {
        return Ok(());
    }
    loop {
        let (kind, body) = ev.read_event()?;
        if kind == EV_MODE {
            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                *mode = v["change"].as_str().unwrap_or("default").to_string();
            }
        }
        if tx.send(Update::Sway(snapshot(&mut q, mode, prev)?)).is_err() {
            return Ok(());
        }
    }
}

/// Runs sway commands on its own thread; `run` never blocks the caller.
pub struct Commander(mpsc::Sender<String>);

impl Commander {
    pub fn new() -> Commander {
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut conn: Option<Conn> = None;
            for cmd in rx {
                let r = (|| {
                    if conn.is_none() {
                        let p = socket_path().ok_or_else(|| io::Error::other("no sway socket"))?;
                        conn = Some(Conn::connect(&p)?);
                    }
                    conn.as_mut().unwrap().request(RUN_COMMAND, &cmd)
                })();
                if let Err(e) = r {
                    conn = None;
                    eprintln!("statusbar: dropped sway command {cmd:?}: {e}");
                }
            }
        });
        Commander(tx)
    }

    pub fn run(&self, cmd: String) {
        let _ = self.0.send(cmd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::drain;
    use smithay_client_toolkit::reexports::calloop::channel;
    use std::os::unix::net::UnixListener;

    #[test]
    fn encode_roundtrip() {
        let b = encode(4, b"");
        assert_eq!(b.len(), 14);
        assert!(b.starts_with(b"i3-ipc"));
        assert_eq!(decode_header(b[..14].try_into().unwrap()), Some((0, 4)));
    }

    #[test]
    fn decode_rejects_bad_magic() {
        let mut b = encode(4, b"");
        b[0] = b'x';
        assert_eq!(decode_header(b[..14].try_into().unwrap()), None);
    }

    fn serve(mut s: UnixStream) {
        let tree = include_str!("../../tests/fixtures/tree.json");
        loop {
            let mut h = [0u8; 14];
            if s.read_exact(&mut h).is_err() {
                return;
            }
            let (len, kind) = decode_header(&h).unwrap();
            let mut body = vec![0; len as usize];
            s.read_exact(&mut body).unwrap();
            let reply = match kind {
                SUBSCRIBE => r#"{"success":true}"#,
                GET_WORKSPACES => "[]",
                GET_BINDING_STATE => r#"{"name":"default"}"#,
                _ => tree,
            };
            s.write_all(&encode(kind, reply.as_bytes())).unwrap();
            if kind == SUBSCRIBE {
                return; // close the event connection
            }
        }
    }

    #[test]
    fn reconnects_after_socket_close() {
        let path = std::env::temp_dir().join(format!("statusbar-ipc-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || serve(s));
            }
        });
        let (tx, rx) = channel::channel();
        spawn_worker_at(path.clone(), tx, Duration::from_millis(50));
        let got = drain(rx, 2, Duration::from_secs(2));
        let _ = std::fs::remove_file(&path);
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|u| matches!(u, Update::Sway(_))));
    }

    #[test]
    #[ignore]
    fn live_snapshot() {
        let mut q = Conn::connect(&socket_path().unwrap()).unwrap();
        let n = tree::workspaces(&q.json(GET_WORKSPACES).unwrap()).len();
        println!("workspaces: {n}");
        assert!(n >= 1);
    }
}
