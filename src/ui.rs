//! The bar: draws `BarState` and maps clicks and scrolls to actions.
use crate::actions::{self, Action};
use crate::model::{BarState, Mem, Net, ScratchWin, Update};
use crate::theme::{ACCENT, DARK, DIM, FONT_SIZE, LINE, TEXT, URGENT, WARN};
use crate::{clock, icons, net, weather, wl};
use egui::{Color32, Event, FontId, Layout, Rect, Response, Sense, TextureHandle, Ui, UiBuilder, pos2, vec2};
use std::collections::HashMap;

const PAD: f32 = 17.0;
/// Between modules: yambar's `spacing: 10` pads both sides of each module.
const GAP: f32 = 20.0;
const TITLE_MAX: usize = 80;
const PREVIEW_TITLE_MAX: usize = 60;
const PREVIEW_PAD: f32 = 10.0;

#[cfg(test)]
use test_rects::record;
#[cfg(not(test))]
fn record(_: &str, _: Rect) {}

pub fn format_mem(m: &Mem) -> (String, String) {
    (format!("\u{efc5}  {:.1}/{:.1}G", m.used_gib, m.total_gib), format!("\u{f04e1} {:.1}G", m.swap_used_gib))
}

/// memswap.sh's rule: WARN once the truncated swap percentage reaches 1.
pub fn swap_color(m: &Mem) -> Color32 {
    if m.swap_total_gib > 0.0 && (m.swap_used_gib * 100.0 / m.swap_total_gib) as u32 > 0 { WARN } else { DIM }
}

fn set<T: PartialEq>(slot: &mut T, v: T) -> bool {
    let changed = *slot != v;
    *slot = v;
    changed
}

/// Stores `u`; true when the bar's visible text or colours changed.
pub fn apply(s: &mut BarState, u: Update) -> bool {
    match u {
        Update::Sway(w) => set(&mut s.sway, w),
        Update::Cpu(c) => set(&mut s.cpu, c),
        Update::Mem(m) => {
            let shown = |m: &Mem| (format_mem(m), swap_color(m));
            let changed = s.mem.as_ref().map(shown) != m.as_ref().map(shown);
            s.mem = m;
            changed
        }
        Update::Net(n) => set(&mut s.net, n),
        Update::Volume(v) => set(&mut s.volume, v),
        Update::Brightness(b) => set(&mut s.brightness, b),
        Update::Weather(w) => set(&mut s.weather, w),
        Update::Tick => set(&mut s.clock, clock::now_strings()),
        Update::Icon(..) => false, // textures live in main
    }
}

fn font() -> FontId {
    FontId::proportional(FONT_SIZE)
}

fn text_width(ui: &Ui, s: &str) -> f32 {
    ui.painter().layout_no_wrap(s.to_owned(), font(), TEXT).size().x
}

/// One full-height clickable text item, optionally on a filled background.
fn text(ui: &mut Ui, s: &str, fg: Color32, bg: Option<Color32>) -> Response {
    let galley = ui.painter().layout_no_wrap(s.to_owned(), font(), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x, ui.available_height()), Sense::click());
    if let Some(bg) = bg {
        ui.painter().rect_filled(rect, 0.0, bg);
    }
    ui.painter().galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, fg);
    resp
}

fn sep(ui: &mut Ui) -> Response {
    text(ui, "\u{2502}", LINE, None)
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

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_owned() } else { s.chars().take(max - 1).chain(['…']).collect() }
}

pub fn bar(ui: &mut Ui, s: &BarState, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame) -> Vec<Action> {
    frame.hover_rect = None;
    let mut acts = Vec::new();
    let full = ui.max_rect();
    ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
    let right = ui
        .scope_builder(UiBuilder::new().max_rect(full).layout(Layout::right_to_left(egui::Align::Center)), |ui| {
            right_side(ui, s, &mut acts)
        })
        .response
        .rect;
    let left = Rect::from_min_max(full.min, pos2(right.left() - GAP, full.max.y));
    ui.scope_builder(UiBuilder::new().max_rect(left).layout(Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.set_clip_rect(left);
        left_side(ui, s, icons, frame, &mut acts)
    });
    acts
}

fn left_side(ui: &mut Ui, s: &BarState, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame, acts: &mut Vec<Action>) {
    ui.add_space(PAD);
    if text(ui, "\u{f003b}  Apps", ACCENT, None).clicked() {
        acts.push(actions::apps());
    }
    sep(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0; // chips sit flush, as yambar's i3 module draws them
        for w in &s.sway.workspaces {
            let (fg, bg) = match w {
                w if w.focused => (DARK, Some(ACCENT)),
                w if w.urgent => (DARK, Some(URGENT)),
                w if w.visible => (TEXT, Some(LINE)),
                _ => (DIM, None),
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
        if !s.sway.mode.is_empty() && s.sway.mode != "default" {
            text(ui, &format!("  {}", s.sway.mode), WARN, None);
        }
    });
    sep(ui);
    if text(ui, " \u{f004d} ", DIM, None).clicked() {
        acts.push(actions::ws_prev());
    }
    gap(ui, 12.0); // yambar list spacing 7, measured as 12 between ink
    if text(ui, " \u{f0054} ", DIM, None).clicked() {
        acts.push(actions::ws_next());
    }
    gap(ui, 12.0); // yambar list spacing 7, measured as 12 between ink
    let r = text(ui, " \u{f0415} ", ACCENT, None);
    if r.clicked() || r.secondary_clicked() {
        acts.push(actions::ws_new(r.secondary_clicked()));
    }

    if !s.sway.scratch.is_empty() {
        record("scratch", sep(ui).rect);
        gap(ui, 6.0);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let space = text_width(ui, " ");
            for w in &s.sway.scratch {
                let r = match icons.get(&w.app_id) {
                    Some(tex) => {
                        let side = icons::SIZE as f32;
                        let (rect, r) = ui.allocate_exact_size(vec2(side + 2.0 * space, ui.available_height()), Sense::click());
                        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        ui.painter().image(tex.id(), Rect::from_center_size(rect.center(), vec2(side, side)), uv, Color32::WHITE);
                        r
                    }
                    None => text(ui, &format!(" {} ", icons::fallback_glyph(&w.app_id)), TEXT, None),
                };
                record(&format!("scratch:{}", w.con_id), r.rect);
                if w.shown {
                    let line = Rect::from_min_max(pos2(r.rect.left(), r.rect.bottom() - 2.0), r.rect.max);
                    ui.painter().rect_filled(line, 0.0, ACCENT);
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

    if let Some(title) = &s.sway.title {
        sep(ui);
        gap(ui, 10.0);
        text(ui, &truncate(title, TITLE_MAX), TEXT, None);
    }
}

/// A window title on one line: control characters (newlines included) become spaces.
pub fn one_line(s: &str, max: usize) -> String {
    truncate(&s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>(), max)
}

/// The hover preview: the live thumbnail (or the large icon until one arrives) over the title.
pub fn preview(ui: &mut Ui, w: &ScratchWin, icon: Option<&TextureHandle>, thumb: Option<egui::load::SizedTexture>) {
    let full = ui.max_rect();
    let p = ui.painter();
    p.rect_stroke(full.shrink(0.5), 0.0, (1.0, LINE), egui::StrokeKind::Inside);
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
                p.text(at.center(), egui::Align2::CENTER_CENTER, icons::fallback_glyph(&w.app_id), FontId::proportional(side * 0.6), TEXT);
            }
            side
        }
    };
    let title_y = (full.top() + PREVIEW_PAD / 2.0 + img_h + full.bottom()) / 2.0;
    let title = p.layout_no_wrap(one_line(&w.title, PREVIEW_TITLE_MAX), FontId::proportional(15.0), TEXT);
    let x = (full.center().x - title.size().x / 2.0).max(full.left() + PREVIEW_PAD);
    p.with_clip_rect(full.shrink2(vec2(PREVIEW_PAD, 0.0))).galley(pos2(x, title_y - title.size().y / 2.0), title, TEXT);
}

/// Drawn right to left, so items come in reverse order.
fn right_side(ui: &mut Ui, s: &BarState, acts: &mut Vec<Action>) {
    let right = ui.max_rect().right(); // popups stay inside the bar's width
    ui.add_space(PAD);
    let r = text(ui, " \u{f0425} ", URGENT, None);
    if r.clicked() {
        acts.push(actions::power(r.rect.center().x, right));
    }
    gap(ui, GAP + 10.0); // yambar: left-margin 10 on the power label

    sep(ui);
    let (date, time) = &s.clock;
    let t = text(ui, &format!("  {time}"), ACCENT, None);
    gap(ui, 21.0);
    let d = text(ui, &format!("  {date}"), DIM, None);
    if t.clicked() || d.clicked() {
        acts.push(actions::calendar(t.rect.union(d.rect).center().x, right));
    }

    sep(ui);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (label, st) = weather::label(s.weather.as_ref(), now);
    let r = text(ui, &label, if st == weather::Staleness::Old { DIM } else { TEXT }, None);
    if r.clicked() {
        acts.push(actions::weather(r.rect.center().x, right));
    }

    if let Some(v) = &s.volume {
        sep(ui);
        let pct = format!("{}%", v.percent);
        let r = if v.muted {
            let r = text(ui, &format!("\u{f075f}  {pct}"), DIM, None);
            let y = r.rect.center().y.round() + 0.5; // centre of a 1 px row
            ui.painter().hline((r.rect.right() - text_width(ui, &pct))..=r.rect.right(), y, (1.0, DIM));
            r
        } else {
            text(ui, &format!("\u{f057e}  {pct}"), TEXT, None)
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

    if let Some(b) = s.brightness {
        sep(ui);
        let r = text(ui, &format!("\u{f00df}  {b}%"), TEXT, None);
        match wheel(ui, &r) {
            d if d > 0.0 => acts.push(Action::Brightness(5)),
            d if d < 0.0 => acts.push(Action::Brightness(-5)),
            _ => {}
        }
    }

    if let Some(m) = &s.mem {
        sep(ui);
        let (mem, swap) = format_mem(m);
        let a = text(ui, &swap, swap_color(m), None);
        gap(ui, 21.0);
        let b = text(ui, &mem, TEXT, None);
        if a.clicked() || b.clicked() {
            acts.push(actions::activity("mem", a.rect.union(b.rect).center().x, right));
        }
    }

    if let Some(c) = s.cpu {
        sep(ui);
        let r = text(ui, &format!("\u{f0ee0} {c:2}%"), TEXT, None);
        record("cpu", r.rect);
        if r.clicked() {
            acts.push(actions::activity("cpu", r.rect.center().x, right));
        }
    }

    let items: Vec<(String, Color32)> = s
        .net
        .iter()
        .rev()
        .filter_map(|n| match n {
            Net::Wifi { ssid, signal } => Some((format!("{}  {ssid}", net::signal_glyph(*signal)), TEXT)),
            Net::WifiOffline => Some(("\u{f092e}  offline".into(), DIM)),
            Net::Wired => Some(("\u{f0200}  wired".into(), TEXT)),
            Net::Hidden => None,
        })
        .collect();
    if !items.is_empty() {
        sep(ui);
    }
    for (label, fg) in items {
        let r = text(ui, &label, fg, None);
        if r.clicked() {
            acts.push(actions::wifi_panel(r.rect.center().x, right));
        }
    }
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
    use crate::theme::{DIM, WARN};
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect};

    fn mem(used: f32, total: f32, swap: f32, swap_total: f32) -> Mem {
        Mem { used_gib: used, total_gib: total, swap_used_gib: swap, swap_total_gib: swap_total }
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
    fn format_mem_one_decimal() {
        let m = mem(15.625, 31.25, 1.0, 8.0);
        assert_eq!(format_mem(&m), ("\u{efc5}  15.6/31.2G".to_string(), "\u{f04e1} 1.0G".to_string()));
    }

    #[test]
    fn swap_color_rule() {
        assert_eq!(swap_color(&mem(1.0, 2.0, 0.0, 64.0)), DIM);
        assert_eq!(swap_color(&mem(1.0, 2.0, 0.05, 64.0)), DIM); // 0%
        assert_eq!(swap_color(&mem(1.0, 2.0, 1.0, 64.0)), WARN); // 1%
        assert_eq!(swap_color(&mem(1.0, 2.0, 0.0, 0.0)), DIM);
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
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))),
            events,
            ..Default::default()
        };
        let mut acts = Vec::new();
        ctx.run_pass(raw, |ctx| {
            acts = ctx.root_ui(|ui| bar(ui, s, &HashMap::new(), &mut wl::Frame::default()));
        })
        .textures_delta
        .clear();
        acts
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
            ctx.root_ui(|ui| bar(ui, &s, &HashMap::new(), &mut frame));
        });
        assert_eq!(frame.hover_rect.map(|(_, id, ft)| (id, ft)), Some((9, Some("abc".into()))));
    }

    #[test]
    fn empty_scratch_draws_no_separator() {
        let ctx = egui::Context::default();
        test_rects::clear();
        pass(&ctx, &state(Vec::new()), Vec::new());
        assert!(test_rects::get("cpu").is_some());
        assert!(test_rects::get("scratch").is_none());
    }
}
