mod actions;
mod brightness;
mod clock;
mod icons;
mod layout;
mod lock;
mod model;
mod net;
mod notif;
mod sway;
mod sys;
mod theme;
mod tray;
mod ui;
mod volume;
mod weather;
mod wl;
mod workers;
#[cfg(test)]
mod test_util;

use actions::Action;
use egui::{ColorImage, TextureHandle, TextureOptions};
use layout::Arrange;
use model::{BarState, Update};
use smithay_client_toolkit::reexports::calloop::channel;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

/// WAYLAND_DISPLAY may be a full socket path.
fn lock_name(display: &str) -> String {
    format!("statusbar-{}.lock", display.replace('/', "_"))
}

fn save_layout(l: &layout::Layout) {
    if let Err(e) = layout::save(&layout::path(), l) {
        eprintln!("statusbar: saving layout: {e}");
    }
}

/// The focused window and its workspace, to give the keyboard back to.
fn focus_to_restore(s: &model::SwayState) -> Option<(i64, String)> {
    Some((s.focused?, s.workspaces.iter().find(|w| w.focused)?.name.clone()))
}

/// The command that refocuses `saved`, unless sway has moved to another workspace since.
/// (sway's `workspace=__focused__` matches nothing while the workspace itself has focus.)
fn refocus((id, ws): (i64, String), s: &model::SwayState) -> Option<String> {
    s.workspaces.iter().any(|w| w.focused && w.name == ws).then(|| format!("[con_id={id}] focus"))
}

fn main() -> std::io::Result<()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    // One bar per compositor: a second sway (the VNC desktop) shares XDG_RUNTIME_DIR.
    let lock_name = lock_name(&std::env::var("WAYLAND_DISPLAY").unwrap_or_default());
    let Some(_lock) = lock::acquire(&dir.join(lock_name))? else {
        return Ok(());
    };
    let (tx, updates) = channel::channel::<Update>();
    let brightness = workers::spawn_all(tx.clone());
    let tray = tray::spawn_worker(tx.clone());
    let (icon_req, icon_rx) = mpsc::channel::<String>();
    // The loader replies as Update::Icon on the same channel, so wl::run wakes and marks dirty.
    icons::spawn_loader(icon_rx, tx);

    // Bar state plus icons loaded but not yet turned into textures (needs the egui context),
    // at bar size and at preview size (the popup has its own egui context).
    let state = Rc::new(RefCell::new((
        BarState { clock: clock::now_strings(), ..Default::default() },
        Vec::<(String, ColorImage)>::new(),
        Vec::<(String, ColorImage)>::new(),
    )));

    let commander = sway::Commander::new();
    let shared = state.clone();
    let mut requested = HashSet::new();
    let focus_commander = commander.clone();
    let mut saved_focus = None;
    let on_update = move |u: Update| {
        let (bar, pending, pending_big) = &mut *shared.borrow_mut();
        match u {
            // A click in one of the bar's popups leaves sway's focus on the workspace.
            Update::Keyboard(true) => {
                saved_focus = focus_to_restore(&bar.sway);
                false
            }
            Update::Keyboard(false) => {
                if let Some(cmd) = saved_focus.take().and_then(|f| refocus(f, &bar.sway)) {
                    focus_commander.run(cmd);
                }
                false
            }
            Update::Icon(id, img, big) => {
                if let Some(big) = big {
                    pending_big.push((id.clone(), big));
                }
                img.map(|img| pending.push((id, img))).is_some()
            }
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

    let arrange = Rc::new(RefCell::new(Arrange { layout: layout::load(&layout::path()).unwrap_or_default(), ..Default::default() }));
    let shared = state.clone();
    let tray_menu = tray.clone();
    let menu_arrange = arrange.clone();
    let draw_menu = move |ctx: &egui::Context, addr: &str| {
        if addr == ui::BAR_MENU {
            let a = &mut *menu_arrange.borrow_mut();
            let (size, clicked) = ctx.root_ui(|ui| ui::menu(ui, &ui::bar_menu(a)));
            let Some(id) = clicked else { return Some(size) };
            let close = ui::bar_menu_click(a, id);
            save_layout(&a.layout);
            return (!close).then_some(size);
        }
        let (bar, _, _) = &*shared.borrow();
        let item = bar.tray.iter().find(|t| t.addr == addr)?;
        let (size, clicked) = ctx.root_ui(|ui| ui::menu(ui, &item.menu));
        if let Some(id) = clicked {
            let _ = tray_menu.send(tray::Cmd::MenuClick { addr: addr.to_string(), id });
            return None;
        }
        Some(size)
    };

    let mut textures: HashMap<String, TextureHandle> = HashMap::new();
    let shared = state.clone();
    let draw = move |ctx: &egui::Context, frame: &mut wl::Frame| {
        let (bar, pending, _) = &mut *shared.borrow_mut();
        for (id, img) in pending.drain(..) {
            let tex = ctx.load_texture(format!("icon:{id}"), img, TextureOptions::LINEAR);
            textures.insert(id, tex);
        }
        let acts = ctx.root_ui(|ui| ui::bar(ui, bar, &mut arrange.borrow_mut(), &textures, frame));
        // Saved before the reload below can replace the layout.
        for a in acts {
            match a {
                Action::Sway(cmd) => commander.run(cmd),
                Action::Exec(argv) => actions::spawn_detached(&argv),
                Action::Popup { argv, app_id, center, right } => sway::open_popup(argv, app_id, center, right),
                Action::Brightness(d) => {
                    let _ = brightness.send(d);
                }
                Action::Tray(cmd) => {
                    let _ = tray.send(cmd);
                }
                Action::SaveLayout => save_layout(&arrange.borrow().layout),
            }
        }
        if let Some((_, addr)) = &frame.menu {
            if addr == ui::BAR_MENU {
                // Another process may have edited the file since the last open.
                if let Some(l) = layout::load(&layout::path()) {
                    arrange.borrow_mut().layout = l;
                }
            } else {
                let _ = tray.send(tray::Cmd::MenuOpened(addr.clone()));
            }
        }
    };
    let mut big_icons: HashMap<String, TextureHandle> = HashMap::new();
    let draw_popup = move |ctx: &egui::Context, con_id: i64, thumb: Option<egui::load::SizedTexture>| {
        let (bar, _, pending_big) = &mut *state.borrow_mut();
        for (id, img) in pending_big.drain(..) {
            let tex = ctx.load_texture(format!("icon:{id}"), img, TextureOptions::LINEAR);
            big_icons.insert(id, tex);
        }
        let Some(w) = bar.sway.scratch.iter().find(|w| w.con_id == con_id) else { return false };
        ctx.root_ui(|ui| ui::preview(ui, w, big_icons.get(&w.app_id), thumb));
        true
    };
    wl::run(draw, draw_popup, draw_menu, updates, on_update).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::{focus_to_restore, lock_name, refocus};
    use crate::model::{SwayState, Workspace};

    #[test]
    fn refocus_only_on_the_same_workspace() {
        let on = |name: &str, focused| SwayState {
            workspaces: vec![Workspace { name: "1".into(), focused: name == "1", ..Default::default() }, Workspace { name: "2".into(), focused: name == "2", ..Default::default() }],
            focused,
            ..Default::default()
        };
        assert_eq!(focus_to_restore(&on("1", None)), None); // nothing focused to remember
        let saved = focus_to_restore(&on("1", Some(7))).unwrap();
        // The workspace itself has focus now (after a click in a popup).
        assert_eq!(refocus(saved.clone(), &on("1", None)).as_deref(), Some("[con_id=7] focus"));
        assert_eq!(refocus(saved, &on("2", None)), None);
    }

    #[test]
    fn lock_name_has_no_slashes() {
        assert_eq!(lock_name("wayland-1"), "statusbar-wayland-1.lock");
        assert_eq!(lock_name("/run/user/1000/x/wayland-1"), "statusbar-_run_user_1000_x_wayland-1.lock");
    }
}
