use crate::power::{self, Choice};
use crate::sway_focus;
use eframe::egui::{self, Button, RichText, vec2, widget_style::WidgetState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const ROW: f32 = 34.0;
const GAP: f32 = 2.0;
const MARGIN: f32 = 8.0;
pub const WIDTH: f32 = 200.0;
/// Exactly the six rows; the sway rule sizes the window the same.
pub const HEIGHT: f32 = 6.0 * ROW + 5.0 * GAP + 2.0 * MARGIN;

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    /// logind's CanHibernate answer, None until it replies (or if busctl fails).
    hibernate: Arc<Mutex<Option<String>>>,
    /// A choice whose command couldn't start, and why.
    failed: Option<(Choice, String)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let hibernate = Arc::new(Mutex::new(None));
        let (h, ctx) = (Arc::clone(&hibernate), cc.egui_ctx.clone());
        std::thread::spawn(move || {
            if let Some(ans) = power::can_hibernate() {
                *h.lock().unwrap() = Some(ans);
                ctx.request_repaint();
            }
        });
        App { focused: false, click_to_focus: sway_focus::click_to_focus(), blurred: None, hibernate, failed: None }
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus).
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

    fn row(&mut self, ui: &mut egui::Ui, c: Choice) {
        let t = rustop_common::cur();
        let no_hibernate = match (c, self.hibernate.lock().unwrap().as_deref()) {
            (Choice::Hibernate, Some(ans)) if ans != "yes" => Some(ans.to_owned()),
            _ => None,
        };
        let failed = self.failed.as_ref().filter(|(f, _)| *f == c).map(|(_, e)| e.clone());
        // The button paints `raised` under its text except at rest; egui knows its state beforehand.
        let state = ui.ctx().read_response(ui.next_auto_id()).map(|r| r.widget_state()).unwrap_or_default();
        let fill = if state == WidgetState::Inactive { t.bg } else { t.raised };
        let error = t.on(fill, t.error);
        let glyph_color = if c == Choice::PowerOff { error } else { t.on(fill, t.blue) };
        let mut text = egui::text::LayoutJob::default();
        let font = egui::FontId::proportional(15.0);
        let fmt = |color| egui::TextFormat { font_id: font.clone(), color, ..Default::default() };
        let enabled = no_hibernate.is_none();
        let dim = |col| if enabled { col } else { t.dim };
        text.append(c.glyph(), 4.0, fmt(dim(glyph_color)));
        let label = if failed.is_some() { format!("{} failed", c.label()) } else { c.label().to_owned() };
        text.append(&label, 12.0, fmt(if failed.is_some() { error } else { dim(t.text) }));

        let mut r = ui.add_enabled(
            enabled,
            Button::new(text).min_size(vec2(ui.available_width(), ROW)).frame_when_inactive(false),
        );
        if let Some(ans) = no_hibernate {
            r = r.on_disabled_hover_text(format!(
                "logind says {ans}: hibernate needs an on-disk swapfile at least as big as RAM"
            ));
        }
        if let Some(e) = failed {
            r = r.on_hover_text(RichText::new(e).color(t.error));
        }
        if r.clicked() {
            match power::run(c.argv()) {
                Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.failed = Some((c, format!("{}: {e}", c.argv().join(" ")))),
            }
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                for c in power::ALL {
                    self.row(ui, c);
                }
            });
    }
}
