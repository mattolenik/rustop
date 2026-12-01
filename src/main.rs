mod actions;
mod clock;
mod icons;
mod lock;
mod model;
mod net;
mod sway;
mod sys;
mod theme;
mod ui;
mod volume;
mod wl;
mod workers;
#[cfg(test)]
mod test_util;

use actions::Action;
use egui::{ColorImage, TextureHandle, TextureOptions};
use model::{BarState, Update};
use smithay_client_toolkit::reexports::calloop::channel;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

fn main() -> std::io::Result<()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let Some(_lock) = lock::acquire(&dir.join("statusbar.lock"))? else {
        return Ok(());
    };
    let (tx, updates) = channel::channel::<Update>();
    workers::spawn_all(tx.clone());
    let (icon_req, icon_rx) = mpsc::channel::<String>();
    // The loader replies as Update::Icon on the same channel, so wl::run wakes and marks dirty.
    icons::spawn_loader(icon_rx, tx);

    // Bar state plus icons loaded but not yet turned into textures (needs the egui context).
    let state = Rc::new(RefCell::new((
        BarState { clock: clock::now_strings(), ..Default::default() },
        Vec::<(String, ColorImage)>::new(),
    )));

    let shared = state.clone();
    let mut requested = HashSet::new();
    let on_update = move |u: Update| {
        let (bar, pending) = &mut *shared.borrow_mut();
        match u {
            Update::Icon(id, img) => img.map(|img| pending.push((id, img))).is_some(),
            u => {
                if let Update::Sway(sw) = &u {
                    for w in &sw.scratch {
                        if requested.insert(w.app_id.clone()) {
                            let _ = icon_req.send(w.app_id.clone());
                        }
                    }
                }
                ui::apply(bar, u)
            }
        }
    };

    let commander = sway::Commander::new();
    let mut textures: HashMap<String, TextureHandle> = HashMap::new();
    let draw = move |ctx: &egui::Context, frame: &mut wl::Frame| {
        let (bar, pending) = &mut *state.borrow_mut();
        for (id, img) in pending.drain(..) {
            let tex = ctx.load_texture(format!("icon:{id}"), img, TextureOptions::LINEAR);
            textures.insert(id, tex);
        }
        for a in ctx.root_ui(|ui| ui::bar(ui, bar, &textures, frame)) {
            match a {
                Action::Sway(cmd) => commander.run(cmd),
                Action::Exec(argv) => actions::spawn_detached(&argv),
            }
        }
    };
    wl::run(draw, updates, on_update).map_err(std::io::Error::other)
}
