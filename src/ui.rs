//! The pull-out: current conditions or a chosen day, hourly rows, 7 day tiles, a place picker.

use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, RichText, Sense, vec2};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use weather::clock::{LocalNow, local_now, parse_date, short_weekday, unix_now};
use weather::forecast::{Day, Forecast, Hour, Place};
use weather::proto::{NO_PLACE, RESTORING, Request, Response, WATCHED, request};
use weather::view::{self, Staleness};
use weather::wmo::describe;

const TICK: Duration = Duration::from_secs(60);
const FOCUS_GAP: Duration = Duration::from_secs(30);
const HINT: &str = "City, State, Country";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

enum Req {
    Get,
    Refresh,
    Watch(String),
}

enum Reply {
    Data(Result<Forecast, String>),
    Watched(Result<Place, String>),
    /// A failed `r`; sent after the batch's `Data` so it isn't cleared by it.
    RefreshFailed(String),
}

/// A batch of queued requests: the last `Watch` wins and any `Refresh` beats `Get`.
fn coalesce(reqs: impl IntoIterator<Item = Req>) -> (Option<String>, bool) {
    let (mut watch, mut refresh) = (None, false);
    for r in reqs {
        match r {
            Req::Watch(t) => watch = Some(t),
            Req::Refresh => refresh = true,
            Req::Get => {}
        }
    }
    (watch, refresh)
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
            let (watch, refresh) = coalesce(std::iter::once(first).chain(req_rx.try_iter()));
            if let Some(text) = watch {
                let r = answer(request(&Request::Watch(text)), |r| r.place);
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
}

pub struct App {
    tx: mpsc::Sender<Req>,
    rx: mpsc::Receiver<Reply>,
    forecast: Option<Forecast>,
    error: Option<String>,
    /// The selected tile's date; None = today.
    selected: Option<String>,
    picker: Option<Picker>,
    last_get: Instant,
    last_focus_get: Instant,
    focused: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum EscapeAction {
    ClearPicker,
    ClosePicker,
    Today,
    Close,
}

/// Escape goes back one level: picker text, picker, chosen day, window.
fn escape(app: &mut App) -> EscapeAction {
    if let Some(p) = &mut app.picker {
        if p.busy {
            // Keep the submitted text: it comes back with the error if the lookup fails.
            return EscapeAction::ClearPicker;
        }
        if p.text.is_empty() {
            app.picker = None;
            return EscapeAction::ClosePicker;
        }
        p.text.clear();
        p.error = None;
        return EscapeAction::ClearPicker;
    }
    if app.selected.take().is_some() {
        return EscapeAction::Today;
    }
    EscapeAction::Close
}

/// Re-read on an unfocused→focused edge, at most once per `FOCUS_GAP`.
fn focus_refresh_due(was: bool, now_focused: bool, last: Instant, now: Instant) -> bool {
    !was && now_focused && now.saturating_duration_since(last) >= FOCUS_GAP
}

fn picker_id() -> egui::Id {
    egui::Id::unique("place-picker")
}

fn place_text(p: &Place) -> String {
    [&p.name, &p.admin1, &p.country_code]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// "Thu Dec 03".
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
        theme::apply(&cc.egui_ctx);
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
            last_get: now,
            last_focus_get: now,
            focused: false,
        }
    }

    fn get(&mut self, now: Instant) {
        let _ = self.tx.send(Req::Get);
        self.last_get = now;
    }

    fn open_picker(&mut self, ctx: &egui::Context) {
        let text = self
            .forecast
            .as_ref()
            .map(|f| place_text(&f.place))
            .unwrap_or_default();
        self.picker = Some(Picker {
            text,
            busy: false,
            error: None,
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
        self.focused = focused;
        if now.saturating_duration_since(self.last_get) >= TICK {
            self.get(now);
        }
        ctx.request_repaint_after(
            TICK.saturating_sub(now.saturating_duration_since(self.last_get)),
        );
    }

    fn handle_keys(&mut self, ctx: &egui::Context, today: Option<&str>) {
        // Consumed so a focused picker doesn't also see Escape and drop focus.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if escape(self) == EscapeAction::Close {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        if ctx.memory(|m| m.has_focus(picker_id())) {
            return;
        }
        let (r, slash, left, right) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::R),
                i.consume_key(Modifiers::NONE, Key::Slash),
                i.consume_key(Modifiers::NONE, Key::ArrowLeft),
                i.consume_key(Modifiers::NONE, Key::ArrowRight),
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
        if let (Some(f), Some(today), true) = (&self.forecast, today, left || right) {
            let dates: Vec<&str> = view::tiles(f, today)
                .iter()
                .map(|d| d.date.as_str())
                .collect();
            let cur = self
                .selected
                .as_deref()
                .and_then(|s| dates.iter().position(|d| *d == s))
                .unwrap_or(0);
            let next = if left {
                cur.saturating_sub(1)
            } else {
                (cur + 1).min(dates.len().saturating_sub(1))
            };
            self.selected = dates.get(next).filter(|_| next > 0).map(|d| d.to_string());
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
                self.selected = None;
            }
        }

        if let (Some(f), Some(n)) = (&self.forecast, &now) {
            let mut clicked = None;
            egui::Panel::bottom("tiles")
                .frame(egui::Frame::new().fill(theme::MANTLE).inner_margin(8.0))
                .show(ui, |ui| {
                    clicked = tile_row(
                        ui,
                        &view::tiles(f, &n.date),
                        self.selected.as_deref().unwrap_or(&n.date),
                    );
                    ui.add_space(6.0);
                    footer(ui, f, now_utc);
                });
            if let Some(date) = clicked {
                self.selected = (date != n.date).then_some(date);
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(12.0))
            .show(ui, |ui| {
                self.place_line(ui);
                if let Some(e) = self.error.as_deref().filter(|e| *e != NO_PLACE) {
                    let color = if e.starts_with(RESTORING) {
                        theme::YELLOW
                    } else {
                        theme::RED
                    };
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(RichText::new(e).color(color)).wrap());
                }
                if let (Some(f), Some(n)) = (&self.forecast, &now) {
                    ui.add_space(12.0);
                    match &self.selected {
                        None => today_view(ui, f, n),
                        Some(date) => day_view(ui, f, date),
                    }
                }
            });
    }

    fn place_line(&mut self, ui: &mut egui::Ui) {
        let Some(p) = &mut self.picker else {
            let name = self.forecast.as_ref().map(|f| place_text(&f.place));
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
            text(ui, "looking up…", 18.0, theme::OVERLAY0);
            return;
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut p.text)
                .id(picker_id())
                .hint_text(HINT)
                .font(FontId::proportional(18.0))
                .desired_width(f32::INFINITY),
        );
        let place = p.text.trim().to_string();
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !place.is_empty() {
            p.busy = true;
            p.error = None;
            let _ = self.tx.send(Req::Watch(place));
        }
        if let Some(e) = &p.error {
            text(ui, e.clone(), 14.0, theme::RED);
        }
    }
}

/// Only "no daemon" and "no place" invalidate the forecast; transient errors keep it.
fn clears_forecast(e: &str) -> bool {
    e == NO_PLACE || e.starts_with("weatherd isn't running")
}

fn big_icon(ui: &mut egui::Ui, icon: char) {
    text(ui, icon.to_string(), 48.0, theme::TEXT);
    ui.add_space(24.0); // Nerd Font weather glyphs overhang their advance width by ~0.4 em
}

fn today_view(ui: &mut egui::Ui, f: &Forecast, now: &LocalNow) {
    let c = &f.current;
    let (cond, icon) = describe(c.code, c.is_day);
    ui.horizontal(|ui| {
        big_icon(ui, icon);
        text(ui, view::temp(c.temp), 40.0, theme::TEXT);
        text(ui, cond, 22.0, theme::TEXT);
    });
    let today = f.daily.iter().find(|d| d.date == now.date);
    let hilo = today.map(|d| format!("H {}  L {}   ", view::temp(d.hi), view::temp(d.lo)));
    text(
        ui,
        format!(
            "{}Precip {} now",
            hilo.unwrap_or_default(),
            view::inches(c.precip)
        ),
        16.0,
        theme::TEXT,
    );
    ui.add_space(16.0);
    text(ui, "Rest of today", 14.0, theme::OVERLAY0);
    hour_list(
        ui,
        &now.date,
        &view::hours_for(f, &now.date, Some(now.hour)),
    );
}

fn day_view(ui: &mut egui::Ui, f: &Forecast, date: &str) {
    text(ui, day_title(date), 16.0, theme::OVERLAY0);
    if let Some(d) = f.daily.iter().find(|d| d.date == date) {
        let (cond, icon) = describe(d.code, true);
        ui.horizontal(|ui| {
            big_icon(ui, icon);
            text(ui, cond, 22.0, theme::TEXT);
        });
        text(
            ui,
            format!("H {}  L {}", view::temp(d.hi), view::temp(d.lo)),
            16.0,
            theme::TEXT,
        );
        text(
            ui,
            format!(
                "Precip {} % · {}",
                d.precip_prob,
                view::inches(d.precip_sum)
            ),
            16.0,
            theme::TEXT,
        );
    }
    ui.add_space(16.0);
    hour_list(ui, date, &view::hours_for(f, date, None));
}

fn hour_list(ui: &mut egui::Ui, date: &str, hours: &[&Hour]) {
    egui::ScrollArea::vertical()
        .id_salt(("hours_scroll", date))
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Grid::new(("hours", date))
                .spacing(vec2(14.0, 6.0))
                .show(ui, |ui| {
                    for h in hours {
                        let (_, icon) = describe(h.code, h.is_day);
                        text(ui, h.time.get(11..16).unwrap_or("??:??"), 15.0, theme::TEXT);
                        text(ui, icon.to_string(), 18.0, theme::TEXT);
                        text(ui, format!("{:>4}", view::temp(h.temp)), 15.0, theme::TEXT);
                        let (rect, _) = ui.allocate_exact_size(vec2(160.0, 10.0), Sense::hover());
                        ui.painter().rect_filled(rect, 3.0, theme::SURFACE0);
                        let mut fill = rect;
                        fill.set_width(rect.width() * f32::from(h.precip_prob.min(100)) / 100.0);
                        ui.painter().rect_filled(fill, 3.0, theme::BLUE);
                        text(ui, format!("{:>3} %", h.precip_prob), 15.0, theme::TEXT);
                        text(ui, view::inches(h.precip), 15.0, theme::TEXT);
                        ui.end_row();
                    }
                });
        });
}

/// Seven equal tiles; returns the date of a clicked one.
fn tile_row(ui: &mut egui::Ui, days: &[&Day], selected: &str) -> Option<String> {
    let gap = 6.0;
    let w = ((ui.available_width() - gap * 6.0) / 7.0).max(1.0);
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for d in days {
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 92.0), Sense::click());
            let p = ui.painter();
            if d.date == selected {
                p.rect_filled(rect, 6.0, theme::SURFACE1);
            } else if resp.hovered() {
                p.rect_filled(rect, 6.0, theme::SURFACE0);
            }
            let (_, icon) = describe(d.code, true);
            let lines = [
                (short_weekday(&d.date).to_string(), 14.0, theme::TEXT, 6.0),
                (icon.to_string(), 24.0, theme::TEXT, 26.0),
                (
                    format!(
                        "{}/{}",
                        view::temp(d.hi).trim_end_matches('°'),
                        view::temp(d.lo).trim_end_matches('°')
                    ),
                    13.0,
                    theme::TEXT,
                    56.0,
                ),
                (format!("{}%", d.precip_prob), 12.0, theme::BLUE, 74.0),
            ];
            for (s, size, color, y) in lines {
                p.text(
                    rect.center_top() + vec2(0.0, y),
                    Align2::CENTER_TOP,
                    s,
                    FontId::proportional(size),
                    color,
                );
            }
            if resp.clicked() {
                clicked = Some(d.date.clone());
            }
        }
    });
    clicked
}

fn footer(ui: &mut egui::Ui, f: &Forecast, now_utc: i64) {
    let color = match view::staleness(now_utc - f.fetched) {
        Staleness::Fresh => theme::OVERLAY0,
        Staleness::Old | Staleness::Gone => theme::YELLOW,
    };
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
            " · Weather data by Open-Meteo.com",
            12.0,
            theme::OVERLAY0,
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
    fn escape_order() {
        let mut a = app();
        a.picker = Some(Picker {
            text: "Port".into(),
            busy: false,
            error: None,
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

    #[test]
    fn coalesce_last_watch_and_refresh_win() {
        let reqs = vec![
            Req::Get,
            Req::Watch("a".into()),
            Req::Refresh,
            Req::Watch("b".into()),
            Req::Get,
        ];
        assert_eq!(coalesce(reqs), (Some("b".into()), true));
        assert_eq!(coalesce(vec![Req::Get, Req::Get]), (None, false));
    }
}
