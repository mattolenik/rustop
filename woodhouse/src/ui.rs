//! The launcher card and the switcher tiles, drawn each frame from the daemon's state.

use crate::apps::App;
use crate::clipboard::Kind;
use crate::daemon::{Daemon, Effect};
use crate::launcher::{Key, Mode};
use crate::results::Row;
use crate::theme::{self, FONT_SIZE};
use crate::windows::{Snapshot, Win, app_for_window};
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat, TextWrapping};
use egui::text_edit::TextEditState;
use egui::{Align2, Color32, Event, FontFamily, FontId, Id, Modifiers, Painter, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2};
use rustop_common::Palette;
use std::collections::HashMap;

/// A near-black veil at 40 %, premultiplied; the same under every scheme.
const SCRIM: Color32 = Color32::from_rgba_premultiplied(7, 7, 11, 102);
const UV: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

const CARD_W: f32 = 1040.0;
const LIST_W: f32 = 600.0;
const ROWS: usize = 12;
const ROW_H: f32 = 36.0;
const INPUT_H: f32 = 56.0;
const PAD: f32 = 8.0;
/// Space around the line under the recently opened apps (it fits in the card's bottom PAD).
const RECENT_GAP: f32 = 4.0;
const CARD_H: f32 = INPUT_H + ROWS as f32 * ROW_H + 3.0 * PAD;
const QUERY: &str = "query";

const TILE_W: f32 = 320.0;
const THUMB_H: f32 = 200.0;
const TILE_H: f32 = THUMB_H + 52.0;
const GAP: f32 = 16.0;

const WEB: &str = "\u{f0ac}"; // nf-fa-globe
const HISTORY: &str = "\u{f1da}"; // nf-fa-history
const CALC: &str = "\u{f1ec}"; // nf-fa-calculator
const POWER: &str = "\u{f011}"; // nf-fa-power_off
const SNIPPET: &str = "\u{f0c5}"; // nf-fa-copy
const FOLDER: &str = "\u{f07b}"; // nf-fa-folder
const FILE: &str = "\u{f15b}"; // nf-fa-file
const SMILE: &str = "\u{f118}"; // nf-fa-smile_o, for emoji egui cannot draw
const PASTE: &str = "\u{f0ea}"; // nf-fa-paste
const IMAGE: &str = "\u{f03e}"; // nf-fa-image
const WINDOW: &str = "\u{f2d0}"; // nf-fa-window_maximize, for icons that did not load

/// Texture key of the 96 px rendering of icon `name` (the 24 px one is keyed by `name`).
pub fn big_key(name: &str) -> String {
    format!("big:{name}")
}

/// Texture key of clipboard entry `id`'s decoded image.
pub fn clip_key(id: u64) -> String {
    format!("clip:{id}")
}

/// Icon of a window: its desktop entry's icon, else its app id.
pub fn win_icon(w: &Win, apps: &[App]) -> String {
    app_for_window(w, apps).and_then(|i| apps[i].icon.clone()).unwrap_or_else(|| if w.app_id.starts_with('/') { String::new() } else { w.app_id.clone() })
}

pub fn launcher(ctx: &egui::Context, d: &mut Daemon, icons: &HashMap<String, TextureHandle>, thumbs: &HashMap<i64, TextureHandle>) -> Vec<Effect> {
    let mut fx = Vec::new();
    if d.take_cursor_reset() {
        cursor_to_end(ctx, d.launcher().query.chars().count());
    }
    // Taken before the TextEdit sees them, so arrows/Enter/Esc/Tab reach Launcher::key.
    for k in take_keys(ctx, launcher_key) {
        let before = d.launcher().query.clone();
        fx.extend(d.on_key(k));
        if d.launcher().query != before {
            cursor_to_end(ctx, d.launcher().query.chars().count());
        }
    }
    ctx.root_ui(|ui| {
        let t = rustop_common::cur();
        let screen = ui.max_rect();
        let card = Rect::from_center_size(screen.center(), vec2(CARD_W, CARD_H));
        if scrim(ui, screen, card, None) {
            fx.extend(d.hide());
        }
        let p = ui.painter().clone();
        let ring = card_frame(&p, card, d.snapshot(), &t);

        let input = Rect::from_min_size(card.min + vec2(PAD + 12.0, PAD), vec2(CARD_W - 2.0 * PAD - 24.0, INPUT_H));
        let edit = egui::TextEdit::singleline(&mut d.launcher_mut().query)
            .id(Id::unique(QUERY))
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new("Search…").size(22.0))
            .font(FontId::proportional(22.0))
            .align(Align2::LEFT_CENTER)
            .desired_width(f32::INFINITY);
        let r = ui.put(input, edit);
        r.request_focus();
        if r.changed() {
            d.on_query_edited();
        }
        let top = input.bottom() + PAD / 2.0;
        p.hline(card.x_range().shrink(ring), top, Stroke::new(1.0, t.raised));
        let divider = card.left() + LIST_W;
        p.vline(divider, top..=card.bottom() - ring, Stroke::new(1.0, t.raised));

        let list = Rect::from_min_max(pos2(card.left() + PAD, top + PAD), pos2(divider - PAD, card.bottom() - PAD));
        let history = d.launcher().mode == Mode::History;
        let queries = if history { d.history_queries() } else { Vec::new() };
        let n = if history { queries.len() } else { d.rows().len() };
        let recent = if history { 0 } else { d.recent_rows() };
        // Row `i` with `first` at the top; rows after the recent apps sit below a gap.
        let row_rect = |first: usize, i: usize| {
            let gap = if first < recent && i >= recent { RECENT_GAP } else { 0.0 };
            Rect::from_min_size(list.min + vec2(0.0, (i - first) as f32 * ROW_H + gap), vec2(list.width(), ROW_H))
        };
        let mut sel = d.launcher().sel;
        let mut first = first_visible(ctx, sel);
        if n > 0 {
            let (pos, moved) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.delta() != Vec2::ZERO));
            let steps = wheel_steps(ctx);
            let under = |first: usize| pos.and_then(|p| (first..n.min(first + ROWS)).find(|&i| row_rect(first, i).contains(p)));
            // The wheel scrolls the list a row a notch; the row under the pointer, else the nearest one, is selected.
            if steps != 0 && pos.is_some_and(|p| card.contains(p)) {
                first = first.saturating_add_signed(steps).min(n.saturating_sub(ROWS));
                sel = under(first).unwrap_or(sel.clamp(first, (first + ROWS - 1).min(n - 1)));
            }
            // Only a moving pointer selects, so a resting one does not undo the arrow keys.
            if moved && let Some(i) = under(first) {
                sel = i;
            }
            ctx.data_mut(|m| m.insert_temp(Id::unique("first"), first));
            if sel != d.launcher().sel {
                d.launcher_mut().armed = None;
            }
            d.launcher_mut().sel = sel;
        }
        if let Some((off, len)) = scroll_thumb(n, first, list.height()) {
            // In the gutter between the rows and the divider.
            p.rect_filled(Rect::from_min_size(pos2(divider - PAD / 2.0 - 2.0, list.top() + off), vec2(4.0, len)), 2.0, t.faint);
        }
        let mut clicked = None;
        for i in first..n.min(first + ROWS) {
            let rect = row_rect(first, i);
            let item = match queries.get(i) {
                Some(q) => Item { icon: None, glyph: HISTORY, text: hl_job(&t, q, &[]), tag: String::new() },
                None => row_item(ctx, d, &d.rows()[i], icons),
            };
            paint_row(&p, rect, if i == sel { t.raised } else { t.bg }, item);
            if i + 1 == recent && i + 1 < n {
                // Faint line between the recently opened apps and the rest.
                p.hline(rect.x_range().shrink(8.0), rect.bottom() + RECENT_GAP / 2.0, Stroke::new(1.0, t.raised));
            }
            let r = ui.interact(rect, Id::unique(("row", i)), Sense::click());
            // A double-click's second click is not a second Enter: it must not confirm a power-off.
            if r.clicked() && !r.double_clicked() && !r.triple_clicked() {
                clicked = Some(i);
            }
        }
        if let Some(i) = clicked {
            d.launcher_mut().sel = i;
            fx.extend(d.on_key(Key::Enter));
        }

        let pane = Rect::from_min_max(pos2(divider + PAD, top + PAD), card.max - Vec2::splat(PAD)).shrink(12.0);
        if let (false, Some(row)) = (history, d.rows().get(d.launcher().sel)) {
            preview(&p, pane, d, row, icons, thumbs);
        }
        let foot = match d.rows().get(d.launcher().sel) {
            _ if history => "Enter use · Esc back",
            _ if d.launcher().query.trim().is_empty() => PREFIXES,
            Some(row) => keys_hint(row, matches!(row, Row::System { idx, .. } if crate::system::ACTIONS[*idx].confirm.is_some())),
            None => "",
        };
        let mut job = clipped(foot.to_string(), 14.0, t.dim, pane.width(), 2);
        job.halign = egui::Align::Center;
        let g = p.layout_job(job);
        p.galley(pos2(pane.center().x, pane.bottom() - g.size().y), g, t.dim);
    });
    fx
}

/// The launcher's or the switcher's card, framed like the focused window: its shadow, and the
/// accent edge above it, a border round it or the accent line on top. Returns how wide the border round it is.
fn card_frame(p: &Painter, card: Rect, snap: &Snapshot, t: &Palette) -> f32 {
    let (border, radius) = (snap.windows.border as f32, snap.windows.radius as f32);
    let s = snap.settings.with_theme(t);
    // shortcut: with no `shadows` saved sway's config decides, and Matt's has them on; ask sway
    // for its config (as system-settings does) if one ever turns them off.
    if s.get("shadows") != Some(0) {
        let [r, g, b, a] = s.get("shadow_color").unwrap_or(0xa6).to_be_bytes();
        // sway's radius is half of egui's blur, as for the bar's menus; 20 is sway's own.
        let blur = (2 * s.get("shadow_blur_radius").unwrap_or(20)).min(255) as u8;
        p.add(egui::Shadow { offset: [0, 0], blur, spread: 0, color: Color32::from_rgba_unmultiplied(r, g, b, a) }.as_shape(card, radius));
    }
    // The edge and the line are shapes of the inset border; the edge replaces the line.
    let edge = s.get("border_offset").unwrap_or(0) as f32;
    if edge > 0.0 && border > 0.0 && s.get("border_inset") == Some(1) {
        p.rect_filled(card.translate(vec2(0.0, -edge)), radius, t.accent);
        p.rect_filled(card, radius, t.bg);
        return 0.0;
    }
    // Without inset borders sway draws the border round.
    if s.get("border_line") != Some(1) || s.get("border_inset") != Some(1) {
        p.rect(card, radius, t.bg, Stroke::new(border, t.accent), StrokeKind::Inside);
        return border;
    }
    p.rect_filled(card, radius, t.bg);
    // Along the straight part of the top edge, as sway draws it. sway stretches 256 texels; these
    // columns, with the GPU's straight lines between them, look the same.
    const STEPS: u32 = 64;
    let mut mesh = egui::Mesh::default();
    for i in 0..=STEPS {
        let f = i as f32 / STEPS as f32;
        let x = egui::lerp(card.left() + radius..=card.right() - radius, f);
        let colour = t.accent.gamma_multiply(rustop_common::sway_settings::line_alpha(f));
        mesh.colored_vertex(pos2(x, card.top()), colour);
        mesh.colored_vertex(pos2(x, card.top() + border), colour);
        if i > 0 {
            mesh.add_triangle(2 * i - 2, 2 * i - 1, 2 * i);
            mesh.add_triangle(2 * i - 1, 2 * i, 2 * i + 1);
        }
    }
    p.add(mesh);
    0.0
}

pub fn switcher(ctx: &egui::Context, d: &mut Daemon, icons: &HashMap<String, TextureHandle>, thumbs: &HashMap<i64, TextureHandle>, output: Option<&str>) -> Vec<Effect> {
    let mut fx = Vec::new();
    for k in take_keys(ctx, switcher_key) {
        fx.extend(d.on_key(k));
    }
    let Some(s) = d.switcher() else { return fx };
    let (order, sel) = (s.order.clone(), s.sel);
    ctx.root_ui(|ui| {
        let t = rustop_common::cur();
        let screen = ui.max_rect();
        let (per_row, shown) = grid(order.len(), sel, screen.size());
        let first = shown.start;
        let shown = &order[shown];
        let rows = shown.len().div_ceil(per_row).max(1);
        let block = vec2(per_row as f32 * (TILE_W + GAP) - GAP, rows as f32 * (TILE_H + GAP) - GAP);
        let card = Rect::from_center_size(screen.center(), block + Vec2::splat(2.0 * GAP));
        // The selected window itself, when it is on this output: left undimmed and outlined.
        let snap = d.snapshot();
        let windows = snap.windows;
        let hole = snap.wins.iter().find(|w| order.get(sel) == Some(&w.con_id)).and_then(|w| w.on_screen.as_ref())
            .filter(|(o, _)| Some(o.as_str()) == output)
            .map(|(_, [x, y, w, h])| Rect::from_min_size(pos2(*x as f32, *y as f32), vec2(*w as f32, *h as f32)).intersect(screen))
            .filter(|r| r.is_positive());
        if scrim(ui, screen, card, hole) {
            fx.extend(d.hide());
        }
        let p = ui.painter().clone();
        if let Some(h) = hole {
            p.rect_stroke(h, windows.radius as f32, Stroke::new(4.0, t.accent), StrokeKind::Inside);
        }
        card_frame(&p, card, d.snapshot(), &t);
        if order.is_empty() {
            p.text(card.center(), Align2::CENTER_CENTER, "No windows", FontId::proportional(FONT_SIZE), t.dim);
        }
        for (i, con) in shown.iter().enumerate() {
            let (r, c) = (i / per_row, i % per_row);
            // The last row may be partial: center it too.
            let in_row = (shown.len() - r * per_row).min(per_row) as f32;
            let x = card.center().x - (in_row * (TILE_W + GAP) - GAP) / 2.0 + c as f32 * (TILE_W + GAP);
            let tile = Rect::from_min_size(pos2(x, card.top() + GAP + r as f32 * (TILE_H + GAP)), vec2(TILE_W, TILE_H));
            let fill = if first + i == sel { t.surface } else { t.bg };
            if first + i == sel {
                p.rect(tile, 8.0, fill, Stroke::new(1.0, t.accent), StrokeKind::Inside);
            }
            let Some(w) = d.snapshot().wins.iter().find(|w| w.con_id == *con) else { continue };
            let icon = win_icon(w, d.apps());
            let thumb_box = Rect::from_min_size(tile.min + Vec2::splat(10.0), vec2(TILE_W - 20.0, THUMB_H));
            match thumbs.get(con) {
                Some(t) => {
                    p.image(t.id(), fit(t.resolution_vec2(), thumb_box), UV, Color32::WHITE);
                }
                None => big_icon(&p, icons, &icon, thumb_box.center(), fill),
            }
            let title = if w.title.is_empty() { &w.app_id } else { &w.title };
            let line = Rect::from_min_max(pos2(tile.left() + 6.0, thumb_box.bottom() + 4.0), pos2(tile.right() - 6.0, tile.bottom() - 4.0));
            paint_row(&p, line, fill, Item { icon: icons.get(&icon), glyph: WINDOW, text: hl_job(&t, title, &[]), tag: String::new() });
        }
    });
    fx
}

/// Which of `n` switcher tiles are on screen (logical size `w`x`h`), as `switcher` pages them.
pub fn tiles_shown(n: usize, sel: usize, (w, h): (u32, u32)) -> std::ops::Range<usize> {
    grid(n, sel, vec2(w as f32, h as f32)).1
}

/// Switcher tiles a row, and the windows shown: rows wrap past 80 % of the output's width,
/// and past 80 % of its height only the page holding the selection is shown.
fn grid(n: usize, sel: usize, screen: Vec2) -> (usize, std::ops::Range<usize>) {
    let fit = |len: f32, tile: f32| (((len * 0.8 + GAP) / (tile + GAP)) as usize).max(1);
    let per_row = fit(screen.x, TILE_W).min(n.max(1));
    let page = per_row * fit(screen.y, TILE_H);
    let first = sel / page * page;
    (per_row, first.min(n)..n.min(first + page))
}

/// Removes the key presses `map` recognises from this frame's input, in order.
fn take_keys(ctx: &egui::Context, map: fn(egui::Key, Modifiers) -> Option<Key>) -> Vec<Key> {
    ctx.input_mut(|i| {
        let mut out = Vec::new();
        i.events.retain(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } => map(*key, *modifiers).map(|k| out.push(k)).is_none(),
            _ => true,
        });
        out
    })
}

fn launcher_key(k: egui::Key, m: Modifiers) -> Option<Key> {
    use egui::Key as K;
    Some(match k {
        K::Enter if m.shift => Key::ShiftEnter,
        K::Enter if m.ctrl => Key::CtrlEnter,
        K::Enter if m.alt => Key::AltEnter,
        K::Enter => Key::Enter,
        K::Escape => Key::Esc,
        K::ArrowUp => Key::Up,
        K::ArrowDown => Key::Down,
        K::Tab if m.shift => Key::Up,
        K::Tab => Key::Tab,
        K::S if m.ctrl => Key::Pin,
        K::D if m.ctrl => Key::Delete,
        K::P if m.ctrl => Key::Up,
        K::N if m.ctrl => Key::Down,
        _ => return None,
    })
}

fn switcher_key(k: egui::Key, _: Modifiers) -> Option<Key> {
    use egui::Key as K;
    Some(match k {
        K::ArrowLeft | K::ArrowUp => Key::Up,
        K::ArrowRight | K::ArrowDown => Key::Down,
        K::Enter => Key::Enter,
        K::Escape => Key::Esc,
        _ => return None,
    })
}

/// Paints the scrim, except over `hole`; true when it was clicked outside the card.
fn scrim(ui: &mut Ui, screen: Rect, card: Rect, hole: Option<Rect>) -> bool {
    match hole {
        Some(h) => {
            let (s, p) = (screen, ui.painter());
            for r in [
                Rect::from_x_y_ranges(s.x_range(), s.top()..=h.top()),
                Rect::from_x_y_ranges(s.x_range(), h.bottom()..=s.bottom()),
                Rect::from_x_y_ranges(s.left()..=h.left(), h.y_range()),
                Rect::from_x_y_ranges(h.right()..=s.right(), h.y_range()),
            ] {
                p.rect_filled(r, 0.0, SCRIM);
            }
        }
        None => _ = ui.painter().rect_filled(screen, 0.0, SCRIM),
    }
    // Interacted first, so every widget added later sits above it.
    let r = ui.interact(screen, Id::unique("scrim"), Sense::click());
    r.clicked() && r.interact_pointer_pos().is_some_and(|p| !card.contains(p))
}

/// The query was replaced (history pick, Esc clear): put the text cursor after it.
fn cursor_to_end(ctx: &egui::Context, chars: usize) {
    let id = Id::unique(QUERY);
    let mut s = TextEditState::load(ctx, id).unwrap_or_default();
    s.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(chars))));
    s.store(ctx, id);
}

/// The scroll bar's thumb on a track `track` long, as (offset, length); `None` when all `n`
/// rows fit.
fn scroll_thumb(n: usize, first: usize, track: f32) -> Option<(f32, f32)> {
    let hidden = n.checked_sub(ROWS).filter(|&h| h > 0)?;
    let len = (track * ROWS as f32 / n as f32).max(ROW_H);
    Some(((track - len) * (first as f32 / hidden as f32).min(1.0), len))
}

/// Whole rows the wheel scrolls this frame (down positive): a notch is one row, trackpad
/// points add up to rows across frames.
fn wheel_steps(ctx: &egui::Context) -> isize {
    let id = Id::unique("wheel");
    let mut acc = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let steps = ctx.input(|i| wheel_rows(&i.events, &mut acc));
    ctx.data_mut(|d| d.insert_temp(id, acc));
    steps
}

fn wheel_rows(events: &[Event], acc: &mut f32) -> isize {
    use egui::MouseWheelUnit as U;
    for e in events {
        if let Event::MouseWheel { unit, delta, .. } = e {
            // egui's delta moves the content: wheel down is negative.
            *acc -= delta.y
                * match unit {
                    U::Line => 1.0,
                    U::Point => 1.0 / ROW_H,
                    U::Page => ROWS as f32,
                };
        }
    }
    let whole = acc.trunc();
    *acc -= whole;
    whole as isize
}

/// First visible row: moves only as far as needed to keep `sel` in view.
fn first_visible(ctx: &egui::Context, sel: usize) -> usize {
    let id = Id::unique("first");
    let first = ctx.data(|d| d.get_temp::<usize>(id)).unwrap_or(0).clamp(sel.saturating_sub(ROWS - 1), sel);
    ctx.data_mut(|d| d.insert_temp(id, first));
    first
}

struct Item<'a> {
    icon: Option<&'a TextureHandle>,
    /// Drawn where the icon goes when there is none.
    glyph: &'static str,
    text: LayoutJob,
    /// Dim text at the right edge ("running", the workspace).
    tag: String,
}

fn row_item<'a>(ctx: &egui::Context, d: &Daemon, row: &Row, icons: &'a HashMap<String, TextureHandle>) -> Item<'a> {
    let t = rustop_common::cur();
    let hl_job = |text: &str, hl: &[usize]| hl_job(&t, text, hl);
    let item = |icon: Option<&'a TextureHandle>, glyph, text, tag: &str| Item { icon, glyph, text, tag: tag.into() };
    match row {
        Row::App { idx, running, hl } => {
            let a = &d.apps()[*idx];
            let icon = a.icon.as_ref().and_then(|n| icons.get(n));
            item(icon, WINDOW, hl_job(&a.name, hl), if *running { "running" } else { "" })
        }
        Row::Window { con_id, hl } => match d.snapshot().wins.iter().find(|w| w.con_id == *con_id) {
            Some(w) => item(icons.get(&win_icon(w, d.apps())), WINDOW, hl_job(&w.title, hl), &place(w)),
            None => item(None, WINDOW, hl_job("", &[]), ""),
        },
        Row::Command(n) => item(None, "$", hl_job(n, &[]), "command"),
        Row::Run(q) => item(None, "$", hl_job(&format!("Run {q}"), &[]), ""),
        Row::Web(q) => item(None, WEB, hl_job(&format!("Search the web for \"{q}\""), &[]), ""),
        Row::Calc(v) => item(None, CALC, hl_job(&format!("= {v}"), &[]), "Enter copies"),
        Row::Clip { id, hl } => match d.clips().get(*id) {
            Some(e) => {
                let tag = if e.pinned { "pinned".into() } else { crate::clipboard::age(e.at, crate::clipboard::now_ms()) };
                match e.kind {
                    Kind::Png { w, h } => item(None, IMAGE, hl_job(&format!("Image {w}×{h}"), &[]), &tag),
                    Kind::Text => item(None, PASTE, hl_job(&e.preview, hl), &tag),
                }
            }
            None => item(None, PASTE, hl_job("", &[]), ""),
        },
        Row::Emoji { e, hl } => {
            let font = FontId::proportional(FONT_SIZE);
            let glyph = if crate::emoji::drawable(e, |c| ctx.fonts_mut(|f| f.has_glyph(&font, c))) { e } else { SMILE };
            item(None, glyph, hl_job(crate::emoji::name(e), hl), &crate::emoji::shortcode(e).map(|c| format!(":{c}:")).unwrap_or_default())
        }
        Row::Snippet { idx, hl } => match d.snippet(*idx) {
            Some((name, _)) => item(None, SNIPPET, hl_job(name, hl), "snippet"),
            None => item(None, SNIPPET, hl_job("", &[]), ""),
        },
        Row::File(i) => match d.file(*i) {
            Some(h) => {
                let name = h.path.file_name().map_or_else(|| h.path.display().to_string(), |n| n.to_string_lossy().into_owned());
                let text = if h.dir { format!("{name}/") } else { name };
                let parent = h.path.parent().map(|p| crate::files::tilde(p, d.home())).unwrap_or_default();
                item(None, if h.dir { FOLDER } else { FILE }, hl_job(&text, &h.hl), &parent)
            }
            None => item(None, FILE, hl_job("", &[]), ""),
        },
        Row::System { idx, hl } => {
            let a = &crate::system::ACTIONS[*idx];
            let armed = d.launcher().armed == Some(*idx);
            let tag = match a.confirm {
                Some(verb) if armed => format!("Enter again to {verb}"),
                _ => "system".into(),
            };
            item(None, POWER, hl_job(a.name, hl), &tag)
        }
    }
}

fn place(w: &Win) -> String {
    w.workspace.as_ref().map_or("scratchpad".into(), |ws| format!("workspace {ws}"))
}

/// Paints `it` on a row filled with `fill`.
fn paint_row(p: &Painter, rect: Rect, fill: Color32, it: Item) {
    let t = rustop_common::cur();
    let dim = t.on(fill, t.dim);
    p.rect_filled(rect.shrink2(vec2(2.0, 1.0)), 6.0, fill);
    let icon = Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), Vec2::splat(24.0));
    match it.icon {
        Some(t) => {
            p.image(t.id(), icon, UV, Color32::WHITE);
        }
        None => {
            p.text(icon.center(), Align2::CENTER_CENTER, it.glyph, FontId::proportional(FONT_SIZE), dim);
        }
    }
    let mut tag_w = 0.0;
    if !it.tag.is_empty() {
        // At most 40 % of the row: a long path keeps its end.
        let font = FontId::proportional(15.0);
        let fits = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), dim).size().x <= rect.width() * 0.4;
        let g = p.layout_no_wrap(elide_start(&it.tag, fits), font.clone(), dim);
        tag_w = g.size().x + 16.0;
        p.galley(pos2(rect.right() - 12.0 - g.size().x, rect.center().y - g.size().y / 2.0), g, dim);
    }
    let mut job = it.text;
    for s in &mut job.sections {
        s.format.color = t.on(fill, s.format.color);
    }
    job.wrap = TextWrapping::truncate_at_width((rect.width() - 56.0 - tag_w).max(10.0));
    let g = p.layout_job(job);
    p.galley(pos2(rect.left() + 44.0, rect.center().y - g.size().y / 2.0), g, t.text);
}

/// The selected row's window thumbnail with its title and place, else its large icon,
/// name and description.
fn preview(p: &Painter, pane: Rect, d: &Daemon, row: &Row, icons: &HashMap<String, TextureHandle>, thumbs: &HashMap<i64, TextureHandle>) {
    let t = rustop_common::cur();
    if let Row::Clip { id, .. } = row {
        return clip_preview(p, pane, d, *id, icons);
    }
    if let Row::Snippet { idx, .. } = row {
        if let Some((_, text)) = d.snippet(*idx) {
            let mut job = LayoutJob::single_section(text.clone(), TextFormat::simple(FontId::monospace(15.0), t.text));
            job.wrap = TextWrapping { max_width: pane.width(), max_rows: 16, break_anywhere: true, overflow_character: Some('…') };
            p.galley(pane.min, p.layout_job(job), t.text);
        }
        return;
    }
    if let Row::File(i) = row {
        let Some(h) = d.file(*i) else { return };
        let art = Rect::from_min_size(pane.min, vec2(pane.width(), 200.0));
        p.text(art.center(), Align2::CENTER_CENTER, if h.dir { FOLDER } else { FILE }, FontId::proportional(64.0), t.dim);
        let name = h.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let g = p.layout_job(clipped(name, 20.0, t.text, pane.width(), 2));
        p.galley(pos2(pane.center().x - g.size().x / 2.0, art.bottom() + 8.0), g.clone(), t.text);
        let s = p.layout_job(clipped(crate::files::tilde(&h.path, d.home()), 15.0, t.dim, pane.width(), 4));
        p.galley(pos2(pane.center().x - s.size().x / 2.0, art.bottom() + 16.0 + g.size().y), s, t.dim);
        return;
    }
    let win = d.preview_con().and_then(|c| d.snapshot().wins.iter().find(|w| w.con_id == c));
    let thumb = win.and_then(|w| thumbs.get(&w.con_id));
    let (icon, title, sub) = match (row, win) {
        (Row::App { idx, .. }, _) if thumb.is_none() => {
            let a = &d.apps()[*idx];
            (a.icon.clone().unwrap_or_default(), a.name.clone(), a.comment.clone().or_else(|| a.generic.clone()).unwrap_or_default())
        }
        (Row::App { .. } | Row::Window { .. }, Some(w)) => (win_icon(w, d.apps()), w.title.clone(), place(w)),
        _ => return,
    };
    let art = Rect::from_min_size(pane.min, vec2(pane.width(), 260.0));
    match thumb {
        Some(t) => {
            p.image(t.id(), fit(t.resolution_vec2(), art), UV, Color32::WHITE);
        }
        None => big_icon(p, icons, &icon, art.center(), t.bg),
    }
    let g = p.layout_job(clipped(title, 20.0, t.text, pane.width(), 1));
    let y = art.bottom() + 16.0;
    p.galley(pos2(pane.center().x - g.size().x / 2.0, y), g.clone(), t.text);
    let s = p.layout_job(clipped(sub, 16.0, t.dim, pane.width(), 3));
    p.galley(pos2(pane.center().x - s.size().x / 2.0, y + g.size().y + 8.0), s, t.dim);
}

/// A clipboard entry: its text wrapped to the pane, or its image.
fn clip_preview(p: &Painter, pane: Rect, d: &Daemon, id: u64, icons: &HashMap<String, TextureHandle>) {
    let t = rustop_common::cur();
    let Some(e) = d.clips().get(id) else { return };
    match e.kind {
        Kind::Png { .. } => match icons.get(&clip_key(id)) {
            Some(t) => {
                let art = Rect::from_min_size(pane.min, vec2(pane.width(), 260.0));
                p.image(t.id(), fit(t.resolution_vec2(), art), UV, Color32::WHITE);
            }
            None => {
                p.text(pane.center_top() + vec2(0.0, 130.0), Align2::CENTER_CENTER, IMAGE, FontId::proportional(64.0), t.dim);
            }
        },
        Kind::Text => {
            let text = e.body.as_deref().map_or_else(|| format!("{}…", e.preview), str::to_string);
            let mut job = LayoutJob::single_section(text, TextFormat::simple(FontId::monospace(15.0), t.text));
            job.wrap = TextWrapping { max_width: pane.width(), max_rows: 16, break_anywhere: true, overflow_character: Some('…') };
            p.galley(pane.min, p.layout_job(job), t.text);
        }
    }
}

/// The prefixes, shown at the foot of the right pane on an empty query.
const PREFIXES: &str = "= calculate   : emoji   ; clipboard\n~ or / browse files   ' find files";

/// The selected row's keys, for the foot of the right pane; `confirm`: a system command that
/// needs a second Enter.
fn keys_hint(row: &Row, confirm: bool) -> &'static str {
    match row {
        Row::App { .. } => "Enter open · Shift+Enter new window",
        Row::Window { .. } => "Enter focus",
        Row::File(_) => "Enter open · Shift+Enter folder\nAlt+Enter copy path · Tab complete",
        Row::Clip { .. } => "Enter copy · Ctrl+S pin · Ctrl+D delete",
        Row::System { .. } if confirm => "Enter twice to confirm",
        Row::Command(_) | Row::Run(_) | Row::System { .. } => "Enter run",
        Row::Web(_) => "Enter search",
        Row::Calc(_) | Row::Emoji { .. } | Row::Snippet { .. } => "Enter copy",
    }
}

/// `text`, or its end after "…" when it does not fit.
fn elide_start(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    (1..chars.len())
        .map(|i| format!("…{}", chars[i..].iter().collect::<String>()))
        .find(|t| fits(t))
        .unwrap_or_else(|| "…".into())
}

/// `text` wrapped at `width` to at most `rows` lines, the last one ending in "…".
fn clipped(text: String, size: f32, color: Color32, width: f32, rows: usize) -> LayoutJob {
    let mut job = LayoutJob::single_section(text, TextFormat::simple(FontId::proportional(size), color));
    job.wrap = TextWrapping { max_width: width, max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    job
}

/// The 96 px icon `name`, or a glyph while it is missing, on `fill`.
fn big_icon(p: &Painter, icons: &HashMap<String, TextureHandle>, name: &str, center: egui::Pos2, fill: Color32) {
    let t = rustop_common::cur();
    let rect = Rect::from_center_size(center, Vec2::splat(96.0));
    match icons.get(&big_key(name)) {
        Some(t) => {
            p.image(t.id(), rect, UV, Color32::WHITE);
        }
        None => {
            p.text(center, Align2::CENTER_CENTER, WINDOW, FontId::proportional(64.0), t.on(fill, t.dim));
        }
    }
}

/// `size` scaled to fit inside `area`, centered.
fn fit(size: Vec2, area: Rect) -> Rect {
    let k = (area.width() / size.x.max(1.0)).min(area.height() / size.y.max(1.0));
    Rect::from_center_size(area.center(), size * k)
}

/// `text` with the chars at `hl` (char indices) in bold yellow.
fn hl_job(t: &Palette, text: &str, hl: &[usize]) -> LayoutJob {
    let fmt = |on: bool| match on {
        true => TextFormat::simple(FontId::new(FONT_SIZE, FontFamily::Name(theme::BOLD.into())), t.yellow),
        false => TextFormat::simple(FontId::proportional(FONT_SIZE), t.text),
    };
    let mut job = LayoutJob::default();
    let (mut run, mut on) = (String::new(), false);
    for (i, c) in text.chars().enumerate() {
        let h = hl.contains(&i);
        if h != on && !run.is_empty() {
            job.append(&std::mem::take(&mut run), 0.0, fmt(on));
        }
        on = h;
        run.push(c);
    }
    job.append(&run, 0.0, fmt(on));
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_hints_by_row() {
        assert_eq!(keys_hint(&Row::File(0), false), "Enter open · Shift+Enter folder\nAlt+Enter copy path · Tab complete");
        assert_eq!(keys_hint(&Row::Clip { id: 1, hl: vec![] }, false), "Enter copy · Ctrl+S pin · Ctrl+D delete");
        assert_eq!(keys_hint(&Row::System { idx: 5, hl: vec![] }, true), "Enter twice to confirm");
        assert_eq!(keys_hint(&Row::System { idx: 0, hl: vec![] }, false), "Enter run");
        assert!(PREFIXES.contains("; clipboard") && PREFIXES.contains(": emoji"));
    }

    #[test]
    fn cards_have_the_frame_of_the_windows() {
        use rustop_common::sway_settings::{SETTINGS, Values};
        let frame = |snap: Snapshot, switcher: bool| {
            let mut d = Daemon::new(Default::default(), None, 6);
            d.on_msg(crate::daemon::Msg::Sway(snap));
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            ctx.begin_pass(egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 900.0))), ..Default::default() });
            let (icons, thumbs) = (HashMap::new(), HashMap::new());
            if switcher {
                d.on_msg(crate::daemon::Msg::Ctl(crate::ctl::Cmd::Windows));
                super::switcher(&ctx, &mut d, &icons, &thumbs, None);
            } else {
                launcher(&ctx, &mut d, &icons, &thumbs);
            }
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            let ring = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == rustop_common::cur().bg => Some((r.stroke.width, r.corner_radius.nw)),
                _ => None,
            });
            // The accent line: its ends, its thickness, and its colour at the ends and in the middle.
            let line = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Mesh(m) => {
                    let (a, z) = (m.vertices[0], m.vertices[m.vertices.len() - 1]);
                    Some((a.pos.x, z.pos.x, z.pos.y - a.pos.y, [a.color, m.vertices[m.vertices.len() / 2].color, z.color]))
                }
                _ => None,
            });
            // The shadow: how blurred and what colour.
            let shadow = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.blur_width > 0.0 => Some((r.blur_width, r.fill)),
                _ => None,
            });
            // The accent edge: a copy of the card in the accent, how far above it and its corners, drawn between the shadow and the card.
            let rects: Vec<_> = out.shapes.iter().enumerate().filter_map(|(i, s)| match &s.shape { egui::Shape::Rect(r) => Some((i, r)), _ => None }).collect();
            let edge = rects.iter().find(|(_, r)| r.fill == rustop_common::cur().bg).and_then(|&(at, card)| rects.iter().find_map(|&(i, r)| {
                let up = card.rect.top() - r.rect.top();
                let between = i < at && rects.iter().all(|&(j, s)| s.blur_width == 0.0 || j < i);
                (r.fill == rustop_common::cur().accent && up > 0.0 && r.rect == card.rect.translate(vec2(0.0, -up)) && between).then_some((up, r.corner_radius.nw))
            }));
            (ring, line, shadow, edge)
        };
        // Nothing saved: sway's own shadow.
        let own = Some((40.0, Color32::from_black_alpha(0xa6)));
        for switcher in [false, true] {
            assert_eq!(frame(Snapshot::default(), switcher), (Some((1.0, 8)), None, own, None), "default, switcher: {switcher}");
            let windows = rustop_common::windows::Windows { border: 3, radius: 12, ..Default::default() };
            assert_eq!(frame(Snapshot { windows, ..Default::default() }, switcher), (Some((3.0, 12)), None, own, None), "saved, switcher: {switcher}");
            // With the accent line there is no border round the card: the line, as thick, between the corners.
            // The page's defaults have the line; the shadow is the one saved, or none with shadows off.
            let mut settings = Values::defaults();
            let at = |key| SETTINGS.iter().position(|s| s.key == key).unwrap();
            (settings.0[at("shadow_blur_radius")], settings.0[at("shadow_color")]) = (Some(30), Some(0x11223380));
            // With the accent edge there is neither border nor line: the card's shape in the accent, moved up.
            let (ring, line, shadow, edge) = frame(Snapshot { windows, settings, ..Default::default() }, switcher);
            assert_eq!((ring, line, edge), (Some((0.0, 12)), None, Some((3.0, 12))), "edge, switcher: {switcher}");
            assert_eq!(shadow, Some((60.0, Color32::from_rgba_unmultiplied(0x11, 0x22, 0x33, 0x80))), "shadow under the edge, switcher: {switcher}");
            settings.0[at("border_offset")] = Some(5);
            assert_eq!(frame(Snapshot { windows, settings, ..Default::default() }, switcher).3, Some((5.0, 12)), "5 px, switcher: {switcher}");
            let none = rustop_common::windows::Windows { border: 0, ..windows };
            assert_eq!(frame(Snapshot { windows: none, settings, ..Default::default() }, switcher).3, None, "no border, switcher: {switcher}");
            settings.0[at("border_inset")] = Some(0);
            assert_eq!(frame(Snapshot { windows, settings, ..Default::default() }, switcher).3, None, "not inset, switcher: {switcher}");
            settings.0[at("border_inset")] = Some(1);
            // With the edge at 0, the line.
            settings.0[at("border_offset")] = Some(0);
            let (ring, line, shadow, edge) = frame(Snapshot { windows, settings, ..Default::default() }, switcher);
            assert_eq!(edge, None, "edge at 0, switcher: {switcher}");
            assert_eq!(shadow, Some((60.0, Color32::from_rgba_unmultiplied(0x11, 0x22, 0x33, 0x80))), "shadow, switcher: {switcher}");
            settings.0[at("shadows")] = Some(0);
            assert_eq!(frame(Snapshot { windows, settings, ..Default::default() }, switcher).2, None, "no shadow, switcher: {switcher}");
            let (from, to, thick, colours) = line.unwrap();
            let accent = rustop_common::cur().accent;
            assert_eq!((ring, thick, colours), (Some((0.0, 12)), 3.0, [Color32::TRANSPARENT, accent, Color32::TRANSPARENT]), "line, switcher: {switcher}");
            // The launcher's card is 1040 wide in the middle of 1600.
            assert!(switcher || (from, to) == (292.0, 1308.0), "{from} to {to}");
        }
    }

    #[test]
    fn elide_start_keeps_the_end() {
        let fits = |t: &str| t.chars().count() <= 8;
        assert_eq!(elide_start("short", fits), "short");
        assert_eq!(elide_start("~/widgets/woodhouse/src", fits), "…use/src");
    }

    #[test]
    fn highlight_runs() {
        let text = rustop_common::BUILTIN.iter().find(|b| b.0 == "gruvbox-dark-medium").unwrap().1;
        let t = Palette::from_scheme(&rustop_common::parse("gruvbox-dark-medium", text).unwrap());
        let job = hl_job(&t, "Firefox", &[0, 1, 4]);
        let runs: Vec<(&str, bool)> = job.sections.iter().map(|s| (&job.text[s.byte_range.start.0..s.byte_range.end.0], s.format.color == t.yellow)).collect();
        assert_eq!(runs, [("Fi", true), ("re", false), ("f", true), ("ox", false)]);
    }

    #[test]
    fn wheel_notches_are_rows_and_points_add_up() {
        let wheel = |unit, y| Event::MouseWheel { unit, delta: vec2(0.0, y), modifiers: Modifiers::NONE, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel };
        let mut acc = 0.0;
        assert_eq!(wheel_rows(&[wheel(egui::MouseWheelUnit::Line, -1.0)], &mut acc), 1);
        assert_eq!(wheel_rows(&[wheel(egui::MouseWheelUnit::Line, 2.0)], &mut acc), -2);
        assert_eq!(wheel_rows(&[wheel(egui::MouseWheelUnit::Point, -ROW_H * 0.75)], &mut acc), 0);
        assert_eq!(wheel_rows(&[wheel(egui::MouseWheelUnit::Point, -ROW_H * 0.5)], &mut acc), 1);
        assert_eq!(wheel_rows(&[], &mut acc), 0);
    }

    #[test]
    fn scroll_thumb_only_on_overflow() {
        assert_eq!(scroll_thumb(0, 0, 400.0), None);
        assert_eq!(scroll_thumb(ROWS, 0, 400.0), None);
        assert_eq!(scroll_thumb(2 * ROWS, 0, 400.0), Some((0.0, 200.0)));
        assert_eq!(scroll_thumb(2 * ROWS, ROWS, 400.0), Some((200.0, 200.0)));
        // A long list: the thumb stays a row tall and ends at the track's end.
        assert_eq!(scroll_thumb(1000 + ROWS, 1000, 400.0), Some((400.0 - ROW_H, ROW_H)));
    }

    #[test]
    fn switcher_grid_pages_to_the_selection() {
        let screen = vec2(1920.0, 1080.0); // 4 tiles a row, 3 rows in 80 %
        assert_eq!(grid(30, 13, screen), (4, 12..24));
        assert_eq!(grid(30, 29, screen), (4, 24..30));
        assert_eq!(grid(2, 1, screen), (2, 0..2));
        assert_eq!(grid(0, 0, screen), (1, 0..0));
    }

    #[test]
    fn launcher_keys() {
        let (none, shift, ctrl) = (Modifiers::NONE, Modifiers::SHIFT, Modifiers::CTRL);
        assert_eq!(launcher_key(egui::Key::Enter, shift), Some(Key::ShiftEnter));
        assert_eq!(launcher_key(egui::Key::Enter, ctrl), Some(Key::CtrlEnter));
        assert_eq!(launcher_key(egui::Key::Tab, shift), Some(Key::Up));
        assert_eq!(launcher_key(egui::Key::N, ctrl), Some(Key::Down));
        assert_eq!(launcher_key(egui::Key::N, none), None); // typing "n"
    }
}
