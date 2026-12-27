# The swayfx live drag, tried

Date: 2026-12-24. For the design, see
[the design](../specs/2026-12-23-swayfx-live-drag-design.md); for the build,
[the plan](../plans/2026-12-24-swayfx-live-drag.md). The code is branch `live-drag` in
`~/widgets/swayfx`, seven commits on `15f4b26d` (0.6.2 plus two), ending at `c328a021`.

## What was run

- **Off-screen, by script.** `test/live-drag.sh` in the branch: the built sway on a headless
  5120x1440 output, two terminals, real drags through rustop's virtual-pointer helper
  (`statusbar/examples/click.rs`, with `CLICK_HOLD_MS` to keep the button down). Seven scenarios,
  each run with `animation_duration_ms` 0 and 150.
- **By hand, by Matt.** The same build as a nested window in his session, with a copy of his
  config that drops the `exec` and `include` lines, uses Alt for `$mod` (the outer sway takes
  Super) and alacritty for the terminal, at 150 ms animation. Four terminals.

## Off-screen results

All seven pass at both animation settings.

| Scenario | Shows |
|---|---|
| `live` | The dragged window moves while the button is down and not again on release. Exactly one move for one resting point, though the pointer crossed two zones on the way. A drop shadow is logged before the move, 30% of the target's width. |
| `corner` | Six pointer events in the dragged window's own corner move nothing. With the own-window rule removed, sway crashed here. |
| `close` | The target closed mid-drag: sway keeps running. |
| `nowait` | One terminal frozen with `kill -STOP`: the layout changes without waiting. Before the no-wait commit this logged `Transaction … timed out (1 waiting)`. |
| `squash` | A redundant split container dragged by its tab title. Segfault before the fix, and again with the fix's guard removed. |
| `tabout` | The band under a tab bar takes a window out of a tabbed workspace. |
| `tabs` | Dragging a tab along the tab bar reorders the tabs. |

## What Matt found by hand

- The live rearrange "works very fluidly".
- **Moving at once made it hard to choose a side or the centre of a window**: the target moved
  before he could pick. He asked for a hold. Now a move is made once the pointer has rested
  200 ms on a target, resting meaning within `tiling_drag_threshold` (9 px) of where it stopped.
  He confirmed it works.
- **He asked for a shadow showing where the window will drop.** Sway's own drop indicator is
  back, shown while the pointer is on a target the move has not been made to yet. His config
  makes it half-transparent black. It marks the zone picked (an edge strip, or the middle for a
  swap), not the exact rectangle the window lands in.
- **He asked for the zones to be a percentage of the window, not fixed.** The outer band was
  30 px and the side zones 30% of the window's smaller dimension. Now the band is 10% and the
  sides 30% of the window's own width or height. He confirmed it works.

Not reported by him, so not known by hand: a frozen window during a drag, tabbed and stacked
containers, a second workspace or output, and the drag with animation at 0.

## A mark in the window corners that is not the patch

Matt saw a black notch at the top left of each window in the nested sway. The installed swayfx
0.6.1 draws the same: with his trimmed config and two stacked terminals, off-screen, its full
screenshot is byte-identical to the patched build's. It is his config: `corner_radius 8` rounds
the content corners, the `client.*` lines make the 4 px border black, and
`hide_edge_borders both` removes the border at a screen edge, so black shows through the
rounded corner there. `smart_corner_radius enable` removes it, and with `gaps inner 0` also
removes the rounding from every tiled window. It can be set with `swaymsg`.

## Reviews

Two independent reviews of the branch. The first, of the first three commits, found the
`squash` segfault and that tab groups behaved worse than stock sway; both were fixed with a
failing scenario first. The second, of the hold, the shadow and the percentage zones, found
nothing Critical or Important and judged the branch safe to install.

Left as they are, all minor:

- After a move, returning to within 9 px of that point leaves a shadow from elsewhere on screen
  for up to 200 ms.
- Passing over a title bar and returning to a side already applied makes that same move once
  more.
- A shadow can linger up to 200 ms after its target closes under a resting pointer.
- Moving along a band's limit can change the layout twice before it settles.
- The no-wait counter rises on a plain title-bar press, before the drag threshold.
- Out of memory at the start of a drag, and a seat removed by a config reload mid-drag, are not
  handled. The second also leaves waiting switched off until sway restarts.
- No scenario closes the dragged window itself, uses a stacked layout, a second output or
  Xwayland. No run under a memory checker.

## Fixed afterwards

Matt found the first of the second review's minors noticeable: a change of zone within 9 px of
where the pointer rested did not restart the 200 ms, so crossing from a side zone into the
centre late in the wait made the centre's move almost at once. The wait now starts again
whenever the shadow moves. Scenario `zone` covers it: the move came 139 ms after the zone
changed before the fix, 200 ms after. That is commit `579f701f`, the eighth on the branch; all eight scenarios
pass at both animation settings.

## Installing

Not done; it needs `sudo` and a new login.

```sh
cd ~/widgets/swayfx && meson configure build --prefix=/usr/local && sudo ninja -C build install
```

`/usr/local/bin` comes before `/usr/bin`, so this sway runs in place of the Arch package, which
stays installed. Going back: `sudo ninja -C ~/widgets/swayfx/build uninstall`, then log in again.
For the glide in the real session, add `animation_duration_ms 150` to `~/.config/sway/config`.
