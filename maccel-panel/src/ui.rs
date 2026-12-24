//! The panel window.
use crate::maccel::{self, COMMON, Mode, Param, Set, State};
use crate::curve;
use crate::worker::{self, Cmd, Worker};
use crate::sway_focus;
use eframe::egui::{self, Align, Align2, Button, FontId, Layout, Rect, RichText, Sense, Shape, Slider, SliderClamping, Stroke, Ui, pos2, vec2};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const MOUSE: &str = "\u{f037d}";

pub const WIDTH: f32 = 380.0;
/// Window height before the first frame is measured, and the bounds it is fitted within.
pub const START_HEIGHT: f32 = 440.0;
const MIN_HEIGHT: f32 = 120.0;
const MAX_HEIGHT: f32 = 640.0;
const MARGIN: f32 = 12.0;
const LABEL_WIDTH: f32 = 96.0;
const VALUE_WIDTH: f32 = 64.0;
const GRAPH_HEIGHT: f32 = 132.0;
/// The graph's right edge in counts/ms: a quick swipe; flicks go past it.
const GRAPH_SPEED: f64 = 64.0;
/// Longest the closing window waits for queued changes: a `maccel` call takes a millisecond.
const EXIT_FLUSH: Duration = Duration::from_secs(2);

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

/// A graph label: two decimals at most, no trailing zeros.
fn short(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    worker: Worker,
    /// What the driver holds as far as the panel knows: a change shows here at once.
    state: Result<State, String>,
    /// The driver when the panel opened, for Revert.
    opened: Option<State>,
    /// The number of the last change made here. A report from the worker counts only when it
    /// answers that one: an older report would put a slider back under the hand.
    seq: u32,
    /// The last failed write, until the next change.
    error: Option<String>,
    /// A number field had the keyboard at the end of the last frame. egui drops that focus on
    /// Escape before `logic` runs, so it cannot be asked then.
    typing: bool,
    /// The last height requested from the compositor and how often.
    asked: (f32, u8),
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        // Read here, not on the worker: these files live in kernel memory, so it takes
        // microseconds and the first frame already has its final height.
        let state = maccel::read(&maccel::params_dir());
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            worker: worker::spawn(cc.egui_ctx.clone()),
            opened: state.clone().ok(),
            state,
            seq: 0,
            error: None,
            typing: false,
            asked: (0.0, 0),
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused {
            // Back in front, perhaps after `maccel` was used in a terminal: read again.
            self.worker.send(Cmd { seq: self.seq, set: None });
        }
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
            if m.error.is_some() {
                self.error = m.error;
            }
            if m.seq == self.seq {
                self.state = m.state;
            }
        }
    }

    fn set(&mut self, set: Set) {
        if let Ok(s) = &mut self.state {
            s.apply(set);
        }
        self.error = None; // a new try: the old failure no longer describes the driver
        self.seq += 1;
        self.worker.send(Cmd { seq: self.seq, set: Some(set) });
    }

    fn draw(&mut self, ui: &mut Ui) {
        let t = rustop_common::cur();
        let state = self.state.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new(MOUSE).size(18.0));
            ui.add_space(2.0);
            ui.label(RichText::new("Mouse acceleration").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let back = self.opened.filter(|o| state.as_ref().is_ok_and(|s| s != o));
                let revert = ui.add_enabled(back.is_some(), Button::new("Revert")).on_hover_text("Back to how it was when this panel opened");
                if let (true, Some(to), Ok(now)) = (revert.clicked(), back, &state) {
                    now.changes(&to).into_iter().for_each(|c| self.set(c));
                }
            });
        });
        let s = match state {
            Ok(s) => s,
            Err(e) => {
                ui.label(RichText::new(e).color(t.error));
                return;
            }
        };

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for m in Mode::ALL {
                let on = s.mode == m;
                if ui.add(Button::new(m.label()).selected(on).min_size(vec2(64.0, 0.0))).clicked() && !on {
                    self.set(Set::Mode(m));
                }
            }
        });
        ui.add_space(4.0);
        graph(ui, &s);
        ui.add_space(4.0);
        self.rows(ui, &s, "curve", s.mode.params());
        if !s.mode.params().is_empty() {
            ui.separator();
        }
        self.rows(ui, &s, "common", &COMMON);
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(t.error));
        }
    }

    /// A labelled slider with a number field for each parameter.
    fn rows(&mut self, ui: &mut Ui, s: &State, id: &str, params: &[Param]) {
        let gap = ui.spacing().item_spacing.x;
        ui.spacing_mut().interact_size.x = VALUE_WIDTH;
        ui.spacing_mut().slider_width = (ui.available_width() - LABEL_WIDTH - VALUE_WIDTH - 2.0 * gap).max(40.0);
        egui::Grid::new(id).num_columns(2).min_col_width(LABEL_WIDTH).show(ui, |ui| {
            for &p in params {
                let spec = p.spec();
                let label = ui.label(spec.label);
                let mut v = s.get(p);
                let slider = Slider::new(&mut v, spec.min..=spec.max)
                    .step_by(spec.step)
                    .logarithmic(spec.log)
                    .smallest_positive(spec.step)
                    .fixed_decimals(spec.decimals())
                    // The default clamps what it is shown, and would rewrite a driver value
                    // from outside the range just because the panel opened.
                    .clamping(SliderClamping::Edits)
                    // A half-typed number must not reach the mouse.
                    .update_while_editing(false);
                // The driver's fixed point is a hair off the step, so pressing a slider "changes"
                // 1.2999999998 to 1.3: not worth a write.
                if ui.add(slider).labelled_by(label.id).changed() && (v - s.get(p)).abs() > 1e-6 {
                    self.set(Set::Param(p, v));
                }
                ui.end_row();
            }
        });
    }
}

/// Sensitivity over input speed: X in blue, and Y in green when the Y/X ratio sets it apart.
fn graph(ui: &mut Ui, s: &State) {
    let t = rustop_common::cur();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), GRAPH_HEIGHT), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, t.surface);
    let plot = Rect::from_min_max(rect.min + vec2(36.0, 10.0), rect.max - vec2(12.0, 20.0));
    let font = FontId::proportional(10.0);
    let grid = Stroke::new(1.0, t.raised);
    let [dim, green, blue] = [t.dim, t.green, t.blue].map(|c| t.on(t.surface, c));

    // Speed 0 is left out: no motion has it, and the Synchronous curve takes its logarithm.
    let curve: Vec<(f64, (f64, f64))> = (1..=128).map(|i| i as f64 * GRAPH_SPEED / 128.0).map(|x| (x, curve::sensitivity(s, x))).collect();
    let highest = curve.iter().map(|&(_, (x, y))| x.max(y)).fold(0.0, f64::max);
    let (step, top) = maccel::ticks(highest * 1.1);
    let at = |x: f64, y: f64| pos2(plot.left() + (x / GRAPH_SPEED) as f32 * plot.width(), plot.bottom() - (y / top).clamp(0.0, 1.0) as f32 * plot.height());

    for i in 0..=(top / step).round() as usize {
        let y = i as f64 * step;
        p.hline(plot.x_range(), at(0.0, y).y, grid);
        p.text(at(0.0, y) - vec2(6.0, 0.0), Align2::RIGHT_CENTER, short(y), font.clone(), dim);
    }
    for i in 0..=4 {
        let x = i as f64 * GRAPH_SPEED / 4.0;
        p.vline(at(x, 0.0).x, plot.y_range(), grid);
        // The last label carries the unit, and takes the room of the one before it.
        let (label, anchor) = match i {
            3 => continue,
            4 => (format!("{x} counts/ms"), Align2::RIGHT_TOP),
            _ => (x.to_string(), Align2::CENTER_TOP),
        };
        p.text(at(x, 0.0) + vec2(0.0, 4.0), anchor, label, font.clone(), dim);
    }
    let line = |points: Vec<egui::Pos2>, color| p.add(Shape::line(points, Stroke::new(1.5, color)));
    if s.get(Param::YxRatio) != 1.0 {
        line(curve.iter().map(|&(x, (_, y))| at(x, y)).collect(), green);
        p.text(plot.right_top() + vec2(-4.0, 2.0), Align2::RIGHT_TOP, "Y", font.clone(), green);
        p.text(plot.right_top() + vec2(-16.0, 2.0), Align2::RIGHT_TOP, "X", font, blue);
    }
    line(curve.iter().map(|&(x, (y, _))| at(x, y)).collect(), blue);
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        self.drain();
        // Escape in a number field only leaves the field.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !self.typing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        // Closed right after a drag: the last value must still reach the driver.
        self.worker.finish(EXIT_FLUSH);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        let content = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN))
            .show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.draw(ui)).content_size.y)
            .inner;
        self.typing = ui.ctx().text_edit_focused();
        if std::env::var_os("MACCEL_PANEL_TIMING").is_some() {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| eprintln!("maccel-panel: first frame"));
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

    #[test]
    fn graph_labels_are_short() {
        assert_eq!(short(0.0), "0");
        assert_eq!(short(0.75), "0.75");
        assert_eq!(short(0.6000000000000001), "0.6");
        assert_eq!(short(3.0), "3");
        assert_eq!(short(40.0), "40");
    }
}
