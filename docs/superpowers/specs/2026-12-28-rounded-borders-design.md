# Borders that follow the corners, on any side

For the swayfx fork (`~/widgets/swayfx`, branch `border-alt` off `fork`) and rustop (branch
`border-alt`). It replaces the mechanism of `2026-12-28-border-offset-design.md` and of
`2026-12-28-one-border-design.md`; what the second says about rustop's settings stands.

## Intent

The accent edge was built beside sway's borders, as a shape of its own (`border_offset`). It
should be sway's border: a window with a border on some sides only, and rounded corners, should
simply be drawn right. Today it is not. With a 6 px border on top and none at the sides, the top
border goes round the corner at full thickness and stops in a flat cut; it should thin to nothing
where the side turns straight, which is the crescent `border_offset` drew.

The look rustop wants is unchanged: no border on a window that is not focused, the 3 px accent
edge on top of the focused one, the same at half strength on the window under the pointer. It is
now a real border of 3 px on top, part of the layout: every window gives up those 3 px, painted or
not, so the mark needs no gap above the window.

## What changes in swayfx

- **A border follows the corners on any side.** A window's border and its contents are two rounded
  rectangles, and the border is what lies between them. The contents have the corner radius at
  every corner. The window's box has, at each corner, the radius plus the border's thickness where
  both sides that meet there have a border, and the radius alone where one or neither has. So a
  border on one side thins to nothing round each of its corners, two sides that meet make a ring's
  corner, and a corner with no border beside it is the contents' own. This holds for every
  combination of sides, for tiled and floating windows, and for the inset ring (`border_inset`),
  where the hole takes the place of the contents and the radius shrinks instead of growing.
- **`border_sides <all|none|top|bottom|left|right>...`**: the sides a window's border is on; one
  or more of the four, or `all` (the default), or `none`. For the whole of sway, in the config and
  over IPC, reaching every window at once. A side that is off takes no room. `hide_edge_borders`
  and `smart_borders` still take sides away after it. A title bar is not a side: `border normal`
  keeps it.
- **`client.hovered <border> <background> <text> <indicator> <child_border>`**: for the
  window under the pointer when it is not the focused one. Only its last colour is used, for the
  border; the title bar keeps the window's own class. Until it is set the border has its own
  class's colour too, as now.
- **`border_offset` and `border_offset_hover` go**, with their test and their document. The ring,
  `border_inset`, `border_line` and `border_line_hover` stay as they are.

## What changes in rustop

- **What themed sends, always**, in place of the list of the earlier design: `border_sides top`,
  `border_inset disable`, `hide_edge_borders none`, `border_line none`, `border_line_hover none`,
  a border of 3 px for windows to come and for the ones open (`default_border pixel 3`,
  `default_floating_border pixel 3`, `[tiling] border pixel 3`, and rustop's own floating ones), and four colour lines, each with the
  four other colours of that line in sway's config: `client.focused` with the accent,
  `client.unfocused` and `client.focused_inactive` with a border that is fully see-through, and
  `client.hovered` with the accent at half strength and the other four colours of
  `client.unfocused`. When the scheme changes, `client.focused` and `client.hovered` are sent again.
- **system-settings:** the colour picker has its grid of the theme's sixteen colours again, for the
  two shadow colours; one picked there follows the theme.
- woodhouse's cards and the bar's menus are as the earlier design left them: the cards draw the
  3 px edge themselves, the menus none.
- The manuals say what the look is and how it is made, and nothing of `border_offset`.

## Approaches

1. **The rule of the two rounded rectangles, in sway's own border code (chosen).** One rule for
   every set of sides; the mark is a real border, so it shows without a gap, and the fork loses a
   feature instead of gaining one.
2. Keep `border_offset` beside the borders: it works today, but it is a second way to draw a
   border, it needs a gap, and the borders stay wrong.
3. A shader for borders in scenefx: scenefx would have to be forked.

## Calls made here, not by Matt

- The names `border_sides` and `client.hovered`, and that both are for the whole of sway, not per
  window.
- The inset ring follows the same rule.
- rustop sends `hide_edge_borders none` and `border_inset disable`: his sway config has
  `hide_edge_borders both`, which would take the top border off the windows at the top.
- themed also sends `default_floating_border pixel 3`, so a window that floats itself has the edge
  too (ruled during the review).
- The step from half to full strength is at once.

## Left to the builder

- Whether the border stays four rectangles with their corners corrected or becomes one rectangle
  with a hole, as the inset ring is.
- How the shadow and the blur lie under a border that is see-through: nothing dark may show in the
  3 px above a window that is not focused.

## Not in it

- A border's sides per window, or a thickness per side.
- Taking the ring, the line or `border_inset` out of the fork.
