# Activity Monitor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A small GPU-rendered Linux app that opens from yambar and shows system activity plus a sortable, filterable process tree, with one-key kills of whole process trees.

**Architecture:** Pure, unit-tested modules parse `/proc`, build the app tree, compute the visible rows and run the kill logic. A thin egui UI on eframe (default winit + wgpu backend) renders them. It repaints only on input and once a second via `request_repaint_after`, so an idle window costs almost nothing.

**Tech Stack:** Rust (rustc 1.100), `eframe 0.37` (default features; egui via `eframe::egui`), `libc 0.2`.

**Spec:** `docs/superpowers/specs/2026-11-30-activity-monitor-design.md`. Read it before starting any task; it is the source of truth for behaviour.

## Global Constraints

- Dependencies are exactly `eframe = "0.37"` (default features) and `libc = "0.2"`. Use egui through `eframe::egui`; don't add `egui` separately. Nothing else without asking.
- Linux only. Read `/proc` and `/sys` directly; never shell out (no `ps`, `fc-match`, `swaymsg` from the binary).
- Window title `Activity Monitor`; Wayland app_id `me.olenik.activity-monitor` (`ViewportBuilder::with_app_id`).
- Single-instance lock file: `$XDG_RUNTIME_DIR/activity-monitor.lock` (`flock` exclusive, non-blocking).
- Font: `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf`; fall back to egui's built-in font if missing.
- Catppuccin Mocha: base `#1e1e2e`, mantle `#181825`, surface0 `#313244`, surface1 `#45475a`, overlay0 `#6c7086`, text `#cdd6f4`, blue `#89b4fa`, yellow `#f9e2af`, red `#f38ba8`, green `#a6e3a1`.
- Sample interval 1 s; history length 60 samples.
- Process CPU% is per-core (one full core = 100%). Header CPU% is whole-machine (0–100).
- Default sort: Name ascending, case-insensitive. Ties break by PID.
- Graceful-kill escalation delay: 3 s.
- Unit tests live in `#[cfg(test)] mod tests` at the bottom of each module. Run with `cargo test`.

## Review Focus

1. **Odd process names**, such as `Isolated Web Co`, `(sd-pam)` and `a) b (c)`. Must parse by the last `)`. Tested in Task 3.
2. **First sample and zero deltas.** CPU% and disk rates must show 0, never NaN or inf. Tested in Tasks 2 and 3.
3. **Processes that exit mid-scan**, where `/proc/<pid>` disappears between listing and reading. They are skipped silently. Tested in Task 3.
4. **PID reuse between the kill snapshot and the signal.** The PID is skipped when its starttime differs. Tested in Task 6.
5. **Filter with no matches, then Enter.** There is no selection, no panic, and focus stays in the filter box. Tested in Task 5.

---

## File Structure

```
Cargo.toml
src/main.rs      – lock, NativeOptions, eframe::run_native
src/lock.rs      – single-instance flock
src/fmt.rs       – byte/rate/uptime formatting
src/theme.rs     – palette, cpu/psi colours, egui visuals + font loading
src/sysinfo.rs   – /proc/stat, meminfo, loadavg, uptime, pressure, diskstats; SystemSampler + History
src/procs.rs     – /proc/<pid>/* parsing, passwd users, ProcSampler
src/tree.rs      – app-root rules, Tree with subtree aggregates
src/view.rs      – sorting, filtering, expansion, frozen order → Vec<Row>
src/kill.rs      – snapshot, Signaller trait, graceful/force/escalation, status text
src/ui.rs        – App: EventHandler, header panel, process table, input, kill wiring
```

---

### Task 1: Window skeleton, lock, formatting and theme

This task proves the stack works on Matt's sway before anything is built on it.

**Files:**
- Create: `Cargo.toml`, `.gitignore` (`/target`), `src/main.rs`, `src/lock.rs`, `src/fmt.rs`, `src/theme.rs`, `src/ui.rs`

**Interfaces:**
- Produces:
  - `lock::acquire(path: &Path) -> std::io::Result<Option<File>>`: `Some(file)` = we own the lock (keep the `File` alive); `None` = another instance holds it.
  - `fmt::bytes(n: u64) -> String`, `fmt::rate(bytes_per_sec: f64) -> String`, `fmt::uptime(secs: u64) -> String`
  - `theme::{BASE, MANTLE, SURFACE0, SURFACE1, OVERLAY0, TEXT, BLUE, YELLOW, RED, GREEN}: egui::Color32`
  - `theme::cpu_fill(pct: f32) -> egui::Color32`, `theme::cpu_text(pct: f32) -> egui::Color32`, `theme::psi_color(pct: f32) -> egui::Color32`
  - `theme::apply(ctx: &egui::Context)`: sets dark visuals with the palette and loads the font.
  - `ui::App::new(cc: &eframe::CreationContext) -> App`, implementing `eframe::App`. It calls `theme::apply` in `new`, and every frame calls `ctx.request_repaint_after(Duration::from_secs(1))`.

- [ ] **Step 1: `cargo init --name activity-monitor`, add the two deps at the exact versions, write the failing tests**

```rust
// lock.rs
#[test] fn second_acquire_is_refused() {
    let p = std::env::temp_dir().join(format!("am-lock-{}", std::process::id()));
    let a = acquire(&p).unwrap();
    assert!(a.is_some());
    assert!(acquire(&p).unwrap().is_none());
    drop(a);
    assert!(acquire(&p).unwrap().is_some());
}
// fmt.rs
#[test] fn formats() {
    assert_eq!(bytes(512 * 1024), "512K");
    assert_eq!(bytes(18 * 1024 * 1024), "18M");
    assert_eq!(bytes(4_402_341_888), "4.1G");
    assert_eq!(rate(0.0), "0B/s");
    assert_eq!(rate(4.0 * 1024.0 * 1024.0), "4.0MB/s");
    assert_eq!(uptime(3 * 86400 + 4 * 3600 + 59), "3d 4h");
    assert_eq!(uptime(4 * 3600 + 12 * 60), "4h 12m");
    assert_eq!(uptime(12 * 60), "12m");
}
// theme.rs
#[test] fn cpu_scale() {
    assert_eq!(cpu_fill(0.0).a(), 0);
    assert_eq!(cpu_fill(100.0).a(), 255);
    assert_eq!(cpu_fill(250.0).a(), 255);           // clamped
    assert!((cpu_fill(50.0).a() as i32 - 128).abs() <= 1);
    assert_eq!(cpu_text(80.0), BASE);
    assert_eq!(cpu_text(20.0), TEXT);
    assert_eq!(psi_color(9.9), TEXT);
    assert_eq!(psi_color(10.0), YELLOW);
    assert_eq!(psi_color(40.0), RED);
}
```

- [ ] **Step 2: `cargo test`. Expected: compile failure (functions missing)**

- [ ] **Step 3: Implement**

The units are binary (1024), and the suffixes are `K`, `M` and `G`. `G` gets one decimal place; `K` and `M` get none. `rate` uses `B/s`, `KB/s` and `MB/s`, with one decimal place for MB/s.

`cpu_fill` is RED with alpha `round(clamp(pct/100, 0, 1) * 255)`; use `Color32::from_rgba_unmultiplied`. `cpu_text` returns BASE when `pct > 50`.

`lock::acquire` opens the file with create+write and calls `libc::flock(fd, LOCK_EX | LOCK_NB)`. EWOULDBLOCK means `Ok(None)`.

`theme::apply` reads the font file, and on success sets it as the first font for both `Proportional` and `Monospace`.

`main.rs`:
1. Acquire the lock under `$XDG_RUNTIME_DIR` (fall back to `/tmp`). If it's held, exit with code 0.
2. Call `eframe::run_native("Activity Monitor", options, …)`. The `ViewportBuilder` sets the title, `with_app_id("me.olenik.activity-monitor")` and `with_inner_size([900.0, 650.0])`.

For now, the app's per-frame method just shows a CentralPanel with the text "Activity Monitor". Below, "the frame method" means whichever per-frame method `eframe::App` requires in 0.37.

- [ ] **Step 4: `cargo test`. Expected: all pass**

- [ ] **Step 5: Manual check on sway (report results in the commit message)**

Run `cargo run --release` and check:
- A window tiles normally and is themed.
- `swaymsg -t get_tree | grep -o '"app_id": "[^"]*"'` includes `me.olenik.activity-monitor`.
- Typing into a test `TextEdit` works.
- A second `cargo run` exits immediately.
- `top -p $(pgrep activity-monit)` shows under 1% CPU while idle.

If the app_id is missing, stop and tell the user, because the yambar focus command in Task 9 depends on it. Also report the release build's cold launch time and binary size, since the wgpu backend is the heaviest part of the build.

- [ ] **Step 6: Commit** `feat: window skeleton, single-instance lock, theme and formatting`

---

### Task 2: System metrics (`sysinfo.rs`)

**Interfaces:**
- Produces:
  - `struct CpuTimes { total: u64, idle: u64, iowait: u64 }`. `total` = user+nice+system+idle+iowait+irq+softirq+steal (exclude guest/guest_nice).
  - `parse_proc_stat(s: &str) -> Option<(CpuTimes, Vec<CpuTimes>)>`: aggregate line, then cpuN lines in order.
  - `cpu_pct(prev: &CpuTimes, cur: &CpuTimes) -> (f32, f32)`: (busy%, iowait%), where busy = Δtotal − Δidle − Δiowait. Returns `(0.0, 0.0)` when Δtotal == 0.
  - `struct MemInfo { total_kb, available_kb, swap_total_kb, swap_free_kb: u64 }`; `parse_meminfo(s) -> Option<MemInfo>`
  - `parse_loadavg(s) -> Option<[f32; 3]>`, `parse_uptime(s) -> Option<u64>` (whole seconds)
  - `parse_psi_some_avg10(s) -> Option<f32>`
  - `parse_diskstats(s: &str, is_whole_disk: impl Fn(&str) -> bool) -> (u64, u64)`: summed sectors (read, written). It skips names starting with `loop`, `ram`, `zram` or `dm-` before asking `is_whole_disk`.
  - `struct History { … }`, with `push(v: f32)` (capacity 60, oldest dropped) and `values(&self) -> &VecDeque<f32>`.
  - `struct SystemSnapshot { cpu_pct: f32, core_pct: Vec<f32>, iowait_pct: f32, mem_used: u64, mem_total: u64, swap_used: u64, swap_total: u64, load: [f32; 3], uptime_secs: u64, psi_cpu: Option<f32>, psi_mem: Option<f32>, psi_io: Option<f32>, disk_read_bps: Option<f64>, disk_write_bps: Option<f64> }`. Byte fields are in bytes.
  - `struct SystemSampler { pub cpu_history: History, pub mem_history: History, … }` with `new() -> Self` and `sample(&mut self, now: Instant) -> SystemSnapshot`. It also exposes `last_total_delta(&self) -> u64` (Δ of the aggregate `total` from the latest sample) and `ncores(&self) -> usize`, which Task 3 uses for per-core process CPU%. The live `is_whole_disk` is `/sys/block/<name>` exists. A missing file means `None` / 0, never an error. The first sample reports 0 CPU and `None` disk rates.

- [ ] **Step 1: Failing tests**

```rust
const STAT_A: &str = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 50 0 25 400 25 0 0 0 0 0\ncpu1 50 0 25 400 25 0 0 0 0 0\nintr 1 2\n";
const STAT_B: &str = "cpu  200 0 100 1500 100 0 0 0 0 0\ncpu0 100 0 50 750 50 0 0 0 0 0\ncpu1 100 0 50 750 50 0 0 0 0 0\n";
#[test] fn stat_parses() {
    let (all, cores) = parse_proc_stat(STAT_A).unwrap();
    assert_eq!((all.total, all.idle, all.iowait), (1000, 800, 50));
    assert_eq!(cores.len(), 2);
}
#[test] fn cpu_delta() {
    let (a, _) = parse_proc_stat(STAT_A).unwrap(); let (b, _) = parse_proc_stat(STAT_B).unwrap();
    let (busy, io) = cpu_pct(&a, &b);
    assert!((busy - 16.67).abs() < 0.01 && (io - 5.56).abs() < 0.01);
    assert_eq!(cpu_pct(&a, &a), (0.0, 0.0));          // zero delta, no NaN
}
#[test] fn meminfo_parses() {
    let m = parse_meminfo("MemTotal: 32000000 kB\nMemFree: 1 kB\nMemAvailable: 22000000 kB\nSwapTotal: 8000000 kB\nSwapFree: 8000000 kB\n").unwrap();
    assert_eq!((m.total_kb, m.available_kb, m.swap_total_kb, m.swap_free_kb), (32000000, 22000000, 8000000, 8000000));
}
#[test] fn small_files() {
    assert_eq!(parse_loadavg("2.10 1.80 1.50 3/900 1234\n"), Some([2.1, 1.8, 1.5]));
    assert_eq!(parse_uptime("273600.55 1000.0\n"), Some(273600));
    assert_eq!(parse_psi_some_avg10("some avg10=12.50 avg60=1.00 avg300=0.00 total=5\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"), Some(12.5));
    assert_eq!(parse_psi_some_avg10(""), None);
}
#[test] fn diskstats_whole_disks_only() {
    let s = " 259 0 nvme0n1 100 0 2000 0 50 0 4000 0 0 0 0\n 259 1 nvme0n1p1 10 0 200 0 5 0 400 0 0 0 0\n 7 0 loop0 1 0 99 0 1 0 99 0 0 0 0\n 254 0 zram0 1 0 99 0 1 0 99 0 0 0 0\n";
    assert_eq!(parse_diskstats(s, |n| n == "nvme0n1" || n == "loop0" || n == "zram0"), (2000, 4000));
}
#[test] fn history_caps_at_60() {
    let mut h = History::default(); for i in 0..70 { h.push(i as f32); }
    assert_eq!(h.values().len(), 60); assert_eq!(h.values()[0], 10.0);
}
#[test] fn live_sample_smoke() {                          // runs against real /proc
    let mut s = SystemSampler::new(); let snap = s.sample(std::time::Instant::now());
    assert!(snap.mem_total > 0 && !snap.core_pct.is_empty() && snap.cpu_pct.is_finite());
}
```

- [ ] **Step 2: `cargo test sysinfo`. Expected: FAIL (missing items)**
- [ ] **Step 3: Implement as specified in Interfaces.** Disk bytes/s = Δsectors × 512 ÷ elapsed seconds.
- [ ] **Step 4: `cargo test sysinfo`. Expected: PASS**
- [ ] **Step 5: Commit** `feat: system metrics sampling`

---

### Task 3: Processes (`procs.rs`)

**Interfaces:**
- Consumes: `SystemSampler::last_total_delta()` and `ncores()` from Task 2.
- Produces:
  - `type ProcKey = (i32, u64)`, meaning (pid, starttime)
  - `struct ProcStat { pid: i32, comm: String, state: char, ppid: i32, ticks: u64, starttime: u64 }` (ticks = utime + stime)
  - `parse_pid_stat(s: &str) -> Option<ProcStat>`: comm is the text between the first `(` and the **last** `)`.
  - `parse_statm_rss_pages(s: &str) -> Option<u64>` (second field), `parse_status_uid(s: &str) -> Option<u32>` (first number on the `Uid:` line)
  - `display_name(comm: &str, cmdline: &[u8]) -> String`: if `comm.len() == 15` and argv[0] (up to the first NUL) is non-empty, return its basename; otherwise return `comm`.
  - `proc_cpu_pct(prev_ticks: Option<u64>, cur_ticks: u64, total_delta: u64, ncores: usize) -> f32` = Δticks ÷ (total_delta / ncores) × 100. Returns 0 when total_delta == 0 or `prev_ticks` is `None` (a new process).
  - `struct Process { pub key: ProcKey, pub pid: i32, pub ppid: i32, pub name: String, pub state: char, pub uid: u32, pub rss: u64 /* bytes */, pub cpu_pct: f32 }`
  - `read_process(pid: i32) -> Option<(ProcStat, u32, u64, String)>`: (stat, uid, rss bytes, display name). Returns `None` if any file is missing.
  - `struct ProcSampler`, with `new() -> Self` and `sample(&mut self, total_delta: u64, ncores: usize) -> Vec<Process>`. It keeps previous ticks per `ProcKey`, lists numeric `/proc` entries, and skips any that vanish.
  - `parse_passwd(s: &str) -> HashMap<u32, String>`; `struct Users`, with `load() -> Self` (reads `/etc/passwd` once) and `name(&self, uid: u32) -> String` (falls back to the uid as a string).

- [ ] **Step 1: Failing tests**

```rust
#[test] fn stat_line() {
    let p = parse_pid_stat("7546 (Isolated Web Co) S 7127 7012 7012 0 -1 4194560 100 0 0 0 1500 300 0 0 20 0 30 0 123456 1000000 5000").unwrap();
    assert_eq!((p.pid, p.comm.as_str(), p.state, p.ppid, p.ticks, p.starttime), (7546, "Isolated Web Co", 'S', 7127, 1800, 123456));
}
#[test] fn stat_line_hostile_name() {
    let p = parse_pid_stat("42 (a) b (c)) R 1 1 1 0 -1 0 0 0 0 0 5 5 0 0 20 0 1 0 99").unwrap();
    assert_eq!((p.comm.as_str(), p.state, p.ppid, p.starttime), ("a) b (c)", 'R', 1, 99));
    assert!(parse_pid_stat("").is_none());
}
#[test] fn small_parsers() {
    assert_eq!(parse_statm_rss_pages("1000 250 30 1 0 100 0\n"), Some(250));
    assert_eq!(parse_status_uid("Name:\tx\nUid:\t1000\t1000\t1000\t1000\n"), Some(1000));
}
#[test] fn names() {
    assert_eq!(display_name("firefox", b"/usr/lib/firefox/firefox\0-new\0"), "firefox");
    assert_eq!(display_name("xdg-desktop-por", b"/usr/lib/xdg-desktop-portal-wlr\0"), "xdg-desktop-portal-wlr");
    assert_eq!(display_name("xdg-desktop-por", b""), "xdg-desktop-por");
}
#[test] fn per_core_cpu() {
    assert_eq!(proc_cpu_pct(Some(100), 150, 1200, 12), 50.0);
    assert_eq!(proc_cpu_pct(Some(0), 1200, 1200, 12), 1200.0);  // all 12 cores busy
    assert_eq!(proc_cpu_pct(Some(100), 150, 0, 12), 0.0);
    assert_eq!(proc_cpu_pct(None, 150, 1200, 12), 0.0);         // first sighting
}
#[test] fn vanished_pid_is_none() { assert!(read_process(i32::MAX).is_none()); }
#[test] fn passwd() {
    let u = parse_passwd("root:x:0:0::/root:/bin/bash\nmatt:x:1000:1000::/home/matt:/bin/zsh\n");
    assert_eq!(u.get(&1000).map(String::as_str), Some("matt"));
}
#[test] fn live_sample_includes_self() {
    let ps = ProcSampler::new().sample(0, 1);
    assert!(ps.iter().any(|p| p.pid == std::process::id() as i32));
}
```

- [ ] **Step 2: `cargo test procs`. Expected: FAIL**
- [ ] **Step 3: Implement as specified.** Get the page size with `libc::sysconf(_SC_PAGESIZE)`. `sample` passes `prev.get(&key).copied()` to `proc_cpu_pct`. It then replaces the stored map, which drops exited processes.
- [ ] **Step 4: `cargo test procs`. Expected: PASS**
- [ ] **Step 5: Commit** `feat: process sampling`

---

### Task 4: App tree (`tree.rs`)

**Interfaces:**
- Consumes: `Process`, `ProcKey` (Task 3)
- Produces:
  - `const COMPOSITORS: &[&str] = &["sway", "labwc", "Hyprland", "river", "niri", "wayfire", "Xorg", "Xwayland"]`
  - `fn is_session_root(pid: i32, name: &str) -> bool`: pid 0 or 1, name `systemd`, or a name in COMPOSITORS. PID 0 never appears as a process, but a ppid of 0 counts as having a session-root parent.
  - `struct Node { pub proc: Process, pub children: Vec<usize>, pub subtree_cpu: f32, pub subtree_rss: u64, pub subtree_count: usize }` (subtree values include the node itself)
  - `struct Tree { pub nodes: Vec<Node>, pub roots: Vec<usize>, pub index: HashMap<ProcKey, usize> }`, with `fn get(&self, key: ProcKey) -> Option<&Node>`
  - `fn build_tree(procs: Vec<Process>, show_kernel: bool) -> Tree`

  Rules:
  - A node is a root if its ppid is 0, its parent is missing, or its parent is a session root.
  - PID 1 is a root with no children, because all its children are roots.
  - Kernel threads (pid 2 and anything with ppid 2) are left out unless `show_kernel` is set.

- [ ] **Step 1: Failing tests.** Use a helper `p(pid, ppid, name, cpu, rss)` that builds a `Process` with `key = (pid, pid as u64)`. The fixture is the live session from the spec.

```rust
fn session() -> Vec<Process> { vec![
    p(1,0,"systemd",0.,10), p(2,0,"kthreadd",0.,0), p(15,2,"ksoftirqd/0",1.,0),
    p(1061,1,"systemd",0.,10), p(1642,1,"herdr-app",1.,100), p(1644,1642,"herdr-core",0.5,40),
    p(1664,1061,"herdr-core",0.,10), p(2634,1664,"zsh",0.,5), p(5971,2634,"yambar",0.3,18),
    p(1067,1,"sddm",0.,5), p(1164,1067,"sddm-helper",0.,5), p(1233,1164,"sway",2.,200), p(1273,1233,"swaybg",0.,30),
    p(7012,1,"firefox",10.,1000), p(7127,7012,"forkserver",0.,50), p(7546,7127,"Isolated Web Co",30.,900),
]}
fn root_pids(t: &Tree) -> Vec<i32> { let mut v: Vec<i32> = t.roots.iter().map(|&i| t.nodes[i].proc.pid).collect(); v.sort(); v }
#[test] fn app_roots() {
    assert_eq!(root_pids(&build_tree(session(), false)), vec![1, 1061, 1067, 1273, 1642, 1664, 7012]);
    assert_eq!(root_pids(&build_tree(session(), true)), vec![1, 2, 1061, 1067, 1273, 1642, 1664, 7012]);
}
#[test] fn session_roots_keep_no_promoted_children() {
    let t = build_tree(session(), false);
    assert!(t.get((1, 1)).unwrap().children.is_empty());
    assert!(t.get((1061, 1061)).unwrap().children.is_empty());
    assert!(t.get((1233, 1233)).unwrap().children.is_empty());     // swaybg promoted
    assert_eq!(t.get((1164, 1164)).unwrap().children.len(), 1);    // sway nested under sddm-helper
}
#[test] fn aggregates() {
    let t = build_tree(session(), false);
    let ff = t.get((7012, 7012)).unwrap();
    assert_eq!((ff.subtree_count, ff.subtree_cpu, ff.subtree_rss), (3, 40.0, 1950));
}
#[test] fn orphan_with_missing_parent_is_root() {
    let t = build_tree(vec![p(500, 499, "orphan", 0., 0)], false);
    assert_eq!(root_pids(&t), vec![500]);
}
```

- [ ] **Step 2: `cargo test tree`. Expected: FAIL**
- [ ] **Step 3: Implement `build_tree`.** Index by pid, link children, then compute aggregates with a post-order walk.
- [ ] **Step 4: `cargo test tree`. Expected: PASS**
- [ ] **Step 5: Commit** `feat: build app process tree`

---

### Task 5: Visible rows: sort, filter, expand, freeze (`view.rs`)

**Interfaces:**
- Consumes: `Tree`, `Node`, `ProcKey` (Task 4)
- Produces:
  - `enum SortKey { Pid, Name, Cpu, Mem }`; `struct SortSpec { pub key: SortKey, pub descending: bool }`
  - `impl Default for SortSpec`: Name ascending.
  - `SortSpec::clicked(self, key: SortKey) -> SortSpec`: the same key flips direction. A new key starts Name/Pid ascending and Cpu/Mem descending.
  - `struct ViewState { pub expanded: HashSet<ProcKey>, pub filter: String, pub sort: SortSpec }` (Default)
  - `struct Row { pub key: ProcKey, pub pid: i32, pub depth: usize, pub prefix: String, pub name: String, pub cpu: f32, pub rss: u64, pub uid: u32, pub state: char, pub count: Option<usize>, pub expanded: bool, pub matches: bool }`
    - `count` is `Some(subtree_count)` only when the node has children.
    - `prefix` is the tree guides for depth > 0, built from `"│ "`, `"  "`, `"├ "` and `"└ "`.
    - `cpu` and `rss` are subtree values when the row is collapsed with children, and its own values otherwise.
  - `fn visible_rows(tree: &Tree, view: &ViewState, frozen: Option<&HashMap<ProcKey, usize>>) -> Vec<Row>`
    - Siblings are sorted by the displayed value, with ties broken by pid. Name comparison is case-insensitive.
    - If `frozen` is `Some`, siblings are ordered by their position in the map instead. Keys missing from the map go last, ordered by pid.
    - A non-empty filter (case-insensitive substring of the name) shows only matching nodes and their ancestors. While a filter is active, every shown ancestor of a match counts as expanded.
  - `fn order_map(rows: &[Row]) -> HashMap<ProcKey, usize>`
  - `fn first_match(rows: &[Row]) -> Option<ProcKey>`

- [ ] **Step 1: Failing tests** (reuse Task 4's `session()` fixture; make it `pub(crate)` under `#[cfg(test)]` in `tree.rs`)

```rust
fn names(r: &[Row]) -> Vec<&str> { r.iter().map(|r| r.name.as_str()).collect() }
#[test] fn default_is_collapsed_by_name() {
    let rows = visible_rows(&build_tree(session(), false), &ViewState::default(), None);
    assert_eq!(names(&rows), vec!["firefox", "herdr-app", "herdr-core", "sddm", "swaybg", "systemd", "systemd"]);
    assert_eq!((rows[0].cpu, rows[0].count), (40.0, Some(3)));
    assert_eq!(rows[5].pid, 1);                                   // tie broken by pid
}
#[test] fn expanded_shows_own_values_and_children() {
    let mut v = ViewState::default(); v.expanded.insert((7012, 7012));
    let rows = visible_rows(&build_tree(session(), false), &v, None);
    assert_eq!(names(&rows)[..3], ["firefox", "forkserver", "herdr-app"]);
    assert_eq!((rows[0].cpu, rows[1].depth, rows[1].cpu), (10.0, 1, 30.0)); // forkserver collapsed → subtree
}
#[test] fn sort_by_cpu_desc() {
    let mut v = ViewState::default(); v.sort = v.sort.clicked(SortKey::Cpu);
    assert!(v.sort.descending);
    let rows = visible_rows(&build_tree(session(), false), &v, None);
    assert_eq!(rows[0].name, "firefox"); assert_eq!(rows[1].name, "sddm"); // 40.0 then 2.0
}
#[test] fn filter_shows_ancestors_expanded() {
    let mut v = ViewState::default(); v.filter = "YAM".into();
    let rows = visible_rows(&build_tree(session(), false), &v, None);
    assert_eq!(names(&rows), vec!["herdr-core", "zsh", "yambar"]);
    assert_eq!(rows.iter().map(|r| r.matches).collect::<Vec<_>>(), vec![false, false, true]);
    assert_eq!(first_match(&rows), Some((5971, 5971)));
}
#[test] fn filter_without_match() {
    let mut v = ViewState::default(); v.filter = "zzz".into();
    let rows = visible_rows(&build_tree(session(), false), &v, None);
    assert!(rows.is_empty()); assert_eq!(first_match(&rows), None);
}
#[test] fn frozen_order_holds_and_appends_new() {
    let t = build_tree(session(), false);
    let mut map = order_map(&visible_rows(&t, &ViewState::default(), None));
    map.remove(&(1642, 1642));                                    // pretend herdr-app is new
    let mut v = ViewState::default(); v.sort = v.sort.clicked(SortKey::Cpu); // sort change ignored while frozen
    let rows = visible_rows(&t, &v, Some(&map));
    assert_eq!(names(&rows), vec!["firefox", "herdr-core", "sddm", "swaybg", "systemd", "systemd", "herdr-app"]);
}
```

- [ ] **Step 2: `cargo test view`. Expected: FAIL**
- [ ] **Step 3: Implement.** Use a recursive walk from the roots. For the filter, first compute per node whether it or any descendant matches.
- [ ] **Step 4: `cargo test view`. Expected: PASS**
- [ ] **Step 5: Commit** `feat: sorted, filtered, freezable tree rows`

---

### Task 6: Kill logic (`kill.rs`)

**Interfaces:**
- Consumes: `Tree`, `ProcKey` (Task 4); `parse_pid_stat` (Task 3)
- Produces:
  - `enum Sig { Term, Kill }`; `enum KillError { Permission, Gone, Other(i32) }`
  - `trait Signaller { fn starttime(&self, pid: i32) -> Option<u64>; fn send(&mut self, pid: i32, sig: Sig) -> Result<(), KillError>; }`
  - `struct LiveSignaller`: `starttime` reads `/proc/<pid>/stat`; `send` calls `libc::kill`, mapping EPERM to `Permission` and ESRCH to `Gone`.
  - `fn snapshot(tree: &Tree, root: ProcKey, self_pid: i32) -> Vec<ProcKey>`: post-order (descendants first, root last), excluding `self_pid`.
  - `fn send_checked(s: &mut impl Signaller, key: ProcKey, sig: Sig) -> Result<(), KillError>`: returns `Err(Gone)` without sending if the starttime is missing or differs.
  - `#[derive(Default, Debug, PartialEq)] struct Outcome { pub sent: usize, pub denied: usize, pub gone: usize }`
  - `struct PendingKill { pub targets: Vec<ProcKey>, pub deadline: Instant }`
  - `fn force(s, targets: &[ProcKey]) -> Outcome`: sends Kill to every target in order.
  - `fn graceful(s, targets: &[ProcKey], now: Instant) -> (Outcome, PendingKill)`: sends Term to the last target (the root) only; the deadline is now + 3 s.
  - `fn escalate_due(s, pending: &mut Vec<PendingKill>, now: Instant) -> Outcome`: for each entry past its deadline, `force` the targets and remove the entry.
  - `fn escalate_all(s, pending: &mut Vec<PendingKill>) -> Outcome`, used on exit.
  - `fn message_graceful(name: &str, n: usize, o: &Outcome, user: &str) -> String`, `fn message_force(name: &str, n: usize, o: &Outcome, user: &str) -> String`, `fn message_escalated(o: &Outcome) -> Option<String>`

- [ ] **Step 1: Failing tests.** `Fake` holds `starttimes: HashMap<i32, u64>`, `denied: HashSet<i32>` and `sent: Vec<(i32, Sig)>`; `send` removes the pid on Kill.

```rust
#[test] fn snapshot_is_post_order_and_skips_self() {
    let t = build_tree(session(), false);
    assert_eq!(snapshot(&t, (7012, 7012), 0), vec![(7546, 7546), (7127, 7127), (7012, 7012)]);
    assert_eq!(snapshot(&t, (7012, 7012), 7127), vec![(7546, 7546), (7012, 7012)]);
    assert_eq!(snapshot(&t, (1061, 1061), 0), vec![(1061, 1061)]);    // promoted apps untouched
}
#[test] fn force_kills_all_children_first() {
    let mut f = Fake::with(&[7546, 7127, 7012]);
    let o = force(&mut f, &[(7546, 7546), (7127, 7127), (7012, 7012)]);
    assert_eq!(o.sent, 3); assert_eq!(f.sent.iter().map(|s| s.0).collect::<Vec<_>>(), vec![7546, 7127, 7012]);
}
#[test] fn graceful_then_escalates_leftovers_after_3s() {
    let t0 = Instant::now(); let targets = [(7546, 7546), (7127, 7127), (7012, 7012)];
    let mut f = Fake::with(&[7546, 7127, 7012]);
    let (o, p) = graceful(&mut f, &targets, t0);
    assert_eq!((o.sent, f.sent.clone()), (1, vec![(7012, Sig::Term)]));
    f.starttimes.remove(&7012);                                   // root exited cleanly
    let mut pend = vec![p];
    assert_eq!(escalate_due(&mut f, &mut pend, t0 + Duration::from_millis(2900)).sent, 0);
    let o = escalate_due(&mut f, &mut pend, t0 + Duration::from_secs(3));
    assert_eq!((o.sent, o.gone), (2, 1)); assert!(pend.is_empty());
}
#[test] fn pid_reuse_is_skipped() {
    let mut f = Fake::with(&[7012]); f.starttimes.insert(7012, 999);
    assert!(matches!(send_checked(&mut f, (7012, 7012), Sig::Kill), Err(KillError::Gone)));
    assert!(f.sent.is_empty());
}
#[test] fn permission_counted() {
    let mut f = Fake::with(&[1067]); f.denied.insert(1067);
    assert_eq!(force(&mut f, &[(1067, 1067)]), Outcome { sent: 0, denied: 1, gone: 0 });
}
#[test] fn escalate_all_on_exit() {
    let mut f = Fake::with(&[10, 11]);
    let mut pend = vec![PendingKill { targets: vec![(11, 11), (10, 10)], deadline: Instant::now() + Duration::from_secs(60) }];
    assert_eq!(escalate_all(&mut f, &mut pend).sent, 2);
}
#[test] fn messages() {
    let ok = Outcome { sent: 1, denied: 0, gone: 0 };
    assert_eq!(message_graceful("firefox", 15, &ok, "matt"), "Sent SIGTERM to firefox (15 processes)");
    assert_eq!(message_force("firefox", 15, &Outcome { sent: 15, ..Default::default() }, "matt"), "Force-killed firefox (15 processes)");
    assert_eq!(message_force("sddm", 3, &Outcome { sent: 0, denied: 3, gone: 0 }, "root"), "Permission denied: sddm (root)");
    assert_eq!(message_force("x", 4, &Outcome { sent: 2, denied: 2, gone: 0 }, "matt"), "Force-killed x (4 processes), 2 denied");
    assert_eq!(message_escalated(&Outcome { sent: 3, ..Default::default() }).as_deref(), Some("Force-killed 3 leftover processes"));
    assert_eq!(message_escalated(&Outcome::default()), None);
}
```

The message rules:
- If everything was denied, return `Permission denied: {name} ({user})`.
- Otherwise use the base text, with `, {k} denied` appended when k > 0.
- "processes" stays plural; n counts the processes in the snapshot.

- [ ] **Step 2: `cargo test kill`. Expected: FAIL**
- [ ] **Step 3: Implement as specified**
- [ ] **Step 4: `cargo test kill`. Expected: PASS**
- [ ] **Step 5: Commit** `feat: process tree kill logic`

---

### Task 7: Header panel (`ui.rs`)

**Interfaces:**
- Consumes: `SystemSampler`/`SystemSnapshot` (Task 2), `fmt::*`, `theme::*` (Task 1)
- Produces: `App` fields `sys: SystemSampler`, `snap: SystemSnapshot` and `last_sample: Instant`. `App::tick(&mut self, now: Instant)` resamples when at least 1 s has passed. Task 8 extends `tick` to refresh processes too.

- [ ] **Step 1: Implement** a `TopBottomPanel::top` that follows the spec's layout:
  - Row 1: CPU % with a 60-sample sparkline (painter polyline in BLUE over SURFACE0, about 120×18 px), load averages and uptime.
  - Row 2: one small bar per core (fill height = %, BLUE) and the iowait %.
  - Row 3: memory used/total with its sparkline, and swap. Swap text is YELLOW when used > 0, otherwise OVERLAY0.
  - Row 4: pressure cpu/mem/io coloured with `psi_color`, and disk read/write rates.

  Hide any item whose value is `None`. Call `tick` at the top of the frame method.
- [ ] **Step 2: Verify by hand.** Run `cargo run --release` and run `stress-ng --cpu 2 -t 10s`, or `yes > /dev/null` in two terminals. CPU % and the sparkline rise, two core bars fill, and the numbers update once a second while the window is idle.
- [ ] **Step 3: `cargo test && cargo clippy -- -D warnings`. Expected: clean**
- [ ] **Step 4: Commit** `feat: system activity header`

---

### Task 8: Process table, filter and keyboard (`ui.rs`)

**Interfaces:**
- Consumes: `ProcSampler`, `Users` (Task 3), `build_tree` (Task 4), `visible_rows`/`order_map`/`first_match`/`ViewState`/`SortSpec` (Task 5)
- Produces the `App` fields that Task 9 uses:
  - `tree: Tree`, `view: ViewState`, `rows: Vec<Row>`, `selected: Option<ProcKey>`
  - `frozen: Option<HashMap<ProcKey, usize>>`, `pointer_over_list: bool`, `show_kernel: bool`
  - `dying: HashSet<ProcKey>`, `status: String`

- [ ] **Step 1: Implement the refresh.** `tick` samples processes with `sys.last_total_delta()` and `sys.ncores()`, then rebuilds `tree`.

  Rows are recomputed every frame from `tree` and `view`:
  - The order freezes when `pointer_over_list || selected.is_some()`. When it starts freezing, set `frozen = Some(order_map(&rows))`; when neither condition holds any more, set it back to `None`.
  - Clicking a column header while frozen applies the new `SortSpec`, computes the rows without the freeze, and resets `frozen` to their new `order_map`.

  Clear `selected` if its key is no longer in the tree.
- [ ] **Step 2: Implement the table** in the CentralPanel, using hand-rolled rows (no `egui_extras`):
  - **Toolbar:** the filter `TextEdit`, which has focus on the first frame; a `kernel threads` checkbox; and `Kill` and `Force` buttons. The buttons are disabled with no selection.
  - **Header row:** `PID Name CPU% Mem User State`. PID, Name, CPU% and Mem are clickable and show ▲/▼ on the active key. `sorting paused` (OVERLAY0) shows while frozen.
  - **Body:** a `ScrollArea` of rows. Each row has a ▸/▾ toggle when `count` is Some, the `prefix`, then the name with ` ({count})`. Numbers are right-aligned in monospace.
  - **CPU% cell:** a background rect in `cpu_fill(cpu)` with text in `cpu_text(cpu)`.
  - **Highlights:** names matching the filter are BLUE. The selected row's background is SURFACE1. Rows in `dying` are drawn in OVERLAY0.
  - **Bottom panel:** a one-line `status`.
- [ ] **Step 3: Implement the keys:**
  - **Enter** in the filter selects `first_match` and moves focus to the list. With no match, nothing happens.
  - **Up/Down** move the selection.
  - **Right/Left** expand or collapse the selected row.
  - **Escape** clears the filter if it is non-empty; otherwise it clears the selection if there is one; otherwise it closes the window (`ctx.send_viewport_cmd(egui::ViewportCommand::Close)`).
  - Clicking a row selects it.
- [ ] **Step 4: Verify by hand.**
  - The default view is collapsed and sorted by name.
  - Start `yes > /dev/null` from a terminal. Its row shows about 100% with a solid red cell, and its terminal app row is also red-tinted.
  - Hovering the list shows `sorting paused`, and rows don't move while CPU changes.
  - Typing `yes` and pressing Enter selects it.
  - Escape steps back through the filter, then the selection, then closes the window.
- [ ] **Step 5: `cargo test && cargo clippy -- -D warnings`**
- [ ] **Step 6: Commit** `feat: process tree table with sort, filter and keyboard`

---

### Task 9: Kill wiring, install and yambar

**Interfaces:**
- Consumes: everything in `kill.rs` (Task 6); the `App` fields from Task 8.

- [ ] **Step 1: Wire the kills.**
  - `Delete`/`Kill` runs `snapshot` on the selected row, then `graceful` through `LiveSignaller`. It pushes the pending kill, adds the snapshot to `dying`, and sets `status` to `message_graceful`.
  - `Shift+Delete`/`Force` does the same with `force` and `message_force`.
  - In `tick`, call `escalate_due` and show `message_escalated` when it returns `Some`. Drop keys from `dying` once they leave the tree.
  - Implement `eframe::App::on_exit` to call `escalate_all`. It runs on every close path: Escape, the WM's close and sway's kill.
  - The name and user in messages come from the selected row and `Users::name(uid)`.
- [ ] **Step 2: Verify by hand.**
  - Run `setsid sh -c 'sleep 999 & sleep 999 & wait' &`, filter on `sh`, select it, then press Delete. Within 3 s `pgrep -f 'sleep 999'` prints nothing, and the status line shows the SIGTERM message. (`sh` waiting in `wait` exits on TERM; the sleeps are force-killed by the escalation.)
  - Repeat with Shift+Delete. Everything is gone at once.
  - Select a root-owned process and press Shift+Delete. The status shows `Permission denied: … (root)`.
  - Start a graceful kill of a tree whose children ignore TERM (`sh -c 'trap "" TERM; sleep 999 & wait'`), then close the window straight away. `pgrep -f 'sleep 999'` is empty.
- [ ] **Step 3: Install.** Run `cargo install --path . --root ~/.local` and confirm `~/.local/bin/activity-monitor` exists.
- [ ] **Step 4: yambar.** Show Matt the diff before saving; these are his live configs. Add `on-click` to the CPU `string` and to both memory/swap strings:
  - In `~/.config/yambar/sway.yml`: `on-click: sh -c 'swaymsg -q "[app_id=me.olenik.activity-monitor] focus" || activity-monitor'`
  - In `~/.config/yambar/config.yml`: `on-click: activity-monitor`

  Then reload yambar (Matt restarts it, or `pkill yambar` while sway's `exec` doesn't respawn it, so ask first).
- [ ] **Step 5: Measure and record in the commit message.**
  - Launch to first frame: `time` from the click to the window appearing, which should be well under 200 ms.
  - Idle CPU with the window open, which should be under 1% of one core.
  - Binary size.
  - Clicking the bar item twice focuses the existing window.
- [ ] **Step 6: `cargo test && cargo clippy -- -D warnings`, then commit** `feat: kill wiring; install and yambar hookup`. Commit only the repo changes; the yambar configs live outside it.
