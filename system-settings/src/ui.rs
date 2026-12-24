use crate::pages::{self, Page};
use eframe::egui::{self, Align, Button, Label, Layout, RichText, UiBuilder, vec2, widget_style::WidgetState};
use rustop_common::bar;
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
        App {
            page: page.unwrap_or(Page::ALL[0]),
            picker: Picker::new(&cc.egui_ctx),
            layout: bar::load(&file).unwrap_or_default(),
            layout_changed: flag_on_change(&cc.egui_ctx, file),
            asked: flag_on_change(&cc.egui_ctx, pages::request_file()),
            error: None,
            detached: Cell::new(false),
        }
    }

    fn themes(&mut self, ui: &mut egui::Ui) {
        self.picker.show(ui);
    }

    fn statusbar(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let hint = "What the bar shows. To move things, right-click an empty part of the bar and pick Rearrange. An item with nothing to show, like an empty tray, stays off the bar until it has.";
        ui.add(Label::new(RichText::new(hint).color(t.dim)).wrap());
        if let Some(e) = &self.error {
            ui.colored_label(t.error, e);
        }
        let mut change = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (side, items) in ["Left side", "Right side"].into_iter().zip(self.layout.sides()) {
                ui.add_space(10.0);
                ui.colored_label(t.subtle, side);
                ui.add_space(2.0);
                for &item in items {
                    let on = !self.layout.hidden.contains(&item);
                    ui.horizontal(|ui| {
                        ui.set_height(28.0);
                        let switch = rustop_common::toggle(ui, on, item.name());
                        let name = ui.add(Label::new(RichText::new(item.name()).color(if on { t.text } else { t.dim })).sense(egui::Sense::click()));
                        if switch.clicked() || name.clicked() {
                            change = Some((item, !on));
                        }
                    });
                }
            }
        });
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
        if self.layout_changed.swap(false, Ordering::Relaxed) {
            self.layout = bar::load(&bar::path()).unwrap_or_default();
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
                    Page::Themes => self.themes(ui),
                    Page::Statusbar => self.statusbar(ui),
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
