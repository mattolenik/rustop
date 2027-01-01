//! Back, Forward and Up, and the location: the way to the place as buttons, or a path being typed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{self, Align, Layout, Sense, vec2};
use rustop_common::dialog::files::{self, PathField, PathKey, arrow, crumbs, parts};
use rustop_common::dialog::frame;

use super::menu::{self, MenuItem};
use super::{search, title};
use crate::cmd::Cmd;
use crate::entry::Entry;
use crate::pane::{Pane, View};
use crate::place::Place;

pub const HEIGHT: f32 = frame::BUTTON_HEIGHT;
const GAP: f32 = 6.0;
/// A window narrower than this has no button for New folder.
const NEW_FOLDER: f32 = 700.0;
/// How many places a history's menu lists, and how wide a name in it may be.
const MOST: usize = 12;
const WIDEST: f32 = 280.0;

/// The width and most height of a crumb's menu.
const FOLDERS: [f32; 2] = [220.0, 420.0];

/// The folders in one of the crumbs, for its menu.
pub struct FoldersIn {
    pub of: PathBuf,
    /// None until the worker has read them.
    pub folders: Option<Result<Vec<Entry>, String>>,
}

/// `inside` is what the crumbs' menu was last opened for; `location` is the path being typed, while it is; `more` is what the ⋯ menu has;
/// `field` is the search field, which has the location's place while it is open in a narrow window; `can_make`: a folder
/// can be made in the place shown.
#[allow(clippy::too_many_arguments)]
pub fn show(ui: &mut egui::Ui, pane: &Pane, home: &Path, location: &mut Option<PathField>, inside: &mut Option<FoldersIn>, more: &[MenuItem], can_make: bool, field: &mut search::Field, cmds: &mut Vec<Cmd>) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), HEIGHT), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(HEIGHT);
        ui.spacing_mut().item_spacing.x = GAP;
        let (back, forward) = pane.history();
        let button = arrow(ui, "Back (Alt+Left)", !back.is_empty(), &[&[(2.5, -5.0), (-2.5, 0.0), (2.5, 5.0)]]);
        cmds.extend(button.clicked().then_some(Cmd::Back));
        history(ui, &button, &back, -1, home, cmds);
        let button = arrow(ui, "Forward (Alt+Right)", !forward.is_empty(), &[&[(-2.5, -5.0), (2.5, 0.0), (-2.5, 5.0)]]);
        cmds.extend(button.clicked().then_some(Cmd::Forward));
        history(ui, &button, &forward, 1, home, cmds);
        let up: [&[(f32, f32)]; 2] = [&[(0.0, 5.5), (0.0, -5.0)], &[(-4.5, -0.5), (0.0, -5.0), (4.5, -0.5)]];
        if arrow(ui, "Up (Alt+Up)", pane.place().parent().is_some(), &up).clicked() {
            cmds.push(Cmd::Up);
        }
        // At the right end, and the location in what is left.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Three dots as large as the other buttons' glyphs: the font's own ⋯ is tiny.
            let dot = |x: f32| [(x - 0.7, -0.7), (x + 0.7, -0.7), (x + 0.7, 0.7), (x - 0.7, 0.7), (x - 0.7, -0.7)];
            let button = arrow(ui, "More", true, &[-6.0, 0.0, 6.0].map(dot).each_ref().map(|dot| &dot[..]));
            // It has more than a low window has room for under the button.
            let room = ui.ctx().content_rect().bottom() - button.rect.bottom() - 24.0;
            egui::Popup::menu(&button).show(|ui| menu::scrolled_in(ui, room, |ui| menu::show(ui, more, cmds)));
            let narrow = ui.available_width() < search::NARROW;
            if !narrow {
                search::show(ui, pane, field, false, cmds);
            } else if !field.open && search::button(ui).clicked() {
                cmds.push(Cmd::Search);
            }
            views(ui, pane, cmds);
            // New folder, where the window has room for it: a narrow one has it in ⋯ only. A folder with a plus in it
            // (a plus alone is the new tab's).
            if ui.ctx().content_rect().width() >= NEW_FOLDER {
                let folder: [&[(f32, f32)]; 3] = [&[(-6.5, -5.0), (-2.5, -5.0), (-1.0, -3.0), (6.5, -3.0), (6.5, 5.5), (-6.5, 5.5), (-6.5, -5.0)], &[(0.0, -1.0), (0.0, 3.5)], &[(-2.25, 1.25), (2.25, 1.25)]];
                let tip = format!("New folder ({})", crate::cmd::key_text(&Cmd::NewFolder).unwrap_or_default());
                if arrow(ui, &tip, can_make, &folder).clicked() {
                    cmds.push(Cmd::NewFolder);
                }
            }
            if narrow && field.open {
                return search::show(ui, pane, field, true, cmds);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| self::location(ui, pane, home, location, inside, cmds));
        });
    });
}

/// A button for each view, from the right; the one shown is filled as the one of several that is chosen is everywhere
/// (`marks::chosen`).
fn views(ui: &mut egui::Ui, pane: &Pane, cmds: &mut Vec<Cmd>) {
    let lines: [&[(f32, f32)]; 3] = [&[(-6.0, -4.5), (6.0, -4.5)], &[(-6.0, 0.0), (6.0, 0.0)], &[(-6.0, 4.5), (6.0, 4.5)]];
    let square = |x: f32, y: f32| [(x, y), (x + 4.5, y), (x + 4.5, y + 4.5), (x, y + 4.5), (x, y)];
    let squares = [square(-5.5, -5.5), square(1.0, -5.5), square(-5.5, 1.0), square(1.0, 1.0)];
    let squares = squares.each_ref().map(|square| &square[..]);
    let columns: [&[(f32, f32)]; 3] = [&[(-5.0, -5.5), (-5.0, 5.5)], &[(0.0, -5.5), (0.0, 5.5)], &[(5.0, -5.5), (5.0, 5.5)]];
    for (to, tip, glyph) in [(View::Columns, "Columns (Ctrl+3)", &columns[..]), (View::List, "List (Ctrl+2)", &lines[..]), (View::Icons, "Icons (Ctrl+1)", &squares[..])] {
        ui.scope(|ui| {
            if pane.view == to {
                super::marks::chosen_button(ui);
            }
            // Columns are of folders.
            let enabled = to != View::Columns || pane.place().folder().is_some();
            if arrow(ui, tip, enabled, glyph).clicked() {
                cmds.push(Cmd::SetView(to));
            }
        });
    }
}

fn select_id() -> egui::Id {
    egui::Id::unique("file-explorer the path is to be selected")
}

/// Whether the path that is typed from now on is selected, all of it, as its field is drawn.
pub fn select_location(ctx: &egui::Context, select: bool) {
    ctx.data_mut(|d| d.insert_temp(select_id(), select));
}

/// The way to the place as buttons, or the path being typed.
fn location(ui: &mut egui::Ui, pane: &Pane, home: &Path, location: &mut Option<PathField>, inside: &mut Option<FoldersIn>, cmds: &mut Vec<Cmd>) {
    let Some(path) = location else {
        // A place that is no folder is its own name, and leads nowhere.
        let way = match pane.place().folder() {
            Some(folder) => parts(folder, home),
            None => vec![files::places::Place { name: title(pane.place(), home), path: PathBuf::new() }],
        };
        let mut opens = |arrow: &egui::Response, of: &Path| {
            if arrow.clicked() {
                *inside = Some(FoldersIn { of: of.into(), folders: None });
                cmds.push(Cmd::ListFolders(of.into()));
            }
            egui::Popup::menu(arrow).show(|ui| {
                if let Some(inside) = inside.as_ref().filter(|inside| inside.of == of) {
                    let room = ui.ctx().content_rect().bottom() - arrow.rect.bottom() - 24.0;
                    folders(ui, inside, pane.hidden(), room, cmds);
                }
            });
        };
        // Things can be dropped on each of them.
        let mut menu = None;
        let mut each = |crumb: &egui::Response, folder: &Path| {
            super::drag::offer(&crumb.ctx, crumb.interact_rect, || folder.is_absolute().then(|| super::drag::Target::Crumb(folder.into())));
            // The place shown has its menu here too, as on the empty space of its view.
            if crumb.secondary_clicked() && pane.place().folder().is_none_or(|shown| shown == folder) {
                menu = Some(Cmd::FolderMenu(crumb.rect.left_bottom() + vec2(0.0, 2.0)));
            }
        };
        let clicked = ui.scope(|ui| crumbs(ui, &way, Some(&mut opens), &mut each)).inner;
        cmds.extend(menu);
        cmds.extend(clicked.filter(|path| path.is_absolute()).map(|path| Cmd::Go(Place::Folder(path))));
        let blank = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("blank"), Sense::CLICK);
        if blank.on_hover_cursor(egui::CursorIcon::Text).on_hover_text("Type a path (Ctrl+L)").clicked() {
            cmds.push(Cmd::EditLocation);
        }
        return;
    };
    frame::outline(ui);
    // What is selected of the path is as strong as the rest of it (`marks::strong_selection`).
    let outline = super::marks::strong_selection(ui);
    let (field, key) = path.show(ui);
    super::marks::outline_over(ui, &field, outline);
    // The arrows go through what Tab found: they are the field's own keys, as Tab and Enter are.
    if field.has_focus() {
        for (key, by) in [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1)] {
            cmds.extend(std::iter::repeat_n(Cmd::Candidate(by), ui.input(|i| i.num_presses(key))));
        }
    }
    if ui.data_mut(|d| d.remove_temp(select_id())) == Some(true) {
        files::select_text(ui.ctx(), field.id, 0, path.text.chars().count());
        ui.ctx().request_repaint();
    }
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
}

/// A crumb's menu: the folders in it. `room` is how high it can be in the window.
fn folders(ui: &mut egui::Ui, inside: &FoldersIn, hidden: bool, room: f32, cmds: &mut Vec<Cmd>) {
    let t = rustop_common::cur();
    ui.set_width(FOLDERS[0]);
    let all = match &inside.folders {
        None => return drop(ui.colored_label(t.dim, "Reading this folder…")),
        Some(Err(e)) => return drop(ui.colored_label(t.error, crate::names::plain(e))),
        Some(Ok(all)) => all,
    };
    let shown: Vec<&Entry> = all.iter().filter(|e| hidden || !e.hidden).collect();
    if shown.is_empty() {
        return drop(ui.colored_label(t.dim, "No folders here"));
    }
    let height = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    let height = height.max(ui.spacing().interact_size.y);
    let most = room.min(FOLDERS[1]);
    // A menu is as high as it was in the frame before, and the list would keep to that.
    let all = shown.len() as f32 * (height + ui.spacing().item_spacing.y);
    egui::ScrollArea::vertical().max_height(most).min_scrolled_height(all.min(most)).show_rows(ui, height, shown.len(), |ui, range| {
        for e in &shown[range] {
            if entry(ui, &e.name.to_string_lossy(), None).clicked() {
                cmds.push(Cmd::Go(Place::Folder(e.path.clone())));
                ui.close(); // chosen with Enter it stays open otherwise
            }
        }
    });
}

/// The places Back or Forward leads to, the nearest first: under its button after a right click or
/// a long press.
fn history(ui: &egui::Ui, button: &egui::Response, places: &[&Place], step: isize, home: &Path, cmds: &mut Vec<Cmd>) {
    let open = (button.secondary_clicked() || held(ui, button)).then_some(egui::SetOpenCommand::Bool(true));
    egui::Popup::menu(button).open_memory(open).show(|ui| {
        let shown: Vec<(&Place, String)> = places.iter().rev().take(MOST).map(|place| (*place, title(place, home))).collect();
        for (n, (place, name)) in shown.iter().enumerate() {
            // Of two that are called the same, each says where it is.
            let twice = shown.iter().filter(|(_, other)| other == name).count() > 1;
            // (Home is the one that there is.)
            let within = place.folder().filter(|folder| twice && *folder != home).and_then(Path::parent).map(|folder| super::list::folder_text(folder, home));
            if entry(ui, name, within.as_deref()).clicked() {
                cmds.push(Cmd::Jump(step * (n as isize + 1)));
            }
        }
    });
}

/// A place in a history's menu: its name on one line, whatever is in it, cut off with … where it is too long; and after
/// it, fainter, the folder it is `within`, where that is to be said.
fn entry(ui: &mut egui::Ui, name: &str, within: Option<&str>) -> egui::Response {
    ui.set_max_width(WIDEST);
    let t = rustop_common::cur();
    let one_line = |text: &str| crate::names::one_line(text.as_ref());
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut line = egui::text::LayoutJob::default();
    line.append(&one_line(name), 0.0, egui::TextFormat::simple(font.clone(), t.text));
    if let Some(within) = within {
        line.append(&one_line(within), 10.0, egui::TextFormat::simple(font, t.on(t.raised, t.dim)));
    }
    ui.add(egui::Button::new(line).truncate())
}

/// Whether a button has been held for longer than a click lasts, so that letting it go is no click.
fn held(ui: &egui::Ui, button: &egui::Response) -> bool {
    let click = ui.ctx().options(|o| o.input_options.max_click_duration);
    // egui forgets which widget is pressed as soon as it can be no click: go by where the pointer went down and is.
    // Not through a sheet that lies over it.
    let reached = ui.memory(|m| m.allows_interaction(button.layer_id));
    let left = ui.input(|i| {
        let on = |at: Option<egui::Pos2>| at.is_some_and(|at| button.rect.contains(at));
        let pressed = reached && button.enabled() && i.pointer.primary_down() && on(i.pointer.press_origin()) && on(i.pointer.latest_pos());
        i.pointer.press_start_time().filter(|_| pressed).map(|start| start + click - i.time)
    });
    let Some(left) = left else { return false };
    if left >= 0.0 {
        ui.ctx().request_repaint_after(Duration::from_secs_f64(left));
    }
    left < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_entry_is_one_short_line() {
        let ctx = egui::Context::default();
        let draw = |ui: &mut egui::Ui| {
            let plain = entry(ui, "Documents", None).rect;
            // 255 bytes, and a newline in it.
            let long = entry(ui, &format!("{}\nsecond line", "long name ".repeat(24)), None).rect;
            assert!(long.width() > plain.width() && long.width() <= WIDEST && long.height() == plain.height(), "{plain:?} {long:?}");
            // With where it is: wider, and still one line.
            let placed = entry(ui, "Documents", Some("~/work")).rect;
            assert!(placed.width() > plain.width() && placed.height() == plain.height(), "{plain:?} {placed:?}");
        };
        ctx.run_ui(Default::default(), draw).textures_delta.clear(); // epaint insists they are handled
    }
}
