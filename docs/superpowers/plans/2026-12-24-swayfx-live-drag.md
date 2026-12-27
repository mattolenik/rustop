# swayfx live drag Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Dragging a tiled window in swayfx rearranges the layout while the button is down, and no layout change made during the drag waits for a window to redraw.

**Architecture:** Two commits on a branch of Matt's swayfx clone. The first moves the tree change from button release into the motion handler of `seatop_move_tiling.c` and picks targets from pending boxes. The second makes `transaction_commit` skip waiting while a tiling drag is in progress, the way `debug.noatomic` does. An off-screen test script drives real drags with a virtual pointer.

**Tech Stack:** C (swayfx, wlroots 0.20, scenefx 0.5), meson and ninja, POSIX sh with `swaymsg`, `jq`, `alacritty`, and rustop's `statusbar/examples/click.rs` (Rust) as the virtual pointer.

**Spec:** [docs/superpowers/specs/2026-12-23-swayfx-live-drag-design.md](../specs/2026-12-23-swayfx-live-drag-design.md). Read it first; this plan does not repeat its reasoning.

## Global Constraints

- Work in `~/widgets/swayfx` on a new branch `live-drag` from `master` at `15f4b26d`. Never commit to `master`, never push.
- C in swayfx's own style (tabs, `sway_log`, `sway_assert`). No new config command, no new dependency.
- Only a tiling drag changes behaviour. Border-drag resizing, floating moves, keyboard moves, opening and closing windows must behave as before, waiting included.
- No placeholder rectangle, no cancel, no window following the pointer.
- A late window is drawn by the existing code: stretched when its box grew, cut off when it shrank. Do not touch `output.c`, `view.c`, `xdg_shell.c` or `xwayland.c`.
- Everything is tried off-screen or in a nested sway before anything is installed. Installing needs `sudo` and is Matt's step, not the executor's.
- Stop only processes the test script itself started.

## Review Focus

Conditions the spec implies and that are most likely to bite, most likely first. Each has a check in the task named.

1. **The layout alternates** while the pointer moves slowly along a boundary, in a workspace corner, or over the dragged window's own edges: it must settle after one change, and over its own edges not change at all. (Task 1, test scenario `corner`; Task 3, by hand.)
2. **A window is closed during the drag**, the dragged one or the last target: sway must not crash or use a freed node. (Task 1, test scenario `close`.)
3. **Tabbed or stacked containers** as source or target, where hidden tabs have boxes but are not on screen: a hidden tab must never be picked. (Task 3, by hand.)
4. **Dragging to another output or an empty workspace**: the window must arrive there and both workspaces must be rearranged. (Task 3, by hand; one output only in the script.)
5. **A layout change was already waiting on a window when the drag began**: the first move of the drag may be held up to 200 ms behind it. Accepted, not fixed; record it if it is felt. (Task 3.)

---

## File map

| File | Repo | Change |
|---|---|---|
| `sway/input/seatop_move_tiling.c` | swayfx | Live moves, pending hit test, placeholder removed |
| `include/sway/server.h` | swayfx | One field, `live_tiling_drags` |
| `sway/desktop/transaction.c` | swayfx | One condition in `transaction_commit` |
| `test/live-drag.sh` | swayfx | New: the off-screen test |
| `statusbar/examples/click.rs` | rustop | `CLICK_HOLD_MS` |
| `docs/superpowers/research/2026-12-24-swayfx-live-drag-trial.md` | rustop | New: what the trial showed |

---

### Task 1: The layout changes during the drag

**Files:**
- Modify: `~/widgets/rustop/statusbar/examples/click.rs` (the drag branch, before the button release)
- Create: `~/widgets/swayfx/test/live-drag.sh`
- Modify: `~/widgets/swayfx/sway/input/seatop_move_tiling.c`

**Interfaces:**
- Produces, for Task 2: `test/live-drag.sh [SCENARIO...]` with scenarios `live`, `corner`, `close`; exit 0 only if every scenario named passed; with no argument it runs all it knows. Task 2 adds `nowait`.
- Produces, for Task 2: the drag's begin and end points in `seatop_move_tiling.c` (`seatop_begin_move_tiling_threshold` after `seat->seatop_impl` is set, and `handle_end`).

- [ ] **Step 1: Branch and build**

```bash
cd ~/widgets/swayfx && git switch -c live-drag 15f4b26d
meson setup build && ninja -C build
```
Expected: `build/sway/sway` exists.

- [ ] **Step 2: Let the click helper hold the button**

In `click.rs`, drag mode only: after the last move and before the release, sleep for `CLICK_HOLD_MS` milliseconds if that environment variable is set and parses as an integer; unset means no hold. Flush the connection before sleeping. Add it to the `USAGE` comment at the top of the file.

Run: `cargo build -q --release --example click --manifest-path ~/widgets/rustop/statusbar/Cargo.toml`
Expected: builds; `statusbar/scripts/headless drag` behaves as before when the variable is unset.

- [ ] **Step 3: Write the test script with three scenarios**

`test/live-drag.sh`, POSIX sh, `set -eu`. Fixed parts:

- Sway under test: `${SWAY:-build/sway/sway}`, started with `-d` and its log kept, `WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_LIBINPUT_NO_DEVICES=1`, `WAYLAND_DISPLAY`, `SWAYSOCK` and `DISPLAY` unset, and a private `XDG_RUNTIME_DIR` under `mktemp -d`. The recipe to copy is `~/widgets/rustop/statusbar/scripts/headless`.
- Config: `xwayland disable`, `output HEADLESS-1 mode 5120x1440 pos 0 0` (the click helper assumes this size), `swaybg_command -`, `default_border normal` (a title bar can be dragged with the left button and no keyboard), `animation_duration_ms 0`, and an `exec` that writes the environment file as the recipe does.
- Windows: `alacritty --title AAAA -e sleep 600` and the same for `BBBB`, started one second apart, pids kept.
- Pointer: `${RUSTOP:-$HOME/widgets/rustop}/statusbar/target/release/examples/click drag X1 X2 Y Y2`, run in the background with `CLICK_HOLD_MS=1500`. The helper waits 300 ms, moves in ten steps over 200 ms, then holds.
- `order`: `swaymsg -t get_tree | jq -r '[.. | select(.pid? != null) | .name] | join(" ")'`.
- `rect NAME`: the same tree, the `rect` of the window with that name, as `x y width height`.
- Each scenario starts a fresh sway and ends by killing its own terminals and its own sway. A `trap` does the same on failure.

| Scenario | Drag (X1 X2 Y Y2) | Checked 1.0 s after the drag starts, button still down | Checked after release |
|---|---|---|---|
| `live` | `1000 5000 10 700` | `rect AAAA` differs from its value before the drag | `rect AAAA` equals its value while the button was down |
| `corner` | `60 5 10 10` | the sway log has no line matching `live move`; `rect AAAA` is unchanged | `swaymsg -t get_version` succeeds |
| `close` | `1000 5000 10 700`, and `kill` BBBB's pid 0.8 s after the drag starts | `swaymsg -t get_version` succeeds | `order` is `AAAA` |

`corner` stays inside the dragged window's own top-left corner, where both of its edge bands overlap: six pointer events there must move nothing. `live` crosses into BBBB; which edge it lands on does not matter to the check.

- [ ] **Step 4: Run it against the unpatched build and see `live` fail**

Run: `test/live-drag.sh live`
Expected: FAIL, `rect AAAA` is unchanged while the button is down.

- [ ] **Step 5: Pick targets from pending boxes**

In `seatop_move_tiling.c` add

```c
// The visible tiled view whose pending box contains the point, or NULL.
static struct sway_container *tiling_view_at_pending(
		struct sway_workspace *ws, double lx, double ly);
```

It walks `ws->tiling` down through `pending.children`. In a tabbed or stacked container it descends only into `pending.focused_inactive_child`; otherwise into the child whose pending box (`node_get_box`) contains the point. It returns the first container with a `view`.

`handle_motion_postthreshold` stops calling `node_at_coords`. It finds the workspace from the output under the cursor (`wlr_output_layout_output_at`, `output_from_wlr_output`, `output_get_active_workspace`), then:

- no output, or the workspace has a fullscreen container: no target;
- the cursor is outside `workspace_get_box`: no target (this is the bar);
- `tiling_view_at_pending` returns NULL: the workspace is the target, as the empty-workspace branch does now;
- the container found is the dragged one or a descendant of it: no target. **This check comes before the edge-band loop**;
- "over a title bar" (was `!surface`) becomes: the cursor is inside the container's pending box and above `pending.content_y`.

The rest of the target logic (edge bands, closest edge, `split_titlebar`) is unchanged apart from every `update_indicator` call being removed.

- [ ] **Step 6: Apply the move from the motion handler**

- `struct seatop_move_tiling_event` loses `indicator_rect` and `indicator_blur` and gains: `bool applied; struct sway_node *applied_node; enum wlr_edges applied_edge; bool applied_split; bool applied_after; double applied_lx, applied_ly;`. `applied_node` is compared, never dereferenced.
- `static void apply_move(struct sway_seat *seat)` is today's `finalize_move` from the `struct sway_container *con = e->con;` line through `transaction_commit_dirty()`, with these changes: after the tree change it calls `workspace_squash` on `old_ws` and on `new_ws`; it records the applied target and the cursor position in the fields above, then sets `e->target_node = NULL` (the squash may have freed it); it logs `sway_log(SWAY_DEBUG, "live move")`; it does not call `seatop_begin_default`.
- `handle_pointer_motion`, after `handle_motion_postthreshold`: return if `e->applied` and the cursor is within `config->tiling_drag_threshold` (scaled by the output scale as `handle_motion_prethreshold` does) of `applied_lx, applied_ly`; return if there is no target; return if the target equals the applied one in all four fields; otherwise `apply_move`.
- `finalize_move` shrinks to `seatop_begin_default(seat)`.
- `handle_end` no longer destroys the placeholder nodes; `seatop_begin_move_tiling_threshold` no longer creates them. `handle_unref` also clears `applied_node` when it is the container going away.
- `update_indicator`, `DROP_SPLIT_INDICATOR` uses that only served it, and the `wlr_scene_blur` include, go if nothing else uses them.

- [ ] **Step 7: Build and run the three scenarios**

Run: `ninja -C build && test/live-drag.sh`
Expected: `live`, `corner` and `close` PASS.

- [ ] **Step 8: Commit, in each repo**

```bash
cd ~/widgets/rustop && git add statusbar/examples/click.rs && git commit -m "statusbar: the click helper can hold the button down after a drag"
cd ~/widgets/swayfx && git add test/live-drag.sh sway/input/seatop_move_tiling.c && git commit -m "Tiling drag rearranges the layout while the button is down"
```

---

### Task 2: Never wait during the drag

**Files:**
- Modify: `~/widgets/swayfx/test/live-drag.sh`
- Modify: `~/widgets/swayfx/include/sway/server.h` (in `struct sway_server`, beside `txn_timeout_ms`)
- Modify: `~/widgets/swayfx/sway/input/seatop_move_tiling.c`
- Modify: `~/widgets/swayfx/sway/desktop/transaction.c:1256`

**Interfaces:**
- Consumes: Task 1's script and its drag begin and end points.
- Produces: `int live_tiling_drags;` in `struct sway_server`, the number of tiling drags in progress.

- [ ] **Step 1: Add scenario `nowait` to the script**

BBBB's terminal is frozen with `kill -STOP` before the drag and released with `kill -CONT` before cleanup.

| Scenario | Drag (X1 X2 Y Y2) | Checked 1.0 s after the drag starts, button still down |
|---|---|---|
| `nowait` | `2500 2620 10 1430` | `order` is `BBBB AAAA`; the tree shows BBBB's `rect.width` as 5120; the sway log has no line matching `timed out` |

The drag ends in the bottom 30 px of BBBB, which puts AAAA under the whole row and so doubles BBBB's width.

- [ ] **Step 2: Run it and see it fail**

Run: `test/live-drag.sh nowait`
Expected: FAIL on the log check: `Transaction 0x… timed out (1 waiting)`.

- [ ] **Step 3: Count drags and skip the wait**

- `server.live_tiling_drags` is incremented in `seatop_begin_move_tiling_threshold`, after `seat->seatop_impl` and `seat->seatop_data` are set (not on the early returns), and decremented in `handle_end`.
- In `transaction_commit`, the condition `debug.noatomic` becomes `debug.noatomic || server.live_tiling_drags > 0`.

- [ ] **Step 4: Run every scenario**

Run: `ninja -C build && test/live-drag.sh`
Expected: `live`, `corner`, `close` and `nowait` PASS.

- [ ] **Step 5: Check nothing changed outside a drag**

Run: `git diff master --stat`
Expected: exactly `include/sway/server.h`, `sway/desktop/transaction.c`, `sway/input/seatop_move_tiling.c`, `test/live-drag.sh`.

- [ ] **Step 6: Commit**

```bash
cd ~/widgets/swayfx && git add -A test include/sway/server.h sway && git commit -m "Tiling drag: layout changes do not wait for windows to redraw"
```

---

### Task 3: Trial by hand, record, install

**Files:**
- Create: `~/widgets/rustop/docs/superpowers/research/2026-12-24-swayfx-live-drag-trial.md`

**Interfaces:**
- Consumes: the built `~/widgets/swayfx/build/sway/sway`.

- [ ] **Step 1: Make a trimmed config for a nested sway**

A copy of `~/.config/sway/config` in the scratchpad with every `exec` and `include` line removed and `set $mod Mod4` changed to `set $mod Mod1`, because the outer sway takes Super before the nested one sees it. In the nested window the drag is Alt+right-drag.

- [ ] **Step 2: Ask Matt before opening it, then run the nested sway on his screen**

Run: `~/widgets/swayfx/build/sway/sway -c <trimmed config>`
It opens as a window in his session. Open four terminals inside it.

- [ ] **Step 3: Go through the spec's "What must be seen" list, items 1 to 5, with Matt watching**

Run it once with `animation_duration_ms 0` and once with `animation_duration_ms 150` added to the trimmed config. Also cover Review Focus 1, 3, 4 and 5: slow moves along a boundary and in a corner; a tabbed container as source and as target; a second workspace. For item 2, freeze one terminal with `kill -STOP` and release it with `kill -CONT`.

- [ ] **Step 4: Write the research note**

What was run, the result of each item, anything that felt wrong (the cut-off of a shrunk late window in particular, since the spec holds squeezing in reserve), and whether the edge zones need retuning. Plain prose, as the other notes in `docs/superpowers/research`.

- [ ] **Step 5: Hand the install to Matt**

Only if Step 3 passed and he wants it. These need `sudo` and a new login, so he runs them:

```bash
cd ~/widgets/swayfx && meson configure build --prefix=/usr/local && sudo ninja -C build install
```
Going back: `sudo ninja -C ~/widgets/swayfx/build uninstall`, then log in again. To have the glide in his real session he adds `animation_duration_ms 150` to `~/.config/sway/config`.

- [ ] **Step 6: Commit the note**

```bash
cd ~/widgets/rustop && git add docs/superpowers/research/2026-12-24-swayfx-live-drag-trial.md && git commit -m "docs: the swayfx live drag, tried by hand"
```
