//! Groups processes into "apps": process trees hanging off session roots.

use crate::procs::{ProcKey, Process};
use std::collections::HashMap;

/// Compositors and display servers count as session roots: what they launch
/// is an app of its own, not part of the compositor.
pub const COMPOSITORS: &[&str] = &["sway", "labwc", "Hyprland", "river", "niri", "wayfire", "Xorg", "Xwayland"];

const KTHREADD: i32 = 2;

/// Children of a session root become top-level apps.
pub fn is_session_root(pid: i32, name: &str) -> bool {
    pid <= 1 || name == "systemd" || COMPOSITORS.contains(&name)
}

#[derive(Clone, Debug)]
pub struct Node {
    pub proc: Process,
    pub children: Vec<usize>,
    /// Totals over this node and everything below it.
    pub subtree_cpu: f32,
    pub subtree_rss: u64,
    pub subtree_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub index: HashMap<ProcKey, usize>,
}

impl Tree {
    pub fn get(&self, key: ProcKey) -> Option<&Node> {
        self.index.get(&key).map(|&i| &self.nodes[i])
    }
}

pub fn build_tree(procs: Vec<Process>, show_kernel: bool) -> Tree {
    let mut nodes: Vec<Node> = procs
        .into_iter()
        .filter(|p| show_kernel || (p.pid != KTHREADD && p.ppid != KTHREADD))
        .map(|proc| Node { proc, children: Vec::new(), subtree_cpu: 0.0, subtree_rss: 0, subtree_count: 0 })
        .collect();
    let by_pid: HashMap<i32, usize> = nodes.iter().enumerate().map(|(i, n)| (n.proc.pid, i)).collect();

    let mut roots = Vec::new();
    for i in 0..nodes.len() {
        let ppid = nodes[i].proc.ppid;
        match by_pid.get(&ppid) {
            Some(&parent) if ppid != 0 && !is_session_root(ppid, &nodes[parent].proc.name) => {
                nodes[parent].children.push(i);
            }
            _ => roots.push(i),
        }
    }

    fn aggregate(nodes: &mut [Node], i: usize) {
        let children = nodes[i].children.clone();
        let (mut cpu, mut rss, mut count) = (nodes[i].proc.cpu_pct, nodes[i].proc.rss, 1);
        for c in children {
            aggregate(nodes, c);
            cpu += nodes[c].subtree_cpu;
            rss += nodes[c].subtree_rss;
            count += nodes[c].subtree_count;
        }
        nodes[i].subtree_cpu = cpu;
        nodes[i].subtree_rss = rss;
        nodes[i].subtree_count = count;
    }
    for &r in &roots {
        aggregate(&mut nodes, r);
    }

    let index = nodes.iter().enumerate().map(|(i, n)| (n.proc.key, i)).collect();
    Tree { nodes, roots, index }
}

/// The live session from the spec, shared by tree, view and kill tests.
#[cfg(test)]
pub(crate) mod fixtures {
    use crate::procs::Process;

    pub fn p(pid: i32, ppid: i32, name: &str, cpu: f32, rss: u64) -> Process {
        Process {
            key: (pid, pid as u64),
            pid,
            ppid,
            name: name.into(),
            state: 'S',
            uid: 1000,
            rss,
            cpu_pct: cpu,
        }
    }

    pub fn session() -> Vec<Process> {
        vec![
            p(1, 0, "systemd", 0., 10), p(2, 0, "kthreadd", 0., 0), p(15, 2, "ksoftirqd/0", 1., 0),
            p(1061, 1, "systemd", 0., 10), p(1642, 1, "herdr-app", 1., 100), p(1644, 1642, "herdr-core", 0.5, 40),
            p(1664, 1061, "herdr-core", 0., 10), p(2634, 1664, "zsh", 0., 5), p(5971, 2634, "yambar", 0.3, 18),
            p(1067, 1, "sddm", 0., 5), p(1164, 1067, "sddm-helper", 0., 5), p(1233, 1164, "sway", 2., 200), p(1273, 1233, "swaybg", 0., 30),
            p(7012, 1, "firefox", 10., 1000), p(7127, 7012, "forkserver", 0., 50), p(7546, 7127, "Isolated Web Co", 30., 900),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{p, session};
    use super::*;

    fn root_pids(t: &Tree) -> Vec<i32> {
        let mut v: Vec<i32> = t.roots.iter().map(|&i| t.nodes[i].proc.pid).collect();
        v.sort();
        v
    }

    #[test]
    fn app_roots() {
        assert_eq!(root_pids(&build_tree(session(), false)), vec![1, 1061, 1067, 1273, 1642, 1664, 7012]);
        assert_eq!(root_pids(&build_tree(session(), true)), vec![1, 2, 1061, 1067, 1273, 1642, 1664, 7012]);
    }

    #[test]
    fn session_roots_keep_no_promoted_children() {
        let t = build_tree(session(), false);
        assert!(t.get((1, 1)).unwrap().children.is_empty());
        assert!(t.get((1061, 1061)).unwrap().children.is_empty());
        assert!(t.get((1233, 1233)).unwrap().children.is_empty()); // swaybg promoted
        assert_eq!(t.get((1164, 1164)).unwrap().children.len(), 1); // sway nested under sddm-helper
    }

    #[test]
    fn aggregates() {
        let t = build_tree(session(), false);
        let ff = t.get((7012, 7012)).unwrap();
        assert_eq!((ff.subtree_count, ff.subtree_cpu, ff.subtree_rss), (3, 40.0, 1950));
    }

    #[test]
    fn orphan_with_missing_parent_is_root() {
        let t = build_tree(vec![p(500, 499, "orphan", 0., 0)], false);
        assert_eq!(root_pids(&t), vec![500]);
    }
}
