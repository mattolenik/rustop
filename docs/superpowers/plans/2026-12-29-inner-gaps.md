# Inner gaps Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** the fork's inner gap has a horizontal and a vertical part, and rustop sends the vertical
one 3 px smaller, so stacked windows look as far apart as windows side by side.

**Architecture:** `gaps_inner` becomes two numbers wherever it is kept (config, workspace config,
workspace) and every reader takes the one of its direction; `gaps inner` writes both. rustop adds
two commands to `Windows::commands`.

**Tech Stack:** C (sway, scenefx 0.5, wlroots 0.20); Rust (rustop-common).

**Spec:** `docs/superpowers/specs/2026-12-29-inner-gaps-design.md`

## Global Constraints

- swayfx (`~/widgets/swayfx`): branch `border-alt`; never `master` or `fork`. Build with
  `ninja -C /tmp/claude-1000/s/873218859987/scratchpad/build` and run every `test/*.sh` with
  `SWAY=/tmp/claude-1000/s/873218859987/scratchpad/build/sway/sway`. Nothing is installed.
- rustop: branch `border-alt`, worktree `~/widgets/rustop/.worktrees/border-alt`. Nothing is
  installed, merged or run on the live desktop, and no file under `~/.config` is touched.
- The commands: `gaps inner_horizontal <px>`, `gaps inner_vertical <px>`; `gaps inner <px>` sets
  both.
- Commit after each task, on `border-alt`, with a conventional subject and a `Co-Authored-By`
  trailer naming the model that wrote it.

## Review Focus

- `gaps inner 10` after `gaps inner_vertical 4`: both parts are 10.
- An outer gap of -16 with inner parts 16 and 6: the left and right edges are flush with the
  screen, and so are the top and bottom (held to -6), with no window off the screen.
- A divider between two stacked windows is dragged: it is found in the vertical part's space.
- `swaymsg reload`: both parts are the config's again.
- A sway without the command (stock): rustop's two new commands are refused and the rest of its
  list arrives.

---

### Task 1: the fork — `gaps inner_horizontal` and `gaps inner_vertical`

**Files:**
- Create: `test/gaps-inner.sh`
- Modify: `sway/commands/gaps.c`, `sway/commands/workspace.c`, `sway/tree/workspace.c`,
  `sway/tree/arrange.c`, `sway/desktop/transaction.c`, `sway/input/seatop_resize_divider.c`,
  `sway/config.c`, `include/sway/config.h`, `include/sway/tree/workspace.h`, `sway/sway.5.scd`,
  `docs/dividers.md` if it names the gap, and what else reads `gaps_inner`

**Interfaces:**
- Produces: the commands of the Global Constraints. Task 2 sends `gaps inner_vertical N` and
  `gaps inner_vertical all set N`.

Read first: `sway/commands/gaps.c` (both forms of the command), `workspace_add_gaps` in
`sway/tree/workspace.c`, the two uses in `sway/tree/arrange.c`, `test/dividers.sh` (the setup and
helpers to reuse).

- [ ] **Step 1:** Write `test/gaps-inner.sh`: four terminals in a 2×2 grid (two columns, each
  split in two rows), read their `rect`s from `swaymsg -t get_tree`. With `default_border none`:
  - `gaps inner 16`: 16 px between the columns and 16 px between the rows; 16 px from each
    screen edge.
  - `gaps inner_vertical all set 6`: 16 px between the columns, 6 px between the rows; 16 px from
    the left and right edges, 6 px from the top and bottom.
  - `gaps inner_horizontal all set 10`: 10 and 6. `gaps inner_vertical all plus 4`: 10 and 10.
    `gaps inner_vertical current minus 20`: 10 and 0, not below.
  - Review Focus: `gaps inner all set 10` after a vertical 4: 10 and 10. With parts 16 and 6,
    `gaps outer all set -16`: the outer windows' `rect`s touch all four screen edges and none is
    outside the output. `swaymsg reload` (the test's config has `gaps inner 16` and
    `gaps inner_vertical 6`): 16 and 6 again, from the start as well.
  - the divider (as `test/dividers.sh` drags one): with parts 16 and 6, a press in the 6 px
    between two stacked windows and a drag down 40 px makes the upper one 40 px higher.
  - `workspace 9 gaps inner_vertical 3` in the config, then `workspace 9` with two stacked
    windows: 3 px between them.
  - refused: `gaps inner_diagonal 3`, `gaps inner_vertical`, `gaps inner_vertical x`.
- [ ] **Step 2:** Build, run it: FAIL (`inner_vertical` unknown).
- [ ] **Step 3:** Implement as the spec says.
- [ ] **Step 4:** `test/gaps-inner.sh`: PASS. Then `border-sides.sh`, `border-line.sh`,
  `border-inset.sh`, `corner-radius.sh`, `dividers.sh`, `shadows.sh`, `live-drag.sh`: PASS.
- [ ] **Step 5:** `sway/sway.5.scd`: the two words in both places `gaps` is described, and what
  `inner` now does. Commit: `gaps inner_horizontal and inner_vertical: the inner gap in two parts`.

### Task 2: rustop sends the vertical part 3 px smaller

**Files:**
- Modify: `rustop-common/src/windows.rs`, `README.md` (system-settings' Windows page, "Space
  between windows", and the paragraph on the windows' one look), `system-settings/src/ui.rs` only
  if a hint there becomes untrue

**Interfaces:**
- Consumes: the commands of Task 1; `rustop_common::ACCENT_EDGE` (3).

- [ ] **Step 1:** Tests in `windows.rs`: with `between` 8 and `bar_gap` on, a start sends, in this
  order, `gaps inner 8`, `gaps inner all set 8`, `gaps inner_vertical 5`,
  `gaps inner_vertical all set 5`, `gaps outer -8`, `gaps outer all set -8`, `gaps top 0`,
  `gaps top all set 0`, then what it sends today; with `between` 2 the two new commands have 0;
  a change of `bar_gap` alone sends neither; a change of `between` sends both. Update the tests
  that list the commands exactly.
- [ ] **Step 2:** `cargo test -p rustop-common windows`: FAIL.
- [ ] **Step 3:** Implement in `Windows::commands`, with a one-line comment on why the vertical
  part is smaller.
- [ ] **Step 4:** `make test` at the worktree's root: PASS. `cargo clippy --all-targets -p
  rustop-common`: no warnings.
- [ ] **Step 5:** README: windows one above the other are sent 3 px less space than windows side
  by side, because each window's top 3 px are its border's and empty unless it is focused; the
  fork's `gaps inner_vertical`; a sway without it keeps one space for both. Commit:
  `feat(themed, system-settings): 3 px less space down than across, for the border on top`.
