//! The clipboard through ext-data-control-v1: setting it (copies), and the selection offers
//! (recorded by the clipboard history).
use super::App;
use crate::clipboard::{ClipData, Kind, MAX_PNG, MAX_TEXT};
use std::path::Path;
use crate::daemon::Msg;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::calloop::channel;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use wayland_client::backend::ObjectData;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
    ext_data_control_manager_v1::ExtDataControlManagerV1 as Manager,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
};

/// KeePassXC and `wl-copy --sensitive` mark secrets with this type: never read those.
const SECRET_HINT: &str = "x-kde-passwordManagerHint";
/// How long a source may go silent while we read its data.
const READ_TIMEOUT_MS: i32 = 2000;

const TEXT_MIMES: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "TEXT", "STRING"];
const PNG_MIMES: [&str; 1] = ["image/png"];

/// The MIME types a copy of `d` is offered as.
pub fn offer_mimes(d: &ClipData) -> &'static [&'static str] {
    match d {
        ClipData::Text(_) => &TEXT_MIMES,
        ClipData::Png(_) => &PNG_MIMES,
    }
}

fn kind_mimes(k: &Kind) -> &'static [&'static str] {
    match k {
        Kind::Text => &TEXT_MIMES,
        Kind::Png { .. } => &PNG_MIMES,
    }
}

/// The type to read an offer as: UTF-8 text first, then PNG; None for secrets and the rest.
pub fn choose_mime(mimes: &[String]) -> Option<&str> {
    if mimes.iter().any(|m| m == SECRET_HINT) {
        return None;
    }
    ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "image/png"]
        .into_iter()
        .find(|want| mimes.iter().any(|m| m == want))
        .and_then(|want| mimes.iter().find(|m| *m == want))
        .map(String::as_str)
}

/// All of `fd` up to `cap` bytes; None past the cap, on an error, or after the source went
/// silent for `READ_TIMEOUT_MS`.
pub(super) fn read_capped(fd: OwnedFd, cap: usize) -> Option<Vec<u8>> {
    let mut f = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call.
        if unsafe { libc::poll(&mut p, 1, READ_TIMEOUT_MS) } <= 0 {
            return None;
        }
        match f.read(&mut buf) {
            Ok(0) => return Some(out),
            Ok(n) if out.len() + n <= cap => out.extend_from_slice(&buf[..n]),
            Ok(_) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Writes all of `data` to `fd`; errors if the reader takes nothing for `timeout_ms`.
fn write_timed(fd: OwnedFd, data: &[u8], timeout_ms: i32) -> std::io::Result<()> {
    let mut f = std::fs::File::from(fd);
    // SAFETY: fcntl on an fd we own; O_NONBLOCK lets a full pipe return WouldBlock to the poll.
    unsafe {
        let fl = libc::fcntl(f.as_raw_fd(), libc::F_GETFL);
        if fl < 0 || libc::fcntl(f.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    let mut rest = data;
    while !rest.is_empty() {
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call.
        match unsafe { libc::poll(&mut p, 1, timeout_ms) } {
            0 => return Err(std::io::ErrorKind::TimedOut.into()),
            n if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted => {
                return Err(std::io::Error::last_os_error())
            }
            _ => {}
        }
        match f.write(rest) {
            Ok(n) => rest = &rest[n..],
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Asks the selection's owner for its data as `mime` and reads it on a thread; the result
/// comes back as `Msg::Clip`.
fn receive(offer: &Offer, mime: &str, conn: &Connection, tx: channel::Sender<Msg>, seq: Arc<AtomicU64>) {
    let mine = seq.load(Ordering::SeqCst);
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills both fds on success; each is owned exactly once below.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    offer.receive(mime.to_string(), w.as_fd());
    drop(w); // ours closed, so EOF comes when the source closes its end
    let _ = conn.flush();
    let png = mime == "image/png";
    std::thread::spawn(move || {
        let data = read_capped(r, if png { MAX_PNG } else { MAX_TEXT });
        let clip = match data {
            Some(b) if png => ClipData::Png(Arc::from(b)),
            Some(b) => match String::from_utf8(b) {
                Ok(t) => ClipData::Text(t),
                Err(_) => return,
            },
            None => return,
        };
        if seq.load(Ordering::SeqCst) == mine {
            let _ = tx.send(Msg::Clip(clip));
        }
    });
}

fn bytes(d: &ClipData) -> Arc<[u8]> {
    match d {
        ClipData::Text(t) => Arc::from(t.as_bytes()),
        ClipData::Png(b) => b.clone(),
    }
}

pub struct Clip {
    manager: Option<Manager>,
    device: Option<Device>,
    /// Our selection while we own it.
    source: Option<Source>,
    /// The current selection offer (destroyed when the next one arrives).
    offer: Option<Offer>,
    /// Counts selections: a read that finishes after a newer selection arrived is dropped, so a
    /// slow image cannot land above the text copied after it.
    seq: Arc<AtomicU64>,
}

impl Clip {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Clip {
        let manager = globals.bind::<Manager, _, _>(qh, 1..=1, DeviceData).ok();
        if manager.is_none() {
            eprintln!("woodhouse: no ext-data-control; copying with wl-copy, no clipboard history");
        }
        Clip { manager, device: None, source: None, offer: None, seq: Arc::default() }
    }

    /// Makes the data device for `seat` (once).
    pub fn attach(&mut self, seat: &WlSeat, qh: &QueueHandle<App>) {
        if let (Some(m), None) = (&self.manager, &self.device) {
            self.device = Some(m.get_data_device(seat, qh, DeviceData));
        }
    }

    pub fn copy(&mut self, d: ClipData, qh: &QueueHandle<App>) {
        let mimes = offer_mimes(&d);
        self.offer(Payload::Bytes(bytes(&d)), mimes, qh);
    }

    /// Offers `path`'s contents, read when a paste asks for them (from a handle opened now, so
    /// deleting the entry later does not break pasting it).
    pub fn copy_file(&mut self, path: &Path, kind: &Kind, qh: &QueueHandle<App>) {
        match Payload::open(path) {
            Ok(p) => self.offer(p, kind_mimes(kind), qh),
            Err(e) => eprintln!("woodhouse: {}: {e}", path.display()),
        }
    }

    fn offer(&mut self, data: Payload, mimes: &'static [&'static str], qh: &QueueHandle<App>) {
        let (Some(m), Some(dev)) = (&self.manager, &self.device) else {
            return wl_copy(data, mimes[0]);
        };
        let src = m.create_data_source(qh, SourceData(data));
        for mime in mimes {
            src.offer(mime.to_string());
        }
        dev.set_selection(Some(&src));
        if let Some(old) = self.source.replace(src) {
            old.destroy();
        }
    }
}

/// Without ext-data-control: `wl-copy` with the data on stdin (no argv size limit).
fn wl_copy(data: Payload, mime: &'static str) {
    std::thread::spawn(move || {
        let Some(data) = data.read() else { return };
        let child = std::process::Command::new("wl-copy")
            .args(["--type", mime])
            .stdin(std::process::Stdio::piped())
            .spawn();
        match child {
            Ok(mut c) => {
                if let Some(mut i) = c.stdin.take() {
                    let _ = i.write_all(&data);
                }
                let _ = c.wait();
            }
            Err(e) => eprintln!("woodhouse: wl-copy: {e}"),
        }
    });
}

pub struct DeviceData;
/// The MIME types an offer announced (they arrive before its `selection`).
#[derive(Default)]
pub struct OfferData(pub Mutex<Vec<String>>);
pub struct SourceData(Payload);

/// What a copy offers: bytes in memory, or a stored entry's open file.
#[derive(Clone)]
enum Payload {
    Bytes(Arc<[u8]>),
    File(Arc<std::fs::File>),
}

impl Payload {
    fn open(path: &Path) -> std::io::Result<Payload> {
        std::fs::File::open(path).map(|f| Payload::File(Arc::new(f)))
    }

    /// The whole contents (a file from its start, so every paste gets it all): call on a worker thread.
    fn read(&self) -> Option<Arc<[u8]>> {
        use std::os::unix::fs::FileExt;
        match self {
            Payload::Bytes(b) => Some(b.clone()),
            Payload::File(f) => {
                let mut out = Vec::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match f.read_at(&mut buf, out.len() as u64) {
                        Ok(0) => return Some(Arc::from(out)),
                        Ok(n) => out.extend_from_slice(&buf[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => {
                            eprintln!("woodhouse: reading a clipboard entry: {e}");
                            return None;
                        }
                    }
                }
            }
        }
    }
}

impl Dispatch2<Manager, App> for DeviceData {
    fn event(&self, _: &mut App, _: &Manager, _: <Manager as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<Device, App> for DeviceData {
    fn event(&self, app: &mut App, proxy: &Device, ev: device::Event, conn: &Connection, _: &QueueHandle<App>) {
        let clip = &mut app.clip;
        match ev {
            device::Event::Selection { id } => {
                clip.seq.fetch_add(1, Ordering::SeqCst);
                if let Some(o) = &id
                    && app.daemon.clip_recording()
                    && let Some(data) = o.data::<OfferData>()
                    && let Ok(mimes) = data.0.lock()
                    && let Some(mime) = choose_mime(&mimes)
                {
                    receive(o, mime, conn, app.tx.clone(), clip.seq.clone());
                }
                if let Some(old) = std::mem::replace(&mut clip.offer, id) {
                    old.destroy();
                }
            }
            device::Event::PrimarySelection { id: Some(o) } => o.destroy(),
            device::Event::Finished => {
                proxy.destroy();
                clip.device = None;
            }
            _ => {}
        }
    }

    fn event_created_child(opcode: u16, qh: &QueueHandle<App>) -> Arc<dyn ObjectData> {
        match opcode {
            device::EVT_DATA_OFFER_OPCODE => qh.make_data::<Offer, _>(OfferData::default()),
            _ => panic!("ext_data_control_device_v1: unexpected child for event {opcode}"),
        }
    }
}

impl Dispatch2<Offer, App> for OfferData {
    fn event(&self, _: &mut App, _: &Offer, ev: offer::Event, _: &Connection, _: &QueueHandle<App>) {
        if let offer::Event::Offer { mime_type } = ev
            && let Ok(mut m) = self.0.lock()
        {
            m.push(mime_type);
        }
    }
}

impl Dispatch2<Source, App> for SourceData {
    fn event(&self, app: &mut App, proxy: &Source, ev: source::Event, _: &Connection, _: &QueueHandle<App>) {
        match ev {
            // Written on a thread: a slow reader must never stall the event loop.
            source::Event::Send { fd, .. } => {
                let data = self.0.clone();
                std::thread::spawn(move || {
                    if let Some(b) = data.read() {
                        let _ = write_timed(fd, &b, READ_TIMEOUT_MS);
                    }
                });
            }
            source::Event::Cancelled => {
                proxy.destroy();
                if app.clip.source.as_ref() == Some(proxy) {
                    app.clip.source = None;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn choose_mime_prefers_utf8_text() {
        assert_eq!(choose_mime(&m(&["text/html", "text/plain", "text/plain;charset=utf-8"])), Some("text/plain;charset=utf-8"));
        assert_eq!(choose_mime(&m(&["STRING", "UTF8_STRING", "text/plain"])), Some("UTF8_STRING"));
        assert_eq!(choose_mime(&m(&["image/png", "text/plain"])), Some("text/plain"), "text wins over an image");
    }

    #[test]
    fn password_hint_skips() {
        assert_eq!(choose_mime(&m(&["text/plain", "x-kde-passwordManagerHint"])), None);
    }

    #[test]
    fn image_only_offer_and_nothing_usable() {
        assert_eq!(choose_mime(&m(&["image/png", "image/jpeg"])), Some("image/png"));
        assert_eq!(choose_mime(&m(&["image/jpeg", "text/uri-list"])), None);
    }

    #[test]
    fn stalled_reader_times_out() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let t = std::time::Instant::now();
        assert!(write_timed(a.into(), &vec![0; 16 << 20], 200).is_err());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn draining_reader_gets_every_byte() {
        use std::io::Read;
        let (a, mut b) = std::os::unix::net::UnixStream::pair().unwrap();
        let data: Vec<u8> = (0..4 << 20).map(|i| (i % 251) as u8).collect();
        let reader = std::thread::spawn(move || {
            let mut got = Vec::new();
            b.read_to_end(&mut got).unwrap();
            got
        });
        assert!(write_timed(a.into(), &data, 2000).is_ok());
        assert!(reader.join().unwrap() == data);
    }

    #[test]
    fn read_capped_stops_over_the_cap() {
        let (r, mut w) = std::io::pipe().unwrap();
        std::thread::spawn(move || w.write_all(&[1u8; 100]));
        assert_eq!(read_capped(r.into(), 50), None);
        let (r, mut w) = std::io::pipe().unwrap();
        std::thread::spawn(move || w.write_all(b"hi"));
        assert_eq!(read_capped(r.into(), 50), Some(b"hi".to_vec()));
    }

    #[test]
    fn a_copied_file_still_pastes_after_it_is_deleted() {
        let p = std::env::temp_dir().join(format!("woodhouse-payload-{}", std::process::id()));
        std::fs::write(&p, b"kept").unwrap();
        let pay = Payload::open(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(pay.read().as_deref(), Some(&b"kept"[..]));
        assert_eq!(pay.read().as_deref(), Some(&b"kept"[..]), "every paste reads it whole");
    }

    #[test]
    fn offer_mimes_by_kind() {
        assert_eq!(offer_mimes(&ClipData::Text("x".into()))[0], "text/plain;charset=utf-8");
        assert!(offer_mimes(&ClipData::Text("x".into())).contains(&"UTF8_STRING"));
        assert_eq!(offer_mimes(&ClipData::Png(Arc::from(&b"\x89PNG"[..]))), ["image/png"]);
    }
}
