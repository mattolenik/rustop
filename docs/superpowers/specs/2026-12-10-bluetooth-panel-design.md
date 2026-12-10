# bluetooth-panel — Design

Date: 2026-12-10
Status: draft

## Intent

A Bluetooth popup for Matt's sway desktop, opened from a new Bluetooth icon in his
statusbar (`~/widgets/statusbar`). It is built like `~/widgets/wifi-panel` and follows
the `sway-widget` skill.

**Why now:** AirDrop through **owly** (`/usr/bin/owly`, owly 0.5.0, installed
2026-12-10). The files go over Wi-Fi (AWDL). Bluetooth only carries the BLE advert
that `owly send` uses to wake an Apple receiver, which owly registers through BlueZ's
D-Bus API (`org.bluez.LEAdvertisingManager1`). Its error when that fails is "no
Bluetooth adapter with LE advertising". Today Bluetooth on this machine can't do
that: `bluetooth.service` is disabled and inactive, and the adapter (Intel AC 9260,
`hci0`, USB `8087:0025`) is rfkill soft-blocked. The panel's job is to turn Bluetooth
on before an AirDrop, show that it's ready, and turn it off afterwards, all in one
click.

Scope chosen by Matt: **power only** (option 1), as a **popup plus a bar icon**
(approach A).

## Goals

- A bar icon that shows whether Bluetooth is on. Clicking it toggles the panel.
- In the panel: an on/off switch, the adapter's name, and one status line that says
  whether owly can use Bluetooth. If it can't, the line says why and what to do.
- Close the panel with Escape or a second click on the icon. Do not close it on
  focus loss.

## Non-goals (now)

- Device list, pairing, connect/disconnect, details card (see Future).
- Starting or enabling `bluetooth.service`. That needs root. Matt runs
  `sudo systemctl enable --now bluetooth` once. The panel only tells him to.
- Running owly or AirDrop from the panel.
- Several adapters. Use the first one (`hci0`) and the first rfkill entry whose
  `type` is `bluetooth`.
- A sway keybinding.
- Notifications.

## Anti-goals

- **Saying "Ready" when owly would fail.** The status line is what promises
  readiness. The switch and the bar icon show only the rfkill block (my call, so the
  bar never needs to run `bluetoothctl`). They must never show on while Bluetooth is
  blocked.
- **Freezing the window** while `bluetoothctl` runs. It can hang for a long time when
  the service is down.
- **Asking for a password.** Nothing here needs root. If an action would need root,
  the panel doesn't take it.
- **Burning CPU while idle**, in the panel or the bar.

## Constraints

- Everything in the `sway-widget` skill applies. Follow volume-panel, the newest
  widget: `eframe = { version = "0.38", default-features = false, features = ["glow",
  "accesskit", "wayland", "default_fonts"] }`, plus `libc` for the lock. No other crates.
  Catppuccin Mocha and MesloLGM Nerd Font. Single instance via `flock` on
  `$XDG_RUNTIME_DIR/bluetooth-panel.lock`. App id `me.olenik.bluetooth-panel`, title
  "Bluetooth". One worker thread for all commands. First frame immediately. Font atlas
  capped at 2048. Text cursor blink off.
- Tools already installed: bluez 5.88 and bluez-utils (`bluetoothctl`), util-linux
  `rfkill`. `/dev/rfkill` grants Matt's session write access through an ACL, so
  `rfkill block|unblock bluetooth` works without a password. Verify this during the
  build.
- `/etc/bluetooth/main.conf` keeps BlueZ's default `AutoEnable=true`.
- systemd-rfkill saves the block state across reboots, so whatever the switch last
  set survives a reboot.
- Statusbar opens popups with `actions::popup(name, args, center, right)`, which
  runs `~/.local/bin/<name>-toggle` and moves the window it opens under the clicked
  item.
- **Fixtures need the service running.** `bluetoothctl show` output can only be
  recorded after Matt enables `bluetooth.service`. The builder asks him to run
  `sudo systemctl enable --now bluetooth` before writing the parser. Fixtures come
  from real output, not from examples in this document.

## Approaches considered

Matt picked **A**.

- **A. A popup panel plus a bar icon.** A new widget like wifi-panel, and a
  statusbar item that shows the state and opens the panel. It has room to explain
  failures, and it's where the future device list will live.
- **B. A bar icon only.** Clicking the icon toggles Bluetooth directly, with no new
  app. Least code, but nowhere to say why Bluetooth isn't usable, and the device work
  would build the panel anyway.

Data layer (my call, Matt didn't object). Use rfkill as the switch and read status
with `rfkill` + `bluetoothctl show`, refreshed on open, after an action and on
refocus. Rejected:
- a live monitor (`bluetoothctl` or `dbus-monitor` running while the panel is open):
  nothing in a power-only panel changes by itself often enough to need it;
- talking to BlueZ over D-Bus with `zbus`: a large dependency for two reads.

## The design

### On/off

- **On** = `rfkill unblock bluetooth`. With `AutoEnable=true`, BlueZ powers the
  adapter when the block lifts. The builder checks on the real machine that it
  actually does. If it doesn't, follow with `bluetoothctl power on`.
- **Off** = `rfkill block bluetooth`. This also stops any owly advert.
- The rfkill block is the single source of truth for the switch. The panel never
  only runs `bluetoothctl power off`, which would leave a third state that the bar
  can't see.

### Status (pure function, tested)

The worker gathers:
- `soft` and `hard` from `/sys/class/rfkill/rfkill*/` where `type` is `bluetooth`
  (the index changes between boots, so search for it);
- whether BlueZ is running and the adapter's state from `bluetoothctl show`: name,
  `Powered`, and whether LE advertising is supported (for example a non-zero
  `SupportedInstances` under "Advertising Features"). The builder confirms the exact
  fields from real output. Run it with a timeout (about 3 s) and C-locale messages,
  as wifi-panel does for nmcli.

Map that, in order, to one status line:

| Condition | Switch | Line |
|---|---|---|
| no Bluetooth rfkill entry | hidden | "No Bluetooth adapter" (red) |
| hard-blocked | off, disabled | "Blocked by a hardware switch" |
| soft-blocked | off | "Off" (dim) |
| BlueZ not running | on | "Bluetooth service isn't running: `sudo systemctl enable --now bluetooth`" (yellow) |
| not powered | on | "Turning on…" while within ~3 s of an unblock, otherwise "Adapter is off" with a "Power on" button (`bluetoothctl power on`) |
| no LE advertising | on | "This adapter can't advertise; AirDrop sends won't wake receivers" (yellow) |
| otherwise | on | "● Ready for AirDrop" (green) |

### Panel

Floating popup, about 380×140, the same look as wifi-panel's header:

```
 Bluetooth                      [ on ]
 Intel AC 9260 · hci0
 ● Ready for AirDrop
```

- Line 2 shows the adapter name from `bluetoothctl show` (`Alias`, or `Name`), plus
  `hci0`. Leave it blank when BlueZ isn't running.
- Escape closes the window (no deeper levels yet).
- On open: first frame immediately with "Loading…", then the worker's first
  snapshot. After a toggle: refresh at once, then again about 1 s and 3 s later so
  "Turning on…" settles into the final state without a monitor. On refocus: refresh,
  rate-limited to once every 10 s.
- Command errors (rfkill exit status, stderr) go on the status line in red. The
  switch shows the state that was read, never the state that was asked for.
- No repaint timer while idle.

### Bar item (statusbar repo)

- New `Update::Bluetooth(Bt)` with `Bt::{Hidden, Off, On}`. It comes from reading
  `/sys/class/rfkill/*/{type,soft,hard}` inside statusbar's existing 5-second net
  worker loop (`src/net.rs` `spawn_worker`). That's a file read, with no new
  thread and no subprocess. **On** means not blocked. The bar does not check BlueZ
  or the power state; the panel does.
- Drawn next to the network item: `󰂯` in TEXT when on, `󰂲` in DIM when off, nothing
  when there's no adapter. A click runs `actions::bluetooth_panel(center, right)` =
  `popup("bluetooth-panel", &[], center, right)`.
- After the panel toggles, the bar catches up within 5 s. Acceptable for now.
  shortcut: the bar polls rfkill every 5 s; read `rfkill event` instead if the lag
  bothers Matt.

### Sway wiring

- `for_window [app_id="me.olenik.bluetooth-panel"] floating enable, sticky enable,
  resize set 380 140` in `~/.dotfiles/config/sway/config`, next to the other
  `me.olenik.*` rules. Statusbar does the positioning. The builder checks whether the
  other rules' `move position` is still needed now that statusbar moves popups, and
  copies whatever wifi-panel's rule does.
- `scripts/bluetooth-panel-toggle` from the skill's `toggle-popup.sh` (open → kill,
  else launch), installed to `~/.local/bin`.
- Installing the rebuilt statusbar and restarting Matt's live bar: ask him at that
  step (my call). Until then, test only on the headless sway.
- Document the bar item and window rule in `~/.dotfiles/docs/linux-desktop/README.md`.
  Don't commit dotfiles unless Matt asks.

### Testing

- Unit tests: the status table above as a pure function; parsing `bluetoothctl show`
  (real fixture, plus a "service not running" fixture); finding the rfkill entry in a
  fake sysfs directory.
- Statusbar: a test for `bluetooth_panel` in `actions.rs` like the existing ones,
  and for the sysfs read.
- An `#[ignore]` live test that compares the parsed snapshot with `rfkill list` and
  `bluetoothctl show`.
- `cargo clippy --all-targets` clean, release build, brief launch with time to first
  frame, idle CPU check. Check the window on the headless sway
  (`~/widgets/statusbar/scripts/headless`).
- Hand-off checklist for Matt: the real end-to-end check is `owly send --url
  https://example.com` to his phone with the panel showing Ready, then switched off
  (expect the BLE wake to fail or be skipped).

## Future (from Matt, not now)

Headphones, headsets, keyboard, mouse. What each will need:
- **Device list** of paired and nearby devices, with connect/disconnect and a
  details card. Battery % is shown by `bluetoothctl info` when the device reports it.
  This is wifi-panel's list/details shape again, and probably the point to add a
  live monitor (`bluetoothctl` events) so connects show progress.
- **Pairing** (keyboard, mouse): scan, pair, trust. A keyboard asks for a passkey to
  be typed on it, so the panel has to register a BlueZ pairing agent and show the
  passkey. With `bluetoothctl` that means an interactive session the worker drives,
  or D-Bus.
- **Headphones / headset:** audio goes through PipeWire/WirePlumber. Choosing between
  A2DP (quality, no mic) and HFP/HSP (mic) is a card profile (`wpctl` / `pactl
  set-card-profile`). Decide whether that belongs here or in volume-panel, which
  already owns outputs.
- The bar icon could then show a connected device (and its battery).

## Left to the builder

- Exact window height, wording of status lines, and colours within the theme.
- Which `bluetoothctl show` field proves LE advertising support (from real output).
- Whether `bluetoothctl power on` is needed after an unblock (test on the machine).
- The refresh schedule after a toggle, if 1 s / 3 s doesn't settle it.
