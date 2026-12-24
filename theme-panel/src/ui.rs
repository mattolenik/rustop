use crate::model::{Check, Mode, Model, Part, Want};
use crate::sway_focus;
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Event, FontId, Key, Modifiers, Painter, Rect,
    Sense, Shape, Stroke, StrokeKind, WidgetInfo, pos2, text, vec2,
};
use std::cell::Cell;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;
use themed::proto::{self, Reply, Request, State};

pub const WIDTH: f32 = 400.0;
pub const HEIGHT: f32 = 640.0;
const ROW: f32 = 24.0;
const MARGIN: f32 = 8.0;
const CHIP: f32 = 9.0;
const STRIP: f32 = CHIP * 9.0;

/// The answer to request number `.0`.
type Answer = (u64, io::Result<Reply>);

/// `next`, with what it leaves unsaid taken from the `Choose` that it displaces.
fn merge(old: Request, next: Request) -> Request {
    use Request::Choose;
    match (old, next) {
        (
            Choose {
                light,
                dark,
                mode,
                apps,
            },
            Choose {
                light: new_light,
                dark: new_dark,
                mode: new_mode,
                apps: new_apps,
            },
        ) => Choose {
            light: new_light.or(light),
            dark: new_dark.or(dark),
            mode: new_mode.or(mode),
            apps: new_apps.or(apps),
        },
        (_, next) => next,
    }
}

/// Sends requests off the UI thread, merging those waiting into one.
/// Dropping the sender lets the thread send what is left and end.
fn worker(
    send: impl Fn(&Request) -> io::Result<Reply> + Send + 'static,
    done: impl Fn(Answer) + Send + 'static,
) -> (Sender<(u64, Request)>, JoinHandle<()>) {
    let (tx, rx): (_, Receiver<(u64, Request)>) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        while let Ok(mut next) = rx.recv() {
            while let Ok((n, newer)) = rx.try_recv() {
                next = (n, merge(next.1, newer));
            }
            done((next.0, send(&next.1)));
        }
    });
    (tx, thread)
}

impl From<State> for Want {
    fn from(s: State) -> Want {
        Want {
            light: s.light_id,
            dark: s.dark_id,
            // As themed itself reads a mode it does not know.
            mode: Mode::parse(&s.mode).unwrap_or(Mode::Dark),
        }
    }
}

/// The conversation with themed. Only the answer to the newest request counts.
struct Link {
    /// `None` once closing.
    requests: Option<Sender<(u64, Request)>>,
    answers: Receiver<Answer>,
    /// Numbers of the newest request sent and answered.
    sent: u64,
    answered: u64,
    /// Whether the newest request is a `Get`.
    asking: bool,
    /// Themed's state may differ from the model's: the saved choice was rewritten, or a
    /// choice was refused.
    stale: Arc<AtomicBool>,
    /// While themed gives no usable answer, the line that says so.
    offline: Option<&'static str>,
}

impl Link {
    fn new(
        requests: Sender<(u64, Request)>,
        answers: Receiver<Answer>,
        stale: Arc<AtomicBool>,
    ) -> Link {
        let mut link = Link {
            requests: Some(requests),
            answers,
            sent: 0,
            answered: 0,
            asking: false,
            stale,
            offline: None,
        };
        link.send(Request::Get);
        link
    }

    fn send(&mut self, request: Request) {
        self.sent += 1;
        self.asking = request == Request::Get;
        if let Some(tx) = &self.requests {
            // The worker only ends once this sender is dropped.
            let _ = tx.send((self.sent, request));
        }
    }

    fn choose(&mut self, want: Option<Want>) {
        if let Some(want) = want {
            self.send(Request::Choose {
                light: Some(want.light),
                dark: Some(want.dark),
                mode: Some(want.mode.word().into()),
                apps: None,
            });
        }
    }

    fn follow(&mut self, apps: Option<bool>) {
        if apps.is_some() {
            self.send(Request::Choose {
                light: None,
                dark: None,
                mode: None,
                apps,
            });
        }
    }

    /// Takes in answers, then asks for the state if it may have changed.
    fn sync(&mut self, model: &mut Model) {
        while let Ok((n, reply)) = self.answers.try_recv() {
            print_refusal(&reply);
            if n != self.sent {
                continue;
            }
            self.answered = n;
            self.offline = reply.as_ref().err().map(offline_line);
            match reply {
                Ok(Reply::Current(mut state)) => {
                    model.show_apps(state.apps, std::mem::take(&mut state.apps_notes));
                    model.sync(state.into());
                }
                Ok(_) if self.asking => {} // asking again would not end
                Ok(_) => self.stale.store(true, Ordering::Relaxed),
                Err(_) => model.lose(),
            }
        }
        // Only when nothing is waiting: the worker would drop a choice for this.
        if self.answered == self.sent && self.stale.swap(false, Ordering::Relaxed) {
            self.send(Request::Get);
        }
    }
}

fn offline_line(e: &io::Error) -> &'static str {
    match e.kind() {
        // It answered, but not as this version does: most likely an older one, still running.
        io::ErrorKind::InvalidData => "themed needs a restart",
        _ => "themed isn't running",
    }
}

fn print_refusal(reply: &io::Result<Reply>) {
    if let Ok(Reply::Error(msg)) = reply {
        eprintln!("theme-panel: {msg}");
    }
}

/// Takes the picking keys out of `events` and returns what they pick. A repeat, or one with a
/// modifier held, is dropped: every pick makes every app reload. `focused`: a widget has the
/// focus, and Space is egui's click on it.
fn take_picks(events: &mut Vec<Event>, focused: bool) -> Vec<Part> {
    let mut parts = Vec::new();
    events.retain(|e| {
        let &Event::Key {
            key,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = e
        else {
            return true;
        };
        let part = match key {
            Key::Space => Part::Row,
            Key::L => Part::Light,
            Key::D => Part::Dark,
            _ => return true,
        };
        if repeat || modifiers.any() {
            return false;
        }
        if focused && key == Key::Space {
            return true;
        }
        parts.push(part);
        false
    });
    parts
}

/// `O` flips the other-apps switch: a press, not a repeat, with nothing held.
fn o_pressed(events: &[Event]) -> bool {
    events.iter().any(|e| {
        matches!(e, Event::Key { key: Key::O, pressed: true, repeat: false, modifiers, .. }
            if !modifiers.any())
    })
}

pub struct App {
    model: Model,
    link: Link,
    thread: Option<JoinHandle<()>>,
    /// A scroll to the highlighted row, still to do, and where it should land.
    scroll: Option<Option<Align>>,
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    /// The Detach button was used (one-way): the window is a column now, and only its
    /// Close button closes it.
    detached: Cell<bool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        // `init` repaints on every rewrite but does not tell one from another repaint.
        let stale = Arc::new(AtomicBool::new(false));
        let (flag, ctx) = (stale.clone(), cc.egui_ctx.clone());
        rustop_common::watch_path(rustop_common::state_file(), move || {
            flag.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        });
        let (answer, answers) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let (requests, thread) = worker(proto::request, move |a| {
            // The receiver is gone only while closing.
            let _ = answer.send(a);
            ctx.request_repaint();
        });
        let mut model = Model::new(rustop_common::themes(), None);
        // The scheme in effect is the light or the dark pick, whichever the mode gives.
        model.aim(&rustop_common::current_id());
        App {
            model,
            link: Link::new(requests, answers, stale),
            thread: Some(thread),
            scroll: Some(Some(Align::Center)),
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            detached: Cell::new(false),
        }
    }

    /// Closes after focus is lost, but only when sway focuses on click (see sway_focus).
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            let detached = self.detached.get();
            if sway_focus::closes_on_blur(click_to_focus, detached, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !detached {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }
}

/// The Light / Dark / Auto switch; returns the segment clicked.
fn switch(ui: &mut egui::Ui, mode: Option<Mode>) -> Option<Mode> {
    let t = rustop_common::cur();
    let size = vec2(72.0, 26.0);
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space((ui.available_width() - size.x * Mode::ALL.len() as f32) / 2.0);
        for (m, label, round) in [
            (
                Mode::Light,
                "Light",
                CornerRadius {
                    nw: 5,
                    sw: 5,
                    ne: 0,
                    se: 0,
                },
            ),
            (Mode::Dark, "Dark", CornerRadius::ZERO),
            (
                Mode::Auto,
                "Auto",
                CornerRadius {
                    nw: 0,
                    sw: 0,
                    ne: 5,
                    se: 5,
                },
            ),
        ] {
            let on = mode == Some(m);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
            // `accent` is readable on `bg`, so `bg` is on it.
            let (fill, ink) = if on {
                (t.accent, t.bg)
            } else if response.hovered() {
                (t.raised, t.on(t.raised, t.text))
            } else {
                (t.surface, t.on(t.surface, t.text))
            };
            let painter = ui.painter();
            painter.rect_filled(rect, round, fill);
            if response.has_focus() {
                let line = Stroke::new(1.0, ink);
                painter.rect_stroke(rect.shrink(2.0), 3.0, line, StrokeKind::Inside);
            }
            let font = FontId::proportional(14.0);
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, ink);
            if response.clicked() {
                clicked = Some(m);
            }
        }
    });
    clicked
}

/// An empty box, one with a bar, or one with a tick.
fn check_mark(p: &Painter, r: Rect, check: Check, edge: Color32, mark: Color32) {
    p.rect_stroke(r, 2.0, Stroke::new(1.0, edge), StrokeKind::Inside);
    let at = |x, y| r.min + vec2(x, y) * r.size();
    let line = Stroke::new(2.0, mark);
    match check {
        Check::None => {}
        Check::Half => {
            p.line_segment([at(0.25, 0.5), at(0.75, 0.5)], line);
        }
        Check::Full => {
            let tick = vec![at(0.22, 0.52), at(0.42, 0.72), at(0.78, 0.28)];
            p.add(Shape::line(tick, line));
        }
    }
}

/// The other-apps switch, laid out as a theme row is.
fn apps_row(ui: &mut egui::Ui, on: bool) -> egui::Response {
    const LABEL: &str = "Other apps follow";
    let t = rustop_common::cur();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, true, on, LABEL));
    let fill = if response.has_focus() {
        t.surface
    } else if response.hovered() {
        t.raised
    } else {
        t.bg
    };
    let painter = ui.painter();
    let round = CornerRadius::same(4);
    painter.rect_filled(rect, round, fill);
    let accent = t.on(fill, t.accent);
    if response.has_focus() {
        painter.rect_filled(rect.with_max_x(rect.left() + 3.0), 0.0, accent);
        painter.rect_stroke(rect, round, Stroke::new(1.0, accent), StrokeKind::Inside);
    }
    let mark = Rect::from_center_size(
        pos2(rect.left() + 11.0, rect.center().y),
        egui::Vec2::splat(14.0),
    );
    let check = if on { Check::Full } else { Check::None };
    check_mark(painter, mark, check, t.on(fill, t.subtle), accent);
    painter.text(
        pos2(rect.left() + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        LABEL,
        FontId::proportional(14.0),
        t.on(fill, t.text),
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Shows the row's neighbours too, clear of the fade at the list's edges.
fn scroll_to(ui: &egui::Ui, row: &egui::Response, align: Option<Align>) {
    ui.scroll_to_rect(row.rect.expand2(vec2(0.0, ROW)), align);
}

/// Draws row `i`; also returns the part under a click.
fn row(ui: &mut egui::Ui, model: &Model, i: usize) -> (egui::Response, Option<Part>) {
    let t = rustop_common::cur();
    let r = &model.rows[i];
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let (light, dark) = (model.picked(i, Part::Light), model.picked(i, Part::Dark));
    response.widget_info(|| {
        let state = match (light, dark) {
            (true, true) => ", both picks",
            (true, false) => ", light pick",
            (false, true) => ", dark pick",
            (false, false) => "",
        };
        let label = format!("{}{state}", r.name);
        WidgetInfo::selected(egui::Role::CheckBox, true, light || dark, label)
    });
    let painter = ui.painter();
    let round = CornerRadius::same(4);
    // Hover must not hide the highlight: it is the row the keys act on.
    let fill = if i == model.sel {
        t.surface
    } else if response.hovered() {
        t.raised
    } else {
        t.bg
    };
    painter.rect_filled(rect, round, fill);
    let accent = t.on(fill, t.accent);
    if i == model.sel {
        let edge = rect.with_max_x(rect.left() + 3.0);
        painter.rect_filled(edge, 0.0, accent);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, round, Stroke::new(1.0, accent), StrokeKind::Inside);
    }
    let mark = Rect::from_center_size(
        pos2(rect.left() + 11.0, rect.center().y),
        egui::Vec2::splat(14.0),
    );
    check_mark(painter, mark, model.check(i), t.on(fill, t.subtle), accent);

    let dark_x = rect.right() - 4.0 - STRIP;
    let light_x = dark_x - 8.0 - STRIP;
    let mut part = Part::Row;
    for (colours, x, picked, half) in [
        (&r.light_strip, light_x, light, Part::Light),
        (&r.dark_strip, dark_x, dark, Part::Dark),
    ] {
        let Some(colours) = colours else { continue };
        let min = pos2(x, rect.center().y - CHIP / 2.0);
        let chips = Rect::from_min_size(min, vec2(STRIP, CHIP));
        for (n, &c) in colours.iter().enumerate() {
            let min = chips.min + vec2(CHIP * n as f32, 0.0);
            painter.rect_filled(Rect::from_min_size(min, vec2(CHIP, CHIP)), 0.0, c);
        }
        let edge = if picked {
            Stroke::new(2.0, accent)
        } else {
            // Keeps the background chip visible on a row of the same colour.
            Stroke::new(1.0, t.faint)
        };
        painter.rect_stroke(chips, 0.0, edge, StrokeKind::Outside);
        // The row's whole height, so a near miss does not pick both.
        let target = Rect::from_x_y_ranges(chips.x_range(), rect.y_range());
        if response
            .interact_pointer_pos()
            .is_some_and(|p| target.contains(p))
        {
            part = half;
        }
        if response.hover_pos().is_some_and(|p| target.contains(p)) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    let left = rect.left() + 24.0;
    let ink = t.on(fill, t.text);
    let end = if r.light.is_some() { light_x } else { dark_x };
    let mut name =
        text::LayoutJob::simple_singleline(r.name.clone(), FontId::proportional(14.0), ink);
    name.wrap = text::TextWrapping::truncate_at_width(end - 4.0 - left);
    let name = painter.layout_job(name);
    painter.galley(pos2(left, rect.center().y - name.size().y / 2.0), name, ink);
    let clicked = response.clicked().then_some(part);
    (response, clicked)
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        self.link.sync(&mut self.model);
        // Detached, Escape does nothing: its restore comes with closing.
        let escape = !self.detached.get() && ctx.input(|i| i.key_pressed(Key::Escape));
        if escape {
            self.link.choose(self.model.escape());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        let (steps, turns) = ui.input_mut(|i| {
            let mut count = |key| i.count_and_consume_key(Modifiers::NONE, key) as isize;
            (
                count(Key::ArrowDown) - count(Key::ArrowUp),
                count(Key::ArrowRight) - count(Key::ArrowLeft),
            )
        });
        if steps != 0 || turns != 0 {
            // A widget left focused would be what Enter or Space activates, not the highlight.
            if let Some(id) = ui.memory(|m| m.focused()) {
                ui.memory_mut(|m| m.surrender_focus(id));
            }
            self.link.choose(self.model.switch(turns));
        }
        if steps != 0 {
            self.model.step(steps);
            self.scroll = Some(None);
        }
        let focused = ui.memory(|m| m.focused()).is_some();
        for part in ui.input_mut(|i| take_picks(&mut i.events, focused)) {
            self.link.choose(self.model.apply(self.model.sel, part));
        }
        if ui.input(|i| o_pressed(&i.events)) {
            self.link.follow(self.model.toggle_apps());
        }
        // Enter on the focused other-apps row flips it and does not close.
        let mut on_apps = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(32.0); // the window buttons', so the title is centred beside them
                    ui.label(egui::RichText::new("Theme").size(17.0));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        rustop_common::window_buttons(ui, "theme-panel", &self.detached);
                    });
                });
                if let Some(line) = self.link.offline {
                    ui.colored_label(t.error, line);
                }
                if let (Some(to), Some(now)) = (switch(ui, self.model.mode()), self.model.mode()) {
                    self.link
                        .choose(self.model.switch(to as isize - now as isize));
                }
                if let Some((on, notes)) = self.model.apps() {
                    ui.add_space(4.0);
                    let response = apps_row(ui, on);
                    on_apps = response.has_focus();
                    for note in notes.iter().filter(|_| on) {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            ui.add(egui::Label::new(egui::RichText::new(note).color(t.dim)).wrap());
                        });
                    }
                    if on && !notes.is_empty() {
                        // Keeps a scrolled list off the last note.
                        ui.add_space(4.0);
                    }
                    // Egui clicks a focused row for every repeat of a held Enter.
                    let held = ui.input(|i| {
                        i.events.iter().any(|e| {
                            matches!(
                                e,
                                Event::Key {
                                    key: Key::Enter,
                                    repeat: true,
                                    ..
                                }
                            )
                        })
                    });
                    if response.clicked() && !held {
                        self.link.follow(self.model.toggle_apps());
                    }
                }
                let mut picked = None;
                let mut sel = self.model.sel;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (label, rows) in self.model.groups() {
                            ui.add_space(4.0);
                            ui.colored_label(t.subtle, label);
                            ui.add_space(2.0);
                            for i in rows {
                                let (response, clicked) = row(ui, &self.model, i);
                                // The highlight follows Tab, so L and D mean the focused row.
                                if response.gained_focus() {
                                    scroll_to(ui, &response, None);
                                    sel = i;
                                }
                                if i == self.model.sel
                                    && let Some(align) = self.scroll.take()
                                {
                                    scroll_to(ui, &response, align);
                                }
                                if let Some(part) = clicked {
                                    picked = Some(part);
                                    sel = i;
                                }
                            }
                        }
                    });
                if sel != self.model.sel {
                    self.model.sel = sel;
                    ui.ctx().request_repaint();
                }
                if let Some(part) = picked {
                    self.link.choose(self.model.apply(sel, part));
                    ui.ctx().request_repaint();
                }
            });
        // After the rows, so Enter on a Tab-focused row picks it before closing.
        if !on_apps && !self.detached.get() && ui.input(|i| i.key_pressed(Key::Enter)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Waits for the last pick (or Escape's restore) to reach themed.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.link.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // The window is gone, so a refusal of that last request can only go to stderr.
        while let Ok((_, reply)) = self.link.answers.try_recv() {
            print_refusal(&reply);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustop_common::{BUILTIN, group, parse};

    fn choose(light: &str, mode: &str) -> Request {
        Request::Choose {
            light: Some(light.into()),
            dark: Some("twilight".into()),
            mode: Some(mode.into()),
            apps: None,
        }
    }

    fn state(light: &str, mode: &str) -> io::Result<Reply> {
        Ok(Reply::Current(State {
            light_id: light.into(),
            dark_id: "twilight".into(),
            mode: mode.into(),
            day: None,
            id: "twilight".into(),
            name: "Twilight".into(),
            dark: true,
            apps: None,
            apps_notes: Vec::new(),
        }))
    }

    fn follow(apps: bool) -> Request {
        Request::Choose {
            light: None,
            dark: None,
            mode: None,
            apps: Some(apps),
        }
    }

    fn state_apps(apps: bool, notes: &[&str]) -> io::Result<Reply> {
        let Ok(Reply::Current(mut s)) = state("tomorrow", "light") else {
            unreachable!()
        };
        s.apps = Some(apps);
        s.apps_notes = notes.iter().map(|&n| n.to_owned()).collect();
        Ok(Reply::Current(s))
    }

    struct Fake {
        link: Link,
        model: Model,
        requests: Receiver<(u64, Request)>,
        answers: Sender<Answer>,
        stale: Arc<AtomicBool>,
    }

    impl Fake {
        fn new() -> Fake {
            let (tx, requests) = mpsc::channel();
            let (answers, rx) = mpsc::channel();
            let stale = Arc::new(AtomicBool::new(false));
            let schemes = BUILTIN.iter().map(|(id, y)| parse(id, y).unwrap());
            Fake {
                link: Link::new(tx, rx, stale.clone()),
                model: Model::new(group(schemes.collect()), None),
                requests,
                answers,
                stale,
            }
        }

        fn switch(&mut self, delta: isize) {
            self.link.choose(self.model.switch(delta));
        }

        fn toggle(&mut self) {
            self.link.follow(self.model.toggle_apps());
        }

        fn answer(&mut self, n: u64, reply: io::Result<Reply>) {
            self.answers.send((n, reply)).unwrap();
            self.link.sync(&mut self.model);
        }

        fn asked(&self) -> Vec<(u64, Request)> {
            self.requests.try_iter().collect()
        }
    }

    #[test]
    fn only_the_newest_answer_counts_and_a_get_never_displaces_a_choice() {
        let mut f = Fake::new();
        assert_eq!(f.asked(), [(1, Request::Get)]);
        f.answer(1, state("tomorrow", "light"));
        f.switch(1);
        f.switch(1);
        let both = [
            (2, choose("tomorrow", "dark")),
            (3, choose("tomorrow", "auto")),
        ];
        assert_eq!(f.asked(), both);
        // The first choice's rewrite of the saved file, and its answer.
        f.stale.store(true, Ordering::Relaxed);
        f.answer(2, state("tomorrow", "dark"));
        assert_eq!(f.model.mode(), Some(Mode::Auto));
        assert_eq!(f.asked(), []);
        f.answer(3, state("tomorrow", "auto"));
        assert_eq!(f.asked(), [(4, Request::Get)]);
        f.answer(4, state("solarized-light", "auto"));
        assert_eq!(f.asked(), []);
        f.switch(-1);
        assert_eq!(f.asked(), [(5, choose("solarized-light", "dark"))]);
    }

    #[test]
    fn a_refused_choice_is_followed_by_one_get() {
        let mut f = Fake::new();
        f.answer(1, state("tomorrow", "light"));
        f.switch(1);
        f.asked();
        f.answer(2, Ok(Reply::Error("no".into())));
        assert_eq!(f.asked(), [(3, Request::Get)]);
        f.answer(3, Ok(Reply::Error("no".into())));
        assert_eq!(f.asked(), []);
    }

    #[test]
    fn offline_until_the_saved_file_changes() {
        let mut f = Fake::new();
        f.asked();
        f.answer(1, Err(io::ErrorKind::ConnectionRefused.into()));
        assert!(f.link.offline.is_some());
        f.switch(1);
        assert_eq!(f.asked(), []);
        f.stale.store(true, Ordering::Relaxed);
        f.link.sync(&mut f.model);
        assert_eq!(f.asked(), [(2, Request::Get)]);
        f.answer(2, state("tomorrow", "auto"));
        assert!(f.link.offline.is_none());
        assert_eq!(f.model.mode(), Some(Mode::Auto));
    }

    #[test]
    fn an_unreadable_answer_asks_for_a_restart() {
        use io::ErrorKind::*;
        for (kind, line) in [
            (InvalidData, "themed needs a restart"),
            (NotFound, "themed isn't running"),
            (ConnectionRefused, "themed isn't running"),
            // A read that times out.
            (WouldBlock, "themed isn't running"),
            (UnexpectedEof, "themed isn't running"),
        ] {
            let mut f = Fake::new();
            f.asked();
            f.answer(1, Err(kind.into()));
            assert_eq!(f.link.offline, Some(line), "{kind:?}");
            f.switch(1);
            assert_eq!(f.asked(), []);
            f.stale.store(true, Ordering::Relaxed);
            f.link.sync(&mut f.model);
            assert_eq!(f.asked(), [(2, Request::Get)]);
            f.answer(2, state("tomorrow", "auto"));
            assert_eq!(f.link.offline, None);
        }
    }

    #[test]
    fn worker_sends_the_newest_and_drains_on_close() {
        let (sent, log) = mpsc::channel();
        let (gate, wait) = mpsc::channel::<()>();
        let (tx, thread) = worker(
            move |r| {
                sent.send(r.clone()).unwrap();
                let _ = wait.recv();
                Ok(Reply::Error(String::new()))
            },
            |_| {},
        );
        let set = |id: &str| choose(id, "auto");
        tx.send((1, set("a"))).unwrap();
        assert_eq!(log.recv().unwrap(), set("a"));
        // Queued while "a" is in flight.
        tx.send((2, set("b"))).unwrap();
        tx.send((3, set("c"))).unwrap();
        drop(tx);
        drop(gate);
        thread.join().unwrap();
        assert_eq!(log.iter().collect::<Vec<_>>(), [set("c")]);
    }

    fn press(key: Key, repeat: bool, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        }
    }

    #[test]
    fn a_held_key_picks_once() {
        for (key, part) in [
            (Key::Space, Part::Row),
            (Key::L, Part::Light),
            (Key::D, Part::Dark),
        ] {
            let held = |repeat| press(key, repeat, Modifiers::NONE);
            let mut events = vec![held(false), held(true), held(true)];
            assert_eq!(take_picks(&mut events, false), [part]);
            assert_eq!(events, []);
        }
    }

    #[test]
    fn a_modifier_makes_it_another_key() {
        for modifiers in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL] {
            for key in [Key::Space, Key::L, Key::D] {
                for focused in [false, true] {
                    let mut events = vec![press(key, false, modifiers)];
                    assert_eq!(take_picks(&mut events, focused), []);
                    // Egui would click a focused row for it.
                    assert_eq!(events, []);
                }
            }
        }
    }

    #[test]
    fn space_on_a_focused_widget_is_left_to_it_once() {
        let space = |repeat| press(Key::Space, repeat, Modifiers::NONE);
        let down = press(Key::ArrowDown, true, Modifiers::NONE);
        let mut events = vec![space(false), space(true), down.clone()];
        assert_eq!(take_picks(&mut events, true), []);
        assert_eq!(events, [space(false), down]);
        let mut events = vec![press(Key::L, false, Modifiers::NONE)];
        assert_eq!(take_picks(&mut events, true), [Part::Light]);
    }

    #[test]
    fn the_switch_is_hidden_until_themed_shows_it() {
        let mut f = Fake::new();
        f.asked();
        f.toggle();
        f.answer(1, state("tomorrow", "light"));
        assert_eq!(f.model.apps(), None);
        f.toggle();
        assert_eq!(f.asked(), []);
    }

    #[test]
    fn o_toggles_and_sends_only_apps() {
        let mut f = Fake::new();
        f.asked();
        f.answer(1, state_apps(false, &[]));
        f.toggle();
        assert_eq!(f.asked(), [(2, follow(true))]);
        // Nothing shows before the answer does.
        assert_eq!(f.model.apps(), Some((false, &[][..])));
        f.answer(2, state_apps(true, &["one", "two"]));
        let notes = ["one".to_owned(), "two".to_owned()];
        assert_eq!(f.model.apps(), Some((true, &notes[..])));
        f.toggle();
        assert_eq!(f.asked(), [(3, follow(false))]);
        f.answer(3, Ok(Reply::Error("no".into())));
        assert_eq!(f.asked(), [(4, Request::Get)]);
    }

    #[test]
    fn a_pick_never_carries_apps() {
        let mut f = Fake::new();
        f.asked();
        f.answer(1, state_apps(true, &[]));
        f.switch(1);
        assert_eq!(f.asked(), [(2, choose("tomorrow", "dark"))]);
    }

    #[test]
    fn escape_leaves_the_switch() {
        let mut f = Fake::new();
        f.asked();
        f.answer(1, state_apps(false, &[]));
        f.switch(1);
        f.toggle();
        let Ok(Reply::Current(mut now)) = state_apps(true, &[]) else {
            unreachable!()
        };
        now.mode = "dark".into();
        f.answer(3, Ok(Reply::Current(now)));
        f.asked();
        f.link.choose(f.model.escape());
        assert_eq!(f.asked(), [(4, choose("tomorrow", "light"))]);
        f.toggle();
        assert_eq!(f.asked(), []);
    }

    #[test]
    fn offline_hides_the_switch() {
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::NotFound] {
            let mut f = Fake::new();
            f.asked();
            f.answer(1, state_apps(true, &[]));
            f.switch(1);
            f.asked();
            f.answer(2, Err(kind.into()));
            assert_eq!(f.model.apps(), None);
            f.toggle();
            assert_eq!(f.asked(), []);
        }
    }

    #[test]
    fn a_held_o_toggles_once() {
        let held = |repeat| press(Key::O, repeat, Modifiers::NONE);
        assert!(o_pressed(&[held(false), held(true)]));
        assert!(!o_pressed(&[held(true), held(true)]));
    }

    #[test]
    fn o_with_a_modifier_is_another_key() {
        for modifiers in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL] {
            assert!(!o_pressed(&[press(Key::O, false, modifiers)]));
        }
    }

    #[test]
    fn a_waiting_toggle_and_pick_are_sent_together() {
        let (sent, log) = mpsc::channel();
        let (gate, wait) = mpsc::channel::<()>();
        let (tx, thread) = worker(
            move |r| {
                sent.send(r.clone()).unwrap();
                let _ = wait.recv();
                Ok(Reply::Error(String::new()))
            },
            |_| {},
        );
        tx.send((1, Request::Get)).unwrap();
        log.recv().unwrap();
        tx.send((2, follow(true))).unwrap();
        tx.send((3, choose("a", "auto"))).unwrap();
        drop(tx);
        drop(gate);
        thread.join().unwrap();
        let mut both = choose("a", "auto");
        if let Request::Choose { apps, .. } = &mut both {
            *apps = Some(true);
        }
        assert_eq!(log.iter().collect::<Vec<_>>(), [both]);
    }
}
