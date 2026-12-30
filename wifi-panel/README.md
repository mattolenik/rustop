# wifi-panel

A small Wi-Fi popup for the sway desktop (Rust + eframe, colours from the [shared theme](../README.md#themes)).
Lists networks, joins them (saved or new, with password), shows details, disconnects,
forgets, toggles the radio and rescans. It talks to NetworkManager through `nmcli`.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/wifi-panel-dark.png"><img alt="The Wi-Fi panel" src="docs/screenshots/wifi-panel-light.png"></picture>

## Opening it

Clicking the network item in the [statusbar](../statusbar/README.md) runs `~/.local/bin/wifi-panel-toggle`, which closes the
popup (`swaymsg kill`, a graceful close) if it is open and launches it otherwise. A sway
`for_window` rule for app id `me.olenik.wifi-panel` makes it a floating, sticky 380x392
window under the bar. Only one instance runs (lock in `$XDG_RUNTIME_DIR`).

Escape closes it (after going back one level). So does clicking another window, if sway
has `focus_follows_mouse no` (otherwise the pointer merely passing over a window would
close it), except while it is asking for a password, so you can go and copy one.

## Build and install

```sh
make install        # the program and its toggle script, into ~/.local/bin
```

## Tests

```sh
cargo test                      # unit tests, no network access needed
cargo test -- --ignored         # live tests against the real NetworkManager
```

The ignored tests are safe to run: `psk_roundtrip_tricky` creates and deletes only
profiles named `wifi-panel-test-*` and never touches saved networks.
