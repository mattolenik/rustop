//! The window buttons a popup offers: Close, and Detach, which docks it as a column.
//! Same as the copies in activity-monitor, fantical and weather.

use std::cell::Cell;

/// Close (rightmost: call this in a right-to-left layout) and, while the window is still a
/// popup, Detach. Detach runs `~/.local/bin/<name>-detach`, which has sway turn the popup
/// into a tiled column; it is one-way, so `detached` turns true and the button goes away.
pub fn window_buttons(ui: &mut egui::Ui, name: &str, detached: &Cell<bool>) {
    if icon_button(ui, "Close", close_icon).clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if !detached.get() && icon_button(ui, "Detach: move into the workspace as a column", detach_icon).clicked() {
        detached.set(detach(name));
    }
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
    let mut bin = std::env::var_os("HOME").unwrap_or_default();
    bin.push(format!("/.local/bin/{name}-detach"));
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
