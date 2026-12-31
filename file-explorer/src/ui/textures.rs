//! What an entry is drawn with: its thumbnail, or its type's icon from the icon theme. The icons are
//! asked of the worker when they are first drawn, and kept.

use std::collections::HashMap;
use std::path::Path;

use eframe::egui::emath::GuiRounding;
use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle, TextureId, TextureOptions, pos2};
use rustop_common::cur;
use rustop_common::dialog::files::icon_in;
use rustop_common::dialog::picture::fit;

use crate::entry::{Entry, Kind};
use crate::mime::{self, Db};
use crate::thumbs::Thumbs;
use crate::worker::{IconKey, Req, Requests};

/// More than this, and those that are not drawn now go.
const MOST: usize = 300;

pub struct Icons {
    requests: Requests,
    /// The scheme's kind that they are all for.
    dark: bool,
    known: HashMap<IconKey, Icon>,
    pub thumbs: Thumbs,
}

struct Icon {
    /// None until it is loaded, and for good if no theme has it.
    texture: Option<TextureHandle>,
    /// The pass it was last drawn in.
    used: u64,
}

impl Icons {
    pub fn new(requests: Requests, thumbs: Thumbs) -> Icons {
        Icons { requests, dark: cur().dark, known: HashMap::new(), thumbs }
    }

    /// The first of `names` that a theme has, `px` pixels a side; None until the worker has loaded
    /// it. It is known by the first name, which the others are to follow from.
    pub fn get(&mut self, ctx: &egui::Context, names: &[String], px: u32) -> Option<TextureId> {
        let dark = cur().dark;
        if dark != self.dark {
            self.known.clear();
            self.dark = dark;
        }
        let now = ctx.cumulative_pass_nr();
        let key = (names.first()?.clone(), px, dark);
        if !self.known.contains_key(&key) {
            if self.known.len() >= MOST {
                self.known.retain(|_, icon| icon.used + 1 >= now);
            }
            self.requests.send(Req::Icon(key.clone(), names.to_vec()));
        }
        let icon = self.known.entry(key).or_insert(Icon { texture: None, used: now });
        icon.used = now;
        icon.texture.as_ref().map(|texture| texture.id())
    }

    /// The worker's answer; dropped if the icon is no longer wanted.
    pub fn loaded(&mut self, ctx: &egui::Context, key: &IconKey, image: Option<ColorImage>) {
        if let Some(icon) = self.known.get_mut(key) {
            icon.texture = image.map(|image| ctx.load_texture(&key.0, image, TextureOptions::LINEAR));
        }
    }

    /// Paints an icon in `square`; until it is loaded, and if there is none, the picker's shape of
    /// a folder or a file in `ink`.
    pub fn paint(&mut self, ui: &egui::Ui, names: &[String], square: Rect, folder: bool, ink: Color32) {
        let scale = ui.ctx().pixels_per_point();
        let square = square.round_to_pixels(scale);
        match self.get(ui.ctx(), names, (square.width() * scale).round() as u32) {
            Some(texture) => drop(ui.painter().image(texture, square, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE)),
            None => icon_in(ui.painter(), square, folder, ink),
        }
    }

    /// Paints an entry's thumbnail in the middle of `room`, in its own shape and no larger than it
    /// is; false if it has none, or none yet.
    pub fn thumbnail(&mut self, ui: &egui::Ui, e: &Entry, room: Rect) -> bool {
        let px = (room.size().max_elem() * ui.ctx().pixels_per_point()).round() as u32;
        self.thumbnail_of(ui, e, room, px)
    }

    /// The same, of the thumbnail for `px` pixels a side.
    pub fn thumbnail_of(&mut self, ui: &egui::Ui, e: &Entry, room: Rect, px: u32) -> bool {
        let scale = ui.ctx().pixels_per_point();
        let Some(picture) = self.thumbs.get(e, &mime::of(e), px) else { return false };
        let rect = Rect::from_center_size(room.center(), fit(picture.size / scale, room.size())).round_to_pixels(scale);
        ui.painter().image(picture.id, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        true
    }

    /// Paints an entry in `square`: its thumbnail, or else its icon.
    pub fn entry(&mut self, ui: &egui::Ui, e: &Entry, square: Rect, ink: Color32) {
        if !self.thumbnail(ui, e, square) {
            self.paint(ui, &of(e), square, e.kind == Kind::Folder, ink);
        }
    }
}

/// The names of an entry's icon, the best first.
pub fn of(e: &Entry) -> Vec<String> {
    if e.kind == Kind::Folder { folder_icon(&e.path) } else { Db::system().icons(&mime::of(e)) }
}

/// The names of a folder's icon: some in the home folder have their own.
pub fn folder_icon(path: &Path) -> Vec<String> {
    special(path, &rustop_common::home_dir()).into_iter().chain(["folder"]).map(str::to_owned).collect()
}

// shortcut: by their English names, not by user-dirs.dirs, which only the worker may read; pass the sidebar's places in if other names are used.
fn special(path: &Path, home: &Path) -> Option<&'static str> {
    if path == home {
        return Some("user-home");
    }
    if path == Path::new("/") {
        return Some("folder-root");
    }
    let name = path.strip_prefix(home).ok()?.to_str()?;
    Some(match name {
        "Desktop" => "user-desktop",
        "Documents" => "folder-documents",
        "Downloads" => "folder-download",
        "Music" => "folder-music",
        "Pictures" => "folder-pictures",
        "Public" => "folder-publicshare",
        "Templates" => "folder-templates",
        "Videos" => "folder-videos",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_their_own() {
        let icon = |path: &str| special(path.as_ref(), "/home/m".as_ref());
        assert_eq!(["/home/m", "/", "/home/m/Downloads", "/home/m/Documents"].map(icon), [Some("user-home"), Some("folder-root"), Some("folder-download"), Some("folder-documents")]);
        assert_eq!(["/home/m/x", "/home/m/x/Downloads", "/srv/Downloads", "/home"].map(icon), [None; 4]);
        assert_eq!(folder_icon("/nowhere".as_ref()), ["folder"]);
    }

    #[test]
    fn an_icon_is_asked_for_once_and_not_all_are_kept() {
        let ctx = egui::Context::default();
        let nowhere = std::path::PathBuf::from("/nonexistent");
        let (requests, replies) = crate::worker::spawn(ctx.clone(), rustop_common::dialog::files::Roots { home: nowhere.clone(), config: nowhere.clone(), state: nowhere.clone() });
        let mut icons = Icons::new(requests, Thumbs::new(ctx.clone(), nowhere, &Default::default()));
        let get = |icons: &mut Icons, name: &str, px| icons.get(&ctx, &[format!("/nonexistent/{name}")], px);
        assert_eq!([get(&mut icons, "a", 16), get(&mut icons, "a", 16), get(&mut icons, "a", 32)], [None; 3]);
        for px in [16, 32] {
            let Ok(crate::worker::Reply::Icon(key, None)) = replies.recv_timeout(std::time::Duration::from_secs(10)) else { panic!("no answer") };
            assert_eq!(key.1, px);
            icons.loaded(&ctx, &key, Some(ColorImage::filled([px as usize; 2], Color32::RED)));
        }
        assert!(replies.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "asked for twice");
        assert!(get(&mut icons, "a", 16).is_some() && get(&mut icons, "a", 32) != get(&mut icons, "a", 16));
        // Those drawn now stay, however many; the others go once there are too many.
        for i in 0..MOST {
            get(&mut icons, &i.to_string(), 16);
        }
        assert_eq!(icons.known.len(), MOST + 2);
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        }
        get(&mut icons, "b", 16);
        assert_eq!(icons.known.len(), 1);
    }
}
