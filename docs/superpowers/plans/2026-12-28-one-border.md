# One border Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One fixed look for windows (no border; the 3 px accent edge on the focused one; the same
at half strength under the pointer) and no border settings in rustop.

**Architecture:** The fork's `border_offset` stops depending on the window's border and on
`border_inset`, and gets `border_offset_hover <opacity>`, drawn on the node the focused window's
shape already has. rustop drops seven rows of `sway_settings::SETTINGS` and the border's width
from `windows::Windows`; themed sends a fixed list of commands instead; woodhouse and the bar draw
a fixed frame through one helper in rustop-common.

**Tech Stack:** C (sway, scenefx 0.5, wlroots 0.20); Rust (rustop-common, themed, system-settings,
woodhouse, statusbar, egui 0.38).

**Spec:** `docs/superpowers/specs/2026-12-28-one-border-design.md`

## Global Constraints

- swayfx (`~/widgets/swayfx`): branch `border-alt` (at `fork`'s head); never `master`. Build with
  `ninja -C build`. Tests are `test/*.sh`, which start their own headless sway. Nothing is
  installed. `border_line`, `border_line_hover`, `border_inset` and the ring stay and keep passing
  their tests.
- rustop: branch `border-alt`, worktree `~/widgets/rustop/.worktrees/border-alt`, one workspace
  with `target/` at its root. Nothing is installed, merged or run on the live desktop, and no file
  under `~/.config` is touched.
- The edge is 3 px (`border_offset 0 -3`); the hover is `border_offset_hover 0.5`; the colour is
  the theme's accent. None of the three can be set anywhere in rustop.
- Commit after each task, on `border-alt`, with a conventional subject and a `Co-Authored-By`
  trailer naming the model that wrote it.

## Review Focus

- Matt's saved files as they are today (they hold `border 1`, `border_inset 1`, `border_offset 3`,
  `theme_borders 0`, `client.focused base09ff`, `client.unfocused #000000ff`,
  `hide_edge_borders 1`): read without complaint, every other value kept, and written back
  without those lines.
- A sway without `border_offset_hover` (the running one, until it is replaced): it refuses the
  command, and every command after it in the list still reaches it.
- The scheme changes: each running sway gets `client.focused` with the new accent and keeps the
  four other colours of its own config's line.
- The focus moves by keyboard to the window the pointer is on: that window has the full edge once,
  not the half one over it, and the window left has none.
- The pointer leaves the window for the gap, the bar or nothing; the window under it closes or
  goes fullscreen: no half edge is left anywhere.

---

### Task 1: the fork — `border_offset` on its own, and `border_offset_hover`

**Files:**
- Modify: `sway/commands/border_offset.c`, `include/sway/config.h`, `include/sway/commands.h`,
  `sway/commands.c`, `sway/config.c`, `sway/tree/container.c`, `sway/desktop/transaction.c` (only
  if placing needs it), `sway/sway.5.scd`, `docs/border-offset.md`, `test/border-offset.sh`

**Interfaces:**
- Produces: `sway_cmd cmd_border_offset_hover`; in `struct sway_config`,
  `float border_offset_hover;` (0 by default: none). The commands `border_offset_hover 0.5` and
  `border_offset_hover none` are what Task 3 sends.

Read first: `container_update_inset_border`, `container_set_hovered` and `container_update` in
`sway/tree/container.c`; `sway/commands/border_offset.c`; the hover part of `test/border-line.sh`.

- [ ] **Step 1:** In `test/border-offset.sh`, change the checks the spec turns round, and add the
  new ones (`M`, `X`, `Y`, `W`, `H` as the script has them; "half" is green 128 ± 8 over the blue
  background, so blue 127 ± 8):
  - `border pixel 0`, `border none` and `border_inset disable` with `border_offset 0 -3`: the
    shape is still there (`M,Y-1` green 255). `border normal` and `fullscreen enable`: none, as now.
  - with `border_inset disable` and `border pixel 4`, `border_offset none`: sway's ordinary
    border, as before this branch (the script's own check of the ring's absence).
  - `border_offset_hover 0.5`, the pointer left on the other window by the drag the script uses:
    that window's `M,Y-1` and `M,Y-3` are half, `M,Y-4` is blue; the focused window's are full.
  - a click on the hovered window: it has the full edge (green 255, blue ≤ 8), and the window
    left has none while the pointer is not on it.
  - `border_offset_hover 1`: the hovered window's edge is full. `border_offset_hover 0`: none.
  - `border_offset inset 0 -3` with `border_offset_hover 0.5`: the hovered window's `M,Y` is half
    green over its own black (green 128 ± 8, blue ≤ 8).
  - `client.focused … #00ff0080` with `border_offset_hover 0.5`: a quarter (green 64 ± 8).
  - `border_offset none` with `border_offset_hover 0.5`: nothing on either window.
  - Review Focus: `focus left`/`focus right` to the window under the pointer: full edge, blue ≤ 8
    at `M,Y-1`, none on the window left; a drag that leaves the pointer in the gap between the
    windows: no half edge on either; the hovered window `fullscreen enable`, and killed: no half
    edge left on the screen's top rows or on the other window.
  - `border_offset_hover none`: no half edge. `swaymsg reload`: none again.
  - refused: `border_offset_hover`, `border_offset_hover x`, `border_offset_hover 1.5`,
    `border_offset_hover -0.1`, `border_offset_hover 0.5 1`, `border_offset_hover none 1`.
- [ ] **Step 2:** Run it: FAIL (`border_offset_hover` unknown; the shape gone at `border pixel 0`).
- [ ] **Step 3:** Implement. The shape's conditions no longer read `border_inset`, the border's
  kind or its thickness: `border_offset` set and moved, no title bar, and the window focused, or
  under the pointer and not focused with a hover above 0. The colour's alpha is multiplied by the
  hover's number on the hovered window (`container_update`, where the shape takes its colour).
  `cmd_border_offset_hover` beside `cmd_border_offset`, registered and reset on reload as that one
  is, and it updates every container as `border_line_hover`'s does. The ring and the line keep
  their conditions.
- [ ] **Step 4:** `ninja -C build`; `test/border-offset.sh`: PASS. Then `border-line.sh`,
  `border-inset.sh`, `corner-radius.sh`, `dividers.sh`, `shadows.sh`, `live-drag.sh`: PASS.
- [ ] **Step 5:** `sway/sway.5.scd` and `docs/border-offset.md`: the new command, and that the
  shape no longer needs a border or `border_inset` (take out the sentences that say it does).
  Commit: `border_offset: without a border, and border_offset_hover for the window under the pointer`.

### Task 2: woodhouse's cards and the bar's menus draw the fixed frame

**Files:**
- Modify: `rustop-common/src/chrome.rs`, `woodhouse/src/ui.rs`, `statusbar/src/ui.rs`,
  `woodhouse/README.md`, `statusbar/README.md`, `README.md` (the sentence "woodhouse's launcher
  and switcher have …; the bar's menus are drawn with …")

**Interfaces:**
- Produces, in `rustop-common/src/chrome.rs` (re-exported from the crate's root like the rest of
  that file): `pub const ACCENT_EDGE: u32 = 3;` and
  `pub fn accent_edge(p: &egui::Painter, rect: egui::Rect, radius: f32)`, which paints `rect`
  moved up `ACCENT_EDGE` px, filled with `cur().accent`, for the caller to paint its card over.
  `accent_line` is removed from that file.
- After this task nothing in `woodhouse/` or `statusbar/` reads `Windows::border`, nor the
  settings `border_inset`, `border_line`, `border_offset`, `theme_borders`, `client.focused`,
  `client.unfocused` (tests included): Task 3 removes them.

- [ ] **Step 1:** Tests.
  - `woodhouse/src/ui.rs`, `cards_have_the_frame_of_the_windows`, for the launcher and the
    switcher: with `Snapshot::default()` and with a saved radius of 12, a filled rect in
    `cur().accent` of the card's size and radius, 3 px above the card, after the shadow and
    before the card; the card has no stroke; no mesh is painted. The same with
    `Values::defaults()` and with every value of `SETTINGS` set to 0: no setting changes the
    frame but the shadow's. The shadow's assertions stay.
  - `statusbar/src/ui.rs`, the tests of `MenuFrame` and of `menu`: a menu's frame is its radius
    and its shadow; no stroke, no mesh and no rect in the accent is painted, whatever the settings.
- [ ] **Step 2:** `cargo test -p woodhouse cards_have` and `cargo test -p statusbar menu`: FAIL.
- [ ] **Step 3:** `accent_edge` and `ACCENT_EDGE`. `card_frame` paints the shadow, the edge and
  the card, returns nothing, and its callers lose `ring`. `MenuFrame` keeps `radius` and `shadow`
  only; `menu` paints the shadow and the menu. Remove `accent_line`.
- [ ] **Step 4:** `cargo test -p rustop-common -p woodhouse -p statusbar`: PASS.
  `cargo clippy --all-targets -p rustop-common -p woodhouse -p statusbar`: no warnings.
- [ ] **Step 5:** The three README places: the cards always have the 3 px accent edge, their
  corners and shadow as saved; a menu has its corners and shadow and no border, its top meeting
  the bar. Commit: `feat(woodhouse, statusbar): cards have the accent edge, menus no border, whatever is saved`.

### Task 3: no border settings

**Files:**
- Modify: `rustop-common/src/sway_settings.rs`, `rustop-common/src/windows.rs`,
  `themed/src/main.rs`, `themed/tests/daemon.rs`, `system-settings/src/ui.rs`, `README.md`
  (system-settings' Windows page, themed, Sway setup, and wherever the border settings are named),
  and whatever else in the workspace stops compiling

**Interfaces:**
- Consumes: `rustop_common::ACCENT_EDGE` from Task 2; `border_offset_hover 0.5` from Task 1.
- Produces, in `sway_settings.rs`:
  `pub fn border_commands(t: &Palette, config: &str) -> Vec<String>` and
  `pub fn accent_command(t: &Palette, config: &str) -> String`.

- [ ] **Step 1:** Tests.
  - `border_commands(&t, MATTS)` is exactly, in this order: `default_border pixel 0`,
    `[tiling] border pixel 0`, `[floating app_id="^me.olenik"] border pixel 0`,
    `border_line none`, `border_line_hover none`, `border_offset 0 -3`,
    `border_offset_hover 0.5`, and `accent_command(&t, MATTS)`; no command holds `,` or `;`.
  - `accent_command(&t, MATTS)` is `client.focused #45475a #45475a #ffffff #000000 #RRGGBBff`
    with `t.accent`; with an empty config, sway's own four colours (`#4c7899 #285577 #ffffff
    #2e9ef4`).
  - `SETTINGS` has no key among `border_inset`, `border_line`, `border_offset`, `theme_borders`,
    `client.focused`, `client.unfocused`, `hide_edge_borders`, and 11 rows.
  - Review Focus: `Values` read from the text of Matt's `sway-settings` (in Review Focus above,
    with his other lines: `smart_corner_radius 0`, `divider_hint 0`, `focus_follows_mouse 0`,
    `shadow_blur_radius 40`, `shadow_color #000000cb`, `shadow_inactive_color #00000074`,
    `blur 1`, `blur_radius 5`, `default_dim_inactive 0`) keep those nine values and are saved as
    exactly those nine lines. `Windows` read from `between 8\nborder 1\nradius 8\nbar_gap on\n
    drag_delay 300\n` is saved as the four other lines.
  - `windows.rs`: no command of `commands` or `start_commands` names a border; a start with
    nothing saved sends the radius only.
  - `themed/tests/daemon.rs`: at a start the sway gets the list of `border_commands` after the
    windows' commands; after a change of scheme each running sway gets `accent_command` for the
    new palette. If the tests' stand-in for sway can refuse a command: it refuses
    `border_offset_hover 0.5`, and `client.focused` after it still arrives.
- [ ] **Step 2:** `cargo test -p rustop-common -p themed`: FAIL.
- [ ] **Step 3:** Implement. Take the seven rows out of `SETTINGS`, and with them what has no
  user left (`theme_borders`, `offers`, the line's points and `line_alpha`, the border cases of
  `of_theme`); a colour picked as a place in the theme still follows the theme. Take `border` out
  of `Windows` (`BORDER_MAX` too); a `border` line in a saved file is skipped. themed sends
  `border_commands` at a start and `accent_command` on a change of scheme. The Windows page loses
  the group **Borders** and the thickness slider; nothing is grayed out any more.
- [ ] **Step 4:** `make test` at the worktree's root: PASS.
  `cargo clippy --all-targets` for the crates touched: no warnings.
  `grep -rn "border_inset\|border_line\|theme_borders\|hide_edge_borders\|BORDER_MAX" --include=*.rs .`
  outside `target/`: only `border_line none` and `border_line_hover none` in `border_commands`
  and its test.
- [ ] **Step 5:** README: the Windows page has Layout, Pointer and Effects; one paragraph on the
  windows' one look and what themed sends for it; the fork's commands rustop uses
  (`border_offset`, `border_offset_hover`) and that a sway without them refuses them unseen and
  shows no border at all; no sentence left on the settings that went. Commit:
  `feat(system-settings, themed)!: one border, the accent edge, and no settings for it`.
