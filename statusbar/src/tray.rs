//! The system tray: StatusNotifierWatcher and Host (the `system-tray` crate) on a tokio thread.
//! Sends `Update::Tray` with the visible items and `Update::Icon("tray:<addr>")` when an icon changes.
use crate::icons;
use crate::model::{TrayEntry, TrayItem, Update};
use egui::ColorImage;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use std::path::PathBuf;
use system_tray::client::{ActivateRequest, Client};
use system_tray::item::{IconPixmap, Status};
use system_tray::menu::{MenuItem, MenuType, ToggleState, ToggleType};
use tokio::sync::{broadcast::error::RecvError, mpsc};

/// Dark first: the bar is black, and breeze's status icons are drawn for light panels.
const THEMES: [&str; 3] = ["breeze-dark", "breeze", "hicolor"];

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Left click (`secondary`: middle click) at bar position x, y.
    Activate { addr: String, x: i32, y: i32, secondary: bool },
    /// The menu is opening: apps that fill their menus lazily do it now.
    MenuOpened(String),
    MenuClick { addr: String, id: i32 },
}

pub fn spawn_worker(tx: Sender<Update>) -> mpsc::UnboundedSender<Cmd> {
    let (cmd_tx, mut cmds) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => return eprintln!("statusbar: tray runtime: {e}"),
        };
        rt.block_on(async move {
            let client = match Client::new().await {
                Ok(c) => c,
                Err(e) => return eprintln!("statusbar: tray: {e}"),
            };
            let mut events = client.subscribe();
            let mut shown = HashMap::new();
            while publish(&client, &tx, &mut shown) {
                tokio::select! {
                    ev = events.recv() => if let Err(RecvError::Closed) = ev { break }, // Lagged: the map is still current
                    cmd = cmds.recv() => match cmd {
                        Some(c) => run(&client, c).await,
                        None => break,
                    },
                }
            }
        });
    });
    cmd_tx
}

async fn run(client: &Client, cmd: Cmd) {
    let menu = |addr: &str| {
        let map = client.items();
        let map = map.lock().ok()?;
        let (item, menu) = map.get(addr)?;
        let mut submenus = vec![0];
        menu.iter().for_each(|m| submenu_ids(&m.submenus, &mut submenus));
        Some((item.menu.clone()?, submenus))
    };
    let res = match cmd {
        Cmd::Activate { addr, x, y, secondary: false } => client.activate(ActivateRequest::Default { address: addr, x, y }).await,
        Cmd::Activate { addr, x, y, secondary: true } => client.activate(ActivateRequest::Secondary { address: addr, x, y }).await,
        Cmd::MenuOpened(addr) => {
            let Some((path, ids)) = menu(&addr) else { return };
            for id in ids {
                // Errors only mean the app ignores AboutToShow.
                let _ = client.about_to_show_menuitem(addr.clone(), path.clone(), id).await;
            }
            Ok(())
        }
        Cmd::MenuClick { addr, id } => {
            let Some((menu_path, _)) = menu(&addr) else { return };
            client.activate(ActivateRequest::MenuItem { address: addr, menu_path, submenu_id: id }).await
        }
    };
    if let Err(e) = res {
        eprintln!("statusbar: tray: {e}");
    }
}

/// libayatana-appindicator (most GTK apps) has no Activate handler and doesn't set ItemIsMenu,
/// so its items open their menu on left click, as in KDE. Told apart by their menu's object path:
/// system-tray keys items by bus name only.
fn is_menu_only(menu_path: Option<&str>, item_is_menu: bool) -> bool {
    item_is_menu || menu_path.is_some_and(|p| p.starts_with("/org/ayatana/NotificationItem/"))
}

fn submenu_ids(items: &[MenuItem], out: &mut Vec<i32>) {
    for m in items.iter().filter(|m| is_submenu(m)) {
        out.push(m.id);
        submenu_ids(&m.submenu, out);
    }
}

fn is_submenu(m: &MenuItem) -> bool {
    !m.submenu.is_empty() || m.children_display.as_deref() == Some("submenu")
}

type IconKey = (Option<String>, Option<String>, Option<Vec<IconPixmap>>);

/// Sends the visible items, and the icons changed since the last call; false once the bar is gone.
fn publish(client: &Client, tx: &Sender<Update>, shown: &mut HashMap<String, IconKey>) -> bool {
    let map = client.items();
    let Ok(map) = map.lock() else { return false };
    let mut items: Vec<_> = map.iter().filter(|(_, (it, _))| it.status != Status::Passive).collect();
    items.sort_by(|a, b| (&a.1.0.id, a.0).cmp(&(&b.1.0.id, b.0)));
    let mut out = Vec::new();
    for (addr, (it, menu)) in items {
        let key = (it.icon_name.clone(), it.icon_theme_path.clone(), it.icon_pixmap.clone());
        if shown.get(addr) != Some(&key) {
            let img = icon(&key);
            shown.insert(addr.clone(), key);
            if tx.send(Update::Icon(format!("tray:{addr}"), img, None)).is_err() {
                return false;
            }
        }
        let mut entries = Vec::new();
        menu.iter().for_each(|m| flatten(&m.submenus, 0, &mut entries));
        let title = it.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| it.id.clone());
        out.push(TrayItem { addr: addr.clone(), title, is_menu: is_menu_only(it.menu.as_deref(), it.item_is_menu), has_menu: it.menu.is_some(), menu: entries });
    }
    shown.retain(|a, _| map.contains_key(a));
    tx.send(Update::Tray(out)).is_ok()
}

/// The named icon (in IconThemePath itself, then the icon themes), else the pixmap.
fn icon((name, theme_path, pixmaps): &IconKey) -> Option<ColorImage> {
    let named = name.as_deref().filter(|n| !n.is_empty()).and_then(|n| {
        let home = std::env::var("HOME").unwrap_or_default();
        let mut roots: Vec<PathBuf> = theme_path.iter().filter(|p| !p.is_empty()).map(PathBuf::from).collect();
        // Electron apps put the file straight in IconThemePath.
        let flat = roots.first().and_then(|d| ["png", "svg"].iter().map(|e| d.join(format!("{n}.{e}"))).find(|p| p.is_file()));
        roots.extend([format!("{home}/.local/share/icons").into(), "/usr/share/icons".into()]);
        icons::load(&flat.or_else(|| icons::find_icon(n, &roots, &THEMES, icons::SIZE))?, icons::SIZE)
    });
    named.or_else(|| pixmaps.as_deref().and_then(pixmap))
}

/// The smallest pixmap at least the bar's icon size (else the largest), from ARGB32 in network byte order.
fn pixmap(ps: &[IconPixmap]) -> Option<ColorImage> {
    let size = icons::SIZE as i32;
    let ok = || ps.iter().filter(|p| p.width > 0);
    let p = ok().filter(|p| p.width >= size).min_by_key(|p| p.width).or_else(|| ok().max_by_key(|p| p.width))?;
    let w = p.width as usize;
    // system-tray 0.8.9 reads the height from the width field, so take it from the data.
    let h = p.pixels.len() / 4 / w;
    if h == 0 {
        return None;
    }
    let rgba: Vec<u8> = p.pixels[..w * h * 4].as_chunks::<4>().0.iter().flat_map(|c| [c[1], c[2], c[3], c[0]]).collect();
    Some(ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}

/// Visible rows in order; a submenu becomes a header row followed by its rows one level deeper.
// shortcut: submenus are shown inline, not as fly-outs; add nested popups if a deep menu gets unwieldy.
fn flatten(items: &[MenuItem], depth: u8, out: &mut Vec<TrayEntry>) {
    for m in items.iter().filter(|m| m.visible) {
        let header = is_submenu(m);
        out.push(TrayEntry {
            id: m.id,
            label: strip_mnemonic(m.label.as_deref().unwrap_or_default()),
            depth,
            enabled: m.enabled,
            separator: m.menu_type == MenuType::Separator,
            header,
            checked: (m.toggle_type != ToggleType::CannotBeToggled).then_some(m.toggle_state == ToggleState::On),
        });
        if header {
            flatten(&m.submenu, depth + 1, out);
        }
    }
}

/// DBusMenu labels mark the access key with `_`; `__` is a literal underscore.
fn strip_mnemonic(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '_' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ayatana_items_are_menus() {
        assert!(is_menu_only(Some("/org/ayatana/NotificationItem/nm_applet/Menu"), false));
        assert!(!is_menu_only(Some("/MenuBar"), false));
        assert!(!is_menu_only(None, false));
        assert!(is_menu_only(None, true));
    }

    #[test]
    fn mnemonics_stripped() {
        assert_eq!(strip_mnemonic("_Quit"), "Quit");
        assert_eq!(strip_mnemonic("a__b"), "a_b");
        assert_eq!(strip_mnemonic("trail_"), "trail");
    }

    #[test]
    fn pixmap_argb_to_rgba() {
        // 2x1: opaque red, half-transparent blue; the wrong height field is ignored.
        let p = IconPixmap { width: 2, height: 2, pixels: vec![255, 255, 0, 0, 128, 0, 0, 255] };
        let img = pixmap(&[p]).unwrap();
        assert_eq!(img.resolution(), [2, 1]);
        assert_eq!(img.pixels()[0], egui::Color32::from_rgba_unmultiplied(255, 0, 0, 255));
        assert_eq!(img.pixels()[1], egui::Color32::from_rgba_unmultiplied(0, 0, 255, 128));
    }

    #[test]
    fn pixmap_picks_smallest_big_enough() {
        let sq = |w: i32| IconPixmap { width: w, height: w, pixels: vec![255; (w * w * 4) as usize] };
        assert_eq!(pixmap(&[sq(16), sq(64), sq(32)]).unwrap().resolution(), [32, 32]);
        assert_eq!(pixmap(&[sq(16), sq(22)]).unwrap().resolution(), [22, 22]);
        assert!(pixmap(&[]).is_none());
    }

    #[test]
    fn menu_flattens_submenus() {
        let item = |id, label: &str| MenuItem { id, label: Some(label.into()), visible: true, enabled: true, ..Default::default() };
        let mut sub = item(2, "_More");
        sub.submenu = vec![item(3, "Deep")];
        let mut hidden = item(4, "Hidden");
        hidden.visible = false;
        let mut check = item(5, "Check");
        check.toggle_type = ToggleType::Checkmark;
        check.toggle_state = ToggleState::Off;
        let sep = MenuItem { id: 6, menu_type: MenuType::Separator, visible: true, ..Default::default() };
        let mut out = Vec::new();
        flatten(&[item(1, "Open"), sub, hidden, check, sep], 0, &mut out);
        let rows: Vec<_> = out.iter().map(|e| (e.id, e.label.as_str(), e.depth, e.header, e.checked, e.separator)).collect();
        assert_eq!(rows, vec![
            (1, "Open", 0, false, None, false),
            (2, "More", 0, true, None, false),
            (3, "Deep", 1, false, None, false),
            (5, "Check", 0, false, Some(false), false),
            (6, "", 0, false, None, true),
        ]);
        let mut ids = vec![0];
        let mut sub = item(2, "More");
        sub.submenu = vec![item(3, "Deep")];
        submenu_ids(&[item(1, "Open"), sub], &mut ids);
        assert_eq!(ids, vec![0, 2]);
    }
}
