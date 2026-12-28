//! The message, entry, password and scale dialogs.

use super::{Event, View};
use crate::request::{How, Icon, Kind, Number, Text, Value};
use eframe::egui::{self, Key, TextureHandle, vec2};
use rustop_common::dialog::{frame, markup, picture};
use rustop_common::{cur, icons};
use std::path::Path;

const ICON: f32 = 36.0;
/// The widest a wrapped text makes the window by itself, about 50 letters.
pub(super) const TEXT: f32 = 420.0;
const FIELD: f32 = 320.0;
/// The column of the password dialog's labels.
const LABEL: f32 = 76.0;
const DETAILS: f32 = 200.0;

/// The view of the kinds built here.
pub fn view(kind: &Kind) -> Option<Box<dyn View>> {
    Some(match kind {
        Kind::Message { icon, text, details, wrap, dont_again } => Box::new(MessageView::new(icon, text, details.as_deref(), *wrap, *dont_again)),
        Kind::Entry { text, value, hide, choices, free, number } => Box::new(EntryView::new(text, value, *hide, choices, *free, number.clone())),
        Kind::Password { text, username, verify } => Box::new(PasswordView::new(text, *username, *verify)),
        Kind::Scale { text, value, min, max, step, hide_value } => Box::new(ScaleView::new(text, *value, (*min, *max), *step, *hide_value)),
        _ => return None,
    })
}

pub(super) fn spans(text: &Text) -> Vec<markup::Span> {
    markup::spans(&text.s, text.markup)
}

fn text_size(ui: &egui::Ui) -> f32 {
    egui::TextStyle::Body.resolve(ui.style()).size
}

fn text(ui: &mut egui::Ui, spans: &[markup::Span], wrap: bool) {
    let size = text_size(ui);
    let show = |ui: &mut egui::Ui| {
        if wrap && ui.is_sizing_pass() {
            ui.set_max_width(TEXT);
        }
        markup::label(ui, spans, size, wrap);
    };
    if wrap {
        ui.vertical(show);
    } else {
        // The window has a largest width; the rest of a longer line is scrolled to.
        egui::ScrollArea::horizontal().show(ui, show);
    }
}

/// The text above a field, if any.
pub(super) fn prompt(ui: &mut egui::Ui, spans: &[markup::Span]) {
    if spans.iter().any(|s| !s.text.is_empty()) {
        text(ui, spans, true);
        ui.add_space(4.0);
    }
}

/// The width a field fills: all there is, but `FIELD` while the window's own width is measured.
pub(super) fn field_width(ui: &egui::Ui) -> f32 {
    if ui.is_sizing_pass() { FIELD } else { ui.available_width() }
}

/// A text field `width` wide; `focus` gives it the focus with its text selected. True on Enter.
fn field(ui: &mut egui::Ui, value: &mut String, hide: bool, width: f32, focus: bool, label: Option<egui::Id>) -> bool {
    frame::outline(ui);
    let edit = egui::TextEdit::singleline(value).password(hide).margin(vec2(8.0, 5.0)).desired_width(width);
    let mut out = edit.show(ui);
    let mut response = out.response.response;
    if let Some(label) = label {
        response = response.labelled_by(label);
    }
    if focus {
        response.request_focus();
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(value.chars().count()));
        out.state.cursor.set_char_range(Some(all));
        out.state.store(ui.ctx(), response.id);
    }
    entered(ui, &response)
}

/// Enter was pressed in the field. It keeps the focus: the default button may be disabled.
fn entered(ui: &egui::Ui, response: &egui::Response) -> bool {
    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if enter {
        response.request_focus();
    }
    enter
}

/// Whether the arrow keys stay with a widget that has the focus. Consuming them is not enough:
/// egui has moved the focus before anything is drawn.
fn lock_arrows(ui: &egui::Ui, id: egui::Id, lock: bool) {
    let filter = egui::EventFilter { horizontal_arrows: lock, vertical_arrows: lock, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
}

pub(super) fn accept(yes: bool) -> Event {
    if yes { Event::Accept } else { Event::None }
}

struct MessageView {
    icon: Icon,
    /// `Icon::Named`'s, None until the first frame; Some(None) if there is no such picture.
    picture: Option<Option<TextureHandle>>,
    text: Vec<markup::Span>,
    wrap: bool,
    details: Option<String>,
    details_open: bool,
    /// The "Do not ask again" box, if there is one.
    dont_again: Option<bool>,
}

impl MessageView {
    fn new(icon: &Icon, text: &Text, details: Option<&str>, wrap: bool, dont_again: bool) -> MessageView {
        MessageView {
            icon: icon.clone(),
            picture: None,
            text: spans(text),
            wrap,
            details: details.map(str::to_owned),
            details_open: false,
            dont_again: dont_again.then_some(false),
        }
    }

    /// False if there is none.
    fn icon(&mut self, ui: &mut egui::Ui) -> bool {
        let icon = match &self.icon {
            Icon::None => return false,
            Icon::Info => frame::Icon::Info,
            Icon::Warning => frame::Icon::Warning,
            Icon::Error => frame::Icon::Error,
            Icon::Question => frame::Icon::Question,
            Icon::Password => frame::Icon::Password,
            Icon::Named(name) => {
                let picture = self.picture.get_or_insert_with(|| icon_texture(ui.ctx(), name));
                if let Some(picture) = picture {
                    let (rect, _) = ui.allocate_exact_size(vec2(ICON, ICON), egui::Sense::hover());
                    let size = picture.resolution_vec2();
                    let size = size * (ICON / size.max_elem());
                    egui::Image::new(&*picture).paint_at(ui, egui::Rect::from_center_size(rect.center(), size));
                }
                return picture.is_some();
            }
        };
        frame::icon(ui, icon, ICON);
        true
    }
}

fn icon_texture(ctx: &egui::Context, name: &str) -> Option<TextureHandle> {
    let size = (ICON * ctx.pixels_per_point()).ceil() as u32;
    let path = Path::new(name);
    let file = if path.is_file() { path.into() } else { icons::find_icon(name, &icons::icon_roots(), &["breeze", "hicolor"], size)? };
    Some(ctx.load_texture("icon", picture::load(&file, size).ok()?, egui::TextureOptions::LINEAR))
}

impl View for MessageView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let has_icon = self.icon(ui);
            ui.vertical(|ui| {
                if has_icon {
                    // A line or two stand level with the icon's middle.
                    let width = if self.wrap { ui.available_width() } else { f32::INFINITY };
                    let height = ui.painter().layout_job(markup::job(&self.text, text_size(ui), cur().text, width)).size().y;
                    ui.add_space(((ICON - height) / 2.0).max(0.0));
                }
                text(ui, &self.text, self.wrap);
                let Some(details) = &self.details else { return };
                ui.add_space(4.0);
                if ui.add(egui::Button::new("Details").selected(self.details_open)).clicked() {
                    self.details_open = !self.details_open;
                }
                if self.details_open {
                    egui::Frame::new().fill(cur().surface).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(DETAILS).auto_shrink([false, true]).show(ui, |ui| {
                            ui.add(egui::Label::new(details).wrap().selectable(true));
                        });
                    });
                }
            });
        });
        if let Some(on) = &mut self.dont_again {
            ui.add_space(4.0);
            frame::outline(ui);
            ui.checkbox(on, "Do not ask again");
        }
        Event::None
    }

    fn value(&self) -> Value {
        Value::None
    }

    fn dont_again(&self) -> bool {
        self.dont_again == Some(true)
    }
}

pub(super) struct EntryView {
    text: Vec<markup::Span>,
    /// The widget with the field's name, in a form.
    pub label: Option<egui::Id>,
    value: String,
    hide: bool,
    choices: Vec<String>,
    /// With choices: another text can be typed too.
    free: bool,
    number: Option<Number>,
    pub focus: bool,
    /// The height an open list had to fit in, in the last frame.
    room: f32,
    /// The height an open list needs below the field.
    pub below: f32,
}

impl EntryView {
    pub fn new(text: &Text, value: &str, hide: bool, choices: &[String], free: bool, number: Option<Number>) -> EntryView {
        let known = choices.is_empty() || free || choices.iter().any(|c| c == value);
        EntryView {
            text: spans(text),
            label: None,
            value: if known { value.into() } else { String::new() },
            hide,
            choices: choices.to_vec(),
            free,
            number,
            focus: true,
            room: 0.0,
            below: 0.0,
        }
    }

    /// The list of choices, with the one chosen in the button unless there is a field for it.
    pub fn combo(&mut self, ui: &mut egui::Ui, width: f32) {
        let shown = if self.free { "" } else { &self.value };
        // A popup can't leave the window.
        let room = ui.ctx().content_rect().height() - 24.0;
        if room != std::mem::replace(&mut self.room, room) {
            // An open list keeps the size it opened with; this has it measured again.
            ui.ctx().memory_mut(|m| m.reset_areas());
        }
        ui.spacing_mut().interact_size.y = frame::BUTTON_HEIGHT;
        let combo = egui::ComboBox::from_id_salt("choices").width(width).height(room.min(200.0)).truncate().selected_text(shown);
        let list = combo.show_ui(ui, |ui| {
            for choice in &self.choices {
                if ui.selectable_label(*choice == self.value, choice).clicked() {
                    self.value.clone_from(choice);
                    self.focus = true;
                    ui.close(); // chosen with Enter it stays open otherwise
                }
            }
            ui.min_rect().height()
        });
        if let Some(label) = self.label {
            list.response.clone().labelled_by(label);
        }
        // An open list needs them to move through it.
        lock_arrows(ui, list.response.id, list.inner.is_none());
        if list.inner.is_none() && list.response.has_focus() {
            let presses = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key));
            let (up, down) = (presses(Key::ArrowUp), presses(Key::ArrowDown));
            if up + down > 0 && !self.choices.is_empty() {
                let now = self.choices.iter().position(|c| *c == self.value);
                let next = now.map_or(0, |i| (i + down).saturating_sub(up).min(self.choices.len() - 1));
                self.value.clone_from(&self.choices[next]);
            }
        }
        self.below = list.inner.map_or(0.0, |height| height.min(200.0) + 16.0); // and its frame
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Event {
        prompt(ui, &self.text);
        let width = field_width(ui);
        let focus = std::mem::take(&mut self.focus);
        if let Some(number) = &mut self.number {
            let drag = match number {
                Number::Int(n) => egui::DragValue::new(n).speed(1.0), // else the arrow keys round back
                Number::Float(x) => egui::DragValue::new(x).fixed_decimals(2).speed(0.01),
            };
            frame::outline(ui);
            if focus {
                // Before it is drawn: only then does it select its text.
                let id = ui.next_auto_id();
                ui.memory_mut(|m| m.request_focus(id));
            }
            let response = ui.add(drag.min_size(vec2(width, frame::BUTTON_HEIGHT)));
            return accept(entered(ui, &response));
        }
        if self.choices.is_empty() {
            return accept(field(ui, &mut self.value, self.hide, width, focus, self.label));
        }
        if !self.free {
            self.combo(ui, width);
            return Event::None;
        }
        ui.horizontal_top(|ui| {
            let button = 36.0;
            let enter = field(ui, &mut self.value, self.hide, width - button - ui.spacing().item_spacing.x, focus, self.label);
            ui.vertical(|ui| self.combo(ui, button));
            accept(enter)
        })
        .inner
    }
}

impl View for EntryView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        let event = self.show(ui);
        // The window follows its content: this makes it tall enough for an open list.
        ui.add_space(self.below);
        event
    }

    fn value(&self) -> Value {
        match &self.number {
            Some(Number::Int(n)) => Value::Number(*n as f64),
            // As shown: a third decimal can be typed.
            Some(Number::Float(x)) => Value::Number(format!("{x:.2}").parse().unwrap_or(*x)),
            None => Value::Text(self.value.clone()),
        }
    }
}

struct PasswordView {
    text: Vec<markup::Span>,
    user: Option<String>,
    pass: String,
    /// The password a second time.
    again: String,
    verify: bool,
    focus: bool,
}

impl PasswordView {
    fn new(text: &Text, username: bool, verify: bool) -> PasswordView {
        PasswordView { text: spans(text), user: username.then(String::new), pass: String::new(), again: String::new(), verify, focus: true }
    }
}

impl View for PasswordView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        prompt(ui, &self.text);
        let mut focus = std::mem::take(&mut self.focus);
        let mut enter = false;
        let mut row = |label: &str, value: &mut String, hide: bool| {
            let width = field_width(ui);
            ui.horizontal(|ui| {
                ui.set_min_height(frame::BUTTON_HEIGHT);
                let column = ui.scope(|ui| {
                    ui.set_min_width(LABEL);
                    ui.label(label).id
                });
                let rest = width - LABEL - ui.spacing().item_spacing.x;
                enter |= field(ui, value, hide, rest, std::mem::take(&mut focus), Some(column.inner));
            });
        };
        if let Some(user) = &mut self.user {
            row("Username", user, false);
        }
        row("Password", &mut self.pass, true);
        if self.verify {
            row("Repeat", &mut self.again, true);
        }
        accept(enter)
    }

    fn value(&self) -> Value {
        match &self.user {
            Some(user) => Value::UserPass { user: user.clone(), pass: self.pass.clone() },
            None => Value::Text(self.pass.clone()),
        }
    }

    fn enabled(&self, how: &How) -> bool {
        *how != How::Ok || !self.verify || self.pass == self.again
    }
}

struct ScaleView {
    text: Vec<markup::Span>,
    value: i64,
    min: i64,
    max: i64,
    step: i64,
    hide_value: bool,
    /// The slider's, known once it is drawn.
    id: Option<egui::Id>,
}

impl ScaleView {
    fn new(text: &Text, value: i64, (a, b): (i64, i64), step: i64, hide_value: bool) -> ScaleView {
        let (min, max) = (a.min(b), a.max(b));
        ScaleView { text: spans(text), value: value.clamp(min, max), min, max, step: step.max(1), hide_value, id: None }
    }

    fn step(&mut self, steps: i64) {
        self.value = self.value.saturating_add(steps.saturating_mul(self.step)).clamp(self.min, self.max);
    }
}

impl View for ScaleView {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event {
        prompt(ui, &self.text);
        let before = self.value;
        // egui's own steps would also round a dragged value to them.
        if self.id.is_some_and(|id| ui.memory(|m| m.has_focus(id))) {
            let presses = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key)) as i64;
            let up = presses(Key::ArrowRight) + presses(Key::ArrowUp);
            let down = presses(Key::ArrowLeft) + presses(Key::ArrowDown);
            self.step(up - down);
        }
        let mut number = 0.0;
        if !self.hide_value {
            let font = ui.style().drag_value_text_style.resolve(ui.style());
            let width = |n: i64| ui.painter().layout_no_wrap(n.to_string(), font.clone(), cur().text).size().x;
            let digits = width(self.min).max(width(self.max)) + 2.0 * ui.spacing().button_padding.x;
            number = digits.max(ui.spacing().interact_size.x) + ui.spacing().item_spacing.x;
        }
        ui.spacing_mut().slider_width = field_width(ui) - number;
        let slider = ui.add(egui::Slider::new(&mut self.value, self.min..=self.max).show_value(!self.hide_value));
        if self.id.is_none() {
            self.id = Some(slider.id);
            slider.request_focus();
        }
        if self.id == Some(slider.id) {
            lock_arrows(ui, slider.id, true);
        }
        // Either has the focus: the slider, or the number beside it.
        if (slider.has_focus() || slider.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
            Event::Accept
        } else if self.value != before {
            Event::Changed
        } else {
            Event::None
        }
    }

    fn value(&self) -> Value {
        Value::Number(self.value as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_needs_a_match_when_verifying() {
        let mut p = PasswordView::new(&Text::default(), false, true);
        p.pass = "a".into();
        p.again = "b".into();
        assert!(!p.enabled(&How::Ok));
        assert!(p.enabled(&How::Cancel));
        p.again = "a".into();
        assert!(p.enabled(&How::Ok));
        assert_eq!(p.value(), Value::Text("a".into()));
    }

    #[test]
    fn entry_values() {
        assert_eq!(EntryView::new(&Text::default(), "x", false, &[], false, None).value(), Value::Text("x".into()));
        assert_eq!(EntryView::new(&Text::default(), "", false, &[], false, Some(Number::Int(4))).value(), Value::Number(4.0));
        assert_eq!(EntryView::new(&Text::default(), "", false, &[], false, Some(Number::Float(1.239))).value(), Value::Number(1.24));
        // A combo that is not free starts on `value` if it is a choice, else on nothing.
        let c = ["a".to_string(), "b".to_string()];
        assert_eq!(EntryView::new(&Text::default(), "b", false, &c, false, None).value(), Value::Text("b".into()));
        assert_eq!(EntryView::new(&Text::default(), "", false, &c, false, None).value(), Value::Text(String::new()));
        assert_eq!(EntryView::new(&Text::default(), "z", false, &c, false, None).value(), Value::Text(String::new()));
        assert_eq!(EntryView::new(&Text::default(), "z", false, &c, true, None).value(), Value::Text("z".into()));
    }

    #[test]
    fn a_scale_steps_within_its_range() {
        let mut s = ScaleView::new(&Text::default(), 7, (10, 0), 5, false);
        assert_eq!(s.value(), Value::Number(7.0));
        s.step(-1);
        assert_eq!(s.value(), Value::Number(2.0));
        s.step(9);
        assert_eq!(s.value(), Value::Number(10.0));
        let mut s = ScaleView::new(&Text::default(), 0, (i64::MIN, i64::MAX), i64::MAX, false);
        s.step(-3);
        assert_eq!(s.value, i64::MIN);
    }

    /// Draws `view` with a button below it, one frame per key, after a frame that gives it the
    /// focus. The ids that have the focus before and after the keys.
    fn press(view: &mut dyn View, keys: &[Key]) -> [Option<egui::Id>; 2] {
        let ctx = egui::Context::default();
        let mut frame = |key: Option<Key>| {
            let event = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 300.0));
            let input = egui::RawInput { screen_rect: Some(screen), events: key.map(event).into_iter().collect(), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                view.ui(ui);
                let _ = ui.button("Cancel");
            });
            output.textures_delta.clear(); // epaint insists they are handled
            ctx.memory(|m| m.focused())
        };
        frame(None);
        if frame(None).is_none() {
            frame(Some(Key::Tab));
        }
        let before = frame(None);
        let after = keys.iter().fold(before, |_, key| frame(Some(*key)));
        [before, after]
    }

    #[test]
    fn arrows_change_the_value_and_keep_the_focus() {
        let c = ["one", "two", "three"].map(String::from);
        let text = Text::default();
        let down = [Key::ArrowDown, Key::ArrowDown];
        let views: [(Box<dyn View>, Value); 3] = [
            (Box::new(ScaleView::new(&text, 30, (0, 100), 7, false)), Value::Number(16.0)),
            (Box::new(EntryView::new(&text, "", false, &[], false, Some(Number::Int(5)))), Value::Number(3.0)),
            (Box::new(EntryView::new(&text, "one", false, &c, false, None)), Value::Text("three".into())),
        ];
        for (mut view, want) in views {
            let [before, after] = press(view.as_mut(), &down);
            assert_eq!(view.value(), want);
            assert!(before.is_some() && before == after, "{want:?}");
        }
        // Up and Down stop at the ends, and from no choice Down takes the first.
        let mut combo = EntryView::new(&text, "", false, &c, false, None);
        press(&mut combo, &[Key::ArrowDown]);
        assert_eq!(combo.value(), Value::Text("one".into()));
        press(&mut combo, &[Key::ArrowUp]);
        assert_eq!(combo.value(), Value::Text("one".into()));
    }
}
