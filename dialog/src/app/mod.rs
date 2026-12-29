//! The window every dialog is drawn in: title, buttons, timeout, Escape, Enter and size. What is
//! between the title and the buttons is a [`View`].

mod files;
mod lines;
mod list;
mod more;
mod simple;

use crate::request::{Answer, Dialog, How, Kind, Update, Value};
use eframe::egui::{self, Rect, Vec2, ViewportCommand, vec2};
use rustop_common::dialog::frame;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const MARGIN: f32 = 12.0;
/// Between the title, the view and the buttons.
const GAP: f32 = 8.0;
const MIN: Vec2 = vec2(280.0, 90.0);
/// The largest a window makes itself; what doesn't fit scrolls.
const MAX: Vec2 = vec2(900.0, 800.0);
/// The largest a caller can make one: a buffer much larger can't be allocated.
const LARGEST: f32 = 8192.0;
/// The updates that can wait for the window; a feeder that is faster waits for it.
const WAITING: usize = 1024;
/// How long one frame takes updates.
const UPDATING: Duration = Duration::from_millis(8);

#[derive(Clone)]
pub struct Feeder {
    tx: SyncSender<Update>,
    ctx: egui::Context,
}

impl Feeder {
    /// Waits while the window has too much to do.
    pub fn send(&self, u: Update) {
        if self.tx.send(u).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// No window behind it.
    #[cfg(test)]
    pub fn for_test() -> (Feeder, Receiver<Update>) {
        let (tx, rx) = sync_channel(WAITING);
        (Feeder { tx, ctx: egui::Context::default() }, rx)
    }
}

type Feed = Box<dyn FnOnce(Feeder) + Send>;
type Changed = Box<dyn FnMut(&Value) + Send>;

#[derive(Default)]
pub struct Hooks {
    /// Run on its own thread once the window exists.
    pub feed: Option<Feed>,
    /// Called when the value changes (zenity --print-partial).
    pub changed: Option<Changed>,
}

/// What is special to one kind of dialog. A view that is not `resizable` is drawn in a scroll area
/// and the window follows its height; it must not fill the height it is offered.
pub trait View {
    fn ui(&mut self, ui: &mut egui::Ui) -> Event;
    fn value(&self) -> Value;
    /// Called before the default button or a click on one ends the dialog with `How::Ok`. False: it
    /// goes on, because there is nothing to accept yet or a question to answer first.
    fn accept(&mut self) -> bool {
        true
    }
    /// Drawn in the room to the left of the buttons.
    fn footer(&mut self, _ui: &mut egui::Ui) {}
    /// Also called while the window is hidden, when `ui` is not.
    fn update(&mut self, _u: Update) -> Event {
        Event::None
    }
    /// Whether the button can be pressed, e.g. OK while a checkbox is unticked.
    fn enabled(&self, _how: &How) -> bool {
        true
    }
    /// The "Do not ask again" box.
    fn dont_again(&self) -> bool {
        false
    }
    /// True: Escape goes to the view first (a typed filter).
    fn wants_escape(&self) -> bool {
        false
    }
    fn resizable(&self) -> bool {
        false
    }
    fn default_size(&self) -> Option<Vec2> {
        None
    }
    /// The least room a `resizable` view opens with, whatever size was asked for.
    fn least(&self) -> Vec2 {
        vec2(200.0, 100.0)
    }
}

pub enum Event {
    None,
    /// Enter in a field, a double click on a row: presses the default button. While a widget has
    /// the focus the window leaves Enter to the view.
    Accept,
    Changed,
    /// Ends the dialog, whatever its buttons.
    Answer(How),
}

fn view(kind: &Kind) -> Box<dyn View> {
    let view = simple::view(kind).or_else(|| list::view(kind)).or_else(|| more::view(kind)).or_else(|| files::view(kind));
    view.expect("each kind has its view")
}

/// What a dialog answers if the user only presses OK.
#[cfg(test)]
pub fn untouched(kind: &Kind) -> Value {
    view(kind).value()
}

/// The Wayland bindings panic on a NUL, which JSON can carry.
fn window_title(title: &str) -> String {
    title.replace('\0', "")
}

/// What a panic said.
fn reason(panic: &(dyn std::any::Any + Send)) -> String {
    let said = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
    said.unwrap_or_else(|| "no window".into())
}

/// Shows the dialog and returns what the user did. Err if no window could be opened.
pub fn run(dialog: Dialog, hooks: Hooks) -> Result<Answer, String> {
    let view = view(&dialog.kind);
    let size = size(&dialog, view.as_ref());
    let title = window_title(&dialog.title);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(&title)
        .with_app_id("me.olenik.rustop-dialog")
        .with_inner_size(size)
        .with_resizable(view.resizable())
        .with_min_inner_size(size.min(MIN));
    if !view.resizable() {
        // Equal limits: sway floats such a window even without a rule.
        viewport = viewport.with_min_inner_size(size).with_max_inner_size(size);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    // None until there is a window.
    let answer = Rc::new(RefCell::new(None));
    let out = answer.clone();
    // Without a window a panic is a reason like any other: the libraries that open one panic when
    // e.g. libwayland-egl.so can't be loaded. The caller reports it, or has the real program answer.
    let loud = Arc::new(AtomicBool::new(false));
    let hook = std::panic::take_hook();
    let heard = loud.clone();
    std::panic::set_hook(Box::new(move |info| {
        if heard.load(Ordering::Relaxed) {
            hook(info);
        }
    }));
    let opened = loud.clone();
    let start = || {
        eframe::run_native(
            &title,
            options,
            Box::new(move |cc| {
                opened.store(true, Ordering::Relaxed);
                *out.borrow_mut() = Some(Answer::default());
                rustop_common::init(&cc.egui_ctx);
                let (tx, rx) = sync_channel(WAITING);
                if let Some(feed) = hooks.feed {
                    let feeder = Feeder { tx, ctx: cc.egui_ctx.clone() };
                    std::thread::spawn(move || feed(feeder));
                }
                let deadline = dialog.timeout.map(|s| Instant::now() + Duration::from_secs(s.into()));
                Ok(Box::new(App { dialog, view, changed: hooks.changed, rx, deadline, size, answered: false, out }))
            }),
        )
    };
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start));
    loud.store(true, Ordering::Relaxed);
    match (answer.take(), done) {
        (Some(_), Err(panic)) => std::panic::resume_unwind(panic),
        (Some(answer), Ok(_)) => Ok(answer),
        (None, Err(panic)) => Err(reason(panic.as_ref())),
        (None, Ok(done)) => Err(done.err().map_or_else(|| "no window".into(), |e| e.to_string())),
    }
}

struct App {
    dialog: Dialog,
    view: Box<dyn View>,
    changed: Option<Changed>,
    rx: Receiver<Update>,
    deadline: Option<Instant>,
    /// The last one asked of the compositor.
    size: Vec2,
    answered: bool,
    out: Rc<RefCell<Option<Answer>>>,
}

impl App {
    /// Ends the dialog; only the first call counts.
    fn answer(&mut self, ctx: &egui::Context, how: How) {
        if !std::mem::replace(&mut self.answered, true) {
            *self.out.borrow_mut() = Some(Answer { how, value: self.view.value(), dont_again: self.view.dont_again() });
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn press(&mut self, ctx: &egui::Context, how: How) {
        if how != How::Ok || self.view.accept() {
            self.answer(ctx, how);
        }
    }

    /// What the default button means, if it can be pressed.
    fn default(&self) -> Option<How> {
        let button = self.dialog.default.and_then(|i| self.dialog.buttons.get(i));
        button.map(|b| b.how.clone()).filter(|how| self.view.enabled(how))
    }
}

/// The keys pressed in a frame, and who else they could be for.
#[derive(Clone, Copy, Default)]
struct Keys {
    enter: bool,
    escape: bool,
    /// A popup is open: the keys are its own.
    popup: bool,
    /// A widget has the focus: Enter is the view's.
    focused: bool,
    /// The view has something to clear or close first.
    view_escapes: bool,
}

#[derive(Debug, PartialEq)]
enum Ending {
    /// A button was pressed: for `How::Ok` the view is asked first.
    Press(How),
    Answer(How),
}

/// How a frame ends the dialog, if it does. `pressed` is the button clicked, or the close button's
/// `How::Closed`; `default` is None if the default button can't be pressed.
fn ending(pressed: Option<How>, event: Event, keys: Keys, closable: bool, default: Option<How>) -> Option<Ending> {
    if let Some(how) = pressed {
        return Some(Ending::Press(how));
    }
    if let Event::Answer(how) = event {
        return Some(Ending::Answer(how));
    }
    if matches!(event, Event::Accept) || keys.enter && !keys.popup && !keys.focused {
        return default.map(Ending::Press);
    }
    (keys.escape && !keys.popup && closable && !keys.view_escapes).then_some(Ending::Answer(How::Closed))
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    // Not the keys: this also runs while the window is hidden, with the last shown frame's input.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.answer(ctx, How::Closed);
        }
        // Not until it is empty: a fast feeder must not keep the window from being drawn.
        let start = Instant::now();
        while let Ok(u) = self.rx.try_recv() {
            match u {
                Update::Buttons(buttons) => self.dialog.buttons = buttons,
                Update::Close(how) => self.answer(ctx, how),
                u => {
                    if let Event::Answer(how) = self.view.update(u) {
                        self.answer(ctx, how);
                    }
                }
            }
            if start.elapsed() > UPDATING {
                ctx.request_repaint();
                break;
            }
        }
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.answer(ctx, How::Timeout);
            } else {
                ctx.request_repaint_after(left);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // As they are before the view is drawn: drawing it can close a popup or clear a filter.
        let key = |k| ctx.input(|i| i.key_pressed(k));
        let keys = Keys {
            enter: key(egui::Key::Enter),
            escape: key(egui::Key::Escape),
            popup: egui::Popup::is_any_open(&ctx),
            focused: ctx.memory(|m| m.focused().is_some()),
            view_escapes: self.view.wants_escape(),
        };

        let drawn = draw(ui, &self.dialog, self.view.as_mut());
        if matches!(drawn.event, Event::Changed)
            && let Some(changed) = &mut self.changed
        {
            changed(&self.view.value());
        }
        match ending(drawn.pressed, drawn.event, keys, self.dialog.closable, self.default()) {
            Some(Ending::Press(how)) => self.press(&ctx, how),
            Some(Ending::Answer(how)) => self.answer(&ctx, how),
            None => {}
        }

        let follows = self.dialog.height.is_none() && !self.view.resizable() && self.view.default_size().is_none();
        let height = drawn.height.clamp(MIN.y, MAX.y);
        if follows && (height - self.size.y).abs() > 1.0 {
            self.size.y = height;
            for command in [ViewportCommand::MinInnerSize, ViewportCommand::MaxInnerSize, ViewportCommand::InnerSize] {
                ctx.send_viewport_cmd(command(self.size));
            }
        }
    }
}

struct Drawn {
    pressed: Option<How>,
    event: Event,
    /// The window's height that would fit the content.
    height: f32,
}

fn draw(ui: &mut egui::Ui, dialog: &Dialog, view: &mut dyn View) -> Drawn {
    let panel = egui::Frame::new().fill(rustop_common::cur().bg).inner_margin(MARGIN);
    let show = |ui: &mut egui::Ui| {
        let all = ui.available_rect_before_wrap();
        let mut body = all;
        body.min.y += frame::TITLE_HEIGHT + GAP;
        if !dialog.buttons.is_empty() {
            body.max.y -= frame::BUTTON_HEIGHT + GAP;
        }
        body.max.y = body.max.y.max(body.min.y);

        let mut pressed = frame::title_row(ui, &dialog.title, dialog.closable).then_some(How::Closed);
        let (event, content) = ui
            .scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                if view.resizable() {
                    let event = view.ui(ui);
                    (event, ui.min_rect().height())
                } else {
                    let area = egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .min_scrolled_height(0.0) // else a low window's text runs over the buttons
                        .show(ui, |ui| view.ui(ui));
                    (area.inner, area.content_size.y)
                }
            })
            .inner;
        if !dialog.buttons.is_empty() {
            let row = Rect::from_min_max(egui::pos2(all.left(), body.bottom() + GAP), all.max);
            let labels: Vec<String> = dialog.buttons.iter().map(|b| b.label.clone()).collect();
            let mut footer = row;
            footer.max.x -= frame::width(ui, "", &labels) + 2.0 * GAP;
            if footer.width() > 0.0 {
                let left = egui::Layout::left_to_right(egui::Align::Center);
                ui.scope_builder(egui::UiBuilder::new().max_rect(footer).layout(left), |ui| view.footer(ui));
            }
            let enabled: Vec<bool> = dialog.buttons.iter().map(|b| view.enabled(&b.how)).collect();
            let clicked = ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| frame::button_row(ui, &labels, dialog.default, &enabled)).inner;
            pressed = pressed.or(clicked.map(|i| dialog.buttons[i].how.clone()));
        }
        Drawn { pressed, event, height: (2.0 * MARGIN + all.height() - body.height() + content).ceil() }
    };
    egui::CentralPanel::default().frame(panel).show(ui, show).inner
}

const MEASURING: &str = "measuring";

/// Whether the view is drawn only for its size: then it needs to load nothing.
fn measuring(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::unique(MEASURING))).unwrap_or(false)
}

/// The size to open at: the caller's, else the view's, else what the content needs. A caller's is
/// the least it wants, as to GTK: never less than shows every button, or a window that can't be
/// resized would have some out of reach. Known before the window opens, because sway centres a
/// window once, as it appears.
fn size(dialog: &Dialog, view: &dyn View) -> Vec2 {
    let own = view.default_size();
    if let (Some(own), None, None) = (own, dialog.width, dialog.height) {
        return own;
    }
    // What scrolls by itself says how much it needs; the rest is measured.
    let scrolls = view.resizable().then(|| view.least());
    // Drawn without a window, with a view of its own: textures and focus belong to one context.
    let mut view = self::view(&dialog.kind);
    let ctx = egui::Context::default();
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(MEASURING), true));
    rustop_common::fonts(&ctx);
    rustop_common::apply(&ctx);
    let mut pass = |size: Vec2, f: &mut dyn FnMut(&mut egui::Ui, &mut dyn View)| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), max_texture_side: Some(2048), ..Default::default() };
        ctx.run_ui(input, |ui| f(ui, view.as_mut())).textures_delta.clear(); // epaint insists they are handled
    };
    let labels: Vec<String> = dialog.buttons.iter().map(|b| b.label.clone()).collect();
    let room = |width: f32| Rect::from_min_size(egui::Pos2::ZERO, vec2(width, MAX.y) - Vec2::splat(2.0 * MARGIN));
    let width = if let Some(given) = dialog.width.or(own.map(|s| s.x)) {
        let mut least = 0.0;
        pass(MAX, &mut |ui, view| {
            // A title that is longer still is cut off.
            let title = (frame::width(ui, &dialog.title, &[]) + 2.0 * MARGIN).min(MAX.x);
            least = title.max(frame::width(ui, "", &labels) + 2.0 * MARGIN);
            if let Some(room) = scrolls {
                least = least.max(room.x + 2.0 * MARGIN);
            } else {
                // Wider than its room only where it can't be narrower.
                let content = ui.scope_builder(egui::UiBuilder::new().max_rect(room(given.max(least).min(LARGEST))), |ui| view.ui(ui));
                least = least.max(content.response.rect.width() + 2.0 * MARGIN);
            }
        });
        // `max` passes over a NaN.
        given.max(least.ceil()).min(LARGEST)
    } else {
        let mut width = 0.0;
        pass(MAX, &mut |ui, view| {
            let content = ui.scope_builder(egui::UiBuilder::new().max_rect(room(MAX.x)).sizing_pass(), |ui| view.ui(ui)).response.rect.width();
            width = frame::width(ui, &dialog.title, &labels).max(content) + 2.0 * MARGIN;
        });
        width.ceil().clamp(MIN.x, MAX.x)
    };
    let least = if let Some(room) = scrolls {
        let buttons = if labels.is_empty() { 0.0 } else { frame::BUTTON_HEIGHT + GAP };
        2.0 * MARGIN + frame::TITLE_HEIGHT + GAP + room.y + buttons
    } else {
        let mut height = 0.0;
        pass(vec2(width, MAX.y), &mut |ui, view| height = draw(ui, dialog, view).height);
        height.clamp(MIN.y, MAX.y)
    };
    let given = dialog.height.or(own.map(|s| s.y));
    vec2(width, given.map_or(least, |given| given.max(least).min(LARGEST)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{Button, Icon, Text};

    #[test]
    fn a_window_is_as_large_as_asked_or_as_it_needs() {
        let sized = |d: &Dialog| size(d, view(&d.kind).as_ref());
        let small = Dialog { buttons: vec![Button { label: "OK".into(), how: How::Ok }], ..Default::default() };
        let fit = sized(&small);
        assert!(fit.x == MIN.x && fit.y >= MIN.y && fit.y < 150.0, "{fit}");
        assert_eq!(sized(&Dialog { width: Some(500.0), height: Some(400.0), ..small.clone() }), vec2(500.0, 400.0));
        assert_eq!(sized(&Dialog { width: Some(500.0), ..small.clone() }), vec2(500.0, fit.y));
        assert_eq!(sized(&Dialog { height: Some(1e30), ..small.clone() }), vec2(fit.x, LARGEST));
        assert_eq!(sized(&Dialog { title: "long ".repeat(300), ..small.clone() }).x, MAX.x);
        let wide = Dialog { buttons: vec![Button { label: "A rather long label".into(), how: How::Ok }; 3], ..small };
        assert!(sized(&wide).x > MIN.x);
    }

    #[test]
    fn a_given_size_is_the_least_and_never_too_small() {
        let button = |label: &str| Button { label: label.into(), how: How::Ok };
        let message = |s: &str| Kind::Message { icon: Icon::Question, text: Text { s: s.into(), ..Default::default() }, details: None, wrap: true, dont_again: false };
        let text = "A question that takes some room when it has to be broken into several lines. ".repeat(3);
        let question = Dialog { buttons: ["A long third button", "No", "Yes"].map(button).into(), kind: message(&text), ..Default::default() };
        let calendar = Dialog { kind: Kind::Calendar { text: Text::default(), year: 2026, month: 12, day: 28 }, ..question.clone() };
        let list = Dialog { kind: Kind::List(Default::default()), ..question.clone() };
        let files = Dialog { kind: Kind::Files(Default::default()), ..question.clone() };
        let sized = |d: &Dialog, width: Option<f32>, height: Option<f32>| {
            let d = Dialog { width, height, ..d.clone() };
            size(&d, view(&d.kind).as_ref())
        };
        for (d, least) in [(&question, vec2(280.0, 150.0)), (&calendar, vec2(280.0, 300.0)), (&list, vec2(280.0, 280.0)), (&files, vec2(464.0, 320.0))] {
            let floor = sized(d, Some(1.0), Some(1.0));
            assert!(floor.x >= least.x && floor.x < 480.0 && floor.y >= least.y && floor.y < 420.0, "{floor}");
            for small in [0.0, -5.0, f32::NAN, f32::NEG_INFINITY, 2.0] {
                assert_eq!(sized(d, Some(small), Some(small)), floor, "{small}");
            }
            assert_eq!(sized(d, Some(1.0), None).x, floor.x);
            assert_eq!(sized(d, Some(700.0), Some(650.0)), vec2(700.0, 650.0));
            for huge in [1e30, f32::INFINITY, f32::MAX] {
                assert_eq!(sized(d, Some(huge), Some(huge)), Vec2::splat(LARGEST));
            }
        }
        // Narrower than the text would be by itself: it is wrapped.
        assert_eq!(sized(&question, Some(400.0), None).x, 400.0);
        assert!(sized(&question, Some(400.0), None).y > sized(&question, Some(800.0), None).y);
        // A bare window is still one.
        let bare = Dialog { kind: message(""), ..Default::default() };
        assert!(sized(&bare, Some(0.0), Some(0.0)).min_elem() >= 2.0);
        // A title is cut off rather than making the window wider than any opens by itself.
        assert_eq!(sized(&Dialog { title: "long ".repeat(300), ..question.clone() }, Some(1.0), None).x, MAX.x);
        // Buttons are not.
        let wide = Dialog { buttons: vec![button(&"wide ".repeat(20)); 3], ..question };
        assert!(sized(&wide, Some(300.0), None).x > MAX.x);
    }

    #[test]
    fn a_long_message_stays_within_the_limits() {
        let sized = |s: String, wrap| {
            let kind = Kind::Message { icon: Icon::Question, text: Text { s, ..Default::default() }, details: None, wrap, dont_again: false };
            size(&Dialog { kind: kind.clone(), ..Default::default() }, view(&kind).as_ref())
        };
        let long = sized("word ".repeat(1000), true);
        assert!(long.x < 600.0 && long.y == MAX.y, "{long}");
        let line = sized("word ".repeat(1000), false);
        assert!(line.x == MAX.x && line.y < 150.0, "{line}");
    }

    #[test]
    fn what_ends_a_dialog() {
        use Ending::{Answer, Press};
        use How::{Cancel, Closed, Extra, No, Ok, Timeout};
        let none = Keys::default();
        let enter = Keys { enter: true, ..none };
        let escape = Keys { escape: true, ..none };
        for (what, pressed, event, keys, closable, default, want) in [
            ("nothing", None, Event::None, none, true, Some(Ok), None),
            ("a change", None, Event::Changed, none, true, Some(Ok), None),
            ("OK", Some(Ok), Event::None, none, true, Some(Ok), Some(Press(Ok))),
            ("Cancel", Some(Cancel), Event::None, none, true, Some(Ok), Some(Press(Cancel))),
            ("an extra button", Some(Extra(1)), Event::None, none, true, None, Some(Press(Extra(1)))),
            ("the close button", Some(Closed), Event::None, none, true, Some(Ok), Some(Press(Closed))),
            ("a click counts before all else", Some(No), Event::Answer(Ok), Keys { escape: true, ..enter }, true, Some(Ok), Some(Press(No))),
            ("the view's answer", None, Event::Answer(Ok), none, true, None, Some(Answer(Ok))),
            ("the view's answer before the keys", None, Event::Answer(Timeout), Keys { escape: true, ..enter }, true, Some(Ok), Some(Answer(Timeout))),
            ("Enter", None, Event::None, enter, true, Some(Ok), Some(Press(Ok))),
            ("Enter where Cancel is the default", None, Event::None, enter, true, Some(Cancel), Some(Press(Cancel))),
            ("Enter without a default, or a disabled one", None, Event::None, enter, true, None, None),
            ("Enter in a widget", None, Event::None, Keys { focused: true, ..enter }, true, Some(Ok), None),
            ("Enter in a popup", None, Event::None, Keys { popup: true, ..enter }, true, Some(Ok), None),
            ("Accept", None, Event::Accept, none, true, Some(Ok), Some(Press(Ok))),
            ("Accept from the widget that took Enter", None, Event::Accept, Keys { focused: true, ..enter }, true, Some(Ok), Some(Press(Ok))),
            ("Accept with a disabled default", None, Event::Accept, none, true, None, None),
            ("Escape", None, Event::None, escape, true, Some(Ok), Some(Answer(Closed))),
            ("Escape in a widget", None, Event::None, Keys { focused: true, ..escape }, true, Some(Ok), Some(Answer(Closed))),
            ("Escape in a popup", None, Event::None, Keys { popup: true, ..escape }, true, Some(Ok), None),
            ("Escape for the view", None, Event::None, Keys { view_escapes: true, ..escape }, true, Some(Ok), None),
            ("Escape where nothing closes", None, Event::None, escape, false, Some(Ok), None),
            ("Enter and Escape with a disabled default", None, Event::None, Keys { escape: true, ..enter }, true, None, None),
        ] {
            assert_eq!(ending(pressed, event, keys, closable, default), want, "{what}");
        }
    }

    #[test]
    fn a_disabled_default_is_none() {
        let buttons = vec![Button { label: "Cancel".into(), how: How::Cancel }, Button { label: "OK".into(), how: How::Ok }];
        let progress = |percent| Kind::Progress { text: Text::default(), percent, pulsate: false, auto_close: false, time_remaining: false };
        let default = |default, percent| {
            let dialog = Dialog { buttons: buttons.clone(), default, kind: progress(percent), ..Default::default() };
            let (_, rx) = sync_channel(1);
            let view = view(&dialog.kind);
            App { dialog, view, changed: None, rx, deadline: None, size: Vec2::ZERO, answered: false, out: Default::default() }.default()
        };
        assert_eq!([default(Some(1), 50.0), default(Some(1), 100.0), default(None, 100.0), default(Some(7), 100.0)], [None, Some(How::Ok), None, None]);
        assert_eq!(default(Some(0), 50.0), Some(How::Cancel));
    }

    #[test]
    fn a_window_title_has_no_nul() {
        assert_eq!(window_title("a\0b\0"), "ab");
    }

    #[test]
    fn a_feeder_without_a_window_delivers() {
        let (feeder, rx) = Feeder::for_test();
        feeder.send(Update::Done);
        assert_eq!(rx.try_recv(), Ok(Update::Done));
    }
}
