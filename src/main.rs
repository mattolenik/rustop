mod actions;
mod clock;
mod icons;
mod lock;
mod model;
mod net;
mod sway;
mod sys;
mod theme;
mod volume;
mod wl;
#[cfg(test)]
mod test_util;

use smithay_client_toolkit::reexports::calloop::channel;
use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let Some(_lock) = lock::acquire(&dir.join("statusbar.lock"))? else {
        return Ok(());
    };
    // Placeholder UI until the bar module lands.
    let (_tx, updates) = channel::channel::<model::Update>();
    let draw = |ctx: &egui::Context, _: &mut wl::Frame| {
        ctx.root_ui(|ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(17.0);
                ui.label("statusbar");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(17.0);
                    let (date, time) = clock::now_strings();
                    ui.label(format!("{date}  {time}"));
                });
            });
        });
    };
    wl::run(draw, updates, |u| matches!(u, model::Update::Tick)).map_err(std::io::Error::other)
}
