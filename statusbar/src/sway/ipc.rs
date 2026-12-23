//! sway IPC (i3-ipc framing) client, the event worker and the command runner.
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
const SEND_TICK: u32 = 10;
pub const GET_BINDING_STATE: u32 = 12;
const EVENT_BIT: u32 = 0x8000_0000;
const EV_MODE: u32 = EVENT_BIT | 2;
const EV_WINDOW: u32 = EVENT_BIT | 3;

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
        fullscreen: tree::fullscreen_visible(&t),
        brightness_panel: tree::has_app(&t, "me.olenik.brightness-panel"),
        popup_tops: tree::popup_tops(&t, crate::wl::HEIGHT as i64),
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
    ev.request(SUBSCRIBE, r#"["workspace","window","mode","tick"]"#)?; // tick: from `place_popup`
    *mode = q.json(GET_BINDING_STATE)?["name"].as_str().unwrap_or("default").to_string();
    *delay = initial; // connected: reset backoff
    if tx.send(Update::Sway(snapshot(&mut q, mode, prev)?)).is_err() {
        return Ok(());
    }
    loop {
        let (kind, body) = ev.read_event()?;
        if kind == EV_MODE
            && let Ok(v) = serde_json::from_slice::<Value>(&body)
        {
            *mode = v["change"].as_str().unwrap_or("default").to_string();
        }
        if tx.send(Update::Sway(snapshot(&mut q, mode, prev)?)).is_err() {
            return Ok(());
        }
    }
}

/// Left edge for a popup `width` wide centred under bar x `center`, kept 10 px inside the
/// bar's edges like the old fixed rules. `move position` x is relative to the output.
pub fn popup_x(center: f32, width: f32, right: f32) -> i64 {
    (center - width / 2.0).min(right - 10.0 - width).max(10.0).round() as i64
}

/// Runs a popup toggle and moves the `app_id` window it opens under bar x `center`.
/// The toggle may close the popup instead: no window appears and this gives up after 5 s.
/// sway's for_window rule still floats and sizes it, and places it when opened by a key.
pub fn open_popup(argv: Vec<String>, app_id: String, center: f32, right: f32) {
    std::thread::spawn(move || {
        if let Err(e) = place_popup(&argv, &app_id, center, right) {
            eprintln!("statusbar: placing {app_id}: {e}");
        }
    });
}

fn place_popup(argv: &[String], app_id: &str, center: f32, right: f32) -> io::Result<()> {
    let path = socket_path().ok_or_else(|| io::Error::other("no sway socket"))?;
    let mut ev = Conn::connect(&path)?;
    ev.request(SUBSCRIBE, r#"["window"]"#)?; // before launching, so the new event can't be missed
    crate::actions::spawn_detached(argv);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let id = loop {
        let Some(left) = deadline.checked_duration_since(std::time::Instant::now()).filter(|d| !d.is_zero()) else {
            return Ok(());
        };
        ev.0.set_read_timeout(Some(left))?;
        let (kind, body) = match ev.read_event() {
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(()),
            r => r?,
        };
        let Ok(v) = serde_json::from_slice::<Value>(&body) else { continue };
        let c = &v["container"];
        if kind == EV_WINDOW && v["change"] == "new" && c["app_id"] == app_id
            && let Some(id) = c["id"].as_i64()
        {
            break id;
        }
    };
    // sway applies for_window before it sends "new", so the tree has the popup's final width.
    let mut q = Conn::connect(&path)?;
    let w = tree::width_of(&q.json(GET_TREE)?, id).ok_or_else(|| io::Error::other("window gone"))?;
    let x = popup_x(center, w as f32, right);
    q.request(RUN_COMMAND, &format!("[con_id={id}] move position {x} 0"))?;
    // sway sends no window event for a move, and the bar's state has where its popups are
    // (`SwayState::popup_tops`): the tick makes `session` look again.
    q.request(SEND_TICK, "")?;
    Ok(())
}

/// Closes the bar's open popups, but for those of the apps in `keep`. For a click on the bar:
/// the popups close when they lose focus, and a click on the bar takes none.
// shortcut: also with `focus_follows_mouse yes`, where the popups don't close on a click
// elsewhere; read the setting as they do if Matt ever turns it on.
pub fn close_popups(keep: Vec<String>) {
    std::thread::spawn(move || {
        let r = (|| {
            let mut q = Conn::connect(&socket_path().ok_or_else(|| io::Error::other("no sway socket"))?)?;
            for id in tree::popups(&q.json(GET_TREE)?, &keep) {
                q.request(RUN_COMMAND, &format!("[con_id={id}] kill"))?;
            }
            io::Result::Ok(())
        })();
        if let Err(e) = r {
            eprintln!("statusbar: closing popups: {e}");
        }
    });
}

/// Focuses the window on top of sway's focus stack on the focused workspace. After a click in
/// one of the bar's popups sway gives keyboard focus back to the workspace node, not to a window.
/// The stack is already right while the bar holds the keyboard, so it doesn't matter whether
/// sway handles this before or after the bar's release.
pub fn refocus() {
    std::thread::spawn(|| {
        let r = (|| {
            let mut q = Conn::connect(&socket_path().ok_or_else(|| io::Error::other("no sway socket"))?)?;
            if let Some(id) = tree::focus_inactive(&q.json(GET_TREE)?) {
                q.request(RUN_COMMAND, &format!("[con_id={id}] focus"))?;
            }
            io::Result::Ok(())
        })();
        if let Err(e) = r {
            eprintln!("statusbar: refocus: {e}");
        }
    });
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
    fn popup_x_centres_and_clamps() {
        assert_eq!(popup_x(1000.0, 380.0, 5120.0), 810); // centred
        assert_eq!(popup_x(5050.0, 380.0, 5120.0), 4730); // right edge 10 px in
        assert_eq!(popup_x(50.0, 380.0, 5120.0), 10); // left edge 10 px in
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
