//! The window buttons a popup offers (Close, and Detach, which docks it as a column) and
//! other small widgets more than one app draws.

use std::cell::Cell;

/// The accent line sway draws in place of the focused window's inset border (`border_line` in
/// `sway_settings`), for a program that draws a window's frame itself: along the straight part of
/// `rect`'s top edge, between corners of `radius`.
pub fn accent_line(p: &egui::Painter, rect: egui::Rect, radius: f32, thickness: f32, colour: egui::Color32) {
    // sway stretches 256 texels; these columns, with the GPU's straight lines between them, look the same.
    const STEPS: u32 = 64;
    let mut mesh = egui::Mesh::default();
    for i in 0..=STEPS {
        let f = i as f32 / STEPS as f32;
        let x = egui::lerp(rect.left() + radius..=rect.right() - radius, f);
        let colour = colour.gamma_multiply(crate::sway_settings::line_alpha(f));
        mesh.colored_vertex(egui::pos2(x, rect.top()), colour);
        mesh.colored_vertex(egui::pos2(x, rect.top() + thickness), colour);
        if i > 0 {
            mesh.add_triangle(2 * i - 2, 2 * i - 1, 2 * i);
            mesh.add_triangle(2 * i - 1, 2 * i, 2 * i + 1);
        }
    }
    p.add(mesh);
}

/// Close (rightmost: call this in a right-to-left layout) and, while the window is still a
/// popup, Detach. Detach runs `~/.local/bin/<name>-detach` (or the program `$<NAME>_DETACH`
/// names, as in `FANTICAL_DETACH`), which has sway turn the popup into a tiled column; it is
/// one-way, so `detached` turns true and the button goes away.
pub fn window_buttons(ui: &mut egui::Ui, name: &str, detached: &Cell<bool>) {
    if close_button(ui).clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if !detached.get() && icon_button(ui, "Detach: move into the workspace as a column", detach_icon).clicked() {
        detached.set(detach(name));
    }
}

/// The Close button alone; the caller decides what closing means.
pub fn close_button(ui: &mut egui::Ui) -> egui::Response {
    icon_button(ui, "Close", close_icon)
}

/// A square button that paints its own icon, given its ink and the fill under it.
fn icon_button(ui: &mut egui::Ui, tip: &str, icon: fn(&egui::Painter, egui::Rect, egui::Color32, egui::Color32)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let v = ui.style().interact(&resp);
    ui.painter().rect_filled(rect, 5.0, v.weak_bg_fill);
    icon(ui.painter(), rect.shrink(4.0), crate::cur().text, v.weak_bg_fill);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Maps a point on a 16-unit icon grid into `r`.
fn grid(r: egui::Rect, x: f32, y: f32) -> egui::Pos2 {
    r.min + egui::vec2(x, y) * (r.width() / 16.0)
}

/// The bar across the top, a window under it, a blue arrow, a docked column; corners rounded 1 px.
fn detach_icon(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, fill: egui::Color32) {
    let t = crate::cur();
    let s = r.width() / 16.0;
    let line = egui::Stroke::new(1.1 * s, ink);
    let arrow = egui::Stroke::new(1.1 * s, t.on(fill, t.blue));
    let g = |x, y| grid(r, x, y);
    let rect = |x, y, w, h| egui::Rect::from_min_size(g(x, y), egui::vec2(w, h) * s);
    p.rect_stroke(rect(11.5, 3.5, 3.0, 11.0), 1.0, line, egui::StrokeKind::Middle);
    // Out by half the stroke, so the bar reaches the rectangles' outer edges (lines have no caps).
    p.line_segment([g(0.95, 1.5), g(15.05, 1.5)], line);
    p.rect_stroke(rect(1.5, 3.5, 5.0, 5.5), 1.0, line, egui::StrokeKind::Middle);
    p.line_segment([g(7.25, 6.25), g(10.25, 6.25)], arrow);
    p.add(egui::Shape::line(vec![g(8.75, 4.75), g(10.25, 6.25), g(8.75, 7.75)], arrow));
}

fn close_icon(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, _: egui::Color32) {
    let line = egui::Stroke::new(1.5 * r.width() / 16.0, ink);
    let g = |x, y| grid(r, x, y);
    p.line_segment([g(3.5, 3.5), g(12.5, 12.5)], line);
    p.line_segment([g(12.5, 3.5), g(3.5, 12.5)], line);
}

/// Runs `<name>-detach`; false if it couldn't be started.
fn detach(name: &str) -> bool {
    let bin = std::env::var_os(detach_var(name)).unwrap_or_else(|| {
        let mut bin = std::env::var_os("HOME").unwrap_or_default();
        bin.push(format!("/.local/bin/{name}-detach"));
        bin
    });
    match std::process::Command::new(&bin).stdin(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(e) => {
            eprintln!("{name}: {}: {e}", std::path::Path::new(&bin).display());
            false
        }
    }
}

/// The variable that names another program to run for Detach: tests point it at a build.
fn detach_var(name: &str) -> String {
    format!("{}_DETACH", name.to_uppercase().replace('-', "_"))
}

/// The back button: a chevron drawn in the middle of the button, not a font glyph, which
/// sits off-centre and thin.
pub fn back_button(ui: &mut egui::Ui) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(egui::vec2(26.0, 22.0)));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Back"));
    let ink = ui.style().interact(&resp).fg_stroke.color;
    let c = resp.rect.center();
    let points = vec![c + egui::vec2(2.5, -5.0), c + egui::vec2(-2.5, 0.0), c + egui::vec2(2.5, 5.0)];
    ui.painter().add(egui::Shape::line(points, egui::Stroke::new(2.0, ink)));
    resp.on_hover_text("Back (Esc)")
}

/// One line of text, vertically centred on `at` and cut off with … at `width`.
pub fn clipped(ui: &egui::Ui, at: egui::Pos2, width: f32, text: &str, size: f32, color: egui::Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(egui::pos2(at.x, at.y - galley.size().y / 2.0), galley, color);
}

/// The on/off switch: a small pill with a knob. `what` is the thing it turns on, for the
/// hover text ("Turn Wi-Fi off").
pub fn toggle(ui: &mut egui::Ui, on: bool, what: &str) -> egui::Response {
    let t = crate::cur();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 18.0), egui::Sense::click());
    let resp = resp.on_hover_text(format!("Turn {what} {}", if on { "off" } else { "on" }));
    let p = ui.painter();
    let r = rect.height() / 2.0;
    let (fill, knob) = if on { (t.accent, t.bg) } else { (t.raised, t.on(t.raised, t.dim)) };
    p.rect(rect, r, fill, egui::Stroke::NONE, egui::StrokeKind::Inside);
    let cx = if on { rect.right() - r } else { rect.left() + r };
    p.circle_filled(egui::pos2(cx, rect.center().y), r - 3.0, knob);
    resp
}

#[cfg(test)]
mod tests {
    #[test]
    fn detach_var_is_the_name_in_capitals() {
        assert_eq!(super::detach_var("activity-monitor"), "ACTIVITY_MONITOR_DETACH");
        assert_eq!(super::detach_var("fantical"), "FANTICAL_DETACH");
    }
}
