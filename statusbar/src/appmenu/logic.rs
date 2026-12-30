//! Which menu to show, its top-level titles, and when a waiting click may be sent.
use crate::appmenu::table::Table;
use crate::menu_rows::{flatten, strip_mnemonic};
use crate::model::{Focus, MenuAddr, TrayItem};
use std::time::{Duration, Instant};
use system_tray::menu::MenuItem;

pub const PREFIX: &str = "appmenu:";
pub const CALL_TIMEOUT: Duration = Duration::from_secs(1);
pub const CLICK_WAIT: Duration = Duration::from_millis(500);

/// Sway's address, else the entry for an X11 window's id, else none.
pub fn pick(focus: &Focus, table: &Table) -> Option<MenuAddr> {
    let Focus::Window { menu, xid, .. } = focus else { return None };
    menu.clone().or_else(|| table.get((*xid)?))
}

/// Whether to hold the registrar's name: the item is shown and the compositor can tell which
/// window a menu belongs to. Without the protocol, owning the name would only take menubars away.
pub fn wants_name(item_shown: bool, protocol_offered: bool) -> bool {
    item_shown && protocol_offered
}

/// One `TrayItem` per top-level menu that is visible and has a label.
pub fn tops(items: &[MenuItem]) -> Vec<TrayItem> {
    let top = |m: &MenuItem| {
        let title = strip_mnemonic(m.label.as_deref().unwrap_or_default());
        if !m.visible || title.is_empty() {
            return None;
        }
        let mut menu = Vec::new();
        flatten(&m.submenu, 0, true, &mut menu);
        Some(TrayItem { addr: format!("{PREFIX}{}", m.id), title, is_menu: true, has_menu: true, menu })
    };
    items.iter().filter_map(top).collect()
}

/// A click waiting for its window to have the keyboard again.
pub struct Pending {
    pub addr: MenuAddr,
    pub id: i32,
    pub con_id: i64,
    pub deadline: Instant,
}

/// True once `focus` is that window, or at the deadline.
pub fn ready(p: &Pending, focus: &Focus, now: Instant) -> bool {
    now >= p.deadline || matches!(focus, Focus::Window { con_id, .. } if *con_id == p.con_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(path: &str) -> MenuAddr { MenuAddr { service: ":1.1".into(), path: path.into() } }

    #[test]
    fn pick_takes_sways_address_then_the_x11_entry_and_never_guesses() {
        let mut t = Table::default();
        t.register(":1.1", 77, "/x");
        assert_eq!(pick(&Focus::Window { con_id: 1, menu: Some(addr("/w")), xid: Some(77) }, &t), Some(addr("/w")));
        assert_eq!(pick(&Focus::Window { con_id: 1, menu: None, xid: Some(77) }, &t), Some(addr("/x")));
        assert_eq!(pick(&Focus::Window { con_id: 1, menu: None, xid: None }, &t), None);
        assert_eq!(pick(&Focus::Nothing, &t), None);
    }

    #[test]
    fn pending_click_keeps_its_own_menu() {
        let now = Instant::now();
        let p = Pending { addr: addr("/a"), id: 4, con_id: 7, deadline: now + CLICK_WAIT };
        assert!(!ready(&p, &Focus::Elsewhere, now));
        assert!(!ready(&p, &Focus::Window { con_id: 8, menu: Some(addr("/b")), xid: None }, now));
        assert!(ready(&p, &Focus::Window { con_id: 7, menu: None, xid: None }, now));
        assert!(ready(&p, &Focus::Elsewhere, now + CLICK_WAIT)); // sent anyway, to `p.addr`
    }

    #[test]
    fn tops_skips_unlabelled_and_hidden() {
        let item = |id, label: Option<&str>, visible| MenuItem { id, label: label.map(Into::into), visible, enabled: true, ..Default::default() };
        let got = tops(&[item(1, Some("_File"), true), item(2, None, true), item(3, Some(""), true), item(4, Some("Edit"), false)]);
        assert_eq!(got.iter().map(|t| (t.addr.as_str(), t.title.as_str())).collect::<Vec<_>>(), [("appmenu:1", "File")]);
    }

    #[test]
    fn the_name_needs_the_item_and_the_protocol() {
        assert!(wants_name(true, true));
        assert!(!wants_name(true, false)); // a sway without org_kde_kwin_appmenu_manager
        assert!(!wants_name(false, true)); // the item is hidden
        assert!(!wants_name(false, false));
    }
}
