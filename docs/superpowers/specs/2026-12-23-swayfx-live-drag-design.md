# Live window rearranging while dragging, as a patch to swayfx: design

Date: 2026-12-24. Status: approved by Matt on 2026-12-24.

## Intent

Matt rearranges tiled windows with Super+right-drag. Today sway draws a placeholder rectangle
where the window would land and changes the layout only when the button is released. He wants
the windows to rearrange and resize while he drags, and he wants the drag to feel the same no
matter how slowly a window redraws at its new size. A game can take seconds to resize; that must
never hold up the other windows.

The rule he chose: **never wait for a window during a live rearrange.** Every window goes to its
new place and shape at once, showing its most recent contents, and its correctly sized contents
follow as soon as the window has redrawn.

## Goals

- During a tiling drag, the layout changes as soon as the pointer picks a new target. There is
  no placeholder rectangle.
- A layout change made during a drag is shown on the next frame. It does not wait for any
  window.
- A window that has not yet redrawn at its new size shows its most recent contents in its new
  box: stretched if the box grew, cut off at the right and bottom if it shrank. This is what
  swayfx already draws for a late window; see the trial below.
- With `animation_duration_ms` above 0, boxes glide to their new place. With 0, they jump.
- Everything else about swayfx is unchanged: the IPC, the config, rounded corners, shadows, the
  bar and every rustop popup.

## Non-goals

- A new window manager. The river WM in Rust that this started as is dropped; see Approaches.
- Cancelling a drag. The window is moved back by dragging it back.
- Dragging the borders between windows to resize, floating window moves, keyboard moves, and
  windows opening or closing. They keep swayfx's present behaviour, waiting included.
- A config command to turn this off. Going back means running the Arch package's sway.
- A window that follows the pointer. The dragged window sits in its tiled slot like the others.
- Squeezing a late window into a smaller box instead of cutting it off. See Approaches.

## Anti-goals

- A drag that stutters because one window is slow.
- A layout that flips back and forth while the pointer rests near a boundary.
- A crash when a window closes, or never redraws, in the middle of a drag.

## Constraints

- The base is Matt's clone, `~/widgets/swayfx` (`github.com/wlrfx/swayfx`), at its `master`,
  commit `15f4b26d`: 0.6.2 plus two commits. That is 43 lines away from the installed 0.6.1
  (Arch `swayfx 0.6.1-2`, with `scenefx0.5` and `wlroots0.20`), all bug fixes, and needs the
  same libraries. The reading and the trial below were done on 0.6.1; none of the files this
  patch touches differ except `transaction.c`, by three animation fixes. 0.6.1 builds on this
  machine with `meson setup build` and `ninja -C build` in about 5 seconds.
- The patch is C, in swayfx's own style. No Rust and no egui: nothing here is drawn by rustop.
- Matt's config stays as it is, apart from one optional line, `animation_duration_ms`.

## What swayfx does today

Read from the 0.6.1 source, and checked by a reviewer against it.

- **The drag** is `sway/input/seatop_move_tiling.c`. On each pointer move,
  `handle_motion_postthreshold` works out a target (`target_node`, `target_edge`,
  `split_target`, `insert_after_target`) and moves the placeholder. On release, `finalize_move`
  changes the tree, calls `arrange_workspace` and commits.
- **A Super+drag has no threshold.** `seatop_default.c` starts it with the threshold already
  reached; `tiling_drag_threshold` applies only to dragging a title bar without the modifier.
- **The pointer over the dragged window can still pick a target.** The edge-band loop in
  `handle_motion_postthreshold` runs before the check for the dragged window itself, and it
  deliberately retargets to the dragged window's parent. Harmless when the move happens once at
  release; applied on every motion it would make the layout alternate.
- **Waiting** is `sway/desktop/transaction.c`. `transaction_commit` sends each resized window
  its new size and starts a timer of `server.txn_timeout_ms` (200 ms). Nothing changes on screen
  until every window has answered or the timer fires. The debug flag `sway -D noatomic` sets the
  number of windows waited for to zero, so every layout change is applied at once.
- **Late windows are already drawn in their new box.** On every repaint, `output_configure_scene`
  in `sway/desktop/output.c` sets the size of each window's buffer to its container's current
  content box, which is the animated box while an animation runs. A clip set in
  `_arrange_container` cuts a surface that is larger than the box.
- **Animation** already exists. With `animation_duration_ms` above 0, `arrange_container`
  animates every tiled window's box from its old place and size to the new one. The manual
  mentions only opening and closing; the code animates moves and resizes as well.

## What the trial showed

Unmodified swayfx 0.6.1, built from source, run off-screen with `-D noatomic`, two terminals side
by side, the right one frozen with `kill -STOP`, then the split moved with `swaymsg resize`:

- The layout changed at once and the running terminal redrew at its new size.
- The frozen terminal's box **shrank**: its old contents were shown at their old scale, cut off
  at the right edge.
- The frozen terminal's box **grew**: its old contents were stretched to fill it.
- After `kill -CONT` it redrew at the right size.

So never-wait needs no new drawing code. It needs the drag to behave as `noatomic` does.

## Approaches

1. **A new window manager in Rust on river.** River's protocol can position and clip a window
   but cannot scale one, and it waits 100 ms on slow windows, fixed in its source. The bar,
   woodhouse, every popup's toggle script and the window rules all speak sway's IPC and would
   need porting or a compatible socket. Rounded corners are not possible without patching river.
   Thousands of lines before the first drag.
2. **Patch swayfx (chosen).** The drag, the animation and the drawing of late windows are
   already there. Everything else on the desktop keeps working. The cost is a fork to rebuild on
   each swayfx release.
3. **Config only.** `tiling_drag` and `animation_duration_ms` are the only settings; neither
   gives a live rearrange.

Matt asked for the swayfx patch to be investigated after the river findings, and then set the
never-wait rule.

Within the patch, two ways to show a late window:

- **Use what swayfx already draws (chosen, the writer's call).** A handful of lines. The late
  window is its live surface, so anything it draws shows at once. The price: a box that shrank
  cuts the old contents off instead of squeezing them, and a window that redraws while its box
  is still gliding shows its new contents in the moving box as swayfx's animation does today.
- **Keep a saved picture and scale it ourselves.** Squeezes as well as stretches, and can hold
  the picture until the box stops. About 150 more lines in five files, in every window's render
  path, with new state to track which windows have caught up. Not worth it unless the cut-off
  proves ugly in use.

## Design

Roughly 120 to 180 lines of C, nearly all in `seatop_move_tiling.c`.

### 1. The layout changes during the drag

In `seatop_move_tiling.c`:

- The body of `finalize_move` that changes the tree becomes a function the motion handler calls
  whenever the target differs from the last one applied. Release only ends the drag.
- **A 200 ms hold, added by Matt after trying it:** the move is made once the pointer has rested
  on a target for 200 ms (`LIVE_MOVE_DELAY_MS`), resting meaning within `tiling_drag_threshold`
  of where it stopped. Moving at once made it hard to pick a side or the centre of a window,
  because the target moved away first. The first goal above reads accordingly.
- **The placeholder is back as a preview, also added by Matt after trying it:** while the pointer
  is on a target the move has not been made to yet, sway's drop indicator (his config makes it a
  half-transparent black shadow) shows where the window will go. It disappears when the move is
  made. This replaces "no placeholder" in the goals and the line above about removing it.
- The placeholder (`indicator_rect`, `indicator_blur`) and `update_indicator` go.
- After each move the workspace is tidied with `workspace_squash`, as the keyboard `move`
  command does, so that passing over several targets does not leave nested splits behind.
- **Picking the target uses the layout the windows are going to, not what is on screen.**
  `node_at_coords` reads the scene, where boxes may be mid-animation. The target must come from
  the pending boxes (`con->pending`), so a window gliding under the pointer is not taken for a
  target.
- **The pointer over the dragged window is never a target.** The check for the dragged window's
  own pending box comes first, before the edge bands. This is what stops the layout alternating,
  and it is why no drag threshold is needed: the drag starts with the pointer on the dragged
  window, and after a move the dragged window normally lands under the pointer. Moving a window
  out to the edge of its row is done from a neighbour's edge band, not its own.
  **One exception, added after the code review:** the edge band of a tabbed or stacked container
  the dragged one sits in takes it out of those tabs. Without it a tabbed workspace could not be
  left by mouse. It cannot repeat, because afterwards the dragged one is no longer in the tabs.
- **In tabs, the title under the pointer is the target**, so dragging a tab along the tab bar
  reorders the tabs. The dragged container's own title is no target.
- **No flip-flop elsewhere.** If a move leaves the pointer outside the dragged window's box, no
  new target is taken until the pointer has moved by `tiling_drag_threshold` from where that
  move was applied.
- The grab cursor, and dropping onto another workspace or output, work as now.

### 2. Never wait during the drag

In `transaction.c`: while a tiling drag is in progress, `transaction_commit` counts nobody as
waiting, exactly as it does for `debug.noatomic`, so the transaction is applied at once and the
timer is not started. The drag sets a flag when it begins and clears it when it ends. Nothing
else in the transaction, view or render code changes.

### Edge cases

- **A window that never redraws** (frozen, or stopped): it stays stretched or cut off for as
  long as it takes. Nothing else is affected.
- **A window closes during the drag:** the dragged one ends the drag (`handle_unref` does this
  today); another one is one more layout change.
- **Fullscreen windows** are not part of a tiling drag.

## Building, installing, going back

- The work is a branch `live-drag` in `~/widgets/swayfx`, from `master` at `15f4b26d`. Two
  commits: the live drag, then never-wait.
- It installs to `/usr/local` (`meson setup build --prefix=/usr/local`, `sudo ninja -C build
  install`), which comes before `/usr/bin` in the path. The Arch package stays installed.
- Going back: `sudo ninja -C build uninstall`, then log in again.
- This document and the plan stay in rustop's `docs/superpowers`.

## How it is tried

- **Nested.** `build/sway/sway -c <a trimmed copy of the config>` run from a terminal opens the
  patched sway as a window inside the running session. All testing happens there before anything
  is installed.
- **A slow window on demand.** `kill -STOP <pid>` on a client makes it stop redrawing;
  `kill -CONT` lets it catch up. No special test program is needed.
- **What must be seen:**
  1. With four windows, dragging one across the others rearranges them under the pointer, with
     no placeholder, at 0 and at 150 ms animation.
  2. With one client stopped, the same drag is as smooth; the stopped window is stretched or cut
     off in each new box. After `kill -CONT` it redraws at the right size.
  3. Resting the pointer on a boundary between two windows, in a workspace corner, and on the
     dragged window's own edges does not make the layout alternate.
  4. Closing a window mid-drag, and closing a stopped window, do not crash sway.
  5. Outside a drag, opening, closing and keyboard-moving windows behave as stock swayfx.
- swayfx has no unit tests. The branch carries `test/live-drag.sh`, an off-screen script that
  drives real drags through a virtual pointer (added in the plan). The checks above are also run
  by hand and their result recorded in `docs/superpowers/research`.

## Calls made in this document, for Matt to check

These were not decided by him:

- A late window is shown as swayfx already shows it: stretched when its box grew, cut off when
  it shrank. No saved picture, no squeezing.
- The pointer over the dragged window is never a target, so a window can no longer be pushed to
  the edge of its row from its own edge band.
- Never-wait applies only during a tiling drag. Border-drag resizing keeps waiting.
- No cancel and no config switch.
- The dragged window does not follow the pointer.
- Install to `/usr/local`, beside the Arch package.
- The branch starts from the clone's `master` (0.6.2 plus two commits), not from the installed
  0.6.1.

## Left to the builder

- How the pending-layout hit test is written, and whether the edge zones (`DROP_LAYOUT_BORDER`,
  the 30% edge of a window) need retuning once moves are live.
- Where the drag-in-progress flag lives.
- Whether dropping onto a title bar to make tabs needs special handling when applied live.
