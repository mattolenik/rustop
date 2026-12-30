# theme-panel

A small popup for the sway desktop (Rust + eframe, colours from the
[shared theme](../README.md#themes)) that picks that theme's light scheme, dark scheme and mode,
and switches through [themed](../themed/README.md).

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/theme-panel-dark.png"><img alt="The theme picker: a Light, Dark and Auto switch, an Other apps follow box, not ticked, then the list of themes with their colour strips, opened at the theme in use" src="docs/screenshots/theme-panel-light.png"></picture>

The switch at the top is the mode. The themes below are in three groups, each sorted by name:
"Themes" (a light and a dark scheme), "Light" (light only) and "Dark" (dark only). An empty
group is not shown. The list scrolls, and opens at the theme in use.

Below the mode switch, **Other apps follow** makes Qt/KDE and GTK apps and the Herdr desktop app
[take on the scheme](../README.md#other-apps-follow). When it is on, lines under it say which parts cannot run on this
machine. It is not shown until `themed` has said that it knows the switch.

A tick beside a theme means it supplies both picks (a single-scheme theme: that it is picked), a
dash that it supplies one of the two. The outlined strip is the picked one.

## Opening it

`theme-panel-toggle` closes the popup if it is open and launches it otherwise. The bar's theme
item runs it and moves the popup under the icon; you can bind it to a key as well. In the sway
config (the key is only a suggestion; the window rule is needed either way):

```
bindsym $mod+t exec ~/.local/bin/theme-panel-toggle
for_window [app_id="me.olenik.theme-panel"] floating enable, sticky enable, resize set 400 643, move position 4710 0
```

The position is for a single 5120x1440 output.

- A click on a row, or Space on the highlighted one, sets both picks from that theme (a
  single-scheme theme sets its one pick).
- A click on one strip, or `L` / `D`, sets only the light or only the dark pick. **One strip can
  be clicked on its own**; only the pointer, a hand over a strip, says so.
- Up and Down move the highlight and change nothing. Left and Right move the switch and apply at
  once. A held Space, `L` or `D` acts once.
- `O`, or a click on its row, turns "Other apps follow" on or off. Tab reaches the row, where
  Space and Enter turn it on or off and do nothing else.
- Enter closes and keeps the choice. So does clicking elsewhere, when sway focuses on click.
- Escape restores both picks and the mode found when the popup opened, then closes. It leaves
  "Other apps follow" as it is.
- The buttons at the top right: × closes; Detach turns the popup into a tiled column at the
  edge of the workspace (`scripts/theme-panel-detach`). It is one-way, and a detached window does
  not close on Enter, Escape or a click elsewhere: use × or `theme-panel-toggle`.

Without `themed` it shows "themed isn't running" and nothing can be chosen. "themed needs a
restart" means that `themed` answered but the reply could not be read, as when an older one is
still running after an upgrade: run `systemctl --user restart themed`. Until then nothing can be
chosen either.

Only one instance runs (lock in `$XDG_RUNTIME_DIR`).

## Build and install

```sh
make install                # theme-panel, theme-panel-toggle and theme-panel-detach into ~/.local/bin
```

## Tests

```sh
cargo test                  # unit tests; themed need not be running
```

Windows and clicks are tested on the headless sway from `~/widgets/rustop/statusbar/scripts/headless`.
Export `XDG_STATE_HOME` and `XDG_CONFIG_HOME` to scratch directories first: the saved theme is shared by the whole desktop.
A `themed` started there also needs the settings in [its README](../themed/README.md#tests), or it changes the real desktop's light/dark setting.

| File | What it holds |
|---|---|
| `src/model.rs` | The list and its groups, the highlight, the picks and mode, and Escape's restore |
| `src/ui.rs` | The picker (`Picker`, also the Themes page of [system-settings](../README.md#system-settings)), the popup's window, and the thread that talks to `themed` |
| `rustop-common` (`Focus`, `single_instance`) | Shared with the other widgets: close on click-away, single instance |
