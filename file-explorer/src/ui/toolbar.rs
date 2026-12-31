//! Back, Forward and Up, and the location: the way to the place as buttons, or a path being typed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{self, Align, Layout, Sense, vec2};
use rustop_common::dialog::files::{self, PathField, PathKey, arrow, crumbs, parts};
use rustop_common::dialog::frame;

use crate::cmd::Cmd;
use crate::pane::Pane;
use crate::place::Place;

pub const HEIGHT: f32 = frame::BUTTON_HEIGHT;
const GAP: f32 = 6.0;
/// How many places a history's menu lists.
const MOST: usize = 12;

/// `location` is the path being typed, while it is.
pub fn show(ui: &mut egui::Ui, pane: &Pane, home: &Path, location: &mut Option<PathField>, cmds: &mut Vec<Cmd>) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), HEIGHT), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(HEIGHT);
        ui.spacing_mut().item_spacing.x = GAP;
        let (back, forward) = pane.history();
        let button = arrow(ui, "Back (Alt+Left)", !back.is_empty(), &[&[(2.5, -5.0), (-2.5, 0.0), (2.5, 5.0)]]);
        cmds.extend(button.clicked().then_some(Cmd::Back));
        history(ui, &button, back, -1, home, cmds);
        let button = arrow(ui, "Forward (Alt+Right)", !forward.is_empty(), &[&[(-2.5, -5.0), (2.5, 0.0), (-2.5, 5.0)]]);
        cmds.extend(button.clicked().then_some(Cmd::Forward));
        history(ui, &button, forward, 1, home, cmds);
        let up: [&[(f32, f32)]; 2] = [&[(0.0, 5.5), (0.0, -5.0)], &[(-4.5, -0.5), (0.0, -5.0), (4.5, -0.5)]];
        if arrow(ui, "Up (Alt+Up)", pane.place().parent().is_some(), &up).clicked() {
            cmds.push(Cmd::Up);
        }

        let Some(path) = location else {
            // A place that is no folder is its own name, and leads nowhere.
            let way = match pane.place().folder() {
                Some(folder) => parts(folder, home),
                None => vec![files::places::Place { name: pane.place().title(), path: PathBuf::new() }],
            };
            let clicked = ui.scope(|ui| crumbs(ui, &way)).inner;
            cmds.extend(clicked.filter(|path| path.is_absolute()).map(|path| Cmd::Go(Place::Folder(path))));
            let blank = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("blank"), Sense::CLICK);
            if blank.on_hover_cursor(egui::CursorIcon::Text).on_hover_text("Type a path (Ctrl+L)").clicked() {
                cmds.push(Cmd::EditLocation);
            }
            return;
        };
        frame::outline(ui);
        let (field, key) = path.show(ui);
        match key {
            Some(PathKey::Tab) => cmds.push(Cmd::Complete(path.text.clone())),
            Some(PathKey::Enter) => cmds.push(Cmd::GoTo(path.text.clone())),
            None => {}
        }
        if field.clicked_elsewhere() {
            *location = None;
        } else if ui.memory(|m| m.focused().is_none()) {
            field.request_focus(); // Enter took it away, and the path may yet be wrong
        }
    });
}

/// The places Back or Forward leads to, the nearest first: under its button after a right click or
/// a long press.
fn history(ui: &egui::Ui, button: &egui::Response, places: &[Place], step: isize, home: &Path, cmds: &mut Vec<Cmd>) {
    let open = (button.secondary_clicked() || held(ui, button)).then_some(egui::SetOpenCommand::Bool(true));
    egui::Popup::menu(button).open_memory(open).show(|ui| {
        for (n, place) in places.iter().rev().take(MOST).enumerate() {
            // As the location names it.
            let name = if place.folder() == Some(home) { "Home".into() } else { place.title() };
            if ui.button(name).clicked() {
                cmds.push(Cmd::Jump(step * (n as isize + 1)));
            }
        }
    });
}

/// Whether a button has been held for longer than a click lasts, so that letting it go is no click.
fn held(ui: &egui::Ui, button: &egui::Response) -> bool {
    let click = ui.ctx().options(|o| o.input_options.max_click_duration);
    // egui forgets which widget is pressed as soon as it can be no click: go by where the pointer went down and is.
    let left = ui.input(|i| {
        let on = |at: Option<egui::Pos2>| at.is_some_and(|at| button.rect.contains(at));
        let pressed = button.enabled() && i.pointer.primary_down() && on(i.pointer.press_origin()) && on(i.pointer.latest_pos());
        i.pointer.press_start_time().filter(|_| pressed).map(|start| start + click - i.time)
    });
    let Some(left) = left else { return false };
    if left >= 0.0 {
        ui.ctx().request_repaint_after(Duration::from_secs_f64(left));
    }
    left < 0.0
}
