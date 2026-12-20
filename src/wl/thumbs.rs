//! Thumbnail orchestration: hidden one-shot captures into the cache, live captures while a
//! view is shown, and the textures the views draw from.

use super::{App, capture::{Capture, CaptureState}};
use crate::daemon::View;
use crate::ui;
use egui::{ColorImage, TextureOptions};
use smithay_client_toolkit::{
    foreign_toplevel_list::{ForeignToplevelList, ForeignToplevelListHandler},
    reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
    shm::{Shm, ShmHandler},
};
use std::time::{Duration, Instant};
use wayland_client::{Connection, QueueHandle};

/// How long a live frame request may wait for its window to change before the next tile's turn.
const LIVE_WAIT: Duration = Duration::from_millis(100);
/// How often captures are looked at while any is open (timeouts, paced requests, live waits).
const TICK: Duration = Duration::from_millis(50);

impl App {
    /// Advances the captures; returns when to look again (`None`: none open, nothing to do).
    pub(super) fn pump_thumbs(&mut self) -> Option<Duration> {
        let now = Instant::now();
        if self.daemon.view() == View::Hidden {
            self.pump_oneshot(now);
        } else {
            self.pump_live(now);
        }
        (self.oneshot.is_some() || !self.live.is_empty()).then_some(TICK)
    }

    /// Hidden: one window at a time from the one-shot queue, one frame each, into the cache.
    fn pump_oneshot(&mut self, now: Instant) {
        loop {
            let Some(c) = &mut self.oneshot else {
                let Some(con) = self.daemon.sched_mut().next_oneshot() else {
                    return self.pool.clear(&mut self.gl);
                };
                self.oneshot = self.start(con);
                if self.oneshot.is_none() {
                    self.daemon.sched_mut().defer(con);
                }
                continue;
            };
            let con = c.con_id;
            match c.poll(now, &mut self.pool, &mut self.gl) {
                CaptureState::Pending => {
                    c.request(&mut self.pool, &mut self.gl);
                    return;
                }
                CaptureState::Frame(img) => self.store(con, img, now),
                CaptureState::Failed | CaptureState::TimedOut => {}
            }
            if let Some(c) = self.oneshot.take() {
                c.stop(&mut self.pool);
            }
        }
    }

    /// Shown: a session per visible window, frames requested one at a time, round robin.
    fn pump_live(&mut self, now: Instant) {
        let (visible, selected) = self.visible_thumbs();
        let pool = &mut self.pool;
        let mut frames = Vec::new();
        let live = std::mem::take(&mut self.live);
        for mut c in live {
            let state = if visible.contains(&c.con_id) { c.poll(now, pool, &mut self.gl) } else { CaptureState::Failed };
            match state {
                CaptureState::Pending => self.live.push(c),
                CaptureState::Frame(img) => {
                    frames.push((c.con_id, img));
                    self.live.push(c);
                }
                CaptureState::Failed | CaptureState::TimedOut => {
                    if visible.contains(&c.con_id) {
                        self.dead.insert(c.con_id); // the icon stays, until the next show
                    }
                    c.stop(pool);
                }
            }
        }
        for (con, img) in frames {
            self.store(con, img, now);
        }
        for &con in &visible {
            if !self.dead.contains(&con) && !self.live.iter().any(|c| c.con_id == con) {
                match self.start(con) {
                    Some(c) => self.live.push(c),
                    None => _ = self.dead.insert(con),
                }
            }
        }
        if let Some(c) = self.live.iter_mut().find(|c| c.busy()) {
            // A window that isn't changing sends no frame: give the next tile its turn.
            if !c.got_frame() || c.requested_at().is_none_or(|t| now.duration_since(t) < LIVE_WAIT) {
                return;
            }
            c.cancel(&mut self.pool);
            self.daemon.sched_mut().unchanged(c.con_id, now);
        }
        for _ in 0..visible.len() {
            let Some(con) = self.daemon.sched_mut().next_live(&visible, selected, now) else { return };
            if let Some(c) = self.live.iter_mut().find(|c| c.con_id == con)
                && c.request(&mut self.pool, &mut self.gl)
            {
                return;
            }
        }
    }

    /// The windows the shown view draws thumbnails of, and the selected one.
    fn visible_thumbs(&self) -> (Vec<i64>, Option<i64>) {
        match self.daemon.switcher() {
            Some(s) => {
                let shown = self.size.map_or(0..s.order.len(), |size| ui::tiles_shown(s.order.len(), s.sel, size));
                (s.order[shown].to_vec(), s.order.get(s.sel).copied())
            }
            None => {
                let con = self.daemon.preview_con();
                (con.into_iter().collect(), con)
            }
        }
    }

    /// A capture of window `con` (`None`: no foreign toplevel for it, or not listed yet).
    fn start(&self, con: i64) -> Option<Capture> {
        let w = self.daemon.snapshot().wins.iter().find(|w| w.con_id == con)?;
        let ident = w.ft_ident.as_deref().filter(|i| self.captures.knows(i))?;
        Some(Capture::start(ident, con, &self.captures, &self.qh))
    }

    /// Caches a new thumbnail, and updates its texture while shown.
    fn store(&mut self, con: i64, img: ColorImage, now: Instant) {
        if !self.daemon.snapshot().wins.iter().any(|w| w.con_id == con) {
            return; // closed while capturing
        }
        self.daemon.sched_mut().captured(con, now);
        match self.thumbs.get_mut(&con) {
            Some(t) => t.set(img.clone(), TextureOptions::LINEAR),
            None if self.daemon.view() != View::Hidden => {
                self.thumbs.insert(con, self.ctx.load_texture(format!("thumb:{con}"), img.clone(), TextureOptions::LINEAR));
            }
            None => {}
        }
        self.cache.insert(con, img);
        self.dirty = true;
    }

    /// On show: a running one-shot goes back in the queue.
    pub(super) fn show_thumbs(&mut self) {
        self.pool.shown = true;
        if let Some(c) = self.oneshot.take() {
            self.daemon.sched_mut().seed(&[c.con_id]);
            c.stop(&mut self.pool);
        }
    }

    /// Uploads textures for the visible windows' cached thumbnails that have none yet; whether it did.
    pub(super) fn ensure_textures(&mut self) -> bool {
        let mut up = false;
        for con in self.visible_thumbs().0 {
            if let (false, Some(img)) = (self.thumbs.contains_key(&con), self.cache.get(&con)) {
                self.thumbs.insert(con, self.ctx.load_texture(format!("thumb:{con}"), img.clone(), TextureOptions::LINEAR));
                up = true;
            }
        }
        up
    }

    /// On hide (after the GL surface is gone): stops live sessions, frees buffers and textures.
    pub(super) fn hide_thumbs(&mut self) {
        for c in self.live.drain(..) {
            c.stop(&mut self.pool);
        }
        self.dead.clear();
        self.pool.shown = false;
        self.pool.clear(&mut self.gl);
        self.thumbs.clear();
        // No paint comes while hidden: hand egui's texture frees to GL now.
        let mut delta = self.ctx.tex_manager().write().take_delta();
        let _ = self.gl.paint([1, 1], 1.0, &[], &mut delta);
    }

    /// Drops the thumbnails of windows that closed.
    pub(super) fn prune_thumbs(&mut self) {
        let wins = &self.daemon.snapshot().wins;
        let open = |c: &i64| wins.iter().any(|w| w.con_id == *c);
        self.cache.retain(|c, _| open(c));
        self.thumbs.retain(|c, _| open(c));
    }
}

impl ForeignToplevelListHandler for App {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelList {
        &mut self.captures.list
    }
    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: ExtForeignToplevelHandleV1) {}
    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: ExtForeignToplevelHandleV1) {}
    // A closed window's session gets `stopped`, twice, which ends its capture.
    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: ExtForeignToplevelHandleV1) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.pool.shm
    }
}
