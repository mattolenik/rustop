//! The view of columns: a folder of the way to the place in each, then the selected folder, or what the
//! preview has of a selected file. Which columns there are is the pane's (`Pane::columns`).

use std::ops::RangeInclusive;

use eframe::egui::{self, Event, Id, Key, Modifiers, Rect, ScrollArea, Stroke, pos2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::part;
use rustop_common::dialog::list::{cell, row_height};

use super::items::{self, Area, Drawn};
use super::list::{GAP, ICONS, PAD};
use super::preview::Preview;
use super::rename;
use super::textures::Icons;
use super::{App, title, unread};
use crate::cmd::Cmd;
use crate::entry::{Entry, Kind};
use crate::pane::{Pane, Row, Scroll, ZOOMS};
use crate::place::Place;
use crate::worker::Req;

/// A column's width, and that of the preview after the last: it has what room there is.
const WIDTH: f32 = 220.0;
const PREVIEW: RangeInclusive<f32> = WIDTH..=420.0;

/// How the columns were laid out last.
#[derive(Clone)]
struct Laid {
    places: Vec<Place>,
    /// Which of them had the focus.
    own: usize,
    preview: bool,
    room: f32,
    /// How far they are scrolled, and can be.
    offset: f32,
    most: f32,
    /// They changed, or a key moved the focus, and the last is to be brought into view.
    due: bool,
    /// When a button of the pointer was pressed last.
    pressed: f64,
}

impl App {
    /// Draws the pane `i` in columns; as `list::show`.
    pub(super) fn columns(&mut self, ui: &mut egui::Ui, i: usize, focused: bool, cmds: &mut Vec<Cmd>) {
        let t = cur();
        // Of one that is starting it is not known yet what it shows. A column that goes takes a name that waits in it
        // with it: that is going to another folder. (Only then is that looked for: it goes through all that is listed.)
        let look = |app: &mut App| {
            let pane = &mut app.tabs.shown_mut().panes[i];
            if pane.starting { Vec::new() } else { pane.wanted(&app.roots.home) }
        };
        let drops = self.tabs.shown().panes[i].drops_a_column(&self.roots.home);
        let wanted = if drops { self.or_say_not_given(look) } else { look(self) };
        if !wanted.is_empty() {
            let order = self.tabs.shown().panes[i].order();
            wanted.into_iter().for_each(|(id, place)| self.requests.send(Req::List(id, place, order)));
            self.watch();
        }
        let preview_shown = self.preview_shown();
        let pane = &mut self.tabs.shown_mut().panes[i];
        let places = pane.columns(&self.roots.home);
        let own = places.iter().position(|place| place == pane.place()).unwrap_or(0);
        let selected = pane.selected();
        let preview = !preview_shown && matches!(selected[..], [i] if pane.entries()[i].kind != Kind::Folder);

        let id = ui.scope_id().with("columns");
        let view = ui.max_rect();
        let (now, held, pressed, double) = (ui.input(|i| i.time), ui.input(|i| i.pointer.any_down()), ui.input(|i| i.pointer.any_pressed()), ui.ctx().options(|o| o.input_options.max_double_click_delay));
        let mut laid = ui.data(|d| d.get_temp::<Laid>(id)).unwrap_or(Laid { places: Vec::new(), own, preview, room: 0.0, offset: 0.0, most: 0.0, due: false, pressed: f64::NEG_INFINITY });
        if pane.scroll == Scroll::Focus || (&laid.places, laid.own, laid.preview, laid.room) != (&places, own, preview, view.width()) {
            laid = Laid { places: places.clone(), own, preview, room: view.width(), due: true, ..laid };
        }
        if pressed {
            laid.pressed = now;
        }
        let folders = places.len() as f32 * WIDTH;
        let last = if preview { (view.width() - folders).clamp(*PREVIEW.start(), *PREVIEW.end()) } else { 0.0 };
        let mut width = folders + last;
        let mut area = ScrollArea::horizontal().id_salt("columns").auto_shrink(false);
        // The last in view, but not at the cost of the one with the focus. Under a pointer that may
        // click there again nothing moves, and what went at the right leaves its space.
        let wait = (laid.pressed + double - now).max(0.0);
        let to = (width - view.width()).min(own as f32 * WIDTH).max(0.0);
        // Not further than egui knows it can be, from the frame before: it would spring back. (Within a point: it rounds.)
        if laid.due && !held && wait == 0.0 && to <= laid.most + 1.0 {
            area = area.horizontal_scroll_offset(to);
            laid.due = false;
        } else if laid.due {
            width = width.max(laid.offset + view.width());
            if !held {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
            }
        }

        let out = area.show(ui, |ui| {
            let left = ui.max_rect().left();
            ui.set_min_size(vec2(width, view.height()));
            let rect = |n: usize, width: f32| Rect::from_min_size(pos2(left + n as f32 * WIDTH, view.top()), vec2(width, view.height()));
            for (n, place) in places.iter().enumerate() {
                let rect = rect(n, WIDTH);
                let Some(column) = pane.column(place) else { continue };
                column.pressed = false;
                // The one with the focus has the keys, in view or not.
                if n != own && !rect.intersects(view) {
                    continue;
                }
                let id = id.with(place.folder());
                let asked = part(ui, &format!("column {n}"), rect.with_max_x(rect.right() - 1.0), |ui| show(ui, column, id, view.center().x, focused && n == own, n == own, &mut self.icons));
                cmds.extend(asked);
                ui.painter().vline(rect.right() - 1.0, rect.y_range(), Stroke::new(1.0, t.surface));
            }
            if preview {
                // The facts are read for the pane with the focus only.
                let plain = Preview::plain();
                let shown = if focused { &self.preview } else { &plain };
                part(ui, "column's preview", rect(places.len(), last).shrink(rustop_common::MARGIN), |ui| shown.show(ui, pane, &selected, &title(pane.place(), &self.roots.home), &mut self.icons));
            }
        });
        laid.offset = out.state.clamped_offset().x;
        laid.most = (out.content_size.x - out.inner_rect.width()).max(0.0);
        ui.data_mut(|d| d.insert_temp(id, laid));

        // A press in another column gives it the focus, and what the press did there stays done. So does a click in the
        // field of a name that waits there, which has the keyboard by it: the column's focus follows the keyboard.
        let typed_in = |column: &Pane| column.renaming.is_some() && ui.memory(|m| m.has_focus(rename::id(column.id())));
        let pressed = pane.others.iter().map(|column| (column, typed_in(column))).find(|(column, typed_in)| column.pressed || *typed_in).map(|(column, typed_in)| (column.id(), column.place().clone(), typed_in));
        // A name that this press gives, as its field said, is given first: its column is known by another id after it.
        if pressed.is_some()
            && let Some(given) = cmds.iter().position(|cmd| matches!(cmd, Cmd::Renamed(..)))
        {
            let given = cmds.remove(given);
            self.run(given);
        }
        let pane = &mut self.tabs.shown_mut().panes[i];
        let mut moved = false;
        if let Some((column, place, typed_in)) = pressed
            && pane.focus_column(&place)
        {
            if typed_in {
                rename::follow(ui.ctx(), column, pane);
            }
            moved = true;
        }
        // Left and Right go from column to column; the other keys are `items::interact`'s.
        if focused && !ui.ctx().text_edit_focused() && !egui::Popup::is_any_open(ui.ctx()) {
            let arrow = |event: &Event| match event {
                Event::Key { key: key @ (Key::ArrowLeft | Key::ArrowRight), pressed: true, modifiers: Modifiers::NONE, .. } => Some(*key),
                _ => None,
            };
            for key in ui.input(|i| i.events.iter().filter_map(arrow).collect::<Vec<_>>()) {
                moved |= if key == Key::ArrowLeft { pane.left_column(&self.roots.home) } else { pane.right_column() };
            }
        }
        if moved {
            self.list(Pane::loading); // each by the id that it has now
            self.describe_kinds();
            ui.ctx().request_repaint(); // they were drawn before
        }
    }
}

/// One column. `own`: it is the pane's place; `keys`: and the pane has the keyboard. `middle` is of the
/// view across: a row that is scrolled to says it is there, or the columns would be scrolled sideways too.
fn show(ui: &mut egui::Ui, pane: &mut Pane, id: Id, middle: f32, keys: bool, own: bool, icons: &mut Icons) -> Vec<Cmd> {
    if unread(ui, pane) {
        // There is nothing to scroll to, and the columns would be held where they are for it.
        if pane.scroll == Scroll::Focus {
            pane.scroll = Scroll::Stay;
        }
        return Vec::new();
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let t = cur();
    let side = ICONS[pane.zoom.min(ZOOMS - 1)];
    let height = row_height(ui).max(side + 4.0);
    let space = ui.max_rect();
    let to = std::mem::replace(&mut pane.scroll, Scroll::Stay);
    let mut area = ScrollArea::vertical().id_salt(id).auto_shrink(false);
    if to == Scroll::Top {
        area = area.vertical_scroll_offset(0.0);
    }
    let rows = area.show_rows(ui, height, pane.rows().len(), |ui, range| {
        let all = ui.max_rect();
        let rect = |n: usize| Rect::from_min_size(pos2(all.left(), all.top() + (n as f32 - range.start as f32) * height), vec2(all.width(), height));
        if to == Scroll::Focus
            && let Some(n) = pane.focused().and_then(|i| pane.rows().iter().position(|row| *row == Row::Item(i)))
        {
            ui.scroll_to_rect_animation(Rect::from_x_y_ranges(middle..=middle, rect(n).y_range()), None, egui::style::ScrollAnimation::none());
        }
        let mut drawn = Vec::new();
        for n in range.clone() {
            match &pane.rows()[n] {
                Row::Header(title) => drop(cell(ui, rect(n).shrink2(vec2(PAD, 0.0)), title, t.dim, false)),
                Row::Item(i) => {
                    let e = &pane.entries()[*i];
                    let (hit, name) = row(ui, rect(n), side, items::id(id, e), e, pane.is_selected(*i), own, icons);
                    drawn.push(Drawn { index: *i, rect: rect(n), hit, label: e.name.to_string_lossy().into_owned(), name });
                }
            }
        }
        let area = Area { id, rect: space, origin: rect(0).min, columns: 1, page: (space.height() / height) as usize, keys };
        items::interact(ui, &area, &drawn, pane)
    });
    rows.inner
}

/// Paints one entry in `rect`. The answer is what selects it: a folder's whole row, which leads on, and
/// of a file the icon and the name; and all the room the name has.
#[allow(clippy::too_many_arguments)]
fn row(ui: &egui::Ui, rect: Rect, side: f32, id: Id, e: &Entry, selected: bool, own: bool, icons: &mut Icons) -> (Rect, Rect) {
    let t = cur();
    let before = ui.ctx().read_response(id);
    let hovered = before.as_ref().is_some_and(|r| r.hovered());
    // What is selected in the other columns is only the way to this one.
    let fill = if selected && own { t.raised } else if selected || hovered { t.surface } else { t.bg };
    if fill != t.bg {
        ui.painter().rect_filled(rect.shrink2(vec2(2.0, 0.0)), 5.0, fill);
    }
    let folder = e.kind == Kind::Folder;
    let square = Rect::from_min_size(pos2(rect.left() + PAD, rect.center().y - side / 2.0), vec2(side, side));
    icons.entry(ui, e, square, t.on(fill, if folder { t.accent } else { t.subtle }));
    // Room for the mark on every row, so that all names are cut off at one place.
    let mark = pos2(rect.right() - PAD - 2.0, rect.center().y);
    let name = e.name.to_string_lossy();
    let room = Rect::from_x_y_ranges(square.right() + GAP..=(mark.x - GAP).max(square.right() + GAP), rect.y_range());
    let (drawn, elided) = cell(ui, room, &name, t.on(fill, t.text), false);
    if elided && let Some(response) = before {
        response.on_hover_text(&*name);
    }
    if !folder {
        return (Rect::from_x_y_ranges(square.left()..=drawn.right(), rect.y_range()), room);
    }
    ui.painter().line(vec![mark + vec2(-2.0, -4.0), mark + vec2(2.0, 0.0), mark + vec2(-2.0, 4.0)], Stroke::new(1.5, t.on(fill, t.dim)));
    (rect, room)
}
