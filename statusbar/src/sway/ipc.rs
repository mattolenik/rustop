//! sway IPC (i3-ipc framing) client, the event worker and the command runner.
use super::tree;
pub use rustop_common::sway::*;
use crate::model::{ScratchWin, SwayState, Update};
use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SEND_TICK: u32 = 10;
const EVENT_BIT: u32 = 0x8000_0000;
const EV_MODE: u32 = EVENT_BIT | 2;
const EV_WINDOW: u32 = EVENT_BIT | 3;

fn json(q: &mut Conn, kind: u32) -> io::Result<Value> {
    let (_, b) = q.request(kind, "")?;
    serde_json::from_slice(&b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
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
    let ws = json(q, GET_WORKSPACES)?;
    let t = json(q, GET_TREE)?;
    *prev = tree::stable_order(prev, tree::scratch(&t));
    Ok(SwayState {
        workspaces: tree::workspaces(&ws),
        mode: mode.to_string(),
        title: tree::focused_title(&t),
        scratch: prev.clone(),
        fullscreen: tree::fullscreen_visible(&t),
        brightness_panel: tree::has_app(&t, "me.olenik.brightness-panel"),
        popup_tops: tree::popup_tops(&t, crate::wl::HEIGHT as i64),
        focus: tree::focus(&t),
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
    *mode = json(&mut q, GET_BINDING_STATE)?["name"].as_str().unwrap_or("default").to_string();
    *delay = initial; // connected: reset backoff
    if tx.send(Update::Sway(snapshot(&mut q, mode, prev)?)).is_err() {
        return Ok(());
    }
    loop {
        let (kind, body) = ev.read_msg()?;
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
        ev.set_read_timeout(Some(left))?;
        let (kind, body) = match ev.read_msg() {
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
    let w = tree::width_of(&json(&mut q, GET_TREE)?, id).ok_or_else(|| io::Error::other("window gone"))?;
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
            for id in tree::popups(&json(&mut q, GET_TREE)?, &keep) {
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
            if let Some(id) = tree::focus_inactive(&json(&mut q, GET_TREE)?) {
                q.request(RUN_COMMAND, &format!("[con_id={id}] focus"))?;
            }
            io::Result::Ok(())
        })();
        if let Err(e) = r {
            eprintln!("statusbar: refocus: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::drain;
    use smithay_client_toolkit::reexports::calloop::channel;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};

    #[test]
    fn popup_x_centres_and_clamps() {
        assert_eq!(popup_x(1000.0, 380.0, 5120.0), 810); // centred
        assert_eq!(popup_x(5050.0, 380.0, 5120.0), 4730); // right edge 10 px in
        assert_eq!(popup_x(50.0, 380.0, 5120.0), 10); // left edge 10 px in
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
        let n = tree::workspaces(&json(&mut q, GET_WORKSPACES).unwrap()).len();
        println!("workspaces: {n}");
        assert!(n >= 1);
    }
}
