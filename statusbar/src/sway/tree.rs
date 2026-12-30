//! Pure parsers from sway IPC JSON to bar state.
use crate::model::{Focus, MenuAddr, ScratchWin, Workspace};
use serde_json::Value;

const MAX_TITLE: usize = 80;

pub fn workspaces(json: &Value) -> Vec<Workspace> {
    let flag = |w: &Value, k: &str| w[k].as_bool().unwrap_or(false);
    json.as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(Workspace {
                name: w["name"].as_str()?.to_string(),
                focused: flag(w, "focused"),
                visible: flag(w, "visible"),
                urgent: flag(w, "urgent"),
            })
        })
        .collect()
}

pub fn focused_title(tree: &Value) -> Option<String> {
    if tree["focused"].as_bool() == Some(true) && tree["type"] != "workspace" {
        let name = tree["name"].as_str()?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
        return Some(if name.chars().count() > MAX_TITLE {
            name.chars().take(MAX_TITLE - 1).chain(['…']).collect()
        } else {
            name
        });
    }
    children(tree).find_map(focused_title)
}

/// What has the focus, with a window's menu address and X11 id.
pub fn focus(tree: &Value) -> Focus {
    let Some(n) = focused_node(tree) else {
        // No event tells when an empty workspace has the focus again, so it counts as focused already.
        return if focus_inactive(tree).is_some() { Focus::Elsewhere } else { Focus::Nothing };
    };
    if n["type"] == "workspace" {
        return Focus::Nothing;
    }
    let part = |k: &str| n["appmenu"][k].as_str().filter(|s| !s.is_empty()).map(String::from);
    Focus::Window {
        con_id: n["id"].as_i64().unwrap_or_default(),
        menu: part("service").zip(part("path")).map(|(service, path)| MenuAddr { service, path }),
        xid: n["window"].as_u64().and_then(|x| x.try_into().ok()),
    }
}

fn focused_node(n: &Value) -> Option<&Value> {
    if n["focused"] == true {
        return Some(n);
    }
    children(n).find_map(focused_node)
}

/// The window sway's focus stack puts first on the focused workspace: each node's `focus`
/// lists its children most recent first. `None` on an empty workspace.
pub fn focus_inactive(n: &Value) -> Option<i64> {
    let Some(first) = n["focus"].as_array().and_then(|f| f.first()) else {
        return n["id"].as_i64().filter(|_| matches!(n["type"].as_str(), Some("con" | "floating_con")));
    };
    children(n).find(|c| c["id"] == *first).and_then(focus_inactive)
}

pub fn scratch(tree: &Value) -> Vec<ScratchWin> {
    let mut out = vec![];
    walk(tree, false, &mut out);
    out
}

/// Width of container `id` as sway has laid it out (pending state, so criteria have applied).
pub fn width_of(n: &Value, id: i64) -> Option<f64> {
    if n["id"].as_i64() == Some(id) {
        return n["rect"]["width"].as_f64();
    }
    children(n).find_map(|c| width_of(c, id))
}

/// A window on a visible workspace is fullscreen. Workspace nodes always report mode 1, so only
/// windows count.
pub fn fullscreen_visible(n: &Value) -> bool {
    let is_win = matches!(n["type"].as_str(), Some("con" | "floating_con"));
    (is_win && n["fullscreen_mode"].as_i64().is_some_and(|m| m != 0) && n["visible"] == true)
        || children(n).any(fullscreen_visible)
}

/// A window with this app id is open.
pub fn has_app(n: &Value, app_id: &str) -> bool {
    n["app_id"] == app_id || children(n).any(|c| has_app(c, app_id))
}

/// The x and width of each `me.olenik.*` popup whose top is at `bar_h`, right under the bar.
// shortcut: takes the bar's output to be at 0,0 (single output), as the popup rules do.
pub fn popup_tops(n: &Value, bar_h: i64) -> Vec<(i32, i32)> {
    let r = &n["rect"];
    let hangs = n["type"] == "floating_con" && n["visible"] == true && r["y"].as_i64() == Some(bar_h) && n["app_id"].as_str().is_some_and(|a| a.starts_with("me.olenik."));
    let own = hangs.then(|| Some((r["x"].as_i64()? as i32, r["width"].as_i64()? as i32))).flatten();
    own.into_iter().chain(children(n).flat_map(|c| popup_tops(c, bar_h))).collect()
}

/// The con ids of the bar's open popups: the floating, sticky `me.olenik.*` windows (a detached
/// one is neither), but for those of the apps in `keep`.
pub fn popups(n: &Value, keep: &[String]) -> Vec<i64> {
    let is = n["type"] == "floating_con" && n["sticky"] == true && n["app_id"].as_str().is_some_and(|a| a.starts_with("me.olenik.") && !keep.iter().any(|k| k == a));
    is.then(|| n["id"].as_i64()).flatten().into_iter().chain(children(n).flat_map(|c| popups(c, keep))).collect()
}

fn children(n: &Value) -> impl Iterator<Item = &Value> {
    ["nodes", "floating_nodes"]
        .into_iter()
        .flat_map(|k| n[k].as_array().into_iter().flatten())
}

fn walk(n: &Value, hidden: bool, out: &mut Vec<ScratchWin>) {
    let hidden = hidden || n["name"] == "__i3_scratch";
    let is_win = matches!(n["type"].as_str(), Some("con" | "floating_con"));
    if let (true, Some(st), Some(id)) = (is_win, n["scratchpad_state"].as_str(), n["id"].as_i64())
        && st != "none"
    {
        let app_id = n["app_id"]
            .as_str()
            .or_else(|| n["window_properties"]["class"].as_str())
            .unwrap_or_default();
        out.push(ScratchWin {
            con_id: id,
            app_id: app_id.to_string(),
            title: n["name"].as_str().unwrap_or_default().to_string(),
            shown: !hidden,
            ft_ident: n["foreign_toplevel_identifier"].as_str().map(String::from),
        });
    }
    children(n).for_each(|c| walk(c, hidden, out));
}

/// Keep windows in first-appearance order; drop those no longer present.
pub fn stable_order(prev: &[ScratchWin], now: Vec<ScratchWin>) -> Vec<ScratchWin> {
    let mut now: Vec<Option<ScratchWin>> = now.into_iter().map(Some).collect();
    let mut out = vec![];
    for p in prev {
        if let Some(slot) = now.iter_mut().find(|w| w.as_ref().is_some_and(|w| w.con_id == p.con_id)) {
            out.extend(slot.take());
        }
    }
    out.extend(now.into_iter().flatten());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/tree.json")).unwrap()
    }
    fn win(id: i64) -> ScratchWin {
        ScratchWin { con_id: id, ..Default::default() }
    }

    #[test]
    fn fullscreen_counts_only_visible_windows() {
        let ws = |nodes: Value| json!({"type":"root","nodes":[{"type":"output","nodes":[{"type":"workspace","fullscreen_mode":1,"nodes":nodes,"floating_nodes":[]}]}]});
        assert!(!fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":0,"visible":true}])))); // sway reports workspaces themselves as mode 1
        assert!(fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":1,"visible":true}]))));
        assert!(fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":2,"visible":true}]))));
        assert!(!fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":1,"visible":false}])))); // on a hidden workspace
        assert!(fullscreen_visible(&ws(json!([{"type":"con","nodes":[{"type":"con","fullscreen_mode":1,"visible":true}]}])))); // nested
        assert!(!fullscreen_visible(&json!({})));
    }

    #[test]
    fn has_app_finds_floating_windows() {
        let t = json!({"nodes":[{"nodes":[],"floating_nodes":[{"app_id":"me.olenik.brightness-panel"}]}]});
        assert!(has_app(&t, "me.olenik.brightness-panel"));
        assert!(!has_app(&t, "me.olenik.volume-panel"));
    }

    #[test]
    fn popup_tops_are_the_bars_popups_right_under_it() {
        let win = |app: &str, y: i64, visible: bool| json!({"type": "floating_con", "app_id": app, "visible": visible, "rect": {"x": 100, "y": y, "width": 380, "height": 200}});
        let t = json!({"nodes": [{"floating_nodes": [
            win("me.olenik.wifi-panel", 48, true),
            win("me.olenik.nmtui", 300, true), // dragged away, or never under the bar
            win("me.olenik.fantical", 48, false), // on a hidden workspace
            win("firefox", 48, true),
        ]}]});
        assert_eq!(popup_tops(&t, 48), [(100, 380)]);
    }

    #[test]
    fn popups_are_the_sticky_floating_widgets_not_kept() {
        let win = |id: i64, kind: &str, app: &str, sticky: bool| json!({"id": id, "type": kind, "app_id": app, "sticky": sticky});
        let t = json!({"nodes": [{"nodes": [win(1, "con", "me.olenik.fantical", false)], "floating_nodes": [
            win(2, "floating_con", "me.olenik.wifi-panel", true),
            win(3, "floating_con", "me.olenik.weather", true),
            win(4, "floating_con", "me.olenik.nmtui", false), // a floating window, not a popup
            win(5, "floating_con", "firefox", true),
        ]}]});
        assert_eq!(popups(&t, &[]), [2, 3]);
        assert_eq!(popups(&t, &["me.olenik.weather".to_string()]), [2]);
    }

    #[test]
    fn scratch_finds_hidden_and_shown() {
        let s = scratch(&tree());
        assert_eq!(s.iter().map(|w| w.con_id).collect::<Vec<_>>(), [50, 70]);
        assert_eq!(s.iter().map(|w| w.shown).collect::<Vec<_>>(), [false, true]);
        assert_eq!(s[0].app_id, "firefox");
        assert_eq!(s[1].app_id, "Signal");
        assert_eq!(s[0].ft_ident.as_deref(), Some("ft-50"));
    }

    #[test]
    fn non_scratch_windows_excluded() {
        assert!(scratch(&tree()).iter().all(|w| w.con_id != 60));
    }

    #[test]
    fn stable_order_keeps_first_appearance() {
        let r = stable_order(&[win(1), win(2)], vec![win(2), win(1), win(3)]);
        assert_eq!(r.iter().map(|w| w.con_id).collect::<Vec<_>>(), [1, 2, 3]);
        let r = stable_order(&[win(1), win(2)], vec![win(2)]);
        assert_eq!(r.iter().map(|w| w.con_id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn workspaces_flags() {
        let j = serde_json::from_str(include_str!("../../tests/fixtures/workspaces.json")).unwrap();
        let w = workspaces(&j);
        assert_eq!(w.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["1", "2:web", "3"]);
        assert_eq!(w.iter().map(|w| w.focused).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!(w.iter().map(|w| w.visible).collect::<Vec<_>>(), [true, false, true]);
        assert_eq!(w.iter().map(|w| w.urgent).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn title_is_truncated_and_single_line() {
        let name = "a\n\t\r😀".repeat(1000);
        let t = json!({"type":"root","nodes":[{"type":"con","focused":true,"name":name}]});
        let r = focused_title(&t).unwrap();
        assert!(r.chars().count() <= 80 && !r.contains(char::is_control) && r.ends_with('…'));
        assert_eq!(focused_title(&tree()).as_deref(), Some("terminal"));
    }

    #[test]
    fn focused_title_none_when_workspace_focused() {
        let t = json!({"type":"root","nodes":[{"type":"workspace","focused":true,"name":"1","nodes":[]}]});
        assert_eq!(focused_title(&t), None);
    }

    #[test]
    fn focus_inactive_follows_the_focus_order() {
        let ws = |focus: Value, nodes: Value| {
            json!({"type":"root","focus":[3],"nodes":[{"type":"output","id":3,"focus":[4],"nodes":[{"type":"workspace","id":4,"focus":focus,"nodes":nodes,"floating_nodes":[{"type":"floating_con","id":7,"focus":[]}]}]}]})
        };
        let split = json!([{"type":"con","id":5,"focus":[]},{"type":"con","id":9,"focus":[6,8],"nodes":[{"type":"con","id":8,"focus":[]},{"type":"con","id":6,"focus":[]}]}]);
        assert_eq!(focus_inactive(&ws(json!([5, 9, 7]), split.clone())), Some(5));
        // Clicked last: first in its parents' focus lists, nested or floating.
        assert_eq!(focus_inactive(&ws(json!([9, 5, 7]), split.clone())), Some(6));
        assert_eq!(focus_inactive(&ws(json!([7, 5, 9]), split)), Some(7));
        assert_eq!(focus_inactive(&ws(json!([]), json!([]))), None); // an empty workspace
    }

    #[test]
    fn focus_reads_the_menu_address() {
        let t = json!({"type":"root","nodes":[{"type":"workspace","nodes":[
            {"type":"con","id":7,"focused":true,"pid":1,"window":null,
             "appmenu":{"service":":1.11","path":"/MenuBar/2"}}]}]});
        assert_eq!(focus(&t), Focus::Window { con_id: 7, xid: None,
            menu: Some(MenuAddr { service: ":1.11".into(), path: "/MenuBar/2".into() }) });
    }

    #[test]
    fn focus_of_an_x11_window_has_its_id_and_no_address() {
        let t = json!({"type":"root","nodes":[{"type":"con","id":9,"focused":true,"pid":1,
            "window":4194311,"appmenu":null}]});
        assert_eq!(focus(&t), Focus::Window { con_id: 9, menu: None, xid: Some(4194311) });
    }

    #[test]
    fn focus_without_a_window() {
        let ws = json!({"type":"root","nodes":[{"type":"workspace","focused":true,"nodes":[]}]});
        assert_eq!(focus(&ws), Focus::Nothing);
        // No node has it, so a layer surface does: with a window behind it, and without.
        let behind = |focus: Value, windows: Value| {
            json!({"type":"root","focus":[3],"nodes":[{"type":"output","id":3,"focus":[4],"nodes":[
                {"type":"workspace","id":4,"focus":focus,"nodes":windows},
                {"type":"workspace","id":6,"focus":[8],"nodes":[{"type":"con","id":8,"pid":1,"focus":[]}]}]}]})
        };
        assert_eq!(focus(&behind(json!([7]), json!([{"type":"con","id":7,"pid":1,"focus":[]}]))), Focus::Elsewhere);
        assert_eq!(focus(&behind(json!([]), json!([]))), Focus::Nothing);
    }

    #[test]
    fn a_half_address_is_none() {
        let t = json!({"type":"root","nodes":[{"type":"con","id":7,"focused":true,"pid":1,
            "appmenu":{"service":":1.11","path":""}}]});
        assert!(matches!(focus(&t), Focus::Window { menu: None, .. }));
        // A sway without the field (the installed one, until the fork is): no address either.
        let old = json!({"type":"root","nodes":[{"type":"con","id":7,"focused":true,"pid":1}]});
        assert!(matches!(focus(&old), Focus::Window { menu: None, .. }));
    }
}
