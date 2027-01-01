//! The popup: quick-add field, month grid, upcoming list and details card.

use crate::agenda::{self, Day};
use crate::events::{self, Occurrence, Store};
use crate::quickadd::{self, Draft, Span, SpanKind};
use crate::{permissions, reminders, theme, write};
use rustop_common::Palette;
use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone, Timelike, Utc};
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Align, Align2, Color32, FontId, Id, Key, Margin, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

/// The list covers this many days past the later of today and the selected day.
const LIST_DAYS: i64 = 42;
const ROW_H: f32 = 42.0;
const CELL_H: f32 = 30.0;
/// Right edge of a list row's 42 px time column; the bar and title follow it.
const TIME_X: f32 = 48.0;
const TITLE_X: f32 = TIME_X + 18.0;
/// A popup that regains focus syncs again only if the last sync is older than this.
const RESYNC_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

const BAD_AMOUNT: &str = "a number and m, h or d: 15m, 2h, 1d";

/// What `start_sync` runs.
#[derive(PartialEq)]
enum Sync {
    Events,
    /// Calendar names and colours too (the sync button; ~1 s more).
    WithMeta,
    /// A quick add: the first sync uploads the event, Fastmail adds the default reminders,
    /// and the second brings them back.
    Twice,
}

/// Fastmail can't push calendar changes, so pull them: local data shows at once,
/// and the worker reloads when the sync (~1.5 s) brings in edits/deletes made elsewhere.
/// `failed` ends up saying whether this run failed.
fn start_sync(tx: &mpsc::Sender<Req>, failed: &Arc<AtomicBool>, what: Sync) {
    let (tx, failed) = (tx.clone(), failed.clone());
    std::thread::spawn(move || {
        let synced = write::sync_now() && (what != Sync::Twice || write::sync_now());
        // `|`, not `||`: the metasync runs whether or not the event sync succeeded.
        failed.store(!synced | (what == Sync::WithMeta && !write::metasync_now()), Ordering::Relaxed);
        // Sent even after a failure (one bad calendar fails the run, the rest synced), and
        // after the flag is set: the worker's reply is the repaint that shows it.
        let _ = tx.send(Req::Load);
    });
}

/// The settings button: find calendars added on the server, then fetch their events,
/// names and colours, and ask which calendars the server lets us write to.
/// `busy` is set for as long as it runs (several seconds).
fn start_discover(tx: &mpsc::Sender<Req>, busy: &Arc<AtomicBool>, ctx: egui::Context) {
    let (tx, busy) = (tx.clone(), busy.clone());
    busy.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        if write::discover_now() {
            write::sync_now();
            write::metasync_now();
            // A failed ask keeps the last answer.
            if let Some(ids) = permissions::ask() {
                let _ = events::write_readonly(&ids);
            }
            let _ = tx.send(Req::Load);
        }
        busy.store(false, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

/// From `now` on the local clock to a second past midnight, when "today" changes.
fn until_tomorrow(now: NaiveTime) -> std::time::Duration {
    std::time::Duration::from_secs(u64::from(86_401 - now.num_seconds_from_midnight()))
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
                        let s = Arc::new(events::load(&events::data_root(), &events::read_hidden(), &events::read_readonly()));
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

/// The details card's time row: the day(s), then the times and duration, or "All day".
fn when_lines(o: &Occurrence) -> (String, String) {
    let day = |d: NaiveDateTime| d.format("%A, %b %-d, %Y").to_string();
    let hm = |d: NaiveDateTime| d.format("%H:%M").to_string();
    if o.all_day {
        let last = (o.end - Duration::days(1)).max(o.start); // DTEND is exclusive
        let days = if last.date() == o.start.date() { day(o.start) } else { format!("{} – {}", day(o.start), day(last)) };
        return (days, "All day".into());
    }
    let end = if o.end - o.start < Duration::days(1) { hm(o.end) } else { o.end.format("%a %b %-d %H:%M").to_string() };
    (day(o.start), format!("{} – {end} ({})", hm(o.start), duration_text(o.end - o.start)))
}

/// "4 h 30 m", "1 d 2 h", "45 m".
fn duration_text(d: Duration) -> String {
    let m = d.num_minutes().max(0);
    let parts: Vec<String> = [(m / 1440, "d"), (m / 60 % 24, "h"), (m % 60, "m")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, u)| format!("{n} {u}"))
        .collect();
    if parts.is_empty() { "0 m".into() } else { parts.join(" ") }
}

/// Input colour for a recognised span; `cal` is the colour the `#tag` resolves to.
fn span_color(t: &Palette, kind: SpanKind, cal: Color32) -> Color32 {
    match kind {
        SpanKind::Date => t.yellow,
        SpanKind::Location => t.green,
        SpanKind::Calendar => cal,
        SpanKind::Repeat => t.purple,
        SpanKind::Alarm => t.orange,
        SpanKind::Notes => t.dim,
    }
}

/// The quick-add text with its recognised spans coloured. Spans may be stale for one
/// frame (the edit lays out before we re-parse) or overlap, so bad ones are skipped.
fn input_job(t: &Palette, text: &str, spans: &[Span], cal: Color32) -> LayoutJob {
    let fmt = |c| TextFormat::simple(FontId::proportional(15.5), c);
    let mut job = LayoutJob::default();
    let mut at = 0;
    for s in spans {
        let end = s.end.min(text.len());
        if s.start < at || s.start >= end || !text.is_char_boundary(s.start) || !text.is_char_boundary(end) {
            continue;
        }
        job.append(&text[at..s.start], 0.0, fmt(t.text));
        job.append(&text[s.start..end], 0.0, fmt(t.on(t.surface, span_color(t, s.kind, cal))));
        at = end;
    }
    job.append(&text[at..], 0.0, fmt(t.text));
    job
}

/// `agenda::preview` without the title (it's in the input) and calendar (it's in the chip).
fn preview_rest(d: &Draft, cal: &str) -> String {
    let full = agenda::preview(d, cal);
    let rest = full.strip_prefix(&format!("{} · ", d.title)).unwrap_or(&full);
    rest.replacen(&format!(" · {cal}"), "", 1)
}

/// One line of text, left edge at `at.x` and centred on `at.y`, cut with "…" past `width`.
fn paint_line(p: &egui::Painter, text: &str, font: FontId, color: Color32, at: Pos2, width: f32) {
    let mut job = LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    let g = p.layout_job(job);
    p.galley(at - vec2(0.0, g.size().y / 2.0), g, color);
}

/// A details-card row: a grey Nerd Font icon, then the row's lines.
fn detail_row(ui: &mut egui::Ui, divider: bool, icon: &str, add: impl FnOnce(&mut egui::Ui)) {
    let t = rustop_common::cur();
    if divider {
        ui.separator();
    }
    ui.horizontal_top(|ui| {
        ui.add_sized(vec2(18.0, 18.0), egui::Label::new(RichText::new(icon).size(15.5).color(t.dim)));
        ui.vertical(add);
    });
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
    /// The detach button was used (one-way): it goes away, and Escape no longer
    /// closes the window (the × button still does).
    detached: bool,
    focus: rustop_common::Focus,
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
    /// What the parser recognised in `text`, for colouring the input.
    spans: Vec<Span>,
    write_error: Option<String>,
    /// Index into the list's rows, and the occurrence shown in the card.
    highlight: Option<usize>,
    details: Option<usize>,
    /// The card's add-a-reminder field, and what is wrong with it or with the last edit.
    reminder_text: String,
    reminder_error: Option<String>,
    /// A just-created event to highlight once it shows up in `occ`.
    new_uid: Option<String>,
    scroll_to_day: bool,
    scroll_to_row: bool,
    /// The popup can stay open for hours: these keep "today" and the data fresh.
    last_sync: std::time::Instant,
    /// The last sync failed: the footer's refresh icon is red until one succeeds.
    sync_failed: Arc<AtomicBool>,
    /// The calendar checklist is showing; `hidden` holds the ids unchecked in it.
    settings: bool,
    /// The settings' discover button is at work.
    discovering: Arc<AtomicBool>,
    hidden: std::collections::BTreeSet<String>,
    /// Id of the calendar picked in settings for a quick add without a `#tag`.
    default: String,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::fonts(&cc.egui_ctx);
        rustop_common::follow(&cc.egui_ctx);
        let local = events::local_tz();
        let today = Utc::now().with_timezone(&local).date_naive();
        let month = today.with_day(1).unwrap();
        let (tx, rx) = spawn_worker(cc.egui_ctx.clone(), local);
        let asked = wanted_range(today, today, month);
        let _ = tx.send(Req::Load);
        let _ = tx.send(Req::Expand(asked));
        let sync_failed = Arc::default();
        start_sync(&tx, &sync_failed, Sync::Events);
        App {
            detached: false,
            focus: rustop_common::Focus::new(),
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
            spans: Vec::new(),
            write_error: None,
            highlight: None,
            details: None,
            reminder_text: String::new(),
            reminder_error: None,
            new_uid: None,
            scroll_to_day: false,
            scroll_to_row: false,
            last_sync: std::time::Instant::now(),
            sync_failed,
            settings: false,
            discovering: Arc::default(),
            hidden: events::read_hidden(),
            default: events::read_default(),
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
        theme::cal_color(&rustop_common::cur(), self.store.as_ref().and_then(|s| s.calendars.get(cal)?.color))
    }

    fn cal_name(&self, cal: usize) -> &str {
        self.store.as_ref().and_then(|s| s.calendars.get(cal)).map_or("", |c| c.name.as_str())
    }

    /// Colour of the `#tag`: the calendar it resolves to (as Enter would), red if it can't.
    fn tag_color(&self) -> Color32 {
        let t = rustop_common::cur();
        let span = self.spans.iter().find(|s| s.kind == SpanKind::Calendar);
        match (&self.store, span.and_then(|s| self.text.get(s.start + 1..s.end))) {
            (Some(store), Some(tag)) => {
                events::resolve(Some(tag), &store.calendars, &self.default).map_or(t.error, |c| theme::cal_color(&t, c.color))
            }
            _ => t.dim,
        }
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
            // The uid and start alone can be in two calendars, or in a series and its moved occurrence.
            let key = |occ: &[Occurrence], i: usize| {
                let o = &occ[i];
                (o.file.clone(), o.uid.clone(), o.start, o.event.as_ref().and_then(|e| e.recurrence.clone()))
            };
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
        let Ok(cal) = events::resolve(d.calendar_tag.as_deref(), &store.calendars, &self.default) else { return };
        match write::create(d, cal, self.local) {
            Ok(uid) => {
                self.sel = d.first_date();
                self.month = self.sel.with_day(1).unwrap();
                self.text.clear();
                self.draft = None;
                self.spans.clear();
                self.highlight = None;
                self.new_uid = Some(uid);
                let _ = self.tx.send(Req::Load);
                start_sync(&self.tx, &self.sync_failed, Sync::Twice);
                self.last_sync = std::time::Instant::now();
            }
            Err(e) => self.write_error = Some(format!("could not save: {e}")),
        }
    }

    fn clear_reminder(&mut self) {
        self.reminder_text.clear();
        self.reminder_error = None;
    }

    /// The event is in a calendar that can be written to. Found by folder: until a reload's
    /// second reply, `o.cal` may count in the calendars of the store before.
    fn writable(&self, o: &Occurrence) -> bool {
        self.store.as_ref().is_some_and(|s| s.calendars.iter().any(|c| !c.read_only && o.file.parent() == Some(c.dir.as_path())))
    }

    /// Changes the opened event's file with `change`, which gets its text, block (as it is in
    /// that text) and title. True if it was written.
    fn edit_reminders(&mut self, change: impl FnOnce(&str, &reminders::Event, &str) -> Option<String>) -> bool {
        let Some(o) = self.details.and_then(|i| self.occ.get(i)) else { return false };
        let Some(event) = &o.event else { return false };
        let edited = write::edit(&o.file, |text| {
            // Asked again of the disk: all of it may have changed since the card's data was loaded.
            let blocks = reminders::read(text)?;
            let now = blocks.get(event.index).filter(|now| now.recurrence == event.recurrence && !now.waiting)?;
            let calendar = o.file.parent()?.file_name()?.to_string_lossy();
            if events::read_readonly().contains(&*calendar) { None } else { change(text, now, &o.title) }
        });
        match &edited {
            Ok(true) => {
                let _ = self.tx.send(Req::Load);
                start_sync(&self.tx, &self.sync_failed, Sync::Events);
                self.last_sync = std::time::Instant::now();
            }
            Ok(false) => {
                self.reminder_error = Some("this event changed; reloaded".into());
                let _ = self.tx.send(Req::Load);
            }
            Err(e) => self.reminder_error = Some(format!("could not save: {e}")),
        }
        matches!(edited, Ok(true))
    }

    /// The `×` of the reminder `raw`. What is typed in the field stays, and so does the hint about it.
    fn remove_reminder(&mut self, raw: &str) {
        let removed = self.edit_reminders(|text, event, _| reminders::remove(text, event, raw));
        if removed && self.reminder_error.as_deref() != Some(BAD_AMOUNT) {
            self.reminder_error = None;
        }
    }

    /// Enter on the card's field.
    fn add_reminder(&mut self) {
        if self.reminder_text.trim().is_empty() {
            return;
        }
        let Some(before) = quickadd::amount(&self.reminder_text) else {
            self.reminder_error = Some(BAD_AMOUNT.into());
            return;
        };
        let mut listed = false;
        let added = self.edit_reminders(|text, event, title| {
            listed = event.reminders.iter().any(|r| r.trigger == reminders::Trigger::Start(-before));
            if listed { None } else { reminders::add(text, event, title, before) }
        });
        // Listed: nothing was written, as meant; this also takes back the "changed" error.
        if added || listed {
            self.clear_reminder();
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let (esc, up, down) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
        if self.details.is_some() || self.settings {
            if esc && !self.reminder_text.is_empty() {
                self.clear_reminder();
            } else if esc {
                self.details = None;
                self.settings = false;
            }
            return;
        }
        if esc {
            if self.text.is_empty() {
                // A detached window is a normal app: it closes from its × button only.
                if !self.detached {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else {
                self.text.clear();
                self.draft = None;
                self.spans.clear();
                self.write_error = None;
            }
        }
        if up || down {
            self.highlight = step(self.highlight, self.rows().len(), up);
            self.scroll_to_row = true;
            self.new_uid = None;
        }
    }

    /// Under the input: Ok((calendar name, its colour, the rest)) or an error.
    fn preview(&self) -> Option<Result<(String, Color32, String), String>> {
        let t = rustop_common::cur();
        let d = match self.draft.as_ref()? {
            Ok(d) => d,
            Err(e) => return Some(Err(e.clone())),
        };
        if let Some(e) = &self.write_error {
            return Some(Err(e.clone()));
        }
        let Some(store) = &self.store else {
            return Some(Ok(("…".into(), t.dim, preview_rest(d, "…"))));
        };
        Some(
            events::resolve(d.calendar_tag.as_deref(), &store.calendars, &self.default)
                .map(|c| (c.name.clone(), theme::cal_color(&t, c.color), preview_rest(d, &c.name))),
        )
    }

    fn quick_add(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let (spans, cal) = (&self.spans, self.tag_color());
        let mut layouter =
            |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| ui.painter().layout_job(input_job(&t, text.as_str(), spans, cal));
        let resp = egui::Frame::new()
            .fill(t.surface)
            .stroke(Stroke::new(1.0, t.raised))
            .corner_radius(10.0)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.text)
                        .hint_text("Lunch with Sam fri noon #fam")
                        .desired_width(f32::INFINITY)
                        .font(FontId::proportional(15.5))
                        .frame(egui::Frame::NONE)
                        .margin(Margin::ZERO)
                        .layouter(&mut layouter),
                )
            })
            .inner;
        // The field is the popup's only input; keep it focused (also on open).
        if !resp.has_focus() {
            resp.request_focus();
        }
        if resp.changed() {
            let now = Utc::now().with_timezone(&self.local).naive_local();
            let (draft, spans) = quickadd::parse_with_spans(&self.text, now);
            self.draft = (!self.text.trim().is_empty()).then_some(draft);
            self.spans = spans;
            self.write_error = None;
            ui.ctx().request_repaint(); // this frame was laid out with the old spans
        }
        // Enter is taken here, after the field has taken in this frame's characters: handled
        // any earlier, an Enter in the same frame as the last one acts on the text without it.
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            if !self.text.trim().is_empty() {
                self.add();
            } else if let Some(i) = self.highlight.and_then(|h| self.rows().get(h).copied()) {
                self.details = Some(i);
            }
        }
        ui.add_space(4.0);
        match self.preview() {
            None => {}
            Some(Err(msg)) => {
                ui.label(RichText::new(format!("↳ {msg}")).color(t.warn));
            }
            Some(Ok((name, color, rest))) => {
                ui.horizontal(|ui| {
                    egui::Frame::new()
                        .fill(t.surface)
                        .corner_radius(6.0)
                        .inner_margin(Margin::symmetric(7, 1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                ui.label(RichText::new("●").size(12.5).color(color));
                                ui.label(RichText::new(name).size(12.5).color(t.text));
                            })
                        });
                    ui.add(egui::Label::new(RichText::new(rest).size(13.5)).truncate());
                });
            }
        }
    }

    fn grid(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.month.format("%B %Y").to_string()).family(theme::bold()).size(16.5));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let nav = |s| egui::Button::new(RichText::new(s).size(17.5).color(t.dim)).frame(false);
                if ui.add(nav("›")).clicked() {
                    self.month = self.month.checked_add_months(Months::new(1)).unwrap_or(self.month);
                }
                if ui.add(nav("‹")).clicked() {
                    self.month = self.month.checked_sub_months(Months::new(1)).unwrap_or(self.month);
                }
            });
        });

        let width = ui.available_width();
        let w = width / 7.0;
        let (head, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        for (i, d) in ["SU", "MO", "TU", "WE", "TH", "FR", "SA"].iter().enumerate() {
            let pos = pos2(head.left() + w * (i as f32 + 0.5), head.center().y);
            ui.painter().text(pos, Align2::CENTER_CENTER, d, FontId::proportional(12.0), t.dim);
        }

        let first = agenda::grid_start(self.month);
        let dots = agenda::dots(&self.occ, first);
        let (area, _) = ui.allocate_exact_size(vec2(width, 6.0 * CELL_H), Sense::hover());
        for (k, date) in first.iter_days().take(42).enumerate() {
            let cell = Rect::from_min_size(
                area.min + vec2((k % 7) as f32 * w, (k / 7) as f32 * CELL_H),
                vec2(w, CELL_H),
            );
            let resp = ui.interact(cell, Id::unique(("day", date)), Sense::click());
            let p = ui.painter();
            let c = pos2(cell.center().x, cell.top() + 12.0);
            let mut font = FontId::proportional(14.0);
            let mut color = if date.month() == self.month.month() { t.text } else { t.dim };
            if date == self.today {
                p.circle_filled(c, 12.0, t.red);
                (font, color) = (FontId::new(14.0, theme::bold()), t.bg);
            } else {
                if resp.hovered() {
                    p.circle_filled(c, 11.0, t.surface);
                    color = t.on(t.surface, color);
                }
                if date == self.sel {
                    p.circle_stroke(c, 11.0, Stroke::new(1.5, t.accent));
                }
            }
            p.text(c, Align2::CENTER_CENTER, date.day().to_string(), font, color);
            let cals = dots.get(&date).map_or(&[][..], |v| v.as_slice());
            for (j, &cal) in cals.iter().enumerate() {
                let x = c.x + (j as f32 - (cals.len() - 1) as f32 / 2.0) * 6.0;
                p.circle_filled(pos2(x, cell.bottom() - 2.5), 2.0, self.color(cal));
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
        let t = rustop_common::cur();
        if self.shown.is_none() {
            ui.label(RichText::new("Loading…").color(t.dim));
            return;
        }
        let days = self.days();
        // Scroll only once the requested range has arrived, or the day may be missing.
        let mut scroll_day = self.scroll_to_day && self.shown == Some(wanted_range(self.today, self.sel, self.month));
        if scroll_day {
            self.scroll_to_day = false;
        }
        let small = FontId::proportional(12.5);
        let mut open = None;
        let mut row = 0;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for day in &days {
                ui.add_space(6.0);
                let (rect, heading) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
                let (word, date) = agenda::day_heading(day.date, self.today);
                let p = ui.painter();
                let (l, r) = (rect.left_center() + vec2(6.0, 0.0), rect.right_center() - vec2(6.0, 0.0));
                p.text(l, Align2::LEFT_CENTER, word, FontId::new(13.5, theme::bold()), t.text);
                p.text(r, Align2::RIGHT_CENTER, date, FontId::proportional(13.5), t.dim);
                if scroll_day && day.date >= self.sel {
                    heading.scroll_to_me(Some(Align::TOP));
                    scroll_day = false;
                }
                if day.items.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
                    let at = pos2(r.left() + TITLE_X, r.center().y);
                    let font = FontId::proportional(13.5);
                    ui.painter().text(at, Align2::LEFT_CENTER, "Nothing scheduled", font, t.dim);
                }
                for &i in &day.items {
                    let o = &self.occ[i];
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let p = ui.painter_at(rect);
                    let mut fill = t.bg;
                    if self.highlight == Some(row) {
                        fill = t.surface;
                        if self.scroll_to_row {
                            resp.scroll_to_me(None);
                            self.scroll_to_row = false;
                        }
                    } else if resp.hovered() {
                        fill = t.bg.blend(t.surface.gamma_multiply(0.5));
                    }
                    p.rect_filled(rect, 8.0, fill);
                    let dim = t.on(fill, t.dim);
                    let (y1, y2) = (rect.top() + 13.0, rect.top() + 30.0);
                    let tx = rect.left() + TIME_X;
                    match agenda::time_label(o).split_once('–') {
                        Some((s, e)) => {
                            p.text(pos2(tx, y1), Align2::RIGHT_CENTER, s, small.clone(), t.text);
                            p.text(pos2(tx, y2), Align2::RIGHT_CENTER, e, small.clone(), dim);
                        }
                        None => {
                            let at = pos2(tx, rect.center().y);
                            p.text(at, Align2::RIGHT_CENTER, agenda::time_label(o), small.clone(), t.text);
                        }
                    }
                    let bar = Rect::from_x_y_ranges(tx + 7.0..=tx + 10.0, rect.top() + 5.0..=rect.bottom() - 5.0);
                    p.rect_filled(bar, 1.5, self.color(o.cal));
                    let x = rect.left() + TITLE_X;
                    let w = rect.right() - x - 8.0;
                    let title = FontId::new(15.0, theme::bold());
                    paint_line(&p, &o.title, title, t.text, pos2(x, y1), w);
                    let sub = o.location.as_deref().unwrap_or(self.cal_name(o.cal));
                    paint_line(&p, sub, FontId::proportional(13.0), dim, pos2(x, y2), w);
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
        let pal = rustop_common::cur();
        let Some(o) = self.occ.get(i) else {
            self.details = None;
            return;
        };
        let (mut back, mut remove, mut enter, mut field) = (false, None, false, false);
        // Out of `self` while `o` borrows it.
        let (mut text, mut error) = (std::mem::take(&mut self.reminder_text), self.reminder_error.take());
        ui.set_opacity(t);
        egui::Frame::new().inner_margin((1.0 - t) * 30.0).show(ui, |ui| {
            back = back_button(ui);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let band = self.color(o.cal);
                let ink = theme::on_color(&pal, band);
                egui::Frame::new()
                    .fill(band)
                    .corner_radius(12.0)
                    .inner_margin(Margin { left: 16, right: 16, top: 14, bottom: 16 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(self.cal_name(o.cal).to_uppercase()).size(13.0).color(ink));
                        ui.label(RichText::new(&o.title).family(theme::bold()).size(22.5).color(ink));
                    });
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                let main = |s: &str| RichText::new(s).size(15.0);
                let sub = |s: &str| RichText::new(s).size(13.5).color(pal.dim);
                // Nerd Font icons (md-*), drawn from the Meslo fallback.
                detail_row(ui, false, "\u{f0150}", |ui| {
                    let (day, mut time) = when_lines(o);
                    if let Some(z) = zone_label(o, self.local) {
                        time += &format!(" · {z}");
                    }
                    ui.label(main(&day));
                    ui.label(sub(&time));
                });
                if let Some(l) = &o.location {
                    detail_row(ui, true, "\u{f034e}", |ui| {
                        ui.label(main(l));
                    });
                }
                if let Some(r) = &o.rrule {
                    detail_row(ui, true, "\u{f0456}", |ui| {
                        ui.label(main(&agenda::repeat_text(r, self.local)));
                    });
                }
                let writable = self.writable(o);
                if let Some(event) = o.event.as_ref().filter(|e| writable || e.waiting || !e.reminders.is_empty()) {
                    detail_row(ui, true, "\u{f009a}", |ui| {
                        if event.waiting {
                            ui.label(sub("Fastmail's defaults, arriving with the next sync"));
                            return;
                        }
                        let sorted = reminders::sorted(&event.reminders);
                        for (i, r) in sorted.iter().enumerate() {
                            let label = reminders::label(&r.trigger, o.all_day, self.local);
                            let label = main(if label.is_empty() { "Reminder" } else { &label });
                            if !writable {
                                ui.label(label);
                                continue;
                            }
                            // The id is the reminder's, not the row's: a reload in the middle of a click, or
                            // a focused ×, must not reach another one. Alike ones are told apart by count.
                            let alike = sorted[..i].iter().filter(|s| s.raw == r.raw).count();
                            // The × first, at the right; the label gets the width left of it.
                            let row = egui::UiBuilder::new().id_salt((&r.raw, alike)).layout(egui::Layout::right_to_left(Align::Min));
                            ui.scope_builder(row, |ui| {
                                let x = ui.add(egui::Button::new(RichText::new("×").size(15.0).color(pal.dim)).frame(false));
                                // Only the first of a fast series: by the next, another row has moved up here.
                                let x = x.on_hover_text("Remove this reminder");
                                if x.clicked() && !x.double_clicked() && !x.triple_clicked() {
                                    remove = Some(r.raw.clone());
                                }
                                ui.with_layout(egui::Layout::top_down(Align::Min), |ui| ui.label(label));
                            });
                        }
                        if writable {
                            field = true;
                            enter = reminder_field(ui, &mut text, &mut error);
                        }
                    });
                }
                if o.organizer.is_some() || !o.attendees.is_empty() {
                    detail_row(ui, true, "\u{f000e}", |ui| {
                        if !o.attendees.is_empty() {
                            ui.label(main(&o.attendees.join(", ")));
                        }
                        if let Some(org) = &o.organizer {
                            ui.label(sub(&format!("Organizer: {org}")));
                        }
                    });
                }
                if let Some(d) = &o.description {
                    detail_row(ui, true, "\u{f09ed}", |ui| {
                        ui.label(main(d));
                        for u in urls(d) {
                            if ui.link(u).clicked() {
                                open_url(u);
                            }
                        }
                    });
                }
            });
        });
        (self.reminder_text, self.reminder_error) = (text, error);
        if !field {
            // Unseen text must not hold the popup open, or Escape up. The repaint lets it close.
            if !self.reminder_text.is_empty() {
                ui.ctx().request_repaint();
            }
            self.clear_reminder();
        }
        if let Some(raw) = remove {
            self.remove_reminder(&raw);
        } else if enter {
            self.add_reminder();
        }
        if back {
            self.details = None;
        }
    }

    /// Check or uncheck a calendar. The file is the truth for the loader and the sync,
    /// so the checkbox moves only once it is written.
    fn toggle(&mut self, id: String) {
        let mut hidden = self.hidden.clone();
        if !hidden.remove(&id) {
            hidden.insert(id);
        }
        match events::write_hidden(&hidden) {
            Ok(()) => {
                self.hidden = hidden;
                self.write_error = None;
                let _ = self.tx.send(Req::Load);
            }
            Err(e) => self.write_error = Some(format!("could not save: {e}")),
        }
    }

    fn set_default(&mut self, id: String) {
        match events::write_default(&id) {
            Ok(()) => {
                self.default = id;
                self.write_error = None;
            }
            Err(e) => self.write_error = Some(format!("could not save: {e}")),
        }
    }

    fn settings_view(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        if back_button(ui) {
            self.settings = false;
        }
        let Some(store) = self.store.clone() else { return };
        let heading = |ui: &mut egui::Ui, title: &str, note: &str| {
            ui.label(RichText::new(title).family(theme::bold()).size(16.5));
            ui.label(RichText::new(note).size(13.0).color(t.dim));
            ui.add_space(4.0);
        };
        let label = |c: &events::Calendar| {
            let font = FontId::proportional(15.0);
            let mut job = LayoutJob::default();
            job.append("● ", 0.0, TextFormat::simple(font.clone(), theme::cal_color(&t, c.color)));
            job.append(&c.name, 0.0, TextFormat::simple(font, t.text));
            job
        };
        egui::ScrollArea::vertical().show(ui, |ui| {
            heading(ui, "Calendars", "Unchecked calendars are not shown or synced here.");
            for c in &store.calendars {
                let mut on = !self.hidden.contains(&c.id());
                if ui.checkbox(&mut on, label(c)).changed() {
                    self.toggle(c.id());
                }
            }
            ui.add_space(6.0);
            let busy = self.discovering.load(Ordering::Relaxed);
            let text = if busy { "Discovering…" } else { "Discover new calendars" };
            let tip = "Look for calendars added on the server, and fetch them";
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(text).size(14.5))).on_hover_text(tip).clicked() {
                start_discover(&self.tx, &self.discovering, ui.ctx().clone());
            }
            ui.add_space(12.0);
            heading(ui, "Default calendar", "Where a quick add without a #tag goes.");
            // What Enter would use, so a default that is unchecked above shows its stand-in.
            let current = events::resolve(None, &store.calendars, &self.default).ok().map(|c| c.id());
            for c in store.calendars.iter().filter(|c| !c.hidden && !c.read_only) {
                if ui.radio(current == Some(c.id()), label(c)).clicked() {
                    self.set_default(c.id());
                }
            }
            if let Some(e) = &self.write_error {
                ui.label(RichText::new(format!("↳ {e}")).color(t.warn));
            }
        });
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let ctx = ui.ctx().clone();
        self.receive();
        let now = Utc::now().with_timezone(&self.local);
        self.today = now.date_naive();
        // Frames are drawn only on input: without this a window left open overnight keeps yesterday.
        ctx.request_repaint_after(until_tomorrow(now.time()));
        let was_focused = self.focus.focused();
        if self.details.is_none() {
            // However the card was closed; no other opens before this has run.
            self.clear_reminder();
        }
        self.focus.tick(&ctx, self.detached || !self.reminder_text.is_empty());
        if should_resync(was_focused, self.focus.focused(), self.last_sync.elapsed()) {
            start_sync(&self.tx, &self.sync_failed, Sync::Events);
            self.last_sync = std::time::Instant::now();
        }
        self.handle_keys(&ctx);
        let zoom = ctx.animate_bool_with_time(Id::unique("zoom"), self.details.is_some(), 0.15);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(12.0))
            .show(ui, |ui| match self.details {
                Some(i) => self.details_card(ui, i, zoom),
                None if self.settings => self.settings_view(ui),
                None => {
                    // The buttons first, at the right; quick add gets the width left of them.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let detached = std::cell::Cell::new(self.detached);
                        rustop_common::window_buttons(ui, "fantical", &detached);
                        self.detached = detached.get();
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| self.quick_add(ui));
                    });
                    ui.add_space(4.0);
                    self.grid(ui);
                    ui.separator();
                    // The footer first, at the bottom; the list gets the height above it.
                    ui.with_layout(egui::Layout::bottom_up(Align::Max), |ui| {
                        let row = egui::vec2(ui.available_width(), 32.0);
                        ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, "Calendars", gear_icon).clicked() {
                                self.settings = true;
                            }
                            let failed = self.sync_failed.load(Ordering::Relaxed);
                            let tip = if failed { "Last sync failed; click to retry" } else { "Sync now, with calendar names and colours" };
                            if icon_button(ui, tip, if failed { refresh_failed_icon } else { refresh_icon }).clicked() {
                                start_sync(&self.tx, &self.sync_failed, Sync::WithMeta);
                                self.last_sync = std::time::Instant::now();
                            }
                        });
                        ui.separator();
                        ui.with_layout(egui::Layout::top_down(Align::Min), |ui| self.list(ui));
                    });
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

/// The card's add-a-reminder field and the error under it; true when Enter was pressed in it.
fn reminder_field(ui: &mut egui::Ui, text: &mut String, error: &mut Option<String>) -> bool {
    let t = rustop_common::cur();
    let resp = egui::Frame::new()
        .fill(t.surface)
        .stroke(Stroke::new(1.0, t.raised))
        .corner_radius(8.0)
        .inner_margin(Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(text)
                    // Its own id: the automatic one changes with the rows above, and the focus with it.
                    .id(Id::unique("reminder"))
                    .hint_text("add: 15m, 2h, 1d")
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(15.0))
                    .frame(egui::Frame::NONE)
                    .margin(Margin::ZERO),
            )
        })
        .inner;
    if resp.changed() {
        *error = None;
    }
    if let Some(e) = error {
        ui.label(RichText::new(format!("↳ {e}")).color(t.warn));
    }
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if enter {
        resp.request_focus();
    }
    enter
}

/// The way out of the details card and the settings; true when clicked.
fn back_button(ui: &mut egui::Ui) -> bool {
    let t = rustop_common::cur();
    let b = egui::Button::new(RichText::new("‹ Back").size(14.5).color(t.accent)).frame(false);
    let clicked = ui.add(b).clicked();
    ui.add_space(6.0);
    clicked
}

/// A square button that paints its own icon, given its ink and the fill under it.
fn icon_button(ui: &mut egui::Ui, tip: &str, icon: fn(&egui::Painter, egui::Rect, egui::Color32, egui::Color32)) -> egui::Response {
    let t = rustop_common::cur();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    let v = ui.style().interact(&resp);
    ui.painter().rect_filled(rect, 5.0, v.weak_bg_fill);
    icon(ui.painter(), rect.shrink(4.0), t.text, v.weak_bg_fill);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A Nerd Font glyph, centred by its ink: it sits off-centre in its line box.
fn glyph(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, ch: char) {
    let g = p.layout_no_wrap(ch.into(), FontId::proportional(r.width() * 0.75), ink);
    p.galley(r.center() - g.mesh_bounds.center().to_vec2(), g, ink);
}

/// md-cog
fn gear_icon(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, _: egui::Color32) {
    glyph(p, r, ink, '\u{f0493}');
}

/// md-refresh
fn refresh_icon(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, _: egui::Color32) {
    glyph(p, r, ink, '\u{f0450}');
}

/// The refresh icon in red: the last sync failed.
fn refresh_failed_icon(p: &egui::Painter, r: egui::Rect, _: egui::Color32, fill: egui::Color32) {
    let t = rustop_common::cur();
    refresh_icon(p, r, t.on(fill, t.error), fill);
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
            file: Default::default(),
            event: None,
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
    fn when_lines_forms() {
        let at = |day, h, m| d(2026, 12, day).and_hms_opt(h, m, 0).unwrap();
        let w = |s, e, all| when_lines(&occ(s, e, all, None));
        assert_eq!(w(at(1, 0, 0), at(2, 0, 0), true), ("Tuesday, Dec 1, 2026".into(), "All day".into()));
        assert_eq!(
            w(at(1, 0, 0), at(4, 0, 0), true),
            ("Tuesday, Dec 1, 2026 – Thursday, Dec 3, 2026".into(), "All day".into())
        );
        assert_eq!(w(at(5, 19, 30), at(6, 0, 0), false), ("Saturday, Dec 5, 2026".into(), "19:30 – 00:00 (4 h 30 m)".into()));
        assert_eq!(w(at(5, 20, 0), at(6, 22, 0), false), ("Saturday, Dec 5, 2026".into(), "20:00 – Sun Dec 6 22:00 (1 d 2 h)".into()));
    }

    #[test]
    fn duration_forms() {
        assert_eq!(duration_text(Duration::minutes(270)), "4 h 30 m");
        assert_eq!(duration_text(Duration::minutes(45)), "45 m");
        assert_eq!(duration_text(Duration::hours(1)), "1 h");
        assert_eq!(duration_text(Duration::minutes(1440 + 5)), "1 d 5 m");
        assert_eq!(duration_text(Duration::zero()), "0 m");
    }

    fn pal() -> Palette {
        let (id, yaml) = rustop_common::BUILTIN.iter().find(|b| b.0 == "gruvbox-dark-medium").unwrap();
        Palette::from_scheme(&rustop_common::parse(id, yaml).unwrap())
    }

    /// (text, colour) of each run in the input's layout job.
    fn runs(t: &Palette, text: &str, spans: &[Span], cal: Color32) -> Vec<(String, Color32)> {
        let job = input_job(t, text, spans, cal);
        job.sections.iter().map(|s| (job.text[s.byte_range.start.0..s.byte_range.end.0].to_string(), s.format.color)).collect()
    }

    #[test]
    fn input_text_is_readable_under_every_scheme() {
        let now = d(2026, 12, 1).and_hms_opt(9, 0, 0).unwrap();
        let text = "Lunch fri noon @ Joe's #fam !15m weekly :: bring cake";
        let (_, spans) = quickadd::parse_with_spans(text, now);
        for (id, yaml) in rustop_common::BUILTIN {
            let t = Palette::from_scheme(&rustop_common::parse(id, yaml).unwrap());
            for [r, g, b] in [[0x71, 0x1a, 0x76], [0xa6, 0xe3, 0xa1], [0xf9, 0xe2, 0x4c], [0x3a, 0x6e, 0xc4]] {
                for (s, c) in runs(&t, text, &spans, Color32::from_rgb(r, g, b)) {
                    assert!(rustop_common::contrast(c, t.surface) >= rustop_common::FLOOR, "{id}: {s:?} {c:?}");
                }
            }
        }
        // Already readable: the calendar's own colour.
        let light = Color32::from_rgb(0xa6, 0xe3, 0xa1);
        assert!(runs(&pal(), text, &spans, light).iter().any(|(s, c)| s == "#fam" && *c == light));
    }

    #[test]
    fn later_tokens_after_location_keep_their_colour() {
        let now = d(2026, 11, 28).and_hms_opt(10, 0, 0).unwrap();
        let text = "Coffee @ Blue Bottle tomorrow 9am with Sam";
        let (_, spans) = quickadd::parse_with_spans(text, now);
        let r = runs(&pal(), text, &spans, pal().error);
        assert!(r.iter().any(|(t, c)| t.trim() == "9am" && *c == pal().yellow));
    }

    #[test]
    fn input_colours_follow_spans() {
        let now = d(2026, 12, 1).and_hms_opt(9, 0, 0).unwrap();
        let text = "Lunch fri noon @ Joe's #fam !15m weekly :: bring cake";
        let (_, spans) = quickadd::parse_with_spans(text, now);
        let cal = Color32::from_rgb(1, 2, 3);
        let got: Vec<_> =
            runs(&pal(), text, &spans, cal).into_iter().filter(|(t, _)| !t.trim().is_empty()).map(|(t, c)| (t.trim().to_string(), c)).collect();
        let want = [
            ("Lunch", pal().text),
            ("fri", pal().yellow),
            ("noon", pal().yellow),
            ("@", pal().green),
            ("Joe's", pal().green),
            ("#fam", pal().on(pal().surface, cal)),
            ("!15m", pal().orange),
            ("weekly", pal().purple),
            (":: bring cake", pal().dim),
        ];
        let want: Vec<_> = want.iter().map(|(t, c)| (t.to_string(), *c)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn bad_spans_never_panic_or_repeat_text() {
        let sp = |start, end| Span { start, end, kind: SpanKind::Date };
        // Overlapping, past the end, and inside a multi-byte char (stale after an edit).
        let spans = [sp(0, 3), sp(2, 5), sp(4, 99)];
        let text = "abcdé";
        let joined: String = runs(&pal(), text, &spans, pal().error).into_iter().map(|(t, _)| t).collect();
        assert_eq!(joined, text);
        assert_eq!(runs(&pal(), "é", &[sp(1, 2)], pal().error), [("é".to_string(), pal().text)]);
    }

    #[test]
    fn preview_drops_title_and_calendar() {
        let now = d(2026, 12, 1).and_hms_opt(9, 0, 0).unwrap();
        let draft = quickadd::parse("Lunch fri noon @ Joe's weekly", now).unwrap();
        assert_eq!(preview_rest(&draft, "Matt Olenik"), "Fri Dec 4 12:00–13:00 · @ Joe's · ↻ weekly");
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
    fn next_repaint_lands_just_past_midnight() {
        let secs = |h, m, s| until_tomorrow(NaiveTime::from_hms_opt(h, m, s).unwrap()).as_secs();
        assert_eq!(secs(23, 59, 30), 31);
        assert_eq!(secs(0, 0, 0), 86_401);
    }

    #[test]
    fn urls_found_in_text() {
        let s = "Join <https://zoom.us/j/1> or see https://example.com/a. Not ftp://x";
        assert_eq!(urls(s), ["https://zoom.us/j/1", "https://example.com/a"]);
    }
}
