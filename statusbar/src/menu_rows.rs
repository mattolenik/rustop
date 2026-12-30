//! DBusMenu trees as rows: for tray menus and the focused app's menu.
use crate::model::TrayEntry;
use std::collections::HashSet;
use system_tray::menu::{MenuItem, MenuType, ToggleState, ToggleType};
use zbus::zvariant::{Array, OwnedValue, Structure, Value};

/// An entry of dbusmenu's `GetLayout`. The crate's own reading leaves out the shortcut and drops every `_` of a label.
pub fn item(v: &OwnedValue) -> Option<MenuItem> {
    let mut m = MenuItem::try_from(v).ok()?;
    complete(&mut m, v);
    Some(m)
}

fn complete(m: &mut MenuItem, v: &Value) {
    let Ok(entry) = v.downcast_ref::<&Structure>() else { return };
    let [_, Value::Dict(props), Value::Array(children)] = entry.fields() else { return };
    m.label = props.get::<_, &str>(&"label").ok().flatten().map(Into::into);
    m.shortcut = props.get::<_, &Array>(&"shortcut").ok().flatten().and_then(|keys| Vec::try_from(keys.try_clone().ok()?).ok());
    for (m, v) in m.submenu.iter_mut().zip(children.iter()) {
        complete(m, v);
    }
}

/// Visible rows in order; a submenu becomes a header row followed by its rows one level deeper.
/// `app`: an app's menu, whose submenu rows get `open: Some(false)` and whose rows get `shortcut`,
/// and that loses needless separators.
// shortcut: submenus are shown inline, not as fly-outs; add nested popups if a deep menu gets unwieldy.
pub fn flatten(items: &[MenuItem], depth: u8, app: bool, out: &mut Vec<TrayEntry>) {
    let rows: Vec<&MenuItem> = items.iter().filter(|m| m.visible).collect();
    let separator = |m: &&MenuItem| m.menu_type == MenuType::Separator;
    for (i, m) in rows.iter().enumerate() {
        // An app's own menubar would not show a separator that comes first, last or after another.
        if app && separator(m) && (i == 0 || separator(&rows[i - 1]) || rows[i..].iter().all(separator)) {
            continue;
        }
        let header = is_submenu(m);
        out.push(TrayEntry {
            id: m.id,
            label: strip_mnemonic(m.label.as_deref().unwrap_or_default()),
            depth,
            enabled: m.enabled,
            separator: separator(m),
            header,
            checked: (m.toggle_type != ToggleType::CannotBeToggled).then_some(m.toggle_state == ToggleState::On),
            shortcut: m.shortcut.as_deref().filter(|_| app).map(shortcut_text).unwrap_or_default(),
            open: (app && header).then_some(false),
        });
        if header {
            flatten(&m.submenu, depth + 1, app, out);
        }
    }
}

/// The rows to draw: a submenu's rows only while its id is in `open`; its row says which.
pub fn visible(rows: &[TrayEntry], open: &HashSet<i32>) -> Vec<TrayEntry> {
    let mut out = Vec::new();
    // The depth of the closed submenu whose rows are being skipped.
    let mut closed = None;
    for r in rows {
        if closed.is_some_and(|d| r.depth > d) {
            continue;
        }
        let is_open = r.open.map(|_| open.contains(&r.id));
        closed = (is_open == Some(false)).then_some(r.depth);
        out.push(TrayEntry { open: is_open, ..r.clone() });
    }
    out
}

/// dbusmenu's `shortcut`: [["Control","S"]] is "Ctrl+S". Qt spells out the two keys that would
/// read as its separator: [["Control","plus"]] is "Ctrl++".
pub fn shortcut_text(keys: &[Vec<String>]) -> String {
    fn key(k: &str) -> &str {
        match k {
            "Control" => "Ctrl",
            "plus" => "+",
            "minus" => "-",
            k => k,
        }
    }
    let chord = |c: &Vec<String>| c.iter().map(|k| key(k)).collect::<Vec<_>>().join("+");
    keys.iter().map(chord).collect::<Vec<_>>().join(", ")
}

/// DBusMenu labels mark the access key with `_`; `__` is a literal underscore.
pub fn strip_mnemonic(s: &str) -> String {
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

/// The ids of all the submenus, at any depth.
pub fn submenu_ids(items: &[MenuItem], out: &mut Vec<i32>) {
    for m in items.iter().filter(|m| is_submenu(m)) {
        out.push(m.id);
        submenu_ids(&m.submenu, out);
    }
}

fn is_submenu(m: &MenuItem) -> bool {
    !m.submenu.is_empty() || m.children_display.as_deref() == Some("submenu")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics_stripped() {
        assert_eq!(strip_mnemonic("_Quit"), "Quit");
        assert_eq!(strip_mnemonic("a__b"), "a_b");
        assert_eq!(strip_mnemonic("trail_"), "trail");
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
        flatten(&[item(1, "Open"), sub, hidden, check, sep], 0, false, &mut out);
        assert!(out.iter().all(|e| e.open.is_none() && e.shortcut.is_empty()));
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

    fn row(id: i32, depth: u8, open: Option<bool>) -> TrayEntry {
        TrayEntry { id, depth, enabled: true, header: open.is_some(), open, ..Default::default() }
    }

    #[test]
    fn visible_hides_the_rows_of_closed_submenus() {
        let rows = [row(1, 0, None), row(5, 0, Some(false)), row(6, 1, None), row(7, 1, Some(false)), row(8, 2, None), row(9, 0, None)];
        let ids = |open: &[i32]| visible(&rows, &open.iter().copied().collect()).iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(&[]), [1, 5, 9]);
        assert_eq!(ids(&[5]), [1, 5, 6, 7, 9]);
        assert_eq!(ids(&[5, 7]), [1, 5, 6, 7, 8, 9]);
        assert_eq!(ids(&[7]), [1, 5, 9]); // open inside a closed one
        assert_eq!(visible(&rows, &[5].into_iter().collect())[1].open, Some(true));
    }

    #[test]
    fn shortcut_text_reads_as_keys() {
        let k = |c: &[&[&str]]| c.iter().map(|c| c.iter().map(|s| s.to_string()).collect()).collect::<Vec<Vec<String>>>();
        assert_eq!(shortcut_text(&k(&[&["Control", "S"]])), "Ctrl+S");
        assert_eq!(shortcut_text(&k(&[&["Control", "Shift", "A"]])), "Ctrl+Shift+A");
        assert_eq!(shortcut_text(&k(&[&["Alt", "F4"], &["Control", "Q"]])), "Alt+F4, Ctrl+Q");
        assert_eq!(shortcut_text(&k(&[&["Control", "plus"]])), "Ctrl++");
        assert_eq!(shortcut_text(&k(&[&["Control", "minus"]])), "Ctrl+-");
        assert_eq!(shortcut_text(&[]), "");
    }

    #[test]
    fn an_apps_submenu_rows_start_closed_and_carry_shortcuts() {
        let item = |id, label: &str| MenuItem { id, label: Some(label.into()), enabled: true, visible: true, ..Default::default() };
        let mut save = item(2, "_Save");
        save.shortcut = Some(vec![vec!["Control".into(), "S".into()]]);
        let mut sub = item(3, "Recent");
        sub.submenu = vec![item(4, "a.txt")];
        let mut out = Vec::new();
        flatten(&[save, sub], 0, true, &mut out);
        assert_eq!((out[0].label.as_str(), out[0].shortcut.as_str(), out[0].open), ("Save", "Ctrl+S", None));
        assert_eq!((out[1].header, out[1].open, out[2].depth), (true, Some(false), 1));
    }

    #[test]
    fn an_entry_off_the_bus_keeps_its_shortcut_and_underscores() {
        use std::collections::HashMap;
        let entry = |id: i32, props: Vec<(&'static str, Value<'static>)>, children: Vec<Value<'static>>| {
            Value::from((id, props.into_iter().collect::<HashMap<_, _>>(), children))
        };
        let save = entry(2, vec![("label", "_Save my__file".into()), ("shortcut", vec![vec!["Control", "S"], vec!["F2"]].into())], vec![]);
        let plain = entry(3, vec![("label", "Plain".into())], vec![]);
        let top = item(&OwnedValue::try_from(entry(1, vec![("label", "_File".into())], vec![save, plain])).unwrap()).unwrap();
        let mut rows = Vec::new();
        flatten(&top.submenu, 0, true, &mut rows);
        let got: Vec<_> = rows.iter().map(|r| (r.id, r.label.as_str(), r.shortcut.as_str())).collect();
        assert_eq!(got, [(2, "Save my_file", "Ctrl+S, F2"), (3, "Plain", "")]);
    }

    #[test]
    fn an_apps_menu_has_no_needless_separators() {
        let item = |id| MenuItem { id, label: Some("x".into()), enabled: true, visible: true, ..Default::default() };
        let sep = |id| MenuItem { menu_type: MenuType::Separator, ..item(id) };
        let hidden = |id| MenuItem { visible: false, ..item(id) };
        let sub = |id, submenu| MenuItem { submenu, ..item(id) };
        let ids = |items: &[MenuItem], app| {
            let mut rows = Vec::new();
            flatten(items, 0, app, &mut rows);
            rows.iter().map(|r| r.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(&[sep(1), item(2), sep(3)], true), [2]);
        assert_eq!(ids(&[item(1), sep(2), sep(3), sep(4), item(5)], true), [1, 2, 5]);
        assert_eq!(ids(&[item(1), sep(2), sep(3)], true), [1]);
        // Hidden items do not count.
        assert_eq!(ids(&[hidden(1), sep(2), item(3), sep(4), hidden(5), sep(6), item(7), sep(8), hidden(9)], true), [3, 4, 7]);
        // A submenu's rows are a level of their own, and end nothing outside it.
        let menu = [item(1), sep(2), sub(3, vec![sep(4), item(5), sep(6)]), sep(7), item(8)];
        assert_eq!(ids(&menu, true), [1, 2, 3, 5, 7, 8]);
        let mut rows = Vec::new();
        flatten(&menu, 0, true, &mut rows);
        assert_eq!(visible(&rows, &HashSet::new()).iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2, 3, 7, 8]);
        // A tray menu keeps them all.
        assert_eq!(ids(&menu, false), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(ids(&[sep(1), sep(2), item(3), sep(4)], false), [1, 2, 3, 4]);
    }
}
