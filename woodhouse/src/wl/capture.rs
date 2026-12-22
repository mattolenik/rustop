//! Window captures: foreign toplevel -> capture source -> ext-image-copy-capture session,
//! captured into a dma-buf and shrunk on the GPU (`Gl::shrink`), or else copied into an shm
//! buffer and downscaled on the CPU. Captures borrow full-size buffers from a shared `Pool`
//! for the frame in flight only; every result is a `ColorImage` at `thumbs::fit` size.

use super::{App, dmabuf::CaptureBuf, gl::Gl};
use crate::thumbs::fit;
use egui::{Color32, ColorImage};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    foreign_toplevel_list::ForeignToplevelList,
    shm::{
        Shm,
        slot::{Buffer, SlotPool},
    },
};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Proxy, QueueHandle, WEnum,
    globals::GlobalList,
    protocol::{wl_buffer::WlBuffer, wl_shm::Format},
};
use wayland_protocols::ext::{
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as SourceManager,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1 as Frame, FailureReason},
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1 as CopyManager, Options},
        ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1 as Session},
    },
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1 as Params},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 as LinuxDmabuf,
};

/// wlroots sends neither `ready` nor `failed` for a window that never drew a buffer.
const TIMEOUT: Duration = Duration::from_millis(1000);
/// Least time between frame requests of one capture: still live for a thumbnail, and caps the copy cost.
const MIN_INTERVAL: Duration = Duration::from_millis(100);
/// Failed frames in a row (no `ready` between) after which a capture gives up.
const MAX_FAILS: u8 = 3;
/// Idle capture buffers kept while shown, so live captures of windows of different sizes reuse theirs.
const MAX_IDLE_BYTES: usize = 128 << 20;

pub enum CaptureState {
    Pending,
    /// A new frame, at `fit` size.
    Frame(ColorImage),
    Failed,
    TimedOut,
}

/// The globals a capture needs; any may be missing on another compositor.
pub struct Globals {
    pub list: ForeignToplevelList,
    sources: Option<SourceManager>,
    copy: Option<CopyManager>,
    dmabuf: Option<LinuxDmabuf>,
}

impl Globals {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Self {
        Self {
            list: ForeignToplevelList::new(globals, qh),
            sources: globals.bind(qh, 1..=1, Ignore).ok(),
            copy: globals.bind(qh, 1..=1, Ignore).ok(),
            dmabuf: globals.bind(qh, 2..=4, Ignore).ok(), // create_immed is v2
        }
    }

    /// Whether the toplevel with identifier `ident` is listed.
    pub fn knows(&self, ident: &str) -> bool {
        self.list.toplevels().iter().any(|h| self.list.info(h).is_some_and(|i| i.identifier == ident))
    }
}

/// What a pool buffer is: dma-buf size, fourcc and modifier, or shm size and format.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Dma(u32, u32, u32, u64),
    Shm(u32, u32, Format),
}

impl Key {
    fn bytes(self) -> usize {
        let (Key::Dma(w, h, ..) | Key::Shm(w, h, _)) = self;
        w as usize * h as usize * 4
    }
}

enum Mem {
    Dma(WlBuffer, CaptureBuf),
    Shm(Buffer),
}

/// A full-size capture buffer. Invariant: freed only through `destroy` (its GL objects need
/// the context current and its wl_buffer an explicit destroy); a plain drop leaks them.
struct Buf {
    key: Key,
    mem: Mem,
}

impl Buf {
    fn wl_buffer(&self) -> &WlBuffer {
        match &self.mem {
            Mem::Dma(b, _) => b,
            Mem::Shm(b) => b.wl_buffer(),
        }
    }
}

/// The capture buffers not in flight: while shown, up to MAX_IDLE_BYTES of full-size layers
/// at the time of a miss; while hidden, only the last key's. All freed on hide.
pub struct Pool {
    pub shm: Shm,
    /// The overlay is shown (set by `show_thumbs`/`hide_thumbs`).
    pub shown: bool,
    slots: Option<SlotPool>,
    /// Oldest first.
    free: Vec<Buf>,
    /// Modifiers already named in the log.
    logged: HashSet<u64>,
}

impl Pool {
    pub fn new(shm: Shm) -> Pool {
        Pool { shm, shown: false, slots: None, free: Vec::new(), logged: HashSet::new() }
    }

    /// The idle buffer for `key`, else `None` after freeing the oldest idle ones that leave
    /// no room for a new `key` buffer.
    fn reuse(&mut self, key: Key, gl: &mut Gl) -> Option<Buf> {
        if let Some(i) = self.free.iter().position(|b| b.key == key) {
            return Some(self.free.remove(i));
        }
        let sizes: Vec<usize> = self.free.iter().map(|b| b.key.bytes()).collect();
        let cap = if self.shown { MAX_IDLE_BYTES } else { 0 };
        self.free.drain(..evict_count(&sizes, key.bytes(), cap)).for_each(|b| destroy(b, gl));
        None
    }

    fn take_dma(&mut self, key @ (w, h, fourcc, modifier): (u32, u32, u32, u64), dev: u64, dmabuf: &LinuxDmabuf, gl: &mut Gl, qh: &QueueHandle<App>) -> Result<Buf, String> {
        if let Some(b) = self.reuse(Key::Dma(w, h, fourcc, modifier), gl) {
            return Ok(b);
        }
        let cb = gl.alloc_capture(dev, w, h, fourcc, modifier)?;
        let params = dmabuf.create_params(qh, Ignore);
        params.add(std::os::fd::AsFd::as_fd(&cb.fd), 0, cb.offset, cb.stride, (modifier >> 32) as u32, modifier as u32);
        let buf = params.create_immed(w as i32, h as i32, fourcc, Flags::empty(), qh, Ignore);
        params.destroy();
        if self.logged.insert(modifier) {
            eprintln!("woodhouse: capture: dma-buf {:?} modifier {modifier:#x} ({w}x{h})", fourcc.to_le_bytes().map(char::from));
        }
        Ok(Buf { key: Key::Dma(key.0, key.1, key.2, key.3), mem: Mem::Dma(buf, cb) })
    }

    fn take_shm(&mut self, (w, h, fmt): (u32, u32, Format), gl: &mut Gl) -> Option<Buf> {
        let key = Key::Shm(w, h, fmt);
        if let Some(b) = self.reuse(key, gl) {
            return Some(b);
        }
        let slots = match &mut self.slots {
            Some(s) => s,
            None => self.slots.insert(SlotPool::new(4096, &self.shm).ok()?),
        };
        let (buf, _) = slots.create_buffer(w as i32, h as i32, w as i32 * 4, fmt).ok()?;
        Some(Buf { key, mem: Mem::Shm(buf) })
    }

    fn give(&mut self, b: Option<Buf>) {
        self.free.extend(b);
    }

    /// Frees every idle buffer and the shm memory.
    pub fn clear(&mut self, gl: &mut Gl) {
        self.free.drain(..).for_each(|b| destroy(b, gl));
        self.slots = None;
    }
}

/// How many of the oldest `idle` buffers (sizes, oldest first) to free so that the rest plus
/// `incoming` fit in `cap`.
fn evict_count(idle: &[usize], incoming: usize, cap: usize) -> usize {
    (0..idle.len()).find(|&n| idle[n..].iter().sum::<usize>() + incoming <= cap).unwrap_or(idle.len())
}

fn destroy(b: Buf, gl: &mut Gl) {
    match b.mem {
        Mem::Dma(wl, cb) => {
            wl.destroy();
            gl.free_capture(cb);
        }
        Mem::Shm(_) => {} // drops its wl_buffer and slot
    }
}

/// Wayland objects of a running capture.
struct Wl {
    copy: CopyManager,
    source: Source,
    session: Session,
    restarted: bool,
    size: (u32, u32),
    format: Option<Format>,
    /// `None` once this capture fell back to shm.
    linux_dmabuf: Option<LinuxDmabuf>,
    /// The session's dma-buf device (a dev_t) and its formats with their modifiers.
    dmabuf_dev: Option<u64>,
    dmabuf_formats: Vec<(u32, Vec<u64>)>,
    /// A `done` ended the last batch, so the next `dmabuf_format` starts a new list.
    formats_done: bool,
    /// The current session's constraints are complete.
    done: bool,
    frame: Option<Frame>,
    /// The pool buffer of the frame in flight, or of a frame not read yet.
    buf: Option<Buf>,
    qh: QueueHandle<App>,
}

pub struct Capture {
    pub con_id: i64,
    /// Since when the compositor owes us constraints or the requested frame (`None`: nothing).
    waiting_since: Option<Instant>,
    got_frame: bool,
    failed: bool,
    /// A frame landed in the buffer and hasn't been read out yet.
    frame_ready: bool,
    /// When the last frame was requested.
    requested_at: Option<Instant>,
    /// Frames failed since the last `ready`: retried, but not forever.
    fails: u8,
    wl: Option<Wl>,
}

impl Capture {
    fn idle(con_id: i64, started: Instant) -> Self {
        Self { con_id, waiting_since: Some(started), got_frame: false, failed: false, frame_ready: false, requested_at: None, fails: 0, wl: None }
    }

    /// Starts capturing the toplevel whose identifier is `ft_ident`; `Failed` if it can't.
    pub fn start(ft_ident: &str, con_id: i64, g: &Globals, qh: &QueueHandle<App>) -> Self {
        let mut c = Self::idle(con_id, Instant::now());
        let handle = g.list.toplevels().iter().find(|h| g.list.info(h).is_some_and(|i| i.identifier == ft_ident));
        c.wl = (|| {
            let (handle, sources, copy) = (handle?, g.sources.as_ref()?, g.copy.as_ref()?);
            let source = sources.create_source(handle, qh, Ignore);
            let session = copy.create_session(&source, Options::empty(), qh, Ignore);
            Some(Wl {
                copy: copy.clone(), source, session, restarted: false, size: (0, 0), format: None,
                linux_dmabuf: g.dmabuf.clone(), dmabuf_dev: None, dmabuf_formats: Vec::new(), formats_done: false, done: false,
                frame: None, buf: None, qh: qh.clone(),
            })
        })();
        c.failed = c.wl.is_none();
        c
    }

    /// Whether a frame request was sent and its `ready`/`failed` hasn't come.
    pub fn busy(&self) -> bool {
        self.wl.as_ref().is_some_and(|w| w.frame.is_some())
    }

    pub fn got_frame(&self) -> bool {
        self.got_frame
    }

    pub fn requested_at(&self) -> Option<Instant> {
        self.requested_at
    }

    /// Paced: at most one request per MIN_INTERVAL.
    fn due(&self, now: Instant) -> bool {
        self.requested_at.is_none_or(|t| now >= t + MIN_INTERVAL)
    }

    /// Attaches a pool buffer of the session's size and requests one frame, if the
    /// constraints are known, nothing is in flight or unread, and it is due. True if sent.
    pub fn request(&mut self, pool: &mut Pool, gl: &mut Gl) -> bool {
        let now = Instant::now();
        let ready = self.wl.as_ref().is_some_and(|w| w.done && w.frame.is_none() && w.buf.is_none());
        if self.failed || self.frame_ready || !ready || !self.due(now) {
            return false;
        }
        if self.wl.as_mut().is_some_and(|wl| wl.request(pool, gl)) {
            (self.requested_at, self.waiting_since) = (Some(now), Some(now));
            return true;
        }
        self.fail(pool);
        false
    }

    /// Withdraws the frame in flight (a window that isn't changing never sends `ready`).
    pub fn cancel(&mut self, pool: &mut Pool) {
        if let Some(wl) = &mut self.wl {
            wl.frame.take().inspect(Frame::destroy);
            pool.give(wl.buf.take());
        }
        self.waiting_since = None;
    }

    /// Ends the session, returning its buffer to the pool.
    pub fn stop(mut self, pool: &mut Pool) {
        self.fail(pool);
    }

    /// The newest frame once, else the current status (`Pending` also after a frame).
    pub fn poll(&mut self, now: Instant, pool: &mut Pool, gl: &mut Gl) -> CaptureState {
        let new = std::mem::take(&mut self.frame_ready).then(|| self.wl.as_mut()?.read(pool, gl)).flatten();
        self.status(now, new)
    }

    fn status(&mut self, now: Instant, new: Option<ColorImage>) -> CaptureState {
        self.got_frame |= new.is_some();
        if self.failed {
            CaptureState::Failed
        } else if let Some(img) = new {
            CaptureState::Frame(img)
        } else if !self.got_frame && self.waiting_since.is_some_and(|t| now.duration_since(t) >= TIMEOUT) {
            CaptureState::TimedOut
        } else {
            CaptureState::Pending
        }
    }

    fn fail(&mut self, pool: &mut Pool) {
        self.cancel(pool);
        self.failed = true;
        self.wl = None; // Drop destroys the objects
    }

    fn on_session(&mut self, ev: session::Event, pool: &mut Pool, qh: &QueueHandle<App>) {
        let Some(wl) = self.wl.as_mut() else { return };
        match ev {
            session::Event::BufferSize { width, height } => wl.size = (width, height),
            // sway 1.12 offers only Xbgr8888 for shm.
            session::Event::ShmFormat {
                format: WEnum::Value(f @ (Format::Xrgb8888 | Format::Argb8888 | Format::Xbgr8888 | Format::Abgr8888)),
            } => {
                wl.format.get_or_insert(f);
            }
            session::Event::DmabufDevice { device } => wl.dmabuf_dev = device.try_into().ok().map(u64::from_ne_bytes),
            session::Event::DmabufFormat { format, modifiers } => {
                if std::mem::take(&mut wl.formats_done) {
                    wl.dmabuf_formats.clear();
                }
                let mods = modifiers.as_chunks::<8>().0.iter().map(|m| u64::from_ne_bytes(*m)).collect();
                wl.dmabuf_formats.push((format, mods));
            }
            session::Event::Done => {
                (wl.formats_done, wl.done) = (true, true);
                if wl.frame.is_none() {
                    self.waiting_since = None; // ours to request now
                }
            }
            // Sent e.g. on resize; reopen once, a second stop in a row is final.
            session::Event::Stopped if !wl.restarted => {
                wl.frame.take().inspect(Frame::destroy);
                pool.give(wl.buf.take());
                wl.session.destroy();
                wl.session = wl.copy.create_session(&wl.source, Options::empty(), qh, Ignore);
                (wl.restarted, wl.size, wl.format, wl.dmabuf_dev, wl.done) = (true, (0, 0), None, None, false);
                wl.dmabuf_formats.clear();
                self.waiting_since = Some(Instant::now()); // for the new session's constraints
            }
            session::Event::Stopped => self.fail(pool),
            _ => {}
        }
    }

    /// Counts a failed frame; true once there were MAX_FAILS in a row.
    fn failed_again(&mut self) -> bool {
        self.fails += 1;
        self.fails >= MAX_FAILS
    }

    fn on_frame(&mut self, ev: frame::Event, pool: &mut Pool) {
        if matches!(ev, frame::Event::Failed { .. }) && self.failed_again() {
            return self.fail(pool); // sway keeps failing it (e.g. constraints that never settle)
        }
        let Some(wl) = self.wl.as_mut() else { return };
        match ev {
            frame::Event::Ready => {
                wl.frame.take().inspect(Frame::destroy);
                wl.restarted = false;
                self.fails = 0;
                self.frame_ready = true; // read out in `poll`
                self.waiting_since = None;
            }
            frame::Event::Failed { reason } => {
                wl.frame.take().inspect(Frame::destroy);
                pool.give(wl.buf.take());
                self.waiting_since = None;
                match reason {
                    // The next request allocates for the current constraints (their `done` may
                    // already have come, before this `failed`).
                    WEnum::Value(FailureReason::BufferConstraints) => {}
                    // The session's `stopped` follows, which restarts it.
                    WEnum::Value(FailureReason::Stopped) => {}
                    _ if wl.linux_dmabuf.is_some() => wl.fall_back_to_shm(Some("frame failed")),
                    _ => self.fail(pool),
                }
            }
            _ => {}
        }
    }
}

impl Wl {
    /// Borrows a pool buffer for the current constraints and captures a frame into it:
    /// a dma-buf while that works, else shm.
    fn request(&mut self, pool: &mut Pool, gl: &mut Gl) -> bool {
        let (w @ 1.., h @ 1..) = self.size else { return false };
        if !gl.has_dmabuf() {
            self.linux_dmabuf = None; // Gl::new logged why
        }
        if let Some(dmabuf) = self.linux_dmabuf.clone() {
            match self.dma_key(w, h).and_then(|key| pool.take_dma(key, self.dmabuf_dev.unwrap_or_default(), &dmabuf, gl, &self.qh)) {
                Ok(b) => self.buf = Some(b),
                Err(e) => {
                    // These don't change between windows (device, formats, driver): log the first only.
                    static LOGGED: AtomicBool = AtomicBool::new(false);
                    self.fall_back_to_shm((!LOGGED.swap(true, Ordering::Relaxed)).then_some(&e));
                }
            }
        }
        if self.linux_dmabuf.is_none() {
            let Some(fmt) = self.format else { return false };
            let Some(b) = pool.take_shm((w, h, fmt), gl) else { return false };
            self.buf = Some(b);
        }
        let Some(buf) = &self.buf else { return false };
        let f = self.session.create_frame(&self.qh, Ignore);
        f.attach_buffer(buf.wl_buffer());
        f.damage_buffer(0, 0, w as i32, h as i32);
        f.capture();
        self.frame = Some(f);
        true
    }

    /// The dma-buf to allocate, picking format and modifier from what the session offered.
    fn dma_key(&self, w: u32, h: u32) -> Result<(u32, u32, u32, u64), String> {
        self.dmabuf_dev.ok_or("no dma-buf device offered")?;
        // Opaque formats first: the thumbnail ignores alpha. All four sample the same through EGL.
        let (fourcc, modifier) = [*b"XR24", *b"AR24", *b"XB24", *b"AB24"]
            .map(u32::from_le_bytes)
            .into_iter()
            .find_map(|f| Some((f, pick_modifier(&self.dmabuf_formats.iter().find(|(o, _)| *o == f)?.1, max_width, w)?)))
            .ok_or_else(|| format!("no usable format/modifier for width {w} in {:x?}", self.dmabuf_formats))?;
        Ok((w, h, fourcc, modifier))
    }

    /// Switches this capture to shm for good after a dma-buf failure, logging `reason` if given.
    fn fall_back_to_shm(&mut self, reason: Option<&str>) {
        if let Some(reason) = reason {
            eprintln!("woodhouse: capture: shm fallback: {reason}");
        }
        self.linux_dmabuf = None;
    }

    /// The captured frame at `fit` size; the buffer goes back to the pool.
    fn read(&mut self, pool: &mut Pool, gl: &mut Gl) -> Option<ColorImage> {
        let b = self.buf.take()?;
        let img = match (&b.mem, b.key) {
            (Mem::Dma(_, cb), _) => gl.shrink(cb).inspect_err(|e| self.fall_back_to_shm(Some(e))).ok(),
            (Mem::Shm(buf), Key::Shm(w, h, fmt)) => {
                let px = to_rgba(buf.canvas(pool.slots.as_mut()?)?, fmt);
                // shortcut: CPU copy and downscale on the UI thread (~10 ms for 5K); the dma-buf path avoids it where available.
                Some(downscale(&ColorImage::new([w as usize, h as usize], px)))
            }
            _ => None,
        };
        pool.give(Some(b));
        img
    }
}

/// Pixels of an shm capture. Little-endian: *rgb8888 is B,G,R,A in memory, *bgr8888 is R,G,B,A.
/// Alpha is dropped: window content is opaque.
fn to_rgba(bytes: &[u8], fmt: Format) -> Vec<Color32> {
    let bgr = matches!(fmt, Format::Xbgr8888 | Format::Abgr8888);
    bytes.as_chunks::<4>().0.iter().map(|&[c0, g, c2, _]| if bgr { Color32::from_rgb(c0, g, c2) } else { Color32::from_rgb(c2, g, c0) }).collect()
}

// shortcut: per-modifier size limits measured with RADV on this GPU (Navi10); query
// VkImageFormatProperties2 per modifier to support other GPUs.
fn max_width(modifier: u64) -> Option<u32> {
    Some(if modifier == 0x020000000096bb02 { 2560 } else { 16384 })
}

impl Drop for Wl {
    fn drop(&mut self) {
        if let Some(f) = self.frame.take() {
            f.destroy();
        }
        self.session.destroy();
        self.source.destroy();
        // `buf` went back to the pool first (`Capture::fail`).
    }
}

/// Halves (2x2 average) while still at least twice the `fit` size, then box-filters to it.
pub fn downscale(img: &ColorImage) -> ColorImage {
    let [mut w, mut h] = img.resolution();
    let (nw, nh) = fit(w as u32, h as u32); // from the original size, so halving can't skew it
    let (nw, nh) = (nw as usize, nh as usize);
    if (nw, nh) == (w, h) {
        return img.clone();
    }
    let mut px = img.pixels().to_vec();
    while w >= 2 * nw && h >= 2 * nh {
        let (hw, hh) = (w / 2, h / 2);
        px = (0..hw * hh).map(|i| {
            let (x, y) = (2 * (i % hw), 2 * (i / hw));
            average([px[y * w + x], px[y * w + x + 1], px[(y + 1) * w + x], px[(y + 1) * w + x + 1]].into_iter())
        }).collect();
        (w, h) = (hw, hh);
    }
    let span = |i: usize, from: usize, to: usize| (i * from / to)..((i + 1) * from / to).max(i * from / to + 1);
    let px = (0..nw * nh).map(|i| {
        let (xs, ys) = (span(i % nw, w, nw), span(i / nw, h, nh));
        average(ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| px[y * w + x]))
    }).collect();
    ColorImage::new([nw, nh], px)
}

fn average(px: impl Iterator<Item = Color32>) -> Color32 {
    let (mut sum, mut n) = ([0u32; 4], 0);
    for p in px {
        for (s, c) in sum.iter_mut().zip(p.to_array()) {
            *s += c as u32;
        }
        n += 1;
    }
    let [r, g, b, a] = sum.map(|s| (s / n.max(1)) as u8);
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// The dma-buf modifier for a `width`-wide capture buffer: 64KB_R_X, then LINEAR, each only if
/// sway offered it and it allows that width (the 2-plane DCC modifier stops at 2560).
pub fn pick_modifier(offered: &[u64], max_w_for: impl Fn(u64) -> Option<u32>, width: u32) -> Option<u64> {
    [0x0200000000801b02, 0].into_iter().find(|&m| offered.contains(&m) && max_w_for(m).is_some_and(|max| width <= max))
}

/// User data for capture objects; session and frame events go to the capture that owns them.
pub struct Ignore;

impl Dispatch2<SourceManager, App> for Ignore {
    fn event(&self, _: &mut App, _: &SourceManager, _: <SourceManager as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<Source, App> for Ignore {
    fn event(&self, _: &mut App, _: &Source, _: <Source as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<CopyManager, App> for Ignore {
    fn event(&self, _: &mut App, _: &CopyManager, _: <CopyManager as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<Session, App> for Ignore {
    fn event(&self, app: &mut App, proxy: &Session, ev: session::Event, _: &Connection, qh: &QueueHandle<App>) {
        let owner = app.oneshot.iter_mut().chain(app.live.iter_mut()).find(|c| c.wl.as_ref().is_some_and(|w| &w.session == proxy));
        if let Some(c) = owner {
            c.on_session(ev, &mut app.pool, qh);
        }
    }
}
impl Dispatch2<Frame, App> for Ignore {
    fn event(&self, app: &mut App, proxy: &Frame, ev: frame::Event, _: &Connection, _: &QueueHandle<App>) {
        let owner = app.oneshot.iter_mut().chain(app.live.iter_mut()).find(|c| c.wl.as_ref().is_some_and(|w| w.frame.as_ref() == Some(proxy)));
        if let Some(c) = owner {
            c.on_frame(ev, &mut app.pool);
        }
    }
}
impl Dispatch2<LinuxDmabuf, App> for Ignore {
    fn event(&self, _: &mut App, _: &LinuxDmabuf, _: <LinuxDmabuf as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<Params, App> for Ignore {
    fn event(&self, _: &mut App, _: &Params, _: <Params as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<WlBuffer, App> for Ignore {
    fn event(&self, _: &mut App, _: &WlBuffer, _: <WlBuffer as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

#[cfg(test)]
mod pick {
    use super::pick_modifier;

    const DCC: u64 = 0x020000000096bb02;
    const R_X: u64 = 0x0200000000801b02;
    fn max_w(m: u64) -> Option<u32> {
        Some(if m == DCC { 2560 } else { 16384 })
    }

    #[test]
    fn prefers_64kb_r_x() {
        assert_eq!(pick_modifier(&[0, DCC, R_X], max_w, 800), Some(R_X));
        assert_eq!(pick_modifier(&[DCC, 0], max_w, 800), Some(0));
    }

    #[test]
    fn wide_window_skips_dcc() {
        assert_eq!(pick_modifier(&[DCC, 0], max_w, 5120), Some(0));
    }

    #[test]
    fn nothing_fits_is_none() {
        assert_eq!(pick_modifier(&[DCC], max_w, 5120), None);
        assert_eq!(pick_modifier(&[R_X, 0], max_w, 20000), None);
        assert_eq!(pick_modifier(&[R_X], |_| None, 100), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_width() {
        let img = ColorImage::filled([5120, 1440], Color32::RED);
        let out = downscale(&img);
        assert_eq!(out.resolution(), [420, 118]);
        assert_eq!(out.pixels()[0], Color32::RED);
    }

    #[test]
    fn downscale_to_a_quarter() {
        let out = downscale(&ColorImage::filled([300, 200], Color32::BLUE));
        assert_eq!(out.resolution(), [75, 50]);
        assert_eq!(out.pixels()[0], Color32::BLUE);
        let one = ColorImage::filled([1, 1], Color32::BLUE);
        assert_eq!(downscale(&one), one);
    }

    #[test]
    fn downscale_tall_window() {
        assert_eq!(downscale(&ColorImage::filled([400, 4000], Color32::RED)).resolution(), [100, 1000]);
    }

    #[test]
    fn to_rgba_per_format() {
        let px = [0x11, 0x22, 0x33, 0x44]; // in memory order
        let bgra = Color32::from_rgb(0x33, 0x22, 0x11);
        let rgba = Color32::from_rgb(0x11, 0x22, 0x33);
        assert_eq!(to_rgba(&px, Format::Argb8888), [bgra]);
        assert_eq!(to_rgba(&px, Format::Xrgb8888), [bgra]);
        assert_eq!(to_rgba(&px, Format::Abgr8888), [rgba]);
        assert_eq!(to_rgba(&px, Format::Xbgr8888), [rgba]);
    }

    #[test]
    fn evict_only_what_overflows() {
        assert_eq!(evict_count(&[10, 10, 10], 10, 40), 0);
        assert_eq!(evict_count(&[10, 10, 10], 25, 40), 2);
        assert_eq!(evict_count(&[], 50, 40), 0);
    }

    #[test]
    fn requests_are_paced() {
        let t0 = Instant::now();
        let mut c = Capture::idle(1, t0);
        assert!(c.due(t0));
        c.requested_at = Some(t0);
        assert!(!c.due(t0 + Duration::from_millis(50)), "re-requested before 100 ms");
        assert!(c.due(t0 + MIN_INTERVAL));
    }

    #[test]
    fn repeated_failures_give_up() {
        let mut c = Capture::idle(1, Instant::now());
        assert!(!c.failed_again() && !c.failed_again());
        assert!(c.failed_again(), "third failure in a row is final");
        c.fails = 0; // as a `ready` leaves it
        assert!(!c.failed_again());
    }

    #[test]
    fn timeout_reported() {
        let t0 = Instant::now();
        let mut c = Capture::idle(1, t0);
        assert!(matches!(c.status(t0 + Duration::from_millis(999), None), CaptureState::Pending));
        assert!(matches!(c.status(t0 + Duration::from_millis(1000), None), CaptureState::TimedOut));
        // After a frame, a window that stops changing is just pending.
        c.status(t0, Some(ColorImage::filled([1, 1], Color32::RED)));
        assert!(matches!(c.status(t0 + Duration::from_secs(5), None), CaptureState::Pending));
    }
}
