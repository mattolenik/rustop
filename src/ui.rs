use crate::bt::{self, Snapshot, Tone};
use crate::{sway_focus, theme, worker};
use eframe::egui::{self, Label, RichText};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const MARGIN: f32 = 12.0;
const GAP: f32 = 6.0;
const HEADER: f32 = 28.0;
/// Room for a status line wrapped to two lines.
const STATUS: f32 = 40.0;
pub const WIDTH: f32 = 380.0;
/// Header and status; the sway rule sizes the window the same.
pub const HEIGHT: f32 = 2.0 * MARGIN + HEADER + STATUS + GAP;

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    tx: Sender<()>,
    rx: Receiver<Snapshot>,
    /// The last state read; None until the worker's first reply.
    snap: Option<Snapshot>,
    last_refresh: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        cc.egui_ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        let _ = tx.send(());
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            tx,
            rx,
            snap: None,
            last_refresh: Instant::now(),
        }
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus).
    /// Refreshes on regaining focus, rate-limited: Bluetooth is switched from elsewhere.
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let now = Instant::now();
        if focused && !self.focused && refocus_due(self.last_refresh, now) {
            self.last_refresh = now;
            let _ = self.tx.send(());
        }
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, now);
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
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(s) = self.rx.try_iter().last() {
            self.snap = Some(s);
        }
        self.tick(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                ui.horizontal(|ui| {
                    ui.set_height(HEADER);
                    ui.label(RichText::new("AirDrop").size(17.0));
                });
                let (line, color) = match self.snap.as_ref().map(bt::status) {
                    None => ("Loading…", theme::OVERLAY0),
                    Some((line, Tone::Warn)) => (line, theme::YELLOW),
                    Some((line, Tone::Bad)) => (line, theme::RED),
                    Some((line, Tone::Good)) => (line, theme::GREEN),
                };
                ui.add(Label::new(RichText::new(line).color(color)).wrap());
            });
    }
}

/// Refocus refreshes at most this often.
const REFOCUS_EVERY: Duration = Duration::from_secs(10);

fn refocus_due(last: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last) >= REFOCUS_EVERY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refocus_rate_limited() {
        let t = Instant::now();
        assert!(!refocus_due(t, t + Duration::from_secs(9)));
        assert!(refocus_due(t, t + Duration::from_secs(10)));
    }
}
