//! The sidebar: places, bookmarks and devices.

use std::path::PathBuf;

use eframe::egui::{self, Color32, Id, PointerButton, Rect, Sense, Shape, Stroke, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{self, bytes_text, nearest, section_title};
use rustop_common::dialog::list::row_height;

use super::devices::{Device, Devices};
use super::drag::{self, Target};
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
    // On the fill that `place_row` gave the row.
    let fill = if here { t.raised } else if row.hovered() || row.has_focus() { t.surface } else { t.bg };
    icons.paint(ui, icon, square, true, t.on(fill, if here { t.accent } else { t.subtle }));
    row
}

/// `place` is the one shown; `trash_full`: there is something in the Trash.
pub fn show(ui: &mut egui::Ui, bar: &mut Sidebar, devices: &Devices, place: &Place, trash_full: bool, icons: &mut Icons, cmds: &mut Vec<Cmd>) {
    let files::Sidebar { places, bookmarks, .. } = &bar.listed;
    // A bookmark that is gone has no name to give: its field would wait for ever, unseen.
    bar.renaming.take_if(|name| !bookmarks.iter().any(|mark| mark.path == name.path));
    let all = || places.iter().chain(bookmarks).chain(devices.listed.iter().filter_map(|device| device.mounted.as_ref()));
    let here = place.folder().and_then(|folder| nearest(all(), folder)).and_then(|i| all().nth(i));
    let here = |p: &files::places::Place| here.is_some_and(|here| std::ptr::eq(here, p));
    let folder = |p: &files::places::Place| Place::Folder(p.path.clone());
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().auto_shrink(false).min_scrolled_height(0.0).show(ui, |ui| {
        section_title(ui, "Places");
        // Things can be dropped on every entry that is a folder, and on the Trash.
        let takes = |row: &egui::Response, target: &dyn Fn() -> Target| drag::offer(&row.ctx, row.interact_rect, || Some(target()));
        for p in places {
            let row = place_row(ui, icons, &textures::folder_icon(&p.path), &p.name, here(p), Sense::click());
            takes(&row, &|| Target::Place(p.path.clone()));
            row.context_menu(|ui| menu::show(ui, &[item("Open in new tab", Cmd::OpenTab(folder(p))), item("Open in new window", Cmd::OpenWindow(p.path.clone()))], cmds));
            go(&row, folder(p), cmds);
        }
        let trash: &[&str] = if trash_full { &["user-trash-full", "user-trash"] } else { &["user-trash"] };
        for (p, names) in [(Place::Recent, &["folder-recent"][..]), (Place::Trash, trash)] {
            let row = place_row(ui, icons, &names.iter().map(|name| name.to_string()).collect::<Vec<_>>(), &p.title(), *place == p, Sense::click());
            if p == Place::Trash {
                takes(&row, &|| Target::Trash);
            }
            row.context_menu(|ui| {
                let mut items = vec![item("Open in new tab", Cmd::OpenTab(p.clone()))];
                if p == Place::Trash {
                    items.push(menu::item_if(trash_full, "Empty Trash…", Cmd::EmptyTrash));
                }
                menu::show(ui, &items, cmds);
            });
            go(&row, p, cmds);
        }
        // A folder dropped on the heading is bookmarked: so it is there for the first one, too.
        if !bookmarks.is_empty() || drag::active(ui.ctx()) {
            let top = ui.cursor().top();
            section_title(ui, "Bookmarks");
            // As wide as the rows under it, and without the space over it.
            let heading = Rect::from_x_y_ranges(ui.max_rect().left()..=ui.max_rect().right() - 8.0, top + 6.0..=ui.cursor().top());
            drag::offer(ui.ctx(), heading.intersect(ui.clip_rect()), || Some(Target::Bookmarks));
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
                takes(&row, &|| Target::Place(p.path.clone()));
                if row.dragged_by(PointerButton::Primary) || row.drag_stopped_by(PointerButton::Primary) {
                    dragged = Some((i, row.drag_stopped()));
                }
                row.context_menu(|ui| {
                    let items = [
                        item("Open in new tab", Cmd::OpenTab(folder(p))),
                        item("Open in new window", Cmd::OpenWindow(p.path.clone())),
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
        // Reading from it now could keep it from being ejected: that is said (`open_volume`).
        (Some(_), Some(volume)) if busy => cmds.extend(opened(&row).map(|tab| Cmd::OpenVolume { id: volume.id.clone(), tab })),
        _ if busy => {}
        (Some(at), _) => {
            drag::offer(&row.ctx, row.interact_rect, || Some(Target::Place(at.path.clone())));
            go(&row, Place::Folder(at.path.clone()), cmds);
        }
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
