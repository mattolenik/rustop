//! The bar: draws `BarState` and maps clicks and scrolls to actions.
use crate::actions::{self, Action};
use crate::model::{BarState, Bt, Focus, Mem, Net, ScratchWin, SwayState, TrayEntry, Update};
use crate::theme::FONT_SIZE;
use crate::layout::{Arrange, Drag, Item};
use crate::{clock, icons, net, tray, weather, wl};
use egui::layers::ShapeIdx;
use egui::{Color32, Event, FontId, Layout, Pos2, Rect, Response, Sense, Shape, TextureHandle, Ui, UiBuilder, pos2, vec2};
use rustop_common::sway_settings::{self, Values};
use rustop_common::windows::{self, Windows};
use rustop_common::Palette;
use std::collections::HashMap;

const PAD: f32 = 17.0;
/// Between modules: yambar's `spacing: 10` pads both sides of each module.
const GAP: f32 = 20.0;
const TITLE_MAX: usize = 80;
/// How far the highlight behind an item reaches past it on each side, into the gaps.
const HIGHLIGHT_PAD: f32 = 7.0;
const PREVIEW_TITLE_MAX: usize = 60;
const PREVIEW_PAD: f32 = 10.0;
const JIGGLE_DEG: f32 = 2.0;
const JIGGLE_MAX_PX: f32 = 2.0;
const JIGGLE_HZ: f64 = 4.0;

#[cfg(test)]
use test_rects::record;
#[cfg(not(test))]
fn record(_: &str, _: Rect) {}

pub fn format_mem(m: &Mem) -> (String, String) {
    (format!("\u{efc5}  {:.1}/{:.1}G", m.used_gib, m.total_gib), format!("\u{f04e1} {:.1}G", m.swap_used_gib))
}

/// memswap.sh's rule: warn once the truncated swap percentage reaches 1.
pub fn swap_color(t: &Palette, m: &Mem) -> Color32 {
    if m.swap_total_gib > 0.0 && (m.swap_used_gib * 100.0 / m.swap_total_gib) as u32 > 0 { t.warn } else { t.dim }
}

fn set<T: PartialEq>(slot: &mut T, v: T) -> bool {
    let changed = *slot != v;
    *slot = v;
    changed
}

/// Stores `u`; true when the bar's visible text or colours changed.
pub fn apply(s: &mut BarState, u: Update) -> bool {
    match u {
        Update::Sway(mut w) => {
            // The bar has the keyboard: the window behind it is still the one it was.
            if w.focus == Focus::Elsewhere {
                w.title.clone_from(&s.sway.title);
            }
            set(&mut s.sway, w)
        }
        Update::Cpu(c) => set(&mut s.cpu, c),
        Update::Mem(m) => {
            let t = rustop_common::cur();
            let shown = |m: &Mem| (format_mem(m), swap_color(&t, m));
            let changed = s.mem.as_ref().map(shown) != m.as_ref().map(shown);
            s.mem = m;
            changed
        }
        Update::Net(n) => set(&mut s.net, n),
        Update::Bluetooth(b) => set(&mut s.bt, b),
        Update::Volume(v) => set(&mut s.volume, v),
        Update::Brightness(b) => set(&mut s.brightness, b),
        Update::Weather(w) => set(&mut s.weather, w),
        Update::Tick => set(&mut s.clock, clock::now_strings()),
        Update::Tray(t) => set(&mut s.tray, t),
        Update::AppMenu(m) => set(&mut s.appmenu, m),
        Update::Notifications(n) => set(&mut s.notifications, n),
        Update::Theme => true,
        Update::Highlight(item) => set(&mut s.highlight, item),
        Update::Icon(..) | Update::KeyboardReleased | Update::Layout => false, // handled in main
    }
}

/// Every press and release on one item is a click. egui gives up on one that moves 6 px or lasts
/// 0.8 s, taking it for a drag: a click made while the pointer is still gliding did nothing.
/// Nothing on the bar or in its menus is both clicked and dragged. See [`released_on`].
pub fn any_press_is_a_click(ctx: &egui::Context) {
    ctx.options_mut(|o| {
        o.input_options.max_click_dist = f32::INFINITY;
        o.input_options.max_click_duration = f64::INFINITY;
    });
}

/// With [`any_press_is_a_click`] egui gives the click to the widget pressed wherever the button
/// is let go: here only on it, so a press can still be taken back by sliding off, and a menu
/// never runs another row than the one under the pointer.
fn released_on(mut r: Response) -> Response {
    if !r.contains_pointer() && !r.ctx.rect_contains_pointer(r.layer_id, r.interact_rect) {
        r.flags.remove(egui::response::Flags::CLICKED);
    }
    r
}

/// Room for a widget `size` large. One that is clicked also takes the clicks half the gap to its
/// neighbours on each side of that room: an icon's glyph is wider than its cell and overhangs it
/// on the right, and a click on that part of the icon, as one just beside any item, did nothing.
fn allocate(ui: &mut Ui, size: egui::Vec2, sense: Sense) -> (Rect, Response) {
    let (id, rect) = ui.allocate_space(size);
    let reach = if sense.senses_click() { ui.spacing().item_spacing.x / 2.0 } else { 0.0 };
    let mut r = ui.interact(rect.expand2(vec2(reach, 0.0)), id, sense);
    r.rect = rect; // what the callers paint in and place menus and popups under
    (rect, r)
}

fn font() -> FontId {
    FontId::proportional(FONT_SIZE)
}

fn text_width(ui: &Ui, s: &str) -> f32 {
    ui.painter().layout_no_wrap(s.to_owned(), font(), rustop_common::cur().text).size().x
}

/// One full-height clickable text item, optionally on a filled background.
fn text(ui: &mut Ui, s: &str, fg: Color32, bg: Option<Color32>) -> Response {
    released_on(text_sensing(ui, s, fg, bg, Sense::click()))
}

fn text_sensing(ui: &mut Ui, s: &str, fg: Color32, bg: Option<Color32>, sense: Sense) -> Response {
    let galley = ui.painter().layout_no_wrap(s.to_owned(), font(), fg);
    let (rect, resp) = allocate(ui, vec2(galley.size().x, ui.available_height()), sense);
    if let Some(bg) = bg {
        ui.painter().rect_filled(rect, 0.0, bg);
    }
    ui.painter().galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, fg);
    resp
}

/// A clickable icon with a space's padding each side, or `fallback` text until it loads.
fn icon_item(ui: &mut Ui, tex: Option<&TextureHandle>, fallback: &str) -> Response {
    let Some(tex) = tex else { return text(ui, &format!(" {fallback} "), rustop_common::cur().text, None) };
    let side = icons::SIZE as f32;
    let (rect, r) = allocate(ui, vec2(side + 2.0 * text_width(ui, " "), ui.available_height()), Sense::click());
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(tex.id(), Rect::from_center_size(rect.center(), vec2(side, side)), uv, Color32::WHITE);
    released_on(r)
}

/// Hover only, so a right-click on a divider reaches the bar's background.
fn sep(ui: &mut Ui) -> Response {
    text_sensing(ui, "\u{2502}", rustop_common::cur().raised, None, Sense::hover())
}

/// Extra space on top of the usual item gap, so the total gap is `px`.
fn gap(ui: &mut Ui, px: f32) {
    ui.add_space(px - ui.spacing().item_spacing.x);
}

/// Wheel delta (positive = up) while the pointer is over `r`.
fn wheel(ui: &Ui, r: &Response) -> f32 {
    if !r.hovered() {
        return 0.0;
    }
    ui.input(|i| i.events.iter().map(|e| if let Event::MouseWheel { delta, .. } = e { delta.y } else { 0.0 }).sum())
}

fn rtl(ui: &Ui) -> bool {
    ui.layout().main_dir() == egui::Direction::RightToLeft
}

/// `parts`, given left to right, in the order `ui` must draw them to read that way.
fn ltr<T>(ui: &Ui, parts: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut v: Vec<T> = parts.into_iter().collect();
    if rtl(ui) {
        v.reverse();
    }
    v
}

/// Two texts 21 px apart as one clickable piece.
fn pair(ui: &mut Ui, left: (&str, Color32), right: (&str, Color32)) -> Response {
    let [a, b] = if rtl(ui) { [right, left] } else { [left, right] };
    let a = text_sensing(ui, a.0, a.1, None, Sense::click());
    gap(ui, 21.0);
    // One item: a press on either half may be let go on the other, or between them.
    released_on(a.union(text_sensing(ui, b.0, b.1, None, Sense::click())))
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_owned() } else { s.chars().take(max - 1).chain(['…']).collect() }
}

/// The context menu's reserved address: tray addresses are D-Bus names, so it can't collide.
pub const BAR_MENU: &str = "bar";

/// The context menu's Settings row.
pub const BAR_SETTINGS: i32 = 1;

/// Row 0 starts or ends rearranging. Showing and hiding items is the settings app's.
pub fn bar_menu(a: &Arrange) -> Vec<TrayEntry> {
    let row = |id, label: &str| TrayEntry { id, label: label.into(), enabled: true, ..Default::default() };
    vec![row(0, if a.on { "Done" } else { "Rearrange" }), TrayEntry { separator: true, ..Default::default() }, row(BAR_SETTINGS, "Settings…")]
}

/// A click on the context menu's row `id`: what to run, if anything. Every row closes the menu.
pub fn bar_menu_click(a: &mut Arrange, id: i32) -> Option<Action> {
    match id {
        0 => {
            a.on = !a.on;
            a.drag = None;
            None
        }
        BAR_SETTINGS => Some(actions::settings(Some("statusbar"))),
        _ => None,
    }
}

pub fn bar(ui: &mut Ui, s: &BarState, a: &mut Arrange, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame) -> Vec<Action> {
    frame.hover_rect = None;
    frame.menu = None;
    let mut acts = Vec::new();
    if a.on && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        a.on = false;
        if a.drag.take().is_some() {
            acts.push(Action::SaveLayout);
        }
    } else if a.on {
        ui.ctx().request_repaint(); // the jiggle
    }
    let full = ui.max_rect();
    // The surface is transparent: it reaches below the bar, over the popups' top borders.
    ui.painter().rect_filled(full, 0.0, rustop_common::cur().bg);
    frame.popup_tops.clone_from(&s.sway.popup_tops);
    ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
    // Registered first, so every item drawn later sits on top and takes its own clicks.
    let background = ui.interact(full, ui.scope_id().with("bar-background"), Sense::click());
    if background.secondary_clicked() {
        let x = background.interact_pointer_pos().map_or(full.center().x, |p| p.x);
        frame.menu = Some((Rect::from_x_y_ranges(x..=x, full.y_range()), BAR_MENU.into()));
    }
    let [left_items, right_items] = a.layout.visible().map(|side| side.into_iter().filter(|&i| shows(i, s, a.on)).collect::<Vec<_>>());
    // Rearranging: the items' clicks, wheel steps, previews and tray menus go nowhere.
    let (mut no_frame, mut no_acts) = (wl::Frame::default(), Vec::new());
    // The window's title and the app's menu give way to their items' names.
    let named = a.on.then(|| BarState { appmenu: Vec::new(), sway: SwayState { title: None, ..s.sway.clone() }, ..s.clone() });
    let s = named.as_ref().unwrap_or(s);
    let (f, ac) = if a.on { (&mut no_frame, &mut no_acts) } else { (&mut *frame, &mut acts) };
    // The right side first: the left side gets what room it leaves.
    let right = ui.scope_builder(UiBuilder::new().max_rect(full).layout(Layout::right_to_left(egui::Align::Center)), |ui| {
        ui.add_space(PAD);
        side(ui, &right_items, s, icons, f, ac, full.right())
    });
    let left = Rect::from_min_max(full.min, pos2(right.response.rect.left() - GAP, full.max.y));
    let left = ui.scope_builder(UiBuilder::new().max_rect(left).layout(Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.set_clip_rect(left);
        ui.add_space(PAD);
        // The system menu's button: always first, never hidden or moved, and live while rearranging.
        let system = text(ui, " \u{2663} ", rustop_common::cur().text, None);
        record("system", system.rect);
        if !left_items.is_empty() {
            sep(ui);
        }
        (system, ui.cursor().left(), side(ui, &left_items, s, icons, f, ac, full.right()))
    });
    let (system, left_start, mut drawn) = left.inner;
    if system.clicked() {
        frame.menu = Some((system.rect, crate::system::MENU.into()));
    }
    let n_left = left_items.len();
    drawn.extend(right.inner);
    if drawn.is_empty() {
        // Nothing to jiggle: don't hold the keyboard for it.
        a.on = false;
        if a.drag.take().is_some() {
            acts.push(Action::SaveLayout);
        }
    } else if a.on {
        if drag(ui, a, &mut drawn, n_left, left_start) {
            acts.push(Action::SaveLayout);
        }
        let t = ui.input(|i| i.time);
        for (n, &(item, rect, start, end)) in drawn.iter().enumerate() {
            if a.drag.is_none_or(|d| d.item != item) {
                move_shapes(ui, (start, end), rect.center(), jiggle_angle(t, n, rect.width()), 0.0);
            }
        }
    }
    for (item, rect, ..) in &drawn {
        record(&format!("item:{}", item.id()), *rect);
    }
    frame.keyboard = a.on;
    acts
}

/// A window title on one line: control characters (newlines included) become spaces.
pub fn one_line(s: &str, max: usize) -> String {
    truncate(&s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>(), max)
}

/// The hover preview: the live thumbnail (or the large icon until one arrives) over the title.
pub fn preview(ui: &mut Ui, w: &ScratchWin, icon: Option<&TextureHandle>, thumb: Option<egui::load::SizedTexture>) {
    let t = rustop_common::cur();
    let full = ui.max_rect();
    let p = ui.painter();
    p.rect_filled(full, 0.0, t.bg); // the popup surface is transparent
    p.rect_stroke(full.shrink(0.5), 0.0, (1.0, t.raised), egui::StrokeKind::Inside);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    // shortcut: 1 texel per point, so blurry at scale > 1; capture at THUMB_W * scale for HiDPI.
    let img_h = match thumb {
        Some(t) => {
            let [tw, th] = [t.size.x, t.size.y];
            p.image(t.id, Rect::from_min_size(pos2(full.center().x - tw / 2.0, full.top() + PREVIEW_PAD / 2.0), vec2(tw, th)), uv, Color32::WHITE);
            th
        }
        None => {
            let side = crate::wl::PREVIEW_ICON as f32;
            let at = Rect::from_min_size(pos2(full.center().x - side / 2.0, full.top() + PREVIEW_PAD / 2.0), vec2(side, side));
            if let Some(tex) = icon {
                p.image(tex.id(), at, uv, Color32::WHITE);
            } else {
                p.text(at.center(), egui::Align2::CENTER_CENTER, icons::fallback_glyph(&w.app_id), FontId::proportional(side * 0.6), t.text);
            }
            side
        }
    };
    let title_y = (full.top() + PREVIEW_PAD / 2.0 + img_h + full.bottom()) / 2.0;
    let title = p.layout_no_wrap(one_line(&w.title, PREVIEW_TITLE_MAX), FontId::proportional(15.0), t.text);
    let x = (full.center().x - title.size().x / 2.0).max(full.left() + PREVIEW_PAD);
    p.with_clip_rect(full.shrink2(vec2(PREVIEW_PAD, 0.0))).galley(pos2(x, title_y - title.size().y / 2.0), title, t.text);
}

/// The notifications item: `󰂚 N` (accent) with notifications, `󰂜` (dim) without, `󰂛` (dim) in
/// do-not-disturb, plus the count if any.
pub fn notifications_label(t: &Palette, state: Option<(u32, bool)>) -> (String, Color32) {
    let (n, dnd) = state.unwrap_or_default();
    let glyph = match (dnd, n) {
        (true, _) => "\u{f009b}",
        (false, 0) => "\u{f009c}",
        _ => "\u{f009a}",
    };
    let label = if n > 0 { format!(" {glyph} {n} ") } else { format!(" {glyph} ") };
    (label, if n > 0 && !dnd { t.accent } else { t.dim })
}

/// sway's binding mode, unless it is the default one.
fn sway_mode(s: &BarState) -> Option<&str> {
    Some(s.sway.mode.as_str()).filter(|m| !m.is_empty() && *m != "default")
}

/// Whether `item` has anything to draw now.
fn shows(item: Item, s: &BarState, rearranging: bool) -> bool {
    match item {
        Item::Workspaces => !s.sway.workspaces.is_empty() || sway_mode(s).is_some(),
        Item::Scratchpad => !s.sway.scratch.is_empty(),
        // While rearranging its name stands in, see `bar`.
        Item::Title => s.sway.title.is_some() || rearranging,
        Item::Menu => !s.appmenu.is_empty() || rearranging,
        Item::Tray => !s.tray.is_empty(),
        Item::Airdrop | Item::Bluetooth => s.bt != Bt::Hidden,
        Item::Network => s.net.iter().any(|n| *n != Net::Hidden),
        Item::Cpu => s.cpu.is_some(),
        Item::Memory => s.mem.is_some(),
        Item::Volume => s.volume.is_some(),
        // Brightness shows "--" when the monitor is silent: it is the only way to its panel.
        Item::Apps | Item::Buttons | Item::Messages | Item::Signal | Item::Mouse | Item::Brightness | Item::Theme | Item::Weather | Item::Clock | Item::Notifications => true,
    }
}

/// An item as drawn: its rect and the range of its shapes in the layer's paint list.
type Drawn = (Item, Rect, ShapeIdx, ShapeIdx);

fn next_shape(ui: &Ui) -> ShapeIdx {
    ui.ctx().graphics_mut(|g| g.entry(ui.layer_id()).next_idx())
}

/// The box around everything painted by the shapes in `start..end`.
fn ink(ui: &Ui, (start, end): (ShapeIdx, ShapeIdx)) -> Rect {
    let mut all = Rect::NOTHING;
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(ui.layer_id());
        for i in start.0..end.0 {
            list.mutate_shape(ShapeIdx(i), |c| all = all.union(c.shape.visual_bounding_rect()));
        }
    });
    all
}

/// Space between `item` and the divider on its left, where it is not the usual gap.
fn lead(item: Item) -> Option<f32> {
    match item {
        Item::Scratchpad => Some(6.0), // the icons bring a space's padding of their own
        Item::Title => Some(10.0),
        _ => None,
    }
}

/// Draws `items` (given left to right) along `ui`'s direction from where its cursor is, with a
/// divider between each two. Returns them as drawn, left to right.
fn side(ui: &mut Ui, items: &[Item], s: &BarState, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame, acts: &mut Vec<Action>, right: f32) -> Vec<Drawn> {
    let rtl = rtl(ui);
    // Where the next thing starts, and the gap the cursor steps on its own after each one.
    let edge = |ui: &Ui| if rtl { ui.cursor().right() } else { ui.cursor().left() };
    let step = if rtl { -ui.spacing().item_spacing.x } else { ui.spacing().item_spacing.x };
    let mut drawn: Vec<Drawn> = Vec::new();
    for (n, item) in ltr(ui, items.iter().copied()).into_iter().enumerate() {
        if n > 0 {
            // The divider is on the left of this item or, drawing right to left, of the one before.
            if rtl && let Some(px) = lead(drawn[n - 1].0) {
                gap(ui, px);
            }
            sep(ui);
            if !rtl && let Some(px) = lead(item) {
                gap(ui, px);
            }
        }
        let (x0, start) = (edge(ui), next_shape(ui));
        // Filled in below if the item is highlighted: painted first, it is under the item.
        let under = ui.painter().add(Shape::Noop);
        draw_item(ui, item, s, icons, frame, acts, right);
        // The cursor has already stepped past the gap to the next item.
        let x1 = edge(ui) - step;
        let rect = Rect::from_x_y_ranges(x0.min(x1)..=x0.max(x1), ui.max_rect().y_range());
        if s.highlight == Some(item) {
            // Around what is painted, not the space laid out for it: an icon's glyph is wider than
            // its cell and overhangs it on the right, and some items begin with spaces.
            let ink = ink(ui, (start, next_shape(ui)));
            let across = if ink.is_positive() { ink.x_range() } else { rect.x_range() };
            let lit = Rect::from_x_y_ranges(across, rect.y_range()).expand2(vec2(HIGHLIGHT_PAD, 0.0)).shrink2(vec2(0.0, 7.0));
            record("highlight", lit);
            ui.painter().set(under, egui::epaint::RectShape::filled(lit, 6.0, rustop_common::cur().raised));
        }
        drawn.push((item, rect, start, next_shape(ui)));
    }
    if rtl {
        drawn.reverse();
    }
    drawn
}

/// Rearrange mode: a press lifts an item, which then follows the pointer along the bar. It swaps
/// places with a neighbour on its side once past that one's centre, and moves to the other side
/// once past the middle of the bar. `drawn` runs left to right, its first `n_left` being the left
/// side, which starts at x `left_start`; the lifted item's rect is moved to where it is painted.
/// True when the layout is to be saved: at every step, so the settings app's list follows the
/// drag, and when a drag ends.
fn drag(ui: &Ui, a: &mut Arrange, drawn: &mut [Drawn], n_left: usize, left_start: f32) -> bool {
    let full = ui.max_rect();
    for &(item, rect, ..) in drawn.iter() {
        let r = ui.interact(rect, ui.scope_id().with(("drag", item.id())), Sense::drag());
        if let (true, Some(p)) = (r.drag_started_by(egui::PointerButton::Primary), ui.input(|i| i.pointer.press_origin())) {
            a.drag = Some(Drag { item, grab: p.x - rect.left() });
        }
    }
    let Some(d) = a.drag else { return false };
    let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
    let (Some(pos), true, Some(k)) = (pos, down, drawn.iter().position(|e| e.0 == d.item)) else {
        a.drag = None;
        return true;
    };
    let (_, rect, start, end) = drawn[k];
    // Relative to the item's own edges, so a clamped edge lands exactly on its limit.
    let dx = (pos.x - d.grab - rect.left()).min(full.right() - PAD - rect.right()).max(left_start - rect.left());
    // Where the sides meet: the bar's middle, unless a side reaches past it.
    let left_end = n_left.checked_sub(1).map_or(left_start, |i| drawn[i].1.right());
    let right_start = drawn.get(n_left).map_or(full.right(), |e| e.1.left());
    let mid = full.center().x.max(left_end).min(right_start);
    drawn[k].1 = rect.translate(vec2(dx, 0.0));
    // Repainted last, on a backing, so it covers the items it passes over.
    ui.painter().rect_filled(drawn[k].1.expand2(vec2(8.0, 0.0)), 0.0, rustop_common::cur().bg);
    let lifted = ui.ctx().graphics_mut(|g| {
        let list = g.entry(ui.layer_id());
        let mut shapes = Vec::new();
        for i in start.0..end.0 {
            list.mutate_shape(ShapeIdx(i), |c| shapes.push((c.clip_rect, std::mem::replace(&mut c.shape, Shape::Noop))));
        }
        let from = list.next_idx();
        for (_, shape) in shapes {
            list.add(ui.clip_rect(), shape); // not the left side's clip: it may be over the right side now
        }
        (from, list.next_idx())
    });
    move_shapes(ui, lifted, rect.center(), 0.0, dx);
    let c = drawn[k].1.center().x;
    if if k < n_left { c > mid } else { c < mid } {
        a.layout.cross(d.item);
    } else if k > 0 && k != n_left && c < drawn[k - 1].1.center().x {
        a.layout.move_past(d.item, drawn[k - 1].0);
    } else if k + 1 != n_left
        && let Some(&(next, r, ..)) = drawn.get(k + 1)
        && c > r.center().x
    {
        a.layout.move_past(d.item, next);
    } else {
        return false;
    }
    true
}

/// The `index`-th drawn item's tilt at `t` seconds, in radians. Neighbours rock opposite ways,
/// and a wide item turns less, so its ends move at most `JIGGLE_MAX_PX`.
fn jiggle_angle(t: f64, index: usize, width: f32) -> f32 {
    let amp = JIGGLE_DEG.to_radians().min(JIGGLE_MAX_PX / (width / 2.0));
    let a = amp * (t * JIGGLE_HZ * std::f64::consts::TAU).sin() as f32;
    if index.is_multiple_of(2) { a } else { -a }
}

/// Turns the shapes in `start..end` by `angle` about `pivot` as one rigid piece, then shifts them
/// `dx` across. Other kinds of shape than these are only shifted.
fn move_shapes(ui: &Ui, (start, end): (ShapeIdx, ShapeIdx), pivot: Pos2, angle: f32, dx: f32) {
    let rot = egui::emath::Rot2::from_angle(angle);
    let turn = |p: Pos2| pivot + rot * (p - pivot);
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(ui.layer_id());
        for i in start.0..end.0 {
            list.mutate_shape(ShapeIdx(i), |c| {
                match &mut c.shape {
                    Shape::Text(t) => {
                        t.pos = turn(t.pos);
                        t.angle += angle;
                    }
                    Shape::Rect(r) => {
                        r.rect = r.rect.translate(turn(r.rect.center()) - r.rect.center());
                        r.angle += angle;
                    }
                    Shape::Mesh(m) => std::sync::Arc::make_mut(m).rotate(rot, pivot),
                    Shape::LineSegment { points, .. } => *points = points.map(turn),
                    _ => {}
                }
                c.shape.translate(vec2(dx, 0.0));
            });
        }
    });
}

fn draw_item(ui: &mut Ui, item: Item, s: &BarState, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame, acts: &mut Vec<Action>, right: f32) {
    let t = rustop_common::cur();
    match item {
        Item::Apps => {
            if text(ui, "\u{f003b}  Apps", t.blue, None).clicked() {
                acts.push(actions::apps());
            }
        }
        Item::Workspaces => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0; // chips sit flush, as yambar's i3 module draws them
                // The binding mode reads after the chips.
                for w in ltr(ui, s.sway.workspaces.iter().map(Some).chain(sway_mode(s).map(|_| None))) {
                    let Some(w) = w else {
                        text(ui, &format!("  {}", s.sway.mode), t.warn, None);
                        continue;
                    };
                    let (fg, bg) = match w {
                        w if w.focused => (t.bg, Some(t.accent)),
                        w if w.urgent => (t.bg, Some(t.error)),
                        w if w.visible => (t.text, Some(t.raised)),
                        _ => (t.dim, None),
                    };
                    let r = text(ui, &format!(" {} ", w.name), fg, bg);
                    record(&format!("ws:{}", w.name), r.rect);
                    if r.clicked() {
                        acts.push(actions::ws_switch(&w.name));
                    }
                    if r.secondary_clicked() {
                        acts.push(actions::ws_move_here(&w.name));
                    }
                    match wheel(ui, &r) {
                        d if d > 0.0 => acts.push(actions::ws_prev()),
                        d if d < 0.0 => acts.push(actions::ws_next()),
                        _ => {}
                    }
                }
            });
        }
        Item::Buttons => {
            // Previous workspace, next, new.
            for (n, (which, glyph, fg)) in ltr(ui, [(0, " \u{f004d} ", t.dim), (1, " \u{f0054} ", t.dim), (2, " \u{f0415} ", t.blue)]).into_iter().enumerate() {
                if n > 0 {
                    gap(ui, 12.0); // yambar list spacing 7, measured as 12 between ink
                }
                let r = text(ui, glyph, fg, None);
                match which {
                    0 if r.clicked() => acts.push(actions::ws_prev()),
                    1 if r.clicked() => acts.push(actions::ws_next()),
                    2 if r.clicked() || r.secondary_clicked() => acts.push(actions::ws_new(r.secondary_clicked())),
                    _ => {}
                }
            }
        }
        Item::Scratchpad => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for w in ltr(ui, &s.sway.scratch) {
                    let r = icon_item(ui, icons.get(&w.app_id), icons::fallback_glyph(&w.app_id));
                    record(&format!("scratch:{}", w.con_id), r.rect);
                    if w.shown {
                        let line = Rect::from_min_max(pos2(r.rect.left(), r.rect.bottom() - 2.0), r.rect.max);
                        ui.painter().rect_filled(line, 0.0, t.accent);
                    }
                    if r.hovered() {
                        frame.hover_rect = Some((r.rect, w.con_id, w.ft_ident.clone()));
                    }
                    if r.clicked() {
                        acts.push(actions::scratch_click(w));
                    }
                    if r.secondary_clicked() {
                        acts.push(actions::scratch_restore(w));
                    }
                }
            });
        }
        Item::Title => {
            let (title, fg) = match &s.sway.title {
                Some(title) => (truncate(title, TITLE_MAX), t.text),
                None => (item.name().to_owned(), t.dim), // while rearranging, see `shows`
            };
            // Hover only, so a right-click on it reaches the bar's background.
            let r = text_sensing(ui, &title, fg, None, Sense::hover());
            record("title", r.rect);
        }
        Item::Menu if s.appmenu.is_empty() => { // while rearranging, see `shows`
            let r = text_sensing(ui, item.name(), t.dim, None, Sense::hover());
            record("menu", r.rect);
        }
        Item::Menu => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let mut room = ui.available_width();
                let fits = s.appmenu.iter().map(|m| (format!(" {} ", m.title), m)).take_while(|(title, _)| {
                    room -= text_width(ui, title);
                    room >= 0.0
                });
                for (title, m) in ltr(ui, fits.collect::<Vec<_>>()) {
                    let r = text(ui, &title, t.subtle, None);
                    record(&m.addr, r.rect);
                    if r.clicked() {
                        frame.menu = Some((r.rect, m.addr.clone()));
                    }
                }
            });
        }
        Item::Notifications => {
            let (label, color) = notifications_label(&t, s.notifications);
            let r = text(ui, &label, color, None);
            if r.clicked() || r.secondary_clicked() {
                acts.push(actions::notifications(r.secondary_clicked()));
            }
        }
        Item::Clock => {
            let (date, time) = &s.clock;
            let r = pair(ui, (&format!("  {date}"), t.dim), (&format!("  {time}"), t.blue));
            if r.clicked() {
                acts.push(actions::calendar(r.rect.center().x, right));
            }
        }
        Item::Weather => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let (label, st) = weather::label(s.weather.as_ref(), now);
            let r = text(ui, &label, if st == weather::Staleness::Old { t.dim } else { t.text }, None);
            if r.clicked() {
                acts.push(actions::weather(r.rect.center().x, right));
            }
        }
        Item::Volume => {
            let Some(v) = &s.volume else { return };
            let pct = format!("{}%", v.percent);
            let r = if v.muted {
                let r = text(ui, &format!("\u{f075f}  {pct}"), t.dim, None);
                let y = r.rect.center().y.round() + 0.5; // centre of a 1 px row
                ui.painter().hline((r.rect.right() - text_width(ui, &pct))..=r.rect.right(), y, (1.0, t.dim));
                r
            } else {
                text(ui, &format!("\u{f057e}  {pct}"), t.text, None)
            };
            if r.clicked() {
                acts.push(actions::volume_panel(r.rect.center().x, right));
            }
            match wheel(ui, &r) {
                d if d > 0.0 => acts.push(actions::vol_step(true)),
                d if d < 0.0 => acts.push(actions::vol_step(false)),
                _ => {}
            }
        }
        Item::Brightness => {
            let r = match s.brightness {
                Some(b) => text(ui, &format!("\u{f00df}  {b}%"), t.text, None),
                None => text(ui, "\u{f00df}  --", t.dim, None),
            };
            if r.clicked() {
                acts.push(actions::brightness_panel(r.rect.center().x, right));
            }
            match wheel(ui, &r) {
                d if d > 0.0 => acts.push(Action::Brightness(5)),
                d if d < 0.0 => acts.push(Action::Brightness(-5)),
                _ => {}
            }
        }
        Item::Messages => {
            let r = text(ui, "\u{f0369}", t.text, None);
            if r.clicked() {
                acts.push(actions::blueferry_panel(r.rect.center().x, right));
            }
        }
        Item::Signal => {
            let r = text(ui, "\u{f0fcc}", t.text, None);
            if r.clicked() {
                acts.push(actions::signal_panel(r.rect.center().x, right));
            }
        }
        Item::Theme => {
            let r = text(ui, "\u{f03d8}", t.text, None);
            if r.clicked() {
                acts.push(actions::theme_panel(r.rect.center().x, right));
            }
        }
        Item::Mouse => {
            let r = text(ui, "\u{f037d}", t.text, None);
            if r.clicked() {
                acts.push(actions::maccel_panel(r.rect.center().x, right));
            }
        }
        Item::Memory => {
            let Some(m) = &s.mem else { return };
            let (mem, swap) = format_mem(m);
            let r = pair(ui, (&mem, t.text), (&swap, swap_color(&t, m)));
            if r.clicked() {
                acts.push(actions::activity("mem", r.rect.center().x, right));
            }
        }
        Item::Cpu => {
            let Some(c) = s.cpu else { return };
            let r = text(ui, &format!("\u{f0ee0} {c:2}%"), t.text, None);
            record("cpu", r.rect);
            if r.clicked() {
                acts.push(actions::activity("cpu", r.rect.center().x, right));
            }
        }
        Item::Network => {
            for n in ltr(ui, &s.net) {
                let (label, fg) = match n {
                    Net::Wifi { ssid, signal } => (format!("{}  {ssid}", net::signal_glyph(*signal)), t.text),
                    Net::WifiOffline => ("\u{f092e}  offline".into(), t.dim),
                    Net::Wired => ("\u{f0200}  wired".into(), t.text),
                    Net::Hidden => continue,
                };
                let r = text(ui, &label, fg, None);
                if r.clicked() {
                    acts.push(actions::wifi_panel(r.rect.center().x, right));
                }
            }
        }
        Item::Bluetooth | Item::Airdrop => {
            let fg = if s.bt == Bt::On { t.text } else { t.dim };
            // AirDrop (owly) wakes receivers over Bluetooth, so its item takes that state:
            // grey while Bluetooth is off. The panel says if it's ready.
            let r = match item {
                Item::Airdrop => text(ui, "\u{f1720}", fg, None),
                _ => text(ui, if s.bt == Bt::On { "\u{f00af}" } else { "\u{f00b2}" }, fg, None),
            };
            if r.clicked() {
                acts.push(if item == Item::Airdrop { actions::airdrop_panel } else { actions::bluetooth_panel }(r.rect.center().x, right));
            }
        }
        Item::Tray => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for t in ltr(ui, &s.tray) {
                    let r = icon_item(ui, icons.get(&format!("tray:{}", t.addr)), icons::fallback_glyph(""));
                    record(&format!("tray:{}", t.addr), r.rect);
                    let (x, y) = (r.rect.center().x as i32, r.rect.bottom() as i32);
                    let activate = |secondary| Action::Tray(tray::Cmd::Activate { addr: t.addr.clone(), x, y, secondary });
                    if t.has_menu && (r.secondary_clicked() || (r.clicked() && t.is_menu)) {
                        frame.menu = Some((r.rect, t.addr.clone()));
                    } else if r.clicked() {
                        acts.push(activate(false));
                    } else if r.middle_clicked() {
                        acts.push(activate(true));
                    }
                }
            });
        }
    }
}

// Sizes as the power-button widget had them, so the menus look like the popups.
const MENU_FONT: f32 = 15.0;
/// A 34 px row plus a 2 px gap; the hover fill covers the 34.
const MENU_ROW: f32 = 36.0;
const MENU_SEP: f32 = 9.0;
const MENU_PAD: f32 = 8.0;
const MENU_SHADOW: f32 = wl::MENU_SHADOW as f32;
const MENU_INDENT: f32 = 18.0;
const MENU_CHECK: f32 = 24.0;
/// Between the labels and the column of shortcuts and submenu chevrons.
const MENU_GAP: f32 = 24.0;

/// The corners and shadow sway gives a window and not an xdg popup, so a menu draws its own, as
/// system-settings' Windows page has saved them. No border or edge: its top meets the bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuFrame {
    radius: f32,
    /// None with shadows switched off. Two of egui's make one of sway's: see `new`.
    shadow: Option<[egui::Shadow; 2]>,
}

impl MenuFrame {
    /// As saved now. Two small files, read for each frame while a menu is open.
    pub fn load() -> MenuFrame {
        MenuFrame::new(windows::load(&windows::file()), sway_settings::load(&sway_settings::file()), &rustop_common::cur())
    }

    pub fn new(windows: Option<Windows>, settings: Values, t: &Palette) -> MenuFrame {
        let s = settings.or(Values::defaults()).with_theme(t);
        let radius = windows.unwrap_or_default().radius as f32;
        let [r, g, b, a] = s.get("shadow_color").unwrap_or(0xff).to_be_bytes();
        // shortcut: `shadows` and `shadow_blur_radius` never set on the page count as on and 20 px
        // (Matt's sway config), not as the running sway's config has them; ask sway for its config
        // (as system-settings does) if a menu must match a config that differs.
        let size = s.get("shadow_blur_radius").unwrap_or(20).min(60) as f32;
        // sway's shadow fades along a bell curve and egui's in a straight line. Two of egui's, 0.7 and
        // 1.4 radii deep with 80 % and 20 % of the colour, stay within 3 % of sway's (measured off screen).
        let layer = |depth: f32, share: f32| egui::Shadow { offset: [0, 0], blur: (2.0 * depth * size) as u8, spread: 0, color: Color32::from_rgba_unmultiplied(r, g, b, a).gamma_multiply(share) };
        let shadow = (s.get("shadows") != Some(0)).then(|| [layer(0.7, 0.8), layer(1.4, 0.2)]);
        MenuFrame { radius, shadow }
    }
}

/// A menu (a tray item's, an app's, or the bar's) in a popup with `MENU_SHADOW` of room at the left, right
/// and bottom; returns the size the menu needs without that room, and the row clicked.
/// On a surface too short for all rows they scroll: `scroll` is how far they are moved up, kept
/// by the caller, changed by the wheel, and 0 whenever everything fits.
pub fn menu(ui: &mut Ui, entries: &[TrayEntry], frame: &MenuFrame, scroll: &mut f32) -> (egui::Vec2, Option<i32>) {
    let t = rustop_common::cur();
    let surface = ui.max_rect();
    let outer = Rect::from_min_max(surface.min + vec2(MENU_SHADOW, 0.0), surface.max - vec2(MENU_SHADOW, MENU_SHADOW));
    for shadow in frame.shadow.iter().flatten() {
        ui.painter().add(shadow.as_shape(outer, frame.radius));
    }
    ui.painter().rect_filled(outer, frame.radius, t.bg);
    let check_w = if entries.iter().any(|e| e.checked.is_some()) { MENU_CHECK } else { 0.0 };
    let height = 2.0 * MENU_PAD + entries.iter().map(|e| if e.separator { MENU_SEP } else { MENU_ROW }).sum::<f32>();
    // A surface under a row tall only measures the menu.
    let overhang = if outer.height() < MENU_ROW { 0.0 } else { (height - outer.height()).max(0.0) };
    // Not egui's smoothed scroll: that needs repaints nobody schedules.
    let wheel: f32 = ui.input(|i| {
        let moved = |e: &egui::Event| match e {
            egui::Event::MouseWheel { unit, delta, .. } => match unit {
                egui::MouseWheelUnit::Line => delta.y * MENU_ROW,
                egui::MouseWheelUnit::Point => delta.y,
                egui::MouseWheelUnit::Page => delta.y * outer.height(),
            },
            _ => 0.0,
        };
        i.events.iter().map(moved).sum()
    });
    *scroll = (*scroll - wheel).clamp(0.0, overhang);
    if overhang > 0.0 {
        ui.set_clip_rect(outer.shrink(MENU_PAD)); // rows out of sight take no clicks either
    }
    let (mut y, mut labels_w, mut right_w, mut clicked) = (outer.top() + MENU_PAD - *scroll, 0.0f32, 0.0f32, None);
    for e in entries {
        if e.separator {
            ui.painter().hline(outer.left() + MENU_PAD..=outer.right() - MENU_PAD, y + MENU_SEP / 2.0, (1.0, t.raised));
            y += MENU_SEP;
            continue;
        }
        let live = e.enabled && (!e.header || e.open.is_some());
        let row = Rect::from_min_size(pos2(outer.left() + MENU_PAD, y), vec2(outer.width() - 2.0 * MENU_PAD, MENU_ROW));
        let r = released_on(ui.interact(row, ui.scope_id().with(("tray-row", e.id)), if live { Sense::click() } else { Sense::hover() }));
        record(&format!("menu:{}", e.id), row);
        let fill = if live && r.hovered() { t.raised } else { t.bg };
        ui.painter().rect_filled(row.shrink2(vec2(0.0, 1.0)), 2.0, fill);
        let x = row.left() + MENU_PAD + e.depth as f32 * MENU_INDENT;
        let font = FontId::proportional(MENU_FONT);
        if e.checked == Some(true) {
            ui.painter().text(pos2(x, row.center().y), egui::Align2::LEFT_CENTER, "\u{f012c}", font.clone(), t.on(fill, t.accent));
        }
        let ink = if live { t.text } else { t.dim };
        let (right, right_ink) = match e.open {
            Some(open) => (if open { "\u{f0140}" } else { "\u{f0142}" }, ink),
            None => (e.shortcut.as_str(), t.dim),
        };
        if !right.is_empty() {
            let r = ui.painter().text(pos2(row.right() - MENU_PAD, row.center().y), egui::Align2::RIGHT_CENTER, right, font.clone(), right_ink);
            right_w = right_w.max(MENU_GAP + r.width());
        }
        let galley = ui.painter().layout_no_wrap(e.label.clone(), font, ink);
        let text_x = x + check_w;
        labels_w = labels_w.max(text_x + galley.size().x + 2.0 * MENU_PAD - outer.left());
        ui.painter().galley(pos2(text_x, row.center().y - galley.size().y / 2.0), galley, t.text);
        if live && r.clicked() {
            clicked = Some(e.id);
        }
        y += MENU_ROW;
    }
    (vec2((labels_w + right_w).max(200.0), height).ceil(), clicked)
}

/// Test hook: each item's rect from the last pass, by key ("cpu", "ws:2", "scratch:9", "scratch").
#[cfg(test)]
mod test_rects {
    use std::{cell::RefCell, collections::HashMap};
    thread_local!(static RECTS: RefCell<HashMap<String, egui::Rect>> = RefCell::default());
    pub fn record(key: &str, r: egui::Rect) {
        RECTS.with(|m| m.borrow_mut().insert(key.to_string(), r));
    }
    pub fn get(key: &str) -> Option<egui::Rect> {
        RECTS.with(|m| m.borrow().get(key).copied())
    }
    pub fn clear() {
        RECTS.with(|m| m.borrow_mut().clear());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions;
    use crate::model::{ScratchWin, Workspace};
    use crate::wl::escape;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect};

    fn mem(used: f32, total: f32, swap: f32, swap_total: f32) -> Mem {
        Mem { used_gib: used, total_gib: total, swap_used_gib: swap, swap_total_gib: swap_total }
    }

    #[test]
    fn brightness_item_never_hides() {
        // It is the only way to the brightness panel, and with it the night light.
        assert!(shows(Item::Brightness, &BarState::default(), false));
    }

    #[test]
    fn apply_reports_change() {
        let mut s = BarState::default();
        assert!(apply(&mut s, Update::Cpu(Some(5))));
        assert!(!apply(&mut s, Update::Cpu(Some(5))));
        assert!(apply(&mut s, Update::Mem(Some(mem(15.6, 31.2, 0.0, 8.0)))));
        // A kB-level change keeps the one-decimal text, so no redraw.
        assert!(!apply(&mut s, Update::Mem(Some(mem(15.6001, 31.2, 0.0, 8.0)))));
        assert_eq!(s.mem.as_ref().map(|m| m.used_gib), Some(15.6001));
        // Unreadable /proc hides the items.
        assert!(apply(&mut s, Update::Cpu(None)));
        assert!(apply(&mut s, Update::Mem(None)));
        assert!(s.cpu.is_none() && s.mem.is_none());
    }

    #[test]
    fn theme_change_redraws() {
        assert!(apply(&mut BarState::default(), Update::Theme));
    }

    #[test]
    fn format_mem_one_decimal() {
        let m = mem(15.625, 31.25, 1.0, 8.0);
        assert_eq!(format_mem(&m), ("\u{efc5}  15.6/31.2G".to_string(), "\u{f04e1} 1.0G".to_string()));
    }

    #[test]
    fn swap_color_rule() {
        let text = rustop_common::BUILTIN.iter().find(|b| b.0 == "gruvbox-dark-medium").unwrap().1;
        let t = Palette::from_scheme(&rustop_common::parse("gruvbox-dark-medium", text).unwrap());
        assert_eq!(swap_color(&t, &mem(1.0, 2.0, 0.0, 64.0)), t.dim);
        assert_eq!(swap_color(&t, &mem(1.0, 2.0, 0.05, 64.0)), t.dim); // 0%
        assert_eq!(swap_color(&t, &mem(1.0, 2.0, 1.0, 64.0)), t.warn); // 1%
        assert_eq!(swap_color(&t, &mem(1.0, 2.0, 0.0, 0.0)), t.dim);
    }

    fn state(scratch: Vec<ScratchWin>) -> BarState {
        let mut s = BarState::default();
        s.sway.workspaces = vec![
            Workspace { name: "1".into(), focused: true, visible: true, urgent: false },
            Workspace { name: "2".into(), ..Default::default() },
        ];
        s.sway.scratch = scratch;
        s.cpu = Some(7);
        s
    }

    fn pass(ctx: &egui::Context, s: &BarState, events: Vec<Event>) -> Vec<Action> {
        pass_with(ctx, s, &mut Arrange::default(), events).0
    }

    fn pass_with(ctx: &egui::Context, s: &BarState, a: &mut Arrange, events: Vec<Event>) -> (Vec<Action>, wl::Frame) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))),
            events,
            ..Default::default()
        };
        let (mut acts, mut frame) = (Vec::new(), wl::Frame::default());
        ctx.run_pass(raw, |ctx| {
            acts = ctx.root_ui(|ui| bar(ui, s, a, &HashMap::new(), &mut frame));
        })
        .textures_delta
        .clear();
        (acts, frame)
    }

    fn xs(keys: &[&str]) -> Vec<f32> {
        keys.iter().map(|k| test_rects::get(k).unwrap_or_else(|| panic!("no rect for {k}")).center().x).collect()
    }

    #[test]
    fn layout_orders_and_hides_right_items() {
        let mut s = state(Vec::new());
        s.bt = Bt::On;
        let ctx = egui::Context::default();
        let mut a = Arrange::default();
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        // Today's order: AirDrop left of Bluetooth, then CPU … notifications at the far right.
        let x = xs(&["item:airdrop", "item:bluetooth", "item:cpu", "item:weather", "item:clock", "item:notifications"]);
        assert!(x.is_sorted(), "{x:?}");
        assert!(test_rects::get("item:volume").is_none()); // nothing to show
        // An item's rect is its own extent, without the gaps beside it.
        assert_eq!(test_rects::get("item:cpu"), test_rects::get("cpu"));
        let (cpu, weather) = (test_rects::get("item:cpu").unwrap(), test_rects::get("item:weather").unwrap());
        assert!(weather.left() - cpu.right() > 2.0 * GAP, "{cpu:?} {weather:?}");

        a.layout.move_past(Item::Cpu, Item::Clock);
        a.layout.toggle(Item::Bluetooth);
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        let x = xs(&["item:airdrop", "item:weather", "item:clock", "item:cpu", "item:notifications"]);
        assert!(x.is_sorted(), "{x:?}");
        assert!(test_rects::get("item:bluetooth").is_none());
        assert!(test_rects::get("item:airdrop").is_some()); // AirDrop doesn't need the Bluetooth item
    }

    #[test]
    fn bar_menu_rows_and_clicks() {
        let mut a = Arrange::default();
        let rows = bar_menu(&a);
        assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Rearrange", "", "Settings…"]);
        assert!(rows[1].separator && rows.iter().all(|r| r.checked.is_none()));
        assert_eq!(bar_menu_click(&mut a, 0), None);
        assert!(a.on);
        assert_eq!(bar_menu(&a)[0].label, "Done");
        assert_eq!(bar_menu_click(&mut a, 0), None);
        assert!(!a.on);
        // Settings opens the settings app on the bar's page, and changes nothing here.
        assert_eq!(bar_menu_click(&mut a, BAR_SETTINGS), Some(actions::settings(Some("statusbar"))));
        assert_eq!(bar_menu_click(&mut a, 99), None);
        assert!(!a.on && a.layout == crate::layout::Layout::default());
    }

    #[test]
    fn the_highlighted_item_gets_a_lit_background() {
        let mut s = state(Vec::new());
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        assert!(test_rects::get("highlight").is_none());
        assert!(apply(&mut s, Update::Highlight(Some(Item::Cpu))));
        assert!(!apply(&mut s, Update::Highlight(Some(Item::Cpu)))); // no redraw for the same again
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        // Around the item's ink, which here lies inside the space laid out for it.
        let (lit, cpu) = (test_rects::get("highlight").unwrap(), test_rects::get("item:cpu").unwrap());
        assert!(lit.width() > 2.0 * HIGHLIGHT_PAD + 10.0, "{lit:?}");
        assert!(lit.left() >= cpu.left() - HIGHLIGHT_PAD - 1.0 && lit.right() <= cpu.right() + HIGHLIGHT_PAD + 1.0, "{lit:?} {cpu:?}");
        assert!(lit.top() > cpu.top() && lit.bottom() < cpu.bottom());
        // A click still reaches the item.
        let at = cpu.center();
        assert!(pass(&ctx, &s, vec![Event::PointerMoved(at), press(at, true), press(at, false)]).iter().any(|a| matches!(a, Action::Popup { .. })));
        // An item that is not on the bar lights nothing; nor does none.
        for h in [Some(Item::Volume), None] {
            assert!(apply(&mut s, Update::Highlight(h)));
            test_rects::clear();
            pass(&ctx, &s, Vec::new());
            assert!(test_rects::get("highlight").is_none(), "{h:?}");
        }
    }

    #[test]
    fn the_system_button_is_first_and_always_there() {
        let s = state(Vec::new());
        let ctx = egui::Context::default();
        let mut a = Arrange::default();
        for i in Item::ALL { a.layout.toggle(i); } // nothing else on the bar
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        let at = test_rects::get("system").unwrap();
        assert_eq!(at.left(), PAD);
        let click = |a: &mut Arrange| pass_with(&ctx, &s, a, vec![Event::PointerMoved(at.center()), press(at.center(), true), press(at.center(), false)]).1.menu;
        assert_eq!(click(&mut a), Some((at, crate::system::MENU.to_string())));
        // Left of every item, and it opens its menu while rearranging too.
        let mut a = Arrange { on: true, ..Default::default() };
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        assert!(test_rects::get("system").unwrap().right() < test_rects::get("item:apps").unwrap().left());
        assert_eq!(click(&mut a).map(|m| m.1), Some(crate::system::MENU.to_string()));
        assert!(a.drag.is_none());
    }

    /// Right-clicks at `pos` and returns the menu the bar asked for.
    fn right_click_at(s: &BarState, a: &mut Arrange, pos: Pos2) -> Option<(Rect, String)> {
        let ctx = egui::Context::default();
        pass_with(&ctx, s, a, Vec::new());
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::default() };
        pass_with(&ctx, s, a, vec![Event::PointerMoved(pos), btn(true), btn(false)]).1.menu
    }

    #[test]
    fn right_click_on_empty_area_opens_the_bar_menu() {
        let mut s = state(Vec::new());
        s.sway.title = Some("a window".into());
        let mut a = Arrange::default();
        test_rects::clear();
        pass_with(&egui::Context::default(), &s, &mut a, Vec::new());
        let cpu = test_rects::get("item:cpu").unwrap();
        // The stretch between the title and the right side.
        let (rect, addr) = right_click_at(&s, &mut a, egui::pos2(cpu.left() - 300.0, 24.0)).unwrap();
        assert_eq!(addr, BAR_MENU);
        assert_eq!((rect.left(), rect.width()), (cpu.left() - 300.0, 0.0));
        // On an item: not empty area, even though CPU ignores right-clicks.
        assert_eq!(right_click_at(&s, &mut a, cpu.center()), None);
        // The title counts as empty.
        let title = test_rects::get("title").unwrap().center();
        assert_eq!(right_click_at(&s, &mut a, title).map(|m| m.1), Some(BAR_MENU.to_string()));
        // With every item hidden the whole bar is empty.
        for i in Item::ALL { a.layout.toggle(i); }
        assert!(right_click_at(&s, &mut a, cpu.center()).is_some());
    }

    #[test]
    fn hiding_reaches_both_sides() {
        let s = state(Vec::new());
        let mut a = Arrange::default();
        a.layout.toggle(Item::Workspaces);
        test_rects::clear();
        pass_with(&egui::Context::default(), &s, &mut a, Vec::new());
        assert!(test_rects::get("ws:1").is_none());
        assert!(test_rects::get("item:apps").is_some() && test_rects::get("item:clock").is_some());
        for i in Item::ALL { a.layout.toggle(i); }
        test_rects::clear();
        pass_with(&egui::Context::default(), &s, &mut a, Vec::new());
        // Only the workspaces are back.
        assert_eq!((test_rects::get("item:apps"), test_rects::get("item:clock")), (None, None));
        assert!(test_rects::get("ws:1").is_some());
    }

    #[test]
    fn an_item_reads_the_same_on_either_side() {
        let mut s = tray_state();
        s.tray.push(crate::model::TrayItem { addr: ":1.6/StatusNotifierItem".into(), ..Default::default() });
        s.sway.scratch = vec![ScratchWin { con_id: 8, ..Default::default() }, ScratchWin { con_id: 9, ..Default::default() }];
        s.sway.title = Some("a window".into());
        let ctx = egui::Context::default();
        let mut a = Arrange::default();
        let inside = ["ws:1", "ws:2", "scratch:8", "scratch:9", "tray::1.5/StatusNotifierItem", "tray::1.6/StatusNotifierItem"];
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        // Today's left side, with the gaps it has always had after two of its dividers.
        let x = xs(&["item:apps", "ws:1", "ws:2", "item:workspace-buttons", "scratch:8", "scratch:9", "title", "tray::1.5/StatusNotifierItem", "tray::1.6/StatusNotifierItem", "item:cpu"]);
        assert!(x.is_sorted(), "{x:?}");
        let rect = |k: &str| test_rects::get(k).unwrap();
        let divider = |left: &str, right: &str| (rect(right).left() - rect(left).right()).round();
        let w = divider("item:apps", "item:workspaces") - 2.0 * GAP;
        assert!(w > 0.0);
        assert_eq!(divider("item:workspace-buttons", "item:scratchpad"), GAP + w + 6.0);
        assert_eq!(divider("item:scratchpad", "item:title"), GAP + w + 10.0);
        let widths: Vec<f32> = inside.iter().map(|k| rect(k).width()).collect();

        // Everything swaps sides: each item's parts keep their order and sizes.
        for i in [Item::Workspaces, Item::Scratchpad, Item::Title] { a.layout.cross(i); }
        a.layout.cross(Item::Tray);
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        let x = xs(&["item:apps", "item:workspace-buttons", "tray::1.5/StatusNotifierItem", "tray::1.6/StatusNotifierItem", "title", "scratch:8", "scratch:9", "ws:1", "ws:2", "item:cpu"]);
        assert!(x.is_sorted(), "{x:?}");
        assert_eq!(inside.iter().map(|k| rect(k).width()).collect::<Vec<f32>>(), widths);
        assert_eq!(divider("item:title", "item:scratchpad"), GAP + w + 6.0);
        // A click still reaches a moved item.
        let pos = rect("ws:2").center();
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(pos), press(pos, true), press(pos, false)]);
        assert!(acts.contains(&actions::ws_switch("2")), "{acts:?}");
    }

    /// Draws once to learn `key`'s rect, then clicks its centre with `button`.
    fn click(s: &BarState, key: &str, button: PointerButton) -> Vec<Action> {
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, s, Vec::new());
        let pos = test_rects::get(key).unwrap_or_else(|| panic!("no rect for {key}")).center();
        let btn = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::default() };
        pass(&ctx, s, vec![Event::PointerMoved(pos), btn(true), btn(false)])
    }

    #[test]
    fn clicks_map_to_actions() {
        let hidden = ScratchWin { con_id: 9, app_id: "foot".into(), shown: false, ..Default::default() };
        let s = state(vec![hidden.clone()]);
        let acts = click(&s, "cpu", PointerButton::Primary);
        let cpu_x = test_rects::get("cpu").unwrap().center().x;
        assert!(acts.contains(&actions::activity("cpu", cpu_x, 2560.0)));
        assert!(click(&s, "ws:2", PointerButton::Secondary).contains(&actions::ws_move_here("2")));
        assert!(click(&s, "scratch:9", PointerButton::Primary).contains(&actions::scratch_click(&hidden)));
    }

    fn tray_state() -> BarState {
        let mut s = state(Vec::new());
        let menu = vec![TrayEntry { id: 4, label: "Quit".into(), enabled: true, ..Default::default() }];
        s.tray = vec![crate::model::TrayItem { addr: ":1.5/StatusNotifierItem".into(), has_menu: true, menu, ..Default::default() }];
        s
    }

    /// Clicks tray item `:1.5` with `button`; returns the actions and the menu request.
    fn click_tray(button: PointerButton) -> (Vec<Action>, Option<String>) {
        let s = tray_state();
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        let pos = test_rects::get("tray::1.5/StatusNotifierItem").expect("tray rect").center();
        let btn = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::default() };
        let mut frame = wl::Frame::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))),
            events: vec![Event::PointerMoved(pos), btn(true), btn(false)],
            ..Default::default()
        };
        let mut acts = Vec::new();
        let _ = ctx.run_pass(raw, |ctx| acts = ctx.root_ui(|ui| bar(ui, &s, &mut Arrange::default(), &HashMap::new(), &mut frame)));
        (acts, frame.menu.map(|m| m.1))
    }

    #[test]
    fn tray_clicks() {
        let (acts, menu) = click_tray(PointerButton::Primary);
        assert!(menu.is_none());
        assert!(matches!(&acts[..], [Action::Tray(tray::Cmd::Activate { secondary: false, .. })]));
        let (acts, menu) = click_tray(PointerButton::Secondary);
        assert!(acts.is_empty());
        assert_eq!(menu.as_deref(), Some(":1.5/StatusNotifierItem"));
        let (acts, _) = click_tray(PointerButton::Middle);
        assert!(matches!(&acts[..], [Action::Tray(tray::Cmd::Activate { secondary: true, .. })]));
    }

    /// A state whose focused app has the menus File and Edit.
    fn app_state() -> BarState {
        let mut s = state(Vec::new());
        let top = |id: i32, title: &str| crate::model::TrayItem { addr: format!("appmenu:{id}"), title: title.into(), is_menu: true, has_menu: true, ..Default::default() };
        s.appmenu = vec![top(1, "File"), top(33, "Edit")];
        s
    }

    #[test]
    fn menu_item_shows_titles_and_opens_one() {
        let s = app_state();
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        let x = xs(&["appmenu:1", "appmenu:33"]);
        assert!(x.is_sorted(), "{x:?}");
        let pos = test_rects::get("appmenu:33").unwrap().center();
        let (acts, frame) = pass_with(&ctx, &s, &mut Arrange::default(), vec![Event::PointerMoved(pos), press(pos, true), press(pos, false)]);
        assert!(acts.is_empty(), "{acts:?}");
        assert_eq!(frame.menu, test_rects::get("appmenu:33").map(|r| (r, "appmenu:33".into())));
        // Rearranging: the item's name, not the titles.
        test_rects::clear();
        pass_with(&ctx, &s, &mut Arrange { on: true, ..Default::default() }, Vec::new());
        assert!(test_rects::get("menu").is_some() && test_rects::get("appmenu:1").is_none());
    }

    #[test]
    fn menu_item_leaves_out_titles_that_do_not_fit() {
        let mut s = app_state();
        let ctx = egui::Context::default();
        let draw = |s: &BarState| {
            test_rects::clear();
            pass(&ctx, s, Vec::new());
            [test_rects::get("appmenu:1"), test_rects::get("appmenu:33")]
        };
        let [Some(file), Some(_)] = draw(&s) else { panic!("both fit") };
        // A long network name takes the room: step by step, until Edit has none.
        for n in 0.. {
            s.net = vec![Net::Wifi { ssid: "x".repeat(n), signal: 50 }];
            let [first, second] = draw(&s);
            let first = first.expect("Edit goes before File");
            assert_eq!(first, file); // whole, where it was
            let Some(second) = second else { break };
            assert_eq!(second.left(), first.right());
        }
    }

    #[test]
    fn menu_item_hides_without_a_menu() {
        let mut s = app_state();
        assert!(shows(Item::Menu, &s, false));
        assert!(apply(&mut s, Update::AppMenu(Vec::new())));
        assert!(!apply(&mut s, Update::AppMenu(Vec::new())));
        assert!(!shows(Item::Menu, &s, false));
        assert!(shows(Item::Menu, &s, true));
    }

    #[test]
    fn the_title_stays_while_the_bar_has_the_keyboard() {
        let mut s = BarState::default();
        let mut on = |focus, title: Option<&str>| {
            apply(&mut s, Update::Sway(SwayState { focus, title: title.map(Into::into), ..Default::default() }));
            s.sway.title.clone()
        };
        let window = |con_id| Focus::Window { con_id, menu: None, xid: None };
        assert_eq!(on(window(1), Some("one")).as_deref(), Some("one"));
        assert_eq!(on(Focus::Elsewhere, None).as_deref(), Some("one"));
        assert_eq!(on(Focus::Elsewhere, None).as_deref(), Some("one"));
        assert_eq!(on(window(2), Some("two")).as_deref(), Some("two"));
        // The window closed under the open menu, and no other is left.
        assert_eq!(on(Focus::Elsewhere, None).as_deref(), Some("two"));
        assert_eq!(on(Focus::Nothing, None), None);
        assert_eq!(on(Focus::Elsewhere, None), None);
    }

    #[test]
    fn rearranging_shows_the_titles_name_not_a_kept_title() {
        let width = |title: Option<&str>| {
            let mut s = state(Vec::new());
            s.sway.title = title.map(Into::into);
            let mut a = Arrange { on: true, ..Default::default() };
            test_rects::clear();
            pass_with(&egui::Context::default(), &s, &mut a, Vec::new());
            test_rects::get("title").unwrap().width()
        };
        assert_eq!(width(Some("a window with a much longer title than the name")), width(None));
    }

    #[test]
    fn menu_frame_has_the_windows_corners_and_shadow() {
        let t = rustop_common::cur();
        let saved = Some(Windows { radius: 14, ..Default::default() });
        // A setting by its line in the saved file.
        let with = |lines: &[(&str, u32)]| {
            let mut v = Values::default();
            for (s, v) in sway_settings::SETTINGS.iter().zip(&mut v.0) {
                *v = lines.iter().find(|(key, _)| *key == s.key).map(|(_, n)| *n);
            }
            v
        };
        // A shadow of this radius and opacity: 80 % of it 0.7 radii deep, 20 % of it 1.4.
        let shadow = |radius: f32, alpha| {
            let layer = |depth: f32, share| egui::Shadow { offset: [0, 0], blur: (2.0 * depth * radius) as u8, spread: 0, color: Color32::from_black_alpha(alpha).gamma_multiply(share) };
            Some([layer(0.7, 0.8), layer(1.4, 0.2)])
        };
        assert_eq!(shadow(20.0, 0xa6).unwrap().map(|s| s.blur), [28, 56]);
        let frame = MenuFrame { radius: 14.0, shadow: shadow(20.0, 0xa6) };
        assert_eq!(MenuFrame::new(saved, with(&[]), &t), frame);
        assert_eq!(MenuFrame::new(saved, with(&[("shadow_blur_radius", 40), ("shadow_color", 0xcb)]), &t), MenuFrame { shadow: shadow(40.0, 0xcb), ..frame });
        assert_eq!(MenuFrame::new(saved, with(&[("shadows", 0)]), &t).shadow, None);
        assert_eq!(MenuFrame::new(None, with(&[]), &t).radius, 8.0);
    }

    #[test]
    fn menu_has_no_border_line_or_edge_whatever_is_saved() {
        let t = rustop_common::cur();
        let mut zeros = Values::default();
        zeros.0.fill(Some(0));
        let mut ones = Values::default();
        ones.0.fill(Some(1));
        let rows = [TrayEntry { id: 1, label: "Quit".into(), enabled: true, ..Default::default() }];
        for settings in [Values::default(), Values::defaults(), zeros, ones] {
            let frame = MenuFrame::new(None, settings, &t);
            let ctx = egui::Context::default();
            let screen = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 200.0)));
            let out = ctx.run_pass(RawInput { screen_rect: screen, ..Default::default() }, |ctx| {
                ctx.root_ui(|ui| menu(ui, &rows, &frame, &mut 0.0));
            });
            for s in &out.shapes {
                assert!(!matches!(s.shape, Shape::Mesh(_) | Shape::LineSegment { .. }), "{settings:?}");
                if let Shape::Rect(r) = &s.shape {
                    assert!(r.stroke.width == 0.0 && r.fill != t.accent, "{settings:?}: {r:?}");
                }
            }
            let mut out = out;
            out.textures_delta.clear();
        }
    }

    #[test]
    fn menu_click_returns_row_and_skips_disabled() {
        let rows = vec![
            TrayEntry { id: 1, label: "Off".into(), ..Default::default() },
            TrayEntry { id: 2, separator: true, ..Default::default() },
            TrayEntry { id: 3, label: "Quit".into(), enabled: true, ..Default::default() },
        ];
        let click = |key: &str| {
            let frame = MenuFrame { radius: 8.0, shadow: None };
            let ctx = egui::Context::default();
            let screen = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 200.0)));
            test_rects::clear();
            let mut size = egui::Vec2::ZERO;
            ctx.run_pass(RawInput { screen_rect: screen, ..Default::default() }, |ctx| size = ctx.root_ui(|ui| menu(ui, &rows, &frame, &mut 0.0)).0).textures_delta.clear();
            let pos = test_rects::get(key).unwrap().center();
            let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
            let raw = RawInput { screen_rect: screen, events: vec![Event::PointerMoved(pos), btn(true), btn(false)], ..Default::default() };
            let mut got = None;
            ctx.run_pass(raw, |ctx| got = ctx.root_ui(|ui| menu(ui, &rows, &frame, &mut 0.0)).1).textures_delta.clear();
            (got, size)
        };
        let (got, size) = click("menu:3");
        assert_eq!(got, Some(3));
        assert_eq!(size.y, 2.0 * MENU_PAD + 2.0 * MENU_ROW + MENU_SEP);
        assert_eq!(click("menu:1").0, None);
    }

    /// One pass of a menu of `rows` on a surface `height` tall.
    fn menu_pass(ctx: &egui::Context, rows: &[TrayEntry], height: f32, events: Vec<Event>, scroll: &mut f32) -> (egui::Vec2, Option<i32>) {
        let frame = MenuFrame { radius: 8.0, shadow: None };
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, height)));
        let mut got = Default::default();
        ctx.run_pass(RawInput { screen_rect, events, ..Default::default() }, |ctx| got = ctx.root_ui(|ui| menu(ui, rows, &frame, scroll))).textures_delta.clear();
        got
    }

    /// Clicks row `id`, once a pass has placed it.
    fn menu_click(ctx: &egui::Context, rows: &[TrayEntry], height: f32, id: i32, scroll: &mut f32) -> Option<i32> {
        test_rects::clear();
        menu_pass(ctx, rows, height, Vec::new(), scroll);
        let pos = test_rects::get(&format!("menu:{id}")).unwrap().center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
        menu_pass(ctx, rows, height, vec![Event::PointerMoved(pos), btn(true), btn(false)], scroll).1
    }

    #[test]
    fn a_menu_row_runs_only_if_the_button_is_let_go_on_it() {
        let rows = [1, 2].map(|id| TrayEntry { id, label: "Shut down".into(), enabled: true, ..Default::default() });
        let ctx = egui::Context::default();
        any_press_is_a_click(&ctx);
        test_rects::clear();
        menu_pass(&ctx, &rows, 400.0, Vec::new(), &mut 0.0);
        let [one, two] = [1, 2].map(|id| test_rects::get(&format!("menu:{id}")).unwrap());
        let released = |to: Pos2| {
            let at = one.center();
            let btn = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
            menu_pass(&ctx, &rows, 400.0, vec![Event::PointerMoved(at), btn(at, true)], &mut 0.0);
            menu_pass(&ctx, &rows, 400.0, vec![Event::PointerMoved(to), btn(to, false)], &mut 0.0).1
        };
        assert_eq!(released(one.center() + egui::vec2(40.0, 5.0)), Some(1), "further than egui's 6 px");
        assert_eq!(released(two.center()), None, "on the next row");
    }

    #[test]
    fn menu_counts_the_shortcut_in_its_width() {
        let width = |shortcut: &str| {
            let rows = [
                TrayEntry { id: 1, label: "Select everything".into(), enabled: true, ..Default::default() },
                TrayEntry { id: 2, label: "Copy".into(), enabled: true, shortcut: shortcut.into(), ..Default::default() },
            ];
            menu_pass(&egui::Context::default(), &rows, 400.0, Vec::new(), &mut 0.0).0.x
        };
        assert!(width("") >= 200.0);
        assert!(width("Ctrl+Shift+A") > width(""));
    }

    #[test]
    fn menu_submenu_row_returns_its_id() {
        let click = |open, enabled| {
            let rows = [TrayEntry { id: 7, label: "Recent".into(), enabled, header: true, open, ..Default::default() }];
            menu_click(&egui::Context::default(), &rows, 400.0, 7, &mut 0.0)
        };
        assert_eq!(click(Some(false), true), Some(7));
        assert_eq!(click(Some(true), true), Some(7));
        assert_eq!(click(Some(false), false), None);
        assert_eq!(click(None, true), None);
    }

    #[test]
    fn menu_scrolls_on_a_short_surface() {
        let rows: Vec<_> = (0..60).map(|id| TrayEntry { id, label: format!("Row {id}"), enabled: true, ..Default::default() }).collect();
        let full = 2.0 * MENU_PAD + 60.0 * MENU_ROW;
        let overhang = full - (400.0 - MENU_SHADOW);
        let down = |unit, y: f32| {
            let phase = egui::TouchPhase::Move;
            vec![Event::MouseWheel { unit, delta: vec2(0.0, -y), phase, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::default() }]
        };
        let (line, point) = (egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Point);
        let ctx = egui::Context::default();
        let mut scroll = 0.0;
        assert_eq!(menu_pass(&ctx, &rows, 400.0, down(line, 5.0), &mut scroll).0.y, full);
        assert_eq!(scroll, 5.0 * MENU_ROW);
        menu_pass(&ctx, &rows, 400.0, down(point, 7.0), &mut scroll);
        assert_eq!(scroll, 5.0 * MENU_ROW + 7.0);
        menu_pass(&ctx, &rows, 400.0, down(line, 1000.0), &mut scroll);
        assert_eq!(scroll, overhang);
        // The last row is in reach there, and a row scrolled out of sight is not.
        assert_eq!(menu_click(&ctx, &rows, 400.0, 59, &mut scroll), Some(59));
        assert_eq!(menu_click(&ctx, &rows, 400.0, 50, &mut scroll), None);
        menu_pass(&ctx, &rows, 400.0, down(line, -1000.0), &mut scroll);
        assert_eq!(scroll, 0.0);
        // Everything fits, and the measuring pass.
        for height in [full + MENU_SHADOW, 1.0] {
            let mut scroll = 9.0;
            assert_eq!(menu_pass(&egui::Context::default(), &rows, height, down(line, 5.0), &mut scroll).0.y, full);
            assert_eq!(scroll, 0.0);
        }
    }

    #[test]
    fn one_line_strips_controls_and_truncates() {
        assert_eq!(one_line("a\nb\tc\u{7}", 60), "a b c ");
        let long = "é".repeat(70);
        assert_eq!(one_line(&long, 60), format!("{}…", "é".repeat(59)));
    }

    #[test]
    fn hover_reports_ft_ident() {
        let w = ScratchWin { con_id: 9, app_id: "foot".into(), ft_ident: Some("abc".into()), ..Default::default() };
        let s = state(vec![w]);
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        let pos = test_rects::get("scratch:9").unwrap().center();
        let mut frame = wl::Frame::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))),
            events: vec![Event::PointerMoved(pos)],
            ..Default::default()
        };
        let _ = ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|ui| bar(ui, &s, &mut Arrange::default(), &HashMap::new(), &mut frame));
        });
        assert_eq!(frame.hover_rect.map(|(_, id, ft)| (id, ft)), Some((9, Some("abc".into()))));
    }

    #[test]
    fn empty_scratch_draws_no_separator() {
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, &state(Vec::new()), Vec::new());
        assert!(test_rects::get("cpu").is_some());
        assert!(test_rects::get("item:scratchpad").is_none() && test_rects::get("item:title").is_none());
    }

    #[test]
    fn rearrange_mode_swallows_clicks_and_ends_on_escape() {
        let s = state(Vec::new());
        let ctx = egui::Context::default();
        let mut a = Arrange { on: true, ..Default::default() };
        test_rects::clear();
        let (_, frame) = pass_with(&ctx, &s, &mut a, Vec::new());
        assert!(frame.keyboard);
        let pos = test_rects::get("item:cpu").unwrap().center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(pos), btn(true), btn(false)]);
        // No popup. (A press and release here is a zero-length drag, which saves the layout.)
        assert!(!acts.iter().any(|a| matches!(a, Action::Popup { .. })), "{acts:?}");
        // The left side's items are held too.
        let ws = test_rects::get("ws:2").unwrap().center();
        let btn = |pressed| Event::PointerButton { pos: ws, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(ws), btn(true), btn(false)]);
        assert!(!acts.contains(&actions::ws_switch("2")), "{acts:?}");

        let (_, frame) = pass_with(&ctx, &s, &mut a, vec![escape()]);
        assert!(!a.on && !frame.keyboard);
        // Nothing to drag at all: Escape still ends the mode.
        let mut a = Arrange { on: true, ..Default::default() };
        for i in Item::ALL { a.layout.toggle(i); }
        pass_with(&ctx, &s, &mut a, vec![escape()]);
        assert!(!a.on);
    }

    #[test]
    fn rearrange_mode_ends_with_nothing_to_rearrange() {
        let s = state(Vec::new());
        let ctx = egui::Context::default();
        let mut a = Arrange { on: true, ..Default::default() };
        for i in Item::ALL { a.layout.toggle(i); }
        pass_with(&ctx, &s, &mut a, Vec::new());
        let (_, frame) = pass_with(&ctx, &s, &mut a, Vec::new());
        assert!(!a.on && !frame.keyboard);
    }

    #[test]
    fn only_the_left_button_lifts() {
        let s = state(Vec::new());
        for button in [PointerButton::Secondary, PointerButton::Middle] {
            let ctx = egui::Context::default();
            let mut a = Arrange { on: true, ..Default::default() };
            test_rects::clear();
            pass_with(&ctx, &s, &mut a, Vec::new());
            let at = test_rects::get("item:cpu").unwrap().center();
            let btn = |pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::default() };
            let (mut acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(at), btn(true)]);
            assert!(a.drag.is_none(), "{button:?}");
            acts.extend(pass_with(&ctx, &s, &mut a, vec![btn(false)]).0);
            assert!(a.drag.is_none() && !acts.contains(&Action::SaveLayout), "{button:?} {acts:?}");
        }
    }

    #[test]
    fn only_rearrange_mode_repaints_continuously() {
        let s = state(Vec::new());
        let delay = |on: bool| {
            let ctx = egui::Context::default();
            let mut a = Arrange { on, ..Default::default() };
            let raw = || RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))), ..Default::default() };
            let mut last = std::time::Duration::ZERO;
            for _ in 0..3 { // egui asks for a second pass on its own first frame
                let mut out = ctx.run_pass(raw(), |ctx| { ctx.root_ui(|ui| bar(ui, &s, &mut a, &HashMap::new(), &mut wl::Frame::default())); });
                out.textures_delta.clear();
                last = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            }
            last
        };
        assert_eq!(delay(false), std::time::Duration::MAX);
        assert_eq!(delay(true), std::time::Duration::ZERO);
    }

    fn press(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() }
    }
    fn popup(acts: &[Action]) -> bool { acts.iter().any(|a| matches!(a, Action::Popup { .. })) }

    #[test]
    fn a_click_beside_an_item_is_a_click_on_it() {
        let s = state(Vec::new());
        let ctx = egui::Context::default();
        crate::theme::fonts(&ctx);
        let click_at = |x: f32| {
            let at = egui::pos2(x, 24.0);
            pass(&ctx, &s, vec![Event::PointerMoved(at), press(at, true), press(at, false)])
        };
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        let cell = test_rects::get("item:signal").unwrap();
        // The glyph is drawn wider than the cell laid out for it: 18 px in 11.
        assert!(cell.width() < 12.0, "{cell:?}");
        for x in [cell.right() + 2.0, cell.right() + 6.0, cell.left() - 6.0] {
            let acts = click_at(x);
            assert!(matches!(&acts[..], [Action::Popup { app_id, .. }] if app_id == "me.olenik.signal-panel"), "{x}: {acts:?}");
        }
        // Past half the gap it is nobody's: the divider's side.
        for x in [cell.right() + GAP / 2.0 + 2.0, cell.left() - GAP / 2.0 - 2.0] {
            assert!(click_at(x).is_empty(), "{x}");
        }
    }

    #[test]
    fn a_click_counts_however_far_the_pointer_moves_or_long_it_is_held() {
        let s = state(Vec::new());
        let ctx = egui::Context::default();
        any_press_is_a_click(&ctx);
        test_rects::clear();
        pass(&ctx, &s, Vec::new());
        let (cpu, weather) = (test_rects::get("cpu").unwrap(), test_rects::get("item:weather").unwrap());
        // Released on the item, 8 px from the press: egui alone calls that a drag, and so nothing.
        let (at, to) = (cpu.center(), cpu.center() + egui::vec2(8.0, 0.0));
        assert!(cpu.contains(to));
        pass(&ctx, &s, vec![Event::PointerMoved(at), press(at, true)]);
        assert!(popup(&pass(&ctx, &s, vec![Event::PointerMoved(to), press(to, false)])));
        // Held for two seconds.
        let at_time = |time, events| {
            let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))), time: Some(time), events, ..Default::default() };
            let mut acts = Vec::new();
            ctx.run_pass(raw, |ctx| acts = ctx.root_ui(|ui| bar(ui, &s, &mut Arrange::default(), &HashMap::new(), &mut wl::Frame::default()))).textures_delta.clear();
            acts
        };
        at_time(10.0, vec![press(to, true)]);
        assert!(popup(&at_time(12.0, vec![press(to, false)])));
        // Released on another item: neither opens.
        let away = weather.center();
        pass(&ctx, &s, vec![Event::PointerMoved(at), press(at, true)]);
        let acts = pass(&ctx, &s, vec![Event::PointerMoved(away), press(away, false)]);
        assert!(!popup(&acts), "{acts:?}");
        // The clock is two texts and one item: from the date to the time, and to between them.
        let clock = test_rects::get("item:clock").unwrap();
        let (date, time) = (clock.left_center() + egui::vec2(12.0, 0.0), clock.right_center() - egui::vec2(12.0, 0.0));
        for to in [time, clock.center()] {
            pass(&ctx, &s, vec![Event::PointerMoved(date), press(date, true)]);
            assert!(popup(&pass(&ctx, &s, vec![Event::PointerMoved(to), press(to, false)])), "{to:?}");
        }
    }
    fn centre(key: &str) -> f32 { test_rects::get(key).unwrap().center().x }
    fn close(a: f32, b: f32) -> bool { (a - b).abs() < 0.01 }
    fn order(a: &Arrange) -> Vec<&'static str> {
        a.layout.visible().concat().iter().map(|i| i.id()).filter(|i| ["cpu", "weather", "clock"].contains(i)).collect()
    }
    /// Rearrange mode with CPU lifted at its centre; returns the context and that centre.
    fn lifted(s: &BarState, a: &mut Arrange) -> (egui::Context, Pos2) {
        let ctx = egui::Context::default();
        a.on = true;
        test_rects::clear();
        pass_with(&ctx, s, a, Vec::new());
        let at = lift(&ctx, s, a, Item::Cpu);
        (ctx, at)
    }
    /// Presses on `item`'s centre, which lifts it; returns that centre.
    fn lift(ctx: &egui::Context, s: &BarState, a: &mut Arrange, item: Item) -> Pos2 {
        let at = test_rects::get(&format!("item:{}", item.id())).unwrap().center();
        pass_with(ctx, s, a, vec![Event::PointerMoved(at), press(at, true)]);
        assert_eq!(a.drag.map(|d| d.item), Some(item));
        at
    }
    fn sides(a: &Arrange) -> [Vec<&'static str>; 2] {
        // Without the one that has nothing to show in `state`.
        a.layout.visible().map(|side| side.iter().map(|i| i.id()).filter(|i| *i != "scratchpad").collect())
    }

    #[test]
    fn drag_follows_the_pointer_and_swaps_past_a_neighbours_centre() {
        let s = state(Vec::new());
        let mut a = Arrange::default();
        // Weather is CPU's neighbour once the always-shown items between them are hidden.
        for i in [Item::Messages, Item::Signal, Item::Mouse, Item::Brightness] { a.layout.toggle(i); }
        let (ctx, at) = lifted(&s, &mut a);
        let weather = test_rects::get("item:weather").unwrap();
        // Short of the neighbour's centre: the item follows, the order holds.
        // (Grabbed at its centre, so the lifted item's centre is the pointer's x.)
        let near = egui::pos2(weather.center().x - 5.0, at.y);
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(near)]);
        assert!(close(centre("item:cpu"), near.x));
        assert_eq!(order(&a), ["cpu", "weather", "clock"]);
        // Past it: they swap, and the item stays under the pointer, which may drift below the bar.
        // The step is saved at once, for the settings app's list.
        let past = egui::pos2(weather.center().x + 5.0, 300.0);
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(past)]);
        assert_eq!(order(&a), ["weather", "cpu", "clock"]);
        assert_eq!(acts, vec![Action::SaveLayout]);
        let (acts, _) = pass_with(&ctx, &s, &mut a, Vec::new());
        assert!(acts.is_empty(), "{acts:?}"); // nothing moved: nothing to save
        assert!(close(centre("item:cpu"), past.x));
        assert_eq!(order(&a), ["weather", "cpu", "clock"]); // no swap back
        // Release: it settles into its slot and the layout is saved.
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![press(past, false)]);
        assert_eq!(acts, vec![Action::SaveLayout]);
        assert!(a.drag.is_none() && a.on);
        pass_with(&ctx, &s, &mut a, Vec::new());
        assert!(centre("item:cpu") > centre("item:weather"));
    }

    #[test]
    fn drag_is_clamped_to_the_bar() {
        let s = state(Vec::new());
        let mut a = Arrange::default();
        let (ctx, at) = lifted(&s, &mut a);
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(1.0, at.y))]);
        // Not over the system button: the left side starts after it and its divider.
        let (cpu, system) = (test_rects::get("item:cpu").unwrap(), test_rects::get("system").unwrap());
        assert!(cpu.left() > system.right() + GAP && cpu.left() < system.right() + 3.0 * GAP, "{cpu:?} {system:?}");
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(2559.0, at.y))]);
        assert!(close(test_rects::get("item:cpu").unwrap().right(), 2560.0 - PAD));
    }

    #[test]
    fn an_item_changes_sides_once_past_the_middle() {
        let s = state(Vec::new());
        let mut a = Arrange::default();
        let (ctx, at) = lifted(&s, &mut a); // CPU is the right side's first item; the bar's middle is x 1280
        let before = sides(&a);
        let weather = centre("item:weather");
        // Over the empty stretch but short of the middle: still on the right.
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(1285.0, at.y))]);
        assert!(close(centre("item:cpu"), 1285.0));
        assert_eq!(sides(&a), before);
        // Past it: the left side's last item, still under the pointer, and the right side closes up.
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(1275.0, at.y))]);
        assert_eq!(sides(&a)[0], ["apps", "workspaces", "workspace-buttons", "title", "menu", "cpu"]);
        assert!(!sides(&a)[1].contains(&"cpu"));
        pass_with(&ctx, &s, &mut a, Vec::new());
        assert!(close(centre("item:cpu"), 1275.0));
        assert!(centre("item:weather") == weather); // the right side keeps its right edge
        // On the left it swaps with that side's items as it passes them.
        // No window has the focus while rearranging, so the title's name stands in for it.
        let title = centre("item:title");
        for _ in 0..2 { // a swap a pass: past the app menu's name, then the title's
            pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(title - 5.0, at.y))]);
        }
        assert_eq!(sides(&a)[0], ["apps", "workspaces", "workspace-buttons", "cpu", "title", "menu"]);
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![press(egui::pos2(title - 5.0, at.y), false)]);
        assert_eq!(acts, vec![Action::SaveLayout]);
        pass_with(&ctx, &s, &mut a, Vec::new());
        let x = xs(&["item:workspace-buttons", "item:cpu", "item:title"]);
        assert!(x.is_sorted() && x[2] < 1280.0, "{x:?}");

        // A left-side item goes the other way: past its neighbours, then past the middle.
        let at = lift(&ctx, &s, &mut a, Item::Apps);
        for _ in 0..5 { // a swap a pass
            pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(1275.0, at.y))]);
        }
        assert_eq!(sides(&a)[0], ["workspaces", "workspace-buttons", "cpu", "title", "menu", "apps"]);
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(1285.0, at.y))]);
        assert_eq!(sides(&a)[0], ["workspaces", "workspace-buttons", "cpu", "title", "menu"]);
        assert_eq!(sides(&a)[1][0], "apps");
        pass_with(&ctx, &s, &mut a, vec![press(egui::pos2(1285.0, at.y), false)]);
        pass_with(&ctx, &s, &mut a, Vec::new());
        // Dropped, it is the right side's first item, where that side starts.
        assert!(centre("item:apps") > 1280.0 && centre("item:apps") < centre("item:messages"));
    }

    #[test]
    fn a_side_past_the_middle_keeps_its_items() {
        // A long workspace name carries the left side over the middle: the sides then meet at its end.
        let mut s = state(Vec::new());
        s.sway.workspaces[0].name = "m".repeat(TITLE_MAX);
        let mut a = Arrange::default();
        let ctx = egui::Context::default();
        a.on = true;
        test_rects::clear();
        pass_with(&ctx, &s, &mut a, Vec::new());
        let wide = test_rects::get("item:workspaces").unwrap();
        assert!(wide.center().x < 1280.0 && wide.right() > 1280.0, "{wide:?}");
        let at = lift(&ctx, &s, &mut a, Item::Workspaces);
        let before = sides(&a);
        // Its centre just past the bar's middle.
        pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(at + egui::vec2(1300.0 - wide.center().x, 0.0))]);
        assert_eq!(sides(&a), before);
    }

    #[test]
    fn drag_ends_cleanly_when_interrupted() {
        // The pointer leaves the bar.
        let s = state(Vec::new());
        let mut a = Arrange::default();
        let (ctx, _) = lifted(&s, &mut a);
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerGone]);
        assert!(a.drag.is_none() && acts.contains(&Action::SaveLayout));
        // The dragged item stops having anything to show.
        let mut a = Arrange::default();
        let (ctx, _) = lifted(&s, &mut a);
        let mut gone = s.clone();
        gone.cpu = None;
        pass_with(&ctx, &gone, &mut a, Vec::new());
        assert!(a.drag.is_none());
        // Escape drops it and leaves the mode.
        let mut a = Arrange::default();
        let (ctx, _) = lifted(&s, &mut a);
        let (acts, _) = pass_with(&ctx, &s, &mut a, vec![escape()]);
        assert!(a.drag.is_none() && !a.on && acts.contains(&Action::SaveLayout));
    }

    #[test]
    fn jiggle_is_small_and_out_of_phase() {
        let max = JIGGLE_DEG.to_radians();
        for i in 0..200 {
            let t = i as f64 * 0.013;
            let narrow = jiggle_angle(t, 0, 24.0);
            let wide = jiggle_angle(t, 0, 300.0);
            assert!(narrow.abs() <= max + 1e-6);
            assert!((wide.abs() * 150.0) <= JIGGLE_MAX_PX + 1e-3, "a wide item's ends swing too far");
            assert_eq!(jiggle_angle(t, 1, 24.0), -narrow);
        }
        // It actually moves.
        assert!((0..50).any(|i| jiggle_angle(i as f64 * 0.013, 0, 24.0).abs() > max / 2.0));
    }
}

#[cfg(test)]
mod notif_tests {
    use super::*;

    #[test]
    fn notifications_label_shows_count_and_dnd() {
        let text = rustop_common::BUILTIN.iter().find(|b| b.0 == "gruvbox-dark-medium").unwrap().1;
        let t = Palette::from_scheme(&rustop_common::parse("gruvbox-dark-medium", text).unwrap());
        assert_eq!(notifications_label(&t, None), (" \u{f009c} ".into(), t.dim));
        assert_eq!(notifications_label(&t, Some((0, false))), (" \u{f009c} ".into(), t.dim));
        assert_eq!(notifications_label(&t, Some((3, false))), (" \u{f009a} 3 ".into(), t.accent));
        assert_eq!(notifications_label(&t, Some((3, true))), (" \u{f009b} 3 ".into(), t.dim));
    }
}
