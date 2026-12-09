use crate::meter::{Meter, meter_source};
use crate::pa::Snapshot;
use crate::player::{self, NowPlaying};
use crate::worker::{self, Cmd, Status};
use crate::{icons, sway_focus, theme};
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
use std::time::Instant;

const SPEAKER: &str = "\u{f057e}";
const SPEAKER_OFF: &str = "\u{f075f}";
const MIC: &str = "\u{f036c}";
const MIC_OFF: &str = "\u{f036d}";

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

/// Drops overrides the new snapshot has caught up with or whose target is gone.
/// shortcut: an outside change landing in the same refresh as ours leaves the override stuck
/// until the next change to that target; add a command sequence number if that shows up.
fn prune(overrides: &mut HashMap<String, u8>, new: &HashMap<String, u8>) {
    overrides.retain(|k, v| new.get(k).is_some_and(|n| n != v));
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
    sliders: HashMap<String, u8>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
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
            sliders: HashMap::new(),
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
            if let Status::Ready(snap) = &s {
                prune(&mut self.sliders, &volumes(snap));
            }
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
        while let Ok((key, img)) = self.icon_rx.try_recv() {
            let tex = img.map(|i| ctx.load_texture(&key, i, egui::TextureOptions::LINEAR));
            self.icons.insert(key, tex);
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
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
                for (glyph, verb) in [("\u{f04ae}", "previous"), ("\u{f040e}", "play-pause"), ("\u{f04ad}", "next")] {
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
                ui.label(RichText::new("Audio server not reachable").color(theme::YELLOW));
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
            ui.painter().rect_filled(rect, 3.0, theme::SURFACE0);
            let mut fill = rect;
            fill.set_width(rect.width() * level);
            ui.painter().rect_filled(fill, 3.0, if level > 0.8 { theme::YELLOW } else { theme::GREEN });
            ui.add_space(8.0);
        }
        footer(ui);
    }
}

fn current_source(s: &Snapshot) -> Option<&crate::pa::Device> {
    meter_source(s).and_then(|n| s.sources.iter().find(|d| d.name == n))
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.0).strong().color(theme::OVERLAY0));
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
fn volume_row(ui: &mut Ui, sliders: &mut HashMap<String, u8>, key: String, glyphs: [&str; 2], muted: bool, volume: u8) -> (bool, Option<u8>) {
    ui.horizontal(|ui| {
        let (glyph, color, tip) = if muted { (glyphs[1], theme::RED, "Unmute") } else { (glyphs[0], theme::TEXT, "Mute") };
        let mute = ui.add(Button::new(RichText::new(glyph).size(18.0).color(color)).frame(false)).on_hover_text(tip).clicked();
        let mut v = sliders.get(&key).copied().unwrap_or(volume.min(100));
        ui.spacing_mut().slider_width = (ui.available_width() - 48.0).max(40.0);
        let r = ui.add(Slider::new(&mut v, 0..=100).show_value(false));
        ui.label(format!("{v}%"));
        if r.changed() {
            sliders.insert(key, v);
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
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(12.0))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.draw(ui));
            });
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
    fn overrides_persist_until_caught_up() {
        let m = |kv: &[(&str, u8)]| kv.iter().map(|(k, v)| (k.to_string(), *v)).collect::<HashMap<_, _>>();
        let mut o = m(&[("a", 50), ("b", 30), ("c", 10)]);
        // a: worker lagging (or mid-drag value), keep. b: caught up. c: gone.
        prune(&mut o, &m(&[("a", 35), ("b", 30)]));
        assert_eq!(o, m(&[("a", 50)]));
    }
}
