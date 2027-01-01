//! A check box and one of a choice, as system-settings draws its boxes (`theme-panel`'s `check_mark`): an outline,
//! and the mark in the accent. egui's own are a fill without an edge, which is hard to see while empty. And the one
//! of several that is chosen, as system-settings draws the mode that is on (`theme-panel`'s `switch`).

use eframe::egui::{self, Color32, CornerRadius, Painter, Rect, Response, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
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

/// The fill of the one of several that is chosen, and what is written or drawn on it: the accent, and `bg` on it, since
/// `accent` is readable on `bg`. The one rule for the toolbar's views and the sheets' choices.
pub fn chosen() -> (Color32, Color32) {
    let t = cur();
    (t.accent, t.on(t.accent, t.bg))
}

/// Has the buttons drawn in `ui` from now on look chosen: for a button that is one of several and is the one.
pub fn chosen_button(ui: &mut egui::Ui) {
    let (fill, ink) = chosen();
    let widgets = &mut ui.visuals_mut().widgets;
    for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
        (state.weak_bg_fill, state.fg_stroke.color) = (fill, ink);
    }
}

/// A segment's height, and the most that is left and right of its label: less where the row is short of room.
const SEGMENT: f32 = 24.0;
const BESIDE: f32 = 10.0;

/// A choice of one of several as a row of joined segments, the chosen one filled. The answer is the one clicked, or
/// pressed with Space or Enter while it has the keyboard.
pub fn segments<T: Copy + PartialEq>(ui: &mut egui::Ui, chosen: T, of: &[(impl AsRef<str>, T)]) -> Option<T> {
    let t = cur();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let words: Vec<_> = of.iter().map(|(label, _)| ui.painter().layout_no_wrap(label.as_ref().to_owned(), font.clone(), t.text)).collect();
    let needed: f32 = words.iter().map(|words| words.size().x).sum();
    let beside = ((ui.available_width() - needed) / (2.0 * of.len().max(1) as f32)).clamp(3.0, BESIDE).floor();
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (n, ((label, value), words)) in of.iter().zip(words).enumerate() {
            let on = *value == chosen;
            let (rect, response) = ui.allocate_exact_size(vec2(words.size().x + 2.0 * beside, SEGMENT), Sense::click());
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label.as_ref()));
            let (fill, ink) = if on {
                self::chosen()
            } else if response.hovered() {
                (t.raised, t.on(t.raised, t.text))
            } else {
                (t.surface, t.on(t.surface, t.text))
            };
            let (first, last) = (n == 0, n + 1 == of.len());
            let round = CornerRadius { nw: if first { 5 } else { 0 }, sw: if first { 5 } else { 0 }, ne: if last { 5 } else { 0 }, se: if last { 5 } else { 0 } };
            ui.painter().rect_filled(rect, round, fill);
            // A hairline between two that are not chosen: they are of one fill.
            if !first && !on && of[n - 1].1 != chosen {
                ui.painter().vline(rect.left(), rect.shrink2(vec2(0.0, 5.0)).y_range(), Stroke::new(1.0, t.on(t.surface, t.faint)));
            }
            ui.painter().galley_with_override_text_color(rect.center() - words.size() / 2.0, words, ink);
            if response.has_focus() {
                ui.painter().rect_stroke(rect.expand(2.0), 6.0, Stroke::new(1.0, t.accent), StrokeKind::Outside);
            }
            super::menu::into_view(ui, &response); // reached with Tab in a sheet that scrolls
            if response.clicked() {
                clicked = Some(*value);
            }
        }
    });
    clicked
}

/// A text field drawn in `ui` from now on has what is selected in it as strong as the rest of its text: the house's
/// hue on `raised` reads fainter. egui outlines the field that has the keyboard in the same colour, so the answer is
/// the house's outline, to be painted over that (`outline_over`).
pub fn strong_selection(ui: &mut egui::Ui) -> Stroke {
    let (t, outline) = (cur(), ui.visuals().selection.stroke);
    ui.visuals_mut().selection.stroke.color = t.on(t.raised, t.text);
    outline
}

pub fn outline_over(ui: &egui::Ui, field: &Response, outline: Stroke) {
    if field.has_focus() {
        let state = ui.visuals().widgets.active;
        ui.painter().rect_stroke(field.rect.expand(state.expansion), state.corner_radius, outline, StrokeKind::Inside);
    }
}
