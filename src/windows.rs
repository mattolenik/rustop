//! Sway windows, most-recently-used order, and the app <-> window mapping.
use crate::apps::{App, steam_game};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub con_id: i64,
    pub app_id: String,
    pub title: String,
    /// None = hidden in the scratchpad.
    pub workspace: Option<String>,
    pub ft_ident: Option<String>,
    pub size: (u32, u32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub wins: Vec<Win>,
    pub focused: Option<i64>,
    pub focused_output: Option<String>,
    pub seed_order: Vec<i64>,
}

pub fn snapshot(tree: &Value) -> Snapshot {
    let mut s = Snapshot::default();
    walk(tree, None, None, &mut s);
    seed(tree, &mut s.seed_order);
    s.seed_order.retain({
        let ids: HashSet<i64> = s.wins.iter().map(|w| w.con_id).collect();
        move |i| ids.contains(i)
    });
    s
}

fn walk(n: &Value, output: Option<&str>, ws: Option<&str>, s: &mut Snapshot) {
    let (mut output, mut ws) = (output, ws);
    let name = n["name"].as_str();
    match n["type"].as_str() {
        Some("output") => output = name,
        Some("workspace") => ws = name,
        _ => {}
    }
    let class = n["window_properties"]["class"].as_str();
    let leaf = ["nodes", "floating_nodes"].iter().all(|k| n[*k].as_array().is_none_or(|a| a.is_empty()));
    // A window is a leaf con; split containers have children.
    if let Some(id) = n["id"].as_i64()
        && matches!(n["type"].as_str(), Some("con" | "floating_con"))
        && leaf
    {
        let app_id = n["app_id"].as_str().or(class).unwrap_or("");
        let dim = |k| n["rect"][k].as_u64().unwrap_or(0) as u32;
        s.wins.push(Win {
            con_id: id,
            app_id: app_id.to_string(),
            title: name.unwrap_or("").to_string(),
            workspace: ws.filter(|w| *w != "__i3_scratch").map(str::to_string),
            ft_ident: n["foreign_toplevel_identifier"].as_str().map(str::to_string),
            size: (dim("width"), dim("height")),
        });
        if n["focused"].as_bool() == Some(true) {
            s.focused = Some(id);
        }
    }
    // Any focused node, an empty workspace included, names the focused output.
    if n["focused"].as_bool() == Some(true) {
        s.focused_output = output.map(str::to_string);
    }
    for k in ["nodes", "floating_nodes"] {
        for c in n[k].as_array().into_iter().flatten() {
            walk(c, output, ws, s);
        }
    }
}

/// `focus` arrays depth-first, most recent first; ids repeat (a shown scratchpad window), first wins.
fn seed(n: &Value, out: &mut Vec<i64>) {
    for id in n["focus"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
        if !out.contains(&id) {
            out.push(id);
        }
        for k in ["nodes", "floating_nodes"] {
            if let Some(c) = n[k].as_array().and_then(|a| a.iter().find(|c| c["id"] == id)) {
                seed(c, out);
            }
        }
    }
}

#[derive(Default)]
pub struct Mru {
    order: Vec<i64>,
    hidden: HashSet<i64>,
    started: bool,
}

impl Mru {
    pub fn update(&mut self, s: &Snapshot) {
        let live: HashSet<i64> = s.wins.iter().map(|w| w.con_id).collect();
        self.order.retain(|i| live.contains(i));
        if !self.started {
            self.started = true;
            self.order = s.seed_order.clone();
        }
        for w in &s.wins {
            if !self.order.contains(&w.con_id) {
                self.order.push(w.con_id);
            }
        }
        let hidden: HashSet<i64> =
            s.wins.iter().filter(|w| w.workspace.is_none()).map(|w| w.con_id).collect();
        for id in self.order.clone() {
            if hidden.contains(&id) && !self.hidden.contains(&id) {
                self.order.retain(|i| *i != id);
                self.order.push(id);
            }
        }
        self.hidden = hidden;
        if let Some(f) = s.focused.filter(|f| live.contains(f)) {
            self.order.retain(|i| *i != f);
            self.order.insert(0, f);
        }
    }

    pub fn order(&self) -> &[i64] {
        &self.order
    }
}

pub fn app_for_window(w: &Win, apps: &[App]) -> Option<usize> {
    let id = w.app_id.to_lowercase();
    let desktop = format!("{id}.desktop");
    apps.iter()
        .position(|a| a.id.to_lowercase() == desktop)
        .or_else(|| apps.iter().position(|a| a.wm_class.as_ref().is_some_and(|c| c.to_lowercase() == id)))
        .or_else(|| {
            apps.iter().position(|a| {
                steam_game(&a.exec).is_some_and(|g| id == format!("steam_app_{g}"))
            })
        })
}

pub fn best_window(app: usize, apps: &[App], wins: &[Win], mru: &Mru) -> Option<i64> {
    mru.order().iter().copied().find(|id| {
        wins.iter().any(|w| w.con_id == *id && app_for_window(w, apps) == Some(app))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Snapshot {
        snapshot(&serde_json::from_str(include_str!("../tests/fixtures/tree.json")).unwrap())
    }
    fn win(id: i64, app_id: &str) -> Win {
        Win { con_id: id, app_id: app_id.into(), title: String::new(), workspace: Some("1".into()), ft_ident: None, size: (1, 1) }
    }
    fn snap(ids: &[i64], focused: i64) -> Snapshot {
        Snapshot { wins: ids.iter().map(|i| win(*i, "x")).collect(), focused: Some(focused), ..Default::default() }
    }
    fn app(id: &str, exec: &str, class: Option<&str>) -> App {
        App { id: id.into(), name: id.into(), generic: None, comment: None, keywords: vec![], exec: exec.into(),
              icon: None, terminal: false, path: None, wm_class: class.map(Into::into) }
    }

    #[test]
    fn snapshot_from_fixture() {
        let s = fixture();
        assert_eq!(s.wins.len(), 4);
        let by = |a: &str| s.wins.iter().find(|w| w.app_id == a).unwrap();
        assert_eq!(by("term1").workspace, None);
        assert_eq!(by("term2").workspace.as_deref(), Some("1"));
        assert_eq!(by("term4").workspace.as_deref(), Some("2"));
        assert!(by("term3").ft_ident.is_some());
        assert_eq!(s.focused, Some(by("term2").con_id));
        assert_eq!(s.focused_output.as_deref(), Some("HEADLESS-1"));
        assert_eq!(s.seed_order.len(), 3); // root focus skips the scratchpad output
        assert_eq!(s.seed_order[0], by("term2").con_id);
    }

    #[test]
    fn xwayland_uses_class() {
        let t = json!({"type":"root","id":1,"name":"root","nodes":[{"type":"con","id":5,"name":"Steam",
            "app_id":null,"window_properties":{"class":"Steam"},"rect":{"width":3,"height":4}}]});
        let s = snapshot(&t);
        assert_eq!(s.wins[0].app_id, "Steam");
        assert_eq!(s.wins[0].size, (3, 4));
    }

    #[test]
    fn focused_empty_workspace_names_its_output() {
        let t = json!({"type":"root","id":1,"name":"root","nodes":[{"type":"output","id":2,"name":"HEADLESS-2",
            "nodes":[{"type":"workspace","id":3,"name":"2","focused":true,"nodes":[]}]}]});
        let s = snapshot(&t);
        assert_eq!((s.focused, s.focused_output.as_deref()), (None, Some("HEADLESS-2")));
    }

    #[test]
    fn window_without_app_id_is_kept() {
        let t = json!({"type":"root","id":1,"name":"root","nodes":[{"type":"con","id":5,"name":"t","app_id":null}]});
        let s = snapshot(&t);
        assert_eq!(s.wins.len(), 1);
        assert_eq!(s.wins[0].app_id, "");
    }

    #[test]
    fn focus_moves_to_front() {
        let mut m = Mru::default();
        m.update(&Snapshot { seed_order: vec![1, 2, 3], ..snap(&[1, 2, 3], 1) });
        m.update(&snap(&[1, 2, 3], 3));
        assert_eq!(m.order(), [3, 1, 2]);
    }

    fn hide(mut s: Snapshot, id: i64) -> Snapshot {
        s.wins.iter_mut().find(|w| w.con_id == id).unwrap().workspace = None;
        s
    }
    fn setup() -> Mru {
        let mut m = Mru::default();
        m.update(&Snapshot { seed_order: vec![2, 1, 3], ..snap(&[1, 2, 3], 2) });
        assert_eq!(m.order(), [2, 1, 3]);
        m
    }

    #[test]
    fn minimized_goes_last() {
        let mut m = setup();
        m.update(&hide(snap(&[1, 2, 3], 1), 2));
        assert_eq!(m.order(), [1, 3, 2]);
        assert_ne!(m.order()[1], 2);
    }

    #[test]
    fn unhidden_focus_rejoins_front() {
        let mut m = setup();
        m.update(&hide(snap(&[1, 2, 3], 1), 2));
        m.update(&snap(&[1, 2, 3], 2));
        assert_eq!(m.order(), [2, 1, 3]);
    }

    #[test]
    fn closed_dropped_new_appended() {
        let mut m = setup();
        m.update(&snap(&[1, 2, 4], 2));
        assert_eq!(m.order(), [2, 1, 4]);
    }

    #[test]
    fn maps_by_id_class_and_steam() {
        let apps = vec![
            app("firefox.desktop", "firefox", None),
            app("valve-steam.desktop", "steam %U", Some("steam")),
            app("game.desktop", "steam steam://rungameid/1062090", None),
        ];
        assert_eq!(app_for_window(&win(1, "firefox"), &apps), Some(0));
        assert_eq!(app_for_window(&win(1, "Steam"), &apps), Some(1));
        assert_eq!(app_for_window(&win(1, "steam_app_1062090"), &apps), Some(2));
        assert_eq!(app_for_window(&win(1, "nope"), &apps), None);
    }

    #[test]
    fn best_window_is_most_recent() {
        let apps = vec![app("firefox.desktop", "firefox", None)];
        let wins = vec![win(1, "firefox"), win(2, "firefox"), win(3, "other")];
        let mut m = Mru::default();
        m.update(&Snapshot { wins: wins.clone(), seed_order: vec![3, 2, 1], focused: Some(3), ..Default::default() });
        assert_eq!(best_window(0, &apps, &wins, &m), Some(2));
    }
}
