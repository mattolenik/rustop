# statusbar

A status bar for sway, written in Rust with egui (layer-shell, EGL):
Apps, workspaces and their buttons, scratchpad (app icons with hover previews), title, app menu, system tray,
AirDrop, Bluetooth, network, CPU, memory, messages, Signal, mouse, brightness, theme, volume,
weather, clock, notifications, and a system menu. Its colours come from the
[shared theme](../README.md#themes). One instance per compositor (flock on `$XDG_RUNTIME_DIR/statusbar-$WAYLAND_DISPLAY.lock`).

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/bar-right-dark.png"><img alt="The right end of the bar" src="docs/screenshots/bar-right-light.png"></picture>

The tray speaks StatusNotifierItem and DBusMenu (the `system-tray` crate). The bar runs the
StatusNotifierWatcher when no one else does, and draws the menus itself. Start the bar before
tray apps: many only look for a watcher at startup. Apps on the old X11 tray need `snixembed`.

The first thing on the bar is ♣, which opens the system menu: About this computer, System
settings…, Force Quit… (the activity monitor), Sleep, Restart…, Hibernate, Shut Down…, Lock Screen
and Log Out. Restart, Shut Down and Log Out act on a second click of the row. ♣ is not part of
the layout: it cannot be hidden or moved.

The menus have the corners and shadow saved on `system-settings`' Windows page (8 px and a 20 px
shadow until something is saved) and no border; a menu's top meets the bar. An open menu has the keyboard: Escape or a click elsewhere closes it.

Right-click an empty part of the bar for its menu: Rearrange, and Settings…, which opens
`system-settings` on its Status bar page, where the items are shown and hidden. In rearrange mode
the items of both sides jiggle and can be dragged to a new place. An item stays on its side,
swapping places with its neighbours, until it is dragged past the middle of the bar; from there it
belongs to the other side. Escape (or Done in the menu) ends the mode. While it is on, no window
has the focus, so the window title shows as "Window title". Each side's order and the hidden items
are kept in `$XDG_CONFIG_HOME/statusbar/layout.json` (`~/.config/statusbar/layout.json`), which
the bar reads again whenever it changes.

The bar listens on `$XDG_RUNTIME_DIR/statusbar-<WAYLAND_DISPLAY>.sock` (`src/control.rs`). A
line `highlight <item id>` lights that item's background, `highlight` or the end of the
connection puts it out. `system-settings` sends it for the item under the pointer in its list.
Try it by hand: `socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/statusbar-$WAYLAND_DISPLAY.sock`, then
type `highlight clock`. Where `WAYLAND_DISPLAY` is a full path, as on the headless sway, each `/` in
it is `_` in the file name.

## App menu

The `App menu` item shows the focused window's own menu (File, Edit, View…) after the title, for
Qt 6 and Chromium windows on Wayland and for X11 apps that register one. It needs the `appmenu`
field in sway's IPC, which Matt's swayfx fork has. GTK apps are not covered. Under a sway without
the fork's menu protocol (`org_kde_kwin_appmenu_manager`) the item shows nothing, and apps keep
their own menubars.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-menu-dark.png"><img alt="The bar with a Qt window's menu titles after the window title, and its View menu open: a ticked entry and shortcuts at the right" src="docs/screenshots/app-menu-light.png"></picture>

While the item is shown under the fork, the bar owns `com.canonical.AppMenu.Registrar` on the
session bus, and an app that finds it owned leaves its menubar out of its window. Apps decide once,
at their start: hiding the item gives apps started afterwards their own menubar back, and an app
started while the item was hidden keeps its own menubar until it is restarted. An app started while
the item was shown has no menu anywhere once it is hidden, until the app is restarted or the item is
shown again.

With the menubar in the bar, Alt+F no longer opens a menu: the bar's menu is pointer only. A
dialog shows no menu. A submenu opens in place on a click, and a long menu scrolls with the wheel.

The menus X11 apps register are kept in `$XDG_RUNTIME_DIR/statusbar-appmenu-<WAYLAND_DISPLAY>`
(each `/` is `_` here too), one file for each bar, so a restart of the bar keeps them.

Electron apps keep their menubar in the window: `rustop-session` sets
`ELECTRON_FORCE_WINDOW_MENU_BAR=1`, because Electron does not say which window a menu belongs to
(electron/electron issue 34335). The line goes when Electron sends the address per window (pull
request 54629). Sway hands the variable to systemd and the bus, where it stays until the user
manager stops, so another session started under the same manager may still have it. All it does
anywhere is make Electron apps draw their own menubar.
Under a sway you start yourself that has the menu protocol (the fork), set
`ELECTRON_FORCE_WINDOW_MENU_BAR=1` in its environment, or Electron apps lose their menubar and
the bar shows none.

## Brightness

The brightness item shows the monitor's backlight over DDC/CI (`ddcutil`), or `--` when the
monitor does not answer; it never hides, because a click on it opens `~/widgets/rustop/brightness-panel`
(backlight slider and night light). Scroll steps ±5 %. The panel writes DDC too, so the bar
reads the monitor again when the panel closes and before a scroll step while it is open.

## Mouse

The mouse item opens `~/widgets/rustop/maccel-panel` (the maccel acceleration driver's mode, curve and
sliders). It shows nothing of its own and is always there; on a machine without
maccel, hide it on the Status bar page of `system-settings`.

## Messages

The messages item opens `~/widgets/rustop/blueferry-panel` (the iPhone's conversations through the
BlueFerry daemon). It shows nothing of its own and is always there; on a machine without
BlueFerry, hide it on the Status bar page of `system-settings`.

## Signal

The Signal item opens `~/widgets/rustop/signal-panel` (Signal conversations through `signal-cli`).
It shows nothing of its own, no unread count included, and is always there; on a machine
without signal-cli, hide it on the Status bar page of `system-settings`.

## Theme

The theme item opens `~/widgets/rustop/theme-panel` (the colour-scheme picker). It shows nothing
of its own and is always there.

## Night light and fullscreen

The night light is sunsetr, controlled from the brightness panel. When the panel's "Off while an
app is fullscreen" box is ticked, the bar switches sunsetr to its neutral `day` preset while a
window on a visible workspace is fullscreen, and back when none is (`src/nightlight.rs`). Two
files under `$XDG_STATE_HOME/brightness-panel/` connect bar and panel: `pause-fullscreen` exists
while the box is ticked (the panel writes it), and `paused` holds the preset to return to while
the bar holds the light off. `paused` outlives a reboot, so a crash mid-game is undone when the
bar next starts. A mode picked by hand during a pause stands.

The bar does nothing here unless sunsetr's event socket answers, and nothing at all under a
headless sway (`WLR_BACKENDS=headless`): the VNC desktop shares the runtime dir with the live
one, and its windows must not change the live screen.

## Build and install

    cargo install --path . --root ~/.local

The [App menu](#app-menu) item needs the swayfx fork with the `appmenu` IPC field: install it
first, and log in again. Under a sway without it the item shows nothing and takes no menubar away.

## sway

    exec sh -c 'systemctl --user start themed.service; until /home/matt/.local/bin/statusbar; do sleep 2; done'

The first command makes the bar wait (5 s at most) for the [theme daemon](../themed/README.md),
so it starts in the right colours; the bar starts even if that fails.

sway's PATH doesn't include `~/.local/bin`, so use the absolute path. The loop restarts
the bar 2 s after it crashes or fails (non-zero exit). It ends on exit 0: sway went away,
or another instance already holds the lock.

## Test hooks

- `STATUSBAR_DEBUG_FRAMES=1` prints `frame N` for every drawn frame.
- `STATUSBAR_TICK_MS=N` checks the clock every N ms, instead of at each minute and at least every 5 s.
- `STATUSBAR_LAYOUT=FILE` keeps the layout in FILE instead of `layout.json` in the config folder.
