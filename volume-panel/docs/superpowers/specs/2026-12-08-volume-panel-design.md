# Volume panel — design

2026-12-08

## Intent

A richer audio panel that pops up from the statusbar's volume item. Nothing is
broken today; Matt wants a fuller control surface than "scroll to change, click to
mute", in the style of his other widgets (wifi-panel, weather, fantical). It should
cover what pavucontrol is normally opened for, so pavucontrol becomes the rare
fallback.

## Goals

The panel shows, top to bottom:

1. **Now playing** (`playerctl`): title / artist of the active MPRIS player,
   previous · play/pause · next. The whole section is hidden when no player exists.
2. **Output**
   - Master slider for the default sink (0–100 %), mute button, percent label.
     Capped at 100 % like the bar scroll and volume keys (`wpctl -l 1.0`, statusbar
     commit `3ffd2ff`), so nothing jumps down when you use them after the panel.
   - Device list: every sink with a friendly name. Clicking one makes it the default
     **and** moves every current stream to it.
   - Per-device profile picker behind a small "⋯"/disclosure on the output row.
     It lists only the card's profiles that are available and still include an
     output: no "off", no input-only, none marked unavailable (the HDMI card has 15
     of 18 unavailable). So a profile change never makes the row disappear.
     Input-only cards (the Anker C200) get no picker; rarer cases go to pavucontrol.
     If a profile change renames the default sink, re-select the renamed sink as the
     default. *(Claude's call, after the builder check.)*
3. **Apps**: one row per playing stream (sink input): app icon, app name, slider
   (0–100 %), mute button, and a picker that routes just that stream to another sink.
   Section hidden when nothing plays.
4. **Microphone**
   - Device picker (sources, excluding `.monitor` sources), slider (0–100 %), mute
     button. Picking a mic makes it the default **and** moves every current recording
     stream (`move-source-output`) to it, like outputs; the panel's own meter stream
     is excluded and restarts on the new default. *(Claude's call.)*
   - Live level bar for the default source.
5. Footer: "Open pavucontrol" (launches it detached and closes the panel).

The panel stays correct while open: devices plugged/unplugged, apps starting and
stopping, volume changed from the bar wheel or keys all appear live.

## Statusbar change

- Clicking the volume item runs `~/.local/bin/volume-panel-toggle` instead of muting.
  Mute-on-click is **removed** (Matt's decision); mute lives in the panel.
- Scroll on the item keeps stepping ±5 % (`wpctl … -l 1.0`, unchanged).
- Update `actions.rs` (`mute_toggle` → `volume_panel`), its table test, and the
  Volume row in `~/.dotfiles/docs/linux-desktop/README.md`.

## Non-goals

- Equalizer / effects (EasyEffects isn't installed).
- Bluetooth pairing or connecting (no BT audio devices; bluetoothctl's job).
- Volume above 100 % (Matt: cap at 100).
- A full card/profile manager (off, input-only, pro-audio): pavucontrol.
- Recording, per-channel balance, sample-rate/latency settings.
- Output level meter (only the mic gets a meter).
- Keyboard-driven slider control beyond what egui gives for free.

## Anti-goals

- Any CPU use while closed; any measurable CPU while open and idle **except** the
  mic meter, which runs only while the panel is open.
- Blocking the UI thread on `pactl`/`playerctl`/`parec`.
- Making the bar itself heavier or able to crash with the panel (why it is a
  separate process, see Approaches).
- Losing a stream's audio when switching outputs (switch default first, then move).

## Constraints

- Matt's widget conventions (the `sway-widget` skill; `~/widgets/weather` is the
  closest reference): Rust 2024, eframe 0.38 glow build
  (`default-features = false, features = ["glow", "accesskit", "wayland",
  "default_fonts"]`), Catppuccin Mocha via `theme.rs`, MesloLGM Nerd Font, single
  instance via `flock` on `$XDG_RUNTIME_DIR/volume-panel.lock`, app id
  `me.olenik.volume-panel`, title "Volume", font atlas capped at 2048, cursor blink off.
- Audio stack: PipeWire 1.6 with pipewire-pulse. `pactl` supports `-f json`.
  Devices today: 3 sinks (CalDigit TS4 rear analog — default, motherboard S/PDIF,
  GPU HDMI), 3 real sources (CalDigit, motherboard analog, Anker PowerConf C200),
  4 cards.
- Dependencies: `libc` (flock) and `serde_json` (parsing `pactl -f json`; the reason
  goes in the commit message). Nothing else.
- Single 5120×1440 output; fixed popup coordinates are a `shortcut:`.

## Approaches

- **A. Standalone widget driving `pactl`/`playerctl`/`parec` (chosen).** Same shape
  as wifi-panel/weather. Data via `pactl -f json list sinks|sources|sink-inputs|cards`,
  live via `pactl subscribe`, changes via `pactl set-*`/`move-sink-input`. Costs a
  ~70 ms cold start per click; a crash can't touch the bar.
- **B. Inside the statusbar as a second layer-shell popup.** Instant and shares the
  bar's volume state, but the bar's hand-rolled Wayland/GL path makes lists, menus
  and scrolling expensive to build, and a panel bug could take the bar down. Rejected.
- **C. Standalone, talking libpulse directly (`libpulse-binding`).** Native events and
  peak-detect streams, but a large native dependency and many more failure points
  for no visible gain. Rejected per "prefer an existing tool's data over a crate".

Matt picked A.

## How it works (decided)

- **Window**: floating popup, toggled by `scripts/volume-panel-toggle` (copy of
  wifi-panel's: open → kill, else launch). Close on Escape, on a second bar click,
  and on focus loss when sway is click-to-focus (copy weather's `sway_focus.rs`;
  Matt's sway has `focus_follows_mouse no`).
- **Data worker** (one thread, owns all `pactl` calls): on start and on every
  relevant `pactl subscribe` event (sink, source, sink-input, card, server), re-run
  the `pactl -f json list …` commands and send a full snapshot to the UI. Coalesce
  event bursts (drain the event channel, then refresh once). Commands from the UI
  (set volume, mute, set default, move stream, set profile) go to the same worker
  over an `mpsc` channel; slider drags coalesce to the latest value per target.
- **Output switch** = `pactl set-default-sink X` then `move-sink-input` for each
  current stream.
- **Mic meter**: while the window is open, one `parec` child on the default source
  (`--raw --format=float32le --channels=1 --rate=8000 --latency-msec=40`, or
  equivalent); a reader thread computes the peak per ~40 ms chunk and the UI repaints
  only while the meter thread is delivering. Restart it when the default source
  changes; kill it (PR_SET_PDEATHSIG + Drop) when the panel exits. It must not
  show up in the bar's own mic indicator logic (there is none today) and must not
  keep the source from suspending after the panel closes.
- **Now playing**: `playerctl --follow metadata --format …` child for live title and
  status; buttons run `playerctl previous|play-pause|next`.
- **Friendly names**: from `description` in pactl JSON, with known suffixes trimmed
  ("Analog Stereo", "Digital Stereo (IEC958)") — pure function, tested.
- **App icons**: `application.icon_name` or `application.process.binary`, looked up
  in the icon theme the way statusbar's `icons.rs` does; fallback to a Nerd Font glyph.
- **Repaint policy**: repaint on input, on worker snapshots, and at the meter's rate
  only while the meter is live.

## Left to the builder

- Exact window size and position (under the volume item, ~420 px wide; height fits
  content up to a cap with a scroll area) and the sway `for_window` rule.
- Visual layout details within the section order above; mockups are welcome but the
  section order and contents are fixed.
- How profile and per-app routing pickers look (combo box vs. popup menu).
- Slider step and how volume % maps to pactl (use `pactl set-sink-volume X 57%`);
  clamp anything above 100 % that arrives from outside to show as 100 % full.
- Friendly-name trimming beyond the listed suffixes (e.g. "Starship/Matisse HD Audio
  Controller", "Navi 10 HDMI Audio … [LC49G95T]").
- Which MPRIS player "Now playing" follows when several exist (playerctl's default
  is fine to start).
- Test fixtures: capture real `pactl -f json` output into `src/testdata/`.
- Desktop wiring: sway rule in `~/.dotfiles/config/sway/config`, statusbar action
  change, README rows, install to `~/.local/bin`.
