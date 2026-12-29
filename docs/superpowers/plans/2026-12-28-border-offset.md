# Border offset Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `border_offset` in the swayfx fork, a slider for it in system-settings, and the same edge
on woodhouse's cards.

**Architecture:** The shape is the inset ring's rounded rectangle placed differently: outside, a
second rectangle under the window's contents, moved by the offset, with the window as its hole;
inside, the ring's own rectangle with the hole moved the other way. rustop sends
`border_offset 0 -N` from a row of `sway_settings::SETTINGS`, and woodhouse draws a filled copy of
its card N px higher, under the card.

**Tech Stack:** C (sway, scenefx 0.5, wlroots 0.20); Rust (rustop-common, system-settings,
woodhouse, egui 0.38).

**Spec:** `docs/superpowers/specs/2026-12-28-border-offset-design.md`

## Global Constraints

- swayfx (`~/widgets/swayfx`): branch `border-alt`, fast-forwarded to `fork` first; never `master`.
  Build with `ninja -C build`. Tests run the built sway headless (`test/*.sh` unset
  `WAYLAND_DISPLAY` and `SWAYSOCK` themselves), never the live one. Nothing is installed.
- rustop: branch `border-alt`, worktree `~/widgets/rustop/.worktrees/border-alt`, one workspace
  with `target/` at its root. Nothing is installed, merged or run on the live desktop.
- `border_offset [inset] <x> <y>` and `border_offset none`; `<x> <y>` whole pixels from -64 to 64.
- The slider: key `border_offset`, label **Accent edge on top**, 0 to 6 px, default 3.
- Commit after each task, on `border-alt`, with a conventional subject and the trailer
  `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.

## Review Focus

- A see-through window (`opacity 0.5`): no border colour shows through its middle.
- No gap for the shape (`gaps inner 0`, a window at the screen's top): sway keeps running and the
  window's own pixels are unchanged by the outside kind.
- `swaymsg reload` with a config that has no `border_offset`: back to the ring or the line; with
  one that has it: the shape, from the start.
- `border_offset 0 0`: nothing is drawn, the ring and the line included.
- A floating window resized and moved: the shape is at its new top edge, and none is left behind.

---

### Task 1: `border_offset` in swayfx

**Files:**
- Create: `sway/commands/border_offset.c`, `test/border-offset.sh`, `docs/border-offset.md`
- Modify: `include/sway/config.h`, `include/sway/commands.h`, `sway/commands.c`, `sway/config.c`,
  `sway/meson.build`, `include/sway/tree/container.h`, `sway/tree/container.c`,
  `sway/desktop/transaction.c`, `sway/sway.5.scd`, `docs/border-inset.md`, `docs/border-line.md`,
  and line 12 of each `test/*.sh` (below)

**Interfaces:**
- Produces: in `struct sway_config`, `struct { bool set; bool inset; int x, y; } border_offset;`
  (all zero by default: `none`); `sway_cmd cmd_border_offset`; the IPC and config command as the
  spec has it. `border_offset none` and `border_offset 0 -N` are what Task 2 sends.

Read first: `sway/commands/border_line.c` (the command's pattern), `container_update_inset_border`
in `sway/tree/container.c` and the block "Inset border" in `arrange_container`
(`sway/desktop/transaction.c`), `test/border-line.sh`.

- [ ] **Step 1:** In every `test/*.sh` the click helper's path is from before rustop was one
  workspace. Change `statusbar/target/release/examples/click` to `target/release/examples/click`.
  Build it if missing: `cargo build --release --example click -p statusbar` in `~/widgets/rustop`.
  Run `test/border-line.sh` and `test/border-inset.sh`: PASS, before anything else changes.
- [ ] **Step 2:** Write `test/border-offset.sh` on the setup of `test/border-line.sh` (two black
  terminals AAAA and BBBB, blue background, green `client.focused`, `default_border pixel 4`,
  `border_inset enable`), with `gaps inner 16` in its config. Read the focused window's
  `X Y W H` from `swaymsg -t get_tree` with jq; `M` is `X + W/2`. Its checks, each a line of the
  kind `green`/`px` make:
  - before: the ring (`X+1, Y+H/2` green).
  - `border_offset 0 -3`: `M,Y-1` and `M,Y-3` green 255; `M,Y-4` blue; `M,Y` and `X+1,Y+H/2`
    not green (no ring); `X-1,Y+H/2` and `M,Y+H` blue; the other window's `Y-1` blue.
  - `border_offset 0 3`: `M,Y+H` and `M,Y+H+2` green, `M,Y+H+3` blue, `M,Y-1` blue.
    `border_offset -3 0`: `X-1,Y+H/2` green. `border_offset 3 3`: `X+W,Y+H/2` and `M,Y+H` green.
  - `border_offset inset 0 -3`: `M,Y` and `M,Y+2` green, `M,Y+3` not green, `M,Y-1` blue.
    `border_offset inset 0 3`: `M,Y+H-1` green, `M,Y+H` blue. A click on `M,Y+1` reaches the
    window (the mouse file, as in `border-line.sh`).
  - `[all] corner_radius 24` with `border_offset 0 -3`: `X+3,Y+3` blue; `X+8,Y+5` green; every
    pixel of row `Y+5` from `X+8` to `X+14` has blue ≤ 60 (no background between the shape and
    the window); `X-1,Y+40` blue. Then `corner_radius 0`.
  - with `border_line top linear 0 1 1 1` set as well: `M,Y+1` not green (the shape replaces the
    line); `border_offset none`: `M,Y+1` green again; `border_line none`: the ring again.
  - `border_line_hover top linear 0 1 1 1` with `border_offset 0 -3`: after the drag that leaves
    the pointer on the other window, that window's top row is green.
  - `client.focused … #00ff0080`: `M,Y-1` has green 128 ± 8 (over the blue). Opaque again.
  - the focus moved to the other window: the shape is there, none on the first.
  - a click on `M,Y-2` with the outside kind: the mouse file stays empty and the focus does not
    move.
  - `hide_edge_borders both`: still there. `border pixel 0`, `border none`, `border normal`,
    `border_inset disable`, `fullscreen enable`: none (`M,Y-1` not green, nor the screen's top
    row in fullscreen).
  - Review Focus: `[title=AAAA] opacity 0.5`, `M,Y+200` has green ≤ 8, then `opacity 1`;
    `gaps inner all set 0`, `border_offset 0 -3`: `swaymsg -t get_version` answers and `M,1` is
    not green; `border_offset 0 0`: `M,Y-1` blue and `X+1,Y+H/2`, `M,Y+1` not green; a floating
    AAAA after `resize set 800 600` and `move position 300 300`: `700,299` green, and the pixel
    where its top edge was before is not; `swaymsg reload`: the ring again (the test's config has
    no `border_offset`), then a second sway started with `border_offset 0 -3` in its config
    shows the shape at once.
  - refused: `border_offset`, `border_offset 1`, `border_offset 1 x`, `border_offset 1.5 0`,
    `border_offset 0 65`, `border_offset -65 0`, `border_offset inset`, `border_offset inset 1`,
    `border_offset outset 0 3`, `border_offset 1 2 3`, `border_offset none 1`; and after them the
    shape set before is still there.
- [ ] **Step 3:** Run it: FAIL, `border_offset` unknown.
- [ ] **Step 4:** Implement. `cmd_border_offset` in `sway/commands/border_offset.c`, registered
  like `border_line` (it is a config and a runtime command, and re-arranges every container as
  that one does). A second rect in each view container's border tree, `border.offset`, under the
  contents, takes no input. In `arrange_container`, beside the ring: outside, `border.offset` has
  the contents' size and corner radii, sits at the contents' place plus `(x, y)`, and its clipped
  region is the contents; inside, `border.inset` keeps its place and its clipped region is the
  contents moved by `(-x, -y)`. `container_update_inset_border` shows one of ring, line, outside
  shape, inside shape, under the conditions it has now plus: none of the two with a title bar.
  `border.offset` takes the colour and the fading where `border.inset` does (`container_update`).
  The seam along a rounded corner and the see-through window are the two checks that decide how
  large the outside hole is; if scenefx will not take a clipped region that reaches past its
  rectangle, make the rectangle larger.
- [ ] **Step 5:** `ninja -C build`, run `test/border-offset.sh`: PASS. Run `border-line.sh`,
  `border-inset.sh`, `corner-radius.sh`, `dividers.sh`, `shadows.sh`, `live-drag.sh`: PASS.
- [ ] **Step 6:** Document: `sway/sway.5.scd` after `border_line_hover`, `docs/border-offset.md`
  after `docs/border-line.md`, and a line in `docs/border-inset.md` and `docs/border-line.md`
  that names the third shape. Commit: `border_offset: the window's shape, moved, as its border`.

### Task 2: the slider in rustop

**Files:**
- Modify: `rustop-common/src/sway_settings.rs`, `system-settings/src/ui.rs` (the hints, near
  `"border_line" =>`), `README.md` (system-settings' Windows page, beside **Accent line on top**)

**Interfaces:**
- Consumes: the command of Task 1.
- Produces: the row `key: "border_offset"` in `SETTINGS`, right after `border_line`;
  `Values::get("border_offset")` is `Some(3)` in `Values::defaults()`, the edge's pixels, 0 for none.

- [ ] **Step 1:** Tests in `sway_settings.rs`:
  - `with(&[("border_offset", 3)]).commands(None, "")` is `["border_offset 0 -3"]`; with 0,
    `["border_offset none"]`.
  - `Values::defaults().commands(None, config)` has `"border_offset 0 -3"` right after `HOVER`
    (the two lists in `some_settings_have_the_pages_defaults`).
  - `offers`: the edge is offered unless inset borders are off; the line is offered only with
    `("border_offset", 0)`, not with nothing set and not with 3.
  - a saved value of 9 reads back as 6.
- [ ] **Step 2:** `cargo test -p rustop-common sway_settings`: FAIL.
- [ ] **Step 3:** Add the row: `label: "Accent edge on top"`, `group: "Borders"`,
  `kind: Kind::Range { min: 0, max: 6, step: 1, unit: " px" }`, `default: 3`; add it to `ours`
  and to `offers`; `SETTINGS` is 18 long. The hint in the page: "The window's shape in the accent,
  showing above it; in place of the border and the line".
- [ ] **Step 4:** `make test` at the worktree's root: PASS. `cargo clippy --all-targets -p
  rustop-common -p system-settings -p themed`: no warnings.
- [ ] **Step 5:** README: the slider, what it sends, that the line's switch shows only at 0, and
  that a sway without the command refuses it unseen and keeps the line. Commit:
  `feat(system-settings, themed): an accent edge above the focused window`.

### Task 3: the edge on woodhouse's cards

**Files:**
- Modify: `woodhouse/src/ui.rs` (`card_frame` and `cards_have_the_frame_of_the_windows`),
  `woodhouse/README.md` (the sentence on the cards' frame), `README.md` (the sentence
  "woodhouse's launcher and switcher have …")

**Interfaces:**
- Consumes: `snap.settings.get("border_offset")` from Task 2.

- [ ] **Step 1:** In `cards_have_the_frame_of_the_windows`:
  - the case that checks the line sets `border_offset` to 0 first, and still passes.
  - with `Values::defaults()` and `windows` of 3 px and radius 12, for the launcher and the
    switcher: a filled rect in `cur().accent` with the card's size and radius 12, 3 px above the
    card and before it in the shapes; the card has no stroke; no mesh (no line); the shadow as
    before.
  - with `border_offset` 5: 5 px above. With `windows.border` 0, or `border_inset` 0: no such rect.
- [ ] **Step 2:** `cargo test -p woodhouse cards_have`: FAIL.
- [ ] **Step 3:** `card_frame`: with inset borders, a border of 1 px or more and an edge of N > 0,
  paint the card's rect moved up N in the accent after the shadow and before the card, then the
  card without border or line, and return 0. Otherwise as now.
- [ ] **Step 4:** `cargo test -p woodhouse`: PASS. `cargo clippy --all-targets -p woodhouse`: no
  warnings. `cargo build --release -p woodhouse`.
- [ ] **Step 5:** On the off-screen sway (`statusbar/AGENTS.md`; own `STATUSBAR_HEADLESS_DIR`,
  scratch `XDG_STATE_HOME` and `XDG_CONFIG_HOME`, a light `swaybg`): the launcher's card and the
  switcher's have the edge above them, following the corners.
- [ ] **Step 6:** The two README sentences. Commit:
  `feat(woodhouse): the launcher and the switcher have the accent edge the windows have`.
