# notifications — design

Date: 2026-12-10. Matt asked for it and said "just dive in", so the calls below are mine
unless marked as his.

## Intent

Replace mako with my own notification daemon. It implements the freedesktop Desktop
Notifications spec (v1.3), shows bubbles in the top right, and has a panel listing recent
notifications that opens from a new item at the far right of the statusbar, past the power
icon. Sway starts it at login. (Matt's asks.)

## Goals

- A complete server for spec 1.3: `Notify`, `CloseNotification`, `GetCapabilities`,
  `GetServerInformation`; the `NotificationClosed`, `ActionInvoked` and `ActivationToken`
  signals; replaces_id, expire_timeout, urgency, actions, images.
- Bubbles that never take focus and don't show up as windows (layer-shell).
- A panel that looks and acts like the other widgets: Catppuccin Mocha, Meslo, toggled by
  clicking the bar item; Escape or a click anywhere else closes it (Matt, 2026-12-10).
- Idle at 0 % CPU. Nothing redraws unless a notification arrives, expires or is clicked.

## Non-goals

- Sounds, per-app rules, a config file, grouping, history saved across restarts, inline
  reply, rendering bold/italic (the body markup is parsed and drawn as plain text),
  multiple monitors.

## Anti-goals

- Losing a notification. If the daemon isn't running, or is restarting, D-Bus must start
  it, not mako or plasma.
- Stealing keyboard focus from whatever Matt is typing in.

## Approaches

1. **One process: zbus server plus egui on layer-shell surfaces, using the statusbar's
   glue** (chosen). Bubbles and panel share one store, so the panel needs no IPC. Layer
   surfaces are how mako does it: no focus, never in Alt+Tab or the scratchpad.
2. **eframe windows that sway rules place.** This is the standard widget stack, but each
   bubble would be a real window. It could take focus, show up in window lists, and
   flicker when sway places it.
3. **Daemon draws the bubbles; a separate eframe panel talks to it over D-Bus.** The panel
   would be a sway window like fantical, but the notification list, dismissing and
   actions would all have to go over IPC. That is more code for the same result.

## Decided

- **Stack:** Rust 2024, egui + egui_glow 0.38, smithay-client-toolkit 0.21.1, khronos-egl,
  wayland-egl (same versions as the statusbar, which this copies its Wayland/GL glue from);
  `zbus` 5 for D-Bus; `resvg` to load icons (same code as the statusbar's `icons.rs`);
  `libc` for flock and local time.
- **D-Bus:** the bus name is `org.freedesktop.Notifications`, the path
  `/org/freedesktop/Notifications`. Capabilities are `actions`, `body`, `body-markup`
  (parsed, shown as plain text), `icon-static` and `persistence`. The server reports
  itself as `notifications`, vendor `olenik`, spec `1.3`. It also offers its own
  interface `me.olenik.Notifications` on the same path: `TogglePanel()`, `ToggleDnd()`,
  `GetState() -> (u count, b dnd)` and the signal `StateChanged(u, b)`, which the bar
  listens to.
- **Persistence:** a timed-out bubble disappears, but the notification stays in the panel
  until it is dismissed (no signal is sent when only the bubble times out). Notifications
  with the `transient` hint are removed when their bubble times out, with
  `NotificationClosed(1)`. The list keeps at most 100; when it is full, the oldest is
  dropped with reason 4.
- **Timeouts:** with `-1`, low urgency lasts 4 s and normal 8 s. Critical never times out,
  and neither does `0`. A value over 0 is used as given. Hovering a bubble holds it.
- **Clicks:** left-clicking a bubble or card runs its `default` action if it has one, then
  removes the notification (unless it has the `resident` hint). Otherwise a left click
  hides the bubble, and the notification stays in the panel. Right-clicking dismisses it
  (reason 2). Other actions are buttons. Before `ActionInvoked`, the daemon requests an
  xdg-activation token for the click and sends it in `ActivationToken`, so the app can
  bring its window forward.
- **Do not disturb:** no bubbles except critical ones; everything still goes into the
  panel. Turn it on or off by right-clicking the bar item or from the panel header.
- **Surfaces:** a single layer surface, namespace `notifications`, layer Top, anchored at
  the top right with a 10 px right margin, 400 px wide. It sits just under the bar, the
  same as the other popups. It exists only while there is something to show. In bubble
  mode it is sized to the stack (at most 5 bubbles, newest on top), its input region
  covers only the bubbles, and it never takes the keyboard. In panel mode it is
  recreated with exclusive keyboard focus (for Escape), up to 900 px tall, and scrolls.
  Opening the panel hides the bubbles.
- **Click-off:** under the panel sits a transparent backdrop layer surface covering the
  screen below the bar (one 1×1 pixel stretched with `wp_viewporter`). A press on it closes
  the panel, and that click doesn't reach the window under it. The bar stays clickable. Keyboard
  focus loss (the other popups' rule) doesn't work here: sway drops an on-demand layer
  surface's focus as soon as it resizes, about 1 ms after opening.
- **Bar:** an item at the far right, after power: `󰂚 N` in the accent colour when there
  are notifications, `󰂜` dimmed when there are none, `󰂛` dimmed when do-not-disturb is
  on. Left click runs `notifications-toggle`, right click runs `notifications-toggle
  dnd`. A tokio/zbus worker gets the state with `GetState` and listens for
  `StateChanged`.
- **Wiring:** in the sway config, `exec mako` becomes the same restart loop the
  statusbar uses. A D-Bus service file in `~/.local/share/dbus-1/services/` takes
  priority over mako's and plasma's, so D-Bus activation starts this daemon instead.
  Then kill mako.

## Left to the builder

The module layout, the exact sizes and colours inside a bubble, and the time format: `%H:%M`
today, `%b %d %H:%M` before today.
