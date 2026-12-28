# An accent line in place of the window border

A trial, on the branch `border-alt` of rustop and of the swayfx fork (`~/widgets/swayfx`, off
`fork`).

## Intent

No border on the windows that are not focused, and on the focused one no ring either: a thin line
along its top edge, in the border's colour, opaque in the middle and fading to nothing toward the
sides. swayfx gets a general way to say how see-through a border is along its length, so that
other shapes can be tried without another patch.

## What it is

The fork's inset border already takes no space and is drawn on the focused window only. The line
is a second shape of it, in place of the ring:

```
border_line <top|bottom|left|right> <linear|smooth|gaussian> <position> <opacity> [<position> <opacity>]...
border_line none
```

- **Control points**: pairs of a position along the edge and an opacity, both 0 to 1, positions
  not descending, 32 pairs at most. Before the first point and after the last the line has that
  point's opacity.
- **Between two points**: `linear`; `smooth`, the cubic 3t² − 2t³; or `gaussian`, half a normal
  curve with its peak at the point that is more opaque, cut off at 3σ at the other.
- Left and right edges run from the top down.
- `none` is the default: the ring.
- It needs `border_inset enable`. It has the thickness of `border pixel N`, the `child_border`
  colour of `client.focused` (its alpha multiplies), and works in the config and over IPC, where it
  reaches every window at once.
- With rounded corners the line runs along the straight part of the edge, between the corners, and
  the positions are fractions of that part.
- A line is the only mark of the focus, so `hide_edge_borders` and `smart_borders` do not take it
  away. A line at the top is not drawn where a title bar is (tabbed, stacked, `border normal`).
- Clicks pass through it, as through the ring.

rustop: a switch "Accent line on top" under Borders on system-settings' Windows page, on by
default, shown while inset borders are on. On, it sends
`border_line top gaussian 0.1 0 0.4 1 0.6 1 0.9 0`; off, `border_line none`. `themed` sends it at
start with the rest.

Added 2026-12-28, the window under the pointer: `border_line_hover`, with the same arguments, is a
second line on the window the pointer is over when that is not the focused one, to show what a
click would focus. sway tracks that window from pointer motion and from its rebase after a layout
change; each window has a second scene buffer, and the two commands a cached buffer each. The
switch sends `border_line_hover top gaussian 0.3 0 0.45 0.6 0.55 0.6 0.7 0` with the line (half as
long, at most 60% opaque) and `border_line_hover none` with `border_line none`. A switch of its own
was left out.

## Approaches

1. **A stretched texture (chosen).** A 256×1 buffer holds the curve in the border's colour; a scene
   buffer stretches it along the edge with bilinear filtering. Any curve, nothing to redo on a
   resize, no change to scenefx.
2. One rect per step of opacity: no buffer code, but hundreds of scene nodes on each window, laid
   out again on every resize.
3. scenefx's gradient shader: it is not reachable from the scene API, so scenefx would have to be
   forked too, and it takes evenly spaced colours, not control points.

## Not in it

- A curve of its own for each edge, or more than one line.
- Editing the points in system-settings.
- The frames rustop's own cards draw (launcher, bar menu, notifications): they keep their outline.
