//! The pane beside the list, while one picture is selected.

use super::super::worker::Picture;
use super::{PathBuf, Picker, Req, cur, modified};
use crate::dialog::files::size_text;
use egui::{RichText, TextureHandle, Vec2, vec2};
use std::ffi::OsStr;
use std::path::Path;

/// The most a picture gets of the pane's height.
const HEIGHT: f32 = 120.0;

pub(super) struct Preview {
    path: PathBuf,
    /// None while it is loading.
    result: Option<Result<(TextureHandle, [f32; 2]), String>>,
}

pub(super) fn is_picture(name: &OsStr) -> bool {
    let extension = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase());
    extension.is_some_and(|e| ["png", "jpg", "jpeg", "webp", "gif"].contains(&e.as_str()))
}

impl Picker {
    /// Follows the selection.
    pub(super) fn update_preview(&mut self) {
        let mut chosen = self.model.chosen();
        let first = chosen.next().filter(|e| !e.dir && is_picture(&e.name));
        let wanted = first.filter(|_| chosen.next().is_none()).map(|e| self.model.folder().join(&e.name));
        drop(chosen);
        if self.preview.as_ref().map(|p| &p.path) != wanted.as_ref() {
            if let Some(path) = &wanted {
                self.ask(Req::Preview(path.clone()));
            }
            self.preview = wanted.map(|path| Preview { path, result: None });
        }
    }

    pub(super) fn previewed(&mut self, path: &Path, result: Result<Picture, String>) {
        if let Some(preview) = self.preview.as_mut().filter(|p| p.path == path) {
            let shown = |p: Picture| (self.ctx.load_texture("preview", p.image, egui::TextureOptions::LINEAR), p.size);
            preview.result = Some(result.map(shown));
        }
    }

    pub(super) fn preview_pane(&self, ui: &mut egui::Ui) {
        let (Some(preview), Some(entry)) = (&self.preview, self.model.chosen().next()) else { return };
        let t = cur();
        let most = vec2(ui.available_width(), HEIGHT);
        let name = entry.name.to_string_lossy();
        let mut size = None;
        match &preview.result {
            Some(Ok((texture, own))) => {
                let shown = texture.resolution_vec2();
                let fit = shown * (most / shown.max(Vec2::splat(1.0))).min_elem().min(1.0);
                ui.vertical_centered(|ui| ui.add(egui::Image::new(texture).fit_to_exact_size(fit).corner_radius(5).alt_text(&*name)));
                size = Some(format!("{} × {}", own[0], own[1]));
            }
            Some(Err(_)) => {
                ui.label(RichText::new("This picture can't be shown").color(t.error));
            }
            None => {
                let (rect, _) = ui.allocate_exact_size(most, egui::Sense::hover());
                ui.painter().rect_filled(rect, 5.0, t.surface);
            }
        }
        ui.add_space(6.0);
        ui.add(egui::Label::new(&*name).wrap());
        for line in size.into_iter().chain([size_text(entry), modified(entry)]) {
            ui.label(RichText::new(line).size(12.0).color(t.subtle));
        }
    }
}
