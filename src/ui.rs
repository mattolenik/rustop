//! The popup: quick-add field, month grid, upcoming list and details card.

use crate::agenda::{self, Day};
use crate::events::{self, Occurrence, Store};
use crate::quickadd::{self, Draft};
use crate::{theme, write};
use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{self, Align, Align2, Color32, FontId, Id, Key, RichText, Sense, Stroke, Vec2, pos2, vec2};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};

/// The list covers this many days past the later of today and the selected day.
const LIST_DAYS: i64 = 42;
const ROW_H: f32 = 22.0;
const CELL_H: f32 = 34.0;
/// A popup that regains focus syncs again only if the last sync is older than this.
const RESYNC_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

/// Fastmail can't push calendar changes, so pull them: local data shows at once,
/// and the worker reloads when the sync (~1.5 s) brings in edits/deletes made elsewhere.
fn start_sync(tx: &mpsc::Sender<Req>) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        if write::sync_now() {
            let _ = tx.send(Req::Load);
        }
    });
}

/// Sync again when focus comes back, unless we synced recently.
fn should_resync(was_focused: bool, focused: bool, since_sync: std::time::Duration) -> bool {
    focused && !was_focused && since_sync > RESYNC_AFTER
}

type Range = (NaiveDate, NaiveDate);

enum Req {
    Load,
    Expand(Range),
}

enum Reply {
    Store(Arc<Store>),
    Occ(Range, Vec<Occurrence>),
}

/// Loading and expansion are too slow for the UI thread (~0.15 s), so one
/// worker owns them. Queued requests are coalesced: only the latest range counts.
fn spawn_worker(ctx: egui::Context, local: chrono_tz::Tz) -> (mpsc::Sender<Req>, mpsc::Receiver<Reply>) {
    let (req_tx, req_rx) = mpsc::channel::<Req>();
    let (rep_tx, rep_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut store, mut range) = (None, None);
        while let Ok(first) = req_rx.recv() {
            for req in std::iter::once(first).chain(req_rx.try_iter()) {
                match req {
                    Req::Load => {
                        let s = Arc::new(events::load(&events::data_root()));
                        store = Some(s.clone());
                        let _ = rep_tx.send(Reply::Store(s));
                    }
                    Req::Expand(r) => range = Some(r),
                }
            }
            if let (Some(s), Some(r)) = (&store, range)
                && rep_tx.send(Reply::Occ(r, events::occurrences(s, r.0, r.1, local))).is_err()
            {
                return;
            }
            ctx.request_repaint();
        }
    });
    (req_tx, rep_rx)
}

/// Dates to expand: the grid's six weeks plus the list's range.
fn wanted_range(today: NaiveDate, sel: NaiveDate, month: NaiveDate) -> Range {
    let grid = agenda::grid_start(month);
    let (lo, hi) = list_range(today, sel);
    (lo.min(grid), hi.max(grid + Duration::days(42)))
}

/// The list starts at the earlier of today and the selected day, so Today is always in it.
fn list_range(today: NaiveDate, sel: NaiveDate) -> Range {
    (today.min(sel), today.max(sel) + Duration::days(LIST_DAYS))
}

/// Arrow-key movement through `len` rows; the first press lands on row 0.
fn step(cur: Option<usize>, len: usize, up: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (cur, up) {
        (None, _) => 0,
        (Some(i), true) => i.saturating_sub(1),
        (Some(i), false) => (i + 1).min(len - 1),
    })
}

/// The event's zone name, only when its UTC offset at the start differs from
/// local's. Names are unreliable (Windows names for local time), offsets aren't.
fn zone_label(o: &Occurrence, local: chrono_tz::Tz) -> Option<&str> {
    let name = o.tz.as_deref()?;
    let zone: calcard::common::timezone::Tz = name.parse().ok()?;
    let at = local.from_local_datetime(&o.start).earliest()?;
    (at.with_timezone(&zone).offset().fix() != at.offset().fix()).then_some(name)
}

fn when_text(o: &Occurrence) -> String {
    let day = |d: NaiveDateTime| d.format("%a %b %-d, %Y").to_string();
    let hm = |d: NaiveDateTime| d.format("%H:%M").to_string();
    if o.all_day {
        let last = (o.end - Duration::days(1)).max(o.start); // DTEND is exclusive
        if last.date() == o.start.date() {
            format!("{} · all-day", day(o.start))
        } else {
            format!("{} – {} · all-day", day(o.start), day(last))
        }
    } else if o.end.date() == o.start.date() {
        format!("{} {}–{}", day(o.start), hm(o.start), hm(o.end))
    } else {
        format!("{} {} – {} {}", day(o.start), hm(o.start), day(o.end), hm(o.end))
    }
}

fn urls(s: &str) -> Vec<&str> {
    s.split(|c: char| c.is_whitespace() || "<>\"()".contains(c))
        .filter(|w| w.starts_with("https://") || w.starts_with("http://"))
        .map(|w| w.trim_end_matches(['.', ',', ';', ':']))
        .collect()
}

fn open_url(url: &str) {
    let _ = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub struct App {
    tx: mpsc::Sender<Req>,
    rx: mpsc::Receiver<Reply>,
    local: chrono_tz::Tz,
    today: NaiveDate,
    store: Option<Arc<Store>>,
    occ: Vec<Occurrence>,
    /// Range requested from the worker, and the range `occ` covers.
    asked: Range,
    shown: Option<Range>,
    /// First day of the displayed month.
    month: NaiveDate,
    sel: NaiveDate,
    text: String,
    /// Parse of `text` at its last change; Enter writes exactly this.
    draft: Option<Result<Draft, String>>,
    write_error: Option<String>,
    /// Index into the list's rows, and the occurrence shown in the card.
    highlight: Option<usize>,
    details: Option<usize>,
    /// A just-created event to highlight once it shows up in `occ`.
    new_uid: Option<String>,
    scroll_to_day: bool,
    scroll_to_row: bool,
    /// The popup can stay open for hours: these keep "today" and the data fresh.
    focused: bool,
    last_sync: std::time::Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        // A blinking cursor repaints twice a second; the popup should idle at zero.
        cc.egui_ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        let local = events::local_tz();
        let today = Utc::now().with_timezone(&local).date_naive();
        let month = today.with_day(1).unwrap();
        let (tx, rx) = spawn_worker(cc.egui_ctx.clone(), local);
        let asked = wanted_range(today, today, month);
        let _ = tx.send(Req::Load);
        let _ = tx.send(Req::Expand(asked));
        start_sync(&tx);
        App {
            tx,
            rx,
            local,
            today,
            store: None,
            occ: Vec::new(),
            asked,
            shown: None,
            month,
            sel: today,
            text: String::new(),
            draft: None,
            write_error: None,
            highlight: None,
            details: None,
            new_uid: None,
            scroll_to_day: false,
            scroll_to_row: false,
            focused: false,
            last_sync: std::time::Instant::now(),
        }
    }

    fn days(&self) -> Vec<Day> {
        let (lo, hi) = list_range(self.today, self.sel);
        agenda::days(&self.occ, lo, hi, self.today)
    }

    fn rows(&self) -> Vec<usize> {
        self.days().into_iter().flat_map(|d| d.items).collect()
    }

    fn color(&self, cal: usize) -> Color32 {
        theme::cal_color(self.store.as_ref().and_then(|s| s.calendars.get(cal)?.color))
    }

    /// Takes worker replies; keeps the highlight and card on the same events.
    fn receive(&mut self) {
        while let Ok(reply) = self.rx.try_recv() {
            let (range, occ) = match reply {
                Reply::Store(s) => {
                    self.store = Some(s);
                    continue;
                }
                Reply::Occ(r, occ) => (r, occ),
            };
            let key = |occ: &[Occurrence], i: usize| (occ[i].uid.clone(), occ[i].start);
            let old_hl = self.highlight.and_then(|h| Some(key(&self.occ, *self.rows().get(h)?)));
            let old_card = self.details.map(|i| key(&self.occ, i));
            self.occ = occ;
            self.shown = Some(range);
            let rows = self.rows();
            let new = self.new_uid.as_ref().and_then(|u| rows.iter().position(|&i| &self.occ[i].uid == u));
            self.highlight = match new {
                Some(h) => {
                    self.new_uid = None;
                    self.scroll_to_row = true;
                    Some(h)
                }
                None => old_hl.and_then(|k| rows.iter().position(|&i| key(&self.occ, i) == k)),
            };
            self.details = old_card.and_then(|k| (0..self.occ.len()).find(|&i| key(&self.occ, i) == k));
        }
    }

    /// Enter on the field: write the previewed draft. The text is cleared only
    /// once the file is written.
    fn add(&mut self) {
        let (Some(Ok(d)), Some(store)) = (&self.draft, &self.store) else { return };
        let Ok(cal) = events::resolve(d.calendar_tag.as_deref(), &store.calendars) else { return };
        match write::create(d, cal, self.local) {
            Ok(uid) => {
                self.sel = d.first_date();
                self.month = self.sel.with_day(1).unwrap();
                self.text.clear();
                self.draft = None;
                self.highlight = None;
                self.new_uid = Some(uid);
                let _ = self.tx.send(Req::Load);
            }
            Err(e) => self.write_error = Some(format!("could not save: {e}")),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let (esc, enter, up, down) = ctx.input(|i| {
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
            )
        });
        if self.details.is_some() {
            if esc {
                self.details = None;
            }
            return;
        }
        if esc {
            if self.text.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.text.clear();
                self.draft = None;
                self.write_error = None;
            }
        }
        if enter {
            if !self.text.trim().is_empty() {
                self.add();
            } else if let Some(i) = self.highlight.and_then(|h| self.rows().get(h).copied()) {
                self.details = Some(i);
            }
        }
        if up || down {
            self.highlight = step(self.highlight, self.rows().len(), up);
            self.scroll_to_row = true;
            self.new_uid = None;
        }
    }

    fn preview(&self) -> Option<(String, Color32)> {
        let d = match self.draft.as_ref()? {
            Ok(d) => d,
            Err(e) => return Some((e.clone(), theme::YELLOW)),
        };
        if let Some(e) = &self.write_error {
            return Some((e.clone(), theme::YELLOW));
        }
        let Some(store) = &self.store else {
            return Some((agenda::preview(d, "…"), theme::OVERLAY0));
        };
        Some(match events::resolve(d.calendar_tag.as_deref(), &store.calendars) {
            Ok(c) => (agenda::preview(d, &c.name), theme::TEXT),
            Err(e) => (e, theme::YELLOW),
        })
    }

    fn quick_add(&mut self, ui: &mut egui::Ui) {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.text)
                .hint_text("Lunch with Sam fri noon #fam")
                .desired_width(f32::INFINITY)
                .font(FontId::monospace(14.0)),
        );
        // The field is the popup's only input; keep it focused (also on open).
        if !resp.has_focus() {
            resp.request_focus();
        }
        if resp.changed() {
            let now = Utc::now().with_timezone(&self.local).naive_local();
            self.draft = (!self.text.trim().is_empty()).then(|| quickadd::parse(&self.text, now));
            self.write_error = None;
        }
        if let Some((msg, color)) = self.preview() {
            ui.label(RichText::new(format!("↳ {msg}")).color(color));
        }
    }

    fn grid(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.month.format("%B %Y").to_string()).strong());
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("›").clicked() {
                    self.month = self.month.checked_add_months(Months::new(1)).unwrap_or(self.month);
                }
                if ui.button("‹").clicked() {
                    self.month = self.month.checked_sub_months(Months::new(1)).unwrap_or(self.month);
                }
            });
        });

        let width = ui.available_width();
        let w = width / 7.0;
        let font = FontId::monospace(13.0);
        let (head, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
            let pos = pos2(head.left() + w * (i as f32 + 0.5), head.center().y);
            ui.painter().text(pos, Align2::CENTER_CENTER, d, font.clone(), theme::OVERLAY0);
        }

        let first = agenda::grid_start(self.month);
        let dots = agenda::dots(&self.occ, first);
        let (area, _) = ui.allocate_exact_size(vec2(width, 6.0 * CELL_H), Sense::hover());
        for (k, date) in first.iter_days().take(42).enumerate() {
            let cell = egui::Rect::from_min_size(
                area.min + vec2((k % 7) as f32 * w, (k / 7) as f32 * CELL_H),
                vec2(w, CELL_H),
            );
            let resp = ui.interact(cell, Id::unique(("day", date)), Sense::click());
            let p = ui.painter();
            let c = pos2(cell.center().x, cell.top() + 13.0);
            if date == self.sel {
                p.circle_filled(c, 11.0, theme::SURFACE1);
            } else if resp.hovered() {
                p.circle_filled(c, 11.0, theme::SURFACE0);
            }
            if date == self.today {
                p.circle_stroke(c, 11.0, Stroke::new(1.5, theme::BLUE));
            }
            let color = if date.month() == self.month.month() { theme::TEXT } else { theme::OVERLAY0 };
            p.text(c, Align2::CENTER_CENTER, date.day().to_string(), font.clone(), color);
            let cals = dots.get(&date).map_or(&[][..], |v| v.as_slice());
            for (j, &cal) in cals.iter().enumerate() {
                let x = c.x + (j as f32 - (cals.len() - 1) as f32 / 2.0) * 6.0;
                p.circle_filled(pos2(x, cell.bottom() - 5.0), 2.0, self.color(cal));
            }
            if resp.clicked() {
                self.sel = date;
                self.highlight = None;
                self.new_uid = None;
                self.scroll_to_day = true;
            }
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        if self.shown.is_none() {
            ui.label(RichText::new("Loading…").color(theme::OVERLAY0));
            return;
        }
        let days = self.days();
        // Scroll only once the requested range has arrived, or the day may be missing.
        let mut scroll_day = self.scroll_to_day && self.shown == Some(wanted_range(self.today, self.sel, self.month));
        if scroll_day {
            self.scroll_to_day = false;
        }
        let font = FontId::monospace(13.0);
        let time_w = ui.painter().layout_no_wrap("00:00–00:00".into(), font.clone(), theme::TEXT).size().x;
        let mut open = None;
        let mut row = 0;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for day in &days {
                ui.add_space(4.0);
                let heading = ui.label(
                    RichText::new({
                        let (w, d) = agenda::day_heading(day.date, self.today);
                        format!("{w} {d}")
                    })
                        .color(theme::OVERLAY0)
                        .strong(),
                );
                if scroll_day && day.date >= self.sel {
                    heading.scroll_to_me(Some(Align::TOP));
                    scroll_day = false;
                }
                if day.items.is_empty() {
                    ui.label(RichText::new("  Nothing scheduled").color(theme::OVERLAY0));
                }
                for &i in &day.items {
                    let o = &self.occ[i];
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let p = ui.painter_at(rect);
                    if self.highlight == Some(row) {
                        p.rect_filled(rect, 4.0, theme::SURFACE1);
                        if self.scroll_to_row {
                            resp.scroll_to_me(None);
                            self.scroll_to_row = false;
                        }
                    } else if resp.hovered() {
                        p.rect_filled(rect, 4.0, theme::SURFACE0);
                    }
                    let cy = rect.center().y;
                    p.circle_filled(pos2(rect.left() + 10.0, cy), 4.0, self.color(o.cal));
                    let x = rect.left() + 20.0;
                    p.text(pos2(x, cy), Align2::LEFT_CENTER, agenda::time_label(o), font.clone(), theme::OVERLAY0);
                    let x = x + time_w + 8.0;
                    let mut job = LayoutJob::simple_singleline(o.title.clone(), font.clone(), theme::TEXT);
                    job.wrap = TextWrapping::truncate_at_width(rect.right() - x - 4.0);
                    let galley = ui.painter().layout_job(job);
                    p.galley(pos2(x, cy - galley.size().y / 2.0), galley, theme::TEXT);
                    if resp.clicked() {
                        open = Some((row, i));
                    }
                    row += 1;
                }
            }
        });
        if let Some((r, i)) = open {
            self.highlight = Some(r);
            self.details = Some(i);
            self.new_uid = None;
        }
    }

    /// The card zooms in: it fades in while its margin shrinks to nothing.
    fn details_card(&mut self, ui: &mut egui::Ui, i: usize, t: f32) {
        let Some(o) = self.occ.get(i) else {
            self.details = None;
            return;
        };
        let mut back = false;
        ui.set_opacity(t);
        egui::Frame::new().inner_margin((1.0 - t) * 30.0).show(ui, |ui| {
            if ui.button("‹ Back").clicked() {
                back = true;
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(RichText::new(&o.title).size(18.0).strong());
                let mut when = when_text(o);
                if let Some(z) = zone_label(o, self.local) {
                    when += &format!(" ({z})");
                }
                ui.label(when);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, self.color(o.cal));
                    let name = self.store.as_ref().and_then(|s| s.calendars.get(o.cal)).map(|c| c.name.as_str());
                    ui.label(name.unwrap_or(""));
                });
                if let Some(l) = &o.location {
                    ui.label(format!("@ {l}"));
                }
                if let Some(r) = &o.rrule {
                    ui.label(format!("↻ {}", agenda::repeat_text(r, self.local)));
                }
                if let Some(d) = &o.description {
                    ui.separator();
                    ui.label(d);
                    for u in urls(d) {
                        if ui.link(u).clicked() {
                            open_url(u);
                        }
                    }
                }
                if let Some(org) = &o.organizer {
                    ui.separator();
                    ui.label(RichText::new(format!("Organizer: {org}")).color(theme::OVERLAY0));
                }
                if !o.attendees.is_empty() {
                    ui.label(RichText::new("Attendees:").color(theme::OVERLAY0));
                    for a in &o.attendees {
                        ui.label(format!("  {a}"));
                    }
                }
            });
        });
        if back {
            self.details = None;
        }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.receive();
        self.today = Utc::now().with_timezone(&self.local).date_naive();
        let focused = ctx.input(|i| i.viewport().focused) == Some(true);
        if should_resync(self.focused, focused, self.last_sync.elapsed()) {
            start_sync(&self.tx);
            self.last_sync = std::time::Instant::now();
        }
        self.focused = focused;
        self.handle_keys(&ctx);
        let zoom = ctx.animate_bool_with_time(Id::unique("zoom"), self.details.is_some(), 0.15);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(10.0))
            .show(ui, |ui| match self.details {
                Some(i) => self.details_card(ui, i, zoom),
                None => {
                    self.quick_add(ui);
                    ui.separator();
                    self.grid(ui);
                    ui.separator();
                    self.list(ui);
                }
            });
        let want = wanted_range(self.today, self.sel, self.month);
        if want != self.asked {
            self.asked = want;
            let _ = self.tx.send(Req::Expand(want));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::America::Los_Angeles as LA;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn occ(start: NaiveDateTime, end: NaiveDateTime, all_day: bool, tz: Option<&str>) -> Occurrence {
        Occurrence {
            cal: 0,
            uid: "u".into(),
            title: "t".into(),
            start,
            end,
            all_day,
            tz: tz.map(Into::into),
            location: None,
            description: None,
            rrule: None,
            organizer: None,
            attendees: Vec::new(),
        }
    }

    #[test]
    fn ranges_cover_today_selection_and_grid() {
        let today = d(2026, 11, 30);
        // Grid for Nov 2026 starts Sun Nov 1; list runs today + 42 days.
        assert_eq!(wanted_range(today, today, d(2026, 11, 1)), (d(2026, 11, 1), d(2027, 1, 11)));
        // Selection in the past pulls the list start back, but keeps today.
        assert_eq!(list_range(today, d(2026, 11, 10)), (d(2026, 11, 10), d(2027, 1, 11)));
        // Selection ahead extends the end; a far month's grid extends further.
        assert_eq!(list_range(today, d(2027, 2, 1)), (today, d(2027, 3, 15)));
        assert_eq!(wanted_range(today, today, d(2027, 6, 1)), (today, d(2027, 7, 11)));
    }

    #[test]
    fn step_clamps_at_both_ends() {
        assert_eq!(step(None, 0, false), None);
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(Some(0), 3, true), Some(0));
        assert_eq!(step(Some(1), 3, false), Some(2));
        assert_eq!(step(Some(2), 3, false), Some(2));
    }

    #[test]
    fn zone_shown_only_when_offset_differs() {
        let s = d(2026, 12, 1).and_hms_opt(9, 0, 0).unwrap();
        let o = |tz| occ(s, s, false, tz);
        assert_eq!(zone_label(&o(Some("Pacific Standard Time")), LA), None);
        assert_eq!(zone_label(&o(Some("America/Vancouver")), LA), None);
        assert_eq!(zone_label(&o(Some("America/New_York")), LA), Some("America/New_York"));
        assert_eq!(zone_label(&o(Some("no such zone")), LA), None);
        assert_eq!(zone_label(&o(None), LA), None);
    }

    #[test]
    fn when_text_forms() {
        let at = |day, h| d(2026, 12, day).and_hms_opt(h, 0, 0).unwrap();
        assert_eq!(when_text(&occ(at(1, 0), at(2, 0), true, None)), "Tue Dec 1, 2026 · all-day");
        assert_eq!(when_text(&occ(at(1, 0), at(4, 0), true, None)), "Tue Dec 1, 2026 – Thu Dec 3, 2026 · all-day");
        assert_eq!(when_text(&occ(at(1, 17), at(1, 21), false, None)), "Tue Dec 1, 2026 17:00–21:00");
        assert_eq!(when_text(&occ(at(5, 20), at(6, 1), false, None)), "Sat Dec 5, 2026 20:00 – Sun Dec 6, 2026 01:00");
    }

    #[test]
    fn resyncs_only_on_focus_gain_after_a_while() {
        let (long, short) = (RESYNC_AFTER + std::time::Duration::from_secs(1), std::time::Duration::from_secs(5));
        assert!(should_resync(false, true, long));
        assert!(!should_resync(false, true, short)); // just synced on open
        assert!(!should_resync(true, true, long)); // still focused: no repeat every frame
        assert!(!should_resync(true, false, long)); // losing focus
    }

    #[test]
    fn urls_found_in_text() {
        let s = "Join <https://zoom.us/j/1> or see https://example.com/a. Not ftp://x";
        assert_eq!(urls(s), ["https://zoom.us/j/1", "https://example.com/a"]);
    }
}
