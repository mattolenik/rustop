//! The pane at the right: what is selected, large, and its facts; with nothing selected the folder's.

use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use eframe::egui::{self, FontId, Label, RichText, ScrollArea, vec2};
use rustop_common::cur;
use crate::names::items as items_text;
use rustop_common::dialog::files::{bytes_text, date_text, unix_seconds};

use super::textures::{self, Icons};
use crate::entry::{Entry, Kind};
use crate::pane::Pane;
use crate::worker::Facts;

/// A narrower window has no preview.
pub const NARROW: f32 = 900.0;
/// The icon's side, where there is no picture.
const ICON: f32 = 96.0;
/// How much of the pane's height is for the picture or the text.
const UPPER: f32 = 0.55;

/// How wide the pane is in a window of this width.
pub fn width(window: f32) -> f32 {
    (window * 0.24).round().clamp(240.0, 420.0)
}

/// What the worker found out about what is shown.
#[derive(Default)]
pub struct Preview {
    /// The path, and the listing it was asked with: a folder that is read again has its facts read again.
    asked: Option<(PathBuf, Instant)>,
    facts: Option<Facts>,
}

/// Whether a file of this type has a size in pixels that the worker reads.
fn is_picture(mime: &str) -> bool {
    mime.starts_with("image/") && mime != "image/svg+xml"
}

/// The one entry that is selected. `selected` is everywhere `Pane::selected`, which is asked once a frame.
fn chosen<'a>(pane: &'a Pane, selected: &[usize]) -> Option<&'a Entry> {
    match selected {
        [i] => Some(&pane.entries()[*i]),
        _ => None,
    }
}

impl Preview {
    /// Of a file that nothing more was asked about: its picture or its icon, and what is listed of it.
    pub fn plain() -> Preview {
        Preview { facts: Some(Facts::default()), ..Preview::default() }
    }

    /// The path to ask the worker about, if it is another one than before.
    pub fn follow(&mut self, pane: &Pane, selected: &[usize]) -> Option<PathBuf> {
        let path = if selected.len() > 1 { None } else { chosen(pane, selected).map(|e| e.path.as_path()).or(pane.place().folder()) };
        let Some(path) = path else {
            *self = Preview::default();
            return None;
        };
        if self.asked.as_ref().is_some_and(|(was, when)| was == path && *when == pane.asked) {
            return None;
        }
        if self.asked.as_ref().is_none_or(|(was, _)| was != path) {
            self.facts = None;
        }
        self.asked = Some((path.into(), pane.asked));
        Some(path.into())
    }

    /// The worker's answer; dropped if something else is shown by now.
    pub fn found(&mut self, path: &PathBuf, facts: Facts) {
        if self.asked.as_ref().is_some_and(|(asked, _)| asked == path) {
            self.facts = Some(facts);
        }
    }

    /// The name, and the lines under it.
    pub fn lines(&self, pane: &Pane, selected: &[usize], title: &str) -> (String, Vec<String>) {
        let facts = self.facts.as_ref();
        if selected.len() > 1 {
            return (items_text(selected.len() as u64), pane.selected_bytes().map(bytes_text).into_iter().collect());
        }
        let Some(e) = chosen(pane, selected) else {
            let items = (!pane.loading() && pane.error().is_none()).then(|| items_text(pane.entries().len() as u64));
            let free = facts.and_then(|f| f.free).map(|free| format!("{} free", bytes_text(free)));
            return (title.into(), items.into_iter().chain(free).collect());
        };
        let size = match e.kind {
            Kind::Folder => facts.and_then(|f| f.items).map(items_text),
            // A link's own is that of the path in it.
            Kind::File if e.link.is_none() => Some(bytes_text(e.size)),
            _ => None,
        };
        let now = unix_seconds(SystemTime::now());
        let date = |what: &str, at: Option<SystemTime>| at.map(|at| format!("{what} {}", date_text(unix_seconds(at), now)));
        let mut lines = vec![std::iter::once(pane.kind(e)).chain(size).collect::<Vec<_>>().join(" · ")];
        // A picture's line has its place before the worker has said how large it is: those under it stay where they are.
        let unknown = || (facts.is_none() && self.asked.is_some() && is_picture(&crate::mime::of(e))).then(|| " ".into());
        lines.extend(facts.and_then(|f| f.pixels).map(|[w, h]| format!("{w} × {h} pixels")).or_else(unknown));
        lines.extend(date("Modified", e.modified));
        lines.extend(date("Created", e.created));
        lines.extend(e.link.as_ref().map(|to| format!("Points to {}", to.display())));
        (e.name.to_string_lossy().into_owned(), lines)
    }

    /// `title` is what the folder is called.
    pub fn show(&self, ui: &mut egui::Ui, pane: &Pane, selected: &[usize], title: &str, icons: &mut Icons) {
        let t = cur();
        let most = vec2(ui.available_width(), (ui.available_height() * UPPER).min(ui.available_width()));
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // Of several the first's: what is said under it stays where it is as more are selected.
            self.picture(ui, pane, selected.first().map(|&i| &pane.entries()[i]), most, icons);
            ui.add_space(10.0);
            let (name, lines) = self.lines(pane, selected, title);
            ui.add(Label::new(RichText::new(name).color(t.text)).wrap());
            ui.add_space(2.0);
            for line in lines {
                ui.add(Label::new(RichText::new(line).size(12.0).color(t.subtle)).wrap());
            }
        });
    }

    /// The start of a text, else the thumbnail, else the icon.
    fn picture(&self, ui: &mut egui::Ui, pane: &Pane, chosen: Option<&Entry>, most: egui::Vec2, icons: &mut Icons) {
        let t = cur();
        let (rect, _) = ui.allocate_exact_size(most, egui::Sense::hover());
        if let Some(text) = self.facts.as_ref().and_then(|facts| facts.text.as_ref()) {
            ui.painter().rect_filled(rect, 5.0, t.surface);
            let inside = rect.shrink(8.0);
            let galley = ui.painter().layout(text.clone(), FontId::monospace(11.0), t.on(t.surface, t.text), inside.width());
            ui.painter().with_clip_rect(inside.intersect(ui.clip_rect())).galley(inside.min, galley, t.text);
            return;
        }
        let square = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(ICON.min(rect.size().min_elem())));
        match chosen {
            Some(e) if icons.thumbnail(ui, e, rect) => {}
            // (At once, though the picture or a text may yet come in its place: an empty space would flicker more.)
            Some(e) => icons.paint(ui, &textures::of(e), square, e.kind == Kind::Folder, if e.kind == Kind::Folder { t.accent } else { t.subtle }),
            None => icons.paint(ui, &pane.place().folder().map_or_else(|| vec!["folder".into()], textures::folder_icon), square, true, t.accent),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::Mods;
    use crate::place::Place;

    #[test]
    fn a_picture_s_lines_do_not_move_when_its_size_is_known() {
        let place = Place::Folder("/d".into());
        let mut pane = Pane::new(place.clone());
        pane.loaded(&place, Ok(["a.jpg", "b.txt", "c.svg"].map(|name| Entry::bare(format!("/d/{name}").into(), Kind::File)).to_vec()));
        let mut preview = Preview::default();
        // What the pane says of the entry `i` once it is selected and asked about.
        fn lines(preview: &mut Preview, pane: &mut Pane, i: usize) -> Vec<String> {
            pane.click(i, Mods::default());
            preview.follow(pane, &pane.selected());
            preview.lines(pane, &pane.selected(), "d").1
        }
        // The line is there, empty, until the worker has answered.
        let waiting = lines(&mut preview, &mut pane, 0);
        assert_eq!((waiting.len(), waiting[1].as_str()), (2, " "));
        preview.found(&"/d/a.jpg".into(), Facts { pixels: Some([640, 480]), ..Facts::default() });
        let known = preview.lines(&pane, &pane.selected(), "d").1;
        assert_eq!((known.len(), known[1].as_str()), (2, "640 × 480 pixels"));
        // What has no such size has no such line, before or after; nor has what was never asked about (Quick Look's).
        assert_eq!((lines(&mut preview, &mut pane, 1).len(), lines(&mut preview, &mut pane, 2).len()), (1, 1));
        pane.click(0, Mods::default());
        assert_eq!(Preview::default().lines(&pane, &pane.selected(), "d").1.len(), 1);
    }
}
