//! The sidebar: places, bookmarks and devices.

use std::path::PathBuf;

use eframe::egui::{self, Color32, Id, PointerButton, Rect, Sense, Shape, Stroke, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{self, bytes_text, nearest, section_title};
use rustop_common::dialog::frame;
use rustop_common::dialog::list::row_height;

use super::devices::{Device, Devices};
use super::menu::{self, item};
use super::textures::{self, Icons};
use crate::cmd::Cmd;
use crate::place::Place;
use crate::worker::Edit;

#[derive(Default)]
pub struct Sidebar {
    /// As the worker last read them.
    pub listed: files::Sidebar,
    pub renaming: Option<Renaming>,
}

/// A bookmark being renamed.
pub struct Renaming {
    path: PathBuf,
    /// Its name when that began, and as typed so far.
    was: String,
    name: String,
    /// A sheet lies over the field: it is left alone, and has the keyboard again when the sheet is gone.
    covered: bool,
}

fn field_id() -> Id {
    Id::unique("file-explorer bookmark name")
}

impl Sidebar {
    /// Gives a bookmark's name a text field, with the keyboard and all of it selected.
    pub fn rename(&mut self, ctx: &egui::Context, path: PathBuf) {
        use egui::text::{CCursor, CCursorRange};
        let Some(mark) = self.listed.bookmarks.iter().find(|mark| mark.path == path) else { return };
        let mut state = egui::text_edit::TextEditState::default();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(mark.name.chars().count()))));
        state.store(ctx, field_id());
        ctx.memory_mut(|m| m.request_focus(field_id()));
        self.renaming = Some(Renaming { path, was: mark.name.clone(), name: mark.name.clone(), covered: false });
    }
}

/// An icon's side, and between it and the name.
const ICON: f32 = 16.0;
const GAP: f32 = 8.0;
/// The room of ⏏ at a row's right.
const EJECT: f32 = 28.0;

/// A line of the sidebar with its icon.
fn place_row(ui: &mut egui::Ui, icons: &mut Icons, icon: &[String], name: &str, here: bool, sense: Sense) -> egui::Response {
    row_with(ui, icons, icon, name, here, sense, 0.0)
}

/// One with room after the name.
fn row_with(ui: &mut egui::Ui, icons: &mut Icons, icon: &[String], name: &str, here: bool, sense: Sense, after: f32) -> egui::Response {
    let row = files::place_row(ui, name, here, sense, ICON + GAP, after);
    let square = Rect::from_min_size(row.rect.left_center() + vec2(8.0, -ICON / 2.0), vec2(ICON, ICON));
    let t = cur();
    icons.paint(ui, icon, square, true, if here { t.on(t.raised, t.accent) } else { t.subtle });
    row
}

/// `place` is the one shown.
pub fn show(ui: &mut egui::Ui, bar: &mut Sidebar, devices: &Devices, place: &Place, icons: &mut Icons, cmds: &mut Vec<Cmd>) {
    let files::Sidebar { places, bookmarks, .. } = &bar.listed;
    let all = || places.iter().chain(bookmarks).chain(devices.listed.iter().filter_map(|device| device.mounted.as_ref()));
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
                if let Some(renaming) = bar.renaming.as_mut().filter(|renaming| renaming.path == p.path) {
                    let (rect, typed) = name_field(ui, renaming);
                    rows.push(rect);
                    if typed {
                        // Left as it was, it is not written: the name shown may be the folder's own.
                        let renamed = bar.renaming.take().filter(|renaming| renaming.name != renaming.was);
                        cmds.extend(renamed.map(|renaming| Cmd::EditBookmarks(Edit::Rename(renaming.path, renaming.name))));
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
        if !devices.listed.is_empty() {
            section_title(ui, "Devices");
            for device in &devices.listed {
                device_row(ui, icons, devices, device, device.mounted.as_ref().is_some_and(here), cmds);
            }
        }
        ui.add_space(8.0);
    });
}

/// A volume or a mount: ⏏ if it can be ejected, and under the name of one that is mounted a bar of the space used.
fn device_row(ui: &mut egui::Ui, icons: &mut Icons, devices: &Devices, device: &Device, here: bool, cmds: &mut Vec<Cmd>) {
    let volume = device.volume.as_ref();
    let icon = match volume {
        Some(volume) if volume.locked => "drive-harddisk-encrypted",
        Some(volume) if !volume.system => "drive-removable-media",
        _ => "drive-harddisk",
    };
    let can_eject = device.can_eject();
    // Known by the volume, not by its place in the list: that can change while the button is held.
    let key = volume.map(|volume| volume.id.as_ref()).or(device.mounted.as_ref().map(|at| at.path.as_os_str()));
    let id = Id::unique(("file-explorer device", key));
    let names = [icon.into(), "drive-harddisk".into()];
    let row = ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| row_with(ui, icons, &names, &device.name, here, Sense::click(), if can_eject { EJECT } else { 0.0 })).inner;
    let busy = volume.is_some_and(|volume| devices.busy(volume));
    match (&device.mounted, volume) {
        // Reading from it now could keep it from being ejected.
        _ if busy => {}
        (Some(at), _) => go(&row, Place::Folder(at.path.clone()), cmds),
        (None, Some(volume)) => cmds.extend(opened(&row).map(|tab| Cmd::OpenVolume { id: volume.id.clone(), tab })),
        (None, None) => {}
    }
    let t = cur();
    let rect = row.rect;
    if let Some(volume) = volume.filter(|_| can_eject) {
        let button = Rect::from_min_max(pos2(rect.right() - EJECT, rect.top()), rect.max);
        let tip = format!("{} {}", if volume.ejectable || volume.can_power_off { "Eject" } else { "Unmount" }, device.name);
        // Over the row: a click on it is not one on the row. While busy too, so it takes the click and does nothing.
        let eject = ui.interact(button, id.with("eject"), Sense::click());
        eject.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !busy, &tip));
        let on = !busy && (eject.hovered() || eject.has_focus());
        let fill = if here || on { t.raised } else { t.bg };
        if on {
            ui.painter().rect_filled(button, 5.0, fill);
        }
        eject_icon(ui.painter(), button.center(), if busy { t.faint } else { t.on(fill, if on { t.text } else { t.subtle }) });
        if eject.on_hover_text(tip).clicked() && !busy {
            cmds.push(Cmd::Eject(volume.id.clone()));
        }
    }
    let tip = match (&device.mounted, volume) {
        (Some(at), _) => devices.space(&at.path).map(|(free, total)| {
            // As wide as the name.
            let bar = Rect::from_min_max(pos2(rect.left() + 8.0 + ICON + GAP, rect.bottom() - 4.0), pos2(rect.right() - if can_eject { EJECT } else { 8.0 }, rect.bottom() - 2.0));
            let used = total.saturating_sub(free) as f32 / total.max(1) as f32;
            ui.painter().rect_filled(bar, 1.0, if here { t.bg } else { t.raised });
            ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * used), 1.0, t.accent);
            format!("{} free of {}", bytes_text(free), bytes_text(total))
        }),
        (None, Some(volume)) if volume.locked => Some("Locked".into()),
        (None, _) => Some("Not mounted: a click mounts it".into()),
    };
    if let Some(tip) = tip {
        row.on_hover_text(tip);
    }
}

/// ⏏, 10 wide: the font's own is another size than the icons.
fn eject_icon(painter: &egui::Painter, at: egui::Pos2, ink: Color32) {
    painter.add(Shape::convex_polygon(vec![at + vec2(0.0, -5.0), at + vec2(5.0, 1.0), at + vec2(-5.0, 1.0)], ink, Stroke::NONE));
    painter.rect_filled(Rect::from_min_max(at + vec2(-5.0, 2.5), at + vec2(5.0, 4.5)), 0.0, ink);
}

/// Whether a row was clicked, and if so whether for a tab of its own: with Ctrl, or the middle button.
fn opened(row: &egui::Response) -> Option<bool> {
    let tab = row.middle_clicked() || row.clicked() && row.ctx.input(|i| i.modifiers.ctrl);
    (tab || row.clicked()).then_some(tab)
}

/// A click goes there.
fn go(row: &egui::Response, place: Place, cmds: &mut Vec<Cmd>) {
    cmds.extend(opened(row).map(|tab| if tab { Cmd::OpenTab(place) } else { Cmd::Go(place) }));
}

/// The name of a bookmark as a text field in its row, and whether it was left, with Enter or for
/// something else: not under a sheet, which takes the keyboard. (Escape takes the field away before it is drawn.)
fn name_field(ui: &mut egui::Ui, renaming: &mut Renaming) -> (Rect, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, row_height(ui)), Sense::hover());
    let mut left = false;
    ui.scope(|ui| {
        frame::outline(ui);
        let field = egui::TextEdit::singleline(&mut renaming.name).id(field_id()).margin(vec2(7.0, 3.0)).align(egui::Align2::LEFT_CENTER);
        let field = ui.put(rect, field);
        if super::sheets::over(ui.ctx()) {
            renaming.covered = true;
        } else if std::mem::take(&mut renaming.covered) {
            field.request_focus();
        } else {
            left = field.lost_focus();
        }
    });
    (rect, left)
}
