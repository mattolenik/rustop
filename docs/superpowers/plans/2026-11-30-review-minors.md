# Review Follow-ups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix the eight minor issues the final review of the activity monitor logged as deferred.

**Architecture:** No new modules. The data-layer fixes (disk rates, kill messages, adopting new children, test hygiene) land in `sysinfo.rs`, `kill.rs` and `procs.rs` with unit tests. The UI fixes land in `ui.rs`, tested through the headless harness at the bottom of that file (`App::frame` driven by `egui::Context::run_ui`).

**Tech Stack:** Rust (rustc 1.100), `eframe 0.37`, `libc 0.2`. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-11-30-activity-monitor-design.md` (anti-goals: "A kill that leaves children running", "A tree that reshuffles under the cursor so the selection jumps to a different process").

## Global Constraints

- Dependencies stay exactly `eframe = "0.37"` and `libc = "0.2"`.
- Tests must never signal a process they didn't spawn. The fixture PIDs (1, 1061, 5971, 7012, …) are real PIDs on this machine, so UI tests must not press Delete or call `kill_selected` on a fixture row.
- Every test that spawns processes kills its whole process group on drop, including when an assertion fails (Task 2's `SpawnedTree`).
- `cargo test` and `cargo clippy --release --all-targets -- -D warnings` stay clean after every task.
- Work on branch `fix/review-minors`; one commit per task.

## Review Focus

1. **Two kills pending at once** (Delete on firefox, then on another app within 3 s). Each must escalate its own leftovers, and adopting new children must not merge one kill's targets into the other's. Tested in Task 2.
2. **A disk that disappears mid-run** (USB unplug). The rate must not go negative or spike. Tested in Task 1.
3. **A click on a row while a row above it exits between frames** must select the process under the pointer, not its new neighbour. Tested in Task 3.
4. **A toggle click under an active filter.** It must change nothing, like Left/Right. Tested in Task 3.
5. **Arrow keys pressed with an empty list** (filter with no matches). No selection, no panic, and focus stays in the filter. Tested in Task 3.

---

## File Structure

```
src/sysinfo.rs  – per-device disk deltas; first sample reports 0
src/procs.rs    – (sd-pam) regression test
src/kill.rs     – "already exited" status text; adopt_new_descendants; testutil::SpawnedTree
src/ui.rs       – row ids keyed by process; arrows from the filter; no expand toggles under a filter;
                  fresh /proc read before a kill; adopt new children on each tick
```

---

### Task 1: Disk rates and the `(sd-pam)` test

**Files:**
- Modify: `src/sysinfo.rs` (`parse_diskstats`, `SystemSampler::sample`, `prev_disk`)
- Modify: `src/procs.rs` (tests only)

**Interfaces:**
- Produces:
  - `parse_diskstats(s: &str, is_whole_disk: impl Fn(&str) -> bool) -> HashMap<String, (u64, u64)>`: sectors (read, written) per whole disk. Same skip rules as now.
  - `disk_rates(prev: &HashMap<String, (u64, u64)>, cur: &HashMap<String, (u64, u64)>, secs: f64) -> (f64, f64)`: bytes/s summed only over devices present in both. Returns `(0.0, 0.0)` when `secs <= 0`.
  - `SystemSnapshot.disk_read_bps` / `disk_write_bps` stay `Option<f64>`, but are now `Some(0.0)` on the first sample. `None` only if `/proc/diskstats` is unreadable.

- [ ] **Step 1: Failing tests** (replace `diskstats_whole_disks_only`)

```rust
#[test] fn diskstats_per_whole_disk() {
    let s = " 259 0 nvme0n1 100 0 2000 0 50 0 4000 0 0 0 0\n 259 1 nvme0n1p1 10 0 200 0 5 0 400 0 0 0 0\n 7 0 loop0 1 0 99 0 1 0 99 0 0 0 0\n 8 0 sda 1 0 10 0 1 0 20 0 0 0 0\n";
    let m = parse_diskstats(s, |n| n == "nvme0n1" || n == "loop0" || n == "sda");
    assert_eq!(m.len(), 2);
    assert_eq!(m["nvme0n1"], (2000, 4000));
}
#[test] fn disk_rates_ignore_appearing_and_vanishing_disks() {
    let prev = HashMap::from([("a".to_string(), (100, 200)), ("gone".to_string(), (9, 9))]);
    let cur = HashMap::from([("a".to_string(), (300, 200)), ("new".to_string(), (1_000_000, 1_000_000))]);
    assert_eq!(disk_rates(&prev, &cur, 2.0), (100.0 * 512.0, 0.0));
    assert_eq!(disk_rates(&prev, &cur, 0.0), (0.0, 0.0));
}
#[test] fn first_sample_reports_zero_disk_rate() {
    let snap = SystemSampler::new().sample(Instant::now());
    assert_eq!((snap.disk_read_bps, snap.disk_write_bps), (Some(0.0), Some(0.0)));
}
// procs.rs
#[test] fn stat_line_parenthesised_name() {
    let p = parse_pid_stat("1063 ((sd-pam)) S 1061 1061 1061 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0 50").unwrap();
    assert_eq!((p.comm.as_str(), p.ppid, p.starttime), ("(sd-pam)", 1061, 777));
}
```

The `(sd-pam)` test is a regression guard and is expected to pass straight away. Say so in the commit; don't treat it as a RED step.

- [ ] **Step 2: `cargo test sysinfo`. Expected: compile errors (`m.len()` on a tuple, `disk_rates` missing)**
- [ ] **Step 3: Implement.** `prev_disk` becomes `Option<(HashMap<String, (u64, u64)>, Instant)>`. When `sample` has no previous reading but a readable diskstats, it reports `Some(0.0)`.
- [ ] **Step 4: `cargo test`. Expected: all pass**
- [ ] **Step 5: Commit** `fix: per-device disk deltas, 0 B/s on the first sample`

---

### Task 2: Kill logic: status text, new children, test hygiene

**Files:**
- Modify: `src/kill.rs`

**Interfaces:**
- Consumes: `Tree`, `snapshot` (existing)
- Produces:
  - `message_graceful` returns `"{name} had already exited"` when `o.sent == 0 && o.denied == 0 && o.gone > 0`. All other cases are unchanged.
  - `pub fn adopt_new_descendants(pending: &mut [PendingKill], tree: &Tree, self_pid: i32)`
    - For each pending kill, and each of its targets still in `tree`, add any key from `snapshot(tree, target, self_pid)` that isn't already a target.
    - New keys go **in front** of the existing targets, preserving `snapshot`'s post-order among themselves, so `force` still kills children before parents.
    - Never add a key that already belongs to another pending kill.
  - `#[cfg(test)] pub(crate) mod testutil { pub struct SpawnedTree { pub child: std::process::Child } }`
    - `SpawnedTree::spawn(script: &str) -> SpawnedTree` runs `sh -c script` in its own process group (`std::os::unix::process::CommandExt::process_group(0)`).
    - `Drop` sends SIGKILL to the whole group (`libc::kill(-pgid, SIGKILL)`) and reaps the child.
    - `fn pid(&self) -> i32`

- [ ] **Step 1: Failing tests**

```rust
#[test] fn message_when_root_already_exited() {
    let o = Outcome { sent: 0, denied: 0, gone: 1 };
    assert_eq!(message_graceful("firefox", 15, &o, "matt"), "firefox had already exited");
}
#[test] fn pending_kill_adopts_children_spawned_during_grace() {
    let t0 = build_tree(session(), false);
    let mut pend = vec![PendingKill { targets: snapshot(&t0, (7012, 7012), 0), deadline: Instant::now() }];
    let mut later = session();
    later.push(crate::tree::fixtures::p(7700, 7127, "Web Content", 0., 1)); // new child of forkserver
    adopt_new_descendants(&mut pend, &build_tree(later, false), 0);
    assert_eq!(pend[0].targets, vec![(7700, 7700), (7546, 7546), (7127, 7127), (7012, 7012)]);
}
#[test] fn adoption_keeps_two_pending_kills_apart() {
    let t = build_tree(session(), false);
    let mut pend = vec![
        PendingKill { targets: snapshot(&t, (7127, 7127), 0), deadline: Instant::now() }, // forkserver subtree
        PendingKill { targets: snapshot(&t, (7012, 7012), 0), deadline: Instant::now() }, // firefox incl. forkserver
    ];
    adopt_new_descendants(&mut pend, &t, 0);
    assert_eq!(pend[0].targets, vec![(7546, 7546), (7127, 7127)]);
    assert_eq!(pend[1].targets, vec![(7546, 7546), (7127, 7127), (7012, 7012)]); // unchanged, no duplicates added
}
#[test] fn spawned_tree_is_cleaned_up_on_drop() {
    let pid;
    { let t = testutil::SpawnedTree::spawn("sleep 999 & sleep 999 & wait"); pid = t.pid(); }
    std::thread::sleep(Duration::from_millis(50));
    let alive = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
        .filter_map(|s| crate::procs::parse_pid_stat(&s)).any(|p| p.pid == pid || p.ppid == pid);
    assert!(!alive);
}
```

Also rewrite `live_force_kills_real_tree` to use `SpawnedTree` instead of a bare `Command`.

- [ ] **Step 2: `cargo test kill`. Expected: FAIL (message text) and compile errors (`adopt_new_descendants`, `testutil`)**
- [ ] **Step 3: Implement as specified**
- [ ] **Step 4: `cargo test` and `pgrep -f 'sleep 999'`. Expected: all pass; pgrep prints nothing**
- [ ] **Step 5: Commit** `fix: adopt children spawned during the grace period; honest status text`

---

### Task 3: UI fixes (`ui.rs`)

**Files:**
- Modify: `src/ui.rs`

**Interfaces:**
- Consumes: `kill::adopt_new_descendants`, `kill::testutil::SpawnedTree` (Task 2)
- Changes:
  - **Row clicks.** Each row is allocated with `Sense::hover()`, and the click comes from `ui.interact(rect, Id::unique(("row", row.key)), Sense::click())`. egui then matches a press to the process it was painted for, not to a list position.
  - **Arrows from the filter.** Up/Down while the filter has focus move the selection *and* surrender the filter's focus. Delete then works on what's highlighted. With no rows, nothing happens and focus stays in the filter.
  - **No expansion changes under a filter.** While `view.filter` isn't empty, Left/Right and toggle clicks leave `view.expanded` alone; a toggle click still selects the row.
  - **Fresh read before a kill.** `kill_selected` builds its snapshot from `build_tree(ProcSampler::new().sample(0, 1), self.show_kernel)`, not from `self.tree`. Children started since the last 1 s sample are included, and the CPU% history isn't disturbed.
  - **Adoption on each tick.** `tick` calls `kill::adopt_new_descendants(&mut self.pending, &self.tree, own pid)` right after `rebuild_tree`.
  - Test-only: `#[cfg(test)] painted: Vec<(ProcKey, Rect)>` records each painted row's rect, so tests can aim clicks.

- [ ] **Step 1: Failing tests.** Add them to `ui::tests` and reuse `app()`, `frame()`, `key()`, `type_str()`. Add a `click(ctx, a, pos)` helper that sends `PointerMoved` + `PointerButton { pressed: true }` in one frame and `PointerButton { pressed: false }` in the next.

```rust
#[test] fn click_selects_the_process_painted_under_the_pointer() {
    let ctx = egui::Context::default(); let mut a = app();
    frame(&ctx, &mut a, vec![]);
    let (_, b_rect) = a.painted[2];                    // third row: herdr-core (1664)
    a.latest.retain(|p| p.pid != 7012 && p.ppid != 7012 && p.ppid != 7127); // firefox (row 0) exits
    a.rebuild_tree();
    click(&ctx, &mut a, b_rect.center());
    assert_eq!(a.selected, Some((1664, 1664)));
}
#[test] fn arrow_from_filter_moves_focus_to_the_list() {
    let ctx = egui::Context::default(); let mut a = app();
    frame(&ctx, &mut a, vec![]);
    type_str(&ctx, &mut a, "yam");
    frame(&ctx, &mut a, key(Key::ArrowDown));
    frame(&ctx, &mut a, vec![]);
    assert_eq!(a.selected, Some((1664, 1664)));        // first row under the filter: herdr-core
    assert!(!ctx.memory(|m| m.has_focus(Id::unique(FILTER_ID))));
}
#[test] fn arrows_with_no_rows_keep_filter_focus() {
    let ctx = egui::Context::default(); let mut a = app();
    frame(&ctx, &mut a, vec![]);
    type_str(&ctx, &mut a, "zzz");
    frame(&ctx, &mut a, key(Key::ArrowDown));
    frame(&ctx, &mut a, vec![]);
    assert_eq!(a.selected, None);
    assert!(ctx.memory(|m| m.has_focus(Id::unique(FILTER_ID))));
}
#[test] fn expand_keys_and_toggles_are_ignored_under_a_filter() {
    let ctx = egui::Context::default(); let mut a = select_yambar(&ctx);
    frame(&ctx, &mut a, key(Key::ArrowUp));
    frame(&ctx, &mut a, key(Key::ArrowUp));             // herdr-core (1664)
    frame(&ctx, &mut a, key(Key::ArrowLeft));
    frame(&ctx, &mut a, key(Key::ArrowRight));
    let toggle = a.painted.iter().find(|(k, _)| *k == (1664, 1664)).unwrap().1;
    click(&ctx, &mut a, toggle.left_center() + vec2(COL_PID + PAD + 8.0, 0.0)); // on the ▾ of a depth-0 row
    assert!(a.view.expanded.is_empty());
}
#[test] fn kill_reads_proc_afresh() {
    // The tree is stale: it holds the shell but not the sleep it started.
    let t = crate::kill::testutil::SpawnedTree::spawn("sleep 999 & wait");
    std::thread::sleep(Duration::from_millis(100));
    let (stat, ..) = crate::procs::read_process(t.pid()).unwrap();
    let mut a = App::build();
    a.latest = vec![crate::procs::Process { key: (stat.pid, stat.starttime), pid: stat.pid, ppid: stat.ppid,
        name: stat.comm.clone(), state: 'S', uid: 0, rss: 0, cpu_pct: 0.0 }];
    a.rebuild_tree();
    a.selected = Some((stat.pid, stat.starttime));
    a.kill_selected(true);
    std::thread::sleep(Duration::from_millis(100));
    let child_alive = std::fs::read_dir("/proc").unwrap().flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
        .filter_map(|s| crate::procs::parse_pid_stat(&s))
        .any(|p| p.comm == "sleep" && p.ppid == stat.pid);
    assert!(!child_alive);
}
```

`kill_reads_proc_afresh` is the only UI test that sends signals, and only to the tree it spawned itself (Global Constraints).

- [ ] **Step 2: `cargo test ui::`. Expected: four FAIL** (wrong selection; focus kept in the filter; `expanded` non-empty; sleep child survives). `arrows_with_no_rows_keep_filter_focus` passes now. It guards the new focus hand-off against firing on an empty list, so it must still pass after Step 3.
- [ ] **Step 3: Implement the changes listed in Interfaces**
- [ ] **Step 4: `cargo test` and `cargo clippy --release --all-targets -- -D warnings`. Expected: all pass, clippy clean, `pgrep -f 'sleep 999'` empty**
- [ ] **Step 5: Reinstall and check by hand on sway.** Run `cargo install --path . --root ~/.local`, open the monitor with the yambar toggle, and check:
  - the table still draws correctly
  - clicking rows selects them
  - idle CPU stays under 1% of a core (`/proc/<pid>/stat` ticks over 30 s)
- [ ] **Step 6: Commit** `fix: process-keyed row clicks, arrows from the filter, no hidden expansion, fresh read before kill`
