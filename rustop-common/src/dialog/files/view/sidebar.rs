//! Places, bookmarks and devices.

use super::{Picker, Place, Req, cur, rows};
use crate::dialog::list;
use egui::{RichText, Sense, vec2};
use std::path::{Path, PathBuf};

/// The place the folder is in: of several, the nearest to it.
pub fn nearest<'a>(places: impl Iterator<Item = &'a Place>, folder: &Path) -> Option<usize> {
    let depth = |p: &Place| p.path.components().count();
    let around = places.enumerate().filter(|(_, p)| folder.starts_with(&p.path));
    // The first of those that are the same.
    around.max_by_key(|(i, p)| (depth(p), std::cmp::Reverse(*i))).map(|(i, _)| i)
}

impl Picker {
    pub(super) fn sidebar_pane(&mut self, ui: &mut egui::Ui) {
        let (mut go, mut remove): (Option<PathBuf>, Option<PathBuf>) = (None, None);
        let bar = &self.sidebar;
        let sections = [("Places", &bar.places), ("Bookmarks", &bar.bookmarks), ("Devices", &bar.devices)];
        let at = nearest(sections.iter().flat_map(|(_, places)| places.iter()), self.model.folder());
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().auto_shrink(false).min_scrolled_height(0.0).show(ui, |ui| {
            let mut n = 0;
            for (title, places) in sections.into_iter().filter(|(_, places)| !places.is_empty()) {
                section_title(ui, title);
                for place in places {
                    let response = place_row(ui, &place.name, at == Some(n), Sense::click(), 0.0, 0.0);
                    n += 1;
                    if title == "Bookmarks" {
                        response.context_menu(|ui| {
                            if ui.button("Remove").clicked() {
                                remove = Some(place.path.clone());
                                ui.close();
                            }
                        });
                    }
                    if response.clicked() {
                        go = Some(place.path.clone());
                    }
                }
            }
            ui.add_space(8.0);
        });
        if let Some(folder) = remove {
            self.ask(Req::Bookmark { folder, add: false });
        }
        if let Some(folder) = go {
            self.go(folder);
        }
    }
}

/// The name over a section of the sidebar.
pub fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(title).size(11.5).color(cur().dim));
    });
    ui.add_space(3.0);
}

/// A line of the sidebar; `here`: it is the place shown. `indent` and `after` are room before and after the name, for an icon and a button of the caller's.
pub fn place_row(ui: &mut egui::Ui, name: &str, here: bool, sense: Sense, indent: f32, after: f32) -> egui::Response {
    // Beside the line and the scroll bar.
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, rows::height(ui)), sense);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, name));
    let t = cur();
    let fill = if here { t.raised } else if response.hovered() || response.has_focus() { t.surface } else { t.bg };
    ui.painter().rect_filled(rect, 5.0, fill);
    let ink = t.on(fill, if here { t.accent } else { t.text });
    let (_, elided) = list::cell(ui, rect.with_min_x(rect.left() + 8.0 + indent).with_max_x(rect.right() - after.max(8.0)), name, ink, false);
    if elided { response.on_hover_text(name) } else { response }
}
