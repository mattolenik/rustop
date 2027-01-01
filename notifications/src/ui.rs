//! Drawing the bubble stack and the panel. Reports what was clicked; never changes the store.

use crate::store::{CRITICAL, Image, Notification, Store};
use crate::text;
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Button, Color32, ColorImage, FontId, Layout, Rect, Response, RichText, ScrollArea, Sense, Stroke, TextFormat, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2};
use rustop_common::layer::input::released_on;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Hidden = 0,
    Bubbles = 1,
    Panel = 2,
}

#[derive(Debug, PartialEq)]
pub enum Act {
    Invoke(u32, String),
    Hide(u32),
    Dismiss(u32),
    Clear,
    ToggleDnd,
    ClosePanel,
}

/// One pass's output: content height, bubble rects (the input region), hovered bubble, clicks.
#[derive(Default)]
pub struct Frame {
    pub height: f32,
    pub regions: Vec<Rect>,
    pub hovered: Option<u32>,
    pub acts: Vec<Act>,
}

/// Image textures by notification id, with the image they were made from.
#[derive(Default)]
pub struct Textures(HashMap<u32, (Arc<Image>, TextureHandle)>);

const MAX_BUBBLES: usize = 5;
const GAP: f32 = 10.0;
const PAD: f32 = 12.0;
const ICON: f32 = crate::dbus::ICON as f32;
/// Tallest the panel gets before it scrolls.
const PANEL_MAX: f32 = 900.0;
const CLOSE: &str = "\u{f0156}";
const DND_ON: &str = "\u{f009b}";
const DND_OFF: &str = "\u{f009a}";

pub fn draw(ctx: &egui::Context, store: &Store, mode: Mode, tex: &mut Textures, now: i64) -> Frame {
    let mut f = Frame::default();
    tex.0.retain(|id, _| store.items.iter().any(|n| n.id == *id));
    ctx.root_ui(|ui| {
        if mode == Mode::Panel {
            // Lay out against the panel's full height, not the surface's current one, which
            // is what this pass measures.
            let max = Rect::from_min_size(ui.max_rect().min, egui::vec2(ui.max_rect().width(), PANEL_MAX));
            ui.scope_builder(UiBuilder::new().max_rect(max), |ui| panel(ui, store, tex, now, &mut f));
        } else {
            ui.spacing_mut().item_spacing.y = GAP;
            for n in store.bubbles().take(MAX_BUBBLES) {
                let r = card(ui, n, false, tex, now, &mut f);
                f.regions.push(r.rect);
            }
        }
        f.height = ui.min_rect().bottom();
    });
    f
}

fn panel(ui: &mut Ui, store: &Store, tex: &mut Textures, now: i64, f: &mut Frame) {
    let t = rustop_common::cur();
    egui::Frame::new().fill(t.bg).stroke(Stroke::new(1.0, t.raised)).corner_radius(8.0).inner_margin(PAD).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Notifications").size(16.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (glyph, color) = if store.dnd { (DND_ON, t.warn) } else { (DND_OFF, t.dim) };
                if released_on(ui.add(Button::new(RichText::new(format!("{glyph} Do not disturb")).color(color)).frame(false))).clicked() {
                    f.acts.push(Act::ToggleDnd);
                }
                if !store.items.is_empty() && released_on(ui.add(Button::new(RichText::new("Clear all").color(t.accent)).frame(false))).clicked() {
                    f.acts.push(Act::Clear);
                }
            });
        });
        ui.add_space(6.0);
        if store.items.is_empty() {
            ui.label(RichText::new("No notifications").color(t.dim));
            return;
        }
        ScrollArea::vertical().max_height(PANEL_MAX - 2.0 * PAD - 40.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for n in store.items.iter().rev() {
                card(ui, n, true, tex, now, f);
            }
        });
    });
}

/// One notification. Left click runs its default action (else hides the bubble), right click dismisses.
fn card(ui: &mut Ui, n: &Notification, in_panel: bool, tex: &mut Textures, now: i64, f: &mut Frame) -> Response {
    let img = n.n.image.as_ref().map(|img| texture(ui.ctx(), tex, n.id, img));
    let t = rustop_common::cur();
    let border = if n.n.urgency >= CRITICAL { t.error } else { t.raised };
    let fill = if in_panel { t.surface } else { t.bg };
    let dim = t.on(fill, t.dim);
    // A sensing scope registers the card before its children, so buttons on it still get clicks.
    let res = ui.scope_builder(UiBuilder::new().id_salt(n.id).sense(Sense::click()), |ui| {
        egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, border)).corner_radius(8.0).inner_margin(PAD).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if in_panel {
                // Buttons are `surface` by default, which is this card's own fill.
                ui.visuals_mut().widgets.inactive.weak_bg_fill = t.raised;
            }
            ui.horizontal_top(|ui| {
                if let Some(id) = img {
                    ui.add(egui::Image::new((id, Vec2::splat(ICON))));
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&n.n.app_name).color(dim).size(13.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if in_panel && released_on(ui.add(Button::new(RichText::new(CLOSE).color(dim)).frame(false))).clicked() {
                                f.acts.push(Act::Dismiss(n.id));
                            }
                            ui.label(RichText::new(text::when(n.at, now)).color(dim).size(13.0));
                        });
                    });
                    if !n.n.summary.is_empty() {
                        rows(ui, &n.n.summary, 15.0, t.text, 2);
                    }
                    if !n.n.body.is_empty() {
                        rows(ui, &n.n.body, 14.0, t.on(fill, t.subtle), if in_panel { 8 } else { 4 });
                    }
                    let buttons: Vec<_> = n.n.actions.iter().filter(|(k, _)| k != "default").collect();
                    if !buttons.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for (k, label) in buttons {
                                if released_on(ui.button(if label.is_empty() { k } else { label })).clicked() {
                                    f.acts.push(Act::Invoke(n.id, k.clone()));
                                    if in_panel {
                                        f.acts.push(Act::ClosePanel);
                                    }
                                }
                            }
                        });
                    }
                });
            });
        });
    });
    let r = released_on(res.response);
    if r.contains_pointer() {
        f.hovered = Some(n.id);
    }
    if r.clicked() {
        if n.n.default_action() {
            f.acts.push(Act::Invoke(n.id, "default".into()));
            if in_panel {
                f.acts.push(Act::ClosePanel);
            }
        } else if !in_panel {
            f.acts.push(Act::Hide(n.id));
        }
    }
    if r.secondary_clicked() {
        f.acts.push(Act::Dismiss(n.id));
    }
    r
}

/// `s` wrapped to the available width, at most `max_rows` rows, ending in … if cut.
fn rows(ui: &mut Ui, s: &str, size: f32, color: Color32, max_rows: usize) {
    let mut job = LayoutJob::single_section(s.to_owned(), TextFormat::simple(FontId::proportional(size), color));
    job.wrap = TextWrapping { max_width: ui.available_width(), max_rows, break_anywhere: false, overflow_character: Some('…') };
    ui.label(job);
}

fn texture(ctx: &egui::Context, tex: &mut Textures, id: u32, img: &Arc<Image>) -> egui::TextureId {
    let fresh = |img: &Arc<Image>| {
        let c = ColorImage::from_rgba_premultiplied(img.size, &img.rgba);
        (img.clone(), ctx.load_texture(format!("n{id}"), c, TextureOptions::LINEAR))
    };
    let e = tex.0.entry(id).or_insert_with(|| fresh(img));
    if !Arc::ptr_eq(&e.0, img) {
        *e = fresh(img); // replaced with a new image
    }
    e.1.id()
}
