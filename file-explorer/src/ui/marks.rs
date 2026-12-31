//! A check box and one of a choice, as system-settings draws its boxes (`theme-panel`'s `check_mark`): an outline,
//! and the mark in the accent. egui's own are a fill without an edge, which is hard to see while empty.

use eframe::egui::{self, Color32, Painter, Rect, Response, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
use rustop_common::cur;

/// A mark's side, and between it and its label.
pub const SIDE: f32 = 14.0;
const GAP: f32 = 6.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Off,
    /// Of several things: some have it.
    Some,
    On,
}

impl From<bool> for Mark {
    fn from(on: bool) -> Mark {
        if on { Mark::On } else { Mark::Off }
    }
}

/// Paints a mark on `fill`: a box, or a ring if it is `one` of a choice.
pub fn paint(p: &Painter, r: Rect, mark: Mark, one: bool, fill: Color32) {
    let t = cur();
    let (edge, ink) = (Stroke::new(1.0, t.on(fill, t.subtle)), t.on(fill, t.accent));
    if one {
        p.circle_stroke(r.center(), r.width() / 2.0 - 0.5, edge);
        if mark == Mark::On {
            p.circle_filled(r.center(), r.width() / 4.0, ink);
        }
        return;
    }
    p.rect_stroke(r, 2.0, edge, StrokeKind::Inside);
    let at = |x, y| r.min + vec2(x, y) * r.size();
    match mark {
        Mark::Off => {}
        Mark::Some => drop(p.line_segment([at(0.25, 0.5), at(0.75, 0.5)], Stroke::new(2.0, ink))),
        Mark::On => drop(p.add(Shape::line(vec![at(0.22, 0.52), at(0.42, 0.72), at(0.78, 0.28)], Stroke::new(2.0, ink)))),
    }
}

/// How wide a mark with this label is.
pub fn width(ui: &egui::Ui, label: &str) -> f32 {
    SIDE + GAP + ui.painter().layout_no_wrap(label.into(), egui::TextStyle::Body.resolve(ui.style()), cur().text).size().x
}

/// A mark with its label after it. A click, or Space while it has the keyboard, is the answer's `clicked`.
pub fn labelled(ui: &mut egui::Ui, mark: Mark, one: bool, label: &str) -> Response {
    let t = cur();
    let galley = ui.painter().layout_no_wrap(label.into(), egui::TextStyle::Body.resolve(ui.style()), t.text);
    let size = vec2(width(ui, label), galley.size().y.max(ui.spacing().interact_size.y));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let role = if one { egui::Role::RadioButton } else { egui::Role::CheckBox };
    response.widget_info(|| egui::WidgetInfo::selected(role, ui.is_enabled(), mark == Mark::On, label));
    if ui.is_rect_visible(rect) {
        let square = Rect::from_min_size(pos2(rect.left(), rect.center().y - SIDE / 2.0), vec2(SIDE, SIDE));
        paint(ui.painter(), square, mark, one, t.bg);
        ui.painter().galley(pos2(square.right() + GAP, rect.center().y - galley.size().y / 2.0), galley, t.text);
        if response.has_focus() {
            ui.painter().rect_stroke(rect.expand(2.0), 4.0, Stroke::new(1.0, t.accent), StrokeKind::Outside);
        }
    }
    response
}

/// A check box that turns `on` over when it is clicked, as `Ui::checkbox`.
pub fn check(ui: &mut egui::Ui, on: &mut bool, label: &str) -> Response {
    let mut response = labelled(ui, (*on).into(), false, label);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// One of a choice, which is `value` once it is clicked, as `Ui::radio_value`.
pub fn radio<T: PartialEq>(ui: &mut egui::Ui, chosen: &mut T, value: T, label: &str) -> Response {
    let mut response = labelled(ui, (*chosen == value).into(), true, label);
    if response.clicked() && *chosen != value {
        *chosen = value;
        response.mark_changed();
    }
    response
}
