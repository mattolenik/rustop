# One border, and no options for it

For rustop (branch `border-alt`) and the swayfx fork (`~/widgets/swayfx`, branch `border-alt` off
`fork`). It follows `2026-12-28-border-offset-design.md` and replaces what that one says about
rustop.

## Intent

Far fewer choices. Windows have one look, and nothing on the settings page changes it:

- a window that is not focused has no border of any kind;
- the focused window has the accent edge on top: its own shape in the theme's accent, behind it
  and 3 px higher (`border_offset 0 -3`, outside);
- the window under the pointer, when it is not the focused one, has the same edge at half
  strength; when it takes the focus, it has the full one, at once.

The fork keeps its ring, its line (`border_line`, `border_line_hover`) and `border_inset`: rustop
only stops using them.

## What changes in swayfx

- **`border_offset` stands on its own.** The shape is drawn on the focused window whenever
  `border_offset` is set and moved, whatever the width or the kind of the window's border
  (`border none` and `border pixel 0` included) and whether or not `border_inset` is on. The copy
  is exactly the window's size, so a border's width has no part in it. A window with a title bar
  still has none, nor a fullscreen one.
- **`border_offset_hover <opacity>` and `border_offset_hover none`.** With it, the window under
  the pointer, when that is not the focused one, has the shape of `border_offset` (the same kind
  and offset), as see-through as `<opacity>` says: a number from 0 to 1, multiplied with the
  colour's own alpha. `none` is the default. Without a `border_offset` it draws nothing. It uses
  the window under the pointer that `border_line_hover` already tracks.
- The ring and the line are as before: with `border_inset` and a border of 1 px or more, and
  replaced while `border_offset` is set. `border_line_hover` is not changed.

## What changes in rustop

- **system-settings, Windows page:** the group **Borders** goes, with all that was in it: the
  border's thickness, inset borders, the accent edge's slider, the accent line's switch, the
  theme's colours for borders with their two colour pickers, and the borders at the screen's edges.
- **What is sent, always** (by themed at login, to each sway that starts it): a border of 0 px for
  windows to come and for the ones open (`default_border pixel 0`, `[tiling] border pixel 0`, and
  the floating ones of rustop's own), `border_line none`, `border_line_hover none`,
  `border_offset 0 -3`, `border_offset_hover 0.5`, and `client.focused` with the theme's accent as
  its border colour. When the scheme changes, `client.focused` is sent again. `border_inset` and
  `hide_edge_borders` are no longer sent: sway's config stands for them.
- **Saved files:** the lines `border`, `border_inset`, `border_line`, `border_offset`,
  `theme_borders`, `client.focused`, `client.unfocused` and `hide_edge_borders` are no longer read
  or written. An old file with them is read without complaint.
- **woodhouse:** the launcher's and the switcher's cards always have the 3 px accent edge above
  them, with their shadow and corners as now.
- **statusbar:** a menu has its corners and its shadow, and no border, line or edge: its top meets
  the bar, which would hide an edge.
- **Matt's own files** (`~/.config/rustop/windows`, `~/.config/rustop/sway-settings`): the lines
  above are taken out when the new programs are installed. His pick of `base09` for the border
  goes with them: the edge is in the accent.

## Approaches

1. **A hover command in the fork, fixed commands in rustop (chosen).** The fork cannot draw the
   edge on the window under the pointer today, and nothing outside it can: one small command, on
   the node the focused window's shape already has.
2. rustop alone, with `border_line_hover` for the window under the pointer: no change to the fork,
   but that draws the fading line, not the edge.
3. A fork that hard-codes the look and has no commands for it: less to send, but the fork stops
   being of use with any other setup, and Matt wants its line kept.

## Calls made here, not by Matt

- The edge is 3 px, and the hover is 0.5; neither can be set.
- The step from half to full strength is at once, not a fade.
- The command's name and its one argument.
- The bar's menus have no edge.
- The notifications keep their outline, as before.

## Left to the builder

- Whether the hover's shape needs a node of its own or shares the focused window's (a window is
  never both).
- Where rustop keeps the fixed commands and the 3 px, so that themed, woodhouse and the tests
  share one home for them.
- What of `sway_settings` (the theme's border colours, `offers`, the line's curve) is left without
  a user, and goes.

## Not in it

- Anything for a window with no gap above it: the edge is not seen there, as documented.
- Taking the ring, the line or `border_inset` out of the fork.
