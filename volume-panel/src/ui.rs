use crate::meter::{Meter, meter_source};
use crate::pa::Snapshot;
use crate::player::{self, NowPlaying};
use crate::worker::{self, Cmd, Status};
use crate::{icons, sway_focus};
use eframe::egui::{
    self, Align, Button, ColorImage, ComboBox, Label, Layout, RichText, Sense, Slider,
    TextureHandle, Ui, vec2,
};
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const SPEAKER: &str = "\u{f057e}";
const SPEAKER_OFF: &str = "\u{f075f}";
const MIC: &str = "\u{f036c}";
const MIC_OFF: &str = "\u{f036d}";

pub const WIDTH: f32 = 420.0;
/// Window height before the first frame is measured, and the bounds it is fitted within.
pub const START_HEIGHT: f32 = 360.0;
const MIN_HEIGHT: f32 = 120.0;
const MAX_HEIGHT: f32 = 640.0;
const MARGIN: f32 = 12.0;

/// Window height that fits `content` (scroll content height), or None when within 1 px of `last`.
fn fit_height(content: f32, last: f32) -> Option<f32> {
    let h = (content + 2.0 * MARGIN).clamp(MIN_HEIGHT, MAX_HEIGHT).ceil();
    ((h - last).abs() > 1.0).then_some(h)
}

/// Which of output, apps, microphone to draw.
pub fn section_visible(s: &Snapshot) -> [bool; 3] {
    [!s.sinks.is_empty(), !s.streams.is_empty(), !s.sources.is_empty()]
}

/// Slider key -> volume for every target in the snapshot.
fn volumes(s: &Snapshot) -> HashMap<String, u8> {
    let sinks = s.sinks.iter().map(|d| (format!("sink:{}", d.name), d.volume));
    let sources = s.sources.iter().map(|d| (format!("source:{}", d.name), d.volume));
    let streams = s.streams.iter().map(|st| (format!("stream:{}", st.index), st.volume));
    sinks.chain(sources).chain(streams).collect()
}

/// How long a released slider keeps showing the user's value while the snapshot disagrees
/// (pactl rounding, a failed command, or an outside change).
const HOLD: Duration = Duration::from_secs(1);

/// Whether a slider override stays: not once the snapshot agrees or the target is gone;
/// yes while held; otherwise for `HOLD` after the last change.
fn keep_override(value: u8, set_at: Instant, current: Option<u8>, held: bool, now: Instant) -> bool {
    match current {
        None => false,
        Some(c) if c == value => false,
        _ => held || now.duration_since(set_at) < HOLD,
    }
}

/// Values the user set (with when), shown instead of the snapshot until the worker catches up.
#[derive(Default)]
struct Sliders {
    set: HashMap<String, (u8, Instant)>,
    held: Option<String>,
}

pub struct App {
    focused: bool,
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    tx: Sender<Cmd>,
    rx: Receiver<Status>,
    status: Status,
    meter: Option<Meter>,
    player: Arc<Mutex<Option<NowPlaying>>>,
    icon_tx: Sender<String>,
    icon_rx: Receiver<(String, Option<ColorImage>)>,
    /// Requested keys; None until loaded (or when there is no icon).
    icons: HashMap<String, Option<TextureHandle>>,
    /// Slider key -> value the user set, shown instead of the snapshot until the worker catches up.
    sliders: Sliders,
    /// Last inner height requested from the compositor.
    height: f32,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = worker::spawn(ctx.clone());
        let (icon_tx, icon_rx) = icons::spawn_loader(ctx.clone());
        App {
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            tx,
            rx,
            status: Status::Loading,
            meter: None,
            player: player::spawn(ctx),
            icon_tx,
            icon_rx,
            icons: HashMap::new(),
            sliders: Sliders::default(),
            height: START_HEIGHT,
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            if sway_focus::closes_on_blur(click_to_focus, false, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }

    fn drain(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        while let Ok(s) = self.rx.try_recv() {
            self.status = s;
            changed = true;
        }
        if changed {
            let want = match &self.status {
                Status::Ready(s) => {
                    for st in &s.streams {
                        if !st.icon_key.is_empty() && !self.icons.contains_key(&st.icon_key) {
                            self.icons.insert(st.icon_key.clone(), None);
                            let _ = self.icon_tx.send(st.icon_key.clone());
                        }
                    }
                    meter_source(s)
                }
                _ => None,
            };
            if want != self.meter.as_ref().map(Meter::source) {
                self.meter = None; // parec on the old source goes away before the new one starts
                self.meter = want.and_then(|src| Meter::start(src, ctx.clone()));
            }
        }
        if !self.sliders.set.is_empty() {
            let now = Instant::now();
            let vols = match &self.status { Status::Ready(s) => volumes(s), _ => HashMap::new() };
            let held = self.sliders.held.clone();
            self.sliders.set.retain(|k, (v, t)| keep_override(*v, *t, vols.get(k).copied(), held.as_ref() == Some(k), now));
            // Wake up to drop released overrides the snapshot never confirms; stops once none are left.
            let due = self.sliders.set.iter().filter(|(k, _)| held.as_ref() != Some(*k)).map(|(_, (_, t))| *t + HOLD).min();
            if let Some(due) = due {
                ctx.request_repaint_after(due.saturating_duration_since(now));
            }
        }
        while let Ok((key, img)) = self.icon_rx.try_recv() {
            let tex = img.map(|i| ctx.load_texture(&key, i, egui::TextureOptions::LINEAR));
            self.icons.insert(key, tex);
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let t = rustop_common::cur();
        let now = self.player.lock().ok().and_then(|p| p.clone());
        if let Some(np) = now {
            heading(ui, "NOW PLAYING");
            ui.horizontal(|ui| {
                let text = match (np.artist.is_empty(), np.title.is_empty()) {
                    (true, true) => "Unknown".into(),
                    (true, _) => np.title.clone(),
                    (_, true) => np.artist.clone(),
                    _ => format!("{} — {}", np.artist, np.title),
                };
                left(ui, 96.0, |ui| ui.add(Label::new(text).truncate()));
                let play = if np.playing { "\u{f03e4}" } else { "\u{f040a}" };
                for (glyph, verb) in [("\u{f04ae}", "previous"), (play, "play-pause"), ("\u{f04ad}", "next")] {
                    if ui.add(Button::new(RichText::new(glyph).size(18.0)).frame(false)).clicked() {
                        player::control(verb);
                    }
                }
            });
            ui.add_space(8.0);
        }

        let s = match &self.status {
            Status::Loading => {
                for h in ["OUTPUT", "APPS", "MICROPHONE"] {
                    heading(ui, h);
                }
                footer(ui);
                return;
            }
            Status::Unreachable => {
                ui.label(RichText::new("Audio server not reachable").color(t.warn));
                footer(ui);
                return;
            }
            Status::Ready(s) => s,
        };
        let [out, apps, mic] = section_visible(s);
        let (tx, sliders) = (&self.tx, &mut self.sliders);
        let send = |c: Cmd| {
            let _ = tx.send(c);
        };

        if out {
            heading(ui, "OUTPUT");
            if let Some(d) = s.sinks.iter().find(|d| d.name == s.default_sink) {
                let (mute, vol) = volume_row(ui, sliders, format!("sink:{}", d.name), [SPEAKER, SPEAKER_OFF], d.mute, d.volume);
                if mute {
                    send(Cmd::SinkMute(d.name.clone(), !d.mute));
                }
                if let Some(v) = vol {
                    send(Cmd::SinkVolume(d.name.clone(), v));
                }
            }
            for d in &s.sinks {
                let card = s.cards.iter().find(|c| Some(&c.name) == d.card.as_ref() && !c.profiles.is_empty());
                ui.horizontal(|ui| {
                    let is_default = d.name == s.default_sink;
                    let text = format!("{} {}", if is_default { "●" } else { "○" }, d.label);
                    let r = left(ui, 28.0, |ui| ui.add(Button::selectable(is_default, text).truncate()))
                        .on_hover_text(&d.label);
                    if r.clicked() && !is_default {
                        send(Cmd::DefaultSink(d.name.clone()));
                    }
                    if let Some(card) = card {
                        ui.menu_button("⋯", |ui| {
                            for p in &card.profiles {
                                if ui.selectable_label(p.name == card.active, &p.description).clicked() {
                                    send(Cmd::Profile(card.name.clone(), p.name.clone()));
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text("Profile");
                    }
                });
            }
            ui.add_space(8.0);
        }

        if apps {
            heading(ui, "APPS");
            for st in &s.streams {
                ui.horizontal(|ui| {
                    match self.icons.get(&st.icon_key) {
                        Some(Some(tex)) => {
                            let size = icons::SIZE as f32;
                            ui.add(egui::Image::from_texture(tex).fit_to_exact_size(vec2(size, size)));
                        }
                        _ => {
                            ui.label(RichText::new(icons::fallback_glyph(&st.icon_key)).size(18.0));
                        }
                    }
                    left(ui, 130.0, |ui| ui.add(Label::new(&st.label).truncate()));
                    let current = s.sinks.iter().find(|d| d.index == st.sink);
                    ComboBox::from_id_salt(("route", st.index))
                        .selected_text(current.map_or("?", |d| d.label.as_str()))
                        .width(120.0)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for d in &s.sinks {
                                if ui.selectable_label(d.index == st.sink, &d.label).clicked() && d.index != st.sink {
                                    send(Cmd::MoveStream(st.index, d.name.clone()));
                                }
                            }
                        })
                        .response
                        .on_hover_text(current.map_or("", |d| d.label.as_str()));
                });
                let (mute, vol) = volume_row(ui, sliders, format!("stream:{}", st.index), [SPEAKER, SPEAKER_OFF], st.mute, st.volume);
                if mute {
                    send(Cmd::StreamMute(st.index, !st.mute));
                }
                if let Some(v) = vol {
                    send(Cmd::StreamVolume(st.index, v));
                }
            }
            ui.add_space(8.0);
        }

        if mic {
            heading(ui, "MICROPHONE");
            let current = s.sources.iter().find(|d| d.name == s.default_source);
            let label = current.map_or("Choose a microphone", |d| d.label.as_str());
            ComboBox::from_id_salt("mic")
                .selected_text(label)
                .width(ui.available_width() - 8.0)
                .truncate()
                .show_ui(ui, |ui| {
                    for o in &s.sources {
                        if ui.selectable_label(o.name == s.default_source, &o.label).clicked() && o.name != s.default_source {
                            send(Cmd::DefaultSource(o.name.clone()));
                        }
                    }
                })
                .response
                .on_hover_text(label);
        }
        // meter_source is Some exactly when the default is one of `sources`.
        if mic && let Some(d) = current_source(s) {
            let (mute, vol) = volume_row(ui, sliders, format!("source:{}", d.name), [MIC, MIC_OFF], d.mute, d.volume);
            if mute {
                send(Cmd::SourceMute(d.name.clone(), !d.mute));
            }
            if let Some(v) = vol {
                send(Cmd::SourceVolume(d.name.clone(), v));
            }
            let level = self.meter.as_ref().map_or(0.0, Meter::level);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            ui.painter().rect_filled(rect, 3.0, t.surface);
            let mut fill = rect;
            fill.set_width(rect.width() * level);
            ui.painter().rect_filled(fill, 3.0, t.on(t.surface, if level > 0.8 { t.warn } else { t.green }));
            ui.add_space(8.0);
        }
        footer(ui);
    }
}

fn current_source(s: &Snapshot) -> Option<&crate::pa::Device> {
    meter_source(s).and_then(|n| s.sources.iter().find(|d| d.name == n))
}

fn heading(ui: &mut Ui, text: &str) {
    let t = rustop_common::cur();
    ui.label(RichText::new(text).size(11.0).strong().color(t.dim));
}

/// Lays `add` out left-aligned in the row's width minus `reserve` px, so it truncates.
fn left<R>(ui: &mut Ui, reserve: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2((ui.available_width() - reserve).max(40.0), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(size.x);
        add(ui)
    })
    .inner
}

/// Mute toggle, slider and percent; returns (mute clicked, new volume).
fn volume_row(ui: &mut Ui, sliders: &mut Sliders, key: String, glyphs: [&str; 2], muted: bool, volume: u8) -> (bool, Option<u8>) {
    let t = rustop_common::cur();
    ui.horizontal(|ui| {
        let (glyph, color, tip) = if muted { (glyphs[1], t.red, "Unmute") } else { (glyphs[0], t.text, "Mute") };
        let mute = ui.add(Button::new(RichText::new(glyph).size(18.0).color(color)).frame(false)).on_hover_text(tip).clicked();
        let mut v = sliders.set.get(&key).map_or(volume.min(100), |(v, _)| *v);
        ui.spacing_mut().slider_width = (ui.available_width() - 48.0).max(40.0);
        let r = ui.add(Slider::new(&mut v, 0..=100).show_value(false));
        ui.label(format!("{v}%"));
        if r.changed() {
            sliders.set.insert(key.clone(), (v, Instant::now()));
        }
        if r.dragged() {
            sliders.held = Some(key);
        } else if sliders.held.as_ref() == Some(&key) {
            sliders.held = None;
            // logic() already ran this frame with the slider held, so it scheduled no wake-up.
            ui.ctx().request_repaint_after(HOLD);
        }
        (mute, r.changed().then_some(v))
    })
    .inner
}

fn footer(ui: &mut Ui) {
    ui.separator();
    if ui.add(Button::new("Open pavucontrol").frame(false)).clicked() {
        if let Ok(mut c) = Command::new("pavucontrol")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        }
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        self.drain(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        let content = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN))
            .show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.draw(ui)).content_size.y)
            .inner;
        // Content height doesn't depend on the window height, so one resize settles it.
        if let Some(h) = fit_height(content, self.height) {
            self.height = h;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(WIDTH, h)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pa::parse_snapshot;

    #[test]
    fn sections_from_fixture_and_empty() {
        let s = parse_snapshot(
            include_str!("testdata/info.json"),
            include_str!("testdata/sinks.json"),
            include_str!("testdata/sources.json"),
            include_str!("testdata/sink-inputs.json"),
            include_str!("testdata/source-outputs.json"),
            include_str!("testdata/cards.json"),
        )
        .unwrap();
        assert_eq!(section_visible(&s), [true, true, true]);
        assert_eq!(section_visible(&Snapshot::default()), [false, false, false]);
        let monitor = Snapshot { default_source: format!("{}.monitor", s.default_sink), ..s };
        assert_eq!(section_visible(&monitor), [true, true, true]);
        assert_eq!(current_source(&monitor), None);
        let no_mics = Snapshot { sources: vec![], ..monitor };
        assert_eq!(section_visible(&no_mics), [true, true, false]);
    }

    #[test]
    fn override_keep_rules() {
        let t = Instant::now();
        let later = t + Duration::from_millis(1500);
        assert!(!keep_override(50, t, Some(50), false, t), "caught up");
        assert!(keep_override(50, t, Some(35), false, t + Duration::from_millis(500)), "lagging");
        assert!(!keep_override(50, t, Some(56), false, later), "never confirmed");
        assert!(keep_override(50, t, Some(35), true, later), "still dragging");
        assert!(!keep_override(50, t, None, true, t), "target gone");
    }

    #[test]
    fn fits_height_with_cap_and_deadband() {
        assert_eq!(fit_height(300.0, START_HEIGHT), Some(324.0));
        assert_eq!(fit_height(300.5, 324.0), None, "within 1 px");
        assert_eq!(fit_height(2000.0, 324.0), Some(MAX_HEIGHT));
        assert_eq!(fit_height(0.0, 324.0), Some(MIN_HEIGHT));
    }
}
