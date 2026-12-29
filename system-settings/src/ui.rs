use crate::pages::{self, Page};
use rustop_common::sway_settings::{self, Kind, Values};
use rustop_common::windows::{self, Windows};
use eframe::egui::color_picker::{Alpha, color_picker_hsva_2d, show_color_at};
use eframe::egui::{self, Align, Button, ecolor::Hsva, Label, Layout, RichText, UiBuilder, vec2, widget_style::WidgetState};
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
    /// The Windows page: its settings, as saved or, before anything was, as sway's config has
    /// them (once sway has answered); then an error from asking sway, or from saving.
    windows: Option<Windows>,
    windows_error: Option<String>,
    /// The Windows page's other settings: the ones that were set here, as saved.
    settings: Values,
    /// And all of them as sway's config has them, once sway has answered: what the page shows
    /// for a setting that was not set here. With the config's text, which some commands need.
    sway_config: Option<(Values, String)>,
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
            windows: windows::load(&windows::file()),
            windows_error: None,
            settings: sway_settings::load(&sway_settings::file()),
            sway_config: None,
            asked_sway,
            sway: rustop_common::sway::Commander::new("system-settings"),
        }
    }

    fn themes(&mut self, ui: &mut egui::Ui) {
        self.picker.show(ui);
    }

    fn windows(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let note = "Changes reach sway at once, and again at each login. One never changed here has its default, or what sway's config sets.";
        ui.add(Label::new(RichText::new(note).color(t.dim)).wrap());
        if let Some(e) = &self.windows_error {
            ui.add(Label::new(RichText::new(e).color(t.error)).wrap());
        }
        let Some(now) = self.windows else { return };
        let mut w = now;
        // The table's settings. One that was not set here shows what sway's config has, so there
        // are none to show until sway has answered.
        let shown = self.sway_config.as_ref().map(|(config, _)| self.settings.or(*config));
        let mut next = shown;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            section(ui, "Layout", |ui| {
                setting(ui, "Space between windows", "Drag it to resize the windows beside it", |ui| slider(ui, &mut w.between, 0, windows::BETWEEN_MAX, 1, " px"));
                setting(ui, "Space under the status bar", "As wide as the space between windows", |ui| {
                    if rustop_common::toggle(ui, w.bar_gap, "the space under the status bar").clicked() {
                        w.bar_gap = !w.bar_gap;
                    }
                });
                setting(ui, "Corner radius", "", |ui| slider(ui, &mut w.radius, 0, windows::RADIUS_MAX, 1, " px"));
                if let Some(next) = &mut next {
                    table(ui, "Layout", next);
                }
            });
            for group in ["Borders", "Pointer", "Effects"] {
                if group == "Effects" && next.is_none() {
                    continue;
                }
                section(ui, group, |ui| {
                    if group == "Borders" {
                        setting(ui, "Border thickness", "", |ui| slider(ui, &mut w.border, 0, windows::BORDER_MAX, 1, " px"));
                    }
                    if group == "Pointer" {
                        let hint = "Hold still this long and the windows rearrange";
                        setting(ui, "Window drag delay", hint, |ui| slider(ui, &mut w.drag_delay, windows::DRAG_DELAY_MIN, windows::DRAG_DELAY_MAX, 50, " ms"));
                    }
                    let Some(next) = &mut next else { return };
                    if group == "Borders" && w.border == 0 {
                        ui.disable(); // no border, so nothing for the rest to change
                    }
                    table(ui, group, next);
                });
            }
            ui.add_space(4.0);
        });
        if w != now {
            self.windows = Some(w);
            // Saved for themed, which sets the windows up again at the next login; sway is told now.
            self.windows_error = windows::save(&windows::file(), w).err().map(|e| format!("Could not save the settings: {e}"));
            for cmd in w.commands(Some(now)) {
                self.sway.run(cmd);
            }
        }
        if let (Some(next), Some(shown)) = (next, shown)
            && next != shown
        {
            // Only what was moved is saved: the rest stays sway's config's to set.
            for i in 0..next.0.len() {
                if (next.0[i], next.1[i]) != (shown.0[i], shown.1[i]) {
                    (self.settings.0[i], self.settings.1[i]) = (next.0[i], next.1[i]);
                }
            }
            self.windows_error = sway_settings::save(&sway_settings::file(), self.settings).err().map(|e| format!("Could not save the settings: {e}"));
            let config = self.sway_config.as_ref().map_or("", |(_, text)| text);
            for cmd in next.with_theme(&t).commands(Some(shown.with_theme(&t)), config) {
                self.sway.run(cmd);
            }
        }
    }

    fn statusbar(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let hint = "What the bar shows, and where. Drag a name to move its item, also to the other side; the bar follows. An item with nothing to show, like an empty tray, stays off the bar until it has.";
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
                card(ui, |ui| for &item in items {
                    let on = !self.layout.hidden.contains(&item);
                    let lifted = dragging == Some(item);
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
                        ui.painter().set(under, egui::epaint::RectShape::filled(rect.expand2(vec2(4.0, 1.0)), 5.0, t.raised));
                    }
                });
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

/// The rows of `sway_settings`' table under one heading.
fn table(ui: &mut egui::Ui, group: &str, next: &mut Values) {
    let now = *next;
    for (s, (value, place)) in sway_settings::SETTINGS.iter().zip(next.0.iter_mut().zip(&mut next.1)).filter(|(s, _)| s.group == group) {
        if !now.offers(s) {
            continue;
        }
        let v = value.get_or_insert(s.default);
        let hint = match s.key {
            "smart_corner_radius" => "Square corners if there is no space under the bar",
            "border_inset" => "Over the edges of the focused window only",
            "border_line" => "In place of the border; fainter under the pointer",
            "border_offset" => "The window's shape in the accent, showing above it; in place of the border and the line",
            _ => "",
        };
        setting(ui, s.label, hint, |ui| match s.kind {
            Kind::Switch => {
                if rustop_common::toggle(ui, *v > 0, &s.label.to_lowercase()).clicked() {
                    *v = (*v == 0).into();
                }
            }
            Kind::Range { min, max, step, unit } => slider(ui, v, min, max, step, unit),
            Kind::Colour => colour(ui, s.label, v, place, s.group == "Borders"),
        });
    }
}

/// A button that shows the colour and opens a picker for it, with the theme's colours above if
/// `presets`. One of those is kept by its `place` in the theme, so it changes with the theme; it
/// stays that when only made see-through, and any other change makes it a colour of its own.
fn colour(ui: &mut egui::Ui, label: &str, v: &mut u32, place: &mut Option<u8>, presets: bool) {
    let t = rustop_common::cur();
    if let Some(place) = *place {
        *v = sway_settings::theme_value(&t, place, *v);
    }
    let button = swatch(ui, *v, ui.spacing().interact_size, label, false);
    egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().slider_width = 275.0;
        if presets {
            ui.label(RichText::new("From the theme; changes with it").color(t.dim));
            egui::Grid::new("theme").min_col_width(0.0).spacing(vec2(5.0, 5.0)).show(ui, |ui| {
                for i in 0..16 {
                    let name = format!("base{i:02X}");
                    if swatch(ui, sway_settings::theme_value(&t, i, 0xff), vec2(30.0, 24.0), &name, *place == Some(i)).on_hover_text(&name).clicked() {
                        (*v, *place) = (sway_settings::theme_value(&t, i, *v), Some(i));
                    }
                    if i == 7 {
                        ui.end_row();
                    }
                }
            });
            ui.add_space(4.0);
        }
        // The picker's own numbers are kept while the colour is the one they gave: a grey has no
        // hue, so its slider would jump back at each step.
        let id = ui.scope_id().with("hsva");
        let kept: Option<(u32, Hsva)> = ui.data(|d| d.get_temp(id));
        let mut hsva = kept.filter(|(of, _)| of == v).map_or_else(|| Hsva::from_srgba_unmultiplied(v.to_be_bytes()), |(_, hsva)| hsva);
        let before = hsva.to_srgba_unmultiplied();
        if color_picker_hsva_2d(ui, &mut hsva, Alpha::OnlyBlend) {
            let after = hsva.to_srgba_unmultiplied();
            if after[..3] != before[..3] {
                (*v, *place) = (u32::from_be_bytes(after), None);
            } else {
                *v = *v & !0xff | u32::from(after[3]);
            }
            ui.data_mut(|d| d.insert_temp(id, (*v, hsva)));
        }
    });
}

/// A colour to click, `0xRRGGBBAA`.
fn swatch(ui: &mut egui::Ui, v: u32, size: egui::Vec2, label: &str, selected: bool) -> egui::Response {
    let t = rustop_common::cur();
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ColorWell, ui.is_enabled(), selected, label));
    let [r, g, b, a] = v.to_be_bytes();
    show_color_at(ui.painter(), egui::Color32::from_rgba_unmultiplied(r, g, b, a), rect.shrink(1.0));
    let edge = if selected || response.hovered() || response.has_focus() { (2.0, t.text) } else { (1.0, t.raised) };
    ui.painter().rect_stroke(rect, 2.0, edge, egui::StrokeKind::Inside);
    response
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
            match config {
                Ok(config) => {
                    // Only for a start with nothing saved: what was saved is what sway was last told.
                    self.windows.get_or_insert_with(|| Windows::from_sway_config(&config));
                    self.sway_config = Some((Values::from_sway_config(&config), config));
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

/// Rows of settings on a rounded panel a shade off the window's.
fn card(ui: &mut egui::Ui, rows: impl FnOnce(&mut egui::Ui)) {
    let t = rustop_common::cur();
    egui::Frame::new().fill(t.surface).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        rows(ui);
    });
}

/// A group of settings: its name, then its rows on a card.
fn section(ui: &mut egui::Ui, title: &str, rows: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(6.0);
    ui.colored_label(rustop_common::cur().subtle, title);
    ui.add_space(2.0);
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0; // the rows touch, with a line between them
        rows(ui);
    });
}

/// One setting on a card: its name at the left, with `hint` (what it means) smaller under it
/// unless that is empty, and its control at the right. A line parts it from the row above.
fn setting(ui: &mut egui::Ui, name: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    let t = rustop_common::cur();
    let height = if hint.is_empty() { 34.0 } else { 46.0 };
    if ui.cursor().top() > ui.max_rect().top() + 1.0 {
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), (1.0, t.raised));
    }
    ui.horizontal(|ui| {
        ui.set_height(height);
        // Painted, not laid out: two lines of text centred as one in the row.
        let (rect, _) = ui.allocate_exact_size(vec2(310.0, height), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(rect); // never under the control
        let mut font = egui::TextStyle::Body.resolve(ui.style());
        let y = rect.center().y - if hint.is_empty() { 0.0 } else { 8.0 };
        painter.text(egui::pos2(rect.left(), y), egui::Align2::LEFT_CENTER, name, font.clone(), t.text);
        if !hint.is_empty() {
            font.size -= 2.5;
            painter.text(egui::pos2(rect.left(), y + 16.0), egui::Align2::LEFT_CENTER, hint, font, t.on(t.surface, t.dim));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

/// A slider with its value in a box after it. Every one is as wide, so they line up in a card.
fn slider(ui: &mut egui::Ui, value: &mut u32, min: u32, max: u32, step: u32, unit: &str) {
    ui.allocate_ui_with_layout(vec2(272.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().slider_width = 200.0;
        ui.spacing_mut().interact_size.x = 64.0; // the box's width, whatever the number's
        // The rail and the box are the card's colour otherwise, and so not to be seen on it
        let t = rustop_common::cur();
        let still = &mut ui.visuals_mut().widgets.inactive;
        (still.bg_fill, still.weak_bg_fill) = (t.raised, t.raised);
        ui.add(egui::Slider::new(value, min..=max).step_by(step.into()).suffix(unit));
    });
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
