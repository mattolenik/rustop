//! The panel window.
use crate::sunsetr::{self, Mode, State};
use crate::worker::{self, Cmd, Msg, Worker};
use crate::sway_focus;
use eframe::egui::{self, Align, Button, Layout, RichText, Slider, Ui, vec2};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const SUN: &str = "\u{f00e0}";
const MOON: &str = "\u{f0594}";

pub const WIDTH: f32 = 380.0;
/// Window height before the first frame is measured, and the bounds it is fitted within.
pub const START_HEIGHT: f32 = 230.0;
const MIN_HEIGHT: f32 = 120.0;
const MAX_HEIGHT: f32 = 400.0;
const MARGIN: f32 = 12.0;
/// How long a released slider keeps showing what the user set while the monitor has not confirmed it.
const HOLD: Duration = Duration::from_secs(2);
/// Longest the closing window waits for queued work: a healthy DDC write and read-back fit well inside.
const EXIT_FLUSH: Duration = Duration::from_secs(3);

/// Window height that fits `content`, or None when within 1 px of `last`.
fn fit_height(content: f32, last: f32) -> Option<f32> {
    let h = (content + 2.0 * MARGIN).clamp(MIN_HEIGHT, MAX_HEIGHT).ceil();
    ((h - last).abs() > 1.0).then_some(h)
}

/// The height to request now, given the fitted one (`want`, None when the window fits): each
/// target is asked for at most three times. One request can be dropped (see `ui`), and a window
/// that cannot take the size (tiled) must not be asked every frame, since asking repaints.
fn refit(want: Option<f32>, asked: &mut (f32, u8)) -> Option<f32> {
    let h = want?;
    if asked.0 != h {
        *asked = (h, 0);
    }
    (asked.1 < 3).then(|| {
        asked.1 += 1;
        h
    })
}

/// The value a slider shows: the worker's (`confirmed`), or what the user just set (`pending`,
/// with when) while it is dragged or still on its way to the monitor.
fn shown(confirmed: Option<u32>, pending: Option<(u32, Instant)>, dragging: bool, now: Instant) -> Option<u32> {
    let c = confirmed?;
    match pending {
        Some((v, at)) if dragging || (v != c && now.duration_since(at) < HOLD) => Some(v),
        _ => Some(c),
    }
}

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    worker: Worker,
    /// Backlight percent last read back, what the user set and when, and whether the slider is held.
    brightness: Option<u32>,
    brightness_set: Option<(u32, Instant)>,
    brightness_held: bool,
    brightness_error: Option<String>,
    /// Kelvin; the user's value counts at once, sunsetr sends no confirmation.
    warmth: Option<u32>,
    /// None: no word yet. Some(None): sunsetr is not reachable.
    night: Option<Option<State>>,
    night_error: Option<String>,
    pause: bool,
    /// The last height requested from the compositor and how often.
    asked: (f32, u8),
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let worker = worker::spawn(cc.egui_ctx.clone());
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            worker,
            brightness: None,
            brightness_set: None,
            brightness_held: false,
            brightness_error: None,
            warmth: None,
            night: None,
            night_error: None,
            pause: false,
            asked: (0.0, 0),
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            if sway_focus::closes_on_blur(click_to_focus, false, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }

    fn drain(&mut self) {
        while let Ok(m) = self.worker.rx.try_recv() {
            match m {
                Msg::Brightness(Ok(p)) => self.brightness = Some(p),
                Msg::Brightness(Err(e)) => {
                    // The write failed: show the last value read, not the one asked for.
                    self.brightness_set = None;
                    self.brightness_error = Some(e);
                }
                Msg::Night(s) => {
                    if s.is_some() {
                        self.night_error = None;
                    }
                    self.night = Some(s);
                }
                Msg::Warmth(k) => self.warmth = Some(k),
                Msg::Pause(on) => self.pause = on,
                Msg::Error(e) => self.night_error = Some(e),
            }
        }
    }

    fn send(&mut self, cmd: Cmd) {
        if !matches!(cmd, Cmd::Brightness(_)) {
            self.night_error = None; // a new try: the old failure no longer describes the screen
        }
        self.worker.send(cmd);
    }

    fn draw(&mut self, ui: &mut Ui) {
        let t = rustop_common::cur();
        let now = Instant::now();
        let level = shown(self.brightness, self.brightness_set, self.brightness_held, now);
        title(ui, SUN, "Brightness", &level.map_or("--".into(), |v| format!("{v}%")));
        let mut v = level.unwrap_or(0);
        ui.spacing_mut().slider_width = ui.available_width();
        let r = ui.add_enabled(level.is_some(), Slider::new(&mut v, 0..=100).show_value(false));
        if r.changed() {
            self.brightness_set = Some((v, now));
            self.brightness_error = None;
            self.send(Cmd::Brightness(v));
        }
        if self.brightness_held && !r.dragged() {
            // Released: come back when the hold ends, in case the monitor settled elsewhere.
            ui.ctx().request_repaint_after(HOLD);
        }
        self.brightness_held = r.dragged();
        if let Some(e) = &self.brightness_error {
            ui.label(RichText::new(e).color(t.error));
        }

        ui.add_space(10.0);
        title(ui, MOON, "Night light", "");
        if self.night == Some(None) {
            ui.label(RichText::new("sunsetr is not running").color(t.dim));
        } else {
            let state = self.night.clone().flatten();
            let lit = state.as_ref().and_then(|s| sunsetr::mode(&s.preset));
            ui.horizontal(|ui| {
                for (label, m) in [("Auto", Mode::Auto), ("On", Mode::On), ("Off", Mode::Off)] {
                    let on = lit == Some(m);
                    let b = Button::new(label).selected(on).min_size(vec2(64.0, 0.0));
                    if ui.add_enabled(state.is_some(), b).clicked() && !on {
                        self.send(Cmd::Mode(m));
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Warmth");
                let mut k = self.warmth.unwrap_or(3300);
                ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(40.0);
                // Reversed range: warmer (fewer kelvin) to the right.
                let (cool, warm) = (*sunsetr::WARMTH.end(), *sunsetr::WARMTH.start());
                let slider = Slider::new(&mut k, cool..=warm).step_by(100.0).show_value(false);
                if ui.add_enabled(state.is_some() && self.warmth.is_some(), slider).changed() {
                    self.warmth = Some(k);
                    self.send(Cmd::Warmth(k));
                }
                ui.label(format!("{k} K"));
            });
            let status = state.as_ref().map(sunsetr::status_line).unwrap_or_default();
            ui.label(RichText::new(status).color(t.dim));
        }
        if let Some(e) = &self.night_error {
            ui.label(RichText::new(e).color(t.error));
        }
        let mut pause = self.pause;
        if ui.checkbox(&mut pause, "Off while an app is fullscreen").changed() {
            self.pause = pause;
            self.send(Cmd::Pause(pause));
        }
    }
}

/// A section's first row: glyph, name, and a value at the right edge.
fn title(ui: &mut Ui, glyph: &str, name: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).size(18.0));
        ui.add_space(2.0);
        ui.label(RichText::new(name).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(value));
    });
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        self.drain();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        // Closed right after a drag: the last value must still reach the monitor. The bar reads
        // the monitor when this window goes away, which is after this returns.
        self.worker.finish(EXIT_FLUSH);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        let content = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN))
            .show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.draw(ui)).content_size.y)
            .inner;
        if std::env::var_os("BRIGHTNESS_PANEL_TIMING").is_some() {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| eprintln!("brightness-panel: first frame"));
        }
        // Measured against the real window: a request made on the first frame, before the
        // compositor has configured the window, is dropped.
        if let Some(h) = refit(fit_height(content, ui.ctx().content_rect().height()), &mut self.asked) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(WIDTH, h)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slider shows what the user set until the worker confirms a value, then follows the worker.
    #[test]
    fn slider_value_rules() {
        let t = Instant::now();
        let just = Some((60, t));
        assert_eq!(shown(Some(40), None, false, t), Some(40)); // worker value
        assert_eq!(shown(Some(40), just, true, t), Some(60)); // being dragged
        assert_eq!(shown(Some(40), just, false, t), Some(60)); // released, not yet confirmed
        assert_eq!(shown(None, None, false, t), None); // nothing read yet: slider disabled
        assert_eq!(shown(None, just, false, t), None);
        assert_eq!(shown(Some(60), just, false, t), Some(60)); // confirmed
        // The monitor settled on another value: stop insisting after the hold.
        assert_eq!(shown(Some(58), just, false, t + HOLD), Some(58));
        assert_eq!(shown(Some(58), just, true, t + HOLD), Some(60)); // but never under the hand
    }

    #[test]
    fn refit_gives_up_on_a_refused_height() {
        let mut asked = (0.0, 0);
        for _ in 0..3 {
            assert_eq!(refit(Some(206.0), &mut asked), Some(206.0));
        }
        assert_eq!(refit(Some(206.0), &mut asked), None); // refused (a tiled window): stop asking, stop repainting
        assert_eq!(refit(Some(156.0), &mut asked), Some(156.0)); // the content changed: ask again
        assert_eq!(refit(None, &mut asked), None); // it fits
    }

    #[test]
    fn fits_height_with_deadband() {
        assert_eq!(fit_height(200.0, 230.0), Some(224.0));
        assert_eq!(fit_height(200.0, 224.5), None);
    }
}
