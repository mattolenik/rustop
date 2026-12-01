//! Killing a process and everything below it, safely.
//!
//! A kill works on a snapshot of `(pid, starttime)` pairs taken before any
//! signal is sent, because children are reparented to PID 1 once their
//! parent dies. Each pid's starttime is re-checked right before signalling,
//! so a reused pid is never hit.

use crate::procs::{ProcKey, parse_pid_stat};
use crate::tree::Tree;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sig {
    Term,
    Kill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillError {
    Permission,
    Gone,
    Other(i32),
}

pub trait Signaller {
    fn starttime(&self, pid: i32) -> Option<u64>;
    fn send(&mut self, pid: i32, sig: Sig) -> Result<(), KillError>;
}

/// Signals real processes through `kill(2)`.
pub struct LiveSignaller;

impl Signaller for LiveSignaller {
    fn starttime(&self, pid: i32) -> Option<u64> {
        let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        parse_pid_stat(&s).map(|p| p.starttime)
    }

    fn send(&mut self, pid: i32, sig: Sig) -> Result<(), KillError> {
        let signo = match sig {
            Sig::Term => libc::SIGTERM,
            Sig::Kill => libc::SIGKILL,
        };
        // SAFETY: kill has no memory-safety preconditions.
        if unsafe { libc::kill(pid, signo) } == 0 {
            return Ok(());
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EPERM) => Err(KillError::Permission),
            Some(libc::ESRCH) => Err(KillError::Gone),
            other => Err(KillError::Other(other.unwrap_or(0))),
        }
    }
}

/// `root` and its displayed descendants, children before parents, root
/// last. Promoted app roots are not descendants, so they are untouched.
pub fn snapshot(tree: &Tree, root: ProcKey, self_pid: i32) -> Vec<ProcKey> {
    fn walk(tree: &Tree, i: usize, self_pid: i32, out: &mut Vec<ProcKey>) {
        for &c in &tree.nodes[i].children {
            walk(tree, c, self_pid, out);
        }
        if tree.nodes[i].proc.pid != self_pid {
            out.push(tree.nodes[i].proc.key);
        }
    }
    let mut out = Vec::new();
    if let Some(&i) = tree.index.get(&root) {
        walk(tree, i, self_pid, &mut out);
    }
    out
}

/// Sends `sig` only if `key`'s process still has the same starttime.
pub fn send_checked(s: &mut impl Signaller, key: ProcKey, sig: Sig) -> Result<(), KillError> {
    if s.starttime(key.0) != Some(key.1) {
        return Err(KillError::Gone);
    }
    s.send(key.0, sig)
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Outcome {
    pub sent: usize,
    pub denied: usize,
    pub gone: usize,
}

impl Outcome {
    fn record(&mut self, r: Result<(), KillError>) {
        match r {
            Ok(()) => self.sent += 1,
            Err(KillError::Gone) => self.gone += 1,
            Err(KillError::Permission | KillError::Other(_)) => self.denied += 1,
        }
    }
}

/// SIGKILL every target, in order.
pub fn force(s: &mut impl Signaller, targets: &[ProcKey]) -> Outcome {
    let mut o = Outcome::default();
    for &t in targets {
        o.record(send_checked(s, t, Sig::Kill));
    }
    o
}

/// SIGTERM to one process (an app's root), and nothing more: no follow-up.
/// The app shuts its own children down; Force is there if it won't quit.
pub fn terminate(s: &mut impl Signaller, root: ProcKey) -> Outcome {
    let mut o = Outcome::default();
    o.record(send_checked(s, root, Sig::Term));
    o
}

fn message(base: String, name: &str, o: &Outcome, user: &str) -> String {
    if o.sent == 0 && o.denied > 0 {
        format!("Permission denied: {name} ({user})")
    } else if o.denied > 0 {
        format!("{base}, {} denied", o.denied)
    } else {
        base
    }
}

pub fn message_term(name: &str, o: &Outcome, user: &str) -> String {
    if o.gone > 0 {
        return format!("{name} had already exited");
    }
    message(format!("Sent SIGTERM to {name}"), name, o, user)
}

pub fn message_force(name: &str, n: usize, o: &Outcome, user: &str) -> String {
    message(format!("Force-killed {name} ({n} processes)"), name, o, user)
}

/// Kill targets from the tree on screen (`stale`) and a fresh read.
/// Stale-only keys come first: processes the user saw under the row that
/// were re-parented away since, or are already gone. Then the fresh snapshot,
/// root last. With no fresh snapshot (the root exited), the stale one stands.
/// `send_checked` makes any gone or reused pid harmless.
pub fn merge_targets(stale: &[ProcKey], fresh: &[ProcKey]) -> Vec<ProcKey> {
    if fresh.is_empty() {
        return stale.to_vec();
    }
    let mut out: Vec<ProcKey> = stale.iter().copied().filter(|k| !fresh.contains(k)).collect();
    out.extend_from_slice(fresh);
    out
}

/// Test processes that never outlive their test.
#[cfg(test)]
pub(crate) mod testutil {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    /// `sh -c script` in its own process group; the whole group is
    /// SIGKILLed on drop, even when the test panics.
    pub struct SpawnedTree {
        pub child: Child,
    }

    impl SpawnedTree {
        pub fn spawn(script: &str) -> SpawnedTree {
            let child = Command::new("sh").args(["-c", script]).process_group(0).spawn().unwrap();
            SpawnedTree { child }
        }

        pub fn pid(&self) -> i32 {
            self.child.id() as i32
        }
    }

    impl Drop for SpawnedTree {
        fn drop(&mut self) {
            // SAFETY: kill has no memory-safety preconditions; the group is ours.
            unsafe { libc::kill(-self.pid(), libc::SIGKILL) };
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::build_tree;
    use crate::tree::fixtures::session;
    use std::collections::{HashMap, HashSet};
    use std::time::Duration;

    /// Pretend process table: pid → starttime. Kill removes the pid.
    #[derive(Default)]
    struct Fake {
        starttimes: HashMap<i32, u64>,
        denied: HashSet<i32>,
        sent: Vec<(i32, Sig)>,
    }

    impl Fake {
        fn with(pids: &[i32]) -> Fake {
            Fake { starttimes: pids.iter().map(|&p| (p, p as u64)).collect(), ..Default::default() }
        }
    }

    impl Signaller for Fake {
        fn starttime(&self, pid: i32) -> Option<u64> {
            self.starttimes.get(&pid).copied()
        }
        fn send(&mut self, pid: i32, sig: Sig) -> Result<(), KillError> {
            if self.denied.contains(&pid) {
                return Err(KillError::Permission);
            }
            self.sent.push((pid, sig));
            if sig == Sig::Kill {
                self.starttimes.remove(&pid);
            }
            Ok(())
        }
    }

    #[test]
    fn snapshot_is_post_order_and_skips_self() {
        let t = build_tree(session(), false);
        assert_eq!(snapshot(&t, (7012, 7012), 0), vec![(7546, 7546), (7127, 7127), (7012, 7012)]);
        assert_eq!(snapshot(&t, (7012, 7012), 7127), vec![(7546, 7546), (7012, 7012)]);
        assert_eq!(snapshot(&t, (1061, 1061), 0), vec![(1061, 1061)]); // promoted apps untouched
    }

    #[test]
    fn force_kills_all_children_first() {
        let mut f = Fake::with(&[7546, 7127, 7012]);
        let o = force(&mut f, &[(7546, 7546), (7127, 7127), (7012, 7012)]);
        assert_eq!(o.sent, 3);
        assert_eq!(f.sent.iter().map(|s| s.0).collect::<Vec<_>>(), vec![7546, 7127, 7012]);
    }

    #[test]
    fn pid_reuse_is_skipped() {
        let mut f = Fake::with(&[7012]);
        f.starttimes.insert(7012, 999);
        assert!(matches!(send_checked(&mut f, (7012, 7012), Sig::Kill), Err(KillError::Gone)));
        assert!(f.sent.is_empty());
    }

    #[test]
    fn permission_counted() {
        let mut f = Fake::with(&[1067]);
        f.denied.insert(1067);
        assert_eq!(force(&mut f, &[(1067, 1067)]), Outcome { sent: 0, denied: 1, gone: 0 });
    }

    /// End to end against real processes: a shell with two sleeping
    /// children, found through /proc, force-killed as one tree.
    #[test]
    fn live_force_kills_real_tree() {
        use crate::procs::ProcSampler;
        let spawned = testutil::SpawnedTree::spawn("sleep 999 & sleep 999 & wait");
        let root = spawned.pid();
        let mut tree = build_tree(Vec::new(), false);
        for _ in 0..50 {
            tree = build_tree(ProcSampler::new().sample(0, 1), false);
            if tree.nodes.iter().filter(|n| n.proc.ppid == root).count() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let key = tree.nodes.iter().find(|n| n.proc.pid == root).unwrap().proc.key;
        let targets = snapshot(&tree, key, std::process::id() as i32);
        assert_eq!(targets.len(), 3);
        let o = force(&mut LiveSignaller, &targets);
        assert_eq!(o, Outcome { sent: 3, denied: 0, gone: 0 });
        std::thread::sleep(Duration::from_millis(50));
        for (pid, _) in &targets[..2] {
            let alive = LiveSignaller.starttime(*pid).is_some();
            assert!(!alive, "child {pid} survived");
        }
    }

    #[test]
    fn spawned_tree_is_cleaned_up_on_drop() {
        let live = || -> Vec<crate::procs::ProcStat> {
            std::fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
                .filter_map(|s| crate::procs::parse_pid_stat(&s))
                .filter(|p| p.state != 'Z')
                .collect()
        };
        let tracked: Vec<ProcKey>;
        {
            let t = testutil::SpawnedTree::spawn("sleep 999 & sleep 999 & wait");
            let mut kids = Vec::new();
            for _ in 0..50 {
                kids = live().into_iter().filter(|p| p.ppid == t.pid()).collect();
                if kids.len() == 2 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(kids.len(), 2);
            let leader = live().into_iter().find(|p| p.pid == t.pid()).unwrap();
            // Track by (pid, starttime): children get re-parented once the shell dies.
            tracked = kids.iter().chain([&leader]).map(|p| (p.pid, p.starttime)).collect();
        }
        std::thread::sleep(Duration::from_millis(50));
        let survivors: Vec<ProcKey> = live().iter().map(|p| (p.pid, p.starttime)).filter(|k| tracked.contains(k)).collect();
        assert!(survivors.is_empty(), "survived: {survivors:?}");
    }

    #[test]
    fn merge_keeps_stale_leftovers_before_fresh_snapshot() {
        let stale = vec![(3, 3), (2, 2), (1, 1)];
        // An intermediate child (2) died; its child (3) was re-parented away.
        assert_eq!(merge_targets(&stale, &[(4, 4), (1, 1)]), vec![(3, 3), (2, 2), (4, 4), (1, 1)]);
        // The root itself is gone: the stale snapshot stands, root last.
        assert_eq!(merge_targets(&stale, &[]), stale);
    }

    #[test]
    fn terminate_sends_one_sigterm_to_the_root_only() {
        let mut f = Fake::with(&[7546, 7127, 7012]);
        assert_eq!(terminate(&mut f, (7012, 7012)), Outcome { sent: 1, denied: 0, gone: 0 });
        assert_eq!(f.sent, vec![(7012, Sig::Term)]);
    }

    #[test]
    fn terminate_skips_an_exited_or_reused_root() {
        let mut f = Fake::with(&[7012]);
        f.starttimes.insert(7012, 999); // pid reused
        assert_eq!(terminate(&mut f, (7012, 7012)).gone, 1);
        assert!(f.sent.is_empty());
    }

    #[test]
    fn term_messages() {
        let user = "matt";
        assert_eq!(message_term("firefox", &Outcome { sent: 1, ..Default::default() }, user), "Sent SIGTERM to firefox");
        assert_eq!(message_term("firefox", &Outcome { gone: 1, ..Default::default() }, user), "firefox had already exited");
        assert_eq!(message_term("sddm", &Outcome { denied: 1, ..Default::default() }, "root"), "Permission denied: sddm (root)");
    }

    #[test]
    fn messages() {
        assert_eq!(message_force("firefox", 15, &Outcome { sent: 15, ..Default::default() }, "matt"), "Force-killed firefox (15 processes)");
        assert_eq!(message_force("sddm", 3, &Outcome { sent: 0, denied: 3, gone: 0 }, "root"), "Permission denied: sddm (root)");
        assert_eq!(message_force("x", 4, &Outcome { sent: 2, denied: 2, gone: 0 }, "matt"), "Force-killed x (4 processes), 2 denied");
    }
}
