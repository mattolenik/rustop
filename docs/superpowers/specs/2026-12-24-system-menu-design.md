# System menu, About this computer and System settings: design

Date: 2026-12-24. Status: built from Matt's request of that day; the calls marked "my call" were
not put to him first.

## What Matt asked for

- A permanent, leftmost button on the bar, like the top-left button on a Mac, with the icon ♣.
- Its menu: About this computer | System settings… | Force Quit… | Sleep, Restart…, Hibernate,
  Shut Down… | Lock Screen, Log Out $USER….
- Two new apps, kept basic: one for About this computer, showing system information that is easy
  to get from standard or installed command-line tools, and a settings application.
- Settings, for now: the theme picker (the bar's own picker stays), and a page for the bar with a
  switch for every item.
- The bar's right-click menu loses its item checklist: it keeps Rearrange and gains Settings,
  which opens that page.
- The power and log-out choices move from the power-button widget to the menu; the widget and its
  bar item are deleted.

## My calls

- **Names.** `about-computer` and `system-settings` (app ids `me.olenik.<name>`).
- **About this computer reads `fastfetch`**, which is installed and answers in about 10 ms with
  every line the window shows. No fallback without it: the window says fastfetch failed.
- **system-settings is a window of its own**, not a popup: floating and centred, not sticky, and
  without close-on-click-elsewhere. Changing what the bar shows means looking at and clicking the
  bar, which closes sticky popups. It has the popups' Detach and Close buttons (asked for by Matt
  after the first build).
- **Force Quit… opens activity-monitor**, which already ends processes (Kill and Force). Matt
  asked for two new apps, not three.
- **Restart…, Shut Down… and Log Out… need a second click** in the menu ("Click again to
  restart"); Sleep, Hibernate and Lock Screen act at once. That is the difference the ellipses
  mark on a Mac, without a dialog. The power-button widget asked for nothing.
- **♣ is not a layout item.** It is not in `layout.json`, has no switch, does not jiggle and
  works while rearranging.
- **The theme picker is shared, not copied**: theme-panel is now a library too (`ui::Picker`), and
  system-settings shows that as its Themes page. On the page Enter and Escape close nothing, so
  there is no putting back the previous picks.
- **The bar's layout model moved to `rustop-common`** (feature `bar`) so the settings app reads
  and writes the same file with the same code. The bar now watches the file and takes up a change
  at once, in place of reading it when its menu opens.
- **The power commands moved to `rustop-common::power`**, used by the bar and woodhouse.
- An old `layout.json` that names `power` still loads: unknown ids are ignored.

## Rearranging from the settings list (Matt, later the same day)

Matt asked that the list's names can be dragged, also from one side to the other, in step with
the bar both ways, and chose that each side follows the other live, not only on the drop.

- **`layout.json` stays the only channel** (my recommendation, which he took by choosing live
  over a socket's finer steps). Both programs watch it. A socket to the bar would need one per
  bar (the VNC sway has its own) and a bar that is running.
- Each program **saves at every step** of its own drag and **ignores the file while it drags**;
  after the drop the file counts again. A program never writes because it read a change, so the
  two cannot ping-pong.
- The list is the bar laid flat. A name steps once it passes the middle of the row before or
  after it; at a side's end the Right side heading is that neighbour. The row hops from place to
  place, highlighted, and does not float under the pointer. (My call: rows are all one height.)
- A click on a name is still the switch; near the list's top or bottom a drag scrolls it.

## Lighting the item under the pointer (Matt, later the same day)

Matt asked that an item under the pointer in the list has its name lit there and its background
lit on the bar, and said that this needs a real message to the bar.

- The bar listens on a Unix socket of its own, one per compositor
  (`statusbar-<WAYLAND_DISPLAY>.sock`), so the settings app lights the bar of the sway it is on.
- One line a message: `highlight <id>` or `highlight`. **The light lasts no longer than the
  connection** (my call): if the settings app closes or dies, the bar puts it out by itself. A
  file in the runtime folder could carry the same word but would stay behind.
- The message and the socket's path are in `rustop_common::bar`, used by both ends.
- "On an item" is the pointer on its switch or its name; while a name is dragged the light stays
  with it. An item that is hidden or has nothing to show lights nothing on the bar.
- The layout still goes through `layout.json` only.

## The Windows page (Matt, later the same day)

Matt asked for a Windows page with the width between windows, the radius of the windows' corners
and whether there is a space, as wide as between windows, between the windows and the bar. He
assumed the settings would be written to sway's config, sent to sway, or both.

- **Both** (my call): the page sends the commands to the running sway, so a change shows at
  once, and writes the same three lines to `~/.config/system-settings/windows.conf`, which sway's
  config includes, so they hold after a reload. The page does not edit Matt's own config file:
  that is in his dotfiles, often with changes of his not yet committed. It needs one `include`
  line there, and says so while sway's config lacks it.
- **The space between windows stays a border, not a gap** (my call). Matt's config draws a
  border on each tiled window in the background's colour, hidden at the screen's edges, and
  notes that the borders can be dragged to resize. The setting is twice `default_border`, so
  today's 8 px reads back as 8 and nothing changes on opening the page. A true sway gap would
  look the same on his black background but could not be dragged.
- The space under the bar is `gaps top`, as wide as the space between windows.
- The page starts from sway's own config (asked over IPC) with the file's lines after it.
- Commands go to sway one to a message (see the memory note on commas).
- **The radius reaches open windows live** (Matt asked whether it could). swayfx 0.6 resets
  the radius of existing windows only when `corner_radius` runs with no window in focus, as on a
  reload; from IPC with a window in focus only later windows get it, and its source has a TODO
  for the rest. The page sends `workspace __system-settings; corner_radius N; workspace
  back_and_forth` as one message: sway draws once a message, so the hop does not show. The cost:
  listeners get workspace and focus events at each step, and "back and forth" then remembers the
  helper workspace (Matt's config does not use it). The other way was `swaymsg reload` on
  releasing the slider, which is heavier and not live.
- woodhouse reads the corner radius from the file too. The bar's menus still draw sway's frame
  from constants (border 4, radius 8).

### Changed the same night: nothing in sway's config

Matt confirmed the look (an invisible border that makes windows easy to grab, and rounded
corners) and decided against keeping the settings in sway's config: the page sends them with
sway commands, and they are set up live when themed starts. So the include file is gone.

- The settings are saved in a file of rustop's own, `~/.config/rustop/windows` (three plain
  lines), and the model lives in `rustop_common::windows`.
- `themed` sends the saved settings to the sway it was started from, first thing, on both of its
  paths: as the daemon, and as the second `themed` that sway's config runs at each login when
  systemd already has the daemon up. With nothing saved, or no `SWAYSOCK`, it does nothing.
- A `swaymsg reload` puts back the config's radius (for all windows) and border (for new ones)
  until `themed` runs again; the space under the bar and the open windows' borders stay. Not
  solved, since Matt asked for "when themed starts": running `themed` restores them. The bar
  hears sway's reload event and could run it, if that is wanted.
- woodhouse takes the radius from the saved file, else from sway's config as before.

## Not done

- No screenshots of the two apps in the README.
- No pages in system-settings beyond Themes and Status bar.
- No key binding for either app.
