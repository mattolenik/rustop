# notifications

Matt's notification daemon for sway (replaced mako). It implements the freedesktop
[Desktop Notifications spec](https://specifications.freedesktop.org/notification/latest-single/)
1.3: bubbles at the top right, and a panel of recent notifications opened from the bell at
the statusbar's far right. Rust + egui on a wlr-layer-shell surface (glue from
`~/widgets/rustop/statusbar`), zbus for D-Bus. Design: `docs/superpowers/specs/2026-12-10-notifications-design.md`.

## Install

```sh
cargo install --path . --root ~/.local
install -m755 scripts/notifications-toggle ~/.local/bin/
install -Dm644 assets/org.freedesktop.Notifications.service ~/.local/share/dbus-1/services/org.freedesktop.Notifications.service
```

sway starts it at login (`exec sh -c 'until /home/matt/.local/bin/notifications; do sleep 2; done'`
in `~/.dotfiles/config/sway/config`), and D-Bus starts it on demand through the service file.
The bar item lives in `~/widgets/rustop/statusbar` (`src/notif.rs`).

## Control

- `notifications-toggle`: panel on/off. `notifications-toggle dnd`: do not disturb on/off.
- Interface `me.olenik.Notifications` on `/org/freedesktop/Notifications`: `TogglePanel`,
  `ToggleDnd`, `GetState() -> (u count, b dnd)`, signal `StateChanged(u, b)`.

## Testing

`cargo test`. `examples/key.rs` is a virtual keyboard for the headless sway, which has no
input devices: `cargo build --release --example key`, then `target/release/examples/key 800 300`
holds a keyboard for 800 ms and presses Escape at 300 ms. Off screen: the statusbar's `scripts/headless` sway, with a private
`dbus-daemon` (`DBUS_SESSION_BUS_ADDRESS`) so the test daemon doesn't compete for the live
session's bus name; see `~/widgets/rustop/statusbar/AGENTS.md`.
