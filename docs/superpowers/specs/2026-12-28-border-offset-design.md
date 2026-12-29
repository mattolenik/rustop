# A border made of the window's own shape, moved

For the swayfx fork (`~/widgets/swayfx`, branch `border-alt` off `fork`) and rustop (branch
`border-alt`).

## Intent

A mark for the focused window that follows its rounded corners and looks like part of it. Take the
window's shape in the border's colour, put it behind the window and move it up a few pixels: what
shows is a crescent, full thickness along the straight top edge and thinning round the two top
corners to nothing where the sides turn vertical.

```
   ▁▂▃▄▄▄▄▄▄▄▄▄▄▄▄▄▄▃▂▁     the copy, 3 px higher
  ╭────────────────────╮
  │       window       │
```

rustop uses the outside kind, upward, as its mark of the focused window. The command is general so
that other directions, and the inside kind, can be tried without another patch.

## What it is, in swayfx

```
border_offset [inset] <x> <y>
border_offset none
```

- `<x> <y>`: whole pixels, each from -64 to 64; the way the shape shows. `0 -3` shows 3 px above
  the top edge, `0 3` below the bottom one, `-3 0` at the left, `3 3` at the right and the bottom.
- **Outside** (the default): the copy lies behind the window, moved by `<x> <y>`. It takes no room
  in the layout: it is drawn in the gap, over the window's own shadow, and is cut off by whatever
  covers the gap (the bar, the screen's edge). Clicks pass through it.
- **`inset`**: the same shape on the same side, drawn over the window's own edge instead, as the
  ring and the line are. It needs no gap and covers that sliver of the window.
- `none` is the default: the ring, or the line of `border_line`.
- It is a third shape of the inset border, so the rest is as for the line: it needs
  `border_inset enable` and a border of 1 px or more (`border pixel 0` takes it away); it is on the
  focused window only, in the `child_border` colour of `client.focused` with its alpha, and fades
  with the window; `hide_edge_borders` and `smart_borders` do not take it away; it works in the
  config and over IPC, where it reaches every window at once.
- While it is set it replaces the ring and the line. `border_line_hover` is not changed: the
  window under the pointer still gets its line.
- Its thickness is the offset. The border's own thickness plays no part.
- A window with a title bar (tabbed, stacked, `border normal`) gets none.
- Along the corners no background shows between the shape and the window.

## What it is, in rustop

- **system-settings, Windows page, Borders:** a slider **Accent edge on top**, 0 to 6 px, 3 px by
  default, shown while inset borders are on. It sends `border_offset 0 -N`, and `border_offset none`
  at 0. Its default is the page's own, sent at login like the line's. **Accent line on top** is
  shown only while the edge is at 0.
- **woodhouse:** the launcher's and the switcher's cards have the edge when the windows do, in
  place of their border or line.

## Approaches

1. **The ring's rectangle, placed differently (chosen).** The inset ring is a rounded rectangle
   in the border's colour with a rounded hole. Outside: the same rectangle under the window, moved,
   with the window as its hole. Inside: the rectangle where it is, with the hole moved the other
   way. No buffer, no shader, nothing to redo on a resize beyond what the ring does.
2. A texture drawn per window size: any shape, but a buffer for every size of window, made again
   on each resize.
3. A shader in scenefx: scenefx would have to be forked.

## Calls made here, not by Matt

- The command's name and syntax, and the limit of 64 px.
- No shape of its own for the window under the pointer.
- None on windows with a title bar.
- The slider's name, range and default; that the line's switch hides while the edge is on.

## Left to the builder

- Where the outside rectangle goes in the container's scene tree: above the shadow, under the
  contents. And how the seam along the corners is closed (the hole a pixel smaller than the window
  is one way), without a tint showing through a see-through window.
- Whether scenefx takes a hole that reaches past its rectangle, which both kinds need; if not, the
  rectangle is made larger.
- Tests after `test/border-line.sh`: pixels above, on and beside the top edge and round a corner,
  for both kinds and each direction; the other window has none; `client.focused` changed; a click
  through; bad commands refused; `none` brings the ring or the line back.

## Not in it

- The bar's menus and the notifications: they keep their outline.
- More than one shape at a time, or one per window.
