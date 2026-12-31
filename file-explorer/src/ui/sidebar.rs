//! The sidebar: places, bookmarks and mounted devices.

use std::path::PathBuf;

use eframe::egui::{self, Id, PointerButton, Rect, Sense, Stroke, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{self, nearest, section_title};
use rustop_common::dialog::list::row_height;

use super::menu::{self, item};
use super::rename::{self, At, Does};
use super::textures::{self, Icons};
use crate::cmd::Cmd;
use crate::pane::Renaming;
use crate::place::Place;
use crate::worker::Edit;

#[derive(Default)]
pub struct Sidebar {
    /// As the worker last read them.
    pub listed: files::Sidebar,
    /// The bookmark whose name is being typed.
    pub renaming: Option<Renaming>,
    /// Its row is to be brought into view.
    pub reveal: bool,
}

/// The field of a bookmark's name.
pub fn field_id() -> Id {
    Id::unique("file-explorer bookmark name")
}

impl Sidebar {
    /// Gives a bookmark's name a text field, which is new: it comes into view and gets the keyboard, with all of the
    /// name selected.
    pub fn rename(&mut self, path: PathBuf) {
        let name = self.listed.bookmarks.iter().find(|mark| mark.path == path).map(|mark| mark.name.clone());
        self.renaming = name.map(|name| Renaming::new(path, name));
        self.reveal = true;
    }
}

/// An icon's side, and between it and the name.
const ICON: f32 = 16.0;
const GAP: f32 = 8.0;

/// A line of the sidebar with its icon.
fn place_row(ui: &mut egui::Ui, icons: &mut Icons, icon: &[String], name: &str, here: bool, sense: Sense) -> egui::Response {
    let row = files::place_row(ui, name, here, sense, ICON + GAP);
    let square = Rect::from_min_size(row.rect.left_center() + vec2(8.0, -ICON / 2.0), vec2(ICON, ICON));
    let t = cur();
    icons.paint(ui, icon, square, true, if here { t.on(t.raised, t.accent) } else { t.subtle });
    row
}

/// `place` is the one shown.
pub fn show(ui: &mut egui::Ui, bar: &mut Sidebar, place: &Place, icons: &mut Icons, cmds: &mut Vec<Cmd>) {
    let files::Sidebar { places, bookmarks, devices } = &bar.listed;
    // A bookmark that is gone has no name to give: its field would wait for ever, unseen.
    bar.renaming.take_if(|name| !bookmarks.iter().any(|mark| mark.path == name.path));
    let all = || places.iter().chain(bookmarks).chain(devices);
    let here = place.folder().and_then(|folder| nearest(all(), folder)).and_then(|i| all().nth(i));
    let here = |p: &files::places::Place| here.is_some_and(|here| std::ptr::eq(here, p));
    let folder = |p: &files::places::Place| Place::Folder(p.path.clone());
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().auto_shrink(false).min_scrolled_height(0.0).show(ui, |ui| {
        section_title(ui, "Places");
        for p in places {
            go(&place_row(ui, icons, &textures::folder_icon(&p.path), &p.name, here(p), Sense::click()), folder(p), cmds);
        }
        for (p, icon) in [(Place::Recent, "folder-recent"), (Place::Trash, "user-trash")] {
            go(&place_row(ui, icons, &[icon.into()], &p.title(), *place == p, Sense::click()), p, cmds);
        }
        if !bookmarks.is_empty() {
            section_title(ui, "Bookmarks");
            let mut rows = Vec::new();
            let mut dragged = None;
            for (i, p) in bookmarks.iter().enumerate() {
                if let Some(name) = bar.renaming.as_mut().filter(|name| name.path == p.path) {
                    // The field is the one an item's name has (`rename::name_field`); its place, and what the name
                    // is given to, are the bookmark's own.
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, row_height(ui)), Sense::hover());
                    rows.push(row);
                    let at = At { rect: ui.is_rect_visible(row).then_some(row), align: egui::Align2::LEFT_CENTER, margin: vec2(7.0, 3.0), fill: ui.visuals().text_edit_bg_color(), select: name.text.chars().count(), focused: true };
                    let (does, key) = rename::name_field(ui, field_id(), name, at);
                    if key || std::mem::take(&mut bar.reveal) {
                        ui.scroll_to_rect(row, None);
                    }
                    // Tab gives it too: there is no next one to go on to.
                    if matches!(does, Does::Commit | Does::GoOn(_)) {
                        // Left as it was, it is not written: the name shown may be the folder's own.
                        let renamed = bar.renaming.take().filter(Renaming::changed);
                        cmds.extend(renamed.map(|name| Cmd::EditBookmarks(Edit::Rename(name.path, name.text))));
                    }
                    continue;
                }
                let row = ui.push_id(i, |ui| place_row(ui, icons, &textures::folder_icon(&p.path), &p.name, here(p), Sense::click_and_drag())).inner;
                rows.push(row.rect);
                if row.dragged_by(PointerButton::Primary) || row.drag_stopped_by(PointerButton::Primary) {
                    dragged = Some((i, row.drag_stopped()));
                }
                row.context_menu(|ui| {
                    let items = [
                        item("Open in new tab", Cmd::OpenTab(folder(p))),
                        item("Rename", Cmd::RenameBookmark(p.path.clone())),
                        item("Remove", Cmd::EditBookmarks(Edit::Remove(p.path.clone()))),
                    ];
                    menu::show(ui, &items, cmds);
                });
                go(&row, folder(p), cmds);
            }
            if let Some((from, dropped)) = dragged
                && let Some(at) = ui.input(|i| i.pointer.latest_pos())
            {
                let gap = rows.iter().filter(|row| row.center().y < at.y).count();
                // Out of its own place first, so that one below moves up.
                let to = if gap > from { gap - 1 } else { gap };
                if to != from && dropped {
                    cmds.push(Cmd::EditBookmarks(Edit::Move(bookmarks[from].path.clone(), to)));
                } else if to != from {
                    let y = rows.get(gap).map_or(rows[rows.len() - 1].bottom(), |row| row.top());
                    ui.painter().hline(rows[from].x_range(), y, Stroke::new(2.0, cur().accent));
                }
            }
        }
        if !devices.is_empty() {
            section_title(ui, "Devices");
            for p in devices {
                go(&place_row(ui, icons, &["drive-harddisk".into()], &p.name, here(p), Sense::click()), folder(p), cmds);
            }
        }
        ui.add_space(8.0);
    });
}

/// A click goes there; with Ctrl, or the middle button, in a tab of its own.
fn go(row: &egui::Response, place: Place, cmds: &mut Vec<Cmd>) {
    if row.middle_clicked() || row.clicked() && row.ctx.input(|i| i.modifiers.ctrl) {
        cmds.push(Cmd::OpenTab(place));
    } else if row.clicked() {
        cmds.push(Cmd::Go(place));
    }
}
