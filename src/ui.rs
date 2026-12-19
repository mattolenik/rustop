use crate::bt::{self, Bluez, Snapshot, Switch, Tone};
use crate::worker::{self, Reply, Req};
use crate::{sway_focus, theme};
use eframe::egui::{self, Align, Color32, Label, Layout, RichText, Sense, Stroke, Vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const MARGIN: f32 = 12.0;
const GAP: f32 = 6.0;
const HEADER: f32 = 28.0;
const LINE: f32 = 18.0;
/// Room for a status line wrapped to two lines, or one line and the Power on button.
const STATUS: f32 = 46.0;
pub const WIDTH: f32 = 380.0;
/// Header, adapter line and status; the sway rule sizes the window the same.
pub const HEIGHT: f32 = 2.0 * MARGIN + HEADER + LINE + STATUS + 2.0 * GAP;

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    tx: Sender<Req>,
    rx: Receiver<Reply>,
    /// The last state read; None until the worker's first reply.
    snap: Option<Snapshot>,
    /// The last command that failed, shown instead of the status until the next action.
    failed: Option<String>,
    unblocked_at: Option<Instant>,
    /// Refreshes still due after a toggle.
    follow_ups: Vec<Instant>,
    last_refresh: Option<Instant>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        cc.egui_ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        let _ = tx.send(Req::Refresh);
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            tx,
            rx,
            snap: None,
            failed: None,
            unblocked_at: None,
            follow_ups: Vec::new(),
            last_refresh: Some(Instant::now()),
        }
    }

    fn send(&mut self, req: Req) {
        let now = Instant::now();
        if req != Req::Refresh {
            self.failed = None;
            self.follow_ups = follow_ups(now).to_vec();
        }
        if req == Req::Set(true) {
            self.unblocked_at = Some(now);
        }
        self.last_refresh = Some(now);
        let _ = self.tx.send(req);
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus).
    /// Refreshes on regaining focus, rate-limited.
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let now = Instant::now();
        if focused && !self.focused && refocus_due(self.last_refresh, now) {
            self.send(Req::Refresh);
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

    fn follow_up(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let before = self.follow_ups.len();
        self.follow_ups.retain(|t| *t > now);
        if self.follow_ups.len() < before {
            self.last_refresh = Some(now);
            let _ = self.tx.send(Req::Refresh);
        }
        if let Some(next) = self.follow_ups.iter().min() {
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, switch: Switch) {
        ui.horizontal(|ui| {
            ui.set_height(HEADER);
            ui.label(RichText::new("Bluetooth").size(17.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let on = switch == Switch::On;
                let enabled = matches!(switch, Switch::On | Switch::Off);
                if switch != Switch::Hidden && ui.add_enabled_ui(enabled, |ui| toggle(ui, on)).inner.clicked() {
                    self.send(Req::Set(!on));
                }
            });
        });
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        for r in self.rx.try_iter() {
            match r {
                Reply::Snapshot(s) => self.snap = Some(s),
                Reply::Failed(e) => self.failed = Some(e),
            }
        }
        self.tick(ctx);
        self.follow_up(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let status = self
            .snap
            .as_ref()
            .map(|s| bt::status(s, self.unblocked_at.map(|t| t.elapsed())));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                self.header(ui, status.as_ref().map_or(Switch::Hidden, |s| s.switch));
                let adapter = match self.snap.as_ref().map(|s| &s.bluez) {
                    Some(Bluez::Adapter(a)) if !a.alias.is_empty() => format!("{} · hci0", a.alias),
                    _ => String::new(),
                };
                ui.horizontal(|ui| {
                    ui.set_height(LINE);
                    ui.label(RichText::new(adapter).color(theme::OVERLAY0));
                });
                if let Some(e) = &self.failed {
                    ui.add(Label::new(RichText::new(e).color(theme::RED)).truncate());
                    return;
                }
                let Some(st) = status else {
                    ui.label(RichText::new("Loading…").color(theme::OVERLAY0));
                    return;
                };
                ui.add(Label::new(RichText::new(&st.line).color(tone(st.tone))).wrap());
                if st.power_button && ui.button("Power on").clicked() {
                    self.send(Req::PowerOn);
                }
            });
    }
}

fn tone(t: Tone) -> Color32 {
    match t {
        Tone::Dim => theme::OVERLAY0,
        Tone::Text => theme::TEXT,
        Tone::Warn => theme::YELLOW,
        Tone::Bad => theme::RED,
        Tone::Good => theme::GREEN,
    }
}

/// The on/off switch: a small pill with a knob (wifi-panel's radio switch).
fn toggle(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 18.0), Sense::click());
    let resp = resp.on_hover_text(if on { "Turn Bluetooth off" } else { "Turn Bluetooth on" });
    let p = ui.painter();
    let r = rect.height() / 2.0;
    let (fill, knob) = if on { (theme::BLUE, theme::BASE) } else { (theme::SURFACE1, theme::OVERLAY0) };
    p.rect(rect, r, fill, Stroke::NONE, egui::StrokeKind::Inside);
    let cx = if on { rect.right() - r } else { rect.left() + r };
    p.circle_filled(egui::pos2(cx, rect.center().y), r - 3.0, knob);
    resp
}

/// Refocus refreshes at most this often; a toggle schedules its own follow-ups.
const REFOCUS_EVERY: Duration = Duration::from_secs(10);

fn refocus_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= REFOCUS_EVERY)
}

/// After a toggle, re-read at these times so "Turning on…" settles without a monitor.
fn follow_ups(at: Instant) -> [Instant; 2] {
    [at + Duration::from_secs(1), at + Duration::from_secs(3)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refocus_rate_limited() {
        let t = Instant::now();
        assert!(refocus_due(None, t));
        assert!(!refocus_due(Some(t), t + Duration::from_secs(9)));
        assert!(refocus_due(Some(t), t + Duration::from_secs(10)));
    }

    #[test]
    fn follow_ups_at_one_and_three_seconds() {
        let t = Instant::now();
        assert_eq!(follow_ups(t), [t + Duration::from_secs(1), t + Duration::from_secs(3)]);
    }
}
