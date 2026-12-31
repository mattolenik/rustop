use crate::request;
use crate::view::{self, View};
use crate::worker::{self, Item, KEEP, Picture, Reply, Req, Thumb};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{self, Align2, Button, Color32, FontId, Key, Label, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};
use rustop_common::dialog::picture;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};

/// The window's size while it floats; tiled, sway decides.
pub const WIDTH: f32 = 900.0;
pub const HEIGHT: f32 = 640.0;
pub const MIN: [f32; 2] = [320.0, 240.0];

/// A thumbnail's square, and the space between two.
const CELL: f32 = 64.0;
const GAP: f32 = 6.0;
/// The strip of thumbnails along the bottom, with room for the outline of the one shown.
const STRIP: f32 = CELL + 2.0 * GAP + 4.0;
/// The line between the picture and the strip: name, place in the folder, size, zoom.
const CAPTION: f32 = 22.0;
/// Each side of the picture, for the previous and next buttons, the window's margin each side
/// of them: the one at the right is then straight under Close.
const GUTTER: f32 = BUTTON + 2.0 * rustop_common::MARGIN;
/// The width of those buttons, which is Close's.
const BUTTON: f32 = rustop_common::WINDOW_BUTTON;

/// A thumbnail: asked of the worker, there, or not to be had.
enum Slot {
    Asked,
    Ready(Thumb),
    Broken,
}

pub struct App {
    worker: Sender<Req>,
    replies: Receiver<Reply>,
    /// Set when a second launch has left a path.
    asked: Arc<AtomicBool>,
    /// A path went to the worker and its listing has not come yet.
    opening: bool,
    /// Counts the listings, so that an answer about an earlier one is told apart.
    listing: u64,
    /// The pictures to move through; empty with nothing open.
    files: Vec<PathBuf>,
    cur: usize,
    /// Why the last path could not be opened.
    trouble: Option<String>,
    /// Of `files[cur]`; None while it loads.
    picture: Option<Result<Picture, String>>,
    /// By index in `files`, at most `KEEP` each side of `cur`.
    thumbs: HashMap<usize, Slot>,
    view: View,
    /// The folder chooser is open: its answer comes here.
    choosing: Option<Receiver<Result<Option<PathBuf>, String>>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, path: Option<PathBuf>) -> App {
        // Font, visuals, and a repaint on every theme change. Once per process.
        rustop_common::init(&cc.egui_ctx);
        // Ctrl with +, − and 0 zoom the picture, not egui's whole interface.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        // A request from before this window is not for it.
        request::take(&request::file());
        let asked = Arc::new(AtomicBool::new(false));
        let (flag, ctx) = (asked.clone(), cc.egui_ctx.clone());
        rustop_common::watch_path(request::file(), move || {
            flag.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        });
        let (worker, replies) = worker::spawn(cc.egui_ctx.clone());
        let mut app = App {
            worker,
            replies,
            asked,
            opening: false,
            listing: 0,
            files: Vec::new(),
            cur: 0,
            trouble: None,
            picture: None,
            thumbs: HashMap::new(),
            view: View::default(),
            choosing: None,
        };
        if let Some(path) = path {
            app.open(path);
        }
        app
    }

    /// What is shown stays until the worker has read the folder.
    fn open(&mut self, path: PathBuf) {
        self.opening = true;
        let _ = self.worker.send(Req::Open(path));
    }

    /// Asks the desktop for a folder, starting at the one shown. One chooser at a time; it
    /// blocks until it is answered, hence the thread.
    fn choose(&mut self, ctx: &egui::Context) {
        if self.choosing.is_some() {
            return;
        }
        let start = self.files.get(self.cur).and_then(|p| p.parent()).map(Path::to_path_buf);
        let (answer, choosing) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = answer.send(rustop_common::portal::choose_folder("Open a folder", start.as_deref()));
            ctx.request_repaint();
        });
        self.choosing = Some(choosing);
    }

    fn item(&self, index: usize) -> Item {
        Item { listing: self.listing, index, path: self.files[index].clone() }
    }

    /// Shows the picture at `index`, fitted. What the one before held is freed here, and the
    /// thumbnails now far away with it; the worker drops its work on those by the same rule.
    fn go(&mut self, index: usize) {
        self.cur = index;
        self.picture = None;
        self.trouble = None;
        self.view = View::default();
        self.thumbs.retain(|i, _| i.abs_diff(index) <= KEEP);
        let _ = self.worker.send(Req::Full(self.item(index)));
    }

    fn take(&mut self, reply: Reply) {
        match reply {
            Reply::Opened(listing) => {
                self.opening = false;
                self.listing += 1;
                self.thumbs.clear();
                self.picture = None;
                self.cur = 0;
                match listing {
                    Ok(listing) => {
                        self.files = listing.files;
                        self.trouble = None;
                        self.go(listing.index);
                    }
                    Err(why) => {
                        self.files.clear();
                        self.trouble = Some(why);
                    }
                }
            }
            Reply::Full(item, picture) if item.listing == self.listing && item.index == self.cur => self.picture = Some(picture),
            Reply::Thumb(item, thumb) if item.listing == self.listing && item.index.abs_diff(self.cur) <= KEEP => {
                self.thumbs.insert(item.index, thumb.map_or(Slot::Broken, Slot::Ready));
            }
            // About a picture since left: its textures are freed as the answer is dropped.
            Reply::Full(..) | Reply::Thumb(..) => {}
        }
    }

    /// With nothing to show: that this is so, or why the path given could not be opened, and
    /// the way to a folder.
    fn nothing(&mut self, ui: &mut egui::Ui, all: Rect) {
        if self.opening {
            return;
        }
        let t = rustop_common::cur();
        let (head, more, colour) = match &self.trouble {
            Some(why) => ("Cannot open this", why.as_str(), t.error),
            None => ("No image open", "Open a folder with Ctrl+O, or start it with an image or a folder: file-preview ~/Pictures", t.dim),
        };
        let within = egui::UiBuilder::new().max_rect(all.shrink(24.0)).layout(egui::Layout::top_down(egui::Align::Center));
        let mut ui = ui.new_child(within);
        ui.add_space((ui.available_height() / 2.0 - 46.0).max(0.0));
        ui.label(RichText::new(head).size(17.0).color(t.text));
        ui.add(Label::new(RichText::new(more).color(colour)).wrap());
        ui.add_space(8.0);
        if ui.add_enabled(self.choosing.is_none(), Button::new("Open a folder…")).clicked() {
            self.choose(ui.ctx());
        }
    }

    /// The picture in `area`, with what zooms and pans it, and the buttons each side.
    fn stage(&mut self, ui: &mut egui::Ui, area: Rect, go: &mut Option<usize>) {
        let t = rustop_common::cur();
        let ppp = ui.ctx().pixels_per_point();
        let space: view::V = area.size().into();
        let resp = ui.interact(area, ui.scope_id().with("picture"), Sense::click_and_drag());
        let (left, right, closer, farther, fit) = ui.input(|i| {
            let pressed = |keys: &[Key]| keys.iter().any(|k| i.key_pressed(*k));
            (pressed(&[Key::ArrowLeft]), pressed(&[Key::ArrowRight]), pressed(&[Key::Plus, Key::Equals]), pressed(&[Key::Minus]), pressed(&[Key::Num0, Key::Escape]))
        });
        match &self.picture {
            Some(Ok(picture)) => {
                let size = picture.size.map(|px| px / ppp);
                if closer != farther {
                    self.view.zoom_to(view::step(self.view.scale(size, space), closer), [0.0; 2], size, space);
                }
                if fit {
                    self.view = View::default();
                }
                if resp.contains_pointer() {
                    // With Ctrl held egui turns the wheel into `zoom` and leaves no scroll.
                    let (scroll, zoom, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
                    if zoom != 1.0 && let Some(at) = pointer {
                        self.view.zoom_to(self.view.scale(size, space) * zoom, (at - area.center()).into(), size, space);
                    }
                    self.view.pan_by(scroll.into(), size, space);
                }
                self.view.pan_by(resp.drag_delta().into(), size, space); // which also brings it back in after the window shrank
                let shown = Vec2::from(size) * self.view.scale(size, space);
                if shown.x > area.width() || shown.y > area.height() {
                    let hand = if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab };
                    resp.on_hover_and_drag_cursor(hand);
                }
                let rect = Rect::from_center_size(area.center() + Vec2::from(self.view.pan), shown);
                // On whole pixels, so that at 100 % the picture's pixels are the screen's.
                paint(&ui.painter_at(area), picture, rect.translate(rect.min.round_to_pixels(ppp) - rect.min));
            }
            Some(Err(why)) => {
                ui.put(area, Label::new(RichText::new(why).color(t.error)).wrap());
            }
            // While it loads, its thumbnail in its place.
            None => {
                if let Some(Slot::Ready(thumb)) = self.thumbs.get(&self.cur) {
                    let size = Vec2::from(thumb.size) / ppp;
                    let rect = Rect::from_center_size(area.center(), size * view::fit(size.into(), space));
                    ui.painter().image(thumb.texture.id(), rect, whole(), Color32::WHITE);
                }
            }
        }
        // No button, and no key, past either end.
        let to = |by| crate::folder::step(self.cur, self.files.len(), by);
        let button = |ui: &mut egui::Ui, x: f32, forward: bool| chevron(ui, pos2(x, area.center().y), forward).clicked();
        if let Some(index) = to(-1)
            && (button(ui, area.left() - GUTTER / 2.0, false) || left)
        {
            *go = Some(index);
        }
        if let Some(index) = to(1)
            && (button(ui, area.right() + GUTTER / 2.0, true) || right)
        {
            *go = Some(index);
        }
    }

    fn caption(&self, ui: &mut egui::Ui, line: Rect, space: view::V) {
        let name = self.files[self.cur].file_name().unwrap_or_default().to_string_lossy();
        let mut text = format!("{name}  ·  {} of {}", self.cur + 1, self.files.len());
        if let Some(Ok(picture)) = &self.picture {
            let scale = self.view.scale(picture.size.map(|px| px / ui.ctx().pixels_per_point()), space);
            text += &format!("  ·  {} × {}  ·  {:.0} %", picture.size[0], picture.size[1], scale * 100.0);
        }
        let t = rustop_common::cur();
        // The folder chooser failed while a picture was open: said here, until the next move.
        let text = match &self.trouble {
            Some(why) => RichText::new(why).color(t.error),
            None => RichText::new(text).color(t.dim),
        };
        ui.put(line.shrink2(vec2(12.0, 0.0)), Label::new(text).truncate().selectable(false));
    }

    /// The picture shown in the middle, the ones before it to its left and the ones after it
    /// to its right, as many as fit.
    fn strip(&mut self, ui: &mut egui::Ui, strip: Rect, go: &mut Option<usize>) {
        let t = rustop_common::cur();
        let each = CELL + GAP;
        let side = (((strip.width() - CELL) / 2.0 / each).floor().max(0.0) as usize).min(KEEP);
        let painter = ui.painter_at(strip);
        for index in self.cur.saturating_sub(side)..=(self.cur + side).min(self.files.len() - 1) {
            let x = strip.center().x + (index as f32 - self.cur as f32) * each;
            let cell = Rect::from_center_size(pos2(x, strip.center().y), Vec2::splat(CELL));
            let name = self.files[index].file_name().unwrap_or_default().to_string_lossy().into_owned();
            let resp = ui.interact(cell, ui.scope_id().with(("thumbnail", index)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            painter.rect_filled(cell, 4.0, t.surface);
            match self.thumbs.get(&index) {
                None => {
                    self.thumbs.insert(index, Slot::Asked);
                    let _ = self.worker.send(Req::Thumb(self.item(index)));
                }
                Some(Slot::Asked) => {}
                Some(Slot::Ready(thumb)) => {
                    let size = picture::fit(thumb.texture.resolution_vec2(), cell.size());
                    painter.image(thumb.texture.id(), Rect::from_center_size(cell.center(), size), whole(), Color32::WHITE);
                }
                Some(Slot::Broken) => {
                    painter.text(cell.center(), Align2::CENTER_CENTER, "?", FontId::proportional(20.0), t.on(t.surface, t.dim));
                }
            }
            if index == self.cur {
                painter.rect_stroke(cell, 4.0, Stroke::new(2.0, t.accent), StrokeKind::Outside);
            } else if resp.hovered() {
                painter.rect_stroke(cell, 4.0, Stroke::new(1.0, t.dim), StrokeKind::Outside);
            }
            if resp.clicked() && index != self.cur {
                *go = Some(index);
            }
            resp.on_hover_text(name);
        }
    }
}

impl eframe::App for App {
    // egui otherwise grows the font atlas up to the GPU max (16384 under glow). A picture
    // larger than this is cut into tiles by the worker.
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::O)) {
            self.choose(ctx);
        }
        if let Some(answer) = self.choosing.as_ref().and_then(|c| c.try_recv().ok()) {
            self.choosing = None;
            match answer {
                Ok(Some(folder)) => self.open(folder),
                Ok(None) => {}
                Err(why) => self.trouble = Some(format!("The folder chooser could not be opened: {why}")),
            }
        }
        if self.asked.swap(false, Ordering::Relaxed)
            && let Some(path) = request::take(&request::file())
        {
            self.open(path);
        }
        while let Ok(reply) = self.replies.try_recv() {
            self.take(reply);
        }
    }

    // One view for any size sway gives the window.
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg)).show(ui, |ui| {
            let all = ui.max_rect();
            rustop_common::close_corner(ui, all); // in the right gutter, so never over the picture
            if self.files.is_empty() {
                return self.nothing(ui, all);
            }
            let strip = all.with_min_y(all.bottom() - STRIP);
            let caption = strip.with_min_y(strip.top() - CAPTION).with_max_y(strip.top());
            let area = all.with_max_y(caption.top()).shrink2(vec2(GUTTER, 8.0));
            let mut go = None;
            self.stage(ui, area, &mut go);
            self.caption(ui, caption, area.size().into());
            self.strip(ui, strip, &mut go);
            if let Some(index) = go {
                self.go(index);
                ui.ctx().request_repaint(); // this frame drew the picture now left
            }
        });
    }
}

/// All of a texture.
fn whole() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// The picture's tiles, side by side in `rect`.
fn paint(painter: &egui::Painter, picture: &Picture, rect: Rect) {
    // An edge is worked out from its pixel alone, so two tiles that share one get the same number.
    let x = |px: usize| rect.left() + rect.width() * (px as f32 / picture.loaded[0] as f32);
    let y = |px: usize| rect.top() + rect.height() * (px as f32 / picture.loaded[1] as f32);
    for tile in &picture.tiles {
        let [left, top] = tile.at;
        let to = Rect::from_min_max(pos2(x(left), y(top)), pos2(x(left + tile.size[0]), y(top + tile.size[1])));
        if to.intersects(painter.clip_rect()) {
            painter.image(tile.texture.id(), to, whole(), Color32::WHITE);
        }
    }
}

/// The previous or next button: a chevron drawn in its middle, as `rustop_common::back_button`
/// draws its own, not a font glyph.
fn chevron(ui: &mut egui::Ui, centre: egui::Pos2, forward: bool) -> egui::Response {
    let (what, way) = if forward { ("Next (→)", 1.0) } else { ("Previous (←)", -1.0) };
    let size = vec2(BUTTON, 56.0);
    let resp = ui.put(Rect::from_center_size(centre, size), Button::new("").min_size(size));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, what));
    let ink = ui.style().interact(&resp).fg_stroke.color;
    let c = resp.rect.center();
    let points = vec![c + vec2(-4.0 * way, -9.0), c + vec2(5.0 * way, 0.0), c + vec2(-4.0 * way, 9.0)];
    ui.painter().add(egui::Shape::line(points, Stroke::new(2.5, ink)));
    resp.on_hover_text(what)
}
