# notifications

Matt's notification daemon for sway. It implements the freedesktop
[Desktop Notifications spec](https://specifications.freedesktop.org/notification/latest-single/)
1.3: bubbles at the top right, and a panel of recent notifications opened from the bell at
the statusbar's far right. Rust + egui on a wlr-layer-shell surface (glue from
`~/widgets/rustop/statusbar`), zbus for D-Bus. Design: `docs/superpowers/specs/2026-12-10-notifications-design.md`.

| Bubbles | Panel |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/bubbles-dark.png"><img alt="Four notification bubbles" src="docs/screenshots/bubbles-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/panel-dark.png"><img alt="The panel with four entries" src="docs/screenshots/panel-light.png"></picture> |

## Install

```sh
make install        # the program and its toggle script, into ~/.local/bin
install -Dm644 assets/org.freedesktop.Notifications.service ~/.local/share/dbus-1/services/org.freedesktop.Notifications.service
```

sway starts it at login (the line is under
[Sway setup](../README.md#sway-setup); not on a headless sway), and D-Bus starts it on demand through the service file.
The bar item lives in `~/widgets/rustop/statusbar` (`src/notif.rs`).

## Behaviour

- A bubble stays 4 s (low urgency) or 8 s (normal), or as long as its sender asks; critical ones
  stay until clicked. One under the pointer waits, then goes 2 s after the pointer leaves. At most
  five show at once, the newest on top.
- Left click runs the notification's default action, or else hides the bubble. Right click
  dismisses it. Other actions are buttons.
- The panel keeps the last 100, in memory only. A transient notification goes when its bubble
  does. While the panel is open no bubbles show. Escape or a click elsewhere closes it.
- Do not disturb hides all bubbles but critical ones, and is off again after a restart.

## Control

- `notifications-toggle`: panel on/off. `notifications-toggle dnd`: do not disturb on/off.
- Interface `me.olenik.Notifications` on `/org/freedesktop/Notifications`: `TogglePanel`,
  `ToggleDnd`, `GetState() -> (u count, b dnd)`, signal `StateChanged(u, b)`.

## Testing

`cargo test`. `examples/keyboard.rs` is a virtual keyboard for the headless sway, which has no
input devices: `cargo build --release --example keyboard`, then `../target/release/examples/keyboard 800 300`
holds a keyboard for 800 ms and presses Escape at 300 ms. Off screen: the statusbar's `scripts/headless` sway, with a private
`dbus-daemon` (`DBUS_SESSION_BUS_ADDRESS`) so the test daemon doesn't compete for the live
session's bus name; see `~/widgets/rustop/statusbar/AGENTS.md`.
