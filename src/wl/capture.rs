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
}

pub struct Capture {
    started: Instant,
    got_frame: bool,
    failed: bool,
    ready: Option<ColorImage>,
    /// The captured toplevel, to match its `closed` event.
    pub handle: Option<ExtForeignToplevelHandleV1>,
    wl: Option<Wl>,
}

impl Capture {
    fn idle(started: Instant) -> Self {
        Self { started, got_frame: false, failed: false, ready: None, handle: None, wl: None }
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
            Some(Wl { copy: copy.clone(), source, session, restarted: false, size: (0, 0), format: None, pool, buffer: None, frame: None })
        })();
        c.failed = c.wl.is_none();
        c
    }

    /// The newest frame once, else the current status (`Pending` also after a frame,
    /// while waiting for the window to change).
    pub fn poll(&mut self, now: Instant) -> CaptureState {
        if let Some(img) = self.ready.take() {
            CaptureState::Frame(img)
        } else if self.failed {
            CaptureState::Failed
        } else if !self.got_frame && now.duration_since(self.started) >= TIMEOUT {
            CaptureState::TimedOut
        } else {
            CaptureState::Pending
        }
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
                if wl.frame.is_none() && !wl.request(qh) {
                    self.fail();
                }
            }
            // Sent e.g. on resize; reopen once, a second stop in a row is final.
            session::Event::Stopped if !wl.restarted => {
                wl.frame.take().inspect(Frame::destroy);
                wl.session.destroy();
                wl.session = wl.copy.create_session(&wl.source, Options::empty(), qh, Ignore);
                (wl.restarted, wl.size, wl.format) = (true, (0, 0), None);
            }
            session::Event::Stopped => self.fail(),
            _ => {}
        }
    }

    fn on_frame(&mut self, proxy: &Frame, ev: frame::Event, qh: &QueueHandle<App>) {
        let Some(wl) = self.wl.as_mut().filter(|w| w.frame.as_ref() == Some(proxy)) else { return };
        match ev {
            frame::Event::Ready => {
                proxy.destroy();
                wl.frame = None;
                wl.restarted = false;
                if let Some((buf, (w, h), fmt)) = &wl.buffer
                    && let Some(bytes) = buf.canvas(&mut wl.pool)
                {
                    // Little-endian: *rgb8888 is B,G,R,A in memory, *bgr8888 is R,G,B,A.
                    // Alpha is dropped: window content is opaque.
                    let bgr = matches!(fmt, Format::Xbgr8888 | Format::Abgr8888);
                    let px = bytes.as_chunks::<4>().0.iter().map(|&[c0, g, c2, _]| if bgr { Color32::from_rgb(c0, g, c2) } else { Color32::from_rgb(c2, g, c0) }).collect();
                    self.ready = Some(downscale(&ColorImage::new([*w as usize, *h as usize], px), THUMB_W));
                    self.got_frame = true;
                    self.failed = false;
                }
                // shortcut: copies every frame on the UI thread (~10 ms for 5K); throttle or move to dma-buf + GPU downscale if a fast-updating window makes hovering costly.
                if !wl.request(qh) {
                    self.fail();
                }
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
    fn request(&mut self, qh: &QueueHandle<App>) -> bool {
        let (Some(fmt), (w @ 1.., h @ 1..)) = (self.format, self.size) else { return false };
        if self.buffer.as_ref().is_none_or(|(_, size, f)| (*size, *f) != ((w, h), fmt)) {
            self.buffer = None; // free the old slot first so the pool can reuse it
            let Ok((buf, _)) = self.pool.create_buffer(w as i32, h as i32, w as i32 * 4, fmt) else { return false };
            self.buffer = Some((buf, (w, h), fmt));
        }
        let Some((buf, ..)) = &self.buffer else { return false };
        let f = self.session.create_frame(qh, Ignore);
        f.attach_buffer(buf.wl_buffer());
        f.damage_buffer(0, 0, w as i32, h as i32);
        f.capture();
        self.frame = Some(f);
        true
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
    fn event(&self, app: &mut App, proxy: &Frame, ev: frame::Event, _: &Connection, qh: &QueueHandle<App>) {
        if let Some(c) = app.capture() {
            c.on_frame(proxy, ev, qh);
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
    fn timeout_reported() {
        let t0 = Instant::now();
        let mut c = Capture::idle(t0);
        assert!(matches!(c.poll(t0 + Duration::from_millis(999)), CaptureState::Pending));
        assert!(matches!(c.poll(t0 + Duration::from_millis(1000)), CaptureState::TimedOut));
    }
}
