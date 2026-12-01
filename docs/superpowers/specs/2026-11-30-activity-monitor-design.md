# Activity Monitor — Design

Date: 2026-11-30
Status: approved 2026-11-30

## Intent

A small native desktop app that opens when Matt clicks the CPU or memory
item in yambar. He opens it for two reasons:

1. **Diagnosing** why the system is slow or misbehaving.
2. **Killing a misbehaving app by name**, quickly, with the app's whole
   process tree going away.

It is a normal tiled window (sway, labwc or any other WM). It is not
floating, not modal and not a layer-shell popup. On sway it opens as a
narrow column at the right edge and the bar item toggles it, like a
pull-out.

## Goals

- Show system activity at a glance: CPU (total, per-core, 60 s history),
  memory and swap (with history), load average, uptime, iowait, pressure
  stall info (PSI) and disk throughput.
- Show all processes as a **process tree**, grouped into "apps" (defined
  below), sortable by CPU, memory and name.
- Type-to-filter by process name, then kill with one key press. Killing
  takes out the selected process and everything below it.
- Start fast and stay light: GPU-rendered through eframe, minimal
  dependencies, near-zero CPU use while idle.

## Non-goals

- Mobile, macOS, Windows. Linux only, reading `/proc` and `/sys`.
- Window-to-process mapping (sway IPC). This was considered and rejected
  (see Approaches).
- Network monitoring, GPU monitoring, temperatures. Not asked for; can be
  added later.
- Renicing, suspending/continuing (SIGSTOP/SIGCONT), or other signals.
- Elevating privileges (no sudo/polkit prompts).
- Configuration files or settings UI.

## Anti-goals (failures even if it "works")

- Slow to appear after clicking. The whole point is a quick look.
- A kill that leaves children running (e.g. Firefox content processes
  orphaned to PID 1).
- Killing the wrong process because a PID was reused between snapshot and
  kill.
- Burning noticeable CPU/GPU while open (it must not be its own culprit).
- A tree that reshuffles under the cursor so the selection jumps to a
  different process.

## Constraints

- **Language/toolkit (decided by Matt):** Rust, `egui` through `eframe`
  with its **default backend and default features** (winit + wgpu as of
  eframe 0.37). That is about 357 crates in the build. The `glow`
  backend with trimmed features would be about 150; Matt chose the
  default.
- Dependencies: `eframe` (use `eframe::egui`) and `libc` (for `kill(2)`,
  `flock`, `sysconf`). Anything else needs a reason.
- Target machine: CachyOS (Arch), 12 CPU threads, Wayland (sway; labwc is
  also installed). Toolchain rustc 1.100.
- Runs natively on Wayland (winit), not through XWayland.
- Visual style matches yambar: Catppuccin Mocha palette and MesloLGM Nerd
  Font (`/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf`).
  - base `#1e1e2e`, mantle `#181825`, surface0 `#313244`,
    surface1 `#45475a`, overlay0 `#6c7086`, text `#cdd6f4`,
    blue `#89b4fa`, yellow `#f9e2af`, red `#f38ba8`, green `#a6e3a1`.

## Approaches considered

### Toolkit
Covered in an earlier discussion. Matt first chose egui on miniquad as
the smallest option. After the plan was written, he switched to eframe's
default backend instead. miniquad's Wayland support is marked
"unstable", and egui-miniquad lags egui by six releases (0.31 vs 0.37).
Slint, iced and Makepad were rejected as heavier or less minimal.

### How to identify "apps"
Investigation of the live session found: apps do **not** get their own
cgroups (everything launched from sway shares `session-3.scope`), but the
process tree is clean (Firefox PID 7012, reparented to PID 1, owns all 14
helper processes).

1. **Process tree only** — top-level processes under session roots are
   apps, with their descendants. Works under any WM. Names come from the
   executable. **Chosen by Matt.**
2. Sway windows only — window PID via sway IPC plus descendants. Better
   names, but misses windowless processes and is sway-only. Rejected.
3. Both — tree grouping plus sway labels. Rejected with option 2.

## The design

### Window and launch

- Window title `Activity Monitor`; Wayland app_id / X11 WM_CLASS
  `me.olenik.activity-monitor` (matches the existing `me.olenik.ikhal`
  convention).
- Initial size around 900×650. On sway, a `for_window` rule resizes it
  to `640 px` wide (Matt asked for narrower than the first 25 ppt; 640 px
  fits the table and toolbar). Decided by Matt, 2026-11-30: it
  should feel like a pull-out on the right, but stay tiled so it doesn't
  cover anything and can be moved like any window).
- **Pull-out toggle on sway (decided by Matt):** yambar runs
  `~/.local/bin/activity-monitor-toggle` (`scripts/` in this repo):
  - monitor focused → close it (sway `kill`, so `on_exit` still runs)
  - monitor open but unfocused → focus it
  - not running → focus the workspace's last top-level column, then launch,
    so sway inserts the new column at the right edge
- The binary also takes an exclusive `flock` on
  `$XDG_RUNTIME_DIR/activity-monitor.lock` and exits immediately if the
  lock is held. This covers labwc, where there is no `swaymsg`; there the
  yambar `on-click` is plain `activity-monitor`.
- Install (my call): `cargo install --path . --root ~/.local`, so the binary
  lands in `~/.local/bin`, which already holds Matt's other tools.

### Layout

```
┌ Activity Monitor ─────────────────────────────────────────────┐
│ CPU  37%  ▁▂▃▅▇▅▃▂▁▂▃ (60s)    Load 2.1 1.8 1.5   Up 3d 4h    │
│ ▮▮▮▯ ▮▯▯▯ ▮▮▮▮ ▮▯▯▯ ... 12 per-core bars          iowait 4%   │
│ Mem  9.8/31.2G ▁▂▂▃▃▃ (60s)    Swap 0.0/8.0G                  │
│ Pressure  cpu 3%  mem 0%  io 12%      Disk r 4MB/s  w 22MB/s  │
├───────────────────────────────────────────────────────────────┤
│ Filter: fire_            [ ] kernel threads   [Kill] [Force]  │
│   PID    Name                  CPU%    Mem   User  State      │
│ ▸ 7012   firefox        (15)   20.4   4.1G   matt  S          │
│ ▾ 1642   herdr-app       (9)    3.2   310M   matt  S          │
│     1644 ├ herdr-core            0.1    40M   matt  S          │
│     2634 └ zsh                   0.0     5M   matt  S          │
│     5971   └ yambar              0.3    18M   matt  S          │
├───────────────────────────────────────────────────────────────┤
│ status line: last action result, e.g. "Sent SIGTERM to firefox"  │
└───────────────────────────────────────────────────────────────┘
```

The header panel is fixed height. The process tree fills the rest and
scrolls. A one-line status bar at the bottom reports kill results and
errors.

### Header metrics (all sampled once per second)

| Metric | Source | Notes |
|---|---|---|
| CPU total %, per-core % | `/proc/stat` `cpu`/`cpuN` lines, delta between samples | busy = total − idle − iowait |
| iowait % | `/proc/stat` total line | shown separately |
| CPU history | last 60 total-% samples | sparkline/plot |
| Memory used/total | `/proc/meminfo` MemTotal − MemAvailable | same formula as `memswap.sh` |
| Memory history | last 60 samples | sparkline/plot |
| Swap used/total | SwapTotal − SwapFree | yellow when > 0, like the bar |
| Load average | `/proc/loadavg` | 1/5/15 |
| Uptime | `/proc/uptime` | `3d 4h` / `4h 12m` |
| Pressure | `/proc/pressure/{cpu,memory,io}` `some avg10` | percent; highlight yellow ≥ 10, red ≥ 40 (my call) |
| Disk read/write | `/proc/diskstats` sectors read/written delta × 512 | whole disks only, not partitions; skip `loop*`, `ram*`, `zram*`, `dm-*` (my call) |

If a source is missing (e.g. PSI disabled in the kernel), hide that item
rather than erroring.

### Process data (per process, sampled once per second)

| Field | Source |
|---|---|
| pid, ppid, state, utime+stime, starttime | `/proc/<pid>/stat` (parse `comm` by the **last** `)`, since names contain spaces and parens) |
| name | `comm` from `stat`. If `comm` is exactly 15 chars (truncated), use basename of `argv[0]` from `/proc/<pid>/cmdline` instead, when non-empty |
| user | uid from `/proc/<pid>/status`, resolved via `/etc/passwd` once at startup (cache; fall back to numeric uid) |
| memory | RSS from `/proc/<pid>/statm` × page size |
| kernel thread | ppid == 2 or pid == 2 |

- Processes that vanish mid-read are skipped silently.
- Threads are not listed; one row per process.
- **CPU % (my call, revised):** percent of **one core**, like `top`:
  process tick delta ÷ per-core tick delta, so one fully busy core is
  100% and the maximum on this machine is 1200%. Matt described "a
  process taking 100% CPU" for the colour scale, and a single-threaded
  process stuck in a loop (the classic misbehaving app) should show as
  100%, not 8%. The header's CPU % stays whole-machine (0–100), matching
  yambar. Subtree sums may exceed 100%.
- **Memory (my call):** RSS. Subtree sums over-count shared pages (Firefox
  will look bigger than it is). PSS from `smaps_rollup` is more accurate
  but slower and needs permission for other users' processes; not worth
  it for a 1 s refresh. Accept the overcount.

### Building the tree: what is an "app"

A process is an **app root** if its parent is a **session root**:

- PID 0 or PID 1, or
- any `systemd` process that is not PID 1 (user managers, `systemd --user`), or
- a known compositor: `sway`, `labwc`, `Hyprland`, `river`, `niri`,
  `wayfire`, `Xorg`, `Xwayland` (my call: a fixed list in code).

Session roots that are not PID 0/1 are themselves rows. They appear as
apps if their own parent is a session root (e.g. `systemd` user manager
under PID 1), or inside their parent's subtree otherwise (e.g. `sway`
under `sddm → sddm-helper`). Their app-root children are **not** nested
under them; they are listed as top-level apps. PID 1 itself is shown as a
top-level row with no children.

Kernel threads (`kthreadd` and its children) are hidden unless the
"kernel threads" checkbox is on. When shown, `kthreadd` is one collapsed
app row.

Example from the live session:

- `firefox` (parent 1) → app with 14 children.
- `herdr-app` (parent 1) → app; `herdr-core` 1664 (parent `systemd` user
  manager 1061) → separate app holding zsh → yambar.
- `swaybg` (parent sway) → app.
- `sddm` (parent 1) → app containing Xorg, sddm-helper, sway.

### Tree display

- Top-level app rows are **collapsed by default**, showing a child count,
  e.g. `firefox (15)`.
- A **collapsed** row's CPU and Mem are the **subtree totals**. An
  expanded row shows its **own** values, and its children show theirs
  (each child that has children shows its subtree total while collapsed).
  Same for nested rows at every depth.
- Click the ▸/▾ to expand/collapse; Right/Left arrow keys too.
- Expanded state and selection are keyed by `(pid, starttime)` and
  survive refreshes. If the selected process exits, the selection clears.
- Rows indent with tree guides (`├ └ │`).

### Sorting

- Columns: PID, Name, CPU%, Mem, User, State. Sortable: **CPU%, Mem,
  Name** (requested), plus PID (my call: cheap to add).
- Sort applies at **every level independently**: apps against apps,
  children within their parent. The tree is never flattened.
- Sort key for a row is the value it **displays** (subtree total when
  collapsed, own value when expanded). Fine; avoids a confusing mismatch
  between visible numbers and order.
- Click a header to sort by it; click again to reverse. **Default: Name
  ascending** (decided by Matt), case-insensitive.
- **Initial sort from the bar (decided by Matt):** `--sort cpu|mem|name|pid`
  sets the sort at launch; cpu and mem start descending. yambar's CPU item
  opens with `cpu`, the memory and swap items with `mem`. Clicking an item
  while the monitor is already open only focuses it and keeps its sort; a
  click while it's focused still closes it. CPU% and Mem sort
  descending on the first click.
- Stability: ties break by PID so rows don't jitter between refreshes.
- **Order freezes while you're interacting** (decided by Matt). Row order
  is held fixed while the mouse pointer is over the list **or** a row is
  selected. Values keep updating every second, but rows don't move.
  New processes are appended at the end of their parent's children, and
  exited processes are removed. A small "sorting paused" indicator shows
  in the list header while frozen. Normal re-sorting resumes once the
  pointer leaves the list and nothing is selected (Escape clears the
  selection). Clicking a column header while frozen re-sorts once,
  immediately.

### CPU colour scale (decided by Matt)

Purpose: Matt can scan the list by name and still spot CPU hogs
instantly by colour.

- The CPU% cell of every row gets a background fill in Catppuccin red
  (`#f38ba8`). Opacity scales linearly from 0 at 0% to fully opaque
  ("strong red") at 100%, and is clamped at 100% for anything higher.
- Text on cells whose fill is above roughly 50% opacity switches to dark
  (base `#1e1e2e`) so it stays readable.
- Collapsed rows colour by their subtree total, so a busy app stands out
  before you expand it.
- Only the CPU% cell is coloured, not the whole row. Mem isn't coloured.

### Filter

- The filter box has focus when the window opens.
- Case-insensitive substring match on the process **name** only (not the
  full command line).
- Matching rows are shown with all their ancestors; ancestors of matches
  auto-expand while a filter is active. Non-matching subtrees are hidden.
  Matching rows are highlighted (blue text).
- Enter in the filter box selects the first matching row in display order
  and moves keyboard focus to the list. Escape clears the filter; Escape
  with an empty filter closes the window.
- Up/Down move the selection in the list.

### Killing

- `Delete` or the **Kill** button: graceful kill of the selected row's
  subtree.
- `Shift+Delete` or the **Force** button: immediate SIGKILL of the subtree.
- No confirmation dialog (speed matters more; decided in conversation).

Procedure:

1. **Snapshot first.** Collect the selected process and all descendants
   as `(pid, starttime)` from the current tree, before sending anything,
   because children get reparented to PID 1 when their parent dies.
   **What "descendants" means (my call):** the subtree as the *unfiltered*
   display tree has it. Concretely:
   - The filter is ignored. Killing `firefox` while filtering on "fire"
     must still take out `Isolated Web Co` and the other non-matching
     children.
   - App roots that were promoted to top level are **not** included. So
     killing the `systemd --user` row or `sway` kills only that process
     and its non-app children, not every app in the session. Killing
     `sway` still ends the session, because that's what sway exiting does,
     but the monitor doesn't add to the damage.
2. Before signalling each PID, re-read `/proc/<pid>/stat` and check the
   starttime still matches. If not, skip it (PID reuse protection).
3. **Graceful:** SIGTERM the selected (root) process only, so the app can
   shut its children down cleanly. After **3 s**, send SIGKILL to every
   process from the snapshot that still exists with a matching starttime.
   The 3 s timer must not block the UI (check on each tick).
4. **Force:** SIGKILL every process in the snapshot, children first, then
   the root.
5. Feedback: rows from the snapshot are greyed out until they disappear.
   The status line reports e.g. `Sent SIGTERM to firefox (15 processes)`,
   `Force-killed 3 leftover processes`, or `Permission denied: sddm (root)`.
   EPERM/ESRCH per process are reported in aggregate, never as a dialog.
6. No protected processes; the app does not stop you killing sway. It
   does skip its own PID. That covers being launched from yambar: killing
   yambar's tree doesn't kill the monitor. No `setsid` is needed, because
   it doesn't change the parent PID anyway.
7. **Closing during the 3 s wait (my call):** if the window closes while
   a graceful kill is still pending, the app immediately SIGKILLs the
   snapshot's leftovers (with the starttime check) before exiting. That
   way children are never left running, and the app never lingers
   without a window.

### Refresh and idle cost

- Sample `/proc` once per second on the UI thread (expected well under
  10 ms for a few hundred processes; move to a thread only if measured
  otherwise).
- Redraw only on input or on the 1 s tick. eframe already repaints only
  on demand; call `ctx.request_repaint_after(1 s)` each frame, so an
  idle window costs near-zero CPU/GPU. No ticker thread.

### Fonts and theme

- Load MesloLGM Nerd Font from
  `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf` at startup and set it
  as egui's proportional and monospace font. If the file is missing, fall
  back to egui's built-in font. Don't use `fc-match` (extra process at
  startup).
- Apply the Catppuccin Mocha palette to egui `Visuals` (dark).
- Numbers in the table are right-aligned in a monospace font.

### Testing

- Pure functions get unit tests with fixture text: `/proc/stat`,
  `/proc/<pid>/stat` (including names with spaces and `)`), `meminfo`,
  `pressure`, `diskstats` parsing; CPU % deltas; tree building (app-root
  rules using the example session above); subtree aggregation; sorting at
  each level; filter + ancestor expansion; kill snapshot ordering and
  starttime check.
- UI and the actual `kill(2)` calls are tested by hand: launch from
  yambar, sort, filter, kill a test process tree (e.g. `sh -c 'sleep 999 &
  sleep 999 & wait'`), confirm all processes are gone.
- Measure: time from launch to first frame; idle CPU use of the open
  window (target: < 1 % of one core).

## Left to the builder

- Module layout and internal data structures.
- Exact header widgets (sparkline vs small egui plot, per-core bar
  style), as long as it matches the sketch's density.
- Number formatting details (decimal places, `M`/`G` thresholds).
- Whether to use `egui_extras` tables or hand-rolled rows (avoid the extra
  crate if hand-rolling is easy).
