//! The pull-out: current conditions or a chosen day, hourly rows, 7 day tiles, a place picker.

use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, RichText, Sense, Stroke, vec2};
use rustop_common::Palette;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use weather::clock::{LocalNow, local_now, parse_date, short_weekday, unix_now};
use weather::forecast::{Day, Forecast, Hour, Place};
use weather::proto::{NO_PLACE, RESTORING, Request, Response, Target, WATCHED, request};
use weather::view::{self, Staleness};
use weather::wmo::describe;

const TICK: Duration = Duration::from_secs(60);
const FOCUS_GAP: Duration = Duration::from_secs(30);
const HINT: &str = "Search for a place (e.g. seattle wa)";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

enum Req {
    Get,
    Refresh,
    Search(String),
    Watch(Place),
}

enum Reply {
    Data(Result<Forecast, String>),
    Found(Result<Vec<Place>, String>),
    Watched(Result<Place, String>),
    /// A failed `r`; sent after the batch's `Data` so it isn't cleared by it.
    RefreshFailed(String),
}

/// A batch of queued requests: the last `Search` and `Watch` win and any `Refresh` beats `Get`.
fn coalesce(reqs: impl IntoIterator<Item = Req>) -> (Option<String>, Option<Place>, bool) {
    let (mut search, mut watch, mut refresh) = (None, None, false);
    for r in reqs {
        match r {
            Req::Search(t) => search = Some(t),
            Req::Watch(p) => watch = Some(p),
            Req::Refresh => refresh = true,
            Req::Get => {}
        }
    }
    (search, watch, refresh)
}

/// The reply's payload, or its error text; a socket error means the daemon is down.
fn answer<T>(
    r: Result<Response, String>,
    pick: impl FnOnce(Response) -> Option<T>,
) -> Result<T, String> {
    match r {
        // Only a failed connect means the daemon is down; timeouts etc. say what they are.
        Err(e) if e.starts_with("connect ") => Err(format!("weatherd isn't running: {e}")),
        Err(e) => Err(e),
        Ok(r) if !r.ok => Err(r.error.unwrap_or_else(|| "weatherd failed".into())),
        Ok(r) => pick(r).ok_or_else(|| "weatherd sent an empty reply".into()),
    }
}

fn spawn_worker(ctx: egui::Context) -> (mpsc::Sender<Req>, mpsc::Receiver<Reply>) {
    let (req_tx, req_rx) = mpsc::channel::<Req>();
    let (rep_tx, rep_rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            let (search, watch, refresh) =
                coalesce(std::iter::once(first).chain(req_rx.try_iter()));
            if let Some(text) = search {
                let r = answer(request(&Request::Search(text)), |r| r.places);
                if rep_tx.send(Reply::Found(r)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            if let Some(place) = watch {
                let r = answer(request(&Request::Watch(Target::Place(place))), |r| r.place);
                if rep_tx.send(Reply::Watched(r)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            let refreshed = if refresh {
                answer(request(&Request::Refresh(WATCHED.into())), |_| Some(()))
            } else {
                Ok(())
            };
            let r = answer(request(&Request::Get(WATCHED.into())), |r| r.forecast);
            if rep_tx.send(Reply::Data(r)).is_err() {
                return;
            }
            if let Err(e) = refreshed
                && rep_tx.send(Reply::RefreshFailed(e)).is_err()
            {
                return;
            }
            ctx.request_repaint();
        }
    });
    (req_tx, rep_rx)
}

pub struct Picker {
    text: String,
    busy: bool,
    error: Option<String>,
    /// Search results to pick from; a busy picker with these is setting the place.
    matches: Option<Vec<Place>>,
    sel: usize,
}

/// A search answer: one match is picked straight away (returned to watch), several
/// are listed, none or an error is shown under the text.
fn found(p: &mut Picker, r: Result<Vec<Place>, String>) -> Option<Place> {
    match r {
        Ok(places) if places.len() == 1 => {
            // Kept as the list so the busy picker reads "Setting place…", not "Searching…".
            p.sel = 0;
            p.matches.insert(places).first().cloned()
        }
        Ok(places) => {
            p.busy = false;
            if places.is_empty() {
                p.error = Some(format!("No places match \"{}\"", p.text.trim()));
            } else {
                p.matches = Some(places);
                p.sel = 0;
            }
            None
        }
        Err(e) => {
            p.busy = false;
            p.error = Some(e);
            None
        }
    }
}

/// Up/Down move through the matches; Enter picks the selected one.
fn list_key(p: &mut Picker, key: Key) -> Option<Place> {
    let last = p.matches.as_ref()?.len().checked_sub(1)?;
    match key {
        Key::ArrowUp => p.sel = p.sel.saturating_sub(1),
        Key::ArrowDown => p.sel = (p.sel + 1).min(last),
        Key::Enter => {
            p.busy = true;
            p.error = None;
            return p.matches.as_ref()?.get(p.sel).cloned();
        }
        _ => {}
    }
    None
}

pub struct App {
    tx: mpsc::Sender<Req>,
    rx: mpsc::Receiver<Reply>,
    forecast: Option<Forecast>,
    error: Option<String>,
    /// The selected tile's date; None = today.
    selected: Option<String>,
    picker: Option<Picker>,
    /// Hour of day under the graph's line while it is dragged.
    scrub: Option<f32>,
    /// Escape cancelled a drag; ignore the held pointer until it is released.
    scrub_blocked: bool,
    last_get: Instant,
    last_focus_get: Instant,
    focused: bool,
    /// The detach button was used (one-way): it goes away, and Escape no longer
    /// closes the window (the × button still does).
    detached: bool,
    /// sway moves focus only on click, so losing focus means the user clicked off.
    click_to_focus: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// When focus was lost, until it returns or the popup closes.
    blurred: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
enum EscapeAction {
    CancelScrub,
    BackToText,
    ClearPicker,
    ClosePicker,
    Today,
    Close,
}

/// Escape goes back one level: match list, picker text, picker, chosen day, window.
fn escape(app: &mut App) -> EscapeAction {
    if app.scrub.take().is_some() {
        app.scrub_blocked = true;
        return EscapeAction::CancelScrub;
    }
    if let Some(p) = &mut app.picker {
        if p.busy {
            // Keep the submitted text: it comes back with the error if the lookup fails.
            return EscapeAction::ClearPicker;
        }
        if p.matches.take().is_some() {
            p.error = None;
            return EscapeAction::BackToText;
        }
        if p.text.is_empty() {
            app.picker = None;
            return EscapeAction::ClosePicker;
        }
        p.text.clear();
        p.error = None;
        return EscapeAction::ClearPicker;
    }
    if app.selected.is_some() {
        app.select_day(None);
        return EscapeAction::Today;
    }
    EscapeAction::Close
}

/// egui drops focus on Escape before we see it, so these must ask for it back.
fn refocus(a: &EscapeAction) -> bool {
    matches!(a, EscapeAction::BackToText | EscapeAction::ClearPicker)
}

/// Re-read on an unfocused→focused edge, at most once per `FOCUS_GAP`.
fn focus_refresh_due(was: bool, now_focused: bool, last: Instant, now: Instant) -> bool {
    !was && now_focused && now.saturating_duration_since(last) >= FOCUS_GAP
}

fn picker_id() -> egui::Id {
    egui::Id::unique("place-picker")
}

/// "Thu Dec 03".
/// The day `delta` rows from the selected one (None = today = first row), clamped.
fn step_day(dates: &[&str], selected: Option<&str>, delta: isize) -> Option<String> {
    let cur = selected
        .and_then(|s| dates.iter().position(|d| *d == s))
        .unwrap_or(0);
    let next = cur
        .saturating_add_signed(delta)
        .min(dates.len().saturating_sub(1));
    dates.get(next).filter(|_| next > 0).map(|d| d.to_string())
}

fn day_title(date: &str) -> String {
    match parse_date(date) {
        Some((_, m, d)) if (1..=12).contains(&m) => {
            format!("{} {} {d:02}", short_weekday(date), MONTHS[m as usize - 1])
        }
        _ => date.to_string(),
    }
}

fn text(ui: &mut egui::Ui, s: impl Into<String>, size: f32, color: Color32) -> egui::Response {
    ui.label(RichText::new(s).size(size).color(color))
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let (tx, rx) = spawn_worker(cc.egui_ctx.clone());
        let _ = tx.send(Req::Get);
        App::build(tx, rx)
    }

    fn build(tx: mpsc::Sender<Req>, rx: mpsc::Receiver<Reply>) -> App {
        let now = Instant::now();
        App {
            tx,
            rx,
            forecast: None,
            error: None,
            selected: None,
            picker: None,
            scrub: None,
            scrub_blocked: false,
            last_get: now,
            last_focus_get: now,
            focused: false,
            detached: false,
            click_to_focus: crate::sway_focus::click_to_focus(),
            blurred: None,
        }
    }

    fn select_day(&mut self, date: Option<String>) {
        self.selected = date;
        self.scrub = None;
        self.scrub_blocked = false;
    }

    fn get(&mut self, now: Instant) {
        let _ = self.tx.send(Req::Get);
        self.last_get = now;
    }

    fn open_picker(&mut self, ctx: &egui::Context) {
        self.picker = Some(Picker {
            text: String::new(),
            busy: false,
            error: None,
            matches: None,
            sel: 0,
        });
        ctx.memory_mut(|m| m.request_focus(picker_id()));
        ctx.request_repaint();
    }

    fn tick(&mut self, ctx: &egui::Context) {
        while let Ok(reply) = self.rx.try_recv() {
            match reply {
                Reply::Data(Ok(f)) => {
                    self.forecast = Some(f);
                    self.error = None;
                }
                Reply::Data(Err(e)) => {
                    if clears_forecast(&e) {
                        self.forecast = None;
                    }
                    if e == NO_PLACE && self.picker.is_none() {
                        self.open_picker(ctx);
                    }
                    self.error = Some(e);
                }
                Reply::Found(r) => {
                    if let Some(p) = &mut self.picker {
                        match found(p, r) {
                            Some(place) => {
                                let _ = self.tx.send(Req::Watch(place));
                            }
                            None if p.error.is_some() => {
                                ctx.memory_mut(|m| m.request_focus(picker_id()))
                            }
                            None => {}
                        }
                    }
                }
                Reply::Watched(Ok(_)) => self.picker = None,
                Reply::RefreshFailed(e) => self.error = Some(format!("refresh failed: {e}")),
                Reply::Watched(Err(e)) => {
                    if let Some(p) = &mut self.picker {
                        p.busy = false;
                        p.error = Some(e);
                        ctx.memory_mut(|m| m.request_focus(picker_id()));
                    }
                }
            }
        }
        let now = Instant::now();
        let focused = ctx.input(|i| i.focused);
        if focus_refresh_due(self.focused, focused, self.last_focus_get, now) {
            self.last_focus_get = now;
            self.get(now);
        }
        self.blurred =
            crate::sway_focus::blur_since(self.blurred, self.focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self
                .click_to_focus
                .load(std::sync::atomic::Ordering::Relaxed);
            if crate::sway_focus::closes_on_blur(click_to_focus, self.detached, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !self.detached {
                ctx.request_repaint_after(crate::sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
        if now.saturating_duration_since(self.last_get) >= TICK {
            self.get(now);
        }
        ctx.request_repaint_after(
            TICK.saturating_sub(now.saturating_duration_since(self.last_get)),
        );
    }

    fn handle_keys(&mut self, ctx: &egui::Context, today: Option<&str>) {
        // egui already dropped focus on Escape; refocus the picker where it stays open.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            let action = escape(self);
            if action == EscapeAction::Close {
                // A detached window is a normal app: it closes from its × button only.
                if !self.detached {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else if refocus(&action) {
                ctx.memory_mut(|m| m.request_focus(picker_id()));
            }
            return;
        }
        // The match list takes Up/Down/Enter before day stepping sees them.
        if let Some(p) = self
            .picker
            .as_mut()
            .filter(|p| p.matches.is_some() && !p.busy)
        {
            for key in [Key::ArrowUp, Key::ArrowDown, Key::Enter] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key))
                    && let Some(place) = list_key(p, key)
                {
                    let _ = self.tx.send(Req::Watch(place));
                }
            }
        }
        if ctx.memory(|m| m.has_focus(picker_id())) {
            return;
        }
        let (r, slash, back, fwd) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::R),
                i.consume_key(Modifiers::NONE, Key::Slash),
                i.consume_key(Modifiers::NONE, Key::ArrowLeft)
                    | i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowRight)
                    | i.consume_key(Modifiers::NONE, Key::ArrowDown),
            )
        });
        if r {
            let _ = self.tx.send(Req::Refresh);
            self.last_get = Instant::now();
        }
        if slash {
            // The picker takes focus this frame; keep it from typing the "/" itself.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"))
            });
        }
        if slash && self.picker.is_some() {
            ctx.memory_mut(|m| m.request_focus(picker_id()));
        } else if slash {
            self.open_picker(ctx);
        }
        if let (Some(f), Some(today), true) = (&self.forecast, today, back || fwd) {
            let dates: Vec<&str> = view::tiles(f, today)
                .iter()
                .map(|d| d.date.as_str())
                .collect();
            let date = step_day(&dates, self.selected.as_deref(), if fwd { 1 } else { -1 });
            self.select_day(date);
        }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now_utc = unix_now();
        let now = self
            .forecast
            .as_ref()
            .map(|f| local_now(now_utc, f.utc_offset_seconds));
        self.handle_keys(&ctx, now.as_ref().map(|n| n.date.as_str()));

        // The chosen day falls back to today once it leaves the tiles.
        if let (Some(f), Some(n)) = (&self.forecast, &now) {
            let tiles = view::tiles(f, &n.date);
            if self
                .selected
                .as_deref()
                .is_some_and(|s| s == n.date || !tiles.iter().any(|d| d.date == s))
            {
                self.select_day(None);
            }
        }

        let t = rustop_common::cur();
        if let Some(f) = &self.forecast {
            egui::Panel::bottom("footer")
                .frame(egui::Frame::new().fill(t.surface).inner_margin(8.0))
                .show(ui, |ui| footer(ui, f, now_utc));
        }

        let mut clicked = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(12.0))
            .show(ui, |ui| {
                // Scrolls only when the window is short. Mouse drags never scroll it
                // (egui drag-scrolls on touch only), so they stay on the graph.
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| clicked = self.content(ui, now.as_ref()));
            });
        if let (Some(date), Some(n)) = (clicked, &now) {
            self.select_day((date != n.date).then_some(date));
        }
    }

    /// Everything above the footer; returns a clicked day's date.
    fn content(&mut self, ui: &mut egui::Ui, now: Option<&LocalNow>) -> Option<String> {
        let t = rustop_common::cur();
        // The button first, at the right; the place line gets the width left of it.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            // Close is rightmost; the floating popup also offers Detach beside it.
            if icon_button(ui, "Close", close_icon).clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if !self.detached
                && icon_button(
                    ui,
                    "Detach: move into the workspace as a column",
                    detach_icon,
                )
                .clicked()
            {
                self.detached = detach();
            }
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                self.place_line(ui);
            });
        });
        if let Some(e) = self.error.as_deref().filter(|e| *e != NO_PLACE) {
            let color = if e.starts_with(RESTORING) {
                t.warn
            } else {
                t.error
            };
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(e).color(color)).wrap());
        }
        let (Some(f), Some(n)) = (&self.forecast, now) else {
            return None;
        };
        ui.add_space(12.0);
        let scrub = (&mut self.scrub, &mut self.scrub_blocked);
        match &self.selected {
            None => today_view(ui, f, n, scrub),
            Some(date) => day_view(ui, f, date, scrub),
        }
        ui.add_space(12.0);
        day_list(
            ui,
            &view::tiles(f, &n.date),
            self.selected.as_deref().unwrap_or(&n.date),
            &n.date,
        )
    }

    fn place_line(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let Some(p) = &mut self.picker else {
            let name = self.forecast.as_ref().map(|f| f.place.label());
            let label = egui::Label::new(
                RichText::new(name.as_deref().unwrap_or(if self.error.is_none() {
                    "loading…"
                } else {
                    "Set a place…"
                }))
                .size(18.0),
            )
            .sense(Sense::click());
            if ui
                .add(label)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.open_picker(ui.ctx());
            }
            return;
        };
        if p.busy {
            let what = if p.matches.is_some() {
                "Setting place…"
            } else {
                "Searching…"
            };
            text(ui, what, 18.0, t.dim);
            return;
        }
        if let Some(matches) = &p.matches {
            text(ui, p.text.trim(), 18.0, t.dim);
            let mut picked = None;
            for (i, row) in view::place_rows(matches).into_iter().enumerate() {
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if i == p.sel {
                    ui.painter().rect_filled(rect, 6.0, t.raised);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 6.0, t.surface);
                }
                ui.painter().text(
                    rect.left_center() + vec2(10.0, 0.0),
                    Align2::LEFT_CENTER,
                    row,
                    FontId::proportional(16.0),
                    t.text,
                );
                if resp.clicked() {
                    picked = Some(i);
                }
            }
            if let Some(i) = picked {
                p.sel = i;
                p.busy = true;
                p.error = None;
                let _ = self.tx.send(Req::Watch(matches[i].clone()));
            }
            if let Some(e) = &p.error {
                text(ui, e.clone(), 14.0, t.error);
            }
            return;
        }
        // At rest a field has a button's fill; the outline tells them apart.
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.raised);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut p.text)
                .id(picker_id())
                .hint_text(HINT)
                .font(FontId::proportional(18.0))
                .desired_width(f32::INFINITY),
        );
        let query = p.text.trim().to_string();
        // Nominatim policy: search only on Enter, never as you type.
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !query.is_empty() {
            p.busy = true;
            p.error = None;
            let _ = self.tx.send(Req::Search(query));
        }
        if let Some(e) = &p.error {
            text(ui, e.clone(), 14.0, t.error);
        }
    }
}

/// Only "no daemon" and "no place" invalidate the forecast; transient errors keep it.
fn clears_forecast(e: &str) -> bool {
    e == NO_PLACE || e.starts_with("weatherd isn't running")
}

fn big_icon(ui: &mut egui::Ui, icon: char) {
    let t = rustop_common::cur();
    text(ui, icon.to_string(), 48.0, t.text);
    ui.add_space(24.0); // Nerd Font weather glyphs overhang their advance width by ~0.4 em
}

type Scrub<'a> = (&'a mut Option<f32>, &'a mut bool);

/// Conditions shown in the top block's big row: (WMO code, is_day, temperature,
/// the scrubbed time they're for).
type Head = (u8, bool, Option<f32>, Option<String>);

/// The precipitation row: ("Rain 16% now", false), or ("Dry now", true) when the
/// moment's conditions aren't precipitation.
fn chance_row(code: u8, prob: f32, when: &str) -> (String, bool) {
    match view::chance_text(code, prob, when) {
        Some(t) => (t, false),
        None => (format!("Dry {when}").trim_end().to_string(), true),
    }
}

/// The scrubbed moment: its time goes in the big row, so the chance row omits it.
fn scrub_head(s: view::Sample) -> (Option<Head>, (String, bool)) {
    let mut row = chance_row(s.code, s.precip_prob, "");
    row.0.truncate(row.0.trim_end().len());
    (Some((s.code, s.is_day, Some(s.temp), Some(s.time))), row)
}

/// The top block's rows; each keeps its place even when empty.
struct Block {
    title: String,
    head: Option<Head>,
    hilo: Option<String>,
    /// Versus yesterday, dim, after the high/low.
    note: Option<String>,
    chance: (String, bool),
    details: String,
    sun: String,
    /// The AQI part of the sun row: its text and value (for the colour).
    aqi: Option<(String, u16)>,
}

fn aqi_color(t: &Palette, v: u16) -> Color32 {
    match v {
        0..=50 => t.green,
        51..=100 => t.yellow,
        101..=150 => t.orange,
        151..=200 => t.red,
        201..=300 => t.purple,
        _ => t.red,
    }
}

/// "AQI 42 Good", or "AQI to 63 Moderate" with `to`.
fn aqi_part(v: Option<u16>, to: bool) -> Option<(String, u16)> {
    let v = v?;
    let to = if to { "to " } else { "" };
    Some((format!("AQI {to}{v} {}", view::aqi_label(v)), v))
}

fn sample_details(s: &view::Sample) -> String {
    view::details_text(s.feels, s.humidity, s.wind, s.gusts, s.uv)
}

/// The same rows for today, other days and while scrubbing, so nothing moves:
/// title; icon, temperature (if any) and condition; high/low (+ note);
/// precipitation; details; sun and AQI.
fn top_block(ui: &mut egui::Ui, b: Block) {
    let pal = rustop_common::cur();
    text(ui, b.title, 16.0, pal.dim);
    if let Some((code, is_day, temp, at)) = b.head {
        let (cond, icon) = describe(code, is_day);
        ui.horizontal(|ui| {
            big_icon(ui, icon);
            if let Some(t) = temp {
                text(ui, view::temp(t), 40.0, pal.text);
            }
            match at {
                Some(t) => text(ui, format!("{cond} at {t}"), 22.0, pal.text),
                None => text(ui, cond, 22.0, pal.text),
            };
        });
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        text(ui, b.hilo.unwrap_or_default(), 16.0, pal.text);
        if let Some(n) = b.note {
            text(ui, format!("  · {n}"), 16.0, pal.dim);
        }
    });
    let (chance, dry) = b.chance;
    text(ui, chance, 16.0, if dry { pal.dim } else { pal.text });
    text(ui, b.details, 16.0, pal.dim);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let lead = !b.sun.is_empty();
        text(ui, b.sun, 16.0, pal.dim);
        match b.aqi {
            Some((t, v)) => text(
                ui,
                if lead { format!(" · {t}") } else { t },
                16.0,
                aqi_color(&pal, v),
            ),
            None => text(ui, "", 16.0, pal.text),
        };
    });
}

fn today_view(ui: &mut egui::Ui, f: &Forecast, now: &LocalNow, scrub: Scrub) {
    let hours = view::hours_for(f, &now.date, None);
    let day = f.daily.iter().find(|d| d.date == now.date);
    let now_frac = f32::from(now.hour) + f32::from(now.minute) / 60.0;
    let sun = day.map(view::sun_text).unwrap_or_default();
    let (head, chance, details, aqi) =
        match scrub.0.and_then(|h| Some((h, view::sample(&hours, h)?))) {
            Some((h, s)) => {
                let aqi = aqi_part(view::aqi_near(f, &now.date, h), false);
                let details = sample_details(&s);
                let (head, row) = scrub_head(s);
                (head, row, details, aqi)
            }
            _ => {
                let c = &f.current;
                let row = view::sample(&hours, now_frac)
                    .map(|n| chance_row(n.code, n.precip_prob, "now"))
                    .unwrap_or_default();
                let details =
                    view::details_text(c.feels, f32::from(c.humidity), c.wind, c.gusts, c.uv);
                (
                    Some((c.code, c.is_day, Some(c.temp), None)),
                    row,
                    details,
                    aqi_part(
                        f.aqi.or_else(|| view::aqi_near(f, &now.date, now_frac)),
                        false,
                    ),
                )
            }
        };
    top_block(
        ui,
        Block {
            title: "Today".into(),
            head,
            hilo: day.map(hilo),
            note: view::vs_yesterday(f, &now.date),
            chance,
            details,
            sun,
            aqi,
        },
    );
    ui.add_space(16.0);
    let shaded = day
        .map(|d| view::shaded_spans(d, rustop_common::cur().dark))
        .unwrap_or_default();
    precip_graph(ui, &hours, Some(now_frac), &shaded, scrub);
}

fn hilo(d: &Day) -> String {
    format!("H {}  L {}", view::temp(d.hi), view::temp(d.lo))
}

fn day_view(ui: &mut egui::Ui, f: &Forecast, date: &str, scrub: Scrub) {
    let hours = view::hours_for(f, date, None);
    let day = f.daily.iter().find(|d| d.date == date);
    let (head, chance, details, aqi) =
        match scrub.0.and_then(|h| Some((h, view::sample(&hours, h)?))) {
            Some((h, s)) => {
                let aqi = aqi_part(view::aqi_near(f, date, h), false);
                let details = sample_details(&s);
                let (head, row) = scrub_head(s);
                (head, row, details, aqi)
            }
            _ => {
                let row = match view::peak(&hours) {
                    Some(h) => chance_row(
                        h.code,
                        f32::from(h.precip_prob),
                        &format!("at {}", h.time.get(11..16).unwrap_or("??:??")),
                    ),
                    None => ("Dry".to_string(), true),
                };
                (
                    day.map(|d| (d.code, true, None, None)),
                    row,
                    day.map(view::day_details).unwrap_or_default(),
                    aqi_part(view::aqi_max(f, date), true),
                )
            }
        };
    top_block(
        ui,
        Block {
            title: day_title(date),
            head,
            hilo: day.map(hilo),
            note: None,
            chance,
            details,
            sun: day.map(view::sun_text).unwrap_or_default(),
            aqi,
        },
    );
    ui.add_space(16.0);
    let shaded = day
        .map(|d| view::shaded_spans(d, rustop_common::cur().dark))
        .unwrap_or_default();
    precip_graph(ui, &hours, None, &shaded, scrub);
}

/// Pointer rule for the scrub line: a release ends the drag (and any Escape block);
/// a held pointer moves the line unless Escape cancelled this drag.
fn next_scrub(pressed: Option<f32>, released: bool, scrub: &mut Option<f32>, blocked: &mut bool) {
    if released {
        *scrub = None;
        *blocked = false;
    } else if let (Some(h), false) = (pressed, *blocked) {
        *scrub = Some(h);
    }
}

const GRAPH_H: f32 = 175.0;

/// Chance of rain over the day with a draggable line; `now` dims the past and
/// marks the current time (today only).
fn precip_graph(
    ui: &mut egui::Ui,
    hours: &[&Hour],
    now: Option<f32>,
    shaded: &[(f32, f32)],
    scrub: Scrub,
) {
    let t = rustop_common::cur();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), GRAPH_H), Sense::hover());
    // A fixed id: an auto id would change with the widget count of the top block,
    // which differs while scrubbing, and egui would lose the drag mid-gesture.
    let resp = ui.interact(
        rect,
        ui.scope_id().with("precip_graph"),
        Sense::click_and_drag(),
    );
    let plot = egui::Rect::from_min_max(rect.min + vec2(44.0, 8.0), rect.max - vec2(10.0, 22.0));
    let (left, width) = (plot.left(), plot.width());
    let pressed = resp
        .is_pointer_button_down_on()
        .then(|| resp.interact_pointer_pos())
        .flatten()
        .map(|p| view::hour_frac_at_x(p.x, left, width));
    // Anything other than a held pointer on the graph counts as a release, including
    // a drag egui dropped (Escape, pointer left the window).
    next_scrub(pressed, pressed.is_none(), scrub.0, scrub.1);

    let p = ui.painter_at(rect);
    let small = FontId::monospace(12.0);
    let y_at = |pct: f32| plot.bottom() - pct.clamp(0.0, 100.0) / 100.0 * plot.height();
    let pts: Vec<egui::Pos2> = hours
        .iter()
        .filter_map(|h| {
            let hour: f32 = h.time.get(11..13)?.parse().ok()?;
            Some(egui::pos2(
                view::x_at_hour_frac(hour, left, width),
                y_at(f32::from(h.precip_prob)),
            ))
        })
        .collect();
    if !pts.is_empty() {
        for &(a, b) in shaded {
            let span = egui::Rect::from_min_max(
                egui::pos2(view::x_at_hour_frac(a, left, width), plot.top()),
                egui::pos2(view::x_at_hour_frac(b, left, width), plot.bottom()),
            );
            p.rect_filled(span, 0.0, t.surface);
        }
    }
    for pct in [0.0, 50.0, 100.0] {
        let y = y_at(pct);
        p.hline(plot.x_range(), y, Stroke::new(1.0, t.raised));
        p.text(
            egui::pos2(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{pct:.0}%"),
            small.clone(),
            t.dim,
        );
    }
    for h in (0..24).step_by(3) {
        p.text(
            egui::pos2(
                view::x_at_hour_frac(h as f32, left, width),
                plot.bottom() + 4.0,
            ),
            Align2::CENTER_TOP,
            format!("{h:02}"),
            small.clone(),
            t.dim,
        );
    }

    if pts.is_empty() {
        p.text(
            plot.center(),
            Align2::CENTER_CENTER,
            "no hourly data",
            small,
            t.dim,
        );
        return;
    }
    let curve = smooth(&pts, plot);
    let line = scrub.0.unwrap_or(now.unwrap_or(12.0));
    let line_x = view::x_at_hour_frac(line, left, width);
    let dot_y = y_on(&curve, line_x);
    let blue = t.on(t.surface, t.blue);
    let fill = t.blue.gamma_multiply(0.25);
    for w in curve.windows(2) {
        p.add(egui::Shape::convex_polygon(
            vec![
                w[0],
                w[1],
                egui::pos2(w[1].x, plot.bottom()),
                egui::pos2(w[0].x, plot.bottom()),
            ],
            fill,
            Stroke::NONE,
        ));
    }
    if curve.len() == 1 {
        p.circle_filled(curve[0], 3.0, blue);
    } else {
        p.add(egui::Shape::line(curve, Stroke::new(2.0, blue)));
    }

    if let Some(n) = now {
        let x = view::x_at_hour_frac(n, left, width);
        let past =
            egui::Rect::from_min_max(egui::pos2(left, plot.top()), egui::pos2(x, plot.bottom()));
        p.rect_filled(past, 0.0, t.bg.gamma_multiply(0.6));
        p.vline(x, plot.y_range(), Stroke::new(1.0, t.on(t.surface, t.dim)));
    }
    let stroke = if scrub.0.is_some() { 2.0 } else { 1.5 };
    p.vline(line_x, plot.y_range(), Stroke::new(stroke, t.text));
    p.circle_filled(egui::pos2(line_x, dot_y), 4.0, t.text);
}

/// The drawn curve's height at `x`, held level past either end.
fn y_on(curve: &[egui::Pos2], x: f32) -> f32 {
    let (first, last) = (curve[0], curve[curve.len() - 1]);
    if x <= first.x {
        return first.y;
    }
    curve.windows(2).find(|w| x <= w[1].x).map_or(last.y, |w| {
        let t = (x - w[0].x) / (w[1].x - w[0].x).max(f32::EPSILON);
        w[0].y + t * (w[1].y - w[0].y)
    })
}

/// Catmull-Rom through the hourly points, kept inside the plot.
fn smooth(pts: &[egui::Pos2], plot: egui::Rect) -> Vec<egui::Pos2> {
    const STEPS: usize = 8;
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(pts.len() * STEPS);
    for i in 0..pts.len() - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let (p1, p2) = (pts[i], pts[i + 1]);
        let p3 = pts[(i + 2).min(pts.len() - 1)];
        for k in 0..STEPS {
            let t = k as f32 / STEPS as f32;
            let (t2, t3) = (t * t, t * t * t);
            let c = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (3.0 * b - a - 3.0 * c + d) * t3)
            };
            out.push(egui::pos2(
                c(p0.x, p1.x, p2.x, p3.x),
                c(p0.y, p1.y, p2.y, p3.y).clamp(plot.top(), plot.bottom()),
            ));
        }
    }
    out.push(pts[pts.len() - 1]);
    out
}

const ROW_H: f32 = 40.0;

/// The 7-day forecast as rows; returns the date of a clicked one.
fn day_list(ui: &mut egui::Ui, days: &[&Day], selected: &str, today: &str) -> Option<String> {
    let t = rustop_common::cur();
    let mut clicked = None;
    ui.spacing_mut().item_spacing.y = 2.0;
    for d in days {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let p = ui.painter();
        let fill = if d.date == selected {
            t.raised
        } else if resp.hovered() {
            t.surface
        } else {
            t.bg
        };
        p.rect_filled(rect, 6.0, fill);
        let y = rect.center().y;
        let at = |x: f32| egui::pos2(x, y);
        let font = FontId::monospace(15.0);
        let title = if d.date == today {
            "Today".to_string()
        } else {
            day_title(&d.date)
        };
        p.text(
            at(rect.left() + 12.0),
            Align2::LEFT_CENTER,
            title,
            font.clone(),
            t.text,
        );
        let (_, icon) = describe(d.code, true);
        p.text(
            at(rect.left() + 190.0),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(22.0),
            t.text,
        );
        p.text(
            at(rect.right() - 90.0),
            Align2::RIGHT_CENTER,
            format!("{} / {}", view::temp(d.hi), view::temp(d.lo)),
            font.clone(),
            t.text,
        );
        p.text(
            at(rect.right() - 12.0),
            Align2::RIGHT_CENTER,
            format!("{} %", d.precip_prob),
            font,
            t.on(fill, t.blue),
        );
        if resp.clicked() {
            clicked = Some(d.date.clone());
        }
    }
    clicked
}

fn footer(ui: &mut egui::Ui, f: &Forecast, now_utc: i64) {
    let t = rustop_common::cur();
    let color = match view::staleness(now_utc - f.fetched) {
        Staleness::Fresh => t.dim,
        Staleness::Old | Staleness::Gone => t.warn,
    };
    // The footer's panel is `surface`.
    let [color, dim] = [color, t.dim].map(|c| t.on(t.surface, c));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        text(
            ui,
            view::updated_label(f.fetched, f.utc_offset_seconds, now_utc),
            12.0,
            color,
        );
        text(
            ui,
            " · Weather data by Open-Meteo.com · © OpenStreetMap contributors",
            12.0,
            dim,
        );
    });
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }

    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }
}

/// A square button that paints its own icon (given its ink and the fill under it), sized for the 18 px place line.
fn icon_button(
    ui: &mut egui::Ui,
    tip: &str,
    icon: fn(&egui::Painter, egui::Rect, Color32, Color32),
) -> egui::Response {
    let t = rustop_common::cur();
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let v = ui.style().interact(&resp);
    ui.painter().rect_filled(rect, 5.0, v.weak_bg_fill);
    icon(ui.painter(), rect.shrink(4.0), t.text, v.weak_bg_fill);
    resp.on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Maps a point on a 16-unit icon grid into `r`.
fn grid(r: egui::Rect, x: f32, y: f32) -> egui::Pos2 {
    r.min + vec2(x, y) * (r.width() / 16.0)
}

/// The bar across the top, a window under it, a blue arrow, a docked column;
/// corners rounded 1 px (docs/icons/detach-candidates/c2.svg, adjusted).
fn detach_icon(p: &egui::Painter, r: egui::Rect, ink: Color32, fill: Color32) {
    let t = rustop_common::cur();
    let s = r.width() / 16.0;
    let line = Stroke::new(1.1 * s, ink);
    let arrow = Stroke::new(1.1 * s, t.on(fill, t.blue));
    let g = |x, y| grid(r, x, y);
    let rect = |x, y, w, h| egui::Rect::from_min_size(g(x, y), vec2(w, h) * s);
    p.rect_stroke(
        rect(11.5, 3.5, 3.0, 11.0),
        1.0,
        line,
        egui::StrokeKind::Middle,
    );
    // Out by half the stroke, so the bar reaches the rectangles' outer edges (lines have no caps).
    p.line_segment([g(0.95, 1.5), g(15.05, 1.5)], line);
    p.rect_stroke(
        rect(1.5, 3.5, 5.0, 5.5),
        1.0,
        line,
        egui::StrokeKind::Middle,
    );
    p.line_segment([g(7.25, 6.25), g(10.25, 6.25)], arrow);
    p.add(egui::Shape::line(
        vec![g(8.75, 4.75), g(10.25, 6.25), g(8.75, 7.75)],
        arrow,
    ));
}

fn close_icon(p: &egui::Painter, r: egui::Rect, ink: Color32, _: Color32) {
    let line = Stroke::new(1.5 * r.width() / 16.0, ink);
    let g = |x, y| grid(r, x, y);
    p.line_segment([g(3.5, 3.5), g(12.5, 12.5)], line);
    p.line_segment([g(12.5, 3.5), g(3.5, 12.5)], line);
}

/// Runs `weather-detach`, which turns this popup into a tiled column (sway).
fn detach() -> bool {
    let bin = std::env::var_os("WEATHER_DETACH").unwrap_or_else(|| {
        let mut p = std::env::var_os("HOME").unwrap_or_default();
        p.push("/.local/bin/weather-detach");
        p
    });
    match std::process::Command::new(&bin)
        .stdin(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(e) => {
            eprintln!("weather: {}: {e}", std::path::Path::new(&bin).display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn app() -> App {
        let (tx, _) = mpsc::channel();
        let (_, rx) = mpsc::channel();
        App::build(tx, rx)
    }

    #[test]
    fn only_missing_daemon_or_place_clears_forecast() {
        assert!(clears_forecast(NO_PLACE));
        assert!(clears_forecast(
            "weatherd isn't running: connect /x: refused"
        ));
        assert!(!clears_forecast("read timed out"));
        assert!(!clears_forecast("restoring \"Portland\""));
    }

    #[test]
    fn aqi_colors() {
        let (id, yaml) = rustop_common::BUILTIN
            .iter()
            .find(|b| b.0 == "gruvbox-dark-medium")
            .unwrap();
        let t = Palette::from_scheme(&rustop_common::parse(id, yaml).unwrap());
        assert_eq!(aqi_color(&t, 42), t.green);
        assert_eq!(aqi_color(&t, 120), t.orange);
        assert_eq!(aqi_color(&t, 350), t.red);
        for (v, c) in [
            (50, t.green),
            (51, t.yellow),
            (100, t.yellow),
            (101, t.orange),
            (150, t.orange),
            (151, t.red),
            (200, t.red),
            (201, t.purple),
            (300, t.purple),
            (301, t.red),
        ] {
            assert_eq!(aqi_color(&t, v), c, "{v}");
        }
    }

    #[test]
    fn dot_follows_curve() {
        let c = [
            egui::pos2(10.0, 100.0),
            egui::pos2(20.0, 50.0),
            egui::pos2(30.0, 80.0),
        ];
        assert_eq!(y_on(&c, 15.0), 75.0);
        assert_eq!(y_on(&c, 25.0), 65.0);
        assert_eq!(y_on(&c, 0.0), 100.0);
        assert_eq!(y_on(&c, 99.0), 80.0);
        assert_eq!(y_on(&c[..1], 50.0), 100.0);
    }

    #[test]
    fn escape_cancels_scrub_first() {
        let mut a = app();
        a.selected = Some("2026-12-03".into());
        a.scrub = Some(14.0);
        assert_eq!(escape(&mut a), EscapeAction::CancelScrub);
        assert_eq!((a.scrub, a.scrub_blocked), (None, true));
        assert_eq!(escape(&mut a), EscapeAction::Today);
    }

    #[test]
    fn blocked_until_release() {
        let (mut scrub, mut blocked) = (None, true);
        next_scrub(Some(5.0), false, &mut scrub, &mut blocked);
        assert_eq!((scrub, blocked), (None, true));
        next_scrub(None, true, &mut scrub, &mut blocked);
        assert_eq!((scrub, blocked), (None, false));
        next_scrub(Some(6.5), false, &mut scrub, &mut blocked);
        assert_eq!(scrub, Some(6.5));
        next_scrub(None, true, &mut scrub, &mut blocked);
        assert_eq!(scrub, None);
    }

    #[test]
    fn select_day_clears_scrub() {
        let mut a = app();
        a.scrub = Some(3.0);
        a.scrub_blocked = true;
        a.select_day(Some("2026-12-04".into()));
        assert_eq!(a.selected.as_deref(), Some("2026-12-04"));
        assert_eq!((a.scrub, a.scrub_blocked), (None, false));
    }

    #[test]
    fn step_day_clamps() {
        let d = ["d0", "d1", "d2"];
        assert_eq!(step_day(&d, None, 1).as_deref(), Some("d1"));
        assert_eq!(step_day(&d, Some("d2"), 1).as_deref(), Some("d2"));
        assert_eq!(step_day(&d, Some("d1"), -1), None);
        assert_eq!(step_day(&d, None, -1), None);
        assert_eq!(step_day(&[], None, 1), None);
    }

    #[test]
    fn escape_order() {
        let mut a = app();
        a.picker = Some(Picker {
            text: "Port".into(),
            busy: false,
            error: None,
            matches: None,
            sel: 0,
        });
        a.selected = Some("2026-12-03".into());
        assert_eq!(escape(&mut a), EscapeAction::ClearPicker);
        assert_eq!(a.picker.as_ref().map(|p| p.text.as_str()), Some(""));
        assert_eq!(escape(&mut a), EscapeAction::ClosePicker);
        assert!(a.picker.is_none());
        assert_eq!(escape(&mut a), EscapeAction::Today);
        assert_eq!(a.selected, None);
        assert_eq!(escape(&mut a), EscapeAction::Close);
    }

    #[test]
    fn escape_keeps_text_while_looking_up() {
        let mut a = app();
        a.picker = Some(Picker {
            text: "Portland".into(),
            busy: true,
            error: None,
            matches: None,
            sel: 0,
        });
        escape(&mut a);
        assert_eq!(a.picker.as_ref().map(|p| p.text.as_str()), Some("Portland"));
    }

    #[test]
    fn only_connect_errors_mean_not_running() {
        let pick = |r: Response| r.forecast;
        assert_eq!(
            answer(Err("connect /run/x.sock: refused".into()), pick).unwrap_err(),
            "weatherd isn't running: connect /run/x.sock: refused"
        );
        let timeout = "read reply: Resource temporarily unavailable";
        assert_eq!(answer(Err(timeout.into()), pick).unwrap_err(), timeout);
        assert_eq!(
            answer(Ok(Response::err("no place set")), pick).unwrap_err(),
            "no place set"
        );
    }

    #[test]
    fn focus_refresh_rule() {
        let t = Instant::now();
        assert!(focus_refresh_due(
            false,
            true,
            t,
            t + Duration::from_secs(31)
        ));
        assert!(!focus_refresh_due(
            false,
            true,
            t,
            t + Duration::from_secs(10)
        ));
        assert!(!focus_refresh_due(
            true,
            true,
            t,
            t + Duration::from_secs(99)
        ));
    }

    fn place(name: &str) -> Place {
        Place {
            osm: format!("R{name}"),
            name: name.into(),
            admin1: String::new(),
            country_code: "US".into(),
            lat: 0.0,
            lon: 0.0,
            county: String::new(),
        }
    }

    fn picker(text: &str) -> Picker {
        Picker {
            text: text.into(),
            busy: true,
            error: None,
            matches: None,
            sel: 0,
        }
    }

    #[test]
    fn coalesce_latest_search_and_watch() {
        let x = place("x");
        let reqs = vec![
            Req::Search("a".into()),
            Req::Watch(x.clone()),
            Req::Search("b".into()),
            Req::Refresh,
        ];
        assert_eq!(coalesce(reqs), (Some("b".into()), Some(x), true));
        assert_eq!(coalesce(vec![Req::Get, Req::Get]), (None, None, false));
    }

    #[test]
    fn found_one_watches_it() {
        let mut p = picker("oregon");
        let oregon = place("Oregon");
        assert_eq!(found(&mut p, Ok(vec![oregon.clone()])), Some(oregon));
        assert!(p.busy);
    }

    #[test]
    fn found_many_lists_them() {
        let mut p = picker("x");
        p.sel = 3;
        let (a, b) = (place("a"), place("b"));
        assert_eq!(found(&mut p, Ok(vec![a.clone(), b.clone()])), None);
        assert_eq!(p.matches, Some(vec![a, b]));
        assert_eq!((p.sel, p.busy), (0, false));
    }

    #[test]
    fn found_none_says_so() {
        let mut p = picker("nowhere");
        assert_eq!(found(&mut p, Ok(vec![])), None);
        assert_eq!(p.error.as_deref(), Some("No places match \"nowhere\""));
        assert_eq!((p.text.as_str(), p.busy), ("nowhere", false));
    }

    #[test]
    fn found_error_shows_it() {
        let mut p = picker("x");
        assert_eq!(found(&mut p, Err("x".into())), None);
        assert_eq!(p.error.as_deref(), Some("x"));
        assert!(!p.busy);
    }

    #[test]
    fn list_keys_move_and_pick() {
        let mut p = picker("x");
        let m = vec![place("a"), place("b"), place("c")];
        found(&mut p, Ok(m.clone()));
        // The third Down clamps at the last row.
        for k in [Key::ArrowDown, Key::ArrowDown, Key::ArrowDown, Key::ArrowUp] {
            assert_eq!(list_key(&mut p, k), None);
        }
        assert_eq!(p.sel, 1);
        assert_eq!(list_key(&mut p, Key::Enter), Some(m[1].clone()));
        assert!(p.busy);
    }

    #[test]
    fn escape_refocuses_picker() {
        assert!(refocus(&EscapeAction::BackToText));
        assert!(refocus(&EscapeAction::ClearPicker));
        assert!(!refocus(&EscapeAction::ClosePicker));
    }

    #[test]
    fn open_picker_starts_empty() {
        let mut a = app();
        a.open_picker(&egui::Context::default());
        assert_eq!(a.picker.unwrap().text, "");
    }

    #[test]
    fn back_to_text_clears_error() {
        let mut a = app();
        let mut p = picker("port");
        p.busy = false;
        p.matches = Some(vec![place("a")]);
        p.error = Some("boom".into());
        a.picker = Some(p);
        assert_eq!(escape(&mut a), EscapeAction::BackToText);
        assert!(a.picker.unwrap().error.is_none());
    }

    #[test]
    fn escape_steps_back_from_list() {
        let mut a = app();
        let mut p = picker("port");
        found(&mut p, Ok(vec![place("a"), place("b")]));
        a.picker = Some(p);
        assert_eq!(escape(&mut a), EscapeAction::BackToText);
        let p = a.picker.as_ref().unwrap();
        assert_eq!((p.matches.is_none(), p.text.as_str()), (true, "port"));
        assert_eq!(escape(&mut a), EscapeAction::ClearPicker);
        assert_eq!(escape(&mut a), EscapeAction::ClosePicker);
    }
}
