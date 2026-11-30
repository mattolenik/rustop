//! Killing a process and everything below it, safely.
//!
//! A kill works on a snapshot of `(pid, starttime)` pairs taken before any
//! signal is sent, because children are reparented to PID 1 once their
//! parent dies. Each pid's starttime is re-checked right before signalling,
//! so a reused pid is never hit.

use crate::procs::{ProcKey, parse_pid_stat};
use crate::tree::Tree;
use std::time::{Duration, Instant};

/// How long a graceful kill waits before force-killing leftovers.
pub const GRACE: Duration = Duration::from_secs(3);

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

    fn add(&mut self, o: Outcome) {
        self.sent += o.sent;
        self.denied += o.denied;
        self.gone += o.gone;
    }
}

/// A graceful kill waiting for its leftovers to be force-killed.
#[derive(Clone, Debug)]
pub struct PendingKill {
    pub targets: Vec<ProcKey>,
    pub deadline: Instant,
}

/// SIGKILL every target, in order.
pub fn force(s: &mut impl Signaller, targets: &[ProcKey]) -> Outcome {
    let mut o = Outcome::default();
    for &t in targets {
        o.record(send_checked(s, t, Sig::Kill));
    }
    o
}

/// SIGTERM the root (last target) only, so the app can shut its children
/// down itself. Leftovers are force-killed after [`GRACE`], unless the root
/// refused the signal: then nothing was asked to quit, and force-killing
/// its children would surprise the user (e.g. sway under root-owned sddm).
pub fn graceful(s: &mut impl Signaller, targets: &[ProcKey], now: Instant) -> (Outcome, Option<PendingKill>) {
    let mut o = Outcome::default();
    let Some(&root) = targets.last() else { return (o, None) };
    o.record(send_checked(s, root, Sig::Term));
    let pending = (o.denied == 0).then(|| PendingKill { targets: targets.to_vec(), deadline: now + GRACE });
    (o, pending)
}

/// Force-kills the leftovers of every pending kill whose deadline passed.
pub fn escalate_due(s: &mut impl Signaller, pending: &mut Vec<PendingKill>, now: Instant) -> Outcome {
    let mut o = Outcome::default();
    pending.retain(|p| {
        if now < p.deadline {
            return true;
        }
        o.add(force(s, &p.targets));
        false
    });
    o
}

/// Force-kills all pending leftovers now; used on exit.
pub fn escalate_all(s: &mut impl Signaller, pending: &mut Vec<PendingKill>) -> Outcome {
    let mut o = Outcome::default();
    for p in pending.drain(..) {
        o.add(force(s, &p.targets));
    }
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

pub fn message_graceful(name: &str, n: usize, o: &Outcome, user: &str) -> String {
    if o.sent == 0 && o.denied == 0 && o.gone > 0 {
        return format!("{name} had already exited");
    }
    message(format!("Sent SIGTERM to {name} ({n} processes)"), name, o, user)
}

pub fn message_force(name: &str, n: usize, o: &Outcome, user: &str) -> String {
    message(format!("Force-killed {name} ({n} processes)"), name, o, user)
}

/// Only worth reporting when the escalation actually killed something.
pub fn message_escalated(o: &Outcome) -> Option<String> {
    (o.sent > 0).then(|| format!("Force-killed {} leftover processes", o.sent))
}

/// Adds children spawned since a kill started to its targets, so the
/// escalation doesn't leave them running. New keys go first (in post-order),
/// keeping children-before-parents. A key already owned by another pending
/// kill is left to that kill.
pub fn adopt_new_descendants(pending: &mut [PendingKill], tree: &Tree, self_pid: i32) {
    let mut owned: std::collections::HashSet<ProcKey> =
        pending.iter().flat_map(|p| p.targets.iter().copied()).collect();
    for p in pending.iter_mut() {
        let mut new = Vec::new();
        for &t in &p.targets {
            if !tree.index.contains_key(&t) {
                continue;
            }
            for k in snapshot(tree, t, self_pid) {
                if owned.insert(k) {
                    new.push(k);
                }
            }
        }
        if !new.is_empty() {
            new.append(&mut p.targets);
            p.targets = new;
        }
    }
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
    use std::time::{Duration, Instant};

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
    fn graceful_then_escalates_leftovers_after_3s() {
        let t0 = Instant::now();
        let targets = [(7546, 7546), (7127, 7127), (7012, 7012)];
        let mut f = Fake::with(&[7546, 7127, 7012]);
        let (o, p) = graceful(&mut f, &targets, t0);
        assert_eq!((o.sent, f.sent.clone()), (1, vec![(7012, Sig::Term)]));
        f.starttimes.remove(&7012); // root exited cleanly
        let mut pend = vec![p.unwrap()];
        assert_eq!(escalate_due(&mut f, &mut pend, t0 + Duration::from_millis(2900)).sent, 0);
        let o = escalate_due(&mut f, &mut pend, t0 + Duration::from_secs(3));
        assert_eq!((o.sent, o.gone), (2, 1));
        assert!(pend.is_empty());
    }

    #[test]
    fn denied_graceful_kill_queues_no_escalation() {
        // Delete on root-owned sddm must not SIGKILL user-owned sway 3 s later.
        let mut f = Fake::with(&[1233, 1164, 1067]);
        f.denied.insert(1067);
        let (o, p) = graceful(&mut f, &[(1233, 1233), (1164, 1164), (1067, 1067)], Instant::now());
        assert_eq!(o.denied, 1);
        assert!(p.is_none());
    }

    #[test]
    fn graceful_on_exited_root_still_cleans_up_children() {
        let mut f = Fake::with(&[7546, 7127]); // root 7012 already gone
        let (o, p) = graceful(&mut f, &[(7546, 7546), (7127, 7127), (7012, 7012)], Instant::now());
        assert_eq!(o.gone, 1);
        assert!(p.is_some());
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

    #[test]
    fn escalate_all_on_exit() {
        let mut f = Fake::with(&[10, 11]);
        let mut pend = vec![PendingKill { targets: vec![(11, 11), (10, 10)], deadline: Instant::now() + Duration::from_secs(60) }];
        assert_eq!(escalate_all(&mut f, &mut pend).sent, 2);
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
    fn message_when_root_already_exited() {
        let o = Outcome { sent: 0, denied: 0, gone: 1 };
        assert_eq!(message_graceful("firefox", 15, &o, "matt"), "firefox had already exited");
    }

    #[test]
    fn pending_kill_adopts_children_spawned_during_grace() {
        let t0 = build_tree(session(), false);
        let mut pend = vec![PendingKill { targets: snapshot(&t0, (7012, 7012), 0), deadline: Instant::now() }];
        let mut later = session();
        later.push(crate::tree::fixtures::p(7700, 7127, "Web Content", 0., 1)); // new child of forkserver
        adopt_new_descendants(&mut pend, &build_tree(later, false), 0);
        assert_eq!(pend[0].targets, vec![(7700, 7700), (7546, 7546), (7127, 7127), (7012, 7012)]);
    }

    #[test]
    fn adoption_keeps_two_pending_kills_apart() {
        let t = build_tree(session(), false);
        let mut pend = vec![
            PendingKill { targets: snapshot(&t, (7127, 7127), 0), deadline: Instant::now() },
            PendingKill { targets: snapshot(&t, (7012, 7012), 0), deadline: Instant::now() },
        ];
        adopt_new_descendants(&mut pend, &t, 0);
        assert_eq!(pend[0].targets, vec![(7546, 7546), (7127, 7127)]);
        assert_eq!(pend[1].targets, vec![(7546, 7546), (7127, 7127), (7012, 7012)]);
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
    fn messages() {
        let ok = Outcome { sent: 1, denied: 0, gone: 0 };
        assert_eq!(message_graceful("firefox", 15, &ok, "matt"), "Sent SIGTERM to firefox (15 processes)");
        assert_eq!(message_force("firefox", 15, &Outcome { sent: 15, ..Default::default() }, "matt"), "Force-killed firefox (15 processes)");
        assert_eq!(message_force("sddm", 3, &Outcome { sent: 0, denied: 3, gone: 0 }, "root"), "Permission denied: sddm (root)");
        assert_eq!(message_force("x", 4, &Outcome { sent: 2, denied: 2, gone: 0 }, "matt"), "Force-killed x (4 processes), 2 denied");
        assert_eq!(message_escalated(&Outcome { sent: 3, ..Default::default() }).as_deref(), Some("Force-killed 3 leftover processes"));
        assert_eq!(message_escalated(&Outcome::default()), None);
    }
}
