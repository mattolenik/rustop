//! What happens to an item, the same in every view: a view lays out and paints its items, then
//! hands over what it drew. Clicks, the rubber band, the keys that move and select, typing a name,
//! and where the context menu opens.

use std::time::Instant;

use eframe::egui::{self, Event, Id, Key, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};
use rustop_common::cur;

use super::SLOW;
use super::drag::Target;
use crate::cmd::Cmd;
use crate::entry::{Entry, Kind};
use crate::pane::{Mods, Pane, Row, Scroll};
use crate::place::Place;

/// How near the view's edge a rubber band scrolls it, and how fast at most, in points a second.
const EDGE: f32 = 24.0;
const SPEED: f32 = 1200.0;

/// An item as a view drew it.
pub struct Drawn {
    /// Which of `Pane::entries`.
    pub index: usize,
    /// All of it: what a rubber band takes it by.
    pub rect: Rect,
    /// What is the item itself: the icon and the name. A press there that moves drags it.
    pub hit: Rect,
    /// All of `rect` is the item, for every button and for what is dropped on it: the list's rows. Only a press beside
    /// `hit` that moves is not the item's: it is a rubber band.
    pub whole: bool,
    /// What a screen reader says of it: all that the view shows.
    pub label: String,
    /// Where its name is: a text field goes there while it is renamed.
    pub name: Rect,
}

/// The view's space.
pub struct Area {
    pub id: Id,
    /// What is seen of it.
    pub rect: Rect,
    /// Where its first item begins, scrolled as it is: a rubber band's start stays with the items.
    pub origin: Pos2,
    /// Items a line (1 in the list) and a page, for the keys.
    pub columns: usize,
    pub page: usize,
    /// The view has the keyboard: it is the pane's with the focus.
    pub keys: bool,
}

/// What a drawn item is known by, from one frame to the next: a view asks `read_response` for it,
/// to paint the item under the pointer.
pub fn id(area: Id, e: &Entry) -> Id {
    area.with(&e.path)
}

/// A rubber band being drawn.
#[derive(Clone, Copy, Default)]
struct Band {
    /// Where it began, from the area's origin.
    from: Vec2,
    /// With Ctrl: beside what was selected.
    add: bool,
}

/// Where the context menu is, and whether it is the selection's or the folder's.
#[derive(Clone, Copy)]
struct Menu {
    at: Pos2,
    on_item: bool,
    /// Asked for since it was last drawn.
    new: bool,
}

/// Where the keyboard's menu would open: under the focused item if it is in view, and at the view's corner.
#[derive(Clone, Copy)]
struct Spots {
    focused: Option<Pos2>,
    corner: Pos2,
}

fn single_click_id() -> Id {
    Id::unique("file-explorer opens with one click")
}

/// Whether one click opens an item: for the views, which have no other way of knowing.
pub fn set_single_click(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(single_click_id(), on));
}

fn by_keyboard_id() -> Id {
    Id::unique("file-explorer used by the keyboard")
}

/// Whether a button is down in the window. Once the pointer has left it, its release may never be told: egui goes on
/// taking the button for down until the next click.
pub fn held(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.any_down() && i.pointer.has_pointer())
}

/// Once a frame, before and after what it draws: `chosen`: the focus or the selection was changed in it, and not by the
/// pointer. From then on nothing lights up under a pointer that only rests there, until it moves (`lights`).
pub fn follow_hand(ctx: &egui::Context, chosen: bool) {
    let moved = held(ctx) || ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_released());
    if moved || chosen {
        ctx.data_mut(|d| d.insert_temp(by_keyboard_id(), !moved));
    }
}

/// Whether what is under the pointer lights up in a view: for every view the one place that says so.
pub fn lights(ctx: &egui::Context) -> bool {
    !ctx.data(|d| d.get_temp(by_keyboard_id())).unwrap_or(false)
}

fn menu_id() -> Id {
    Id::unique("file-explorer context menu")
}

/// Draws a view with one item a line, each `height` high: `draw` paints a row that is in view in its place, and answers
/// what it drew unless that is a heading. It scrolls as `Pane::scroll` says, and only downwards where `across` says what
/// is in view of a view that is scrolled sideways itself; then it does what is asked of the items (`interact`). Under the
/// last one it leaves the room of `spare` more: empty space, which has the folder's menu.
#[allow(clippy::too_many_arguments)]
pub fn rows(ui: &mut egui::Ui, area: egui::ScrollArea, id: Id, height: f32, pane: &mut Pane, keys: bool, across: Option<f32>, spare: usize, mut draw: impl FnMut(&mut egui::Ui, Rect, &Pane, &Row) -> Option<Drawn>) -> Vec<Cmd> {
    let space = ui.available_rect_before_wrap();
    let to = std::mem::replace(&mut pane.scroll, Scroll::Stay);
    let area = if to == Scroll::Top { area.vertical_scroll_offset(0.0) } else { area };
    let rows = area.auto_shrink(false).show_rows(ui, height, pane.rows().len() + spare, |ui, range| {
        let all = ui.max_rect();
        // (A list keeps the scroll handle its room also without one: its columns stay where they are from folder to folder.)
        let width = if across.is_none() { space.width() - super::menu::GUTTER } else { all.width() };
        let rect = |n: usize| Rect::from_min_size(pos2(all.left(), all.top() + (n as f32 - range.start as f32) * height), vec2(width, height));
        if to == Scroll::Focus
            && let Some(n) = pane.focused().and_then(|i| pane.rows().iter().position(|row| *row == Row::Item(i)))
        {
            let row = across.map_or(rect(n), |x| Rect::from_x_y_ranges(x..=x, rect(n).y_range()));
            ui.scroll_to_rect_animation(row, None, egui::style::ScrollAnimation::none());
        }
        let drawn: Vec<Drawn> = range.clone().filter_map(|n| draw(ui, rect(n), pane, pane.rows().get(n)?)).collect();
        let area = Area { id, rect: space, origin: rect(0).min, columns: 1, page: (space.height() / height) as usize, keys };
        interact(ui, &area, &drawn, pane)
    });
    leaves(ui, id, space.width() - rows.inner_rect.width());
    rows.inner
}

/// The view `id` leaves so much of its width to its scroll handle (`menu::beside_handle`): remembered for `gutter`.
pub fn leaves(ui: &egui::Ui, id: Id, beside: f32) {
    if ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(id.with("gutter"), 0.0), beside)) != beside {
        ui.ctx().request_repaint(); // what was laid out by it went by the last frame's
    }
}

/// How much of its width the view `id` of `rows` left to its scroll handle in the frame before: what is drawn over
/// the items and is to line up with them (a list's headers) ends as far from the edge, and the icons are laid out in
/// what is left.
pub fn gutter(ui: &egui::Ui, id: Id) -> f32 {
    ui.data(|d| d.get_temp(id.with("gutter"))).unwrap_or(0.0)
}

/// Does to the pane what the pointer and the keys ask of the items drawn, and answers what is for
/// the window to do. `Pane::scroll` is set when the focused item is to be brought into view. Call it
/// inside the view's scroll area, after painting: the band scrolls that.
pub fn interact(ui: &mut egui::Ui, area: &Area, drawn: &[Drawn], pane: &mut Pane) -> Vec<Cmd> {
    let t = cur();
    let mut cmds = Vec::new();
    let (mods, pointer) = ui.input(|i| (Mods { ctrl: i.modifiers.ctrl, shift: i.modifiers.shift }, i.pointer.latest_pos()));
    let mut menu = None;
    // Whether the selection or the focus changed: they were drawn before.
    let mut changed = false;
    // The keyboard moved the focus last, so where it is is shown.
    let by_keys = area.id.with("keys");
    if ui.input(|i| i.pointer.any_pressed()) {
        ui.data_mut(|d| d.insert_temp(by_keys, false));
    }

    // What was cut is faint: half of it is the background's, or less where its name could then not be read. So is
    // what is being dragged.
    let (cut, dragged) = (super::clip::cut(ui.ctx()), super::drag::dragged(ui.ctx()));
    for d in drawn.iter().filter(|d| pane.entries().get(d.index).is_some_and(|e| cut.contains(&e.path) || dragged.contains(&e.path))) {
        ui.painter().rect_filled(d.rect, 0.0, t.bg.gamma_multiply(faint(&t)));
    }

    // The empty space first: the items are over it. Neither is focusable: the arrow keys go
    // through the items, and Tab past them.
    let space = ui.interact(area.rect, area.id, Sense::CLICK | Sense::DRAG);
    // What is dropped anywhere in the view goes into the folder shown, unless a folder in it is under the pointer.
    super::drag::offer(ui.ctx(), space.interact_rect, || match pane.place() {
        Place::Folder(folder) => Some(Target::Pane(folder.clone())),
        Place::Trash => Some(Target::Trash),
        Place::Recent | Place::Search { .. } => None,
    });
    // (The side buttons are Back and Forward, wherever they are pressed.)
    let side = ui.input(|i| i.pointer.button_down(PointerButton::Extra1) || i.pointer.button_down(PointerButton::Extra2));
    let on = |r: &egui::Response| !side && (r.is_pointer_button_down_on() || r.clicked() || r.secondary_clicked() || r.middle_clicked());
    pane.pressed = on(&space);
    let single = ui.data(|d| d.get_temp(single_click_id())).unwrap_or(false);
    // Beside the name of a row that is selected as a whole, a click is one on the row: the row that was pressed. By the
    // time the button is let go another one may be under the pointer, if the listing has changed; the click is then
    // for nothing. (The names are known to egui by their paths, and take care of themselves.)
    let row_at = |at: Pos2| drawn.iter().find(|d| d.whole && d.rect.contains(at)).and_then(|d| Some((d.index, pane.entries().get(d.index)?.path.clone())));
    let pressed_beside = area.id.with("pressed beside");
    // (Let go in the same frame, it was pressed where the pointer is.)
    if let Some(at) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.press_origin().or(i.pointer.interact_pos())).flatten()) {
        ui.data_mut(|d| d.insert_temp(pressed_beside, row_at(at).map(|(_, path)| path)));
    }
    // Whichever button it was: on a row beside its name (`Some`), on the empty space (`None`), or on nothing at all.
    let on_row = if space.clicked() || space.secondary_clicked() || space.middle_clicked() {
        let pressed: Option<std::path::PathBuf> = ui.data_mut(|d| d.remove_temp(pressed_beside)).flatten();
        match (pressed, space.interact_pointer_pos().and_then(row_at)) {
            (Some(pressed), Some((index, path))) if pressed == path => Ok(Some(index)),
            (None, None) => Ok(None),
            _ => Err(()),
        }
    } else {
        Err(())
    };
    if space.clicked() {
        match on_row {
            Ok(Some(index)) => cmds.extend(click(pane, index, &space, mods, single)),
            Ok(None) if !mods.ctrl => pane.select_none(),
            _ => {}
        }
        changed = true;
    }
    if space.secondary_clicked() {
        match on_row {
            // The row's menu, as on its name.
            Ok(Some(index)) => {
                if !pane.is_selected(index) {
                    pane.click(index, Mods::default());
                }
                (menu, changed) = (Some(true), true);
            }
            // The folder's own menu.
            Ok(None) => {
                pane.select_none();
                (menu, changed) = (Some(false), true);
            }
            Err(()) => {}
        }
    }
    if space.middle_clicked()
        && let Ok(Some(index)) = on_row
        && let Some(Entry { kind: Kind::Folder, path, .. }) = pane.entries().get(index)
    {
        cmds.push(Cmd::OpenTab(Place::Folder(path.clone())));
    }
    changed |= band(ui, area, drawn, pane, &space, mods.ctrl);

    for d in drawn {
        let Some(e) = pane.entries().get(d.index) else { continue };
        // A drag that begins on an item is the item's and no band; nothing is made of it yet.
        let response = ui.interact(d.hit, id(area.id, e), Sense::CLICK | Sense::DRAG);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, pane.is_selected(d.index), &d.label));
        // What is dragged takes nothing, on all of its row: under it is the view, which takes a copy.
        if dragged.contains(&e.path) {
            super::drag::offer(ui.ctx(), d.rect.intersect(ui.clip_rect()), || Some(Target::Dragged));
        // (A folder that lies in the Trash takes nothing: the Trash does.)
        } else if e.kind == Kind::Folder && *pane.place() != Place::Trash {
            // All of a row that is one thing, as far as it is seen.
            let rect = if d.whole { d.rect.intersect(ui.clip_rect()) } else { response.interact_rect };
            super::drag::offer(ui.ctx(), rect, || Some(Target::Item(pane.id(), e.path.clone())));
        }
        pane.pressed |= on(&response);
        // A press on an item that moves drags it out: with all that is selected if it is, else alone, and then it is.
        if response.dragged_by(PointerButton::Primary) && super::drag::begins(ui) {
            if !pane.is_selected(d.index) {
                pane.click(d.index, Mods::default());
                changed = true;
            }
            cmds.push(Cmd::Drag(pane.selected_paths(), *pane.place() == Place::Trash));
        }
        if response.clicked() {
            cmds.extend(click(pane, d.index, &response, mods, single));
            changed = true;
        }
        // The folder alone, whatever is selected, which stays so.
        if response.middle_clicked()
            && let Some(Entry { kind: Kind::Folder, path, .. }) = pane.entries().get(d.index)
        {
            cmds.push(Cmd::OpenTab(Place::Folder(path.clone())));
        }
        if response.secondary_clicked() {
            // The menu is the selection's: of an item that is not in it, the item's alone.
            if !pane.is_selected(d.index) {
                pane.click(d.index, Mods::default());
            }
            (menu, changed) = (Some(true), true);
        }
    }

    // The keys are the view's unless a text field has the keyboard, or a menu is open.
    if area.keys && !ui.ctx().text_edit_focused() && !egui::Popup::is_any_open(ui.ctx()) && keys(ui, area, pane) {
        ui.data_mut(|d| d.insert_temp(by_keys, true));
        pane.scroll = Scroll::Focus;
        changed = true;
    }

    // Where the focus is, is drawn once the keys moved it, unless it is on the one selected item: the fill says that.
    let focused = drawn.iter().find(|d| Some(d.index) == pane.focused());
    if let Some(d) = focused
        && area.keys
        && (!pane.is_selected(d.index) || pane.several_selected())
        && ui.data(|d| d.get_temp(by_keys)) == Some(true)
    {
        ui.painter().rect_stroke(d.rect, 5.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    let corner = area.rect.left_top() + vec2(8.0, 8.0);
    if area.keys {
        ui.data_mut(|d| d.insert_temp(menu_id().with("spots"), Spots { focused: focused.map(|d| d.hit.left_bottom() + vec2(8.0, 0.0)), corner }));
    }
    if let Some(on_item) = menu {
        open_menu(ui.ctx(), pointer.unwrap_or(corner), on_item);
    }
    cmds.extend(super::rename::field(ui, drawn, pane, area.keys));

    // What the view says in place of entries is said here, by every view: in its middle, over as many lines as it
    // needs in a narrow column; and under it what there is to say of a search that found nothing (that some folders
    // could not be read).
    if let Some(left) = SLOW.checked_sub(pane.waited()).filter(|_| pane.loading() && !pane.searching()) {
        ui.ctx().request_repaint_after(left);
    }
    if let Some((text, failed)) = nothing(pane) {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let ink = if failed { t.error } else { t.dim };
        let lines: Vec<_> = [Some((text.as_str(), ink)), pane.remark().map(|remark| (remark, t.dim))].into_iter().flatten().collect();
        let laid: Vec<_> = lines.iter().map(|(line, ink)| {
            let mut job = egui::text::LayoutJob::simple((*line).to_owned(), font.clone(), *ink, (area.rect.width() - 16.0).max(0.0));
            (job.halign, job.wrap.max_rows) = (egui::Align::Center, 4);
            ui.fonts_mut(|f| f.layout_job(job))
        }).collect();
        let mut top = area.rect.center().y - (laid.iter().map(|words| words.size().y + 8.0).sum::<f32>() - 8.0) / 2.0;
        for (n, ((line, ink), words)) in lines.iter().zip(laid).enumerate() {
            let at = pos2(area.rect.center().x, top);
            top += words.size().y + 8.0;
            // (It takes no click: under it is the view's own space.)
            let said = ui.interact(words.rect.translate(at.to_vec2()), area.id.with(("said", n)), Sense::hover());
            said.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, *line));
            ui.painter().galley(at, words, *ink);
        }
    }
    if changed {
        ui.ctx().request_repaint();
    }
    cmds
}

/// How much of a faint item is the background's: half, or the most that leaves the scheme's text readable on it.
fn faint(t: &rustop_common::Palette) -> f32 {
    let readable = |by: &f32| rustop_common::contrast(t.text.lerp_to_gamma(t.bg, *by), t.bg) >= rustop_common::FLOOR;
    [0.5, 0.45, 0.4, 0.35, 0.3, 0.25, 0.2].into_iter().find(readable).unwrap_or(0.15)
}

/// A hidden file, where those are shown, is quieter than the others in every view: its name is in the quieter of the
/// two roles for text, and so much of its icon is the fill under it.
const HIDDEN: f32 = 0.45;

pub fn name_ink(e: &Entry, fill: egui::Color32) -> egui::Color32 {
    let t = cur();
    t.on(fill, if e.hidden { t.subtle } else { t.text })
}

/// To be called once the entry's icon is painted in `square`, on `fill`.
pub fn veil(ui: &egui::Ui, e: &Entry, square: Rect, fill: egui::Color32) {
    if e.hidden {
        ui.painter().rect_filled(square, 0.0, fill.gamma_multiply(HIDDEN));
    }
}

/// A group's heading in its row: quieter than the names under it, lower in the row than they are, and over a line.
pub fn heading(ui: &egui::Ui, rect: Rect, title: &str) {
    let t = cur();
    rustop_common::dialog::list::cell(ui, rect.with_min_y(rect.top() + 5.0), title, t.subtle, false);
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, t.surface));
}

/// A click on an item: it is selected as the keys held say, and opened by the second of two, or by one if that is set.
fn click(pane: &mut Pane, index: usize, response: &egui::Response, mods: Mods, single: bool) -> Option<Cmd> {
    // To egui two quick clicks on one spot are a double click, whatever has moved there in between.
    let again = pane.focused() == Some(index) && pane.is_selected(index);
    pane.click(index, mods);
    // The second of two quick clicks opens nothing more, whatever the first has put there.
    let opens = if single { !response.double_clicked() && !response.triple_clicked() } else { response.double_clicked() && again };
    (opens && !mods.ctrl && !mods.shift).then_some(Cmd::Open)
}

/// Said in a view that has nothing to show: why, and whether that is something that failed. Nothing for the first
/// moment of a folder being read, which most are within.
fn nothing(pane: &Pane) -> Option<(String, bool)> {
    if !pane.entries().is_empty() {
        return None;
    }
    if let Some(error) = pane.error() {
        // By its name: the way to it is in the toolbar.
        let (place, why) = (pane.place(), crate::names::reason(error));
        return Some(match place.folder() {
            Some(folder) => (format!("“{}” can't be read: {why}", super::jobs::shown(folder)), true),
            None => (format!("{} can't be shown: {why}", super::title(place, &rustop_common::home_dir())), true),
        });
    }
    if pane.searching() {
        return Some(("Searching…".into(), false));
    }
    if pane.loading() {
        return match pane.waited() {
            waited if waited < SLOW => None,
            _ if pane.silent() && pane.crowded_out => Some(("Too many folders do not answer: this one waits for them".into(), true)),
            _ if pane.silent() && pane.slow() => Some(("This folder is slow to answer".into(), false)),
            _ if pane.silent() => Some(("This folder does not answer. Reload (F5) asks it again.".into(), true)),
            _ => Some(("Reading this folder…".into(), false)),
        };
    }
    let text = match pane.place() {
        _ if !pane.filter().is_empty() => format!("No names contain “{}”", pane.filter()),
        Place::Search { text, contents: false, .. } => format!("No names contain “{text}”"),
        Place::Search { text, .. } => format!("No names or files contain “{text}”"),
        Place::Recent => "No recent files".into(),
        // (There may be broken things in it, which the strip over it tells of.)
        Place::Trash if pane.leftovers => "Nothing to restore".into(),
        Place::Trash => "The Trash is empty".into(),
        Place::Folder(_) => "Empty folder".into(),
    };
    Some((text, false))
}

/// The rubber band: from a press on the empty space, it selects what it covers, and scrolls the
/// view while it is held at its edge. True if it changed the selection.
fn band(ui: &egui::Ui, area: &Area, drawn: &[Drawn], pane: &mut Pane, space: &egui::Response, add: bool) -> bool {
    let id = area.id.with("band");
    let mut changed = false;
    if space.drag_started_by(PointerButton::Primary)
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        pane.band_end(); // one that was cut off, its view having gone from under the button, is over
        ui.data_mut(|d| d.insert_temp(id, Band { from: from - area.origin, add }));
        changed = pane.band([], add);
    }
    if space.dragged_by(PointerButton::Primary)
        && let Some(to) = space.interact_pointer_pos()
        && let Some(band) = ui.data(|d| d.get_temp::<Band>(id))
    {
        let rect = Rect::from_two_pos(area.origin + band.from, to);
        changed |= pane.band(drawn.iter().map(|d| (d.index, d.rect.intersects(rect))), band.add);
        let t = cur();
        ui.painter().rect(rect, 2.0, t.accent.gamma_multiply(0.15), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        // Held at the top or the bottom, or beyond: the view scrolls, faster the further out.
        let out = (to.y - area.rect.bottom() + EDGE).max(0.0) - (area.rect.top() + EDGE - to.y).max(0.0);
        if out != 0.0 {
            let step = (out / EDGE).clamp(-1.0, 1.0) * SPEED * ui.input(|i| i.stable_dt).min(0.1);
            ui.scroll_with_delta_animation(vec2(0.0, -step), egui::style::ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
    }
    if space.drag_stopped() {
        pane.band_end();
        ui.data_mut(|d| d.remove_temp::<Band>(id));
    }
    changed
}

/// The keys that move the focus and select, and typing a name. True if any did something.
fn keys(ui: &egui::Ui, area: &Area, pane: &mut Pane) -> bool {
    let now = Instant::now();
    // A button that Tab reached is pressed by Space, which is then no letter of a name either.
    let button = ui.memory(|m| m.focused().is_some());
    let mut any = false;
    ui.input(|i| {
        for event in &i.events {
            match event {
                Event::Key { key, pressed: true, repeat, modifiers, .. } if !modifiers.alt => {
                    if matches!(key, Key::ArrowUp | Key::ArrowDown) && area.columns > 1 {
                        // Without a focus onto the first item, not the first line's last.
                        let by = pane.focused().map_or(1, |from| vertical(pane.rows(), area.columns, from, *key == Key::ArrowDown) as isize - from as isize);
                        pane.step(by, Mods { ctrl: modifiers.ctrl, shift: modifiers.shift });
                        any = true;
                    } else if let Some(by) = arrow_steps(*key, area.columns, area.page) {
                        pane.step(by, Mods { ctrl: modifiers.ctrl, shift: modifiers.shift });
                        any = true;
                    } else if *key == Key::Space && !repeat && !button && !pane.typing(now) {
                        // After Ctrl with an arrow: the focused one on or off, once however long it is held. In a name
                        // being typed it is a letter.
                        pane.toggle_focused();
                        any = true;
                    }
                }
                Event::Text(text) if !i.modifiers.ctrl && !i.modifiers.alt && (text != " " || pane.typing(now) && !button) => {
                    any |= pane.type_ahead(text, now).is_some();
                }
                _ => {}
            }
        }
    });
    any
}

/// The item over or under another in a grid, whose lines begin anew at each heading: in the nearest
/// line that way, and its last one if it is not that long. Past the first or last line, the first or last item.
fn vertical(rows: &[Row], columns: usize, from: usize, down: bool) -> usize {
    let item = |row: &Row| if let Row::Item(i) = row { Some(*i) } else { None };
    let all = rows.iter().rev().find_map(item).map_or(0, |last| last + 1);
    // Where the groups begin.
    let begins = || rows.windows(2).filter(|pair| item(&pair[0]).is_none()).filter_map(|pair| item(&pair[1]));
    let start = begins().take_while(|i| *i <= from).last().unwrap_or(0);
    let end = begins().find(|i| *i > from).unwrap_or(all);
    let across = (from - start) % columns;
    let line = from - across;
    let (to, end) = match (down, line + columns < end) {
        (true, true) => (line + columns, end),
        (true, false) if end < all => (end, begins().find(|i| *i > end).unwrap_or(all)),
        (true, false) => (all - 1, all),
        (false, _) if line > start => (line - columns, line),
        (false, _) if start > 0 => {
            let before = begins().take_while(|i| *i < start).last().unwrap_or(0);
            (start - 1 - (start - 1 - before) % columns, start)
        }
        (false, _) => return 0,
    };
    (to + across).min(end - 1)
}

/// How far a key moves the focus, where `columns` items are in a row and `page` in view; the ends
/// are as far as there is.
fn arrow_steps(key: Key, columns: usize, page: usize) -> Option<isize> {
    let (columns, page) = (columns.max(1) as isize, page.max(1) as isize);
    Some(match key {
        Key::ArrowDown => columns,
        Key::ArrowUp => -columns,
        // In one column there is nothing to the left or right.
        Key::ArrowRight if columns > 1 => 1,
        Key::ArrowLeft if columns > 1 => -1,
        Key::PageDown => page,
        Key::PageUp => -page,
        Key::Home => isize::MIN,
        Key::End => isize::MAX,
        _ => return None,
    })
}

/// Opens the context menu at `at`: the selection's (`on_item`), or the folder's.
pub fn open_menu(ctx: &egui::Context, at: Pos2, on_item: bool) {
    ctx.data_mut(|d| d.insert_temp(menu_id(), Menu { at, on_item, new: true }));
    ctx.request_repaint();
}

/// The context menu from the keyboard: the selection's, under the focused item if that is selected
/// and in view; else at the view's corner, and the folder's if nothing is selected.
pub fn open_menu_at_focus(ctx: &egui::Context, pane: &Pane) {
    let Some(spots) = ctx.data(|d| d.get_temp::<Spots>(menu_id().with("spots"))) else { return };
    let focused = spots.focused.filter(|_| pane.focused().is_some_and(|i| pane.is_selected(i)));
    open_menu(ctx, focused.unwrap_or(spots.corner), !pane.selected().is_empty());
}

/// Whether the context menu, of either kind, is about to be drawn for the first time since it was asked for.
pub fn menu_is_new(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Menu>(menu_id())).is_some_and(|menu| menu.new)
}

/// Whether it is open.
pub fn menu_is_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_id_open(ctx, menu_id())
}

/// Closes it, with nothing done.
pub fn close_menu(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Menu>(menu_id()));
    egui::Popup::close_id(ctx, menu_id());
    ctx.request_repaint();
}

/// Whether the selection's menu is about to be drawn for the first time since it was asked for.
pub fn menu_opens(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Menu>(menu_id())).is_some_and(|menu| menu.new && menu.on_item)
}

/// Draws the context menu while it is open: `content` gets whether it is the selection's.
pub fn menu(ui: &egui::Ui, content: impl FnOnce(&mut egui::Ui, bool)) {
    let id = menu_id();
    let Some(menu) = ui.data(|d| d.get_temp::<Menu>(id)) else { return };
    let open = menu.new.then(|| {
        ui.data_mut(|d| d.insert_temp(id, Menu { new: false, ..menu }));
        egui::SetOpenCommand::Bool(true)
    });
    egui::Popup::new(id, ui.ctx().clone(), menu.at, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .open_memory(open)
        .show(|ui| super::menu::scrolled(ui, |ui| content(ui, menu.on_item)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Modifiers;
    use std::path::PathBuf;

    const NONE: Modifiers = Modifiers::NONE;
    // As winit sends Ctrl on Linux.
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const SHIFT: Modifiers = Modifiers::SHIFT;

    /// A view without a screen: files `f0` to `f9` in rows 20 high and 300 wide from the top left
    /// of a window of 400 × 300, of which the first 100 are the name. Row 3 is at y 60 to 80.
    struct View {
        ctx: egui::Context,
        pane: Pane,
        cmds: Vec<Cmd>,
        time: f64,
        /// Whether the context menu was drawn in the last frame, and whose it was.
        menu: Option<bool>,
        /// A text field is drawn too, and has the keyboard.
        field: bool,
        /// A button is drawn too, and has the keyboard.
        button: bool,
        /// The view's pane has the focus.
        keys: bool,
        /// The rows are selected as a whole, as the list's.
        whole: bool,
    }

    /// The name of row `n`, and the empty space to its right.
    fn name(n: usize) -> Pos2 {
        pos2(50.0, n as f32 * 20.0 + 10.0)
    }

    fn beside(n: usize) -> Pos2 {
        pos2(250.0, n as f32 * 20.0 + 10.0)
    }

    impl View {
        fn new() -> View {
            let place = Place::Folder("/d".into());
            let mut pane = Pane::new(place.clone());
            pane.loaded(&place, Ok((0..10).map(|i| Entry::bare(format!("/d/f{i}").into(), Kind::File)).collect()));
            let mut view = View { ctx: egui::Context::default(), pane, cmds: Vec::new(), time: 0.0, menu: None, field: false, button: false, keys: true, whole: false };
            view.frame(Vec::new(), NONE); // egui finds what is under the pointer among what the frame before drew
            view
        }

        fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
            events.insert(0, Event::ModifiersChanged(modifiers));
            self.time += 0.05;
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (ctx, view) = (self.ctx.clone(), self);
            ctx.run_ui(input, |ui| {
                if view.field {
                    let mut text = String::new();
                    ui.put(Rect::from_min_size(pos2(0.0, 250.0), vec2(100.0, 20.0)), egui::TextEdit::singleline(&mut text)).request_focus();
                }
                if view.button {
                    ui.put(Rect::from_min_size(pos2(0.0, 250.0), vec2(100.0, 20.0)), egui::Button::new("")).request_focus();
                }
                let area = Area { id: Id::unique("test view"), rect: screen.with_max_y(240.0), origin: Pos2::ZERO, columns: 1, page: 4, keys: view.keys };
                let rows: Vec<Drawn> = (0..view.pane.entries().len()).map(|i| Drawn { index: i, rect: Rect::from_min_size(pos2(0.0, i as f32 * 20.0), vec2(300.0, 20.0)), hit: Rect::from_min_size(pos2(0.0, i as f32 * 20.0), vec2(100.0, 20.0)), whole: view.whole, label: String::new(), name: Rect::from_min_size(pos2(0.0, i as f32 * 20.0), vec2(100.0, 20.0)) }).collect();
                let cmds = interact(ui, &area, &rows, &mut view.pane);
                view.cmds.extend(cmds);
                view.menu = None;
                menu(ui, |_, on_item| view.menu = Some(on_item));
            })
            .textures_delta
            .clear(); // epaint insists they are handled
        }

        fn button(&mut self, at: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
            self.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers }], modifiers);
        }

        fn click(&mut self, at: Pos2, button: PointerButton, modifiers: Modifiers) {
            self.button(at, button, true, modifiers);
            self.button(at, button, false, modifiers);
        }

        /// The left button pressed at `from`, moved to each of `to`, and held there.
        fn drag(&mut self, from: Pos2, to: &[Pos2], modifiers: Modifiers) {
            self.button(from, PointerButton::Primary, true, modifiers);
            for &at in to {
                // In steps, as a hand moves.
                self.frame(vec![Event::PointerMoved(from + (at - from) / 2.0)], modifiers);
                self.frame(vec![Event::PointerMoved(at)], modifiers);
            }
        }

        fn release(&mut self, at: Pos2) {
            self.button(at, PointerButton::Primary, false, NONE);
        }

        fn key(&mut self, modifiers: Modifiers, key: Key) {
            self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }], modifiers);
            self.frame(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }], modifiers);
        }

        fn type_text(&mut self, text: &str) {
            self.frame(vec![Event::Text(text.into())], NONE);
        }

        fn selected(&self) -> Vec<usize> {
            self.pane.selected()
        }
    }

    #[test]
    fn clicks_select() {
        let mut v = View::new();
        v.click(name(1), PointerButton::Primary, NONE);
        assert_eq!(v.selected(), [1]);
        v.click(name(3), PointerButton::Primary, CTRL);
        assert_eq!(v.selected(), [1, 3]);
        v.click(name(5), PointerButton::Primary, SHIFT);
        assert_eq!(v.selected(), [3, 4, 5], "from where the last click was");
        v.click(name(1), PointerButton::Primary, CTRL | SHIFT);
        assert_eq!(v.selected(), [1, 2, 3, 4, 5]);
        v.click(name(3), PointerButton::Primary, CTRL);
        assert_eq!(v.selected(), [1, 2, 4, 5]);
        // Beside a name is empty space: with Ctrl a click there changes nothing, without it nothing stays selected.
        v.click(beside(7), PointerButton::Primary, CTRL);
        assert_eq!(v.selected(), [1, 2, 4, 5]);
        v.click(beside(2), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![], &vec![]));
    }

    #[test]
    fn space_held_down_toggles_once() {
        let mut v = View::new();
        v.key(CTRL, Key::ArrowDown);
        let space = |repeat| Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat, modifiers: NONE };
        v.frame(vec![space(false)], NONE);
        assert_eq!(v.selected(), [0]);
        (0..3).for_each(|_| v.frame(vec![space(true)], NONE));
        assert_eq!(v.selected(), [0], "a key that is held is one press");
    }

    #[test]
    fn a_click_beside_a_name_is_for_the_row_that_was_pressed() {
        let mut v = View::new();
        v.whole = true;
        set_single_click(&v.ctx, true);
        // Pressed beside `f1`; before it is let go something is listed above it, and `f0` is under the pointer.
        v.button(beside(1), PointerButton::Primary, true, NONE);
        let place = Place::Folder("/d".into());
        let with = |first: &str| std::iter::once(first.to_owned()).chain((0..10).map(|i| format!("/d/f{i}"))).map(|path| Entry::bare(path.into(), Kind::File)).collect::<Vec<_>>();
        v.pane.loaded(&place, Ok(with("/d/e")));
        v.frame(Vec::new(), NONE);
        v.button(beside(1), PointerButton::Primary, false, NONE);
        assert!(v.selected().is_empty() && v.cmds.is_empty(), "`f0` is neither opened nor selected");
        // Nor is a press on the empty space for the row that is there when it is let go.
        v.time += 1.0;
        v.pane.loaded(&place, Ok(Vec::new()));
        v.frame(Vec::new(), NONE);
        v.button(beside(1), PointerButton::Primary, true, NONE);
        v.pane.loaded(&place, Ok(with("/d/e")));
        v.frame(Vec::new(), NONE);
        v.button(beside(1), PointerButton::Primary, false, NONE);
        assert!(v.selected().is_empty() && v.cmds.is_empty());
        // The same row under both is as ever, also where both come in one frame.
        v.time += 1.0;
        v.click(beside(2), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), std::mem::take(&mut v.cmds)), (vec![2], vec![Cmd::Open]));
        v.time += 1.0;
        let button = |pressed| Event::PointerButton { pos: beside(4), button: PointerButton::Primary, pressed, modifiers: NONE };
        v.frame(vec![Event::PointerMoved(beside(4))], NONE);
        v.frame(vec![button(true), button(false)], NONE);
        assert_eq!((v.selected(), std::mem::take(&mut v.cmds)), (vec![4], vec![Cmd::Open]));
    }

    #[test]
    fn a_row_of_the_list_is_selected_by_a_click_anywhere_in_it() {
        let mut v = View::new();
        v.whole = true;
        v.click(beside(1), PointerButton::Primary, NONE);
        assert_eq!(v.selected(), [1]);
        v.click(beside(3), PointerButton::Primary, CTRL);
        v.click(beside(5), PointerButton::Primary, SHIFT);
        assert_eq!(v.selected(), [3, 4, 5], "with Ctrl and Shift as on the name");
        v.click(beside(4), PointerButton::Primary, CTRL);
        assert_eq!((v.selected(), &v.cmds), (vec![3, 5], &vec![]));
        // Two clicks there open it; not with a key held.
        v.time += 1.0;
        v.click(beside(2), PointerButton::Primary, NONE);
        assert!(v.cmds.is_empty());
        v.click(beside(2), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), std::mem::take(&mut v.cmds)), (vec![2], vec![Cmd::Open]));
        v.time += 1.0;
        v.click(beside(6), PointerButton::Primary, CTRL);
        v.click(beside(6), PointerButton::Primary, CTRL);
        assert_eq!((v.selected(), &v.cmds), (vec![2], &vec![]));
        // Under the rows and right of them is still empty space.
        v.click(pos2(350.0, 50.0), PointerButton::Primary, CTRL);
        assert_eq!(v.selected(), [2]);
        v.click(pos2(50.0, 220.0), PointerButton::Primary, NONE);
        assert!(v.selected().is_empty());

        // A press beside the name that moves is a rubber band, and selects nothing by itself; one on the name drags the item.
        v.time += 1.0;
        v.click(beside(8), PointerButton::Primary, NONE);
        v.button(beside(1), PointerButton::Primary, true, NONE);
        assert_eq!(v.selected(), [8], "the press alone does nothing");
        v.drag(beside(1), &[pos2(150.0, 70.0)], NONE);
        v.release(pos2(150.0, 70.0));
        assert_eq!((v.selected(), &v.cmds), (vec![1, 2, 3], &vec![]));
        v.drag(name(5), &[name(9)], NONE);
        v.release(name(9));
        assert_eq!((v.selected(), std::mem::take(&mut v.cmds)), (vec![5], vec![Cmd::Drag(vec!["/d/f5".into()], false)]));

        // With one click to open, one beside the name opens too.
        set_single_click(&v.ctx, true);
        v.time += 1.0;
        v.click(beside(7), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![7], &vec![Cmd::Open]));
    }

    #[test]
    fn a_row_of_the_list_is_one_thing_for_the_other_buttons_too() {
        let mut v = View::new();
        v.whole = true;
        let menu = |v: &mut View, at: Pos2| {
            v.click(at, PointerButton::Secondary, NONE);
            v.frame(Vec::new(), NONE);
            let seen = (v.selected(), v.menu);
            v.key(NONE, Key::Escape);
            seen
        };
        v.click(name(1), PointerButton::Primary, NONE);
        // Beside a name as on it: the row alone if it was not selected, and its menu.
        assert_eq!(menu(&mut v, name(3)), (vec![3], Some(true)));
        assert_eq!(menu(&mut v, beside(6)), (vec![6], Some(true)));
        // Beside one of several selected: all of them.
        v.click(beside(8), PointerButton::Primary, CTRL);
        assert_eq!(menu(&mut v, beside(6)), (vec![6, 8], Some(true)));
        // Under the rows and right of them is the empty space, which has the folder's own: nothing is selected then.
        assert_eq!(menu(&mut v, pos2(350.0, 50.0)), (vec![], Some(false)));
        v.click(beside(2), PointerButton::Primary, NONE);
        assert_eq!(menu(&mut v, pos2(50.0, 220.0)), (vec![], Some(false)));
        // Pressed beside `f1` and let go when the listing has put `f0` there: no menu, of neither.
        v.button(beside(1), PointerButton::Secondary, true, NONE);
        let place = Place::Folder("/d".into());
        let mut entries = vec![Entry::bare("/d/a".into(), Kind::Folder)];
        entries.extend((0..10).map(|i| Entry::bare(format!("/d/f{i}").into(), Kind::File)));
        v.pane.loaded(&place, Ok(entries));
        v.frame(Vec::new(), NONE);
        v.button(beside(1), PointerButton::Secondary, false, NONE);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.selected(), v.menu), (vec![], None));
        // The middle button anywhere in a folder's row opens it in a tab, and selects nothing; a file's does nothing.
        v.click(beside(1), PointerButton::Middle, NONE);
        assert_eq!(v.cmds, []);
        v.click(beside(0), PointerButton::Middle, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![], &vec![Cmd::OpenTab(Place::Folder("/d/a".into()))]));
    }

    #[test]
    fn a_double_click_opens() {
        let mut v = View::new();
        v.click(name(2), PointerButton::Primary, NONE);
        assert!(v.cmds.is_empty());
        v.click(name(2), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![2], &vec![Cmd::Open]));
        // Not with a key held, which selects; and not when the first click was on another item.
        let mut v = View::new();
        v.click(name(2), PointerButton::Primary, CTRL);
        v.click(name(2), PointerButton::Primary, CTRL);
        assert_eq!((v.selected(), &v.cmds), (vec![], &vec![]));
        v.click(name(2), PointerButton::Primary, NONE);
        v.pane.click(4, Mods::default()); // as if the list had changed under the pointer
        v.click(name(2), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![2], &vec![]));
    }

    #[test]
    fn one_click_opens_if_that_is_set() {
        let mut v = View::new();
        set_single_click(&v.ctx, true);
        v.click(name(2), PointerButton::Primary, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![2], &vec![Cmd::Open]));
        // Not once more with the second click of a double click.
        v.click(name(2), PointerButton::Primary, NONE);
        assert_eq!(v.cmds.len(), 1);
        // With a key held it selects, as ever.
        v.click(name(4), PointerButton::Primary, CTRL);
        v.click(name(6), PointerButton::Primary, SHIFT);
        assert_eq!((v.selected(), v.cmds.len()), (vec![4, 5, 6], 1));
    }

    #[test]
    fn a_band_selects_what_it_covers() {
        let mut v = View::new();
        v.click(name(8), PointerButton::Primary, NONE);
        // From the right of row 1, down and to the left over rows 2 and 3, and back up to row 2.
        v.drag(beside(1), &[pos2(150.0, 70.0)], NONE);
        assert_eq!(v.selected(), [1, 2, 3], "and what was selected no longer is");
        v.drag(pos2(150.0, 70.0), &[], NONE); // still held
        v.frame(vec![Event::PointerMoved(pos2(150.0, 50.0))], NONE);
        assert_eq!(v.selected(), [1, 2]);
        v.release(pos2(150.0, 50.0));
        assert_eq!(v.selected(), [1, 2]);
        // With Ctrl a band adds, and a third keeps what the second took.
        v.drag(beside(4), &[pos2(260.0, 95.0)], CTRL);
        v.release(pos2(260.0, 95.0));
        assert_eq!(v.selected(), [1, 2, 4]);
        v.drag(beside(6), &[pos2(260.0, 150.0)], CTRL);
        assert_eq!(v.selected(), [1, 2, 4, 6, 7]);
        v.release(pos2(260.0, 150.0));
        assert_eq!(v.selected(), [1, 2, 4, 6, 7]);
        // A press on a name is no band: the item is dragged out, once however far, and alone if it was not selected.
        v.drag(name(5), &[name(9)], NONE);
        v.release(name(9));
        assert_eq!((v.selected(), std::mem::take(&mut v.cmds)), (vec![5], vec![Cmd::Drag(vec!["/d/f5".into()], false)]));
        // One of those selected takes the others with it.
        v.click(name(7), PointerButton::Primary, CTRL);
        v.drag(name(5), &[name(2)], NONE);
        v.release(name(2));
        assert_eq!((v.selected(), std::mem::take(&mut v.cmds)), (vec![5, 7], vec![Cmd::Drag(vec!["/d/f5".into(), "/d/f7".into()], false)]));
        // The entries change while a band is held: it has what it covers by name.
        v.drag(beside(0), &[beside(1)], NONE);
        assert_eq!(v.pane.selected_paths(), [PathBuf::from("/d/f0"), "/d/f1".into()]);
        let place = v.pane.place().clone();
        v.pane.loaded(&place, Ok((1..10).map(|i| Entry::bare(format!("/d/f{i}").into(), Kind::File)).collect()));
        v.frame(vec![Event::PointerMoved(beside(2))], NONE);
        assert_eq!(v.pane.selected_paths(), [PathBuf::from("/d/f1"), "/d/f2".into(), "/d/f3".into()]);
    }

    #[test]
    fn a_right_click_opens_the_menu_of_what_is_under_it() {
        let mut v = View::new();
        v.click(name(1), PointerButton::Primary, NONE);
        // On an item that is not selected: that item alone.
        v.click(name(3), PointerButton::Secondary, NONE);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.selected(), v.menu), (vec![3], Some(true)));
        // On one of those selected: all of them.
        v.click(name(5), PointerButton::Primary, CTRL);
        v.frame(Vec::new(), NONE);
        assert_eq!(v.menu, None, "a click closes it");
        v.click(name(3), PointerButton::Secondary, NONE);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.selected(), v.menu), (vec![3, 5], Some(true)));
        // On empty space, the rest of a row too: the folder's own, and nothing is selected.
        v.click(beside(3), PointerButton::Secondary, NONE);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.selected(), v.menu), (vec![], Some(false)));
        // While it is open the keys are the menu's.
        v.key(NONE, Key::ArrowDown);
        assert!(v.selected().is_empty());
        v.key(NONE, Key::Escape);
        assert_eq!(v.menu, None);
    }

    #[test]
    fn the_keyboard_s_menu_opens_at_the_focused_item() {
        let at = |v: &View| v.ctx.data(|d| d.get_temp::<Menu>(menu_id())).map(|menu| menu.at);
        let mut v = View::new();
        v.frame(Vec::new(), NONE);
        open_menu_at_focus(&v.ctx, &v.pane);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.menu, at(&v)), (Some(false), Some(pos2(8.0, 8.0))), "nothing selected: the folder's, at the corner");
        v.key(NONE, Key::Escape);
        v.key(NONE, Key::ArrowDown);
        v.key(NONE, Key::ArrowDown);
        open_menu_at_focus(&v.ctx, &v.pane);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.menu, at(&v)), (Some(true), Some(pos2(8.0, 40.0))), "under the second row's name");
        v.key(NONE, Key::Escape);
        // The focus moved off the selection: the menu is the selection's, but not at the focus.
        v.key(CTRL, Key::ArrowDown);
        open_menu_at_focus(&v.ctx, &v.pane);
        v.frame(Vec::new(), NONE);
        assert_eq!((v.menu, at(&v)), (Some(true), Some(pos2(8.0, 8.0))));
    }

    #[test]
    fn the_keys_move_select_and_find() {
        let mut v = View::new();
        v.key(NONE, Key::ArrowDown);
        assert_eq!((v.selected(), v.pane.scroll), (vec![0], Scroll::Focus));
        for _ in 0..3 {
            v.key(SHIFT, Key::ArrowDown);
        }
        assert_eq!(v.selected(), [0, 1, 2, 3]);
        v.key(CTRL, Key::ArrowDown);
        v.key(CTRL, Key::ArrowDown);
        assert_eq!((v.selected(), v.pane.focused()), (vec![0, 1, 2, 3], Some(5)));
        v.key(NONE, Key::Space);
        assert_eq!(v.selected(), [0, 1, 2, 3, 5]);
        v.key(NONE, Key::Space);
        assert_eq!(v.selected(), [0, 1, 2, 3]);
        v.key(NONE, Key::End);
        assert_eq!(v.selected(), [9]);
        v.key(SHIFT, Key::PageUp);
        assert_eq!(v.selected(), [5, 6, 7, 8, 9]);
        v.key(NONE, Key::Home);
        v.key(NONE, Key::PageDown);
        assert_eq!(v.selected(), [4]);
        // Left and Right are nothing in one column, and Alt with an arrow is the window's.
        v.key(NONE, Key::ArrowRight);
        v.key(Modifiers::ALT, Key::ArrowDown);
        assert_eq!(v.selected(), [4]);

        // Typing finds a name; a space in it is a letter, and no Space.
        v.pane.scroll = Scroll::Stay;
        v.type_text("f");
        v.type_text("7");
        assert_eq!((v.selected(), v.pane.scroll), (vec![7], Scroll::Focus));
        v.frame(vec![Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: NONE }, Event::Text(" ".into())], NONE);
        assert_eq!(v.selected(), [7], "not toggled");
        // A held key goes on.
        v.frame(vec![Event::Key { key: Key::ArrowUp, physical_key: None, pressed: true, repeat: true, modifiers: NONE }], NONE);
        assert_eq!(v.selected(), [6]);

        // Tab goes past the items and the space between them: they keep the keys.
        v.key(NONE, Key::Tab);
        v.key(NONE, Key::ArrowDown);
        assert_eq!((v.ctx.memory(|m| m.focused()), v.selected()), (None, vec![7]));
        v.key(NONE, Key::ArrowUp);

        // While a text field has the keyboard the keys are its own.
        v.field = true;
        v.frame(Vec::new(), NONE);
        v.key(NONE, Key::ArrowDown);
        v.type_text("f1");
        assert_eq!(v.selected(), [6]);
    }

    #[test]
    fn space_presses_a_focused_button_and_is_no_letter() {
        let mut v = View::new();
        let place = v.pane.place().clone();
        v.pane.loaded(&place, Ok(["a b", "ab"].map(|name| Entry::bare(format!("/d/{name}").into(), Kind::File)).to_vec()));
        for (button, want) in [(true, "/d/ab"), (false, "/d/a b")] {
            v.button = button;
            v.frame(Vec::new(), NONE);
            std::thread::sleep(std::time::Duration::from_millis(1100)); // another name begins
            v.type_text("a");
            v.frame(vec![Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: NONE }, Event::Text(" ".into())], NONE);
            v.type_text("b");
            assert_eq!(v.pane.selected_paths(), [PathBuf::from(want)], "with a button: {button}");
        }
    }

    #[test]
    fn a_middle_click_on_a_folder_opens_it_in_a_tab() {
        let mut v = View::new();
        let place = v.pane.place().clone();
        v.pane.loaded(&place, Ok(vec![Entry::bare("/d/a".into(), Kind::Folder), Entry::bare("/d/b".into(), Kind::File)]));
        v.frame(Vec::new(), NONE);
        v.click(name(1), PointerButton::Primary, NONE);
        v.click(name(1), PointerButton::Middle, NONE);
        assert_eq!(v.cmds, []);
        v.click(name(0), PointerButton::Middle, NONE);
        assert_eq!((v.selected(), &v.cmds), (vec![1], &vec![Cmd::OpenTab(Place::Folder("/d/a".into()))]));
    }

    #[test]
    fn only_the_pane_with_the_focus_has_the_keys() {
        let mut v = View::new();
        v.keys = false;
        v.key(NONE, Key::ArrowDown);
        v.type_text("f3");
        assert!(v.selected().is_empty());
        // The pointer is not the keyboard: a click there still selects.
        v.click(name(2), PointerButton::Primary, NONE);
        assert_eq!(v.selected(), [2]);
    }

    #[test]
    fn a_search_that_could_not_read_everything_has_still_ended() {
        let mut pane = Pane::new(Place::Search { root: "/d".into(), text: "zzz".into(), contents: true });
        pane.ended(Ok(Some("2 folders could not be read".into())));
        assert_eq!((nothing(&pane), pane.remark(), pane.error()), (Some(("No names or files contain “zzz”".into(), false)), Some("2 folders could not be read"), None));
    }

    #[test]
    fn an_empty_view_says_why() {
        let said = nothing;
        let quiet = |text: &str| Some((text.to_owned(), false));
        let place = Place::Folder("/d".into());
        let mut pane = Pane::new(place.clone());
        assert_eq!(said(&pane), None, "not in the first moment of its reading");
        pane.asked -= SLOW;
        assert_eq!(said(&pane), quiet("Reading this folder…"));
        pane.asked -= crate::ui::SILENT;
        assert_eq!(said(&pane), quiet("This folder is slow to answer"));
        pane.asked -= crate::ui::DEAD - crate::ui::SILENT;
        assert_eq!(said(&pane), Some(("This folder does not answer. Reload (F5) asks it again.".into(), true)));
        pane.crowded_out = true;
        assert_eq!(said(&pane), Some(("Too many folders do not answer: this one waits for them".into(), true)));
        pane.loaded(&place, Ok(Vec::new()));
        assert_eq!(said(&pane), quiet("Empty folder"));
        pane.loaded(&place, Ok(vec![Entry::bare("/d/a".into(), Kind::File)]));
        assert_eq!(said(&pane), None);
        pane.set_filter("zz");
        assert_eq!(said(&pane), quiet("No names contain “zz”"));
        pane.set_filter("");
        // What failed is said as that, with the reason and without the system's number.
        pane.loaded(&place, Err("Permission denied (os error 13)".into()));
        assert_eq!(said(&pane), Some(("“d” can't be read: permission denied".into(), true)));
        for (place, want) in [(Place::Recent, "No recent files"), (Place::Trash, "The Trash is empty"), (Place::Search { root: "/d".into(), text: "x".into(), contents: false }, "No names contain “x”")] {
            let mut pane = Pane::new(place.clone());
            if matches!(place, Place::Search { .. }) {
                assert_eq!(said(&pane), quiet("Searching…"), "before anything is found");
            }
            pane.loaded(&place, Ok(Vec::new()));
            pane.ended(Ok(None));
            assert_eq!(said(&pane), quiet(want));
        }
        let mut pane = Pane::new(Place::Recent);
        pane.loaded(&Place::Recent, Err("No".into()));
        assert_eq!(said(&pane), Some(("Recent can't be shown: no".into(), true)));
    }

    #[test]
    fn a_hidden_file_s_name_is_in_the_quieter_role() {
        let t = cur();
        let hidden = Entry { hidden: true, ..Entry::bare("/d/.profile".into(), Kind::File) };
        for fill in [t.bg, t.surface, t.raised] {
            assert_eq!(name_ink(&hidden, fill), t.on(fill, t.subtle));
            assert_eq!(name_ink(&Entry::bare("/d/a".into(), Kind::File), fill), t.on(fill, t.text));
        }
        assert_ne!(t.subtle, t.text);
    }

    #[test]
    fn up_and_down_in_a_grid_with_headings() {
        // Lines of three: `0 1 2`, `3 4` | `5` | `6 7 8`, `9`.
        let mut rows = Vec::new();
        for group in [0..5, 5..6, 6..10] {
            rows.push(Row::Header(String::new()));
            rows.extend(group.map(Row::Item));
        }
        let go = |rows: &[Row], down| (0..10).map(|from| super::vertical(rows, 3, from, down)).collect::<Vec<_>>();
        assert_eq!(go(&rows, true), [3, 4, 4, 5, 5, 6, 9, 9, 9, 9]);
        assert_eq!(go(&rows, false), [0, 0, 0, 0, 1, 3, 5, 5, 5, 6]);
        // Without headings, as far as a line is long; past the ends, to the end.
        let plain: Vec<Row> = (0..10).map(Row::Item).collect();
        assert_eq!(go(&plain, true), [3, 4, 5, 6, 7, 8, 9, 9, 9, 9]);
        assert_eq!(go(&plain, false), [0, 0, 0, 0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn arrow_steps() {
        let steps = |key, columns| super::arrow_steps(key, columns, 12);
        for (key, grid, list) in [
            (Key::ArrowDown, Some(4), Some(1)),
            (Key::ArrowUp, Some(-4), Some(-1)),
            (Key::ArrowRight, Some(1), None),
            (Key::ArrowLeft, Some(-1), None),
            (Key::PageDown, Some(12), Some(12)),
            (Key::PageUp, Some(-12), Some(-12)),
            (Key::Home, Some(isize::MIN), Some(isize::MIN)),
            (Key::End, Some(isize::MAX), Some(isize::MAX)),
            (Key::Enter, None, None),
            (Key::A, None, None),
        ] {
            assert_eq!((steps(key, 4), steps(key, 1)), (grid, list), "{key:?}");
        }
        // A view too small for one item still moves by one.
        assert_eq!((super::arrow_steps(Key::PageDown, 0, 0), super::arrow_steps(Key::ArrowDown, 0, 0)), (Some(1), Some(1)));
    }
}
