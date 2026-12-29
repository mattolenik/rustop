use crate::info::{self, Info};
use eframe::egui::{self, Label, RichText, vec2};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

const MARGIN: f32 = 16.0;
/// Width of the names' column, a row's height and its text size.
const KEYS: f32 = 170.0;
const ROW: f32 = 20.0;
const TEXT: f32 = 15.0;
pub const WIDTH: f32 = 640.0;
/// The sway rule's height is `HEIGHT` plus the border's 3 px.
pub const HEIGHT: f32 = 440.0;

pub struct App {
    focus: rustop_common::Focus,
    /// The last answer; `None` until the first one.
    info: Option<Result<Info, String>>,
    answers: Receiver<Result<Info, String>>,
    answer: Sender<Result<Info, String>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        rustop_common::init(&cc.egui_ctx);
        let (answer, answers) = mpsc::channel();
        let app = App { focus: rustop_common::Focus::new(), info: None, answers, answer };
        app.load(&cc.egui_ctx);
        app
    }

    /// Asks fastfetch on a thread of its own (it answers in a few milliseconds).
    fn load(&self, ctx: &egui::Context) {
        let (answer, ctx) = (self.answer.clone(), ctx.clone());
        std::thread::spawn(move || {
            let got = rustop_common::run(info::FASTFETCH, Duration::from_secs(5)).map(|out| info::parse(&out));
            // The receiver is gone only while closing.
            let _ = answer.send(got);
            ctx.request_repaint();
        });
    }
}

impl eframe::App for App {
    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // Uptime, memory and disk move on: ask again when the window gets the focus back.
        if self.focus.tick(ctx, false) && self.info.is_some() {
            self.load(ctx);
        }
        if let Some(got) = self.answers.try_iter().last() {
            self.info = Some(got);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg).inner_margin(MARGIN)).show(ui, |ui| {
            let info = match &self.info {
                Some(Ok(info)) => info,
                Some(Err(e)) => {
                    ui.label(RichText::new("About this computer").size(17.0));
                    ui.add(Label::new(RichText::new(format!("fastfetch: {e}")).color(t.error)).wrap());
                    return;
                }
                None => return,
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new("\u{2663}").size(44.0).color(t.accent));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&info.title).size(20.0).color(t.text));
                    if let Some((_, os)) = info.rows.iter().find(|(k, _)| k == "OS") {
                        ui.label(RichText::new(os).color(t.subtle));
                    }
                });
            });
            ui.add_space(10.0);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for (key, value) in info.rows.iter().filter(|(k, _)| k != "OS") {
                    ui.horizontal_top(|ui| {
                        // A column of its own width, so the values line up; a long name is cut off.
                        let (name, _) = ui.allocate_exact_size(vec2(KEYS, ROW), egui::Sense::hover());
                        rustop_common::clipped(ui, name.left_center(), KEYS - 12.0, key, TEXT, t.dim);
                        ui.add(Label::new(RichText::new(value).size(TEXT).color(t.text)).wrap());
                    });
                }
            });
        });
    }
}
