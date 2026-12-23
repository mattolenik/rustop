# Theme system for rustop: design (milestone 1)

Date: 2026-12-22. Status: approved by Matt on 2026-12-22. This is milestone 1 of 4; the later
ones are outlined under "Later milestones" and each gets its own design when its turn comes.

## Intent

Matt wants the rustop apps to feel like one integrated, consistent product. Today each of the
14 apps carries its own copy of `src/theme.rs` with Catppuccin Mocha written in as compile-time
constants, under two different naming styles. This work replaces those copies with one shared
theme layer built on the base16 standard, ships a set of base16 schemes, adds an app for
choosing one, and makes a choice repaint every running rustop app at once.

## Goals

- One shared library that every app takes its colours, egui visuals and font from.
- One colour vocabulary across all apps.
- Schemes are standard base16 files. Built in: the five families Matt named (Gruvbox, Twilight,
  Tomorrow, Solarized, Atelier), 33 schemes, listed under "Schemes shipped". Any other base16
  file can be dropped into a folder and used.
- Every scheme is readable: no text falls below 3:1 contrast, even where the scheme's exact
  colours would (Matt's decision).
- A theme daemon, `themed`, that handles theme control: it is the one thing that changes the
  theme, and the picker and scripts ask it to (Matt's decision). It runs as a systemd user
  service and is ready before the statusbar starts (Matt's decision).
- A picker app, `theme-panel`.
- Switching applies to every running themed app without a restart, and to apps started later.
- Light schemes work, not only dark ones.
- Default scheme out of the box: Gruvbox (Matt's decision). The bar's background follows the
  scheme's background instead of being black (Matt's decision).

## Non-goals

For this milestone. Two of them are later milestones, as marked.

- Theming anything outside this repo: sway borders, the terminal, rofi, yambar. GTK and Qt
  apps are milestone 4.
- Per-app overrides, custom colours beyond the 16 base16 slots, base24, a scheme editor.
- Switching by time of day (milestone 2) or following a system light/dark setting.
- A bar icon for the picker; a type-to-filter box in the picker.
- Watching the user's scheme folder for new files while an app runs.
- Retaking the README's existing screenshots under the new default.
- Editing Matt's live sway config. The README gets the lines; he adds them.

## Anti-goals

These would make the result a failure even if it works:

- Two apps that look different from each other under the same scheme.
- A switch that needs any app restarted.
- Any idle CPU cost: no polling, no timers. The apps are near-zero idle CPU today.
- An app that needs `themed` running in order to have colours. Apps read the saved file; a
  daemon that is down or slow may stop switching, never colours.
- An app keeping a private copy of palette values after this lands.

## Constraints

- The repo is 14 independent Cargo projects, not a workspace. Each has its own `Cargo.lock` and
  `target/`. The root `Makefile` treats every folder with a `Makefile` as a project and calls
  its `build`, `test` and `install` targets. `install` uses `cargo install --locked`, so every
  app's `Cargo.lock` must be regenerated and kept current once it gains the new dependency.
- Eleven apps are eframe apps. Three (statusbar, notifications, woodhouse) use egui directly on
  their own Wayland event loop, and the statusbar has two egui contexts (bar and popup). They
  are not woken by `ctx.request_repaint()`; each has its own wake-up (a channel message, a
  calloop `Ping`).
- activity-monitor, fantical and wifi-panel are on eframe 0.37; the other eleven are on 0.38.
  A shared crate that names egui types needs one version.
- All 14 apps already depend on `libc`. None of the 14 may gain a new third-party dependency
  for this work (no `notify`, no YAML crate), and `rustop-theme` depends on `egui` and `libc`
  only. The two new projects, `themed` and `theme-panel`, may use `serde_json`, which seven
  apps already use, for the socket protocol.
- Matt's `~/.config/systemd/user` is a symlink into `~/.dotfiles`, so `make install` does not
  install unit files; `weatherd.service` is already a manual step in the README for the same
  reason.
- The build never starts, enables or installs `themed` on the live session. It is tested with
  a scratch `XDG_RUNTIME_DIR` and `XDG_STATE_HOME`.
- Testing rules from `statusbar/AGENTS.md`, which apply to this work unchanged:
  - "Matt's live bar runs on his real sway. Test anything that draws, clicks, or places windows
    off screen, on the headless sway from `scripts/headless`. Never move his cursor or click on
    the live session, `swaymsg seat … cursor` included."
  - "Run every headless bar on a private bus."
  - "If `scripts/headless env` fails, the headless sway is gone: stop there, or `grim` and
    `swaymsg` fall through to the live session."
  - "Don't `pkill -f` a pattern containing `statusbar-headless`."
  - Set `STATUSBAR_HEADLESS_DIR` to a directory of your own under `/run/user/$UID`.
  - A private `dbus-daemon --session` starts installed services; use
    `blueferry-panel/scripts/test-bus.conf`, which has no service directories.
- Every test and every headless run sets `XDG_STATE_HOME` and `XDG_CONFIG_HOME` to a scratch
  directory. The saved-choice file is shared by the whole desktop, so a test that writes the
  real one would change Matt's live session once the new binaries are installed.
- Files under `~/.config` on this machine are often symlinks into `~/.dotfiles`. The
  saved-choice file therefore lives in the state directory, not the config directory, and is
  never a symlink the code has to write through.

## Approaches

How a running app learns that the scheme changed. All three share the saved-choice file,
because most popups are started fresh on each open and must read the choice at startup anyway.

1. **Watch the saved-choice file with inotify (chosen).** Each app has one thread blocked in
   `read()` on an inotify descriptor. The picker only writes the file. Nothing to register,
   nothing to clean up after a crash, and `echo <name> > file` from a script switches the whole
   desktop. Cost: about 40 lines of `libc` inotify code, written once in the shared crate.
2. **Named pipes (Matt's first suggestion).** One pipe cannot broadcast, so each running app
   creates its own pipe in a runtime folder and the picker writes to all of them. Works, and
   could carry other commands later. Cost: a pipe folder, stale pipes from crashed apps, and a
   picker that must enumerate apps; a plain `echo` to the file would no longer switch.
3. **`SIGUSR1` to every rustop process.** Least code, but finds processes by name and carries
   no message.

Dropped earlier: a D-Bus signal (only two apps link zbus) and a theme daemon (a new
always-running process doing what a file does).

Matt picked 1. Reason: same result as pipes with fewer moving parts; pipes would only pay off
if the apps were going to take other commands, and none are planned.

**The daemon, decided afterwards.** When the later milestones were added (auto mode, import,
matching other toolkits), Matt asked for a theme daemon from milestone 1, because those need
something that acts when no rustop app is in use. Two ways to fit it in:

1. **The daemon controls; apps still read the saved file (chosen).** `themed` is the only
   writer of the saved choice and takes requests on a socket. Apps read and watch the file
   exactly as in approach 1 above. If `themed` is down, apps still start with the right
   colours; only switching is unavailable.
2. **The daemon is the source; apps connect to it.** Each app asks `themed` for its colours at
   startup and holds a connection for changes; the watcher goes away. One channel for
   everything, but every popup pays a round trip before its first frame, and every app needs a
   fallback for a daemon that is down.

Matt picked 1. Reason: the daemon gets all the control, and a daemon failure cannot take
colours away from the apps.

## Design

### The shared crate: `rustop-theme/`

A library crate at the repo root, depended on by path (`rustop-theme = { path =
"../rustop-theme" }`). It depends on `egui` 0.38 and `libc` only. It gets a `Makefile` with
`build`, `test` and an `install` that does nothing, so the root targets keep working.

activity-monitor, fantical and wifi-panel move to eframe 0.38 as part of this work.

It owns four things:

**1. Schemes.** A scheme is a base16 YAML file with a display name, an author and
`base00`…`base0F` as six hex digits. Two layouts exist and both must load: the current one
(`name:`, colours indented under `palette:`, as the shipped files use) and the older one
(`scheme:`, colours at the top level, as most files found in the wild use). Both are
`key: "value"` lines, so the crate parses them by hand, ignoring indentation: tolerate quotes,
a leading `#`, trailing comments, blank lines and keys it does not know (`system`, `variant`,
`palette`); take the display name from `name` or `scheme`; reject a file that lacks any of the
16 colours. Dark or light is computed from the colours, not read from `variant`. A scheme's id is its file name without the extension,
for example `gruvbox-dark-medium`.

- Built-in schemes live as upstream files in `rustop-theme/schemes/*.yaml` and are compiled in
  with `include_str!` through one hand-written table. A test asserts the table and the folder
  list the same files and that every one parses.
- User schemes are `*.yaml` files in `$XDG_CONFIG_HOME/rustop/themes/` (default
  `~/.config/rustop/themes/`). A user file with the same id as a built-in wins. A file that
  fails to parse is skipped with one line on stderr.

**2. The palette.** One `Copy` struct, the only colour vocabulary in the repo:

| Name | From | Used for |
|------|------|----------|
| `bg` | base00 | window and panel fill, the bar's background, text on an accent fill |
| `surface` | base01 | resting widgets, separators, inset fields |
| `raised` | base02, adjusted | hover, selection, active widgets, the bar's lines |
| `faint` | base03 | disabled items, placeholders, quiet borders |
| `dim` | midpoint of base03 and base04, adjusted | secondary text |
| `subtle` | base04 | text one step below normal |
| `text` | base05 | normal text |
| `red` `orange` `yellow` `green` `cyan` `blue` `purple` `brown` | base08…base0F, adjusted | hues, for things like calendar colours and weather |
| `accent` `warn` `error` `ok` | `blue` `yellow` `red` `green` | meaning; apps use these wherever the colour carries meaning |
| `dark` (bool) | base00 darker than base05 | picks egui's dark or light starting visuals |

`dim` is a blend because base03 alone is too faint for text in several schemes (Gruvbox's is
about 2.6:1 on its background) and base04 alone is nearly the same as normal text.

**The readability floor.** Used exactly as base16 assigns them, many schemes are hard to read:
the design's reviewer computed normal text on base02 at 2.0–2.7:1 in all 20 Atelier schemes
and both Solarized ones, and yellow or green as text on light backgrounds as low as 1.6:1.
Matt chose readable over exact. The rule, applied once when a palette is built from a scheme:

- A colour is changed only if it would fall below 3:1 (WCAG contrast ratio); otherwise it is
  the scheme's exact colour.
- `dim`, `subtle` and each hue are checked against `bg`. One that misses is moved in small
  steps toward base07, the scheme's own far end from its background, until it passes.
- `raised` is checked against `text`. If it misses, the fill moves toward `bg` until `text` on
  it passes. `surface` is checked the same way.
- Text drawn on a hue fill uses `bg`, which the hue-against-`bg` check already covers.

A test asserts, for every built-in scheme: `text`, `subtle`, `dim` and all eight hues against
`bg`, and `text` against `surface` and `raised`, are each at least 3:1. The test also prints
which colours were adjusted in which scheme, so the cost in fidelity is visible. The builder
reports any scheme that cannot reach the floor.

How today's names map (the builder checks each use, since a few are used loosely):

| Today | Becomes |
|-------|---------|
| `BASE`, statusbar/woodhouse `DARK`, `BG` | `bg` |
| `MANTLE`, `CRUST`, `SURFACE0` | `surface` |
| `SURFACE1`, `LINE` | `raised` |
| `SURFACE2` | `faint` |
| `OVERLAY0`, `DIM` | `dim` |
| `SUBTEXT1` | `subtle` |
| `TEXT` | `text` |
| `BLUE`, `ACCENT` | `accent` where it means "active/selected", else `blue` |
| `YELLOW`, `WARN` | `warn` or `yellow` |
| `RED`, `URGENT` | `error` or `red` |
| `GREEN` | `ok` or `green` |
| `PEACH` | `orange` |
| `MAUVE` | `purple` |
| `MAROON` | `red` or `brown`, by how weather uses it |

**3. The saved choice.** One file, `$XDG_STATE_HOME/rustop/theme` (default
`~/.local/state/rustop/theme`), holding a scheme id on one line. A missing file, an empty
file or an unknown id means the default, `gruvbox-dark-medium`, with no error shown. The crate
writes it atomically (temp file in the same folder, then rename) and creates the folder when
needed.

**4. Applying and watching.** The public surface, roughly:

```rust
pub fn cur() -> Palette;                    // the current palette; cheap, call per frame
pub fn apply(ctx: &egui::Context);          // visuals from cur() + the MesloLGM Nerd Font
pub fn watch(on_change: impl Fn() + Send + 'static);  // start the watcher thread
pub fn init(ctx: &egui::Context);           // load + apply + watch, for eframe apps
pub fn schemes() -> Vec<Scheme>;            // built-in and user schemes, for the picker
pub fn current_id() -> String;
pub fn set(id: &str) -> std::io::Result<()>;  // write the saved choice; called by themed only
```

- `apply` builds the visuals exactly as `sway-widget/assets/theme.rs` does today, starting from
  `Visuals::dark()` or `Visuals::light()` by `Palette::dark`, with the role names in place of
  the Catppuccin ones. The font is loaded once, not on every switch.
- `watch` starts one thread that watches the state folder (not the file, so both a rename and
  an `echo >` are seen) for `IN_CLOSE_WRITE | IN_MOVED_TO` on the file's name, re-reads the
  choice, replaces the global palette, then calls `on_change`. It blocks in `read()`; it never
  polls.
- `init` is `watch` with an `on_change` that re-applies visuals to the context and calls
  `ctx.request_repaint()`. That is all an eframe app needs: one call at startup.
- The three own-loop apps call `apply` and `watch` themselves. Their `on_change` re-applies to
  each of their contexts (two in the statusbar) and wakes their loop the way they already do
  for other background events.

### Moving the apps over

For each of the 14 apps:

- Delete the palette constants and the `apply` function from `src/theme.rs`. Where nothing else
  is left the file goes; app-specific constants such as the statusbar's `FONT_SIZE` stay.
- Replace the 245 `theme::NAME` uses with the palette (`let t = rustop_theme::cur();` then
  `t.accent`). Colours can no longer be `const`.
- Remove colours written outside the theme files: woodhouse's `SURFACE0` in `src/ui.rs`, and
  the statusbar's black background. Woodhouse's translucent `SCRIM` stays a fixed dark veil in
  both modes. The other `Color32::from_…` uses outside theme files are pixel data, not theme
  colours, and stay.
- Anything that bakes a colour into a texture or stores a `Color32` in a struct across frames
  must be rebuilt or re-read on change. The builder audits each app for this.
- Tests that assert specific Catppuccin values are updated.
- Check each app on the headless sway under one dark and one light scheme. Light schemes have
  never been run in these apps, so expect per-app fixes (shadows, icon tints, text drawn on
  fills).

### The daemon: `themed/`

A new project laid out like `weather/` with its daemon: a library half with the socket
protocol for clients (`themed::proto`), the `themed` binary, `systemd/themed.service`, an
`API.md` written like `weather/API.md`, and a `Makefile`. It depends on `rustop-theme` and
`serde_json`.

What it does in this milestone:

- **At startup:** takes a single-instance lock (`$XDG_RUNTIME_DIR/themed.lock`; a second
  `themed` exits with status 0), reads the saved choice, and if the file is missing, empty or
  names no known scheme, writes the default. It then binds its socket, removing a stale socket
  file left by a crash, and only then tells systemd it is ready. So once `themed` is ready the
  saved choice is valid, which is the point of starting it before the bar.
- **Requests,** in the same transport as `weatherd`: a Unix stream socket at
  `$XDG_RUNTIME_DIR/themed.sock` (`/tmp/themed.sock` when the variable is unset), one JSON
  object and `\n` per connection, one JSON line back, a 4096-byte request limit and 5 s
  timeouts.

  | Request | Does | Reply |
  |---|---|---|
  | `{"get":"current"}` | Reports the scheme in use | `ok`, `id`, `name`, `dark` |
  | `{"set":"<id>"}` | Makes that scheme the saved choice | `ok`, `id`, `name`, `dark` |
  | `{"list":"schemes"}` | Lists built-in and user schemes | `ok`, `schemes`: array of `{id, name, dark}` |

  Errors are `{"ok":false,"error":"<message>"}`. An unknown id is `no scheme "<id>"` and
  changes nothing. A malformed line is `bad request: <detail>`; an oversized one is
  `request too long`.
- **Idle:** it blocks in `accept()`. No timers and no polling in this milestone.

It does not push anything to apps. They learn of a change from the file, as before.

**Ready before the bar.** Matt's reason: with auto mode (milestone 2), logging in at a
different time of day would otherwise show the wrong theme briefly until `themed` starts and
corrects it. Two parts make the order a guarantee:

- The unit is `Type=notify`. `themed` sends `READY=1` to `$NOTIFY_SOCKET` itself (a datagram
  write; no library), after the saved choice is valid and the socket is bound.
  `TimeoutStartSec=5`, so a `themed` that hangs cannot hold the bar back for long.

  ```ini
  [Unit]
  Description=Theme control for the rustop apps

  [Service]
  Type=notify
  ExecStart=%h/.local/bin/themed
  TimeoutStartSec=5
  Restart=on-failure
  RestartSec=5

  [Install]
  WantedBy=default.target
  ```
- The bar's line in the sway config starts it and waits, then starts the bar whether or not
  that succeeded:

  ```
  exec sh -c 'systemctl --user start themed.service; until /home/matt/.local/bin/statusbar; do sleep 2; done'
  ```

  The README gives this line; Matt puts it in his sway config.

The saved-choice file is for reading. Writing it by hand still repaints the rustop apps in this
milestone, but it goes around `themed`, which later milestones rely on, so the documented way
to switch from a script is a `set` request.

### The picker: `theme-panel/`

A popup built like the other panels (same single-instance lock, toggle script
`theme-panel-toggle`, close-on-blur behaviour, `Makefile`).

```
┌ Theme ───────────────────────────────┐
│ Dark                                 │
│ ● Gruvbox dark, medium    ▇▇▇▇▇▇▇▇   │
│   Gruvbox dark, hard      ▇▇▇▇▇▇▇▇   │
│   Tomorrow Night          ▇▇▇▇▇▇▇▇   │
│   …                                  │
│ Light                                │
│   Solarized Light         ▇▇▇▇▇▇▇▇   │
│   Atelier Dune Light      ▇▇▇▇▇▇▇▇   │
└──────────────────────────────────────┘
```

- A scrolling list in two groups, Dark and Light, sorted by name. Each row shows the scheme's
  display name and a strip of its eight hues on its own background. The dot marks the saved
  choice.
- Arrow keys or a click apply that scheme at once with a `set` request to `themed`. The picker
  lists schemes and reads the current one through the crate, and repaints through the same
  watcher as every other app, so the dot also follows a change made from outside.
- If `themed` cannot be reached, the list still shows and a line at the top says
  "themed isn't running"; choosing does nothing.
- Escape restores the scheme that was saved when the picker opened (a `set` request), then
  closes. Closing any
  other way keeps the current one.

### Schemes shipped

Matt named five upstream repos (dawikur/base16-gruvbox-scheme, hartbit/base16-twilight-scheme,
clach04/base16-tomorrow-schemes, mk12/base16-solarized-scheme,
atelierbram/base16-atelier-schemes). Three of them state no licence, and the Tomorrow repo is
a working folder: 7 of its 16 files hold `FIXME` instead of colours and several others are
duplicates. Matt therefore chose to take the same five families from the maintained base16
collection, https://github.com/tinted-theming/schemes (folder `base16/`, branch `spec-0.11`),
which is MIT-licensed ("Copyright (c) 2022 Tinted Theming"). The 33 files:

- Gruvbox (7): `gruvbox-dark-hard`, `gruvbox-dark-medium`, `gruvbox-dark-pale`,
  `gruvbox-dark-soft`, `gruvbox-light-hard`, `gruvbox-light-medium`, `gruvbox-light-soft`.
  These are the seven the originally named Gruvbox repo has. The collection's other Gruvbox
  files (`gruvbox-dark`, `gruvbox-light`, `gruvbox-dark-medium-forest`, `gruvbox-material-*`)
  are not shipped.
- Twilight (1): `twilight`.
- Tomorrow (3): `tomorrow`, `tomorrow-night`, `tomorrow-night-eighties`.
- Solarized (2): `solarized-dark`, `solarized-light`.
- Atelier (20): `atelier-{cave,dune,estuary,forest,heath,lakeside,plateau,savanna,seaside,sulphurpool}`
  and each with `-light`.

Matt asked that an agent do the extraction when the schemes are coded up. That agent clones
the collection into its own empty scratch directory, treats the contents as untrusted data
(reads the YAML, runs nothing from the clone), copies the 33 files unchanged into
`rustop-theme/schemes/`, and reports for each: id, display name, dark or light, and the commit
it came from. It copies the collection's `LICENSE` to `rustop-theme/schemes/LICENSE` and notes
the source and commit beside it, since this repo is AGPL and the schemes are MIT.

### Documentation

- README: a section for the theme system and `theme-panel` (what it does, where the saved
  choice and user schemes live, switching from a script with a `set` request), rows in the
  products table for `themed` and `theme-panel`, the picker's sway binding and `for_window`
  lines, the bar's new sway line that waits for `themed`, the manual step that installs and
  enables `themed.service`, and one screenshot of the picker.
- `themed/API.md`, modelled on `weather/API.md`.
- `sway-widget/SKILL.md` and `sway-widget/assets/theme.rs`: a new widget depends on
  `rustop-theme` and calls `init`; the Catppuccin wording goes.
- Per-project READMEs that name Catppuccin are corrected.

### Tests

In `rustop-theme`:

- parser: both layouts (`name` + `palette:` and `scheme` + top-level), quoted and unquoted
  values, `#` prefix, unknown keys ignored, a missing slot rejected;
- every built-in parses; the table matches the folder;
- dark/light detection on a known dark and a known light scheme;
- saved choice: missing, empty and unknown fall back to the default; `set` then read returns
  the id;
- watcher: in a temp directory, both a rename and a plain overwrite call `on_change` and change
  `cur()`;
- the readability floor across all built-ins, as described under "The readability floor";
- a scheme already above the floor comes through with its exact colours.

In `themed`:

- protocol against a served socket in a temp directory: `get`, `set`, `list`, an unknown id,
  a malformed line, an oversized line;
- startup repairs a missing, an empty and an unknown saved choice, and leaves a valid one
  alone;
- `set` changes the saved file and a following `get` reports it;
- a stale socket file is replaced; a second instance exits with status 0;
- with `NOTIFY_SOCKET` pointing at a test datagram socket, `READY=1` arrives, and only after
  the saved file is valid and the socket accepts a connection.

Across the repo: `make test` passes; on the headless sway, the bar and one popup are captured
under a dark and a light scheme, and again after a switch made while they are running.

## Changes made during the build (2026-12-22)

Decided by the controller while executing the plan, from review findings and from captures of
every app under three schemes. Each is recorded with its reason in the build ledger. Matt has
not yet seen these.

- **`strong`, one more palette role.** It is base07, unadjusted: the scheme's furthest shade
  from its background. egui's strong text (headings) uses it; before, headings were stock
  white or black. It is also the shade the readability floor steps toward.
- **`Palette::on(fill, colour)`.** The floor keeps text roles readable on `bg` only, but apps
  also draw coloured and dim text on `surface` and `raised` (hovered and selected rows). `on`
  returns the colour unchanged when it already reaches 3:1 on that fill and otherwise steps it
  toward `strong`. Apps call it at those places. The alternative, flooring every role against
  `raised` as well, would have changed 263 of the 330 role colours across the 33 schemes,
  including Gruvbox's red and `dim` on the default scheme.
- **No shade darker than the background.** Catppuccin's `MANTLE` and `CRUST` have no base16
  counterpart, and all map to `surface`. A derived darker shade was considered and rejected:
  one darkening step is invisible on dark schemes and too strong on light ones. Where an app
  used two of those shades side by side, one moved to a neighbouring role. Plain text fields
  get a 1 px `raised` outline, because fields and buttons now share a fill. Weather shades the
  daytime on dark schemes and the night on light ones.
- **The shared visuals set more than the old per-app code did:** the text cursor does not blink
  (nine apps had turned it off themselves to idle at zero CPU), and widget marks, open
  drop-down fills, the text cursor, placeholder text and selected text take scheme colours in
  place of egui's stock greys.
- **`faint` is not a text role.** It has no contrast guarantee; text that used it now uses
  `dim`.
- **Starting order:** every app starts its watcher before applying visuals, so a change landing
  in between is not missed. The watcher also notices the saved file being deleted.
- **Weather's 301+ air-quality band is `red`,** like the 151–200 band. It was `MAROON`; base16's
  brown reads milder than red in Gruvbox. The band's name tells them apart.
- **activity-monitor's CPU cell** chooses its text ink by contrast and adjusts the fill so the
  ink reaches 3:1; the old 50% switch was tuned to Catppuccin.
- **`themed`: second instance.** As specified, a second `themed` exits with status 0. Under the
  `Type=notify` unit that counts as a failed start, so if a hand-started `themed` holds the
  lock, systemd retries the unit every 5 s until it is stopped. Left as specified; open for
  Matt to decide.
- **Outlines too.** Hovered, pressed and open widget outlines and the window outline take scheme
  colours; egui's stock greys had shown through.
- **`rustop_theme::set` and `find` were removed.** Nothing called them: `themed` validates the
  id and writes the file itself. The public surface listed under "Applying and watching" is
  otherwise as built.
- **User scheme files over 64 KiB are skipped,** so a large file misnamed `.yaml` cannot stall
  every app while it is read.
- **The watcher also notices the saved file being moved away,** not only deleted.
- **A standing test rule, now in `statusbar/AGENTS.md`:** the headless sway isolates the runtime
  folder but not the state folder, so `XDG_STATE_HOME` and `XDG_CONFIG_HOME` must point at
  scratch directories before anything is started there, or a test `themed` switches the live
  desktop.
- **The picker is 400 px wide** (a scheme name was cut off at 360) and needs a sway
  `for_window` rule for `me.olenik.theme-panel` (floating, 400x640), which the README gives.

## My calls (not yet agreed by Matt)

- "Gruvbox" as default means `gruvbox-dark-medium`.
- Which seven Gruvbox files ship, and that Tomorrow is the collection's three.
- The 3:1 floor's mechanics: which colours are checked against which, and that a failing colour
  moves toward base07 (or the fill toward `bg`).
- The parser accepts both base16 file layouts.
- Catppuccin Mocha is not shipped. It was not on the list; its base16 file can be dropped into
  the user folder.
- The names in the palette table, and `dim` being a blend.
- Three apps move to egui 0.38.
- User schemes folder, and its location.
- The picker's keys (arrows apply, Escape reverts) and its Dark/Light grouping.
- `themed` as its own project with a client library, JSON lines like `weatherd`, and the three
  requests `get`, `set` and `list`.
- `TimeoutStartSec=5`, and that the bar starts even when `themed` fails to.
- No command-line client for `themed`; scripts use `socat` as they do for `weatherd`.
- The picker does nothing, with a message, when `themed` is down (no direct write).

## Left to the builder

- The order of work. Suggested: the crate, then power-button as the pattern (it is the
  smallest), then the other eframe popups, then the three own-loop apps, then `theme-panel`,
  then documentation.
- The exact Rust signatures, how the global palette is stored, and the inotify details.
- How each own-loop app wakes its event loop from `on_change`.
- Per-app fixes found under light schemes.
- The step size used when a colour is moved to meet the readability floor.

## Later milestones

Added by Matt on 2026-12-22, to be built in this order after milestone 1. Nothing here is
designed yet; these are his requirements as stated, plus what is already known to bear on them.

**Milestone 2: auto mode.** Switch between a light and a dark scheme with day and night, taking
day/night from weatherd (`weather/API.md`: `current.is_day`, and `daily[].sunrise`/`sunset` in
the watched place's local time).

**Milestone 3: import from other desktop environments.** Pull the theme from other desktops
that may be configured on the system (KDE, GNOME, COSMIC and other popular ones). An Opus agent
researches the ten most popular desktop environments and which of them it is feasible to import
colours from; the report is `docs/superpowers/research/2026-12-22-desktop-theme-sources.md`.
Where a desktop provides fewer than 16 colours, the rest are extrapolated.

**Milestone 4: theme other toolkits to match.** Make Qt, GTK and other toolkits follow the
rustop scheme, because someone who switches to rustop still runs apps from other desktops and
wants them to match. If the rustop scheme was imported from, say, KDE/Qt, do not generate a new
KDE/Qt theme: switch that toolkit to the theme it was imported from. In every other case,
generate a theme for the toolkit on demand.

Decided by Matt on 2026-12-22: milestone 4 does not export to GTK 3. A GTK 3 theme is one
stylesheet and most, including the Materia theme selected on his machine, write their colours
in as literal values, so they cannot be recoloured without switching to or generating a whole
theme.

What milestone 1 already leaves room for, and what it does not:

- The saved-choice file stays one scheme id that every app reads. Auto mode and imports change
  which id is written, not how apps read it.
- An imported scheme is an ordinary base16 file in the user's scheme folder. The parser ignores
  keys it does not know, so a file can record where it was imported from; milestone 4 needs
  that record.
- Milestones 2 and 4 each need something to act at a moment no rustop app is being used:
  at sunrise and sunset, and whenever the scheme changes. `themed` is that actor. It is in
  milestone 1 so that the control path (socket, single writer, ready before the bar) exists
  before those features need it.

