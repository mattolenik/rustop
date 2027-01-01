//! The row of tabs, drawn only with two or more.

use std::path::Path;

use eframe::egui::{self, PointerButton, Rect, ScrollArea, Sense, Stroke, StrokeKind, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{arrow, part};

use super::{menu, title, toolbar};
use crate::cmd::Cmd;
use crate::tabs::Tabs;

pub const HEIGHT: f32 = 36.0;
/// A tab's width: as the room allows, within these: the least has room for eight letters of its name. More tabs than
/// fit are scrolled through.
const WIDTH: std::ops::RangeInclusive<f32> = 112.0..=200.0;
/// How wide the strip fades where it is cut off.
const FADE: f32 = 20.0;
const GAP: f32 = 4.0;
/// The side of a tab's ×, and what is around it.
const CLOSE: f32 = 18.0;

pub fn show(ui: &mut egui::Ui, tabs: &Tabs, home: &Path, cmds: &mut Vec<Cmd>) {
    let all = ui.max_rect();
    let n = tabs.len();
    let room = (all.width() - toolbar::HEIGHT - GAP).max(0.0);
    let width = (room / n as f32).clamp(*WIDTH.start(), *WIDTH.end());
    let (bar, rest) = all.split_left_right_at_x(all.left() + (width * n as f32).min(room));
    part(ui, "tabs", bar, |ui| {
        ui.style_mut().always_scroll_the_only_direction = true; // the wheel, too
        // The active one is brought into view when it is another, or somewhere else.
        let now = (tabs.shown().panes[0].id(), tabs.active(), bar.width() as i32);
        let seen = ui.scope_id().with("seen");
        let moved = ui.data(|d| d.get_temp(seen)) != Some(now);
        ui.data_mut(|d| d.insert_temp(seen, now));
        let area = ScrollArea::horizontal().auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        let out = area.show(ui, |ui| {
            let (_, row) = ui.allocate_space(vec2(width * n as f32, bar.height()));
            for i in 0..n {
                let rect = Rect::from_min_size(pos2(row.left() + i as f32 * width, row.top()), vec2(width - GAP, row.height()));
                if moved && i == tabs.active() {
                    ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
                }
                tab(ui, tabs, i, rect, home, cmds);
                // Dragged over another it takes its place.
                let dragged = ui.ctx().read_response(id(ui, tabs, i)).filter(|r| r.dragged_by(PointerButton::Primary));
                if let Some(at) = dragged.and_then(|r| r.interact_pointer_pos()) {
                    let to = (((at.x - row.left()) / width).max(0.0) as usize).min(n - 1);
                    cmds.extend((to != i).then_some(Cmd::MoveTab(i, to)));
                }
            }
        });
        // There are more of them at an edge where the strip fades.
        let (before, after) = (out.state.clamped_offset().x, out.content_size.x - out.inner_rect.width() - out.state.clamped_offset().x);
        for (cut, edge, to) in [(before > 1.0, bar.left(), 1.0), (after > 1.0, bar.right(), -1.0)] {
            if cut {
                menu::fade(ui.painter(), [pos2(edge, bar.top()), pos2(edge, bar.bottom())], vec2(to * FADE, 0.0));
            }
        }
    });
    part(ui, "new tab", rest.translate(vec2(GAP, 0.0)), |ui| {
        ui.horizontal_centered(|ui| {
            if arrow(ui, "New tab (Ctrl+T)", true, &[&[(-5.0, 0.0), (5.0, 0.0)], &[(0.0, -5.0), (0.0, 5.0)]]).clicked() {
                cmds.push(Cmd::NewTab);
            }
        });
    });
}

fn id(ui: &egui::Ui, tabs: &Tabs, i: usize) -> egui::Id {
    ui.scope_id().with(tabs.tab(i).panes[0].id())
}

fn tab(ui: &mut egui::Ui, tabs: &Tabs, i: usize, rect: Rect, home: &Path, cmds: &mut Vec<Cmd>) {
    let t = cur();
    let place = tabs.tab(i).pane().place();
    let active = i == tabs.active();
    let name = title(place, home);
    let id = id(ui, tabs, i);
    let response = ui.interact(rect, id, Sense::click_and_drag());
    super::drag::offer(ui.ctx(), response.interact_rect, || Some(super::drag::Target::Tab(i, place.folder().map(Into::into))));
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, &name));
    let cross = Rect::from_center_size(pos2(rect.right() - 6.0 - CLOSE / 2.0, rect.center().y), vec2(CLOSE, CLOSE));
    let close = ui.interact(cross, id.with("close"), Sense::click());
    close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Close {name}")));

    let over = response.hovered() || close.hovered();
    let fill = if active { t.raised } else if over || response.has_focus() { t.surface } else { t.bg };
    ui.painter().rect_filled(rect, 5.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 5.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    let ink = t.on(fill, if active { t.text } else { t.subtle });
    rustop_common::clipped(ui, pos2(rect.left() + 10.0, rect.center().y), cross.left() - rect.left() - 14.0, &name, 13.0, ink);
    let mut ink = t.on(fill, t.dim);
    if close.hovered() || close.has_focus() {
        let fill = if active { t.surface } else { t.raised };
        ui.painter().rect_filled(cross, 4.0, fill);
        ink = t.on(fill, t.text);
    }
    // Only on the tab shown and the one under the pointer: at rest another's × reads as the next title's.
    if active || over || close.has_focus() {
        let (c, r) = (cross.center(), 3.5);
        for end in [vec2(r, r), vec2(r, -r)] {
            ui.painter().line_segment([c - end, c + end], Stroke::new(1.3, ink));
        }
    }

    if close.on_hover_text("Close (Ctrl+W)").clicked() || response.middle_clicked() {
        cmds.push(Cmd::CloseTabAt(i));
    } else if response.clicked() {
        cmds.push(Cmd::Tab(i));
    }
    response.context_menu(|ui| {
        // (The one shown is closed by the key too, which its entry says.)
        let close = if active { Cmd::CloseTab } else { Cmd::CloseTabAt(i) };
        menu::show(ui, &[menu::item("Close", close), menu::item("Close others", Cmd::CloseOtherTabs(i)), menu::item("Duplicate", Cmd::DuplicateTab(i))], cmds);
    });
    if let Some(folder) = place.folder() {
        response.on_hover_text(super::list::folder_text(folder, home));
    }
}
