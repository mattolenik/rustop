//! The icon view: a grid of the pane's entries, an icon with the name under it.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{self, Align, Color32, Galley, Rect, ScrollArea, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::list::row_height;

use super::items::{self, Area, Drawn};
use super::textures::Icons;
use crate::cmd::Cmd;
use crate::entry::Kind;
use crate::pane::{Pane, Row, Scroll, ZOOMS};

/// The icons' sides, for each zoom.
pub const SIZES: [f32; ZOOMS] = [48.0, 64.0, 96.0, 128.0, 256.0];
/// A cell is this much wider than its icon, and has room for a name at least: fourteen letters, a camera's
/// `IMG_2041.jpg` on one line.
const BESIDE: f32 = 32.0;
const NARROWEST: f32 = 132.0;
/// Around the tile in a cell, around what is in the tile, and between the icon and the name.
const MARGIN: f32 = 3.0;
const PAD: f32 = 6.0;
const GAP: f32 = 4.0;

/// A line of the grid, from the top of it all.
struct Line {
    top: f32,
    bottom: f32,
    /// A group's heading, or none and a row of cells.
    title: Option<String>,
    /// Of `Pane::entries`.
    items: Range<usize>,
}

/// `cell` and `heading` are their heights.
fn lines(rows: &[Row], columns: usize, cell: f32, heading: f32) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for row in rows {
        let top = lines.last().map_or(0.0, |line| line.bottom);
        match row {
            Row::Header(title) => lines.push(Line { top, bottom: top + heading, title: Some(title.clone()), items: 0..0 }),
            Row::Item(i) => match lines.last_mut().filter(|line| line.title.is_none() && line.items.len() < columns) {
                Some(line) => line.items.end = i + 1,
                None => lines.push(Line { top, bottom: top + cell, title: None, items: *i..i + 1 }),
            },
        }
    }
    lines
}

/// What the view was laid out for last, and the first entry in view: that one stays in view when
/// the cells or the window change their size.
#[derive(Clone, Copy)]
struct Laid {
    columns: usize,
    zoom: usize,
    first: usize,
}

/// Draws the entries in cells, and scrolls as `Pane::scroll` says; as `list::show`.
pub fn show(ui: &mut egui::Ui, pane: &mut Pane, keys: bool, icons: &mut Icons, cmds: &mut Vec<Cmd>) {
    let t = cur();
    let size = SIZES[pane.zoom.min(ZOOMS - 1)];
    let text = ui.text_style_height(&egui::TextStyle::Body);
    let height = 2.0 * (MARGIN + PAD) + size + GAP + 2.0 * text;
    let id = ui.scope_id().with("grid");
    let space = ui.available_rect_before_wrap();
    let to = std::mem::replace(&mut pane.scroll, Scroll::Stay);
    // What room is left over is between the cells: they are no wider for it, and a name is cut where it was.
    let cell_width = (size + BESIDE).max(NARROWEST);
    // In what the scroll handle leaves while there is one, as the list's rows are: a tile is not under it.
    super::menu::beside_handle(ui);
    let columns = (((space.width() - items::gutter(ui, id)) / cell_width) as usize).max(1);
    // Laid out anew only for other entries, or other sizes: it goes through all of them (0.4 ms for 200 000).
    let laid_for = (pane.id(), pane.arranged(), columns, height.to_bits(), row_height(ui).to_bits());
    let laid = ui.data(|d| d.get_temp::<((u64, u64, usize, u32, u32), Arc<Vec<Line>>)>(id.with("lines"))).filter(|(of, _)| *of == laid_for);
    let lines = laid.map(|(_, lines)| lines).unwrap_or_else(|| {
        let lines = Arc::new(lines(pane.rows(), columns, height, row_height(ui)));
        ui.data_mut(|d| d.insert_temp(id.with("lines"), (laid_for, lines.clone())));
        lines
    });
    let line_of = |item: usize| lines.iter().find(|line| line.items.contains(&item));
    let was = ui.data(|d| d.get_temp::<Laid>(id)).filter(|_| to != Scroll::Top);
    let resized = was.filter(|was| (was.columns, was.zoom) != (columns, pane.zoom));
    let mut area = ScrollArea::vertical().id_salt("grid").auto_shrink(false);
    if to == Scroll::Top {
        area = area.vertical_scroll_offset(0.0);
    } else if let Some(n) = resized.and_then(|was| lines.iter().position(|line| line.items.contains(&was.first))) {
        // With its heading, if it is the first under one.
        let above = lines[..n].last().filter(|line| line.title.is_some());
        area = area.vertical_scroll_offset(above.unwrap_or(&lines[n]).top);
    }
    let shown = area.show_viewport(ui, |ui, viewport| {
        let all = ui.max_rect();
        let width = all.width() / columns as f32;
        ui.set_height(lines.last().map_or(0.0, |line| line.bottom));
        let rect = |line: &Line| Rect::from_x_y_ranges(all.x_range(), all.top() + line.top..=all.top() + line.bottom);
        let from = lines.partition_point(|line| line.bottom <= viewport.top());
        let first = lines[from..].iter().find(|line| line.title.is_none()).map_or(0..0, |line| line.items.clone());
        if to == Scroll::Focus
            && let Some(line) = pane.focused().and_then(line_of)
        {
            ui.scroll_to_rect_animation(rect(line), None, egui::style::ScrollAnimation::none());
        }
        // The same one as long as it is in the first line, so that a window made narrow and wide again is where it was.
        let first = was.map(|was| was.first).filter(|item| resized.is_some() || first.contains(item)).unwrap_or(first.start);
        ui.data_mut(|d| d.insert_temp(id, Laid { columns, zoom: pane.zoom, first }));

        let mut drawn = Vec::new();
        for line in lines[from..].iter().take_while(|line| line.top < viewport.bottom()) {
            let row = rect(line);
            if let Some(title) = &line.title {
                items::heading(ui, row.shrink2(vec2(MARGIN + PAD, 0.0)), title);
            }
            for (n, i) in line.items.clone().enumerate() {
                let e = &pane.entries()[i];
                let tile = Rect::from_center_size(pos2(row.left() + (n as f32 + 0.5) * width, row.center().y), vec2(cell_width.min(width), height)).shrink(MARGIN);
                let before = ui.ctx().read_response(items::id(id, e));
                let selected = pane.is_selected(i);
                let fill = if selected { t.raised } else if items::lights(ui.ctx()) && before.as_ref().is_some_and(|r| r.hovered()) { t.surface } else { t.bg };
                if fill != t.bg {
                    ui.painter().rect_filled(tile, 6.0, fill);
                }
                let side = size.min(tile.width() - 2.0 * PAD);
                let square = Rect::from_min_size(pos2(tile.center().x - side / 2.0, tile.top() + PAD), vec2(side, side));
                let folder = e.kind == Kind::Folder;
                icons.entry(ui, e, square, t.on(fill, if folder { t.accent } else { t.subtle }));
                items::veil(ui, e, square, fill);
                let name = crate::names::one_line(&e.name);
                let (galley, whole) = label(ui, &name, tile.width() - 2.0 * PAD, items::name_ink(e, fill));
                let at = pos2(tile.center().x, square.bottom() + GAP);
                let words = galley.rect.translate(at.to_vec2());
                ui.painter().galley(at, galley, t.text);
                if !whole && let Some(response) = before {
                    response.on_hover_text(&name);
                }
                let line = Rect::from_min_size(pos2(tile.left() + PAD, at.y), vec2(tile.width() - 2.0 * PAD, text));
                drawn.push(Drawn { index: i, rect: tile, hit: square.union(words), whole: false, label: name, name: line });
            }
        }
        let page = (space.height() / height) as usize * columns;
        let area = Area { id, rect: space, origin: all.min, columns, page, keys };
        cmds.extend(items::interact(ui, &area, &drawn, pane));
    });
    items::leaves(ui, id, space.width() - shown.inner_rect.width());
}

/// A name in the middle of its cell, on two lines at most, and whether that is all of it. It is broken between words
/// (`split`), and inside one only if that is longer than the cell.
fn label(ui: &egui::Ui, name: &str, width: f32, ink: Color32) -> (Arc<Galley>, bool) {
    let lay = |text: &str, wrap: f32, anywhere: bool| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), ink, wrap);
        job.halign = Align::Center;
        job.wrap.break_anywhere = anywhere;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let line = |text: &str| lay(text, f32::INFINITY, false);
    let fits = |text: &str| line(text).size().x <= width;
    if fits(name) {
        return (line(name), true);
    }
    if let Some(at) = split(name, fits) {
        let (first, second) = (name[..at].trim_end(), &name[at..]);
        let whole = fits(second);
        let second = if whole { second.to_owned() } else { cut(second, fits) };
        return (line(&format!("{first}\n{second}")), whole);
    }
    let whole = lay(name, width, true);
    if whole.rows.len() <= 2 {
        return (whole, true);
    }
    // Both lines full: long names that begin alike would else look the same.
    (lay(&cut(name, |text| lay(text, width, true).rows.len() <= 2), width, true), false)
}

/// Where the second line of a name begins that is too long for one: after a space, a hyphen or an underscore, or before
/// the dot of its extension; of these the last that leaves a first line that `fits`. None if a word is longer than that.
fn split(name: &str, fits: impl Fn(&str) -> bool) -> Option<usize> {
    let dot = name.rfind('.').filter(|dot| *dot > 0 && name.len() - dot <= 9);
    let after = name.char_indices().filter(|(_, c)| matches!(c, ' ' | '-' | '_')).map(|(at, c)| at + c.len_utf8());
    after.chain(dot).filter(|at| *at < name.len() && fits(name[..*at].trim_end())).max()
}

/// As much of a name as fits, with … in place of its middle: the extension, and a little before it, stay.
fn cut(name: &str, fits: impl Fn(&str) -> bool) -> String {
    let all: Vec<char> = name.chars().collect();
    let dot = all.iter().rposition(|c| *c == '.').filter(|dot| *dot > 0 && all.len() - dot <= 8);
    let tail = all.len() - dot.unwrap_or(all.len().saturating_sub(4)).saturating_sub(2);
    let with = |head: usize| all[..head].iter().chain(&['…']).chain(&all[all.len() - tail..]).collect::<String>();
    let (mut most, mut too_many) = (0, all.len() - tail);
    while most + 1 < too_many {
        let head = most.midpoint(too_many);
        if fits(&with(head)) { most = head } else { too_many = head }
    }
    with(most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_in_the_middle() {
        let cut = |name: &str, most: usize| super::cut(name, |text| text.chars().count() <= most);
        assert_eq!(cut("a very long name.txt", 18), "a very long…me.txt");
        assert_eq!(cut("a very long name.txt", 12), "a ver…me.txt");
        assert_eq!(cut("a name without an end", 12), "a nam…an end");
        assert_eq!(cut("grüße aus der ferne.jpeg", 12), "grüß…ne.jpeg");
        assert_eq!(cut("v1.2 a title with a dot early", 12), "v1.2 … early");
        assert_eq!(cut("abc", 0), "…abc", "nothing fits: the end is still there");
        assert_eq!(cut(&"x".repeat(255), 40).chars().count(), 40);
    }

    #[test]
    fn a_name_is_broken_between_its_words() {
        fn split(name: &str, most: usize) -> Option<(&str, &str)> {
            super::split(name, |text| text.chars().count() <= most).map(|at| (name[..at].trim_end(), &name[at..]))
        }
        assert_eq!(split("IMG_2041.jpg", 10), Some(("IMG_2041", ".jpg")), "before the extension, not inside the number");
        assert_eq!(split("IMG_2041.jpg", 6), Some(("IMG_", "2041.jpg")));
        assert_eq!(split("a wide panorama (edited).jpg", 12), Some(("a wide", "panorama (edited).jpg")));
        assert_eq!(split("letter-from-anna.txt", 12), Some(("letter-from-", "anna.txt")));
        assert_eq!(split("grüße aus der ferne.jpeg", 13), Some(("grüße aus der", "ferne.jpeg")));
        // A word longer than the line has no such place, nor has a name that is all extension or ends in its only space.
        assert_eq!((split("panorama.jpg", 6), split(".profile", 3), split("abc ", 3), split("", 3)), (None, None, None, None));
    }

    #[test]
    fn lines_of_cells_under_headings() {
        let shape = |rows: &[Row], columns| lines(rows, columns, 100.0, 20.0).iter().map(|l| (l.top, l.bottom, l.title.clone(), l.items.clone())).collect::<Vec<_>>();
        let items = |range: Range<usize>| range.map(Row::Item);
        assert_eq!(shape(&items(0..5).collect::<Vec<_>>(), 2), [(0.0, 100.0, None, 0..2), (100.0, 200.0, None, 2..4), (200.0, 300.0, None, 4..5)]);
        let grouped: Vec<Row> = [Row::Header("A".into())].into_iter().chain(items(0..3)).chain([Row::Header("B".into())]).chain(items(3..4)).collect();
        assert_eq!(shape(&grouped, 2), [(0.0, 20.0, Some("A".into()), 0..0), (20.0, 120.0, None, 0..2), (120.0, 220.0, None, 2..3), (220.0, 240.0, Some("B".into()), 0..0), (240.0, 340.0, None, 3..4)]);
        assert!(shape(&[], 3).is_empty());
    }
}
