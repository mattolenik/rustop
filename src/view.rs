//! Turns the tree into the rows on screen: sorting, filtering, expansion
//! and a frozen order while the user is interacting.

use crate::procs::ProcKey;
use crate::tree::{Node, Tree};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Pid,
    Name,
    Cpu,
    Mem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub key: SortKey,
    pub descending: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        SortSpec { key: SortKey::Name, descending: false }
    }
}

impl SortSpec {
    /// Clicking the active column flips direction; a new column starts
    /// ascending for Name/Pid and descending for Cpu/Mem.
    pub fn clicked(self, key: SortKey) -> SortSpec {
        if key == self.key {
            SortSpec { key, descending: !self.descending }
        } else {
            SortSpec { key, descending: matches!(key, SortKey::Cpu | SortKey::Mem) }
        }
    }
}

/// A sort named on the command line: `cpu` and `mem` start descending
/// (biggest first), `name` and `pid` ascending.
pub fn parse_sort(name: &str) -> Option<SortSpec> {
    let key = match name {
        "cpu" => SortKey::Cpu,
        "mem" => SortKey::Mem,
        "name" => SortKey::Name,
        "pid" => SortKey::Pid,
        _ => return None,
    };
    Some(SortSpec { key, descending: matches!(key, SortKey::Cpu | SortKey::Mem) })
}

#[derive(Clone, Debug, Default)]
pub struct ViewState {
    pub expanded: HashSet<ProcKey>,
    pub filter: String,
    pub sort: SortSpec,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: ProcKey,
    pub pid: i32,
    pub depth: usize,
    /// Tree guides drawn before the name, e.g. `│ └ `.
    pub prefix: String,
    pub name: String,
    /// Subtree totals when collapsed with children, own values otherwise.
    pub cpu: f32,
    pub rss: u64,
    pub uid: u32,
    pub state: char,
    /// Processes in this subtree, only for rows that have children.
    pub count: Option<usize>,
    pub expanded: bool,
    pub matches: bool,
}

struct Ctx<'a> {
    tree: &'a Tree,
    view: &'a ViewState,
    frozen: Option<&'a HashMap<ProcKey, usize>>,
    needle: String,
    /// Per node, under an active filter: it or a descendant matches.
    keep: Vec<bool>,
}

impl Ctx<'_> {
    fn filtering(&self) -> bool {
        !self.needle.is_empty()
    }

    fn matches(&self, n: &Node) -> bool {
        self.filtering() && n.proc.name.to_lowercase().contains(&self.needle)
    }

    fn shown_children(&self, i: usize) -> Vec<usize> {
        let kids = &self.tree.nodes[i].children;
        if self.filtering() {
            kids.iter().copied().filter(|&c| self.keep[c]).collect()
        } else {
            kids.clone()
        }
    }

    fn is_expanded(&self, i: usize) -> bool {
        if self.filtering() {
            !self.shown_children(i).is_empty()
        } else {
            self.view.expanded.contains(&self.tree.nodes[i].proc.key)
        }
    }

    /// (cpu, rss) as displayed.
    fn values(&self, i: usize) -> (f32, u64) {
        let n = &self.tree.nodes[i];
        if n.children.is_empty() || self.is_expanded(i) {
            (n.proc.cpu_pct, n.proc.rss)
        } else {
            (n.subtree_cpu, n.subtree_rss)
        }
    }

    fn order(&self, list: &mut [usize]) {
        let nodes = &self.tree.nodes;
        // Sorted first by the active sort; when frozen, a stable re-sort by
        // frozen position follows, so rows that were on screen keep their
        // place and rows that weren't (newly revealed or new) come after them
        // in sort order.
        self.sort_by_spec(list);
        if let Some(map) = self.frozen {
            let pos = |i: usize| map.get(&nodes[i].proc.key).copied().unwrap_or(usize::MAX);
            list.sort_by_key(|&i| pos(i));
        }
    }

    fn sort_by_spec(&self, list: &mut [usize]) {
        let nodes = &self.tree.nodes;
        let pid = |i: usize| nodes[i].proc.pid;
        let sort = self.view.sort;
        list.sort_by(|&a, &b| {
            let ord = match sort.key {
                SortKey::Pid => pid(a).cmp(&pid(b)),
                SortKey::Name => nodes[a].proc.name.to_lowercase().cmp(&nodes[b].proc.name.to_lowercase()),
                SortKey::Cpu => self.values(a).0.partial_cmp(&self.values(b).0).unwrap_or(Ordering::Equal),
                SortKey::Mem => self.values(a).1.cmp(&self.values(b).1),
            };
            let ord = if sort.descending { ord.reverse() } else { ord };
            ord.then(pid(a).cmp(&pid(b)))
        });
    }

    fn walk(&self, list: &[usize], depth: usize, guides: &str, out: &mut Vec<Row>) {
        let mut list: Vec<usize> = list.to_vec();
        if self.filtering() {
            list.retain(|&i| self.keep[i]);
        }
        self.order(&mut list);
        let len = list.len();
        for (pos, i) in list.into_iter().enumerate() {
            let n = &self.tree.nodes[i];
            let last = pos + 1 == len;
            let prefix = if depth == 0 {
                String::new()
            } else {
                format!("{guides}{}", if last { "└ " } else { "├ " })
            };
            let expanded = !n.children.is_empty() && self.is_expanded(i);
            let (cpu, rss) = self.values(i);
            out.push(Row {
                key: n.proc.key,
                pid: n.proc.pid,
                depth,
                prefix,
                name: n.proc.name.clone(),
                cpu,
                rss,
                uid: n.proc.uid,
                state: n.proc.state,
                count: (!n.children.is_empty()).then_some(n.subtree_count),
                expanded,
                matches: self.matches(n),
            });
            if expanded {
                let child_guides = if depth == 0 {
                    String::new()
                } else {
                    format!("{guides}{}", if last { "  " } else { "│ " })
                };
                self.walk(&self.shown_children(i), depth + 1, &child_guides, out);
            }
        }
    }
}

pub fn visible_rows(tree: &Tree, view: &ViewState, frozen: Option<&HashMap<ProcKey, usize>>) -> Vec<Row> {
    let needle = view.filter.trim().to_lowercase();
    let mut ctx = Ctx { tree, view, frozen, needle, keep: Vec::new() };
    if ctx.filtering() {
        let mut keep = vec![false; tree.nodes.len()];
        fn mark(ctx: &Ctx, keep: &mut [bool], i: usize) -> bool {
            let mut k = ctx.matches(&ctx.tree.nodes[i]);
            for &c in &ctx.tree.nodes[i].children {
                k |= mark(ctx, keep, c);
            }
            keep[i] = k;
            k
        }
        for &r in &tree.roots {
            mark(&ctx, &mut keep, r);
        }
        ctx.keep = keep;
    }
    let mut out = Vec::new();
    ctx.walk(&tree.roots, 0, "", &mut out);
    out
}

/// Each row's position, used to hold the order steady while frozen.
pub fn order_map(rows: &[Row]) -> HashMap<ProcKey, usize> {
    rows.iter().enumerate().map(|(i, r)| (r.key, i)).collect()
}

/// The first row (in display order) whose name matches the filter.
pub fn first_match(rows: &[Row]) -> Option<ProcKey> {
    rows.iter().find(|r| r.matches).map(|r| r.key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::build_tree;
    use crate::tree::fixtures::session;

    fn names(r: &[Row]) -> Vec<&str> {
        r.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn sort_names_from_the_command_line() {
        assert_eq!(parse_sort("cpu"), Some(SortSpec { key: SortKey::Cpu, descending: true }));
        assert_eq!(parse_sort("mem"), Some(SortSpec { key: SortKey::Mem, descending: true }));
        assert_eq!(parse_sort("name"), Some(SortSpec { key: SortKey::Name, descending: false }));
        assert_eq!(parse_sort("pid"), Some(SortSpec { key: SortKey::Pid, descending: false }));
        assert_eq!(parse_sort("bogus"), None);
    }

    #[test]
    fn default_is_collapsed_by_name() {
        let rows = visible_rows(&build_tree(session(), false), &ViewState::default(), None);
        assert_eq!(names(&rows), vec!["firefox", "herdr-app", "herdr-core", "sddm", "swaybg", "systemd", "systemd"]);
        assert_eq!((rows[0].cpu, rows[0].count), (40.0, Some(3)));
        assert_eq!(rows[5].pid, 1); // tie broken by pid
    }

    #[test]
    fn expanded_shows_own_values_and_children() {
        let mut v = ViewState::default();
        v.expanded.insert((7012, 7012));
        let rows = visible_rows(&build_tree(session(), false), &v, None);
        assert_eq!(names(&rows)[..3], ["firefox", "forkserver", "herdr-app"]);
        assert_eq!((rows[0].cpu, rows[1].depth, rows[1].cpu), (10.0, 1, 30.0)); // forkserver collapsed → subtree
    }

    #[test]
    fn sort_by_cpu_desc() {
        let mut v = ViewState::default();
        v.sort = v.sort.clicked(SortKey::Cpu);
        assert!(v.sort.descending);
        let rows = visible_rows(&build_tree(session(), false), &v, None);
        assert_eq!(rows[0].name, "firefox");
        assert_eq!(rows[1].name, "sddm"); // 40.0 then 2.0
    }

    #[test]
    fn filter_shows_ancestors_expanded() {
        let v = ViewState { filter: "YAM".into(), ..Default::default() };
        let rows = visible_rows(&build_tree(session(), false), &v, None);
        assert_eq!(names(&rows), vec!["herdr-core", "zsh", "yambar"]);
        assert_eq!(rows.iter().map(|r| r.matches).collect::<Vec<_>>(), vec![false, false, true]);
        assert_eq!(first_match(&rows), Some((5971, 5971)));
    }

    #[test]
    fn filter_without_match() {
        let v = ViewState { filter: "zzz".into(), ..Default::default() };
        let rows = visible_rows(&build_tree(session(), false), &v, None);
        assert!(rows.is_empty());
        assert_eq!(first_match(&rows), None);
    }

    #[test]
    fn children_revealed_while_frozen_follow_the_sort() {
        let mut procs = session();
        procs.push(crate::tree::fixtures::p(7100, 7012, "Web Content", 5., 10)); // 7100 < 7127: pid order disagrees with cpu
        let t = build_tree(procs, false);
        let mut v = ViewState::default();
        v.sort = v.sort.clicked(SortKey::Cpu);
        let map = order_map(&visible_rows(&t, &v, None)); // firefox collapsed
        v.expanded.insert((7012, 7012));
        let rows = visible_rows(&t, &v, Some(&map));
        // forkserver subtree 30.0 beats Web Content 5.0, whatever the pids.
        let kids: Vec<&str> = rows.iter().filter(|r| r.depth == 1 && !r.prefix.is_empty()).map(|r| r.name.as_str()).take(2).collect();
        assert_eq!(kids, vec!["forkserver", "Web Content"]);
    }

    #[test]
    fn frozen_order_holds_and_appends_new() {
        let t = build_tree(session(), false);
        let mut map = order_map(&visible_rows(&t, &ViewState::default(), None));
        map.remove(&(1642, 1642)); // pretend herdr-app is new
        let mut v = ViewState::default();
        v.sort = v.sort.clicked(SortKey::Cpu); // sort change ignored while frozen
        let rows = visible_rows(&t, &v, Some(&map));
        assert_eq!(names(&rows), vec!["firefox", "herdr-core", "sddm", "swaybg", "systemd", "systemd", "herdr-app"]);
    }
}
