//! Quick Look: the item with the focus, large, over the whole window.

use std::ops::Range;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Event, FontId, Key, Label, Layout, Modifiers, Rect, RichText, ScrollArea, Stroke, Vec2, vec2};
use crate::names::items as items_text;
use rustop_common::dialog::files::{bytes_text, part};
use rustop_common::dialog::picture::{fit, is_svg};
use rustop_common::{MARGIN, WINDOW_BUTTON, close_button, cur};

use super::preview::Preview;
use super::textures::{self, Icons};
use super::{App, SLOW};
use crate::cmd::{self, Cmd};
use crate::entry::{Entry, Kind};
use crate::look::{Ask, Look, Looker, Sum, TEXT};
use crate::mime;
use crate::pane::{Mods, Scroll};
use crate::thumbs::Size;

/// The icon's side, where there is no picture.
const ICON: f32 = 128.0;
/// How far an arrow scrolls a text.
const STEP: f32 = 48.0;

pub struct QuickLook {
    looker: Looker,
    /// What was asked about last: the file with the time and the size it was listed with, the room for it, and when.
    asked: Option<(Entry, Vec2, Instant)>,
    /// What is known of it: the one picture that is kept.
    look: Option<Look>,
    /// It is a text longer than the window, which ↑ and ↓ scroll: else they go on as ← and → do.
    scrolls: bool,
}

impl QuickLook {
    pub fn new(ctx: &egui::Context) -> QuickLook {
        QuickLook { looker: Looker::new(ctx), asked: None, look: None, scrolls: false }
    }

    #[cfg(test)]
    pub fn look(&self) -> Option<&Look> {
        self.look.as_ref()
    }

    /// Asks about `e` if it is another than before or has changed, and a picture again for another `room`, in pixels.
    fn follow(&mut self, e: &Entry, room: Vec2) {
        // First: a picture that comes now may be of a room that the window no longer has.
        self.look = self.looker.found().or(self.look.take());
        let was = self.asked.as_ref();
        let same = was.is_some_and(|(was, ..)| was.path == e.path);
        let resized = was.is_some_and(|(_, had, _)| *had != room) && matches!(self.look, Some(Look::Picture(..)));
        if !same {
            self.look = None;
        }
        // What there was stays until there is something newer.
        if resized || was.is_none_or(|(was, ..)| was != e) {
            self.looker.ask(Ask { path: e.path.clone(), mime: mime::of(e), folder: e.kind == Kind::Folder && e.link.is_none(), room });
            self.asked = Some((e.clone(), room, Instant::now()));
        }
    }
}

/// What is said of a folder: how much it holds, as far as that is known.
pub(super) fn sum_lines(sum: &Sum) -> Vec<String> {
    // Without a folder in it, what is in it is all there is; else the count says which of the two it is.
    let deep = sum.items.is_none_or(|items| items != sum.all);
    let mut lines: Vec<String> = sum.items.map(|items| if deep { format!("{} here, {} with what is inside", items_text(items), crate::names::count(sum.all)) } else { items_text(items) }).into_iter().collect();
    if sum.items.is_some() || !sum.done {
        // Of several things there is no "here".
        let all = if deep && sum.items.is_none() { format!(" in {}", items_text(sum.all)) } else { String::new() };
        lines.push(format!("{}{all}{}", bytes_text(sum.bytes), if sum.done { "" } else { ", still counting…" }));
    }
    match sum.left_out {
        0 => {}
        _ if sum.items.is_none() => lines.push("It can't be read".into()),
        1 => lines.push("1 folder could not be read and is not counted".into()),
        n => lines.push(format!("{} folders could not be read and are not counted", crate::names::count(n))),
    }
    lines
}

/// A text's lines, those longer than `most` letters broken, after a space where there is one. Only the
/// rows in view are laid out: all 256 kB as one label takes 60 MB, which stay with the program.
// shortcut: a letter outside the font that is as wide as two is told by its code alone, so a row of rare ones may be cut off at the edge.
fn rows(text: &str, most: usize) -> Vec<Range<usize>> {
    let wide = |c: char| match c {
        '\t' => 4,
        _ if c >= '\u{1100}' => 2,
        _ => 1,
    };
    let mut rows = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        let (mut width, mut space) = (0, None);
        for (i, c) in line.char_indices().map(|(i, c)| (end - line.len() + i, c)) {
            width += wide(c);
            if width > most && i > start {
                let to = space.take().unwrap_or(i);
                rows.push(start..to);
                start = to;
                width = text[to..i].chars().map(wide).sum::<usize>() + wide(c);
            }
            if c == ' ' || c == '\t' {
                space = Some(i + 1);
            }
        }
        rows.push(start..end);
        start = end + 1;
    }
    rows
}

impl App {
    /// The keys while it is open, which are all its own. The answer is how far a text is to be scrolled.
    fn look_keys(&mut self, ui: &egui::Ui) -> f32 {
        let mut pressed = Vec::new();
        ui.input_mut(|i| {
            i.events.retain(|event| match event {
                Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    pressed.push((*key, *modifiers, *repeat));
                    false
                }
                Event::Text(_) => false,
                _ => true,
            });
        });
        let page = (ui.max_rect().height() - 3.0 * STEP).max(STEP);
        let mut scroll = 0.0;
        let scrolls = self.quick.as_ref().is_some_and(|quick| quick.scrolls);
        for (key, modifiers, repeat) in pressed {
            if cmd::for_key(key, modifiers) == Some(Cmd::Quit) {
                self.run(Cmd::Quit);
            }
            if modifiers != Modifiers::NONE {
                continue;
            }
            match key {
                Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown if !scrolls || matches!(key, Key::ArrowLeft | Key::ArrowRight) => {
                    let pane = self.tabs.pane_mut();
                    pane.step(if matches!(key, Key::ArrowLeft | Key::ArrowUp) { -1 } else { 1 }, Mods::default());
                    pane.scroll = Scroll::Focus;
                }
                Key::ArrowUp => scroll += STEP,
                Key::ArrowDown => scroll -= STEP,
                Key::PageUp => scroll += page,
                Key::PageDown => scroll -= page,
                Key::Home => scroll = f32::INFINITY,
                Key::End => scroll = f32::NEG_INFINITY,
                // Not again while the key that opened it is held down.
                Key::Space | Key::Escape if !repeat => self.quick = None,
                Key::Enter if !repeat => {
                    self.quick = None;
                    // What is shown, and not what else is selected.
                    let shown = self.tabs.pane().focused();
                    self.or_say_not_given(|app| app.open_entries(shown.as_slice()));
                }
                _ => {}
            }
        }
        scroll
    }

    /// Draws it in place of everything else in the window. False if it is closed, and the window is to be drawn.
    pub(super) fn look(&mut self, ui: &mut egui::Ui) -> bool {
        // Under a sheet it keeps what it shows: the keys are the sheet's.
        let scroll = if self.sheet.is_some() { 0.0 } else { self.look_keys(ui) };
        let pane = self.tabs.pane();
        // Nothing is left to look at once the file is gone.
        let Some(e) = pane.focused().filter(|&i| pane.is_selected(i)).map(|i| pane.entries()[i].clone()) else {
            self.quick = None;
            return false;
        };
        let Some(quick) = &mut self.quick else { return false };
        let t = cur();
        let (top, body) = ui.max_rect().split_top_bottom_at_y(ui.max_rect().top() + WINDOW_BUTTON + 2.0 * MARGIN);
        let body = body.shrink(MARGIN);
        quick.follow(&e, body.size() * ui.ctx().pixels_per_point());

        // The kind and the size, the dates, where a link points: as in the preview, of this one entry.
        let (name, mut lines) = Preview::default().lines(pane, &[pane.focused().unwrap_or(0)], "");
        match &quick.look {
            Some(Look::Folder(sum)) => {
                lines.splice(1..1, sum_lines(sum));
            }
            Some(Look::Picture(size, _)) if !is_svg(e.name.as_ref()) => lines[0].push_str(&format!(" · {} × {} pixels", size.x, size.y)),
            Some(Look::Text(_, true)) => lines[0].push_str(&format!(" · the first {}", bytes_text(TEXT))),
            _ => {}
        }
        let (mut close, mut scrolls) = (false, false);
        ui.painter().rect_filled(ui.max_rect(), 0.0, t.bg);
        part(ui, "quick look's name", top.shrink(MARGIN), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = close_button(ui).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = MARGIN;
                    // The name first: what is said of it has what is left.
                    ui.add(Label::new(RichText::new(&name).color(t.text)).truncate());
                    if ui.available_width() > 60.0 {
                        ui.add(Label::new(RichText::new(&lines[0]).size(12.0).color(t.subtle)).truncate());
                    }
                });
            });
        });
        ui.painter().hline(top.x_range(), top.bottom(), Stroke::new(1.0, t.surface));
        part(ui, "quick look", body, |ui| match &quick.look {
            Some(Look::Picture(size, tiles)) => {
                let scale = ui.ctx().pixels_per_point();
                tiles.paint(ui.painter(), Rect::from_center_size(body.center(), fit(*size / scale, body.size())));
            }
            Some(Look::Text(text, _)) => {
                ui.spacing_mut().item_spacing.y = 0.0;
                let font = FontId::monospace(13.0);
                let letter = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
                // As high as a line is drawn, which is in whole pixels: the font's own height is a fraction less.
                let height = ui.painter().layout_no_wrap("0".into(), font.clone(), t.text).size().y;
                let rows = rows(text, ((ui.available_width() - MARGIN) / letter) as usize);
                // Whole lines only: the last is not cut off at the window's edge, nor by a key that scrolls.
                let whole = |points: f32| (points / height).trunc() * height;
                let out = ScrollArea::vertical().id_salt(&e.path).auto_shrink(false).max_height(whole(ui.available_height())).show_rows(ui, height, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        ui.add(Label::new(RichText::new(&text[row.clone()]).font(font.clone()).color(t.text)).extend());
                    }
                    if scroll != 0.0 {
                        ui.scroll_with_delta_animation(vec2(0.0, whole(scroll.clamp(-1e7, 1e7))), egui::style::ScrollAnimation::none());
                    }
                });
                scrolls = out.content_size.y > out.inner_rect.height() + 1.0;
            }
            Some(Look::Folder(_)) => facts(ui, &e, &name, &lines, None, &mut self.icons),
            Some(Look::Nothing(why)) => {
                // A video's thumbnail is one frame of it, which is said under it: nothing plays here.
                let still = mime::of(&e).starts_with("video/");
                let room = if still { body.with_max_y(body.bottom() - 22.0) } else { body };
                if !self.icons.thumbnail_of(ui, &e, room, Size::XXLarge.pixels()) {
                    facts(ui, &e, &name, &lines, why.as_deref(), &mut self.icons);
                } else if still {
                    ui.painter().text(body.center_bottom(), egui::Align2::CENTER_BOTTOM, "A frame of the video", FontId::proportional(12.0), t.dim);
                }
            }
            // Its icon from the first frame, in place of an empty window: the picture or the text takes its place.
            None => {
                let waited = quick.asked.as_ref().map_or(Duration::ZERO, |(.., since)| since.elapsed());
                match SLOW.checked_sub(waited) {
                    Some(left) => ui.ctx().request_repaint_after(left),
                    None => drop(ui.painter().text(body.center_bottom(), egui::Align2::CENTER_BOTTOM, "Reading…", FontId::proportional(12.0), t.dim)),
                }
                facts(ui, &e, &name, &lines, None, &mut self.icons);
            }
        });
        quick.scrolls = scrolls;
        if close {
            self.quick = None;
            ui.ctx().request_repaint();
        }
        self.describe([mime::of(&e)]);
        true
    }
}

/// The icon, and what is known of the item, in the middle.
fn facts(ui: &mut egui::Ui, e: &Entry, name: &str, lines: &[String], why: Option<&str>, icons: &mut Icons) {
    let t = cur();
    let folder = e.kind == Kind::Folder;
    let line = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
    let height = ICON + (lines.len() + 2) as f32 * line;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(((ui.available_height() - height) / 2.0).max(0.0));
            let (square, _) = ui.allocate_exact_size(Vec2::splat(ICON), egui::Sense::hover());
            icons.paint(ui, &textures::of(e), square, folder, if folder { t.accent } else { t.subtle });
            ui.add_space(8.0);
            ui.add(Label::new(RichText::new(name).color(t.text)).wrap());
            for line in lines {
                ui.add(Label::new(RichText::new(line).size(12.0).color(t.subtle)).wrap());
            }
            if let Some(why) = why {
                ui.add(Label::new(RichText::new(why).size(12.0).color(t.error)).wrap());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_are_broken() {
        let rows = |text: &str, most| super::rows(text, most).into_iter().map(|row| text[row].to_owned()).collect::<Vec<_>>();
        assert_eq!(rows("one two\n\nthree", 20), ["one two", "", "three"]);
        assert_eq!(rows("one two three four", 9), ["one two ", "three ", "four"]);
        assert_eq!(rows("abcdefgh ij", 3), ["abc", "def", "gh ", "ij"]);
        assert_eq!(rows("a\tbc\n漢字漢字ü", 5), ["a\t", "bc", "漢字", "漢字ü"]);
        assert_eq!(rows("ab\n", 0), ["a", "b", ""], "a window with no room");
    }

    #[test]
    fn a_picture_is_asked_for_again_as_soon_as_it_comes_too_small() {
        let file = std::env::temp_dir().join(format!("file-explorer-quicklook-{}.png", std::process::id()));
        crate::thumbs::write(&file, &egui::ColorImage::filled([300, 200], egui::Color32::RED), &crate::thumbs::Meta { uri: String::new(), mtime: 0, size: None }).unwrap();
        let e = crate::entry::read(&file).unwrap();
        let mut quick = QuickLook::new(&egui::Context::default());
        quick.follow(&e, vec2(30.0, 30.0));
        // The window is larger before the picture has come.
        while quick.look.is_none() {
            std::thread::sleep(Duration::from_millis(1));
            quick.follow(&e, vec2(90.0, 90.0));
        }
        std::fs::remove_file(&file).unwrap();
        assert_eq!(quick.asked.map(|(_, room, _)| room), Some(vec2(90.0, 90.0)));
    }

    #[test]
    fn what_is_said_of_a_folder() {
        let sum = |items, all, bytes, left_out, done| sum_lines(&Sum { items, all, bytes, left_out, done }).join(" | ");
        assert_eq!(sum(None, 40, 1000, 0, false), "1 kB in 40 items, still counting…");
        assert_eq!(sum(Some(3), 40, 1000, 0, false), "3 items here, 40 with what is inside | 1 kB, still counting…");
        assert_eq!(sum(Some(3), 60, 2000, 1, true), "3 items here, 60 with what is inside | 2 kB | 1 folder could not be read and is not counted");
        assert_eq!(sum(Some(1), 1, 2000, 0, true), "1 item | 2 kB");
        assert_eq!(sum(None, 0, 0, 1, true), "It can't be read");
    }
}
