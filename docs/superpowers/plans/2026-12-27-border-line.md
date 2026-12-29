# Border line Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `border_line` in the swayfx fork, and a switch for it in system-settings.

**Architecture:** The line is a `wlr_scene_buffer` beside the inset ring in each view container's
border tree. One 256×1 ARGB buffer, cached for the current curve and colour, is shared by all of
them and stretched to the edge's length.

**Tech Stack:** C (sway, scenefx 0.5, wlroots 0.20); Rust (rustop-common, system-settings).

**Spec:** `docs/superpowers/specs/2026-12-27-border-line-design.md`

## Global Constraints

- swayfx: branch `border-alt` off `fork`; never `master`. Tests run the built sway headless, never
  the live one.
- rustop: branch `border-alt`, worktree `.worktrees/border-alt`; `target/` reflinked from the main
  checkout.

## Review Focus

- A window narrower than twice its corner radius, or 0 px thick: no line, no negative size.
- `client.focused` changed while a line is shown: the line takes the new colour.
- A reload of sway's config: the line follows the new config, the old buffer is freed.
- A click on the line reaches the window.
- Another sway (no `border_line`): rustop's command is refused, unseen, like `border_inset`.

---

### Task 1: `border_line` in swayfx

**Files:**
- Create: `sway/commands/border_line.c`, `sway/border_line.c`, `include/sway/border_line.h`,
  `test/border-line.sh`, `docs/border-line.md`
- Modify: `include/sway/config.h`, `include/sway/commands.h`, `sway/commands.c`, `sway/config.c`,
  `sway/meson.build`, `include/sway/tree/container.h`, `sway/tree/container.c`,
  `sway/desktop/transaction.c`, `sway/sway.5.scd`, `docs/border-inset.md`

**Interfaces:**
- Produces: `struct border_line { int edge; int curve; int count; float pos[32]; float alpha[32]; }`
  in `config->border_line`; `float border_line_alpha(const struct border_line *, float x)`;
  `struct wlr_buffer *border_line_buffer(void)`; the IPC command as the spec has it.

- [ ] `test/border-line.sh`, after `test/border-inset.sh`: black terminals, green border, 4 px. It
  reads the green of pixels along the focused window's top edge against 255 × the curve (±8) for
  `linear`, `smooth` and `gaussian`; no ring left; no line on the other window; thickness; each
  edge and its direction; rounded corners; `client.focused` changed; a click through; bad
  commands refused; `none` brings the ring back.
- [ ] Run it: FAIL, `border_line` unknown.
- [ ] Implement; `ninja -C build`.
- [ ] Run it: PASS. Run `test/border-inset.sh`, `corner-radius.sh`, `dividers.sh`, `shadows.sh`,
  `live-drag.sh`: PASS.
- [ ] Document, commit.

### Task 2: the switch in rustop

**Files:**
- Modify: `rustop-common/src/sway_settings.rs`, `system-settings/src/ui.rs`, `README.md`

**Interfaces:**
- Consumes: the command of Task 1.

- [ ] Tests in `sway_settings.rs`: the default commands include
  `border_line top gaussian 0.1 0 0.4 1 0.6 1 0.9 0`; off sends `border_line none`; a config's
  `border_line none` reads as off; the switch is offered only with inset borders.
- [ ] Run: FAIL. Add the row to `SETTINGS`, to `ours` and to `offers`, and the hint in the page.
- [ ] `make test` at the root: PASS. `cargo clippy --all-targets` in both projects.
- [ ] Commit.
