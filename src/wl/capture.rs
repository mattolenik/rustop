//! Live window thumbnails: foreign toplevel -> capture source -> ext-image-copy-capture
//! session, captured into a dma-buf and downscaled on the GPU (see `Gl::read_thumb`), or else
//! copied into an shm buffer and downscaled on the CPU.

use super::{App, gl::Gl};
use egui::{Color32, ColorImage, load::SizedTexture};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    foreign_toplevel_list::ForeignToplevelList,
    shm::{
        Shm,
        slot::{Buffer, SlotPool},
    },
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Proxy, QueueHandle, WEnum,
    globals::GlobalList,
    protocol::{wl_buffer::WlBuffer, wl_shm::Format},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1 as Params},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 as LinuxDmabuf,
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

/// Largest thumbnail size: 400 wide, and short enough that popup and title fit under the bar.
pub const THUMB_W: u32 = 400;
// shortcut: assumes the single 1440-high output, less bar (48) and title (28); read the output height for other screens.
pub const THUMB_MAX_H: u32 = 1440 - 76;
/// wlroots sends neither `ready` nor `failed` for a window that never drew a buffer.
const TIMEOUT: Duration = Duration::from_millis(1000);
/// Least time between frame requests: still live for a thumbnail, and caps the copy cost.
const MIN_INTERVAL: Duration = Duration::from_millis(100);

pub enum CaptureState {
    Pending,
    /// A new shm frame, already downscaled.
    Frame(ColorImage),
    /// A new dma-buf frame in the popup painter's texture, at its display size.
    Texture(SizedTexture),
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
    /// `None` once this capture fell back to shm.
    linux_dmabuf: Option<LinuxDmabuf>,
    /// The session's dma-buf device (a dev_t) and its formats with their modifiers.
    dmabuf_dev: Option<u64>,
    dmabuf_formats: Vec<(u32, Vec<u64>)>,
    /// A `done` ended the last batch, so the next `dmabuf_format` starts a new list.
    formats_done: bool,
    /// The dma-buf wl_buffer and its size, fourcc and modifier.
    dmabuf: Option<(WlBuffer, (u32, u32, u32, u64))>,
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
            Some(Wl {
                copy: copy.clone(), source, session, restarted: false, size: (0, 0), format: None, pool, buffer: None,
                linux_dmabuf: g.dmabuf.clone(), dmabuf_dev: None, dmabuf_formats: Vec::new(), formats_done: false, dmabuf: None,
                frame: None, requested_at: c.started, qh,
            })
        })();
        c.failed = c.wl.is_none();
        c
    }

    /// The newest frame once, else the current status (`Pending` also after a frame,
    /// while waiting for the window to change). Copies and re-requests frames here, at most
    /// once per draw and every `MIN_INTERVAL`, not at the captured app's commit rate.
    pub fn poll(&mut self, now: Instant, mut gl: Option<&mut Gl>) -> CaptureState {
        let new = std::mem::take(&mut self.frame_ready).then(|| self.wl.as_mut()?.read(gl.as_deref_mut())).flatten();
        if let Some(t) = self.next_request
            && now >= t
        {
            self.next_request = None;
            if self.wl.as_mut().is_some_and(|wl| !wl.request(gl)) {
                self.fail();
            }
        }
        self.got_frame |= new.is_some();
        if self.failed {
            CaptureState::Failed
        } else if let Some(new) = new {
            new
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
            session::Event::DmabufDevice { device } => wl.dmabuf_dev = device.try_into().ok().map(u64::from_ne_bytes),
            session::Event::DmabufFormat { format, modifiers } => {
                if std::mem::take(&mut wl.formats_done) {
                    wl.dmabuf_formats.clear();
                }
                let mods = modifiers.as_chunks::<8>().0.iter().map(|m| u64::from_ne_bytes(*m)).collect();
                wl.dmabuf_formats.push((format, mods));
            }
            session::Event::Done => {
                wl.formats_done = true;
                // Requested in `poll`, which has the GL context a dma-buf needs.
                if wl.frame.is_none() {
                    self.next_request.get_or_insert_with(Instant::now);
                }
            }
            // Sent e.g. on resize; reopen once, a second stop in a row is final.
            session::Event::Stopped if !wl.restarted => {
                wl.frame.take().inspect(Frame::destroy);
                wl.session.destroy();
                wl.session = wl.copy.create_session(&wl.source, Options::empty(), qh, Ignore);
                (wl.restarted, wl.size, wl.format, wl.dmabuf_dev) = (true, (0, 0), None, None);
                wl.dmabuf_formats.clear();
                self.next_request = None; // the new session's `done` requests the next frame
            }
            session::Event::Stopped => self.fail(),
            _ => {}
        }
    }

    fn on_frame(&mut self, proxy: &Frame, ev: frame::Event, gl: Option<&mut Gl>) {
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
                match reason {
                    // `request` reallocates for the current constraints.
                    WEnum::Value(FailureReason::BufferConstraints) => self.next_request = Some(Instant::now()),
                    // The session's `stopped` follows, which restarts it.
                    WEnum::Value(FailureReason::Stopped) => {}
                    _ if wl.dmabuf.is_some() => {
                        wl.fall_back_to_shm(gl, Some("frame failed"));
                        self.next_request = Some(Instant::now());
                    }
                    _ => self.fail(),
                }
            }
            _ => {}
        }
    }
}

impl Wl {
    /// (Re)allocates the buffer for the current constraints and captures a frame into it:
    /// a dma-buf while that works, else shm.
    fn request(&mut self, mut gl: Option<&mut Gl>) -> bool {
        let (w @ 1.., h @ 1..) = self.size else { return false };
        if self.linux_dmabuf.is_some() && !gl.as_deref().is_some_and(Gl::has_dmabuf) {
            self.fall_back_to_shm(gl.as_deref_mut(), None); // Gl::new logged why
        } else if self.linux_dmabuf.is_some()
            && let Err(e) = self.alloc_dmabuf(gl.as_deref_mut(), w, h)
        {
            // These don't change between hovers (device, formats, driver): log the first only.
            static LOGGED: AtomicBool = AtomicBool::new(false);
            self.fall_back_to_shm(gl, (!LOGGED.swap(true, Ordering::Relaxed)).then_some(&e));
        }
        if self.linux_dmabuf.is_none() {
            let Some(fmt) = self.format else { return false };
            if self.buffer.as_ref().is_none_or(|(_, size, f)| (*size, *f) != ((w, h), fmt)) {
                self.buffer = None; // free the old slot first so the pool can reuse it
                let Ok((buf, _)) = self.pool.create_buffer(w as i32, h as i32, w as i32 * 4, fmt) else { return false };
                self.buffer = Some((buf, (w, h), fmt));
            }
        }
        let Some(buf) = self.dmabuf.as_ref().map(|b| &b.0).or(self.buffer.as_ref().map(|b| b.0.wl_buffer())) else { return false };
        let f = self.session.create_frame(&self.qh, Ignore);
        self.requested_at = Instant::now();
        f.attach_buffer(buf);
        f.damage_buffer(0, 0, w as i32, h as i32);
        f.capture();
        self.frame = Some(f);
        true
    }

    /// Makes sure a dma-buf of the current size is attached-ready, picking format and modifier
    /// from what the session offered.
    fn alloc_dmabuf(&mut self, gl: Option<&mut Gl>, w: u32, h: u32) -> Result<(), String> {
        let gl = gl.ok_or("no GL context")?;
        let dev = self.dmabuf_dev.ok_or("no dma-buf device offered")?;
        // Opaque formats first: the thumbnail ignores alpha. All four sample the same through EGL.
        let (fourcc, modifier) = [*b"XR24", *b"AR24", *b"XB24", *b"AB24"]
            .map(u32::from_le_bytes)
            .into_iter()
            .find_map(|f| Some((f, pick_modifier(&self.dmabuf_formats.iter().find(|(o, _)| *o == f)?.1, max_width, w)?)))
            .ok_or_else(|| format!("no usable format/modifier for width {w} in {:x?}", self.dmabuf_formats))?;
        let key = (w, h, fourcc, modifier);
        if self.dmabuf.as_ref().is_some_and(|b| b.1 == key) {
            return Ok(());
        }
        if let Some((b, _)) = self.dmabuf.take() {
            b.destroy();
        }
        let dmabuf = self.linux_dmabuf.as_ref().ok_or("no zwp_linux_dmabuf_v1")?;
        let (fd, stride, offset) = gl.alloc_thumb(dev, w, h, fourcc, modifier)?;
        let params = dmabuf.create_params(&self.qh, Ignore);
        params.add(fd, 0, offset, stride, (modifier >> 32) as u32, modifier as u32);
        let buf = params.create_immed(w as i32, h as i32, fourcc, Flags::empty(), &self.qh, Ignore);
        params.destroy();
        eprintln!("statusbar: capture: dmabuf modifier {modifier:#x} ({w}x{h})");
        self.dmabuf = Some((buf, key));
        Ok(())
    }

    /// Switches this capture to shm for good after a dma-buf failure, logging `reason` if given.
    fn fall_back_to_shm(&mut self, gl: Option<&mut Gl>, reason: Option<&str>) {
        if let Some(reason) = reason {
            eprintln!("statusbar: capture: shm fallback: {reason}");
        }
        self.linux_dmabuf = None;
        if let Some((b, _)) = self.dmabuf.take() {
            b.destroy();
        }
        if let Some(gl) = gl {
            gl.free_thumb();
        }
    }

    /// The captured frame: a texture at display size (dma-buf) or a downscaled image (shm).
    fn read(&mut self, mut gl: Option<&mut Gl>) -> Option<CaptureState> {
        if let Some((_, (w, h, ..))) = self.dmabuf {
            let (tw, th) = thumb_size(w, h);
            return match gl.as_deref_mut().ok_or_else(|| "no GL context".to_owned()).and_then(Gl::read_thumb) {
                Ok(id) => Some(CaptureState::Texture(SizedTexture::new(id, [tw as f32, th as f32]))),
                Err(e) => {
                    self.fall_back_to_shm(gl, Some(&e)); // the paced request that follows uses shm
                    None
                }
            };
        }
        let (buf, (w, h), fmt) = self.buffer.as_ref()?;
        let px = to_rgba(buf.canvas(&mut self.pool)?, *fmt);
        // shortcut: CPU copy and downscale on the UI thread (~10 ms for 5K, at most every MIN_INTERVAL); the dma-buf path avoids it where available.
        Some(CaptureState::Frame(downscale(&ColorImage::new([*w as usize, *h as usize], px))))
    }
}

/// Pixels of an shm capture. Little-endian: *rgb8888 is B,G,R,A in memory, *bgr8888 is R,G,B,A.
/// Alpha is dropped: window content is opaque.
fn to_rgba(bytes: &[u8], fmt: Format) -> Vec<Color32> {
    let bgr = matches!(fmt, Format::Xbgr8888 | Format::Abgr8888);
    bytes.as_chunks::<4>().0.iter().map(|&[c0, g, c2, _]| if bgr { Color32::from_rgb(c0, g, c2) } else { Color32::from_rgb(c2, g, c0) }).collect()
}

/// Display size of a `w`x`h` capture: fit into THUMB_W x THUMB_MAX_H, never enlarged.
pub fn thumb_size(w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (w.max(1) as u64, h.max(1) as u64);
    // Scale by the tighter of the two limits, in integers: min(W/w, H/h) <= 1.
    let (num, den) = if THUMB_W as u64 * h <= THUMB_MAX_H as u64 * w { (THUMB_W as u64, w) } else { (THUMB_MAX_H as u64, h) };
    if num >= den {
        return (w as u32, h as u32);
    }
    (((w * num / den).max(1)) as u32, ((h * num / den).max(1)) as u32)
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
        if let Some((b, _)) = self.dmabuf.take() {
            b.destroy(); // its GL side is freed with the popup (`close_preview`)
        }
        // buffer and pool drop after this, destroying the wl_buffer and unmapping the shm
    }
}

/// Halves (2x2 average) while still at least twice the `thumb_size`, then box-filters to it.
pub fn downscale(img: &ColorImage) -> ColorImage {
    let [mut w, mut h] = img.resolution();
    let (nw, nh) = thumb_size(w as u32, h as u32); // from the original size, so halving can't skew it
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
        if let Some(c) = app.preview.as_mut().and_then(|p| p.capture.as_mut()) {
            c.on_frame(proxy, ev, app.gl.as_mut());
            app.dirty = true;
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
        assert_eq!(out.resolution(), [400, 112]);
        assert_eq!(out.pixels()[0], Color32::RED);
    }

    #[test]
    fn downscale_small_untouched() {
        let img = ColorImage::filled([300, 200], Color32::BLUE);
        assert_eq!(downscale(&img), img);
    }

    #[test]
    fn downscale_clamps_height() {
        assert_eq!(thumb_size(400, 4000), (136, 1364));
        assert_eq!(downscale(&ColorImage::filled([300, 2728], Color32::RED)).resolution(), [150, 1364]);
        assert_eq!(thumb_size(5120, 1440), (400, 112));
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
    fn poll_paces_frame_requests() {
        let t0 = Instant::now();
        let mut c = Capture::idle(t0);
        c.next_request = Some(t0 + MIN_INTERVAL); // as left by a `ready` for a request at t0
        assert!(matches!(c.poll(t0 + Duration::from_millis(50), None), CaptureState::Pending));
        assert_eq!(c.next_request, Some(t0 + MIN_INTERVAL), "re-requested before 100 ms");
        assert_eq!(c.wake(t0 + Duration::from_millis(50)), Some(Duration::from_millis(50)));
        c.poll(t0 + MIN_INTERVAL, None);
        assert_eq!(c.next_request, None, "not re-requested at 100 ms");
    }

    #[test]
    fn timeout_reported() {
        let t0 = Instant::now();
        let mut c = Capture::idle(t0);
        assert!(matches!(c.poll(t0 + Duration::from_millis(999), None), CaptureState::Pending));
        assert!(matches!(c.poll(t0 + Duration::from_millis(1000), None), CaptureState::TimedOut));
    }
}
