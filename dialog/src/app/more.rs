//! The calendar, colour, text, picture, progress and form dialogs.

use super::lines::{Lines, MOST};
use super::simple::{EntryView, TEXT, accept, field_width, prompt, spans};
use super::{Event, View, measuring};
use crate::request::{Field, How, Kind, Text, Update, Value};
use chrono::Datelike;
use eframe::egui::{self, Key, RichText, TextureHandle, Vec2, vec2};
use rustop_common::cur;
use rustop_common::dialog::{calendar, frame, list, markup, picture, progress};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

/// The colour picker's width, and the room at its sides for the knob that marks the colour.
const PICKER: f32 = 256.0;
const KNOB: i8 = 20;
/// Between a text view's edge and its text.
const PAD: f32 = 8.0;
/// The most text that can be edited, in bytes: `TextEdit` lays all of it out at every change.
const EDITABLE: usize = 256 << 10;
const TEXT_VIEW: Vec2 = vec2(560.0, 420.0);
/// The largest a picture is shown, and the most pixels a side that are loaded for it.
const PICTURE: Vec2 = vec2(800.0, 600.0);
const PIXELS: u32 = 1024;
/// The widest a form's column of labels gets.
const LABELS: f32 = 160.0;
/// The height of a list in a form: its filter, a header and about four rows.
const LIST: f32 = 160.0;

/// The view of the kinds built here.
pub fn view(kind: &Kind) -> Option<Box<dyn View>> {
    Some(match kind {
        Kind::Calendar { text, year, month, day } => Box::new(CalendarView::new(text, (*year, *month, *day))),
        // `palette` changes nothing: the one picker has both the field of colours and the numbers.
        Kind::Color { rgba, alpha, .. } => Box::new(ColorView::new(*rgba, *alpha)),
        Kind::TextView { prompt, text, editable, checkbox, auto_scroll, wrap, font_size, entry } => Box::new(TextViewState {
            prompt: spans(prompt),
            auto_scroll: *auto_scroll,
            wrap: *wrap,
            font_size: *font_size,
            ..TextViewState::new(text, *editable || *entry, checkbox.clone())
        }),
        Kind::Picture { path, text, entry } => Box::new(PictureView::new(path.clone(), text.as_ref(), *entry)),
        Kind::Progress { text, percent, pulsate, auto_close, time_remaining } => {
            Box::new(ProgressView::new(text, *percent, *pulsate, *auto_close, *time_remaining))
        }
        Kind::Form { text, fields } => Box::new(FormView::new(text, fields)),
        _ => return None,
    })
}

fn today() -> (i32, u32, u32) {
    let now = chrono::Local::now();
    (now.year(), now.month(), now.day())
}

fn date_value((year, month, day): (i32, u32, u32)) -> Value {
    Value::Date { year, month, day }
}

struct CalendarView {
    text: Vec<markup::Span>,
    date: (i32, u32, u32),
}

impl CalendarView {
    fn new(text: &Text, date: (i32, u32, u32)) -> CalendarView {
        let date = if calendar::valid(date.0, date.1, date.2) { date } else { today() };
        CalendarView { text: spans(text), date }
    }
}

impl View for CalendarView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        prompt(ui, &self.text);
        ui.vertical_centered(|ui| accept(calendar::show(ui, &mut self.date, today()))).inner
    }

    fn value(&self) -> Value {
        date_value(self.date)
    }
}

struct ColorView {
    /// Not a `Color32`: that loses colour as the alpha falls.
    color: egui::ecolor::Hsva,
    alpha: bool,
}

impl ColorView {
    fn new([r, g, b, a]: [u8; 4], alpha: bool) -> ColorView {
        // `from_srgba_unmultiplied` loses colour in the same way.
        let mut color = egui::ecolor::Hsva::from_srgb([r, g, b]);
        color.a = if alpha { f32::from(a) / 255.0 } else { 1.0 };
        ColorView { color, alpha }
    }
}

impl View for ColorView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        use egui::color_picker::{Alpha, color_picker_hsva_2d};
        ui.spacing_mut().slider_width = PICKER;
        let alpha = if self.alpha { Alpha::OnlyBlend } else { Alpha::Opaque };
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(KNOB, 0)).show(ui, |ui| color_picker_hsva_2d(ui, &mut self.color, alpha));
        Event::None
    }

    fn value(&self) -> Value {
        Value::Color(self.color.to_srgba_unmultiplied())
    }
}

struct TextViewState {
    prompt: Vec<markup::Span>,
    lines: Lines,
    editable: bool,
    /// Was given too much text to edit. Not for what the user puts in: he could not undo it.
    too_long: bool,
    /// A box that must be ticked before OK can be pressed.
    checkbox: Option<String>,
    ticked: bool,
    /// Follows the end as text is added.
    auto_scroll: bool,
    wrap: bool,
    font_size: Option<f32>,
    /// The field has yet to get the focus.
    focus: bool,
}

impl TextViewState {
    fn new(text: &str, editable: bool, checkbox: Option<String>) -> TextViewState {
        TextViewState {
            prompt: Vec::new(),
            lines: Lines::new(text),
            editable,
            too_long: editable && text.len() > EDITABLE,
            checkbox,
            ticked: false,
            auto_scroll: false,
            wrap: true,
            font_size: None,
            focus: true,
        }
    }

    fn edit(&mut self, ui: &mut egui::Ui, font: egui::FontId) {
        let room = ui.available_size();
        let area = egui::ScrollArea::new([!self.wrap, true]).auto_shrink(false).min_scrolled_height(0.0);
        area.stick_to_bottom(self.auto_scroll).show(ui, |ui| {
            let text = &mut self.lines.text;
            let mut width = room.x;
            if !self.wrap {
                let longest = ui.painter().layout_no_wrap(text.clone(), font.clone(), cur().text).size().x;
                width = width.max(longest.ceil() + 2.0);
            }
            let edit = egui::TextEdit::multiline(text).font(font).frame(egui::Frame::NONE);
            let mut out = edit.desired_width(width).min_size(vec2(width, room.y)).show(ui);
            if std::mem::take(&mut self.focus) {
                let response = out.response.response;
                response.request_focus();
                let start = egui::text::CCursorRange::one(egui::text::CCursor::new(0));
                out.state.cursor.set_char_range(Some(start));
                out.state.store(ui.ctx(), response.id);
            }
        });
    }
}

impl View for TextViewState {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        const NOTE: f32 = 12.0;
        // A long prompt must leave room for the text.
        let most = ui.available_height() * 0.4;
        egui::ScrollArea::vertical().id_salt("prompt").max_height(most).show(ui, |ui| prompt(ui, &self.prompt));
        let gap = ui.spacing().item_spacing.y;
        let box_height = if self.checkbox.is_some() { frame::BUTTON_HEIGHT + gap } else { 0.0 };
        let note_height = if self.too_long { ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(NOTE))).ceil() + gap } else { 0.0 };
        let mut font = egui::TextStyle::Monospace.resolve(ui.style());
        if let Some(size) = self.font_size.filter(|s| s.is_finite()) {
            font.size = size.clamp(4.0, 200.0);
        }
        let room = vec2(ui.available_width(), (ui.available_height() - box_height - note_height).max(0.0));
        let (all, _) = ui.allocate_exact_size(room, egui::Sense::hover());
        let line = egui::Stroke::new(1.0, if self.editable && !self.too_long { cur().raised } else { cur().surface });
        ui.painter().rect(all, 4.0, cur().surface, line, egui::StrokeKind::Inside);
        let inside = egui::UiBuilder::new().max_rect(all.shrink(PAD));
        let enter = ui.scope_builder(inside, |ui| {
            ui.spacing_mut().scroll.fade.strength = 0.0; // it is drawn in the window's colour
            if self.editable && !self.too_long {
                self.edit(ui, font);
                return false; // there it starts a line
            }
            self.lines.show(ui, &font, self.wrap, self.auto_scroll)
        });
        if self.too_long {
            ui.label(RichText::new("Too long to edit here").size(NOTE).color(cur().dim));
        }
        if let Some(label) = &self.checkbox {
            ui.horizontal(|ui| {
                ui.set_min_height(frame::BUTTON_HEIGHT);
                frame::outline(ui);
                ui.checkbox(&mut self.ticked, label);
            });
        }
        accept(enter.inner)
    }

    fn value(&self) -> Value {
        if self.editable { Value::Text(self.lines.text.clone()) } else { Value::None }
    }

    fn update(&mut self, u: Update) -> Event {
        if let Update::Append(text) = u {
            // An editable text is the answer: none of it may go.
            self.lines.append(&text, (!self.editable).then_some(MOST));
            self.too_long |= self.editable && self.lines.text.len() > EDITABLE;
        }
        Event::None
    }

    fn enabled(&self, how: &How) -> bool {
        *how != How::Ok || self.checkbox.is_none() || self.ticked
    }

    fn resizable(&self) -> bool {
        true
    }

    fn default_size(&self) -> Option<Vec2> {
        Some(TEXT_VIEW)
    }
}

enum Picture {
    /// Its size is known before it is loaded.
    Loading(Vec2, Receiver<Result<egui::ColorImage, String>>),
    Shown(TextureHandle),
    Failed(String),
}

struct PictureView {
    path: PathBuf,
    /// None until the first frame.
    picture: Option<Picture>,
    text: Vec<markup::Span>,
    entry: Option<EntryView>,
}

impl PictureView {
    fn new(path: PathBuf, text: Option<&Text>, entry: bool) -> PictureView {
        let entry = entry.then(|| EntryView::new(&Text::default(), "", false, &[], false, None));
        PictureView { path, picture: None, text: text.map(spans).unwrap_or_default(), entry }
    }

    fn load(&self, ctx: &egui::Context) -> Picture {
        let size = match picture::size(&self.path, PIXELS) {
            Ok(size) => size.into(),
            Err(e) => return Picture::Failed(e),
        };
        let (tx, rx) = channel();
        if !measuring(ctx) {
            let (path, ctx) = (self.path.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(picture::load(&path, PIXELS));
                ctx.request_repaint();
            });
        }
        Picture::Loading(size, rx)
    }
}

impl View for PictureView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        if self.picture.is_none() {
            self.picture = Some(self.load(ui.ctx()));
        }
        if let Some(Picture::Loading(_, rx)) = &self.picture {
            match rx.try_recv() {
                Ok(Ok(image)) => self.picture = Some(Picture::Shown(ui.ctx().load_texture("picture", image, egui::TextureOptions::LINEAR))),
                Ok(Err(e)) => self.picture = Some(Picture::Failed(e)),
                Err(TryRecvError::Disconnected) if !measuring(ui.ctx()) => {
                    self.picture = Some(Picture::Failed(format!("{}: cannot be read", self.path.display())));
                }
                Err(_) => {}
            }
        }
        let most = vec2(PICTURE.x.min(ui.available_width()), PICTURE.y);
        let fit = |size: Vec2| size * (most / size.max(Vec2::splat(1.0))).min_elem().min(1.0);
        ui.vertical_centered(|ui| match &self.picture {
            Some(Picture::Shown(texture)) => {
                let name = self.path.file_name().unwrap_or_default().to_string_lossy();
                ui.add(egui::Image::new(texture).fit_to_exact_size(fit(texture.resolution_vec2())).alt_text(name));
            }
            Some(Picture::Loading(size, _)) => {
                ui.allocate_space(fit(*size));
            }
            Some(Picture::Failed(e)) => {
                if ui.is_sizing_pass() {
                    ui.set_max_width(TEXT);
                }
                ui.add(egui::Label::new(RichText::new(e).color(cur().error)).wrap());
            }
            None => {}
        });
        prompt(ui, &self.text);
        self.entry.as_mut().map_or(Event::None, |entry| entry.ui(ui))
    }

    fn value(&self) -> Value {
        self.entry.as_ref().map_or(Value::None, View::value)
    }
}

struct ProgressView {
    text: Vec<markup::Span>,
    /// 0-100.
    percent: f32,
    pulsate: bool,
    auto_close: bool,
    time_remaining: bool,
    started: Instant,
    /// Seconds, as of the last percentage; None at 0 and at 100.
    left: Option<u64>,
    /// There is nothing left to cancel.
    done: bool,
}

impl ProgressView {
    fn new(text: &Text, percent: f32, pulsate: bool, auto_close: bool, time_remaining: bool) -> ProgressView {
        let percent = if percent.is_nan() { 0.0 } else { percent.clamp(0.0, 100.0) };
        ProgressView { text: spans(text), percent, pulsate, auto_close, time_remaining, started: Instant::now(), left: None, done: false }
    }

    fn end(&self) -> Event {
        if self.auto_close && self.percent >= 100.0 { Event::Answer(How::Ok) } else { Event::None }
    }

    /// What is under the bar.
    fn status(&self) -> String {
        let percent = format!("{} %", self.percent as u32);
        match self.left {
            _ if self.pulsate => String::new(),
            Some(left) if self.time_remaining => format!("{percent} · about {} left", clock(left)),
            _ => percent,
        }
    }
}

/// Seconds left at `percent` after `elapsed` seconds.
fn remaining(elapsed: f64, percent: f32) -> Option<u64> {
    let p = f64::from(percent);
    (p > 0.0 && p < 100.0).then(|| (elapsed * (100.0 - p) / p) as u64)
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

impl View for ProgressView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        prompt(ui, &self.text);
        ui.scope(|ui| {
            ui.set_max_width(field_width(ui));
            progress::bar(ui, (!self.pulsate).then_some(self.percent / 100.0));
        });
        ui.label(RichText::new(self.status()).size(12.0).color(cur().dim));
        self.end()
    }

    fn value(&self) -> Value {
        Value::None
    }

    fn update(&mut self, u: Update) -> Event {
        match u {
            Update::Percent(p) if !p.is_nan() => {
                self.percent = p.clamp(0.0, 100.0);
                self.left = remaining(self.started.elapsed().as_secs_f64(), self.percent);
            }
            Update::Label(text) => self.text = spans(&text),
            Update::Pulsate(on) => self.pulsate = on,
            Update::Done => {
                self.percent = 100.0;
                self.pulsate = false;
                self.left = None;
                self.done = true;
            }
            _ => {}
        }
        self.end()
    }

    fn enabled(&self, how: &How) -> bool {
        match how {
            How::Ok => self.percent >= 100.0,
            How::Cancel => !self.done,
            _ => true,
        }
    }
}

enum Input {
    /// Also a combo whose text can be typed.
    Entry(EntryView),
    Combo(EntryView),
    Multiline { text: String, focus: bool },
    Calendar((i32, u32, u32)),
    List(list::List),
    Checkbox(bool),
}

struct FormView {
    text: Vec<markup::Span>,
    fields: Vec<(String, Input)>,
}

impl FormView {
    fn new(text: &Text, fields: &[Field]) -> FormView {
        let entry = |value: &str, hide, values: &[String], free| {
            let mut entry = EntryView::new(&Text::default(), value, hide, values, free, None);
            entry.focus = false;
            entry
        };
        let input = |field: &Field| match field {
            Field::Entry { label, value } => (label.clone(), Input::Entry(entry(value, false, &[], false))),
            Field::Password { label } => (label.clone(), Input::Entry(entry("", true, &[], false))),
            Field::Multiline { label } => (label.clone(), Input::Multiline { text: String::new(), focus: false }),
            Field::Calendar { label } => (label.clone(), Input::Calendar(today())),
            Field::Combo { label, values, value, free } => {
                let combo = entry(value.as_deref().unwrap_or_default(), false, values, *free);
                (label.clone(), if *free { Input::Entry(combo) } else { Input::Combo(combo) })
            }
            Field::List { label, columns, rows, show_header, preselect } => {
                let mut list = list::List::new(columns.clone(), rows.clone(), list::Select::One, Vec::new()).header(*show_header);
                if let Some(row) = preselect {
                    list.select_row(*row);
                }
                (label.clone(), Input::List(list))
            }
            Field::Checkbox { label } => (label.clone(), Input::Checkbox(false)),
        };
        let mut fields: Vec<_> = fields.iter().map(input).collect();
        // Typing goes to the first field that takes text.
        let focus = fields.iter_mut().find_map(|(_, input)| match input {
            Input::Entry(entry) => Some(&mut entry.focus),
            Input::Multiline { focus, .. } => Some(focus),
            _ => None,
        });
        if let Some(focus) = focus {
            *focus = true;
        }
        FormView { text: spans(text), fields }
    }
}

/// What a field did, and the height it needs below it for what it has opened.
fn input(ui: &mut egui::Ui, input: &mut Input, label: egui::Id) -> (Event, f32) {
    let width = field_width(ui);
    match input {
        Input::Entry(entry) => {
            entry.label = Some(label);
            (entry.show(ui), entry.below)
        }
        Input::Combo(combo) => {
            combo.label = Some(label);
            combo.combo(ui, width);
            (Event::None, combo.below)
        }
        Input::Multiline { text, focus } => {
            let line = ui.text_style_height(&egui::TextStyle::Body);
            let area = egui::ScrollArea::vertical().max_height(3.0 * line + 10.0).min_scrolled_height(0.0);
            area.show(ui, |ui| {
                frame::outline(ui);
                let edit = egui::TextEdit::multiline(text).desired_rows(3).margin(vec2(8.0, 5.0)).desired_width(width);
                let response = ui.add(edit).labelled_by(label);
                if std::mem::take(focus) {
                    response.request_focus();
                }
            });
            (Event::None, 0.0)
        }
        Input::Calendar(date) => (Event::None, date_button(ui, date, label)),
        Input::List(list) => {
            let chosen = ui.allocate_ui(vec2(width, LIST), |ui| list.show(ui) || list.entered()).inner;
            (accept(chosen), 0.0)
        }
        Input::Checkbox(on) => {
            ui.spacing_mut().interact_size.y = frame::BUTTON_HEIGHT;
            frame::outline(ui);
            ui.checkbox(on, "").labelled_by(label);
            (Event::None, 0.0)
        }
    }
}

/// A button with the date, and the month grid while it is open. The height the grid needs.
fn date_button(ui: &mut egui::Ui, date: &mut (i32, u32, u32), label: egui::Id) -> f32 {
    let button = ui.add(egui::Button::new(calendar::long(*date)).min_size(vec2(0.0, frame::BUTTON_HEIGHT))).labelled_by(label);
    let popup = egui::Popup::from_toggle_button_response(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let id = popup.get_id();
    if button.clicked() && !popup.is_open() {
        // The grid takes the focus only if no widget has it.
        ui.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
    }
    let Some(grid) = popup.show(|ui| calendar::show(ui, date, today())) else { return 0.0 };
    if grid.inner {
        egui::Popup::close_id(ui.ctx(), id);
    }
    if grid.inner || ui.input(|i| i.key_pressed(Key::Escape)) {
        button.request_focus();
    }
    grid.response.rect.height() + 8.0
}

impl View for FormView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        prompt(ui, &self.text);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = |label: &String| ui.painter().layout_no_wrap(label.clone(), font.clone(), cur().text).size().x;
        let labels = self.fields.iter().map(|(label, _)| width(label)).fold(0.0, f32::max).ceil().min(LABELS);
        let mut event = Event::None;
        let mut bottom = f32::NEG_INFINITY;
        for (i, (label, field)) in self.fields.iter_mut().enumerate() {
            let row = ui.push_id(i, |ui| {
                ui.horizontal_top(|ui| {
                    let label = ui.vertical(|ui| {
                        ui.set_width(labels);
                        // Level with a field's text.
                        ui.add_space((frame::BUTTON_HEIGHT - ui.text_style_height(&egui::TextStyle::Body)) / 2.0);
                        ui.add(egui::Label::new(label.as_str()).wrap()).id
                    });
                    ui.vertical(|ui| input(ui, field, label.inner)).inner
                })
            });
            let (did, below) = row.inner.inner;
            if !matches!(did, Event::None) {
                event = did;
            }
            bottom = bottom.max(row.response.rect.bottom() + below);
        }
        // The window follows its content: this makes it tall enough for an open list or grid.
        let missing = bottom - ui.min_rect().bottom();
        if missing > 0.0 {
            ui.add_space(missing);
        }
        event
    }

    fn value(&self) -> Value {
        let value = |(_, input): &(String, Input)| match input {
            Input::Entry(entry) => entry.value(),
            Input::Combo(combo) => match combo.value() {
                Value::Text(s) if s.is_empty() => Value::Text(" ".into()),
                chosen => chosen,
            },
            Input::Multiline { text, .. } => Value::Text(text.clone()),
            Input::Calendar(date) => date_value(*date),
            Input::List(list) => Value::Rows(list.chosen().into_iter().map(|i| list.given(i).to_vec()).collect()),
            Input::Checkbox(on) => Value::Text(on.to_string()),
        };
        Value::Fields(self.fields.iter().map(value).collect())
    }

    fn wants_escape(&self) -> bool {
        self.fields.iter().any(|(_, input)| matches!(input, Input::List(list) if list.wants_escape()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_enables_ok_only_at_the_end() {
        let mut p = ProgressView::new(&Text::default(), 0.0, false, false, false);
        assert!(!p.enabled(&How::Ok));
        p.update(Update::Percent(100.0)); assert!(p.enabled(&How::Ok));
        let mut q = ProgressView::new(&Text::default(), 10.0, true, false, false);
        assert!(q.enabled(&How::Cancel));
        q.update(Update::Done); assert!(q.enabled(&How::Ok));
        assert!(!q.enabled(&How::Cancel) && q.enabled(&How::Extra(0)));
    }
    #[test]
    fn text_view_checkbox_gates_ok() {
        let mut t = TextViewState::new("x", false, Some("I agree".into()));
        assert!(!t.enabled(&How::Ok)); t.ticked = true; assert!(t.enabled(&How::Ok));
        assert_eq!(t.value(), Value::None);
    }
    #[test]
    fn form_values_in_order() {
        let f = FormView::new(&Text::default(), &[Field::Entry { label: "a".into(), value: "x".into() }, Field::Checkbox { label: "c".into() },
            Field::Combo { label: "k".into(), values: vec![], value: None, free: false }]);
        assert_eq!(f.value(), Value::Fields(vec![Value::Text("x".into()), Value::Text("false".into()), Value::Text(" ".into())]));
    }

    #[test]
    fn progress_with_auto_close_ends_by_itself() {
        let ended = |e| matches!(e, Event::Answer(How::Ok));
        let new = |auto_close| ProgressView::new(&Text::default(), 0.0, true, auto_close, false);
        assert!(!ended(new(true).update(Update::Percent(99.9))));
        assert!(ended(new(true).update(Update::Percent(1e9))));
        assert!(ended(new(true).update(Update::Done)));
        assert!(!ended(new(false).update(Update::Done)));
    }

    #[test]
    fn progress_status() {
        let mut p = ProgressView::new(&Text::default(), f32::NAN, false, false, true);
        assert_eq!(p.status(), "0 %");
        p.update(Update::Percent(99.9));
        assert_eq!(p.status(), "99 % · about 0:00:00 left");
        p.update(Update::Percent(f32::NAN));
        p.update(Update::Pulsate(true));
        assert_eq!(p.status(), "");
        p.update(Update::Pulsate(false));
        assert_eq!(p.status(), "99 % · about 0:00:00 left");
        p.update(Update::Done);
        assert_eq!(p.status(), "100 %");
        assert_eq!((remaining(60.0, 0.0), remaining(60.0, 100.0)), (None, None));
        assert_eq!(remaining(3600.0, 50.0).map(clock), Some("1:00:00".into()));
        assert!(remaining(1e9, f32::MIN_POSITIVE).is_some());
    }

    #[test]
    fn text_view_values() {
        let mut t = TextViewState::new("a", true, None);
        t.update(Update::Append("b\n".into()));
        assert_eq!(t.value(), Value::Text("ab\n".into()));
        assert!(t.enabled(&How::Ok));
    }

    #[test]
    fn a_text_too_long_to_edit_is_answered_unchanged() {
        let long = "word \n".repeat(EDITABLE / 6 + 1);
        let mut t = TextViewState::new(&long, true, None);
        assert!(t.too_long);
        let mut output = egui::Context::default().run_ui(Default::default(), |ui| {
            t.ui(ui);
        });
        output.textures_delta.clear();
        assert_eq!(t.value(), Value::Text(long.clone()));
        // The same when it grows too long while the window is open.
        let mut t = TextViewState::new("", true, None);
        assert!(!t.too_long);
        t.update(Update::Append(long.clone()));
        assert!(t.too_long);
        assert_eq!(t.value(), Value::Text(long));
        assert!(!TextViewState::new("short", false, None).too_long);
    }

    #[test]
    fn a_colour_nobody_touched_is_answered_as_given() {
        let ctx = egui::Context::default();
        for i in 0..=255u8 {
            let rgba = [i, i.wrapping_mul(7), i.wrapping_mul(31), if i % 2 == 0 { 255 } else { i }];
            for (alpha, want) in [(true, rgba), (false, [rgba[0], rgba[1], rgba[2], 255])] {
                let mut view = ColorView::new(rgba, alpha);
                assert_eq!(view.value(), Value::Color(want));
                for _ in 0..3 {
                    let mut output = ctx.run_ui(Default::default(), |ui| {
                        view.ui(ui);
                    });
                    output.textures_delta.clear(); // epaint insists they are handled
                }
                assert_eq!(view.value(), Value::Color(want));
            }
        }
    }

    #[test]
    fn an_impossible_date_becomes_today() {
        assert_eq!(CalendarView::new(&Text::default(), (2024, 2, 29)).value(), date_value((2024, 2, 29)));
        assert!([(2026, 2, 29), (0, 0, 0)].iter().all(|d| CalendarView::new(&Text::default(), *d).date == today()));
    }

    #[test]
    fn form_lists_and_dates() {
        let mut f = FormView::new(&Text::default(), &[
            Field::List { label: "l".into(), columns: vec!["a".into(), "b".into()], rows: vec![vec!["1".into(), "2".into()]], show_header: false, preselect: None },
            Field::Calendar { label: "d".into() },
            Field::Combo { label: "k".into(), values: vec!["x".into()], value: Some("x".into()), free: false },
        ]);
        assert!(matches!(f.value(), Value::Fields(v) if v[0] == Value::Rows(vec![]) && matches!(v[1], Value::Date { .. }) && v[2] == Value::Text("x".into())));
        let Input::List(list) = &mut f.fields[0].1 else { panic!() };
        list.select_row(0);
        assert!(matches!(f.value(), Value::Fields(v) if v[0] == Value::Rows(vec![vec!["1".into(), "2".into()]])));
        let Input::List(list) = &mut f.fields[0].1 else { panic!() };
        list.push(vec!["3".into()], false);
        list.select_row(1);
        assert!(matches!(f.value(), Value::Fields(v) if v[0] == Value::Rows(vec![vec!["3".into()]])));
    }

    #[test]
    fn a_forms_list_starts_with_the_preselected_row() {
        let value = |rows: &[&str], preselect| {
            let rows = rows.iter().map(|cell| vec![cell.to_string()]).collect();
            FormView::new(&Text::default(), &[Field::List { label: "l".into(), columns: vec!["a".into()], rows, show_header: false, preselect }]).value()
        };
        assert_eq!(value(&["x", "y"], None), Value::Fields(vec![Value::Rows(vec![])]));
        assert_eq!(value(&["x", "y"], Some(0)), Value::Fields(vec![Value::Rows(vec![vec!["x".into()]])]));
        assert_eq!(value(&[], Some(0)), Value::Fields(vec![Value::Rows(vec![])]));
    }

    /// Opened with the keyboard, the grid gets the keys, although a list wants the focus too.
    #[test]
    fn a_forms_calendar_takes_the_arrow_keys() {
        let mut f = FormView::new(&Text::default(), &[
            Field::Calendar { label: "d".into() },
            Field::List { label: "l".into(), columns: vec!["a".into()], rows: vec![], show_header: false, preselect: None },
        ]);
        f.fields[0].1 = Input::Calendar((2026, 12, 28));
        let ctx = egui::Context::default();
        let mut frame = |key: Option<Key>, modifiers| {
            let event = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 600.0));
            let input = egui::RawInput { screen_rect: Some(screen), events: key.map(event).into_iter().collect(), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                f.ui(ui);
            });
            output.textures_delta.clear();
            let Input::Calendar(date) = f.fields[0].1 else { panic!() };
            (date, egui::Popup::is_any_open(&ctx))
        };
        let none = egui::Modifiers::NONE;
        frame(None, none);
        frame(None, none);
        frame(Some(Key::Tab), egui::Modifiers::SHIFT); // from the list to the button
        frame(None, none);
        assert_eq!(frame(Some(Key::Enter), none), ((2026, 12, 28), true));
        frame(None, none);
        frame(None, none);
        assert_eq!(frame(Some(Key::ArrowDown), none), ((2027, 1, 4), true));
        frame(Some(Key::Enter), none);
        assert_eq!(frame(None, none), ((2027, 1, 4), false));
    }
}
