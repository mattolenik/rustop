# statusbar

A status bar for sway, written in Rust with egui (layer-shell, EGL). It replaces yambar:
workspaces, title, scratchpad (app icons with hover previews), CPU, memory, volume,
network, clock and power. Single instance (flock on `$XDG_RUNTIME_DIR/statusbar.lock`).

## Build and install

    cargo install --path . --root ~/.local

## sway

    exec sh -c 'until /home/matt/.local/bin/statusbar; do sleep 2; done'

sway's PATH doesn't include `~/.local/bin`, so use the absolute path. The loop restarts
the bar 2 s after it crashes or fails (non-zero exit). It ends on exit 0: sway went away,
or another instance already holds the lock.

## Test hooks

- `STATUSBAR_DEBUG_FRAMES=1` prints `frame N` for every drawn frame.
- `STATUSBAR_TICK_MS=N` ticks every N ms instead of on the minute.

## Back to yambar

Replace the exec line with `exec yambar -c ~/.config/yambar/sway.yml`, then
`pkill -f 'until /home/matt/.local/bin/statusbar'; pkill -x statusbar; swaymsg exec 'yambar -c ~/.config/yambar/sway.yml'`
(stop the restart loop first, or it brings the bar back).
