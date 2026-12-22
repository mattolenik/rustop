---
name: sway-widget
description: Build a small native desktop app ("widget") for Matt's sway/yambar Linux desktop in the style of ~/widgets/rustop/activity-monitor and ~/widgets/rustop/fantical — Rust + eframe/egui, the shared rustop colour theme, single instance, opened from a yambar click or a sway keybinding as a tiled pull-out or a floating popup, near-zero idle CPU. Use this whenever Matt wants a new widget, popup, panel, mini app, tray-style tool or bar-launched utility on his Linux desktop (a clipboard viewer, network panel, timer, notes popup, volume mixer, system info…), wants one of the existing widgets extended or rewired, or says "like activity-monitor/fantical", even if he doesn't say "widget" or name Rust/eframe.
---

# Sway widgets: tiny native apps for Matt's desktop

Matt's desktop is sway on Wayland (CachyOS) with yambar as the bar, rofi as the
launcher, and dotfiles in `~/.dotfiles` symlinked into `~/.config`. Widgets live in
`~/widgets/rustop/<name>/`, one folder each in the rustop monorepo, and are reached by clicking something in
yambar or pressing a sway key. Two exist and are the reference implementations:

- `~/widgets/rustop/activity-monitor` — **tiled pull-out**: a process tree + system stats
  that opens as a narrow column at the right edge, toggled from the bar's CPU/memory.
- `~/widgets/rustop/fantical` — **floating popup**: a Fantastical-style calendar (quick
  add in natural language, month grid, agenda, details card) toggled from the clock.

Read the relevant one when a detail below isn't enough; they are small (≈2.5k lines).

## What "this style" means

The point of a widget is a quick glance-and-go tool that feels native and costs
nothing while open. That drives every choice below.

- **Rust 2024 + `eframe = "0.38"`**, winit + native Wayland. activity-monitor moved
  to a trimmed `glow` build on 2026-12-01 (plan: `docs/superpowers/plans/2026-12-01-egui-glow.md`
  in that repo); fantical is still on the default wgpu build.
  Measured on activity-monitor (60 s idle, 640 px column): wgpu 218 MiB VRAM + 4 MiB GTT,
  glow 21 MiB VRAM + 28 MiB GTT; PSS ~43 MB and CPU the same; binary 21 → 14 MB. No
  code changes were needed: only the `Cargo.toml` features, since nothing used wgpu directly.
  **For a new widget, suggest `egui_glow`; it's Matt's call per widget.** Measured on
  his machine (Navi 10, Mesa 26.3, sway 1.12; eframe window redrawing every 2 s), glow
  used 17 MB VRAM + 12 MB GTT against wgpu's 214 MB VRAM + 4 MB GTT. CPU and RAM
  (~34 MB PSS) were the same. wgpu's excess is its allocator pre-reserving 128 + 64 MiB
  blocks (`MemoryHints::Performance`), not Vulkan. radeonsi GL is not going away, and he
  chose glow for the statusbar (`~/widgets/rustop/statusbar/docs/research/2026-12-01-renderer-backends.md`).
  Glow build: `eframe = { version = "0.38", default-features = false, features = ["glow", "accesskit",
  "wayland", "default_fonts"] }`; add `"clipboard"` if it has text fields. If staying on
  wgpu, set 4 MiB blocks instead (~23 MB VRAM):
  ```rust
  // wgpu's default MemoryHints::Performance pre-reserves 128 + 64 MiB of GPU memory.
  if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
      let base = Arc::clone(&setup.device_descriptor);
      setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
          memory_hints: wgpu::MemoryHints::Manual {
              suballocated_device_memory_block_size: 4 << 20..4 << 20,
          },
          ..base(adapter)
      });
  }
  ```
  (`use eframe::egui_wgpu::{WgpuSetup, wgpu};`.) On either backend, cap the font atlas,
  which egui otherwise sizes up to the GPU max (16384 under glow): in `eframe::App`,
  `fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
  i.max_texture_side = Some(2048); }`.
- **Minimal dependencies.** `libc` for `flock`; anything else needs a reason in the
  commit message. Prefer a few lines over a crate; prefer an existing system tool's
  data (`/proc`, `/sys`, vdirsyncer's `.ics` files, `nmcli`, …) over reimplementing it.
- **Looks like the bar.** Colours and the MesloLGM Nerd Font come from the shared crate
  `~/widgets/rustop/rustop-theme` (example: `assets/theme.rs`):
  - depend on it by path (`rustop-theme = { path = "../rustop-theme" }`);
  - call `rustop_theme::init(&cc.egui_ctx)` once at startup (an app that loads its own fonts
    calls `follow` instead, or `fonts` and `follow`), and never `ctx.set_visuals` afterwards;
  - read colours from `rustop_theme::cur()` at draw time; never define or store a colour
    (rebuild a texture that has one baked in when the palette changes);
  - use `accent`, `warn`, `error`, `ok` only where the colour carries that meaning, the hue
    names (`blue`, `yellow`, …) otherwise;
  - pass any hue or dim text drawn on a hovered or selected fill through `t.on(fill, colour)`.

  Dense layout. Times are
  24-hour (`%H:%M`, en dash for ranges) because the bar clock is. Locale is en_US,
  weeks start Sunday, local zone from `/etc/localtime`.
- **Single instance** via an exclusive `flock` on `$XDG_RUNTIME_DIR/<name>.lock`; a
  second launch exits 0 silently.
- **App id `me.olenik.<name>`**, title-cased window title. sway rules key on the id.
- **Idle at ~0 % CPU.** egui repaints only on input; don't call
  `request_repaint_after` unless the data really changes over time (activity-monitor
  ticks at 1 s; fantical never ticks). `rustop-theme` already turns off the text cursor
  blink, which would otherwise repaint twice a second.
- **Never block the UI thread** on disk, subprocesses or parsing. One worker thread
  owns slow work: requests in over an `mpsc` channel, coalesced so only the latest
  range/query counts, replies back over another channel, then `ctx.request_repaint()`.
  See `spawn_worker` in `~/widgets/rustop/fantical/src/ui.rs`.
- **Fast to appear.** Draw the first frame immediately with whatever is cheap, fill
  in data when the worker replies. Measure: fantical's first frame is ~70 ms, data
  ~240 ms. Parallelise heavy per-file work with `std::thread::scope`.
- **Install** with `cargo install --path . --root ~/.local` (binary lands in
  `~/.local/bin`, already on PATH); scripts go to `~/.local/bin` with `install -m755`.

## Lessons that cost a round-trip last time

These came from real bugs or Matt's corrections; follow them unless he says otherwise.

- **Don't close on focus loss.** sway focus follows the mouse, so "close when
  unfocused" closed fantical the moment the pointer left it. Close on **Escape** and
  on a second click of the bar item / keybinding (the toggle script).
- **Escape goes back one level**: details → list, text in a field → clear it, nothing
  left → close the window.
- **A window that can stay open for hours must not freeze state at open.** Recompute
  "today"/"now" per frame (cheap), and refresh external data when the window regains
  focus (rate-limited, e.g. 30 s). Test the rule as a pure function.
- **Never panic on user input or on data files.** Use checked date/number arithmetic
  (`checked_add_signed`, `try_days`), skip unreadable files, and wrap third-party
  parsers in `catch_unwind` per item so one bad file can't drop a whole batch.
- **Never lose what the user typed.** Write files to a temp name then `rename`, never
  overwrite, and clear the input only after the write succeeded; show errors inline.
- **What the preview shows is what gets written**: keep the parse from the last
  keystroke and write exactly that on Enter.
- **Reuse the existing sync instead of talking to services.** Example: fantical reads
  and writes vdirsyncer's directory and starts `vdirsyncer sync` (detached, null
  stdio) after a write and on open; Fastmail offers no calendar push (no WebDAV-Push,
  no JMAP calendar scope for API tokens), so pull on open/refocus.
- **Check a new data layer against a known-good tool** before building UI on it
  (fantical compared every occurrence with `khal list` over the real data: an
  `#[ignore]` test run by hand). If they disagree, stop and ask Matt.

## Window modes and sway wiring

Pick the mode with Matt; it changes the sway rule and the toggle script.

| | Tiled pull-out (activity-monitor) | Floating popup (fantical) |
|---|---|---|
| Feel | a column that slides in at the right, doesn't cover anything | modal-ish card under the bar item |
| sway rule | `for_window [app_id="me.olenik.<name>"] resize set width 640 px` | `for_window [app_id="me.olenik.<name>"] floating enable, sticky enable, resize set W H, move position X Y` |
| Toggle | `assets/toggle-pullout.sh`: focused → kill; open → focus; else focus the workspace's last column, then launch | `assets/toggle-popup.sh`: open → kill; else launch |

Popup position: sway's `move position` for floating windows is relative to the
**usable area below yambar** (its exclusive zone is 48 px: 28 px bar + 10 px margins),
so `move position X 0` lands 10 px under the bar. The monitor is a single
5120×1440 output (check `swaymsg -t get_outputs` if that may have changed); a
380 px-wide popup right-aligned with the bar's 10 px margin is `move position 4730 0`.
Mark fixed coordinates with a `shortcut:` comment naming the single-output limit.

Clicking yambar doesn't move sway's keyboard focus, so a bar click reaches the toggle
script while the popup is still open and focused.

## Wiring into the desktop (`~/.dotfiles`)

- sway: `~/.dotfiles/config/sway/config` (rules near the other `for_window` lines;
  bindings use `$mod`). yambar: `config/yambar/sway.yml` is the running bar;
  `config/yambar/config.yml` is the labwc variant — change both. Items take
  `on-click: /home/matt/.local/bin/<name>-toggle [args]`.
- Matt often has **his own uncommitted edits** in `~/.dotfiles`. Re-read each file,
  change only the lines you need, never stash/checkout/restore, and don't commit
  dotfiles unless he asks (he sometimes commits them himself).
- `~/.dotfiles/AGENTS.md` asks that `docs/linux-desktop/README.md` (hotkeys, bar
  items, window rules) be updated with any desktop change; feature docs such as
  `CALENDAR.md` get a section for the widget.
- Validate before applying: `sway -C -c ~/.dotfiles/config/sway/config` and
  `yambar -c <file> --validate`.
- `SWAYSOCK` in a Claude shell can be stale: pick the socket where
  `SWAYSOCK=$s swaymsg -t get_version` works from `/run/user/1000/sway-ipc.*.sock`.
- Apply: `swaymsg reload`. Restart yambar in **separate** calls — `pkill -x yambar`,
  wait until `pgrep -x yambar` is empty, then `swaymsg exec 'yambar -c
  ~/.config/yambar/sway.yml'`, then confirm `pgrep -x yambar`. Combining kill and exec
  in one `swaymsg` call races and can leave no bar.

## Building one

1. **Understand the ask first** (for anything beyond a tweak, Matt uses the
   brainstorming → design doc → plan flow: `docs/superpowers/specs/` and
   `docs/superpowers/plans/` in the widget's folder). Settle: what it shows, what it lets
   him do, where it's opened from, pull-out vs popup, where its data comes from.
2. **Scaffold** `~/widgets/rustop/<name>/` (`.gitignore` with `/target`; copy another widget's `Makefile`
   and name this widget's scripts in its `install` target, so the root `make build` / `make test` /
   `make install` pick it up):
   - `Cargo.toml` from `assets/Cargo.toml`
   - `src/main.rs` from `assets/main.rs` (lock + window options)
   - `src/lock.rs` = `assets/lock.rs` verbatim
   - no theme file: `App::new` calls `rustop_theme::init`; `assets/theme.rs` shows how to
     draw with the palette
   - `scripts/<name>-toggle` from the matching `assets/toggle-*.sh`
   - replace `__NAME__` / `__TITLE__` everywhere
3. **Pure modules first, with tests**: data loading/parsing, formatting, any
   parser of user text — no egui in them. Then `src/ui.rs` (`App` with an `eframe::App`
   impl; activity-monitor and fantical show the shape) and the worker thread.
4. **Verify**: `cargo test`, `cargo clippy --all-targets` warning-free,
   `cargo build --release`. Launch briefly (`timeout 8 ~/.local/bin/<name>`) to catch
   panics and log time to first frame; check idle CPU with `top -p $(pgrep <name>)`.
   **Test windows off screen**: anything that opens windows, clicks, or checks
   placement runs on the headless sway from `~/widgets/rustop/statusbar/scripts/headless`
   (`start`, `eval "$(… env)"`, run the bar or widget, `click X [Y]`, `grim` to look,
   `stop`). It copies the live output and `me.olenik.*` rules; `~/widgets/rustop/statusbar/AGENTS.md`
   has the details. Never move Matt's cursor or click on the live session (`swaymsg seat
   … cursor` included).
5. **Install and wire** (section above).
6. **Hand-off checklist.** You can't see the screen, so list the visual and
   click-through checks for Matt rather than claiming them, beyond what the headless
   sway showed. Ask before doing anything that drives his live desktop beyond a brief
   launch: moving focus between his windows, clicking things, or moving his cursor was
   rejected.
7. **Commit** in the rustop repo (conventional subjects: `feat:`, `fix:`, `perf:`).
   If Matt wants it on GitHub: `gh repo create mattolenik/<name> --private --source .
   --remote origin --push`.
