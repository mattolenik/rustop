//! The list view: a table of the pane's entries, a line each.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Rect, ScrollArea, Sense, Stroke, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{bytes_text, date_text, unix_seconds};
use rustop_common::dialog::list::{cell, header, row_height};

use super::items::{self, Drawn};
use super::menu::{self, MenuItem};
use super::textures::Icons;
use crate::cmd::Cmd;
use crate::entry::{self, Entry, Kind};
use crate::mime;
use crate::names::items as items_text;
use crate::order::SortKey;
use crate::pane::{HUGE, Pane, Row, ZOOMS};
use crate::place::Place;

/// Left and right of a row's cells, and between them.
pub const PAD: f32 = 8.0;
const BETWEEN: f32 = 12.0;
/// The name's cell has what the others leave, but no less than this, and no more than it is given, or than the
/// longest name listed needs if that is more: in a wide window the others stay near the names, and no name is cut
/// off beside empty space.
const NAME: &str = "Name";
const NAME_LEAST: f32 = 150.0;
const NAME_WIDTH: f32 = 560.0;
/// How narrow and how wide a column can be made.
const WIDTHS: std::ops::RangeInclusive<f32> = 40.0..=1000.0;
/// The icons' sides, for each zoom: those that Breeze draws, but for one.
pub const ICONS: [f32; ZOOMS] = [16.0, 22.0, 24.0, 28.0, 32.0];
/// Between an icon and the name.
pub const GAP: f32 = 8.0;

/// A column beside the name's.
struct Column {
    title: &'static str,
    key: SortKey,
    /// At first, until it is dragged.
    width: f32,
    when: When,
}

#[derive(PartialEq)]
enum When {
    /// Unless it is taken away.
    AtFirst,
    Chosen,
    /// By itself: among files of many folders, and in the Trash.
    Gathered,
    Trashed,
    /// In Recent.
    Used,
}

/// From left to right: where there is no room for all, the last go first.
const COLUMNS: [Column; 10] = [
    Column { title: "Location", key: SortKey::Location, width: 220.0, when: When::Gathered },
    // With Deleted beside it in a window 700 wide.
    Column { title: "From", key: SortKey::Location, width: 130.0, when: When::Trashed },
    Column { title: "Deleted", key: SortKey::Deleted, width: 104.0, when: When::Trashed },
    Column { title: "Used", key: SortKey::Deleted, width: 104.0, when: When::Used },
    // Room for `200,000 items`.
    Column { title: "Size", key: SortKey::Size, width: 104.0, when: When::AtFirst },
    Column { title: "Modified", key: SortKey::Modified, width: 104.0, when: When::AtFirst },
    Column { title: "Kind", key: SortKey::Kind, width: 150.0, when: When::AtFirst },
    Column { title: "Created", key: SortKey::Created, width: 104.0, when: When::Chosen },
    Column { title: "Permissions", key: SortKey::Permissions, width: 84.0, when: When::Chosen },
    Column { title: "Owner", key: SortKey::Owner, width: 80.0, when: When::Chosen },
];

/// The columns shown and their widths, as `State::columns` has them: the name is always one of
/// them, so without it nothing was ever chosen.
type Saved = Vec<(String, f32)>;

fn width_of(saved: &Saved, title: &str) -> Option<f32> {
    saved.iter().find(|(name, _)| name == title).map(|(_, width)| width.clamp(*WIDTHS.start(), *WIDTHS.end()))
}

fn set_width(saved: &mut Saved, title: &str, width: f32) {
    if width_of(saved, NAME).is_none() {
        *saved = COLUMNS.iter().filter(|c| c.when == When::AtFirst).map(|c| (c.title.into(), c.width)).collect();
        saved.insert(0, (NAME.into(), NAME_WIDTH));
    }
    match saved.iter_mut().find(|(name, _)| name == title) {
        Some((_, to)) => *to = width,
        None => saved.push((title.into(), width)),
    }
}

/// Shows a column, or no longer.
pub fn toggle(saved: &mut Saved, title: &str) {
    let on = shown(saved, &Place::Folder("/".into())).iter().any(|(c, _)| c.title == title);
    let width = COLUMNS.iter().find(|c| c.title == title).map_or(NAME_WIDTH, |c| c.width);
    set_width(saved, title, width);
    if on {
        saved.retain(|(name, _)| name != title);
    }
}

/// The columns of a place, whether there is room for them or not.
fn shown(saved: &Saved, place: &Place) -> Vec<(&'static Column, f32)> {
    let chosen = width_of(saved, NAME).is_some();
    let on = |c: &Column| match c.when {
        When::AtFirst if !chosen => true,
        When::AtFirst | When::Chosen => chosen && width_of(saved, c.title).is_some(),
        When::Gathered => matches!(place, Place::Search { .. } | Place::Recent),
        When::Trashed => *place == Place::Trash,
        When::Used => *place == Place::Recent,
    };
    COLUMNS.iter().filter(|c| on(c)).map(|c| (c, width_of(saved, c.title).unwrap_or(c.width))).collect()
}

/// How a row is divided: the name's width, the columns there is room for, and what is left at the right.
struct Layout {
    name: f32,
    columns: Vec<(&'static Column, f32)>,
    spare: f32,
    /// How much wider the name can get before the first column that is not shown would have room.
    until_next: f32,
}

impl Layout {
    /// With `most` columns at most: while a divider is held none comes back, or it would take the
    /// divider away from under the pointer. `longest` is what the longest name listed needs.
    fn new(row: f32, saved: &Saved, place: &Place, most: usize, longest: f32) -> Layout {
        let mut room = row - 2.0 * PAD - NAME_LEAST;
        let mut columns = shown(saved, place);
        let fit = columns.iter().take_while(|(_, width)| {
            room -= width + BETWEEN;
            room >= 0.0
        });
        let fit = fit.count().min(most);
        let next = columns.get(fit).map(|(_, width)| width + BETWEEN);
        columns.truncate(fit);
        let left = row - 2.0 * PAD - columns.iter().map(|(_, width)| width + BETWEEN).sum::<f32>();
        // A width that the user dragged it to is kept: only the one it has by itself grows with the names.
        let given = width_of(saved, NAME).filter(|width| *width != NAME_WIDTH).unwrap_or(NAME_WIDTH.max(longest));
        let name = left.min(given.max(NAME_LEAST)).max(0.0);
        // Short of it by a point: with all of it there is room.
        let until_next = next.map_or(f32::INFINITY, |next| (NAME_LEAST + next - 1.0 - left).max(0.0));
        Layout { name, columns, spare: left - name, until_next }
    }

    /// The name's cell, and the others'.
    fn cells(&self, row: Rect) -> Vec<Rect> {
        let mut left = row.left() + PAD;
        let widths = std::iter::once(self.name).chain(self.columns.iter().map(|(_, width)| *width));
        widths
            .map(|width| {
                let cell = Rect::from_x_y_ranges(left..=left + width, row.y_range());
                left += width + BETWEEN;
                cell
            })
            .collect()
    }

    /// The divider after the cell `n` is dragged by so much. With room to spare the column before it
    /// changes, and moves those after it. Without, they are all at the right end, and the column
    /// after it changes, at the cost of the name: either way the divider stays under the pointer.
    /// The name gets no wider than leaves a dropped column out, which would come back at its cost.
    fn drag(&self, saved: &mut Saved, n: usize, by: f32) {
        let least = *WIDTHS.start();
        match self.columns.get(n) {
            Some((column, width)) if self.spare <= 0.0 => {
                let most = if n == 0 { self.until_next } else { f32::INFINITY };
                let by = by.max(NAME_LEAST - self.name).min(width - least).min(most);
                set_width(saved, column.title, width - by);
                if n == 0 {
                    set_width(saved, NAME, self.name + by);
                }
            }
            _ if n == 0 => set_width(saved, NAME, (self.name + by.min(self.spare)).max(NAME_LEAST)),
            _ => {
                let (column, width) = &self.columns[n - 1];
                set_width(saved, column.title, (width + by.min(self.spare)).max(least));
            }
        }
    }
}

/// What a view showed that the worker is to find out more about: folders to count, and types to describe.
#[derive(Default)]
pub struct Seen {
    pub folders: Vec<PathBuf>,
    pub types: Vec<String>,
}

/// Draws the entries under their headers, and scrolls as `Pane::scroll` says; `keys`: the pane has the
/// keyboard; `saved` is what columns there are. What is done to the entries is
/// `items::interact`'s; whatever is for the window to do goes to `cmds`.
pub fn show(ui: &mut egui::Ui, pane: &mut Pane, keys: bool, saved: &mut Saved, icons: &mut Icons, cmds: &mut Vec<Cmd>) -> Seen {
    ui.spacing_mut().item_spacing.y = 0.0;
    let side = ICONS[pane.zoom.min(ZOOMS - 1)];
    let longest = side + GAP + longest_name(ui, pane);
    let id = ui.scope_id().with("items");
    let most = headers(ui, pane, saved, longest, menu::GUTTER, cmds);
    ui.add_space(3.0);
    // The rows end short of the scroll handle, which would lie over the end of what is selected else.
    menu::beside_handle(ui);

    let height = row_height(ui).max(side + 4.0);
    let now = unix_seconds(SystemTime::now());
    let (mut seen, mut layout) = (Seen::default(), None);
    // Where the pointer is over the rows or the space beside their names, as the frame before knew it: a row is
    // one thing to click, and lights up as one.
    let pointer = ui.ctx().read_response(id).filter(|space| space.hovered()).and_then(|_| ui.input(|i| i.pointer.hover_pos()));
    let dragging = super::drag::active(ui.ctx());
    let asked = items::rows(ui, ScrollArea::vertical(), id, height, pane, keys, None, 1, |ui, rect, pane, line| {
        let layout = layout.get_or_insert_with(|| Layout::new(rect.width(), saved, pane.place(), most, longest));
        let has = |title: &str| layout.columns.iter().any(|(c, _)| c.title == title);
        let i = match line {
            Row::Header(title) => {
                items::heading(ui, rect.shrink2(vec2(PAD, 0.0)), title);
                return None;
            }
            Row::Item(i) => *i,
        };
        let e = &pane.entries()[i];
        if e.kind == Kind::Folder {
            seen.folders.extend(has("Size").then(|| e.path.clone()));
        } else if has("Kind") {
            seen.types.push(mime::of(e));
        }
        let texts: Vec<String> = layout.columns.iter().map(|(column, _)| text(column, e, pane, now)).collect();
        // While something is dragged over the view only what would take it lights up: a folder.
        let lit = items::lights(ui.ctx()) && !dragging || dragging && e.kind == Kind::Folder && *pane.place() != Place::Trash;
        let over = lit.then(|| pointer.is_some_and(|at| rect.contains(at)));
        let (hit, name) = row(ui, rect, side, items::id(id, e), e, pane.is_selected(i), over, layout, &texts, icons);
        let label = std::iter::once(e.name.to_string_lossy().into_owned()).chain(texts).collect::<Vec<_>>().join(", ");
        Some(Drawn { index: i, rect, hit, whole: true, label, name })
    });
    cmds.extend(asked);
    seen
}

/// How wide the longest name listed is. Which one that is, is looked for once for the entries as they are (not once
/// for each time they are asked for: a frame drawn before the answer would keep the old one's): by its letters, and
/// among more than `pane::HUGE` by its bytes, which is as good where the names are of one script.
fn longest_name(ui: &egui::Ui, pane: &Pane) -> f32 {
    let (id, listing) = (ui.scope_id().with("longest name"), (pane.id(), pane.arranged()));
    let found = ui.data(|d| d.get_temp::<(_, String)>(id)).filter(|(of, _)| *of == listing);
    let (_, name) = found.unwrap_or_else(|| {
        let entries = pane.entries();
        let longest = if entries.len() > HUGE { entries.iter().max_by_key(|e| e.name.len()) } else { entries.iter().max_by_key(|e| e.name.to_string_lossy().chars().count()) };
        let found = (listing, longest.map(|e| e.name.to_string_lossy().into_owned()).unwrap_or_default());
        ui.data_mut(|d| d.insert_temp(id, found.clone()));
        found
    });
    // (As `cell` lays it out, and one point more: what is as wide as its room to a fraction is cut off.)
    ui.painter().layout_no_wrap(name.chars().take(500).collect(), egui::TextStyle::Body.resolve(ui.style()), cur().text).size().x.ceil() + 1.0
}

/// What an entry has in a column.
fn text(column: &Column, e: &Entry, pane: &Pane, now: i64) -> String {
    let date = |at: Option<SystemTime>| at.map(|at| date_text(unix_seconds(at), now)).unwrap_or_default();
    match column.key {
        SortKey::Size => match e.kind {
            Kind::Folder => pane.items(&e.path).map(items_text).unwrap_or_default(),
            Kind::File => bytes_text(e.size),
            Kind::Special => String::new(),
        },
        SortKey::Modified => date(e.modified),
        SortKey::Created => date(e.created),
        SortKey::Deleted => date(e.deleted),
        SortKey::Kind => pane.kind(e),
        // Without a mode its facts could not be read, and then it is not known whose it is either.
        SortKey::Permissions | SortKey::Owner if e.mode == 0 => String::new(),
        SortKey::Permissions => entry::permissions(e.mode),
        SortKey::Owner => entry::owner(e.uid),
        SortKey::Location => e.origin.as_ref().unwrap_or(&e.path).parent().map(|folder| location(folder, pane.place(), &rustop_common::home_dir())).unwrap_or_default(),
        SortKey::Name => String::new(),
    }
}

/// A date of `date_text`'s for a column that is too narrow for it, where it would be cut off in its time: today's is the
/// time, one of this year the day, an older one the month and the year. `today` is `date_text` of now.
fn short_date(date: &str, today: &str) -> String {
    match date.rsplit_once(' ') {
        Some((day, time)) if time.contains(':') => if today.starts_with(day) { time } else { day }.into(),
        Some((day, year)) => format!("{} {year}", day.split(' ').next().unwrap_or_default()),
        None => date.into(),
    }
}

/// Where something that a place gathered from many folders is: among what a search found, from the folder searched
/// on, which is called as its crumb is (every row would begin with the same path else); in Recent and the Trash, the whole path.
fn location(folder: &Path, place: &Place, home: &Path) -> String {
    match place {
        Place::Search { root, .. } => match folder.strip_prefix(root) {
            Ok(inside) if inside.as_os_str().is_empty() => super::title(&Place::Folder(root.clone()), home),
            Ok(inside) => inside.display().to_string(),
            Err(_) => folder_text(folder, home),
        },
        _ => folder_text(folder, home),
    }
}

/// A path that is too long for its cell is cut at its start, before a slash: its end says where the thing is. One
/// folder's name that is too long by itself is left to be cut at its end.
fn tail(path: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(path) {
        return path.into();
    }
    let mut rest = path;
    while let Some((_, after)) = rest.trim_start_matches('/').split_once('/') {
        rest = after;
        let cut = format!("…/{rest}");
        if fits(&cut) || !rest.contains('/') {
            return cut;
        }
    }
    path.into()
}

/// A folder's path as it is typed: what is in the home folder from `~` on.
pub(super) fn folder_text(folder: &Path, home: &Path) -> String {
    match folder.strip_prefix(home) {
        Ok(inside) if inside.as_os_str().is_empty() => "~".into(),
        Ok(inside) if home != Path::new("/") => format!("~/{}", inside.display()),
        _ => folder.display().to_string(),
    }
}

/// The answer is how many columns there may be: while a divider is held, no more than when it was taken. `gutter` is
/// what the rows leave free at their right end.
fn headers(ui: &mut egui::Ui, pane: &Pane, saved: &mut Saved, longest: f32, gutter: f32, cmds: &mut Vec<Cmd>) -> usize {
    let t = cur();
    let held = ui.scope_id().with("columns while a divider is held");
    let most = ui.data(|d| d.get_temp(held)).unwrap_or(usize::MAX);
    let mut now = None;
    let sort = pane.sort();
    ui.scope(|ui| {
        ui.style_mut().text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(11.5));
        let (_, whole) = ui.allocate_space(vec2(ui.available_width(), row_height(ui)));
        // As wide as the rows under them, which leave the scroll handle its room.
        let row = whole.with_max_x(whole.right() - gutter);
        // Beside the headers too a right click has the menu of columns.
        let mut all = ui.interact(row, ui.scope_id().with("headers"), Sense::CLICK);
        let layout = Layout::new(row.width(), saved, pane.place(), most, longest);
        let cells = layout.cells(row);
        let titles = std::iter::once((NAME, SortKey::Name)).chain(layout.columns.iter().map(|(c, _)| (c.title, c.key)));
        for ((name, key), rect) in titles.zip(&cells) {
            let sorted = (sort.key == key).then_some(sort.descending);
            let id = ui.scope_id().with(name);
            if header(ui, id, *rect, name, sorted, key == SortKey::Size) {
                cmds.push(Cmd::SortBy(key));
            }
            all = ui.ctx().read_response(id).into_iter().fold(all, |all, one| all | one);
        }
        for (n, cell) in cells.iter().enumerate() {
            // At the right end there is nothing to drag the last one into.
            if n == layout.columns.len() && layout.spare <= 0.0 {
                continue;
            }
            let x = cell.right() + BETWEEN / 2.0;
            let grip = ui.interact(Rect::from_x_y_ranges(x - 4.0..=x + 4.0, row.y_range()), ui.scope_id().with(("divider", n)), Sense::DRAG);
            if let Some(at) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
                let before = saved.clone();
                layout.drag(saved, n, at.x - x);
                if *saved != before {
                    ui.ctx().request_repaint(); // it may take another frame to get to the pointer
                }
                now = Some(layout.columns.len());
            }
            let ink = if grip.hovered() || grip.dragged() { t.accent } else { t.surface };
            ui.painter().vline(x, row.shrink2(vec2(0.0, 5.0)).y_range(), Stroke::new(1.0, ink));
            grip.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
        }
        ui.painter().hline(whole.x_range(), row.bottom(), Stroke::new(1.0, t.surface));
        // It stays open while columns are ticked, one after the other.
        egui::Popup::context_menu(&all).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            // The text here is as in every other menu.
            ui.reset_style();
            egui::containers::menu::menu_style(ui.style_mut());
            menu::show_kept(ui, &choices(saved), cmds);
        });
    });
    ui.data_mut(|d| match now {
        Some(most) => drop(d.insert_temp(held, most)),
        None => d.remove::<usize>(held),
    });
    now.unwrap_or(usize::MAX)
}

/// The columns to choose from.
fn choices(saved: &Saved) -> Vec<MenuItem> {
    let on = shown(saved, &Place::Folder("/".into()));
    let free = COLUMNS.iter().filter(|c| matches!(c.when, When::AtFirst | When::Chosen));
    free.map(|c| menu::switch(on.iter().any(|(other, _)| other.title == c.title), c.title, Cmd::ToggleColumn(c.title))).collect()
}

/// Paints one entry in `rect`, with the texts of its other cells; `over`: the pointer is beside its name, or None where
/// the row is not to light up under it. The answer
/// is what the item itself is, the icon and the name, which is what is dragged; and all the room the name has.
#[allow(clippy::too_many_arguments)]
fn row(ui: &egui::Ui, rect: Rect, side: f32, id: egui::Id, e: &Entry, selected: bool, over: Option<bool>, layout: &Layout, texts: &[String], icons: &mut Icons) -> (Rect, Rect) {
    let t = cur();
    // How wide the name is, is known once it is laid out, so the row is filled as the pointer was
    // in the frame before.
    let before = ui.ctx().read_response(id);
    let hovered = over.is_some_and(|over| over || before.as_ref().is_some_and(|r| r.hovered()));
    let fill = if selected { t.raised } else if hovered { t.surface } else { t.bg };
    if fill != t.bg {
        ui.painter().rect_filled(rect, 5.0, fill);
    }
    let folder = e.kind == Kind::Folder;
    let name = e.name.to_string_lossy();
    let cells = layout.cells(rect);
    let first = cells[0];
    let ink = if folder { t.accent } else if selected { t.text } else { t.subtle };
    let square = Rect::from_min_size(pos2(first.left(), first.center().y - side / 2.0), vec2(side, side));
    icons.entry(ui, e, square, t.on(fill, ink));
    items::veil(ui, e, square, fill);
    let room = first.with_min_x((square.right() + GAP).min(first.right()));
    let (drawn, elided) = cell(ui, room, &name, items::name_ink(e, fill), false);
    for (((column, _), text), rect) in layout.columns.iter().zip(texts).zip(&cells[1..]) {
        let dated = matches!(column.key, SortKey::Modified | SortKey::Created | SortKey::Deleted);
        let wide = || ui.painter().layout_no_wrap(text.clone(), egui::TextStyle::Body.resolve(ui.style()), t.text).size().x > rect.width();
        let short = (dated && wide()).then(|| {
            let now = unix_seconds(SystemTime::now());
            short_date(text, &date_text(now, now))
        });
        let short = short.or_else(|| (column.key == SortKey::Location && wide()).then(|| tail(text, |path| ui.painter().layout_no_wrap(path.to_owned(), egui::TextStyle::Body.resolve(ui.style()), t.text).size().x <= rect.width())));
        cell(ui, *rect, short.as_ref().unwrap_or(text), t.on(fill, t.subtle), column.key == SortKey::Size);
    }
    if elided && let Some(response) = before {
        response.on_hover_text(name);
    }
    (Rect::from_x_y_ranges(first.left()..=drawn.right(), rect.y_range()), room)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> Place {
        Place::Folder("/d".into())
    }

    fn titles(columns: &[(&Column, f32)]) -> String {
        columns.iter().map(|(c, _)| c.title).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn which_columns_a_place_has() {
        let mut saved = Saved::new();
        assert_eq!(titles(&shown(&saved, &folder())), "Size Modified Kind");
        assert_eq!(titles(&shown(&saved, &Place::Trash)), "From Deleted Size Modified Kind");
        let search = Place::Search { root: "/".into(), text: "x".into(), contents: false };
        assert_eq!([titles(&shown(&saved, &Place::Recent)), titles(&shown(&saved, &search))], ["Location Used Size Modified Kind", "Location Size Modified Kind"]);
        toggle(&mut saved, "Owner");
        toggle(&mut saved, "Created");
        toggle(&mut saved, "Size");
        assert_eq!(titles(&shown(&saved, &folder())), "Modified Kind Created Owner");
        for title in ["Modified", "Kind", "Created", "Owner"] {
            toggle(&mut saved, title);
        }
        assert_eq!((titles(&shown(&saved, &folder())), saved.len()), (String::new(), 1), "none at all is a choice too");
        toggle(&mut saved, "Size");
        assert_eq!(titles(&shown(&saved, &folder())), "Size");
        // What another version wrote, or nonsense, is nothing chosen.
        assert_eq!(titles(&shown(&vec![("Colour".into(), 80.0)], &folder())), "Size Modified Kind");
    }

    #[test]
    fn a_narrow_column_has_a_shorter_date() {
        for (date, want) in [("Dec 31 11:57", "11:57"), ("Dec 30 11:57", "Dec 30"), ("Dec 27 2024", "Dec 2024"), ("", "")] {
            assert_eq!(short_date(date, "Dec 31 14:02"), want);
        }
    }

    #[test]
    fn a_location_in_the_home_folder() {
        for (folder, home, want) in [("/h/a b/c", "/h", "~/a b/c"), ("/h", "/h", "~"), ("/hat", "/h", "/hat"), ("/usr", "/", "/usr")] {
            assert_eq!(folder_text(folder.as_ref(), home.as_ref()), want);
        }
    }

    #[test]
    fn where_a_found_thing_is_is_said_from_the_folder_searched_on() {
        let search = Place::Search { root: "/h/work".into(), text: "x".into(), contents: false };
        for (folder, place, want) in [("/h/work/d012", &search, "d012"), ("/h/work", &search, "work"), ("/h/work/reports/2024", &search, "reports/2024"), ("/h/worker", &search, "~/worker"), ("/h/work/d012", &Place::Recent, "~/work/d012"), ("/h", &Place::Trash, "~"), ("/usr/share", &Place::Recent, "/usr/share")] {
            assert_eq!(location(folder.as_ref(), place, "/h".as_ref()), want, "{folder}");
        }
        // In its column, through `text`: a file in the folder searched, and one deeper.
        let mut pane = Pane::new(search.clone());
        let column = &COLUMNS[0];
        assert_eq!(column.title, "Location");
        let at = |pane: &Pane, path: &str| text(column, &Entry::bare(path.into(), Kind::File), pane, 0);
        assert_eq!([at(&pane, "/h/work/f.txt"), at(&pane, "/h/work/a/b/f.txt")], ["work", "a/b"]);
        pane.go(Place::Recent);
        assert_eq!(at(&pane, "/var/log/f.txt"), "/var/log");
    }

    #[test]
    fn a_long_location_is_cut_at_its_start() {
        // (A letter is as wide as another here.)
        let cut = |path: &str, room: usize| tail(path, |text| text.chars().count() <= room);
        for (path, room, want) in [
            ("~/work/reports/2024", 30, "~/work/reports/2024"),
            ("~/work/reports/2024", 18, "…/reports/2024"),
            ("~/work/reports/2024", 14, "…/reports/2024"),
            ("~/work/reports/2024", 13, "…/2024"),
            ("/usr/share/icons/breeze", 16, "…/icons/breeze"),
            ("/usr/share/icons/breeze", 3, "…/breeze"),
            ("a-single-long-name", 5, "a-single-long-name"),
            ("reports/2024", 12, "reports/2024"),
            (".", 0, "."),
        ] {
            assert_eq!(cut(path, room), want, "{path} in {room}");
        }
    }

    #[test]
    fn columns_without_room_go_from_the_right() {
        let at = |width: f32| {
            let layout = Layout::new(width, &Saved::new(), &folder(), usize::MAX, 0.0);
            let row = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 20.0));
            assert!(layout.cells(row).iter().all(|cell| cell.right() <= width - PAD + 0.01), "{width}: none is cut");
            (titles(&layout.columns), layout.name)
        };
        // 16 at the edges, 150 for the name, and 116, 116 and 162 for the others.
        assert_eq!(at(560.0), ("Size Modified Kind".into(), 150.0));
        assert_eq!(at(559.0), ("Size Modified".into(), 311.0));
        assert_eq!(at(397.0), ("Size".into(), 265.0));
        assert_eq!(at(281.0), ("".into(), 265.0));
        assert_eq!(at(100.0), ("".into(), 84.0));
        assert_eq!(at(2000.0), ("Size Modified Kind".into(), 560.0));
    }

    #[test]
    fn the_name_s_cell_is_as_wide_as_the_longest_name_where_there_is_room() {
        let name = |row: f32, saved: &Saved, longest: f32| {
            let layout = Layout::new(row, saved, &folder(), usize::MAX, longest);
            (layout.name, layout.spare)
        };
        // 2000 less 16 at the edges and 394 for the others leaves 1590.
        assert_eq!(name(2000.0, &Saved::new(), 900.0), (900.0, 690.0));
        assert_eq!(name(2000.0, &Saved::new(), 300.0), (560.0, 1030.0), "no narrower than it is by itself");
        assert_eq!(name(2000.0, &Saved::new(), 5000.0), (1590.0, 0.0), "nor wider than there is room");
        assert_eq!(name(700.0, &Saved::new(), 900.0), (290.0, 0.0));
        // A column shown or hidden writes the name's own width down, and it still grows; dragged, it is the user's.
        let mut saved = Saved::new();
        toggle(&mut saved, "Owner");
        assert_eq!(name(2000.0, &saved, 900.0).0, 900.0);
        Layout::new(2000.0, &saved, &folder(), usize::MAX, 900.0).drag(&mut saved, 0, -100.0);
        assert_eq!((name(2000.0, &saved, 900.0).0, name(2000.0, &saved, 1200.0).0), (800.0, 800.0));
    }

    #[test]
    fn a_divider_stays_under_the_pointer() {
        for (row, name) in [(700.0, "no room to spare"), (1400.0, "room to spare")] {
            let edges = |saved: &Saved| Layout::new(row, saved, &folder(), usize::MAX, 0.0).cells(Rect::from_min_size(pos2(0.0, 0.0), vec2(row, 20.0))).iter().map(|c| c.right()).collect::<Vec<_>>();
            for n in 0..3 {
                for by in [-20.0, 15.0] {
                    let mut saved = Saved::new();
                    let before = edges(&saved);
                    Layout::new(row, &saved, &folder(), usize::MAX, 0.0).drag(&mut saved, n, by);
                    let after = edges(&saved);
                    assert!((after[n] - before[n] - by).abs() < 0.01, "{name}, {n} by {by}: {before:?} {after:?}");
                }
            }
        }
        // Not under 40, and the name not under its least.
        let mut saved = Saved::new();
        for _ in 0..3 {
            Layout::new(700.0, &saved, &folder(), usize::MAX, 0.0).drag(&mut saved, 1, 500.0);
        }
        assert_eq!(width_of(&saved, "Modified"), Some(40.0));
        for _ in 0..3 {
            Layout::new(700.0, &saved, &folder(), usize::MAX, 0.0).drag(&mut saved, 1, -5000.0);
        }
        let layout = Layout::new(700.0, &saved, &folder(), usize::MAX, 0.0);
        assert_eq!((layout.name, titles(&layout.columns)), (NAME_LEAST, "Size Modified Kind".into()));
        // The last one only where there is room.
        let mut saved = Saved::new();
        Layout::new(1400.0, &saved, &folder(), usize::MAX, 0.0).drag(&mut saved, 3, 5000.0);
        assert_eq!(Layout::new(1400.0, &saved, &folder(), usize::MAX, 0.0).spare, 0.0);
        Layout::new(1400.0, &Saved::new(), &folder(), usize::MAX, 0.0).drag(&mut saved, 3, -5000.0);
        assert_eq!(width_of(&saved, "Kind"), Some(40.0));
    }

    #[test]
    fn a_drag_that_makes_room_for_a_dropped_column_keeps_its_divider() {
        for row in [510.0, 520.0, 541.0] {
            for n in [0, 1] {
                let mut saved = Saved::new();
                let place = |layout: &Layout| layout.cells(Rect::from_min_size(pos2(0.0, 0.0), vec2(row, 20.0)))[n].right();
                let before = Layout::new(row, &saved, &folder(), usize::MAX, 0.0);
                assert_eq!(titles(&before.columns), "Size Modified");
                let from = place(&before);
                // A pointer that goes 40 to the right, a point a frame, and the columns held as `headers` does.
                for step in 1..=40 {
                    let layout = Layout::new(row, &saved, &folder(), 2, 0.0);
                    layout.drag(&mut saved, n, from + step as f32 - place(&layout));
                    let layout = Layout::new(row, &saved, &folder(), 2, 0.0);
                    let off = from + step as f32 - place(&layout);
                    // The name's stops where Kind would come back; the other goes with the pointer.
                    assert!(if n == 0 { off >= -0.01 && layout.name >= before.name } else { off.abs() < 0.01 }, "{row} {n} {step}: off by {off}");
                }
                let after = Layout::new(row, &saved, &folder(), usize::MAX, 0.0);
                if n == 0 {
                    assert_eq!((titles(&after.columns), after.name >= before.name), ("Size Modified".into(), true), "{row}: let go, it is no narrower");
                    assert_eq!(width_of(&saved, "Modified").unwrap_or(104.0), 104.0);
                } else {
                    assert_eq!((width_of(&saved, "Size").unwrap_or(104.0), width_of(&saved, "Modified")), (104.0, Some(64.0)), "{row}");
                }
            }
        }
    }
}
