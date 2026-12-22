# Brightness panel — design

2026-12-20

## Intent

The statusbar's brightness item only scrolls the monitor's backlight. Matt wants a
panel behind it, like the volume panel, that also gives him a night light: screen
colour temperature that warms around sunset and cools around sunrise on its own, with
a manual override. Nothing sets colour temperature on this desktop today.

## Goals

A floating popup, `brightness-panel` (app id `me.olenik.brightness-panel`, title
"Brightness Panel"), opened by clicking the statusbar's brightness item:

```
┌────────────────────────────────────┐
│ 󰃠  Brightness                 75% │
│ ━━━━━━━━━━━━━━━━━━━━●━━━━━━        │
│                                    │
│ 󰖔  Night light                     │
│ [ Auto ]  [ On ]  [ Off ]          │
│ Warmth ━━━━━━●━━━━━━━━━━   3300 K  │
│ Night · 3300 K · until 07:55       │
│ ☐ Off while an app is fullscreen   │
└────────────────────────────────────┘
```

1. **Brightness slider** (0–100 %): the monitor backlight over DDC/CI, the same
   `ddcutil` VCP 0x10 the bar's scroll uses.
2. **Night light mode**, three exclusive buttons:
   - **Auto**: sunsetr's schedule from the sun's position at Matt's location.
   - **On**: warm now, at the Warmth value, until he changes it.
   - **Off**: neutral (6500 K) until he changes it.
3. **Warmth slider**: one number, "how warm is warm", in kelvin. It is both Auto's
   night temperature and On's temperature.
4. **Status line**: what the screen is doing now, live.
5. **Bar item**: keeps its percent label and scroll-to-adjust; a click opens the
   panel, placed under the item the way the volume panel is.
6. **"Off while an app is fullscreen" toggle** (Matt's addition): when ticked, the
   night light goes neutral while any window is fullscreen (a game, but also a
   fullscreen video: Matt chose any fullscreen app over a list of games) and comes
   back when none is. sunsetr has no such feature of its own.

## Non-goals

- Outdoor light level, and any change to weatherd. Dropped by Matt: the regular
  sunrise/sunset schedule is enough.
- Software dimming below the backlight's minimum (sunsetr's gamma percent stays 100).
- A night-light indicator in the bar.
- On/Off expiring by themselves (no "until sunrise").
- Previewing Warmth during the day while in Auto: the slider then changes nothing
  visible until evening.
- The sway `XF86MonBrightness*` keys, which call the uninstalled `brightnessctl`.
- More than one monitor. `ddcutil` talks to its default display; sunsetr handles all
  outputs itself.

## Anti-goals

- **Blocking the UI on `ddcutil` or `sunsetr`.** A DDC round trip takes hundreds of
  milliseconds and this monitor's bus is flaky (`ddcutil capabilities` fails with
  "Maximum DDC retries exceeded").
- **Flooding the DDC bus** while a slider is dragged: one write in flight, the latest
  value wins.
- **Flipping the mode by accident.** `sunsetr preset X` when X is already active
  switches back to default.
- **A `sunsetr` call that waits for a terminal.** `sunsetr set` with no `--target`
  asks an interactive question when a preset is active.

## Constraints

- House style from the `sway-widget` skill: Rust 2024, eframe (glow build, 0.38 like
  volume-panel), Catppuccin Mocha, MesloLGM Nerd Font, single instance by `flock`,
  ~0 % idle CPU, one worker thread for slow work, Escape closes, no close on focus
  loss beyond what volume-panel does today.
- Dependencies: `libc`, `serde_json`, `eframe`. Nothing else without a reason.
- Machine: one 5120×1440 output (Samsung LC49G95T on HDMI-A-1, I²C bus 5), sway 1.12,
  the Rust `statusbar` as the bar (yambar no longer runs).

## Approaches

1. **Stock sunsetr as the night-light backend, panel as a thin remote** — chosen.
   sunsetr (v0.12.8, MIT, AUR) holds sway's gamma control, computes the sun schedule
   and fades. Measured on this machine with a neutral config: it took gamma control of
   HDMI-A-1, used 8.5 MB PSS and no CPU when idle, and a `sunsetr set` was applied
   15–25 ms after the call started. The panel only runs its CLI and reads its event
   socket.
2. **Own gamma client** (in the statusbar, which is already a long-running Wayland
   client, or a new daemon). Full control, but it rebuilds the schedule, fades,
   suspend/hotplug handling that sunsetr already has.
3. **wlsunset or gammastep** (gammastep is installed). Both do the schedule, but
   neither takes an arbitrary temperature from outside nor reports state, so no slider
   and no status line.
4. **wl-gammarelay-rs.** Takes any temperature over D-Bus but has no schedule; we
   would write and run that part ourselves.

Monitor-side colour (DDC RGB gain, VCP 0x16/0x18/0x1A) was ruled out: DDC here is too
slow and unreliable for fades.

Matt picked 1 after the investigation.

## How it works

### Brightness

- Worker thread owns `ddcutil`. On open it reads `ddcutil getvcp 10 --brief`
  (`VCP 10 C <cur> <max>`); the first frame draws at once with the slider disabled
  until the read returns.
- Slider changes go to the worker; it drops all but the newest pending value and runs
  `ddcutil setvcp 10 <raw>`, where `raw = pct * max / 100`. The label shows the
  slider's value immediately.
- A failed read or write shows one inline line ("Monitor did not answer") and the
  slider returns to the last value that was read back.
- `parse_vcp` and `percent` are copied from
  `~/widgets/statusbar/src/brightness.rs` (widgets are separate repos; small pure
  functions are copied, like `lock.rs` and `theme.rs`).
- No re-read on focus regain: sway here has `focus_follows_mouse no`, so the panel
  closes on click-off like volume-panel and never regains focus. Every open reads
  afresh. *(Claude's call, after the builder check.)*

### Night light, through sunsetr

Verified against sunsetr 0.12.8's source and a live run:

| Need | Command or source |
|---|---|
| Current state, live | JSON lines from `$XDG_RUNTIME_DIR/sunsetr-events.sock`; a `state_applied` event arrives on connect and on every change |
| Mode Auto | `sunsetr preset default` |
| Mode On | `sunsetr preset warm` |
| Mode Off | `sunsetr preset day` |
| Warmth | `sunsetr set -t default night_temp=N` and `sunsetr set -t warm static_temp=N` |
| Read Warmth | the `night_temp` line of `~/.config/sunsetr/sunsetr.toml` (the panel already reads that file for the coordinates) |
| Location | read `latitude`/`longitude` from `~/.config/sunsetr/sunsetr.toml`; `sunsetr set -t default latitude=… longitude=…` |

- `state_applied` fields: `active_preset` (`"default"` when none), `period`
  (`day`/`sunset`/`night`/`sunrise`/`static`), `state`, `progress`, `current_temp`,
  `current_gamma`, `target_temp`, `target_gamma`, `next_period` (RFC 3339; absent in
  static mode).
- **Mode shown** = `active_preset`: `default` → Auto, `warm` → On, `day` → Off,
  anything else → no button lit. A mode button runs its `preset` command only when
  that preset is not already the active one (anti-goal above).
- **Every `set` passes `-t`** (anti-goal above).
- Preset names `off`, `auto`, `none`, `config`, `backup` are reserved by sunsetr, hence
  `warm` and `day`.
- **The config and both presets are installed once, before sunsetr first starts**,
  from files shipped in this repo (`assets/sunsetr/`), copied to `~/.config/sunsetr`
  without overwriting: `sunsetr.toml` (`transition_mode = "geo"`, `night_temp = 3300`,
  `day_temp = 6500`, both gammas 100, Seattle's coordinates),
  `presets/warm/sunsetr.toml` (`transition_mode = "static"`, `static_temp = 3300`,
  `static_gamma = 100`) and `presets/day/sunsetr.toml` (static, 6500, 100). The panel
  does not create them: sunsetr watches `presets/` only if it existed at start, so a
  preset made later would ignore the Warmth slider until a restart. sunsetr's docs say
  a preset may be a partial config; the builder confirms that these two load.
  *(Claude's call, after the builder check.)*
- **Every `sunsetr` call from the worker is killed after 5 s**, and none is made while
  the event socket is not connected: `sunsetr preset X` with no daemon running would
  start one in the foreground. A failed call shows its first error line inline.
  *(Claude's call, after the builder check.)*
- **Warmth slider**: 2500–6000 K in 100 K steps, warmer to the right, value shown in
  kelvin. Writes are coalesced like brightness. It stays enabled in every mode.
  *(Claude's call: range and direction.)*
- **Status line**, from the last `state_applied`:
  - Auto, steady: `Night · 3300 K · until 07:55` / `Day · 6500 K · until 16:18`
  - Auto, fading: `Sunset · 5470 K → 3300 K`
  - On: `On · 3300 K`; Off: `Off`
  Times are local, `%H:%M`. *(Claude's call: wording.)*
- **sunsetr absent or not running** (socket connect fails): the night-light section
  shows "sunsetr is not running" with its controls disabled; brightness still works.
  The connect is tried once per open. No start button: sway starts sunsetr.
  *(Claude's call.)*
- **Location**: on open, the worker reads weatherd's saved place
  (`$XDG_STATE_HOME/weather/location`, default `~/.local/state/weather/location`, JSON
  with `lat` and `lon`) and, if either differs by more than 0.01° from the
  `latitude`/`longitude` lines in `~/.config/sunsetr/sunsetr.toml`, sets sunsetr's.
  (`sunsetr get` rounds floats to one decimal, so it cannot be the comparison source.)
  A missing or unreadable file is skipped silently. It syncs only when the panel
  opens; a `shortcut:` comment says so.

### Fullscreen pause

The panel is closed almost all the time, so the watching is done by the statusbar,
which already subscribes to sway's `window` and `workspace` events. The two share
two small files under `$XDG_STATE_HOME/brightness-panel/` (default
`~/.local/state/brightness-panel/`). *(Claude's call: who watches, and the files.)*

- **`pause-fullscreen`**: exists when the toggle is ticked. The panel creates or
  removes it; the bar checks for it when it acts, so there is nothing to watch.
  Unticked by default.
- **`paused`**: written by the bar while it holds the night light off; its content is
  the preset that was active before (`default` or `warm`).
- **Fullscreen** means a container with a non-zero `fullscreen_mode` on a visible
  workspace. The rule is a pure function of the sway tree, with tests.
- **Entering** (no fullscreen → some, toggle ticked): the bar reads the active preset
  (`sunsetr preset active`); if it is not `day`, it writes `paused` and runs
  `sunsetr preset day`.
- **Leaving** (some → none), and at bar start when `paused` exists and nothing is
  fullscreen: if the active preset is still `day`, the bar runs
  `sunsetr preset <saved>`; either way it removes `paused`. If Matt changed the mode
  himself meanwhile, his choice stands.
- **Unticking while paused** restores at once: the panel does the "leaving" step.
- The bar's `sunsetr` calls follow the same rules as the panel's: never `preset X`
  when X is already active, a 5 s timeout, and none when sunsetr is not running.
- `paused` lives in the state dir, not the runtime dir, because sunsetr's active
  preset survives a reboot: a crash mid-game must not leave the night light off for
  good.
- The fade in and out is sunsetr's own preset smoothing.

### Statusbar (`~/widgets/statusbar`)

- The fullscreen pause above.

- A click on `Item::Brightness` pushes a popup action for `brightness-panel`, like
  `actions::volume_panel`. Scroll stays as it is.
- When a window with app id `me.olenik.brightness-panel` closes (the bar already
  subscribes to sway `window` events), the brightness worker re-reads DDC so the bar's
  percent matches what the panel left.
- While the panel window exists, a scroll on the bar item re-reads DDC before
  stepping, so it never steps from a value older than the panel's last write.
  *(Claude's call, after the builder check.)*
- The item stays visible, showing `--`, when the bar's DDC read fails. Today it is
  hidden then, and it is now the only way to reach the night light.
  *(Claude's call, after the builder check.)*

### Desktop wiring (`~/.dotfiles`, and by hand)

- sunsetr is installed with `cargo install sunsetr --locked --root ~/.local` (Matt's
  choice over the AUR: no sudo, like every widget; updates are manual).
- sway config: `exec /home/matt/.local/bin/sunsetr`, and a `for_window` rule for
  `me.olenik.brightness-panel` modelled on volume-panel's. The exec must not run under
  the VNC sway (`sway-vnc.service` reuses this config with `WLR_BACKENDS=headless` and
  shares `XDG_RUNTIME_DIR`; sunsetr allows one instance per runtime dir, so a headless
  copy could lock out the real one).
- One-time: copy `assets/sunsetr/` into `~/.config/sunsetr` (see above) before the
  first start.
- `~/.config/sunsetr` stays a real directory, not a dotfiles symlink: `sunsetr set`
  replaces files by rename, and the sliders would otherwise churn the dotfiles repo.
- `docs/linux-desktop/README.md` in dotfiles gains the bar-item click, the window rule
  and the sunsetr autostart.

## Left to the builder

- Module split, widget sizes and spacing, the exact popup size, and whether the
  toggle script and click-off behaviour are copied unchanged from volume-panel.
- How the statusbar's worker is told to re-read (its channel carries step deltas today).
- Tests: pure functions for VCP parsing and percent↔raw, event JSON → mode and status
  text, the location-differs rule, and the fullscreen rule with its enter/leave
  decisions.
- How headless-sway runs are isolated. The requirement: they must never reach the real
  `ddcutil`, the real `sunsetr` CLI or the live event socket, because the headless sway
  shares `XDG_RUNTIME_DIR` with the live session and a test click would otherwise dim
  or tint Matt's real screen. Stubs and a fake socket stand in.
- Live checks against the real sunsetr are allowed (Matt's answer): the builder may
  tint the live screen briefly, a few seconds at a time, to confirm On, Off, Warmth and
  the fullscreen pause before hand-off. Moving his cursor, clicking, or shifting focus
  on the live session is still not allowed, so these checks drive the CLI and files,
  not the panel's buttons.
- Hand-off checklist for Matt covering what cannot be checked off screen: a real warm
  tint, the fade at sunset, On/Off, and behaviour after suspend.
