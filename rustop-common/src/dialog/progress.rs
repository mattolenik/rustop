//! A progress bar.

use crate::cur;
use egui::{Rect, pos2, vec2};
use std::time::Duration;

const HEIGHT: f32 = 8.0;
/// The moving part of a pulsing bar, of the whole.
const PART: f32 = 0.25;
/// Seconds from one end to the other and back.
const PERIOD: f64 = 2.4;

/// A bar in all the width there is; `None` pulses. Only a pulsing one asks for repaints.
pub fn bar(ui: &mut egui::Ui, fraction: Option<f32>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), egui::Sense::hover());
    let fraction = fraction.map(|f| if f.is_nan() { 0.0 } else { f.clamp(0.0, 1.0) });
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::Role::ProgressIndicator);
        info.value = fraction.map(|f| (f64::from(f) * 100.0).floor());
        info
    });
    let (from, to) = match fraction {
        Some(f) => (0.0, f),
        None => {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
            let turn = ui.input(|i| i.time) / PERIOD * std::f64::consts::TAU;
            let from = (0.5 - 0.5 * turn.cos()) as f32 * (1.0 - PART);
            (from, from + PART)
        }
    };
    let round = HEIGHT / 2.0;
    ui.painter().rect_filled(rect, round, cur().surface);
    if to > from {
        // Clipped, so that a short part keeps the bar's round end.
        let x = |f: f32| rect.left() + f * rect.width();
        let part = Rect::from_min_max(pos2(x(from), rect.top()), pos2(x(to).max(x(from) + HEIGHT), rect.bottom()));
        ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).rect_filled(part, round, cur().accent);
    }
}
