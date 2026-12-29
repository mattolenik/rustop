# Rounded borders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** sway's own border follows rounded corners on any set of sides; rustop's one look is a
real 3 px border on top; `border_offset` goes.

**Architecture:** In the fork a border is what lies between two rounded rectangles, the window's
box and its contents, with one rule for the box's corner radii; `border_sides` says which sides
have a border and `client.hovered` colours the window under the pointer. rustop's
`sway_settings::border_commands` sends the look with those, and nothing else in rustop changes
shape.

**Tech Stack:** C (sway, scenefx 0.5, wlroots 0.20); Rust (rustop-common, themed, system-settings,
egui 0.38).

**Spec:** `docs/superpowers/specs/2026-12-28-rounded-borders-design.md`

## Global Constraints

- swayfx (`~/widgets/swayfx`): branch `border-alt`; never `master` or `fork`. `build/` there holds
  files owned by root and cannot be rebuilt: build with
  `ninja -C /tmp/claude-1000/s/873218859987/scratchpad/build` (a build directory of that source
  tree) and run every `test/*.sh` with
  `SWAY=/tmp/claude-1000/s/873218859987/scratchpad/build/sway/sway`. The scripts start their own
  headless sway. Nothing is installed.
- rustop: branch `border-alt`, worktree `~/widgets/rustop/.worktrees/border-alt`, one workspace
  with `target/` at its root. Nothing is installed, merged or run on the live desktop, and no file
  under `~/.config` is touched.
- The box's corner radius: the radius plus the border's thickness where both sides meeting at the
  corner have a border; the radius alone where one or neither has. The contents' corners always
  have the radius.
- rustop's look: a border of 3 px (`rustop_common::ACCENT_EDGE`) on top only; the accent on the
  focused window, the accent at alpha `80` on the hovered one, alpha `00` on the others.
- Commit after each task, on `border-alt`, with a conventional subject and a `Co-Authored-By`
  trailer naming the model that wrote it.

## Review Focus

- Shadows on, and a window whose border is fully see-through: no light band and no dark band in
  the border's room; the shadow lies against the contents.
- A window narrower or lower than twice its corner radius, and a border thicker than the radius:
  no negative size, nothing painted outside the box.
- `hide_edge_borders` or `smart_borders` takes one more side away: the corners beside it follow
  the rule for the sides that are left.
- The pointer is on the focused window, then the focus moves away by keyboard: that window takes
  `client.hovered`'s colours; it loses them when the pointer leaves.
- A sway without `border_sides` and `client.hovered` (stock swayfx): it refuses them and takes the
  rest of rustop's list.

---

### Task 1: the fork — borders that follow the corners, `border_sides`, `client.hovered`

**Files:**
- Create: `sway/commands/border_sides.c`, `test/border-sides.sh`, `docs/border-sides.md`
- Delete: `sway/commands/border_offset.c`, `test/border-offset.sh`, `docs/border-offset.md`
- Modify: `sway/desktop/transaction.c`, `sway/tree/container.c`, `sway/tree/view.c`,
  `sway/commands/client.c`, `sway/commands.c`, `sway/config.c`, `sway/meson.build`,
  `include/sway/config.h`, `include/sway/commands.h`, `include/sway/tree/container.h`,
  `sway/sway.5.scd`, `docs/border-inset.md`, `docs/border-line.md`, and what else names
  `border_offset`

**Interfaces:**
- Produces: the commands `border_sides <all|none|top|bottom|left|right>...` and
  `client.hovered <border> <background> <text> <indicator> <child_border>`, as the spec has them.
  Task 2 sends `border_sides top` and `client.hovered … #RRGGBB80`.

Read first: the border's part of `arrange_container` in `sway/desktop/transaction.c` (the four
rects `border.top/bottom/left/right`, then the inset ring), `view_autoconfigure` in
`sway/tree/view.c` (where `border_top` … are set), `container_get_current_colors` and
`container_set_hovered` in `sway/tree/container.c`, `sway/commands/client.c`,
`test/border-offset.sh` (the setup and helpers to reuse) and `test/shadows.sh`.

- [ ] **Step 1:** Write `test/border-sides.sh` on the setup of `test/border-offset.sh`: two black
  terminals, blue background, `default_border pixel 6`, `corner_radius 24`, `gaps inner 16`,
  `client.focused` green, the two unfocused classes red. `X Y W H` is the focused window's `rect`
  and `M` its middle column; `window_rect` is its contents within that. Its checks:
  - `border_sides top`: `window_rect` is `0 6 W H-6`. `M,Y` and `M,Y+5` green, `M,Y+6` black,
    `M,Y-1` blue; `X,Y+H/2` black and `X-1,Y+H/2` blue; `M,Y+H-1` black.
  - its top-left corner (box radius 24, centre `X+24,Y+24`; contents' centre `X+24,Y+30`):
    `X+3,Y+3` blue; `X+8,Y+8` green; `X+1,Y+20` green (the thin end); `X+2,Y+28` and every pixel
    of column `X+2` from `Y+31` to `Y+45` not green (no flat cut, nothing below the corner). The
    top-right corner mirrors it.
  - `border_sides top left`: `window_rect` is `6 6 W-6 H-6`; `X+2,Y+H/2` green; the top-left
    corner is a ring's (radius 30: `X+3,Y+3` blue, `X+10,Y+10` green, `X+20,Y+20` black); the
    top-right and the bottom-left corners thin to nothing as above, mirrored.
  - each of `bottom`, `left`, `right` alone: 6 px of green at the middle of that side, none at the
    three others, `window_rect` moved and shrunk on that side only.
  - `border_sides all`: green at the middle of all four sides, and each corner a ring's.
    `border_sides none`: `window_rect` is `0 0 W H`, no green pixel on the window's four edges.
  - the other window, with `border_sides top`: 6 px of red on top (the room is taken there too).
  - a floating window: the same checks as the first two bullets.
  - `border_inset enable` with `border_sides top`: `window_rect` is `0 0 W H`; `M,Y` and `M,Y+5`
    green over the window, `M,Y+6` black; `X+8,Y+8` green, `X+2,Y+34` not green.
  - `border normal` with `border_sides top`: the title bar is there; no green at the middle of the
    left, right and bottom sides.
  - `client.hovered '#00ff00' '#00ff00' '#00ff00' '#00ff00' '#00ff0080'`, `border_sides top`, the
    pointer left on the other window by the drag: its `M,Y+2` is half (green 128 ± 8, blue
    127 ± 8); the focused window's is full; a click on it: full there, red on the window left.
  - Review Focus: `shadows enable`, `shadow_color #000000ff`, both unfocused classes with
    `#00000000` as their last colour: on the unfocused window blue at `M,Y+5` ≤ `M,Y+2` ≤ `M,Y-2`
    ≤ `M,Y-8`, and blue at `M,Y+5` between 60 and 200. A floating window `resize set 40 40` with
    `border pixel 30`: sway answers `get_version` and no pixel outside its `rect` is green.
    `gaps inner all set 0`, `hide_edge_borders both`, `border_sides top left`: the window at the
    screen's left has no left border and its top-left corner thins to nothing. `focus left` to
    the other window with the pointer still on this one: this one is half, and red after a drag
    takes the pointer off it.
  - `border_offset 0 -3` and `border_offset_hover 0.5`: refused, unknown commands.
  - refused: `border_sides`, `border_sides up`, `border_sides all top`, `border_sides none left`,
    `client.hovered '#00ff00'`. `swaymsg reload`: all four sides again, and the hovered window red.
- [ ] **Step 2:** Build, run it: FAIL (`border_sides` unknown).
- [ ] **Step 3:** Implement: take `border_offset` and `border_offset_hover` out; the rule of the
  two rounded rectangles for the border and for the inset ring; `border_sides` as a mask on the
  sides where they are set, for tiled and floating views; `client.hovered` as a fifth class that
  `container_get_current_colors` gives the window under the pointer when it is not focused and the
  class was set, with the colours updated when the pointer comes and goes. A window's shadow is
  cast from what is painted of it: against the contents on a side whose border is fully
  see-through.
- [ ] **Step 4:** `test/border-sides.sh`: PASS. Then `border-line.sh`, `border-inset.sh`,
  `corner-radius.sh`, `dividers.sh`, `shadows.sh`, `live-drag.sh`: PASS.
- [ ] **Step 5:** `sway/sway.5.scd` and `docs/border-sides.md`: the rule, the two commands, and
  what became of `border_offset`; no file but the git history names `border_offset` any more.
  Commit: `border_sides, client.hovered, and borders that follow the corners on any side; border_offset goes`.

### Task 2: rustop sends the look as a real border, and the picker has its grid again

**Files:**
- Modify: `rustop-common/src/sway_settings.rs`, `rustop-common/src/chrome.rs` (a comment),
  `themed/src/main.rs`, `themed/tests/daemon.rs`, `system-settings/src/ui.rs`, `README.md`,
  `themed/README.md`, `themed/API.md`, `rustop-skill/SKILL.md`, `wm/sway/config` (comments only),
  `statusbar/AGENTS.md`, `statusbar/scripts/headless` (comments only), `woodhouse/README.md`
- Restore: `system-settings/docs/screenshots/picker.png` from commit `9fea562` (the controller
  retakes it and `windows.png` afterwards)

**Interfaces:**
- Consumes: the two commands of Task 1.
- Produces, in `sway_settings.rs`: `border_commands(t: &Palette, config: &str) -> Vec<String>` as
  below, and `accent_commands(t: &Palette, config: &str) -> Vec<String>` in place of
  `accent_command`.

- [ ] **Step 1:** Tests.
  - `border_commands(&t, MATTS)` is exactly, in this order: `border_sides top`,
    `border_inset disable`, `hide_edge_borders none`, `border_line none`,
    `border_line_hover none`, `default_border pixel 3`, `[tiling] border pixel 3`,
    `[floating app_id="^me.olenik"] border pixel 3`,
    `client.unfocused #313244 #1e1e2e #6c7086 #000000 #00000000`,
    `client.focused_inactive #45475a #45475a #cdd6f4 #000000 #00000000`, then the two of
    `accent_commands(&t, MATTS)`; no command holds `,` or `;`; none names `border_offset`.
  - `accent_commands(&t, MATTS)` is `client.focused #45475a #45475a #ffffff #000000 #RRGGBBff`
    and `client.hovered #313244 #1e1e2e #6c7086 #000000 #RRGGBB80`, with `t.accent`. With an
    empty config the four others are sway's own: `#4c7899 #285577 #ffffff #2e9ef4` for
    `client.focused`, `#333333 #222222 #888888 #292d2e` for `client.unfocused` and
    `client.hovered`, `#333333 #5f676a #ffffff #484e50` for `client.focused_inactive`.
  - `themed/tests/daemon.rs`: at a start the sway gets `border_commands` after the windows'
    commands; after a change of scheme each running sway gets the two `accent_commands` for the
    new palette; the stand-in refuses `border_sides top` and `client.hovered …`, and the commands
    after each still arrive.
  - `system-settings`: no test (the picker is drawn only).
- [ ] **Step 2:** `cargo test -p rustop-common -p themed`: FAIL.
- [ ] **Step 3:** Implement the two functions and their use in themed. In
  `system-settings/src/ui.rs` bring back, from commit `9fea562`, `colour()`'s grid of the theme's
  sixteen colours (shown for every colour setting, so without its `presets` argument; a pick keeps
  the colour's alpha through `theme_value`), `swatch()`'s `size` and `selected` arguments, and
  `colour()`'s doc comment; in `sway_settings.rs`'s module header, the clause that a colour can be
  picked as a place in the theme and follows it.
- [ ] **Step 4:** `make test` at the worktree's root: PASS. `cargo clippy --all-targets -p
  rustop-common -p themed -p system-settings`: no warnings.
  `grep -rn "border_offset" --include=*.rs --include=*.md --include=config . | grep -v "/target/\|docs/superpowers/"`:
  nothing.
- [ ] **Step 5:** Documents. `README.md`: the paragraph on the windows' one look (a real border of
  3 px on top that every window gives up, painted in the accent on the focused window, at half
  strength under the pointer, not at all on the others; the fork's `border_sides` and
  `client.hovered`; a sway without them refuses them and shows the focused window a border all
  round); "Sway setup" says the `themed` line also gives the windows their look; the table of
  system-settings' pictures has the picker's cell again, and the Windows page's text says a shadow
  colour can be picked from the theme's sixteen and then follows it, and that the unfocused
  shadow's colour moves with the focused one's while the two are equal; the caveat on
  `windows.png` goes. `wm/sway/config`: the comments at its border lines and at the `themed` line
  say what is true now. `statusbar/AGENTS.md` and `statusbar/scripts/headless`: the off-screen
  sway copies the config's borders, which are not the live look; the look comes from themed.
  The others named above: no `border_offset`. Commit:
  `feat(themed, system-settings): the accent edge is a real border on top, and shadow colours can follow the theme`.
