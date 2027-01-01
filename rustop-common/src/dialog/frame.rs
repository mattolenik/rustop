//! The parts around a dialog's content: the title row, the alert icon, the buttons.

use crate::cur;
use egui::{Align, Color32, Layout, Painter, Pos2, Rect, Shape, Stroke, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Info,
    Warning,
    Error,
    Question,
    Password,
}

/// Painted, not a glyph: accent for Info, Question and Password, `warn`, `error`.
pub fn icon(ui: &mut egui::Ui, icon: Icon, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let (name, ink) = match icon {
        Icon::Info => ("Information", cur().accent),
        Icon::Warning => ("Warning", cur().warn),
        Icon::Error => ("Error", cur().error),
        Icon::Question => ("Question", cur().accent),
        Icon::Password => ("Password", cur().accent),
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
    paint(ui.painter(), rect, icon, ink);
    response
}

/// Draws `icon` on a 32-unit grid laid over `r`.
fn paint(p: &Painter, r: Rect, icon: Icon, ink: Color32) {
    let s = r.width() / 32.0;
    let g = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let line = Stroke::new(2.5 * s, ink);
    let stroke = |points: &[(f32, f32)]| {
        p.add(Shape::line(points.iter().map(|&(x, y)| g(x, y)).collect(), line));
    };
    let dot = |x, y| {
        p.circle_filled(g(x, y), 1.8 * s, ink);
    };
    let ring = || {
        p.circle_stroke(r.center(), 14.0 * s, line);
    };
    match icon {
        Icon::Info => {
            ring();
            dot(16.0, 10.0);
            stroke(&[(16.0, 15.0), (16.0, 23.0)]);
        }
        Icon::Warning => {
            let corners: Vec<Pos2> = vec![g(16.0, 3.0), g(30.0, 28.0), g(2.0, 28.0)];
            p.add(Shape::closed_line(corners, line));
            stroke(&[(16.0, 12.0), (16.0, 20.0)]);
            dot(16.0, 24.0);
        }
        Icon::Error => {
            ring();
            stroke(&[(11.0, 11.0), (21.0, 21.0)]);
            stroke(&[(21.0, 11.0), (11.0, 21.0)]);
        }
        Icon::Question => {
            ring();
            // The hook: an arc from the left, over the top, round to below the middle, then down.
            let mut hook: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let a = (180.0 + 20.0 * i as f32).to_radians();
                    (16.0 + 4.5 * a.cos(), 12.5 + 4.5 * a.sin())
                })
                .collect();
            hook.extend([(16.0, 17.5), (16.0, 19.5)]);
            stroke(&hook);
            dot(16.0, 24.0);
        }
        Icon::Password => {
            p.rect_stroke(Rect::from_min_max(g(7.0, 14.0), g(25.0, 28.0)), 2.0 * s, line, egui::StrokeKind::Middle);
            stroke(&[(11.0, 14.0), (11.0, 9.0), (13.0, 5.5), (16.0, 4.5), (19.0, 5.5), (21.0, 9.0), (21.0, 14.0)]);
            dot(16.0, 21.0);
        }
    }
}

/// The close button's height, kept without it so the title does not move.
pub const TITLE_HEIGHT: f32 = 32.0;
const TITLE_SIZE: f32 = 17.0;
const BUTTON: egui::Vec2 = vec2(72.0, 28.0);
pub const BUTTON_HEIGHT: f32 = BUTTON.y;

/// The width the title row and the button row need to show all their text.
pub fn width(ui: &egui::Ui, title: &str, labels: &[String]) -> f32 {
    let text = |s: &str, font| ui.painter().layout_no_wrap(s.to_owned(), font, Color32::WHITE).size().x;
    let gap = ui.spacing().item_spacing.x;
    let title = text(title, egui::FontId::proportional(TITLE_SIZE)) + gap + TITLE_HEIGHT;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let button = |l: &String| (text(l, font.clone()) + 2.0 * ui.spacing().button_padding.x).max(BUTTON.x) + gap;
    title.max(labels.iter().map(button).sum::<f32>() - gap)
}

/// The title at the left (17 px) and, if `closable`, the close button at the right. True when
/// it was clicked.
pub fn title_row(ui: &mut egui::Ui, title: &str, closable: bool) -> bool {
    let mut closed = false;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), TITLE_HEIGHT), Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(TITLE_HEIGHT);
        closed = closable && crate::close_button(ui).clicked();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(title).size(TITLE_SIZE)).truncate());
        });
    });
    closed
}

/// At rest a field or a box has a button's fill; the outline tells them apart.
pub fn outline(ui: &mut egui::Ui) {
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, cur().raised);
}

/// Buttons right-aligned in the order given; `default` is outlined in the accent colour;
/// `enabled[i] == false` greys one out. The index clicked.
pub fn button_row(ui: &mut egui::Ui, labels: &[String], default: Option<usize>, enabled: &[bool]) -> Option<usize> {
    let mut clicked = None;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), BUTTON.y), Layout::right_to_left(Align::Center), |ui| {
        for (i, label) in labels.iter().enumerate().rev() {
            if ui.add(button(label, default == Some(i), enabled.get(i).copied().unwrap_or(true))).clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// One button of a row; the `default` one is outlined.
fn button(label: &str, default: bool, enabled: bool) -> impl egui::Widget {
    move |ui: &mut egui::Ui| {
        let rest = ui.visuals().widgets.inactive.bg_stroke;
        // Only at rest: hovered and focused, it looks like the others.
        if default {
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, cur().accent);
        }
        let button = ui.add_enabled(enabled, egui::Button::new(label).min_size(BUTTON));
        ui.visuals_mut().widgets.inactive.bg_stroke = rest;
        button
    }
}

/// As `button_row`, looking the same, but Tab reaches the first button first and goes on to the right: for a row whose
/// last button cannot be taken back. (`button_row` adds them from the right, and so does Tab go through them.)
/// One of them is outlined in the accent colour, the one that Enter presses: that with the keyboard, and the `default`
/// only while none has it. What the button at `destroys` is called is in the colour of an error.
pub fn button_row_from_first(ui: &mut egui::Ui, labels: &[String], default: Option<usize>, enabled: &[bool], destroys: Option<usize>) -> Option<usize> {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), BUTTON.y), egui::Sense::hover());
    let mut left = row.right() - width(ui, "", labels);
    let (mut clicked, mut outlined) = (None, None);
    let ids = ui.scope_id().with("row from first");
    for (i, label) in labels.iter().enumerate() {
        let at = egui::Rect::from_min_size(egui::pos2(left, row.top()), vec2(width(ui, "", std::slice::from_ref(label)), BUTTON.y));
        let mut label = egui::RichText::new(label);
        if destroys == Some(i) {
            // On the fill that it has now: as it was in the frame before, by which egui fills it as well.
            let before = ui.data(|d| d.get_temp(ids.with(i))).and_then(|id| ui.ctx().read_response(id));
            let style = before.map_or(ui.visuals().widgets.inactive, |before| *ui.style().interact(&before));
            label = label.color(cur().on(style.weak_bg_fill, cur().error));
        }
        let enabled = enabled.get(i).copied().unwrap_or(true);
        let button = ui.put(at, |ui: &mut egui::Ui| ui.add_enabled(enabled, egui::Button::new(label).min_size(BUTTON)));
        ui.data_mut(|d| d.insert_temp(ids.with(i), button.id));
        if button.clicked() {
            clicked = Some(i);
        }
        if button.has_focus() || outlined.is_none() && default == Some(i) {
            outlined = Some(button);
        }
        left = at.right() + ui.spacing().item_spacing.x;
    }
    if let Some(button) = outlined {
        let style = ui.style().interact(&button);
        // A greyed button's outline fades with it: Enter does nothing there.
        let accent = if button.enabled() { cur().accent } else { ui.visuals().disable(cur().accent) };
        ui.painter().rect_stroke(button.rect.expand(style.expansion), style.corner_radius, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
    }
    clicked
}
