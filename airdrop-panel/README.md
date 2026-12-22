# airdrop-panel

A small AirDrop popup for the sway desktop (Rust + eframe, colours from the [shared theme](../README.md#themes)), split
out of `~/widgets/rustop/bluetooth-panel`. It says whether owly can use Bluetooth for
AirDrop, or why not and what to do: owly's `send` wakes Apple receivers with a BLE
advert through BlueZ, so Bluetooth has to be unblocked, `bluetooth.service` running,
and the adapter powered and able to advertise (LE advertising instances in
`bluetoothctl show`). The files themselves go over Wi-Fi (AWDL), which this panel
doesn't check; `owly doctor` does.

It only reads. Switching Bluetooth on and off is bluetooth-panel's job.

## Opening it

Clicking the AirDrop icon in the statusbar (left of the Bluetooth icon) runs
`~/.local/bin/airdrop-panel-toggle`, which closes the popup if it is open and launches
it otherwise; the statusbar moves it under the icon. The sway rule that makes it a
floating, sticky 380x98 window:

```
for_window [app_id="me.olenik.airdrop-panel"] floating enable, sticky enable, resize set 380 98, move position 3852 0
```

Esc closes it, and so does clicking elsewhere when sway focuses on click. Only one
instance runs (lock in `$XDG_RUNTIME_DIR`). The status is read on open and again when
the window regains focus (at most every 10 s).

## Build and install

```sh
cargo install --path . --root ~/.local
install -m755 scripts/airdrop-panel-toggle ~/.local/bin/
```

## Tests

```sh
cargo test                  # unit tests, fixtures recorded on this machine
cargo test -- --ignored     # compares a live snapshot with rfkill and bluetoothctl
```
