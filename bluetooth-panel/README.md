# bluetooth-panel

A small Bluetooth popup for the sway desktop (Rust + eframe, colours from the [shared theme](../README.md#themes)). It
switches Bluetooth on and off (the rfkill block) and says whether the adapter came
up, or why not. Design: `docs/superpowers/specs/2026-12-10-bluetooth-panel-design.md`;
the AirDrop readiness line it describes moved to `~/widgets/rustop/airdrop-panel`.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/bluetooth-panel-dark.png"><img alt="The Bluetooth panel" src="docs/screenshots/bluetooth-panel-light.png"></picture>

## Opening it

Clicking the Bluetooth icon in the statusbar runs `~/.local/bin/bluetooth-panel-toggle`,
which closes the popup if it is open and launches it otherwise. A sway `for_window` rule
for app id `me.olenik.bluetooth-panel` makes it a floating, sticky 380x128 window; the
statusbar moves it under the icon. Esc closes it, and so does clicking elsewhere when
sway focuses on click. Only one instance runs (lock in `$XDG_RUNTIME_DIR`).

It needs `bluetooth.service` running (`sudo systemctl enable --now bluetooth`, once);
the panel says so if it isn't. If Bluetooth is unblocked but the adapter is off, a **Power on**
button turns it on. On/off needs no password: `/dev/rfkill` is writable from
the user's session.

## Build and install

```sh
make install        # the program and its toggle script, into ~/.local/bin
```

## Tests

```sh
cargo test                  # unit tests, fixtures recorded from this machine
cargo test -- --ignored     # compares a live snapshot with rfkill and bluetoothctl
```
