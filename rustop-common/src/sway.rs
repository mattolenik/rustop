//! sway IPC (i3-ipc framing) client and the command runner.
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

const MAGIC: &[u8; 6] = b"i3-ipc";
pub const RUN_COMMAND: u32 = 0;
pub const GET_WORKSPACES: u32 = 1;
pub const SUBSCRIBE: u32 = 2;
pub const GET_TREE: u32 = 4;
pub const GET_CONFIG: u32 = 9;
pub const GET_BINDING_STATE: u32 = 12;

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

    pub fn read_msg(&mut self) -> io::Result<(u32, Vec<u8>)> {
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

    /// How long `read_msg` waits for a frame; `None` is for ever.
    pub fn set_read_timeout(&self, limit: Option<std::time::Duration>) -> io::Result<()> {
        self.0.set_read_timeout(limit)
    }

    /// True when another frame is already queued (never blocks).
    pub fn pending(&self) -> io::Result<bool> {
        let mut p = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        match unsafe { libc::poll(&mut p, 1, 0) } {
            -1 => Err(io::Error::last_os_error()),
            n => Ok(n > 0),
        }
    }
}

pub fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SWAYSOCK") {
        return Some(p.into());
    }
    let out = std::process::Command::new("sway")
        .arg("--get-socketpath")
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    Some(s.trim().into()).filter(|p: &PathBuf| !p.as_os_str().is_empty())
}

/// Sends each of `cmds` to sway as a message of its own and waits for the answers, at most
/// `limit` each: for a program that is about to exit, where `Commander`'s thread would not get to
/// them. Stops at the first that cannot be sent.
pub fn run_now(cmds: &[String], limit: std::time::Duration) -> io::Result<()> {
    let path = socket_path().ok_or_else(|| io::Error::other("no sway socket"))?;
    let mut conn = Conn::connect(&path)?;
    conn.set_read_timeout(Some(limit))?;
    for cmd in cmds {
        conn.request(RUN_COMMAND, cmd)?;
    }
    Ok(())
}

/// Runs sway commands on its own thread; `run` never blocks the caller.
pub struct Commander(mpsc::Sender<String>);

impl Commander {
    /// `name` is the program's, for the line logged when a command is dropped.
    pub fn new(name: &'static str) -> Commander {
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
                    eprintln!("{name}: dropped sway command {cmd:?}: {e}");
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

    #[test]
    fn encode_roundtrip() {
        let b = encode(4, b"");
        assert_eq!(b.len(), 14);
        assert!(b.starts_with(b"i3-ipc"));
        assert_eq!(decode_header(b[..14].try_into().unwrap()), Some((0, 4)));
    }

    #[test]
    fn pending_sees_queued_frames() -> io::Result<()> {
        let (a, mut b) = UnixStream::pair()?;
        let c = Conn(a);
        assert!(!c.pending()?);
        b.write_all(&encode(0x80000003, b"{}"))?;
        assert!(c.pending()?);
        Ok(())
    }

    #[test]
    fn decode_rejects_bad_magic() {
        let mut b = encode(4, b"");
        b[0] = b'x';
        assert_eq!(decode_header(b[..14].try_into().unwrap()), None);
    }
}
