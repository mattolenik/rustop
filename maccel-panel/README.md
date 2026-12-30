# maccel-panel

A small popup for tuning the [maccel](https://github.com/Gnarus-G/maccel) mouse acceleration
driver on sway: pick the mode, drag the sliders, and watch the sensitivity curve change. Rust and
egui, colours from the [shared theme](../README.md#themes), one instance at a time, no CPU use while it sits open.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/synchronous-dark.png"><img alt="The panel in Synchronous mode" src="docs/screenshots/synchronous-light.png"></picture>

## What it does

- **Mode**: Linear, Natural, Synchronous or Off (maccel's `no-accel`).
- **Sliders**: one per parameter of the chosen mode, then the four every mode shares
  (sensitivity, Y/X ratio, mouse DPI, rotation). A change applies as you drag. A number typed
  into the field at the right applies on Enter.
- **Graph**: sensitivity (output speed over input speed) against hand speed in counts/ms, after
  the driver has scaled the mouse to 1000 DPI. The right edge, 64 counts/ms, is a quick swipe.
- **Revert**: puts back the values from when the panel opened.
- **Closing**: Escape leaves a number field first, then closes the panel. With sway's
  `focus_follows_mouse no`, clicking off the panel closes it too.

Opening the panel changes nothing. Values outside a slider's range (set with the `maccel` CLI)
are shown as they are and left alone until you move that slider.

| Linear | Natural |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/linear-dark.png"><img alt="Linear mode with an offset and an output cap" src="docs/screenshots/linear-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/natural-dark.png"><img alt="Natural mode" src="docs/screenshots/natural-light.png"></picture> |

With a Y/X ratio other than 1, the graph draws both axes: X in blue, Y in green.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/yx-ratio-dark.png"><img alt="Synchronous mode with a Y/X ratio of 0.7" src="docs/screenshots/yx-ratio-light.png"></picture>

## The graph shows what the driver does

The driver computes in 32.32 fixed point, and for many settings that departs from the textbook
curves. In Synchronous mode with Smooth away from 0.5, it loses precision near the sync speed and
can fall back to a sensitivity of 1 further out. Below, with Gamma 0.5 and Smooth 0.1, the curve
drops to 1 × the sensitivity multiplier above about 47 counts/ms:

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/driver-fixed-point-dark.png"><img alt="Synchronous mode with Smooth 0.1: the curve steps and then drops" src="docs/screenshots/driver-fixed-point-light.png"></picture>

So the graph is drawn with a port of the driver's own arithmetic (`src/curve.rs`), not with
floating-point formulas. A test builds the driver's C code and compares every value as an
integer; see Development.

## How it talks to the driver

- **Reads** `/sys/module/maccel/parameters` directly: when it opens, after every change, and
  when the window regains focus.
- **Writes** through the `maccel` CLI (`maccel set mode …`, `maccel set param …`). The CLI checks
  the value and saves it under `/var/opt/maccel/resets`, so it survives a reboot.
- A failed write shows the CLI's message in red under the sliders, and the sliders return to what
  the driver holds.
- Sensitivity cannot go below 0.05 and Y/X ratio not below 0.1 from the sliders: the driver
  accepts 0, which leaves a pointer that cannot move.

## Requirements

- The maccel kernel module loaded, the `maccel` CLI on `PATH`, and your user in the `maccel`
  group (the CLI's own requirement for writing).
- sway, plus `swaymsg` and `jq` for the toggle script.
- MesloLGM Nerd Font at `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf` for the mouse glyph;
  without it egui's default font is used.

## Install

```sh
make install        # the program and its toggle script, into ~/.local/bin
```

`maccel-panel-toggle` closes the panel if it is open and starts it otherwise. Bind it to a key or
to a bar item. In the sway config (the key is only an example):

```
for_window [app_id="me.olenik.maccel-panel"] floating enable, sticky enable, move position 4368 0
bindsym $mod+m exec ~/.local/bin/maccel-panel-toggle
```

The position is for a single 5120×1440 output; the window sets its own size (380 px wide, as tall
as its content). [statusbar](../statusbar/README.md) opens the panel from its
mouse item and moves it under the icon.

## Development

```sh
cargo test                 # unit tests; nothing touches the real driver
cargo test -- --ignored    # two checks against the installed driver, see below
cargo clippy --all-targets
```

The ignored tests are run by hand:

- `matches_the_driver` compiles `dev/sens.c` against the driver source in
  `/usr/src/maccel-0.5.9` (set `MACCEL_DRIVER_SRC` for another path) and compares the port in
  `src/curve.rs` with it over about 880 parameter sets. Run it after a driver update.
- `reads_what_the_cli_reads` compares the sysfs decoding with `maccel get param`. It only reads.

To run the panel without touching the real mouse, use the stub CLI. It writes the driver's file
format into a directory of your choice, and `MACCEL_PARAMS` makes the panel read from there:

```sh
export MACCEL_PARAMS=/tmp/maccel-params PATH=$PWD/dev/stubs:$PATH
maccel seed                # the stub's own command: fill the directory with a Synchronous setup
cargo run --release
```

`STUB_LOG=<file>` records every call the panel makes; `STUB_FAIL=1` makes each call fail.
`MACCEL_PANEL_TIMING=1` prints a line at the first frame.

| File | What it holds |
|---|---|
| `src/maccel.rs` | Modes, parameters and their slider ranges, reading sysfs, the CLI calls |
| `src/curve.rs` | The driver's fixed-point arithmetic and curves |
| `src/worker.rs` | The thread that runs `maccel` and reports back |
| `src/ui.rs` | The window |
| `rustop-common` (`Focus`, `single_instance`) | Shared with the other widgets: close on click-away, single instance |

## Limits

- The sysfs decoding assumes the 64-bit driver (32 fraction bits).
- The curve port follows maccel 0.5.9. A driver release that changes the arithmetic needs the
  port updated; `matches_the_driver` says when.
- No marker for the current hand speed, and no presets.
