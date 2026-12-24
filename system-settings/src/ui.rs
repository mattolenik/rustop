use crate::pages::{self, Page};
use crate::windows::{self, Windows};
use eframe::egui::{self, Align, Button, Label, Layout, RichText, UiBuilder, vec2, widget_style::WidgetState};
use rustop_common::bar::{self, Item};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use theme_panel::ui::Picker;

const MARGIN: f32 = 12.0;
/// Width of the list of pages.
const SIDE: f32 = 190.0;
pub const WIDTH: f32 = 860.0;
/// The sway rule sizes the window the same.
pub const HEIGHT: f32 = 640.0;

pub struct App {
    page: Page,
    /// The Themes page: the popup's picker.
    picker: Picker,
    /// The bar's layout as last read or saved, for the Status bar page.
    layout: bar::Layout,
    /// The layout file changed: the bar rearranged, or another program wrote it.
    layout_changed: Arc<AtomicBool>,
    /// A second launch left a page to show.
    asked: Arc<AtomicBool>,
    /// A change that could not be saved.
    error: Option<String>,
    /// The Detach button was used (one-way): the window is a tiled column now.
    detached: Cell<bool>,
    /// The item whose name is being dragged in the Status bar page's list.
    dragging: Option<Item>,
    /// Tells the bar which item the pointer is on in that list.
    bar: crate::remote::BarLink,
    /// The Windows page: its settings and whether sway's config includes their file, once sway
    /// has been asked for its config; then an error from asking, or from saving.
    windows: Option<(Windows, bool)>,
    windows_error: Option<String>,
    asked_sway: std::sync::mpsc::Receiver<Result<String, String>>,
    sway: rustop_common::sway::Commander,
}

/// A flag that a change to `path` sets, with a repaint.
fn flag_on_change(ctx: &egui::Context, path: std::path::PathBuf) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let (set, ctx) = (flag.clone(), ctx.clone());
    rustop_common::watch_path(path, move || {
        set.store(true, Ordering::Relaxed);
        ctx.request_repaint();
    });
    flag
}

impl App {
    pub fn new(cc: &eframe::CreationContext, page: Option<Page>) -> App {
        // Font, visuals, and a repaint on every theme change. Once per process.
        rustop_common::init(&cc.egui_ctx);
        let file = bar::path();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir); // the watch is on the folder
        }
        // A request from before this window is not for it.
        pages::take_request(&pages::request_file());
        // The Windows page starts from what sway's config says (`-p` prints the text itself).
        let (answer, asked_sway) = std::sync::mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = answer.send(rustop_common::run(&["swaymsg", "-p", "-t", "get_config"], std::time::Duration::from_secs(5)));
            ctx.request_repaint();
        });
        App {
            page: page.unwrap_or(Page::ALL[0]),
            picker: Picker::new(&cc.egui_ctx),
            layout: bar::load(&file).unwrap_or_default(),
            layout_changed: flag_on_change(&cc.egui_ctx, file),
            asked: flag_on_change(&cc.egui_ctx, pages::request_file()),
            error: None,
            detached: Cell::new(false),
            dragging: None,
            bar: crate::remote::BarLink::new(bar::socket_path()),
            windows: None,
            windows_error: None,
            asked_sway,
            sway: rustop_common::sway::Commander::new("system-settings"),
        }
    }

    fn themes(&mut self, ui: &mut egui::Ui) {
        self.picker.show(ui);
    }

    fn windows(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        if let Some(e) = &self.windows_error {
            ui.add(Label::new(RichText::new(e).color(t.error)).wrap());
        }
        let Some((now, included)) = self.windows else { return };
        let mut w = now;
        let row = |ui: &mut egui::Ui, name: &str, control: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                ui.set_height(34.0);
                ui.allocate_ui_with_layout(vec2(250.0, 34.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(250.0);
                    ui.label(RichText::new(name).color(t.text));
                });
                control(ui);
            });
        };
        let pixels = |ui: &mut egui::Ui, value: &mut u32, max: u32, step: f64| {
            ui.spacing_mut().slider_width = 260.0;
            ui.add(egui::Slider::new(value, 0..=max).step_by(step).suffix(" px"));
        };
        ui.add_space(4.0);
        // Two borders make the space, so it is an even number.
        row(ui, "Space between windows", &mut |ui| pixels(ui, &mut w.between, windows::BETWEEN_MAX, 2.0));
        row(ui, "Corner radius", &mut |ui| pixels(ui, &mut w.radius, windows::RADIUS_MAX, 1.0));
        row(ui, "Space under the status bar", &mut |ui| {
            if rustop_common::toggle(ui, w.bar_gap, "the space under the status bar").clicked() {
                w.bar_gap = !w.bar_gap;
            }
            ui.label(RichText::new("as wide as between windows").color(t.dim));
        });
        if !included {
            ui.add_space(12.0);
            let line = format!("include {}", rustop_common::windows_conf().display());
            let note = format!("These apply at once, but sway forgets them when it reloads: its config does not include the file they are kept in. Add this line to it, below its own border, gaps and corner_radius lines:\n{line}");
            ui.add(Label::new(RichText::new(note).color(t.warn)).wrap());
        }
        if w != now {
            self.windows = Some((w, included));
            // Kept first, then shown: a reload of sway must not bring back what was there before.
            self.windows_error = rustop_common::write_atomic(&rustop_common::windows_conf(), w.conf()).err().map(|e| format!("Could not save the settings: {e}"));
            for cmd in w.commands(now) {
                self.sway.run(cmd);
            }
        }
    }

    fn statusbar(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let hint = "What the bar shows, and where. Drag a name to move its item, also to the other side; the bar follows, and this list follows a drag on the bar (right-click an empty part of it and pick Rearrange). An item with nothing to show, like an empty tray, stays off the bar until it has.";
        ui.add(Label::new(RichText::new(hint).color(t.dim)).wrap());
        if let Some(e) = &self.error {
            ui.colored_label(t.error, e);
        }
        let sides = self.layout.sides().map(<[Item]>::to_vec);
        let (mut change, mut dragging, mut pointed) = (None, self.dragging, None);
        // The middle of each row and of the heading between the sides, for the drag.
        let (mut rows, mut boundary) = (Vec::new(), 0.0);
        let pointer = ui.input(|i| i.pointer.latest_pos().filter(|_| i.pointer.primary_down()));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (n, (side, items)) in ["Left side", "Right side"].into_iter().zip(&sides).enumerate() {
                ui.add_space(10.0);
                let heading = ui.colored_label(t.subtle, side);
                if n == 1 {
                    boundary = heading.rect.center().y;
                }
                ui.add_space(2.0);
                for &item in items {
                    let on = !self.layout.hidden.contains(&item);
                    let lifted = dragging == Some(item);
                    let fill = if lifted { t.raised } else { t.bg };
                    let under = ui.painter().add(egui::Shape::Noop);
                    let row = ui.horizontal(|ui| {
                        ui.set_height(28.0);
                        let switch = rustop_common::toggle(ui, on, item.name());
                        // Filled in below while the pointer is on the item: painted first, it is under the name.
                        let lit = ui.painter().add(egui::Shape::Noop);
                        // Only the name takes a drag, and shows the hand; a click on it is the switch's.
                        let text = RichText::new(item.name()).color(t.on(t.raised, if on { t.text } else { t.dim }));
                        let name = ui.add(Label::new(text).selectable(false).sense(egui::Sense::click_and_drag())).on_hover_cursor(egui::CursorIcon::PointingHand);
                        // The pointer on the switch or the name is on the item; a drag keeps its item.
                        if lifted || (dragging.is_none() && ui.rect_contains_pointer(switch.rect.union(name.rect))) {
                            pointed = Some(item);
                            ui.painter().set(lit, egui::epaint::RectShape::filled(name.rect.expand2(vec2(5.0, 3.0)), 5.0, t.raised));
                        }
                        if switch.clicked() || name.clicked() {
                            change = Some((item, !on));
                        }
                        if name.drag_started_by(egui::PointerButton::Primary) {
                            dragging = Some(item);
                        }
                    });
                    let rect = row.response.rect.with_max_x(ui.max_rect().right());
                    rows.push((item, rect.center().y));
                    if lifted {
                        ui.painter().set(under, egui::epaint::RectShape::filled(rect.expand2(vec2(4.0, 1.0)), 5.0, fill));
                    }
                }
            }
            // Near the top or bottom edge a drag scrolls the list, so every place can be reached.
            if let (Some(_), Some(p)) = (dragging, pointer) {
                let view = ui.clip_rect();
                let pull = (view.top() + 24.0 - p.y).max(0.0) - (p.y - (view.bottom() - 24.0)).max(0.0);
                if pull != 0.0 {
                    ui.scroll_with_delta(vec2(0.0, pull.clamp(-12.0, 12.0)));
                    ui.ctx().request_repaint();
                }
            }
        });
        if let Some(item) = dragging {
            match pointer {
                Some(p) => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    if let Some(forward) = pages::drag_step(&self.layout, item, p.y, &rows, boundary)
                        && pages::step(&mut self.layout, item, forward)
                    {
                        // Saved at every step: the bar follows the drag.
                        self.error = bar::save(&bar::path(), &self.layout).err().map(|e| format!("Could not save the bar's layout: {e}"));
                        ui.ctx().request_repaint(); // one step a frame
                    }
                }
                None => dragging = None,
            }
        }
        self.dragging = dragging;
        // The bar lights the same item, for as long as the pointer is on it here.
        self.bar.highlight(pointed);
        if let Some((item, shown)) = change {
            match pages::set_shown(&bar::path(), item, shown) {
                Ok(layout) => (self.layout, self.error) = (layout, None),
                Err(e) => self.error = Some(format!("Could not save the bar's layout: {e}")),
            }
        }
    }
}

impl eframe::App for App {
    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    // A window of its own, not a popup: it stays open when the focus leaves, and Escape does nothing.
    fn logic(&mut self, _: &egui::Context, _: &mut eframe::Frame) {
        self.picker.sync();
        // Not under a drag here: its steps are what the file holds, and the next one saves over it.
        if self.dragging.is_none() && self.layout_changed.swap(false, Ordering::Relaxed) {
            self.layout = bar::load(&bar::path()).unwrap_or_default();
        }
        if let Ok(config) = self.asked_sway.try_recv() {
            let file = rustop_common::windows_conf();
            match config {
                // The file's lines come after the config's own, as where it is included.
                Ok(config) => {
                    let kept = std::fs::read_to_string(&file).unwrap_or_default();
                    self.windows = Some((Windows::parse(&format!("{config}\n{kept}")), windows::included(&config, &file)));
                }
                Err(e) => self.windows_error = Some(format!("Could not ask sway for its config: {e}")),
            }
        }
        if self.asked.swap(false, Ordering::Relaxed)
            && let Some(page) = pages::take_request(&pages::request_file())
        {
            self.page = page;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN)).show(ui, |ui| {
            let full = ui.available_rect_before_wrap();
            let (side, main) = full.split_left_right_at_x(full.left() + SIDE);
            ui.scope_builder(UiBuilder::new().max_rect(side.with_max_x(side.right() - MARGIN)), |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(32.0); // the window buttons', so both titles sit on one line
                    ui.label(RichText::new("System settings").size(17.0));
                });
                ui.add_space(8.0);
                for page in Page::ALL {
                    if row(ui, page.title(), page == self.page).clicked() {
                        self.page = page;
                    }
                }
            });
            ui.painter().vline(side.right(), full.y_range(), (1.0, t.raised));
            ui.scope_builder(UiBuilder::new().max_rect(main.with_min_x(main.left() + MARGIN)), |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(32.0);
                    ui.label(RichText::new(self.page.title()).size(17.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        rustop_common::window_buttons(ui, "system-settings", &self.detached);
                    });
                });
                ui.add_space(8.0);
                match self.page {
                    Page::Themes => {
                        self.bar.highlight(None); // the list is not on screen
                        self.themes(ui)
                    }
                    Page::Statusbar => self.statusbar(ui),
                    Page::Windows => {
                        self.bar.highlight(None);
                        self.windows(ui)
                    }
                }
            });
        });
    }

    /// Waits for the last theme pick to reach themed.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.picker.finish();
    }
}

/// A page's row in the list. The palette is read on every draw; neither it nor a colour is ever stored.
fn row(ui: &mut egui::Ui, name: &str, selected: bool) -> egui::Response {
    let t = rustop_common::cur();
    // egui knows the coming button's state beforehand, so the text can suit the fill under it.
    let state = ui.ctx().read_response(ui.next_auto_id()).map(|r| r.widget_state()).unwrap_or_default();
    let fill = if selected || state != WidgetState::Inactive { t.raised } else { t.bg };
    let text = RichText::new(name).color(t.on(fill, if selected { t.accent } else { t.text }));
    ui.add(Button::new(text).fill(fill).min_size(vec2(ui.available_width(), 30.0)))
}
