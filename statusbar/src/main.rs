mod actions;
mod appmenu;
mod brightness;
mod clock;
mod control;
mod icons;
mod layout;
mod menu_rows;
mod model;
mod net;
mod nightlight;
mod notif;
mod sway;
mod sys;
mod system;
mod theme;
mod tray;
mod ui;
mod volume;
mod weather;
mod wl;
mod workers;
#[cfg(test)]
use rustop_common::layer::test_util;

use actions::Action;
use appmenu::logic::PREFIX;
use egui::{ColorImage, TextureHandle, TextureOptions};
use layout::{Arrange, Item};
use model::{BarState, Update};
use smithay_client_toolkit::reexports::calloop::channel;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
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

fn main() -> std::io::Result<()> {
    // One bar per compositor: a second sway (the VNC desktop) shares XDG_RUNTIME_DIR.
    let lock_name = lock_name(&std::env::var("WAYLAND_DISPLAY").unwrap_or_default());
    let Some(_lock) = rustop_common::lock::acquire(&rustop_common::runtime_dir().join(lock_name))? else {
        return Ok(());
    };
    let (tx, updates) = channel::channel::<Update>();
    // The settings app writes the layout file too.
    let layout_file = layout::path();
    if let Some(dir) = layout_file.parent() {
        let _ = std::fs::create_dir_all(dir); // the watch is on the folder
    }
    let arrange = Rc::new(RefCell::new(Arrange { layout: layout::load(&layout_file).unwrap_or_default(), ..Default::default() }));
    let layout_tx = tx.clone();
    rustop_common::watch_path(layout_file, move || {
        let _ = layout_tx.send(Update::Layout);
    });
    let highlight_tx = tx.clone();
    control::spawn(layout::socket_path(), move |item| {
        let _ = highlight_tx.send(Update::Highlight(item));
    });
    let brightness = workers::spawn_all(tx.clone());
    let tray = tray::spawn_worker(tx.clone());
    let appmenu = appmenu::spawn_worker(tx.clone());
    let (icon_req, icon_rx) = mpsc::channel::<String>();
    // Before wl::run applies the visuals, so a change made in between is not missed.
    let theme_tx = tx.clone();
    rustop_common::watch(move || {
        let _ = theme_tx.send(Update::Theme);
    });
    // The loader replies as Update::Icon on the same channel, so wl::run wakes and marks dirty.
    icons::spawn_loader(icon_rx, tx);

    // Bar state plus icons loaded but not yet turned into textures (needs the egui context),
    // at bar size and at preview size (the popup has its own egui context).
    let state = Rc::new(RefCell::new((
        BarState { clock: clock::now_strings(), ..Default::default() },
        Vec::<(String, ColorImage)>::new(),
        Vec::<(String, ColorImage)>::new(),
    )));

    let shared = state.clone();
    let mut requested = HashSet::new();
    // The brightness panel writes DDC too: tell the brightness worker when it opens and closes.
    let (panel_tx, mut panel_open) = (brightness.clone(), false);
    // The night light pauses while a window is fullscreen.
    let (night, mut fullscreen) = (nightlight::spawn_worker(), None);
    let (menu_focus, mut focus) = (appmenu.clone(), None);
    let saved = arrange.clone();
    let on_update = move |u: Update| {
        let (bar, pending, pending_big) = &mut *shared.borrow_mut();
        match u {
            Update::Layout => {
                let a = &mut *saved.borrow_mut();
                // Not under a drag: its drop saves what the bar has.
                let new = a.drag.is_none().then(|| layout::load(&layout::path())).flatten().filter(|l| *l != a.layout);
                new.map(|l| a.layout = l).is_some()
            }
            Update::KeyboardReleased => {
                sway::refocus();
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
                    if sw.brightness_panel != panel_open {
                        panel_open = sw.brightness_panel;
                        let _ = panel_tx.send(brightness::Msg::Panel(panel_open));
                    }
                    if fullscreen != Some(sw.fullscreen) {
                        fullscreen = Some(sw.fullscreen);
                        let _ = night.send(sw.fullscreen);
                    }
                    if focus.as_ref() != Some(&sw.focus) {
                        focus = Some(sw.focus.clone());
                        let _ = menu_focus.send(appmenu::Cmd::Focus(sw.focus.clone()));
                    }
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

    let shared = state.clone();
    let (tray_menu, app_menu) = (tray.clone(), appmenu.clone());
    let menu_arrange = arrange.clone();
    let system_menu = Rc::new(RefCell::new(system::Menu::new()));
    let (opened, user) = (system_menu.clone(), std::env::var("USER").unwrap_or_default());
    // Of the open menu: how far it is scrolled, and an app menu's open submenus.
    let menu_view = Rc::new(RefCell::new((0.0f32, HashSet::<i32>::new())));
    let new_view = menu_view.clone();
    // What a menu row starts: a program, or a popup under the bar.
    let run = |act: Option<Action>| match act {
        Some(Action::Exec(argv)) => actions::spawn_detached(&argv),
        Some(Action::Popup { argv, app_id, center, right }) => sway::open_popup(argv, app_id, center, right),
        _ => {}
    };
    let draw_menu = move |ctx: &egui::Context, addr: &str| {
        let (scroll, open) = &mut *menu_view.borrow_mut();
        if addr == ui::BAR_MENU {
            let a = &mut *menu_arrange.borrow_mut();
            let (size, clicked) = ctx.root_ui(|ui| ui::menu(ui, &ui::bar_menu(a), &ui::MenuFrame::load(), scroll));
            let Some(id) = clicked else { return Some(size) };
            run(ui::bar_menu_click(a, id));
            return None;
        }
        if addr == system::MENU {
            let m = &mut *system_menu.borrow_mut();
            let (size, clicked) = ctx.root_ui(|ui| ui::menu(ui, &m.rows(&user), &ui::MenuFrame::load(), scroll));
            let Some(id) = clicked else { return Some(size) };
            let (act, close) = m.click(id);
            run(act);
            return (!close).then_some(size);
        }
        let (bar, _, _) = &*shared.borrow();
        if addr.starts_with(PREFIX) {
            let item = bar.appmenu.iter().find(|m| m.addr == addr)?;
            let rows = menu_rows::visible(&item.menu, open);
            let (size, clicked) = ctx.root_ui(|ui| ui::menu(ui, &rows, &ui::MenuFrame::load(), scroll));
            let Some(id) = clicked else { return Some(size) };
            if rows.iter().any(|r| r.id == id && r.open.is_some()) {
                if !open.remove(&id) {
                    open.insert(id);
                }
                return Some(size);
            }
            let _ = app_menu.send(appmenu::Cmd::Click(id));
            return None;
        }
        let item = bar.tray.iter().find(|t| t.addr == addr)?;
        let (size, clicked) = ctx.root_ui(|ui| ui::menu(ui, &item.menu, &ui::MenuFrame::load(), scroll));
        if let Some(id) = clicked {
            let _ = tray_menu.send(tray::Cmd::MenuClick { addr: addr.to_string(), id });
            return None;
        }
        Some(size)
    };

    let commander = sway::Commander::new("statusbar");
    let mut textures: HashMap<String, TextureHandle> = HashMap::new();
    let shared = state.clone();
    let mut item_shown = None;
    let draw = move |ctx: &egui::Context, frame: &mut wl::Frame| {
        let (bar, pending, _) = &mut *shared.borrow_mut();
        for (id, img) in pending.drain(..) {
            let tex = ctx.load_texture(format!("icon:{id}"), img, TextureOptions::LINEAR);
            textures.insert(id, tex);
        }
        let acts = ctx.root_ui(|ui| ui::bar(ui, bar, &mut arrange.borrow_mut(), &textures, frame));
        // A click on the bar closes its popups, as a click on anything else does. Not the one the
        // click toggles: its script closes it, and would open it again if it were already gone.
        if ctx.input(|i| i.pointer.any_click()) {
            sway::close_popups(acts.iter().filter_map(|a| if let Action::Popup { app_id, .. } = a { Some(app_id.clone()) } else { None }).collect());
        }
        for a in acts {
            match a {
                Action::Sway(cmd) => commander.run(cmd),
                Action::Exec(argv) => actions::spawn_detached(&argv),
                Action::Popup { argv, app_id, center, right } => sway::open_popup(argv, app_id, center, right),
                Action::Brightness(d) => {
                    let _ = brightness.send(brightness::Msg::Step(d));
                }
                Action::Tray(cmd) => {
                    let _ = tray.send(cmd);
                }
                Action::SaveLayout => save_layout(&arrange.borrow().layout),
            }
        }
        let shown = arrange.borrow().layout.visible().concat().contains(&Item::Menu);
        if item_shown != Some(shown) {
            item_shown = Some(shown);
            let _ = appmenu.send(appmenu::Cmd::Shown(shown));
        }
        if frame.menu.is_some() {
            *new_view.borrow_mut() = Default::default();
        }
        match &frame.menu {
            Some((_, addr)) if addr == system::MENU => opened.borrow_mut().opened(),
            Some((_, addr)) if addr.starts_with(PREFIX) => {
                let _ = appmenu.send(appmenu::Cmd::Opened(addr.clone()));
            }
            Some((_, addr)) if addr != ui::BAR_MENU => {
                let _ = tray.send(tray::Cmd::MenuOpened(addr.clone()));
            }
            _ => {}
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
    use super::lock_name;

    #[test]
    fn lock_name_has_no_slashes() {
        assert_eq!(lock_name("wayland-1"), "statusbar-wayland-1.lock");
        assert_eq!(lock_name("/run/user/1000/x/wayland-1"), "statusbar-_run_user_1000_x_wayland-1.lock");
    }
}
