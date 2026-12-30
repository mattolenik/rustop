use eframe::egui::{self, Button, RichText, vec2, widget_style::WidgetState};

pub const WIDTH: f32 = 380.0;
/// The popup's sway rule has this plus the border's 3 px.
pub const HEIGHT: f32 = 320.0;
/// The least the app's window can be while it floats; tiled, sway decides.
pub const MIN: [f32; 2] = [280.0, 200.0];

pub struct App {
    /// Some in a popup, which closes when the focus leaves it and on Escape. None in the app, which stays.
    focus: Option<rustop_common::Focus>,
    // Sample state: replace it, and `row`, with the program's own.
    selected: usize,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, popup: bool) -> App {
        // Font, visuals, and a repaint on every theme change. Once per process.
        rustop_common::init(&cc.egui_ctx);
        App { focus: popup.then(rustop_common::Focus::new), selected: 0 }
    }
}

impl eframe::App for App {
    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // Escape first goes back a level (a search, a detail view) in the popup and the app alike: put that here.
        let Some(focus) = &mut self.focus else { return };
        // `true` instead of `false` while closing would lose something the user typed.
        focus.tick(ctx, false);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    // One view for both: the popup has WIDTH x HEIGHT, the app whatever sway gives it.
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let t = rustop_common::cur();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(rustop_common::MARGIN))
            .show(ui, |ui| {
                ui.label(RichText::new("__TITLE__").size(17.0));
                for (i, name) in ["First", "Second"].into_iter().enumerate() {
                    if row(ui, name, i == self.selected).clicked() {
                        self.selected = i;
                    }
                }
            });
    }
}

/// A selectable row. The palette is read on every draw; neither it nor a colour is ever stored.
fn row(ui: &mut egui::Ui, name: &str, selected: bool) -> egui::Response {
    let t = rustop_common::cur();
    // egui knows the coming button's state beforehand, so the text can suit the fill under it.
    let state = ui.ctx().read_response(ui.next_auto_id()).map(|r| r.widget_state()).unwrap_or_default();
    let fill = if selected || state != WidgetState::Inactive { t.raised } else { t.bg };
    let text = RichText::new(name).color(t.on(fill, if selected { t.accent } else { t.dim }));
    ui.add(Button::new(text).fill(fill).min_size(vec2(ui.available_width(), 28.0)))
}
