# statusbar — design

Date: 2026-12-01. Status: draft for Matt's review.

## Intent

A persistent top bar for Matt's sway desktop, written in Rust + egui like the widgets in
`~/widgets/`, replacing yambar. The first reason to replace yambar is that it can only draw
font glyphs. When the bar was extended to show sway's scratchpad ("minimized" windows), it
couldn't show app icons, could only show a fixed 6 slots, and couldn't preview a window.
This bar exists to do that properly. Every other feature starts from the current yambar
setup (`~/.dotfiles/config/yambar/sway.yml`), which is the design reference. The bar is not
meant to be a general yambar replacement.

## Goals

- Feature parity with `config/yambar/sway.yml` as of commit `7f8794c` (list below), same
  look: Catppuccin Mocha, MesloLGM Nerd Font at yambar's `size=19` (fontconfig points, not pixels: match it against a yambar screenshot), black background, `│` dividers.
- Scratchpad windows shown as **real app icons**, any number of them, with a **thumbnail
  preview on hover**.
- A real Wayland bar: wlr-layer-shell surface, anchored top, exclusive zone, never takes
  keyboard focus, never appears in window lists or the scratchpad.
- Near-zero idle cost. Redraw only when something visible changed.

## Non-goals

- Configurability (no config file; the layout is code), labwc support, multiple monitors,
  being a yambar drop-in, a system tray, notifications.

## Anti-goals (would make it a failure even if it works)

- Noticeable idle CPU or GPU memory. The renderer test (below) showed what wgpu would cost.
- The bar freezing or going blank because one data source (sway IPC, PulseAudio,
  NetworkManager) is slow, missing or restarted. The UI thread never blocks on them.
- Moving the bar's height or margins so that the existing popups (fantical, wifi-panel,
  activity-monitor), whose sway rules assume yambar's 48 px exclusive zone, land in a
  different place.

## Constraints

- sway 1.12 (wlroots 0.20.2), single 5120×1440 output, AMD Navi 10 GPU, scale 1.
- Rust 2024; `cargo install --path . --root ~/.local`; one instance per compositor via
  `flock` on `$XDG_RUNTIME_DIR/statusbar-$WAYLAND_DISPLAY.lock` (copy `lock.rs` from the
  sway-widget skill assets). Per compositor since 2026-12-10, so the headless VNC sway, which
  shares `XDG_RUNTIME_DIR`, gets its own bar; it was `statusbar.lock` before.
- Minimal dependencies, each with a reason (list below).
- egui **0.38** (Matt's call, 2026-12-01; the other widgets are on 0.37).

## Approaches considered

1. **egui on a layer-shell surface, own glue** (chosen by Matt). Wayland via
   smithay-client-toolkit, rendering via egui_glow on EGL.
2. **eframe in a normal window, pinned with sway rules.** Same stack as the other widgets.
   Rejected: the bar would be an ordinary window (shows up in Alt+Tab and the scratchpad
   bar, can take focus), and the reserved space would be faked with sway gaps.
3. **A ready-made egui + layer-shell crate.** Researched; nothing fits. `wayapp` 0.4.1
   (egui 0.37, wgpu only) spawns two extra threads with a 60 fps floor, has integer scale
   only and no capture. `layershellev` gives only a window handle. eframe/winit (including
   0.31 betas) has no layer-shell support (winit#2582 open).

Renderer: **egui_glow** (Matt's call, 2026-12-01, after the research in
`docs/research/2026-12-01-renderer-backends.md`). Measured with an eframe test window redrawing
every 2 s: CPU and RAM equal across backends (about 0.05 % and 34 MB PSS). wgpu's first-run
214 MB of VRAM was its allocator's block pre-reservation; tuned (`MemoryHints::Manual`, 4 MiB)
it measured 23 MB VRAM + 4 MB GTT against glow's 17 + 12, so memory no longer separates them.
glow wins on simplicity: no renderer code of ours, fewer crates (100 against 133 on the same
base), and no FIFO-present freeze to design around. Vulkan options (egui-ash-renderer, own ash
renderer, vulkano) were rejected: weeks of unsafe code for a gain of about 15 MB. OpenGL is not
going away on this platform (radeonsi is actively developed; a move to Zink keeps EGL/GLES
apps working).

## Decided

**Stack:** `smithay-client-toolkit` 0.21.1 (layer shell, seat/pointer, shm, outputs,
`ext_foreign_toplevel_list`), `wayland-protocols` 0.32 (ext-image-copy-capture-v1 and
ext-image-capture-source-v1 bindings, which sctk doesn't wrap), `egui` + `egui_glow` 0.38,
`khronos-egl` + `wayland-egl` for the GL context, `libc` for flock. One Wayland connection,
one calloop event loop on the main thread. Reference code to borrow from (MIT):
`wayapp`'s `src/egui/egui_input_handler.rs` (pointer and scroll mapping) and `wlr-capture`'s
`src/wl.rs` (capture state machine).

**Layer surface:** namespace `statusbar`, layer Top, anchor top|left|right, width 0,
`KeyboardInteractivity::None`. Height and exclusive zone 48 px, as yambar's `height: 48`
(its `margin: 17` is left/right padding and `spacing: 10` the gap between items; keep
both), so the existing popup rules stay correct. Don't draw before the first `configure`; recreate on `closed`.

**Bar contents, left to right** (parity with `sway.yml`; colours are its palette:
fg `cdd6f4`, dim `6c7086`, accent `89b4fa`, warn `f9e2af`, line `45475a`, urgent `f38ba8`):

| Item | Shows | Interaction |
|---|---|---|
| `󰀻  Apps` (accent) | — | click: `rofi -show combi` |
| Workspaces | sway workspaces in native order; focused: dark text on accent; urgent: dark on red; visible-unfocused: on `45475a`; others dim. Plus `  {mode}` in warn when the binding mode isn't default | click: switch; right-click: move focused window there; wheel: prev/next on output |
| `󰁍 󰁔 󰐕` | prev / next (dim), new (accent) | prev/next workspace on output; `󰐕` runs `~/.config/sway/scripts/new-workspace.sh`, right-click adds `move` |
| **Scratchpad** (new behaviour) | `│` then one app icon per scratchpad window; hidden windows plain, shown ones highlighted. Absent when the scratchpad is empty | click: hidden → `[con_id=N] scratchpad show`; shown → `[con_id=N] focus`. Right-click: restore tiled (`scratchpad show, floating disable`, or just `floating disable` if shown). **Hover: thumbnail preview** |
| Focused window title | `│` + title, max 80 chars | — |
| *(right side)* Network | Wi-Fi `wlan0`: 4-step signal glyph + SSID; `󰤮 offline` dim when not associated. Ethernet `enp4s0`: `󰈀 wired` only with carrier. Polled every 5 s | click: `~/.local/bin/wifi-panel-toggle` |
| CPU | `󰻠 NN%` total, every 2 s | click: `activity-monitor-toggle cpu` |
| Memory / swap | `  used/totalG` and `󰓡 swapG` (warn if swap used, dim if 0), from `/proc/meminfo` every 2 s, same maths as `memswap.sh` | click: `activity-monitor-toggle mem` |
| Volume | `󰕾  NN%`; muted: `󰝟  NN%` dim with a real strikethrough | click: mute toggle; wheel: ±5 % on `@DEFAULT_SINK@` |
| Clock | `  Mon Dec 01` dim, `  13:51` accent, 24-hour | click: `~/.local/bin/fantical-toggle` |
| Power | ` 󰐥 ` in `f38ba8` | click: `~/.config/rofi/scripts/powermenu.sh` |

Commands are spawned detached with null stdio, never waited on by the UI thread.

**Data sources** (each in a worker thread that sends updates over an `mpsc` channel and
wakes the event loop; the UI never blocks):

- **sway:** IPC over `$SWAYSOCK` (no `swaymsg` subprocesses): one subscription to
  `workspace`, `window`, `mode` events; on each event re-read `get_workspaces` / `get_tree`
  and rebuild workspaces, focused title, and the scratchpad list. Scratchpad windows are
  cons whose `scratchpad_state != "none"`; those under `__i3_scratch` are hidden, the rest
  shown (same rule as `config/yambar/scratchpad.sh`). Keep a **stable icon order** (order of first appearance), not the script's hidden-first order, so showing a window doesn't move its icon out from under the pointer (my call). Confirmed live on 2026-12-01: sway's tree reports `foreign_toplevel_identifier` on each window. Commands go out on a separate IPC
  connection. Needs a JSON parser: **`serde_json`** (justified: sway's tree is large nested
  JSON; hand-parsing it is the wrong place to save a dependency).
- **CPU / memory:** `/proc/stat`, `/proc/meminfo`, 2 s timer.
- **Network:** 5 s timer; carrier from `/sys/class/net/enp4s0/carrier`; Wi-Fi association
  and SSID from NetworkManager the same way `~/widgets/wifi-panel` reads it (copy its
  `nmcli` handling from `src/terse.rs` and `src/cmd.rs`; wifi-panel is an app, not a library); signal quality from `/proc/net/wireless`. Interface names hard-coded,
  as in yambar.
- **Volume:** `pactl subscribe` as a long-lived child; on a sink/server event re-read
  `pactl get-sink-volume/get-sink-mute @DEFAULT_SINK@`. No libpulse binding.
- **Clock:** a timer for the next minute boundary.

**Repaint policy:** redraw only on input, a data update whose visible text changed, or the
minute tick. Use egui's `repaint_delay` for anything egui itself animates, via a calloop
timer. Request `wl_surface.frame` only when drawing. **`eglSwapInterval(0)` is required:**
sway 1.12 has no `wp_fifo_v1` and sends no frame callbacks to a surface it isn't showing
(e.g. under a fullscreen window), so a vsynced swap could block the single event-loop thread
forever. (Confirmed for Mesa's Vulkan WSI; EGL's behaviour unverified, so test it early: redraw
while a fullscreen window covers the bar.)

**Font atlas:** tell egui `max_texture_side = 2048`. By default it sizes the glyph atlas to the
GPU's limit (16384 here), which wastes VRAM on any backend.

**App icons:** sway `app_id` (or X11 `window_properties.class`) → `.desktop` file in
`/usr/share/applications` and `~/.local/share/applications` (match on file name, then
`StartupWMClass`) → `Icon=` → lookup in the icon theme `breeze` (Matt's GTK setting), then
`hicolor`, then `/usr/share/pixmaps`. Load once per app id, rasterise at bar size (about
24 px), cache as an egui texture. Fallback: the Nerd Font glyph table from `scratchpad.sh`,
then `󰣆`. breeze icons are SVG, so this needs an SVG rasteriser and a PNG decoder (see Left
to the builder).

**Thumbnail preview:** on pointer hover over a scratchpad icon, open an
`xdg_popup` from the layer surface (`zwlr_layer_surface.get_popup`) below the icon, showing
that window's capture scaled to fit about 400 px wide, with its title underneath. Capture:
map con → `foreign_toplevel_identifier` (in sway's IPC tree) → `ext_foreign_toplevel_handle`
(from `ext_foreign_toplevel_list`) → capture source → `ext_image_copy_capture` session, kept
open while hovering so the app keeps getting frame callbacks and the preview stays live.
Close session and popup on leave. Facts from the research, tested on this machine:
- sway captures from a per-view scene, so **hidden scratchpad windows capture fine**, but
  the first frame is the last buffer the app drew (possibly stale); later frames catch up.
- If the window has no buffer, wlroots sends **neither `ready` nor `failed`**. Every capture
  needs a timeout (show the icon large instead).
- A session can send `stopped` (e.g. on resize); reopen it.
- **The client allocates the capture buffer.** The session advertises a shm format and
  dma-buf format/modifier lists; the bar creates a `wl_buffer` of the advertised size and
  attaches it. Buffers are full window size (a 4K window is 33 MB in shm). Prefer dma-buf:
  allocate with `EGL_MESA_image_dma_buf_export` (present in eglinfo here) or gbm, wrap via
  `zwp_linux_dmabuf_v1` `create_immed`, sample it as a GL texture; shm as fallback.
  Downscale on the GPU (a few halving passes to ~400 px, to avoid aliasing).
- **Modifiers:** sway offers five ARGB8888 modifiers. Avoid the 2-plane DCC modifier
  `0x020000000096bb02`: its maximum size is 2560×2560, so a 5120-wide window fails. Prefer
  single-plane `0x0200000000801b02`, then LINEAR; check the size limit per modifier.
- **Sync (unverified):** it isn't confirmed that `ready` means the GPU write has finished.
  Before sampling, wait on the buffer's fence (`DMA_BUF_IOCTL_EXPORT_SYNC_FILE`, or
  `EGL_ANDROID_native_fence_sync`); about 30 lines.

**Testing alongside yambar:** running both stacks their reserved strips, so popups sit lower until yambar is stopped. Expected, not a bug.

**Wiring:** in `~/.dotfiles/config/sway/config`, replace `exec yambar -c
~/.config/yambar/sway.yml` with `exec statusbar` (keep the yambar files; labwc still uses
`config.yml`). Update `docs/linux-desktop/README.md`. Do not commit dotfiles unless Matt asks.

**Robustness:** if sway IPC drops, reconnect with backoff and keep drawing the last state.
If `pactl`/`nmcli` are missing or fail, hide that item. If the Wayland connection dies, exit
(sway restarts the session anyway). No panics on data: parse defensively, as the other
widgets do.

## Left to the builder

- Module layout, threading details beyond "no blocking on the UI thread", and the exact
  calloop wiring.
- SVG/PNG loading: `resvg` (+ its `usvg`/`tiny-skia`) for SVG and `png` for PNG are the
  expected picks; `egui_extras`' image loaders are fine if they're lighter. Justify in the
  commit message.
- Exact icon size, spacing and highlight style for shown scratchpad windows (start from
  yambar's look: accent colour for shown).
- Fractional scale: Matt's output is scale 1. Support integer `buffer_scale` only, with a
  `shortcut:` comment naming `wp_fractional_scale_v1` + `wp_viewporter` as the upgrade.
- Single output: bind to the first `wl_output`, with a `shortcut:` comment for per-output
  surfaces and hotplug.
- Pure, tested modules for: sway JSON → bar state (including the scratchpad rule),
  `/proc` parsing, `pactl` output parsing, `.desktop`/icon-theme lookup, the clock's
  next-tick computation.
