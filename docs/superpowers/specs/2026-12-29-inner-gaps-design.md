# The space between windows, across and down

For the swayfx fork (`~/widgets/swayfx`, branch `border-alt` off `fork`) and rustop (branch
`border-alt`). A small change in each.

## Intent

Every window gives up 3 px at its top for the border (`2026-12-28-rounded-borders-design.md`), and
on a window that is not focused those 3 px are empty. So windows one above the other look 3 px
further apart than windows side by side, and the top row sits 3 px lower under the bar. Matt's
way to make up for it: sway's inner gap gets a part for each direction, and rustop sends the one
that runs down 3 px smaller.

## What changes in swayfx

- `gaps inner_horizontal <px>` and `gaps inner_vertical <px>`, wherever `gaps inner <px>` is taken
  (the config, the `workspace <name> gaps` form, and `gaps … all|current set|plus|minus|toggle
  <px>` at run time). `inner_horizontal` is the space between windows side by side and at the
  left and right of the workspace; `inner_vertical` the space between windows one above the other
  and at the workspace's top and bottom. `gaps inner` sets both, as before.
- An outer gap is held to its own direction's inner gap (not below its negative).
- Everything that reads the inner gap takes the part of its direction: the layout, the dividers
  that are dragged between windows, smart gaps, and what decides a window's corners.

## What changes in rustop

- `Windows::commands` sends, after the inner gap and before the outer ones,
  `gaps inner_vertical N` and `gaps inner_vertical all set N`, with N the space between windows
  less the border's 3 px (`ACCENT_EDGE`), not below 0. Nothing else is sent differently: the fork
  holds the outer gaps at the top and bottom to the smaller value by itself, and a sway without
  the command refuses it and keeps one gap for both directions.
- No setting. The manual says the space down is 3 px less than the space across, and why.

## Approaches

1. **Two parts of the inner gap, the vertical one sent 3 px smaller (chosen; Matt's).** Plain,
   and of use beyond this.
2. A switch that lets a border take its room out of the gap: does the same for this look, but is
   one more special rule in the fork.

## Not in it

- A setting for either part in system-settings.
- Floating windows: they have no gaps.
