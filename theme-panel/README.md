# theme-panel

A small popup for the sway desktop (Rust + eframe, colours from the
[shared theme](../README.md#themes)) that picks that theme's scheme. It lists the built-in and
user schemes, Dark then Light, and switches through [themed](../themed/README.md).

![The theme picker](docs/screenshots/theme-panel.png)

## Opening it

`theme-panel-toggle` closes the popup if it is open and launches it otherwise. The bar's theme
item runs it and moves the popup under the icon; you can bind it to a key as well. In the sway
config (the key is only a suggestion; the window rule is needed either way):

```
bindsym $mod+t exec ~/.local/bin/theme-panel-toggle
for_window [app_id="me.olenik.theme-panel"] floating enable, sticky enable, resize set 400 640, move position 4710 0
```

The position is for a single 5120x1440 output.

- Up and Down, or a click, apply a scheme at once.
- Enter closes and keeps it. So does clicking elsewhere, when sway focuses on click.
- Escape restores the scheme that was in use when the popup opened, then closes.
- The buttons at the top right: × closes; Detach turns the popup into a tiled column at the
  edge of the workspace (`scripts/theme-panel-detach`). It is one-way, and a detached window closes
  from × only: Enter, Escape and a click elsewhere leave it open.

Without `themed` it shows "themed isn't running" and choosing changes nothing. Only one instance
runs (lock in `$XDG_RUNTIME_DIR`).

## Build and install

```sh
make install                # theme-panel and theme-panel-toggle into ~/.local/bin
```

## Tests

```sh
cargo test                  # unit tests; themed need not be running
```

Windows and clicks are tested on the headless sway from `~/widgets/rustop/statusbar/scripts/headless`.
Export `XDG_STATE_HOME` and `XDG_CONFIG_HOME` to scratch directories first: the saved theme is shared by the whole desktop.

| File | What it holds |
|---|---|
| `src/model.rs` | The list, the selection, and Escape's restore |
| `src/ui.rs` | The window, and the thread that talks to `themed` |
| `src/sway_focus.rs`, `src/lock.rs` | Shared with the other widgets: close on click-away, single instance |
