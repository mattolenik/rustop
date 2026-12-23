# Task 14a: what every app looks like under the three schemes

Tree: 54f2228, no source changes, no commits. G = gruvbox-dark-medium (default), S = solarized-light, C = atelier-cave.
Captures: `/tmp/claude-1000/s/573654115157/scratchpad/t14/shots/` (called `shots/` below); side-by-side tiles `t-*.png` one level up, always in the order G, S, C.
Contrast figures are WCAG ratios. "Measured" = read from capture pixels; "computed" = from the palette formula (`pal.py`, a Python copy of `palette.rs`; it matched every pixel checked).

## Recreating the environment (about a minute)

All in `/tmp/claude-1000/s/573654115157/scratchpad/t14/` (T below).

1. `T/start.sh` once, with the real HOME. Starts the headless sway in `/run/user/1000/rustop-theme-t14` and a private bus from `blueferry-panel/scripts/test-bus.conf`. (The runtime directory was removed at the end; start.sh recreates it.)
2. In every **bash** shell: `. T/env.sh`. Sets scratch HOME/XDG_*, puts the stubs first on PATH, and exits if any socket is not ours. Helpers:
   - `run NAME CMD…` start and log the pid; `win APP NAME` / `shot NAME GEOM` capture
   - `scheme ID` write the choice; `all APP [SUFFIX]` capture under all three; `trip APP [SUFFIX]` tile them
   - `hov APP X Y SUFFIX [click|type …]` hold the pointer at window offset X,Y during the captures; `clk APP X Y`; `hold X Y NAME GEOM` same in output coordinates; `keys …` is woodhouse's `examples/keys`
   - The virtual keyboard and pointer vanish when `keys` exits, and focus and hover go with them. Use `hov`/`hold` for focused or hovered states.
3. Stubs in `T/bin`: nmcli, iw, pactl, parec, playerctl, ddcutil, bluetoothctl, systemctl (only `is-active bluetooth`), maccel (the repo's own; run `maccel seed` first), and no-op sunsetr, wpctl, rfkill, loginctl, systemd-run, vdirsyncer, xdg-open, firefox.
4. Backends: `run themed …/themed`; `run fake_sunsetr …/examples/fake_sunsetr T/sunsetr.json`; `run weatherd …/weatherd` (place already saved as Seattle in `T/state`); `run fake-daemon python3 …/fake-daemon`. Calendars are in `T/home/.local/share/calendars/fastmail`. `T/duty.py` makes CPU load at a chosen percentage; `T/fake_weatherd.py AQI` replays a real reply with another air quality.
5. The bar's popups run the *installed* `~/.local/bin/*-toggle`. I started popups directly instead of clicking the bar.
6. Close-on-blur needs `focus_follows_mouse no` in `sway.config` in the headless directory, then `swaymsg reload`; `scripts/headless` does not copy that line.
7. `T/pal.py [ids]` prints the contrast table, `pal.py px FILE X Y X Y` the ratio of two pixels, `an.py T` every number below. `T/fantical-tests.sh` runs fantical's ignored suite. `T/stop.sh` ends everything.

## Result table

| App | G | S | C |
|---|---|---|---|
| statusbar | 2, 10 | 2, 10 | 2, 10 |
| notifications | OK | OK | OK |
| woodhouse | 2, 5, 11 | 2, 3, 5, 11 | 2, 3, 5, 11 |
| activity-monitor | 1, 5, 13 | 1, 2, 5, 13 | 1, 2, 5, 13 |
| airdrop-panel | OK | OK | OK |
| blueferry-panel | 2, 5, 13 | 2, 3, 5, 6, 13 | 2, 3, 5, 6, 13 |
| bluetooth-panel | OK | OK | OK |
| brightness-panel | 5 | 5 | 5 |
| fantical | 4, 5, 7, 14 | 3, 4, 5, 6, 7, 14 | 3, 4, 5, 6, 7, 14 |
| maccel-panel | 5 | 3, 5 | 3, 5 |
| power-button | OK | 2 | 2 |
| volume-panel | 5 | 5 | 5 |
| weather | 5, 8, 9, 13 | 2, 3, 5, 6, 9, 13 | 2, 3, 5, 6, 8, 13 |
| wifi-panel | 4, 5, 13 | 3, 4, 5, 6, 13 | 3, 4, 5, 6, 13 |
| theme-panel | OK | 12 | OK |

Finding 3 comes from the shared visuals. It was seen in fantical and woodhouse and inferred for the other apps with a text field.
Every app followed the live switch without a restart. No remaining Catppuccin colour was seen in an app's own drawing; finding 11 was found by reading the source.

## Findings, most serious first

**1. activity-monitor: CPU numbers are hard to read at middling percentages (all schemes). (A)**
Lowest contrast at any percentage, computed, as shipped:

| Row state | G | S | C |
|---|---|---|---|
| at rest | 2.95 at 75% | 2.25 at 53% | 2.26 at 65% |
| hovered (`surface`) | 2.79 | 2.08 | 2.11 |
| selected (`raised`) | 2.62 | 1.69 | 1.87 |

Measured: S 60% at rest 2.47, C 60% at rest 2.45, C 60% selected 1.94, G 70% at rest 3.14. Captures: `activity-monitor-*-load.png`, `-loadsel.png`, `-loadhover.png`; tile `t-am.png`.
Source: `activity-monitor/src/theme.rs` `cpu_fill`, `under_text`, `cpu_text`. Two causes: the fill is transparent, so the row's own fill shifts it while the ink is chosen against `bg`; and in the middle neither ink passes.
Fix: paint an opaque fill blended over `bg`, so hover and selection stop mattering. Choose the ink as now, then move the fill until that ink reaches 3.0: toward `bg` when the ink is `text`, toward `red` when it is `bg`. Both ends pass by the palette's own floor, so this always succeeds. The cost is a flat step in the scale. `text` passes up to 73% (G), 34% (S), 45% (C); `bg` passes from 77%, 73%, 86%. So on G the step is invisible; on S and C it is a visible jump.

**2. Coloured or dim text on the selection fill falls below 3.0. (B: one helper, used at the call sites)** This is question D2. Measured:

| Where | G | S | C | Source |
|---|---|---|---|---|
| woodhouse "running" / age tag (`dim`) | **2.45** | 2.14 | 2.12 | `ui.rs` `paint_row` (also its glyph icons) |
| blueferry time in sent bubbles (`dim`) | **2.45** | 2.14 | 2.12 | `ui.rs` `bubble` |
| woodhouse match highlight (`yellow`) | 5.20 | 2.03 | 2.45 | `ui.rs` `hl_job` |
| weather rain % on the selected day (`blue`) | 3.28 | 2.12 | 2.36 | `ui.rs` `day_list` |
| activity-monitor filter match (`accent`) | 3.28 | 2.12 | 2.36 | `ui.rs` about line 503 |
| power-button icon, hovered (`accent`) | 3.28 | 2.12 | 2.36 | `ui.rs` about line 61 |
| bar menu tick, hovered (`accent`; computed) | 3.28 | 2.12 | 2.36 | `ui.rs` `menu` |

Computed only, not captured: power-button's red "Power off" icon hovered, 2.56 / 2.66 / 2.22.
Captures: `launch-*-query.png`, `blueferry-panel-*-thread.png`, `weather-*.png`, `activity-monitor-*-loadsel.png`, `power-button-*-hover.png`, `barmenu-*.png`.

**3. Selected text in a text field is accent on `raised`. (B)** Measured 3.28 / 2.12 / 2.36. Captures `launch-*-selected.png`, `fantical-*-selected.png`. Source: `rustop-theme/src/visuals.rs`, `selection.stroke.color = p.accent`; egui uses that one colour for selected text *and* for the focused field's outline. Fix: pass the accent through the helper from finding 2 against `raised`. The outline stays accent-coloured.

**4. `faint` used as text: wifi-panel "saved" and fantical's out-of-month days. (A)** Measured 2.26 / 2.93 / 2.89; worst on the default. Captures `wifi-panel-*.png`, `fantical-*.png`. Source: `wifi-panel/src/ui.rs` about line 713; `fantical/src/ui.rs` about line 572. Fix: `dim` (4.09 / 3.45 / 3.51). In fantical it still differs from in-month days (8.59 / 4.99 / 5.06), least clearly on S.

**5. Parts of egui's stock greys show through in every scheme. (B)** Source: `visuals()` never sets these.
- Headings made with `.strong()` are pure white or black: "Mouse acceleration", "Brightness", "Night light" are `#ffffff` on G (14.7) beside cream text (8.6). Source of the colour: `widgets.active.fg_stroke`.
- Slider handles, combo arrows, checkbox and radio marks: `widgets.*.fg_stroke`.
- An open combo box is `#2d2d2d` on both dark schemes and `#dcdcdc` grey on S: `widgets.open`.
- The text cursor is light blue `#c0deff` or `#00537d`: `text_cursor.stroke`.
All are readable; they just ignore the scheme. Captures `maccel-panel-*.png`, `brightness-panel-*.png`, `volume-panel-*-combo.png`.
Fix: `fg_stroke` = `text` for every widget state, `open` fills = `raised` (or `surface`), cursor = `text`. Check the combo popup and button hover afterwards.

**6. Placeholder text in fields is too faint on S and C. (B)** Measured 3.54 / 2.23 / 2.49 (blueferry; wifi and fantical the same). Captures `blueferry-panel-*-thread.png`, `wifi-panel-*-join.png`. egui fades `text` for hints. Fix in `visuals()`: `weak_text_color = Some(dim)`, giving 3.22 / 3.03 / 3.05; run it through the helper against `surface`, because plain `dim` misses on `surface` in 12 of 33 schemes.

**7. fantical: `#tag` colours in the input miss the floor. (A, using the helper)** Measured on G / S / C: yellow calendar 6.79 / 2.39 / 9.07; dark purple 2.88 / 9.27 / 2.48; mid blue 2.90 / 3.27 / 3.87. Recognised dates (`yellow` on `surface`) are 2.88 on S, computed. Captures `fantical-*-tag.png`, `-tag2.png`, `-tag3.png`. Source: `fantical/src/ui.rs` `readable_on_dark` (a fixed 50% blend) and `span_color`. Fix: replace `readable_on_dark` with the helper against `surface`, and use it for the span colours too.

**8. weather: night is lighter than day on dark schemes. (A)** Measured night / day: G `#32302f` on `#282828` (1.12), C 1.07, S darker as it should be (1.07). Past hours are fainter still (1.02 to 1.04). Before the migration night was darker than day. Capture `weather-*.png`. Source: `weather/src/ui.rs`, the `for (a, b) in night` loop, `t.surface.gamma_multiply(0.5)`. Fix without a new role: on a dark scheme (`t.dark`) shade the *daytime* with `surface` and leave night as `bg`; on a light scheme keep shading night. Use full-strength `surface` (1.27 / 1.14 / 1.15). It must be painted before the grid lines and still sit under the curve.

**9. weather: "Hazardous" (301+, `brown`) looks milder than "Unhealthy" (`red`), and like the orange band. (C)** brown against orange: 1.53 on G and the same hue; 1.01 in brightness on S and 1.14 on C, but there the hue is clearly different (magenta). Text contrast is fine (3.81 / 4.21 / 3.98) and the words name the band. Captures `weather-*-aqi120.png`, `-aqi180.png`, `-aqi350.png`; tile `t-aqi.png`. Source: `aqi_color`. Recommendation: use `red` (`error`) for 301+ too and let the word carry the difference. base16's brown has no dependable meaning.

**10. statusbar: the menu separator almost disappears. (A)** 1.27 / 1.14 / 1.15. Capture `barmenu-*.png`. Source: `statusbar/src/ui.rs` `menu`, `hline(… t.surface)`. Fix: `raised` (1.67 / 1.61 / 1.66).

**11. woodhouse: the dimming layer is a private copy of a Mocha colour. (C)** `SCRIM = from_rgba_premultiplied(7, 7, 11, 102)` in `woodhouse/src/ui.rs` is Mocha's crust at 40%. It looks right on all three schemes. Recommendation: `Color32::from_black_alpha(102)`, which is neutral and visually the same.

**12. theme-panel: the current scheme can end up inside the list's edge fade. (A, minor)** On S the saved row is scrolled to the very bottom and its lower half fades out (full-strength text is 3.10). Capture `theme-panel-solarized-light.png`. Source: `theme-panel/src/ui.rs` about lines 236 to 239, `scroll_to_me(None)`. Fix: `Some(Align::Center)` at least when the change comes from outside; check that arrow keys still feel right.

**13. An unfocused text field has the same fill as a button. (C)** Both are `surface`. Position, width and placeholder still tell them apart, and a focused field gets a clear accent outline. Weakest cases: activity-monitor's empty filter box beside its graph wells, and weather's place field beside its icon buttons. fantical's input already has a 1 px `raised` outline and is unmistakable. Recommendation: give the other plain fields that outline (blueferry, wifi, weather, activity-monitor). Not maccel's number fields: they are draggable values that turn into fields when clicked, and then show the outline.

**14. fantical: calendar colours come from the user and can vanish. (C)** A dark purple stripe is 1.30 on G and 1.57 on C; yellow is 1.58 on S. They are small marks beside readable text, and it was so before the migration. Recommendation: leave them, or pass them through the helper if Matt wants every stripe visible. The hovered event row is also very faint (`surface` at 50%, `fantical/src/ui.rs` about line 644); full `surface` would match other apps.

## The ten spots

1. **Things that sat below the background.** maccel graph: fine, the grid is clear against the graph (1.31 / 1.42 / 1.44). activity-monitor header: wells read as wells. weather night: wrong on dark schemes (8). Fields against buttons: see 13. notifications: cards separate from the panel by fill and outline; action buttons are clear at rest, and hovering adds a visible outline without a fill change, which is enough.
2. **Text on selected or hovered rows.** See 1, 2, 3. Plain `text` on `raised` passes everywhere (5.14 / 3.10 / 3.06). Rows that hover with `surface` (weather, wifi, activity-monitor, theme-panel) read fine apart from the CPU cell.
3. **`faint` as text.** See 4.
4. **301+ air quality.** The live data was only 56 (Moderate), so I replayed it with 120, 180 and 350. See 9.
5. **fantical `#tag`.** See 7.
6. **statusbar on S.** Dimmed date 3.45, notification count 3.45 in do-not-disturb and accent otherwise, weather item with data: all readable. Menu separator: 10. The open menu and the hover preview both repainted while held open across all three switches.
7. **The three apps moved to egui 0.38.** Nothing odd in text, arrows, ticks, lock, gear or ellipsis glyphs at 2x beside maccel-panel. fantical uses Noto Sans, as its source intends. I did not compare against 0.37 builds.
8. **theme-panel.** Focusing another window closed it, the process ended, and the choice made with the arrow keys stayed. The toggle script opened, closed and reopened it. Escape after a change restored the previous scheme and closed.
9. **Leftovers.** See 5 and 11. No shadow or outline looked wrong on S. App icons are the apps' own artwork; one KDE icon has near-black parts that vanish on dark schemes, which is the icon's fault.
10. **fantical's ignored tests.** Run, 50 of 50 passed (2 clock, 22 sync, 15 and 11 in the other two files). They start their own off-screen sway through `~/agent-desktop` and refuse to run elsewhere. That tool would start a stock session bus, which can launch installed services, so I put a `dbus-run-session` wrapper using `test-bus.conf` first on PATH.

## D1: an inset role darker than the background? No.

- The only spot where direction matters is weather's night shading, and `t.dark` plus the existing roles fixes it (8).
- maccel's graph, the wells and the cards work as slabs of `surface`. A field needs an outline, not a darker fill (13).
- One darkening step does not suit all schemes. Darkening `bg` by 15% gives 1.08 on G, 1.41 on S and 1.03 on C: invisible on the dark ones, nearly as strong as `raised` on the light one. On S it also drops `dim` to 2.44 and `blue` to 2.41. Even 25% gives only 1.13 on G and 1.06 on C, less than `surface` already gives (1.27, 1.15).

## D2: a helper at the call sites, not a stricter floor everywhere.

Flooring every role against `raised` too would change 263 of 330 role colours over the 33 schemes, and all 10 on both S and C, to fix a handful of places. Computed effect:

| | Role | now | with the stricter floor | on `bg` | on `raised` |
|---|---|---|---|---|---|
| G | dim | `#928574` | `#a69984` | 4.09 to 5.27 | 2.45 to 3.16 |
| G | red | `#fb4934` | `#fb6950` | 4.29 to 5.08 | 2.56 to 3.04 |
| G | brown | `#d65d0e` | `#df823c` | 3.81 to 5.19 | 2.28 to 3.11 |
| S | yellow | `#aa8303` | `#756813` | 3.27 to 5.20 | 2.03 to 3.23 |
| S | blue | `#268bd2` | `#1a6da1` | 3.41 to 5.20 | 2.12 to 3.23 |
| C | blue | `#576ddb` | `#7485e0` | 3.91 to 5.23 | 2.36 to 3.16 |

On G the other seven roles would not change, but Gruvbox's red, the most visible one, would, along with `dim` everywhere. The helper leaves G exact except on selected rows, where only `dim`, `red` and `brown` shift.

Shape: `Palette::on(fill, colour) -> Color32`, the existing `toward` loop with `fill` in place of `bg`. Step toward base07, as the current floor does, so the palette must keep base07. Stepping toward `text` also passes everywhere but loses the hue: on C all hues but green and cyan become plain grey. base07 on `raised` is at least 6.07 in every scheme, so the helper always succeeds for `bg`, `surface` and `raised`.
Call sites: the seven in finding 2 (plus Power off), and 3, 6 and 7.

## Not captured or not verified

- Bluetooth switched off, and power-button's disabled rows: both need real system state changed or faked (`/sys/class/rfkill`, logind). Wi-Fi's off switch uses the same colours and reads fine.
- statusbar: tray menus with disabled entries, rearrange mode, a second visible workspace, offline network. activity-monitor: the detached column.
- woodhouse: emoji, file, calculator and session-command rows. blueferry: pairing screens past the first.
- volume-panel opened only 174 px tall here and I resized it by hand. The installed pre-theme build does the same in this sway, so it is not from this work; I did not check it on the live session. Its "…" buttons also step rightward row by row; not a colour matter.
- 30 other schemes were computed, not looked at.

## Cleanup

Started pids are listed in `T/pids` (sway 185663, bus daemon logged as 185655, themed, fake_sunsetr, weatherd, fake daemons, notifications, statusbar, woodhouse, two alacritty, the popups, seven load generators, notify-send). `wl-copy` was started by hand and not logged. After `T/stop.sh`, which also scans for any process whose environment names the headless directory:
- `pgrep -af '\.worktrees/theme-system'`: no output
- `pgrep -af 'scratchpad/t14'`: no output
- `pgrep -af 'rustop-theme-t14|rt14f'`: no output
The fantical suite reported "agent desktop stopped (5 processes ended)" and removed its directory. The live woodhouse, notifications, statusbar and weatherd are still running. `~/.local/state/rustop` and `~/.config/rustop` do not exist. `git status` in the worktree is clean.
