# statusbar

A status bar for sway, written in Rust with egui (layer-shell, EGL). It replaces yambar:
workspaces, title, scratchpad (app icons with hover previews), CPU, memory, volume,
network, clock and power. Single instance (flock on `$XDG_RUNTIME_DIR/statusbar.lock`).

## Build and install

    cargo install --path . --root ~/.local

## sway

    exec /home/matt/.local/bin/statusbar

sway's PATH doesn't include `~/.local/bin`, so use the absolute path.

## Test hooks

- `STATUSBAR_DEBUG_FRAMES=1` prints `frame N` for every drawn frame.
- `STATUSBAR_TICK_MS=N` ticks every N ms instead of on the minute.

## Back to yambar

Replace the exec line with `exec yambar -c ~/.config/yambar/sway.yml`, then
`pkill -x statusbar; swaymsg exec 'yambar -c ~/.config/yambar/sway.yml'`.
