//! Live window thumbnails: foreign toplevel -> capture source -> ext-image-copy-capture
//! session, copied into an shm buffer and downscaled on the CPU.

use super::App;
use egui::{Color32, ColorImage};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    foreign_toplevel_list::ForeignToplevelList,
    shm::{
        Shm,
        slot::{Buffer, SlotPool},
    },
};
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Proxy, QueueHandle, WEnum,
    globals::GlobalList,
    protocol::wl_shm::Format,
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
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

/// Width the thumbnail is scaled down to.
pub const THUMB_W: u32 = 400;
/// wlroots sends neither `ready` nor `failed` for a window that never drew a buffer.
const TIMEOUT: Duration = Duration::from_millis(1000);
/// Least time between frame requests: still live for a thumbnail, and caps the copy cost.
const MIN_INTERVAL: Duration = Duration::from_millis(100);

pub enum CaptureState {
    Pending,
    Frame(ColorImage),
    Failed,
    TimedOut,
}

/// The globals a capture needs; any may be missing on another compositor.
pub struct Globals {
    pub list: ForeignToplevelList,
    sources: Option<SourceManager>,
    copy: Option<CopyManager>,
}

impl Globals {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Self {
        Self {
            list: ForeignToplevelList::new(globals, qh),
            sources: globals.bind(qh, 1..=1, Ignore).ok(),
            copy: globals.bind(qh, 1..=1, Ignore).ok(),
        }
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
    pool: SlotPool,
    buffer: Option<(Buffer, (u32, u32), Format)>,
    frame: Option<Frame>,
    requested_at: Instant,
    qh: QueueHandle<App>,
}

pub struct Capture {
    started: Instant,
    got_frame: bool,
    failed: bool,
    /// A frame landed in the buffer and hasn't been copied out yet.
    frame_ready: bool,
    /// When to request the next frame (`None` while one is in flight or none is wanted).
    next_request: Option<Instant>,
    /// The captured toplevel, to match its `closed` event.
    pub handle: Option<ExtForeignToplevelHandleV1>,
    wl: Option<Wl>,
}

impl Capture {
    fn idle(started: Instant) -> Self {
        Self { started, got_frame: false, failed: false, frame_ready: false, next_request: None, handle: None, wl: None }
    }

    /// Starts capturing the toplevel whose identifier is `ft_ident`; `Failed` if it can't.
    pub fn start(ft_ident: &str, g: &Globals, shm: &Shm, qh: &QueueHandle<App>) -> Self {
        let mut c = Self::idle(Instant::now());
        c.handle = g.list.toplevels().iter().find(|h| g.list.info(h).is_some_and(|i| i.identifier == ft_ident)).cloned();
        c.wl = (|| {
            let (handle, sources, copy) = (c.handle.as_ref()?, g.sources.as_ref()?, g.copy.as_ref()?);
            let pool = SlotPool::new(4096, shm).ok()?;
            let source = sources.create_source(handle, qh, Ignore);
            let session = copy.create_session(&source, Options::empty(), qh, Ignore);
            let qh = qh.clone();
            Some(Wl { copy: copy.clone(), source, session, restarted: false, size: (0, 0), format: None, pool, buffer: None, frame: None, requested_at: c.started, qh })
        })();
        c.failed = c.wl.is_none();
        c
    }

    /// The newest frame once, else the current status (`Pending` also after a frame,
    /// while waiting for the window to change). Copies and re-requests frames here, at most
    /// once per draw and every `MIN_INTERVAL`, not at the captured app's commit rate.
    pub fn poll(&mut self, now: Instant) -> CaptureState {
        let img = std::mem::take(&mut self.frame_ready).then(|| self.wl.as_mut()?.read()).flatten();
        if let Some(t) = self.next_request
            && now >= t
        {
            self.next_request = None;
            if self.wl.as_mut().is_some_and(|wl| !wl.request()) {
                self.fail();
            }
        }
        if let Some(img) = img {
            self.got_frame = true;
            self.failed = false;
            CaptureState::Frame(img)
        } else if self.failed {
            CaptureState::Failed
        } else if !self.got_frame && now.duration_since(self.started) >= TIMEOUT {
            CaptureState::TimedOut
        } else {
            CaptureState::Pending
        }
    }

    /// Time until `poll` has a frame request to send, if one is waiting.
    pub fn wake(&self, now: Instant) -> Option<Duration> {
        self.next_request.map(|t| t.saturating_duration_since(now))
    }

    fn fail(&mut self) {
        self.failed = true;
        self.wl = None; // Drop destroys the objects
    }

    fn on_session(&mut self, proxy: &Session, ev: session::Event, qh: &QueueHandle<App>) {
        let Some(wl) = self.wl.as_mut().filter(|w| &w.session == proxy) else { return };
        match ev {
            session::Event::BufferSize { width, height } => wl.size = (width, height),
            // sway 1.12 offers only Xbgr8888 for shm.
            session::Event::ShmFormat {
                format: WEnum::Value(f @ (Format::Xrgb8888 | Format::Argb8888 | Format::Xbgr8888 | Format::Abgr8888)),
            } => {
                wl.format.get_or_insert(f);
            }
            session::Event::Done => {
                if wl.frame.is_none() && self.next_request.is_none() && !wl.request() {
                    self.fail();
                }
            }
            // Sent e.g. on resize; reopen once, a second stop in a row is final.
            session::Event::Stopped if !wl.restarted => {
                wl.frame.take().inspect(Frame::destroy);
                wl.session.destroy();
                wl.session = wl.copy.create_session(&wl.source, Options::empty(), qh, Ignore);
                (wl.restarted, wl.size, wl.format) = (true, (0, 0), None);
                self.next_request = None; // the new session's `done` requests the next frame
            }
            session::Event::Stopped => self.fail(),
            _ => {}
        }
    }

    fn on_frame(&mut self, proxy: &Frame, ev: frame::Event) {
        let Some(wl) = self.wl.as_mut().filter(|w| w.frame.as_ref() == Some(proxy)) else { return };
        match ev {
            frame::Event::Ready => {
                proxy.destroy();
                wl.frame = None;
                wl.restarted = false;
                // Copied out in `poll`; the next request waits for it too.
                self.frame_ready = true;
                self.next_request = Some(wl.requested_at + MIN_INTERVAL);
            }
            frame::Event::Failed { reason } => {
                proxy.destroy();
                wl.frame = None;
                // New constraints follow with a `done`, which requests the next frame.
                if reason != WEnum::Value(FailureReason::BufferConstraints) {
                    self.failed = true;
                }
            }
            _ => {}
        }
    }
}

impl Wl {
    /// (Re)allocates the buffer for the current constraints and captures a frame into it.
    fn request(&mut self) -> bool {
        let (Some(fmt), (w @ 1.., h @ 1..)) = (self.format, self.size) else { return false };
        if self.buffer.as_ref().is_none_or(|(_, size, f)| (*size, *f) != ((w, h), fmt)) {
            self.buffer = None; // free the old slot first so the pool can reuse it
            let Ok((buf, _)) = self.pool.create_buffer(w as i32, h as i32, w as i32 * 4, fmt) else { return false };
            self.buffer = Some((buf, (w, h), fmt));
        }
        let Some((buf, ..)) = &self.buffer else { return false };
        let f = self.session.create_frame(&self.qh, Ignore);
        self.requested_at = Instant::now();
        f.attach_buffer(buf.wl_buffer());
        f.damage_buffer(0, 0, w as i32, h as i32);
        f.capture();
        self.frame = Some(f);
        true
    }

    /// The captured frame, scaled to the thumbnail width.
    fn read(&mut self) -> Option<ColorImage> {
        let (buf, (w, h), fmt) = self.buffer.as_ref()?;
        let bytes = buf.canvas(&mut self.pool)?;
        // Little-endian: *rgb8888 is B,G,R,A in memory, *bgr8888 is R,G,B,A.
        // Alpha is dropped: window content is opaque.
        let bgr = matches!(fmt, Format::Xbgr8888 | Format::Abgr8888);
        let px = bytes.as_chunks::<4>().0.iter().map(|&[c0, g, c2, _]| if bgr { Color32::from_rgb(c0, g, c2) } else { Color32::from_rgb(c2, g, c0) }).collect();
        // shortcut: CPU copy and downscale on the UI thread (~10 ms for 5K, at most every MIN_INTERVAL); move to dma-buf + GPU downscale if that shows up.
        Some(downscale(&ColorImage::new([*w as usize, *h as usize], px), THUMB_W))
    }
}

impl Drop for Wl {
    fn drop(&mut self) {
        if let Some(f) = self.frame.take() {
            f.destroy();
        }
        self.session.destroy();
        self.source.destroy();
        // buffer and pool drop after this, destroying the wl_buffer and unmapping the shm
    }
}

/// Halves (2x2 average) while still at least twice `max_w`, then box-filters to `max_w`.
pub fn downscale(img: &ColorImage, max_w: u32) -> ColorImage {
    let max_w = max_w as usize;
    let [mut w, mut h] = img.resolution();
    if w <= max_w {
        return img.clone();
    }
    let (nw, nh) = (max_w, (h * max_w / w).max(1)); // from the original size, so halving can't skew it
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

/// User data for capture objects; events are routed to the open preview's `Capture`.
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
        if let Some(c) = app.capture() {
            c.on_session(proxy, ev, qh);
            app.dirty = true;
        }
    }
}
impl Dispatch2<Frame, App> for Ignore {
    fn event(&self, app: &mut App, proxy: &Frame, ev: frame::Event, _: &Connection, _: &QueueHandle<App>) {
        if let Some(c) = app.capture() {
            c.on_frame(proxy, ev);
            app.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_width() {
        let img = ColorImage::filled([5120, 1440], Color32::RED);
        let out = downscale(&img, 400);
        assert_eq!(out.resolution(), [400, 112]);
        assert_eq!(out.pixels()[0], Color32::RED);
    }

    #[test]
    fn downscale_small_untouched() {
        let img = ColorImage::filled([300, 200], Color32::BLUE);
        assert_eq!(downscale(&img, 400), img);
    }

    #[test]
    fn poll_paces_frame_requests() {
        let t0 = Instant::now();
        let mut c = Capture::idle(t0);
        c.next_request = Some(t0 + MIN_INTERVAL); // as left by a `ready` for a request at t0
        assert!(matches!(c.poll(t0 + Duration::from_millis(50)), CaptureState::Pending));
        assert_eq!(c.next_request, Some(t0 + MIN_INTERVAL), "re-requested before 100 ms");
        assert_eq!(c.wake(t0 + Duration::from_millis(50)), Some(Duration::from_millis(50)));
        c.poll(t0 + MIN_INTERVAL);
        assert_eq!(c.next_request, None, "not re-requested at 100 ms");
    }

    #[test]
    fn timeout_reported() {
        let t0 = Instant::now();
        let mut c = Capture::idle(t0);
        assert!(matches!(c.poll(t0 + Duration::from_millis(999)), CaptureState::Pending));
        assert!(matches!(c.poll(t0 + Duration::from_millis(1000)), CaptureState::TimedOut));
    }
}
