# Woodhouse — design

A lightweight Alfred-style launcher and window switcher for Matt's sway desktop, replacing
rofi there. Lives in `~/widgets/woodhouse`. Date: 2026-12-08.

## Why

Rofi does the job but sits outside the egui widget family (statusbar, fantical, …): it can't
show live window thumbnails, can't bring an already-running app forward instead of starting
a second copy, and its window switcher is a text picker, not macOS-style hold-and-release.
Woodhouse keeps everything rofi does for Matt today and adds those.

## Goals

Everything the sway/rofi setup does today **except the power menu** (that stays rofi):

1. **Apps** — fuzzy search over `.desktop` entries with icons, ranked by use.
2. **Run** — commands on `$PATH`; Ctrl+Enter runs the typed text verbatim.
3. **Web** — DuckDuckGo in Firefox (`https://duckduckgo.com/?q=<percent-encoded>`, bangs
   like `!w`, `!aw`, `!yt` pass through). A permanent "Search the web" row; when nothing
   else matches it is the only row and selected, so Enter searches.
4. **Window switcher** on Alt+Tab, now with **live thumbnails** and **hold-and-release**.

New behaviour:

5. **Launching a running app focuses it** instead (its most recently used window); a hidden
   scratchpad window is brought out (`[con_id=N] scratchpad show`). Shift+Enter starts a new
   instance anyway.
6. **Live thumbnail beside the list**: when the selected row is a running app or a window,
   the right side of the card shows that window's live capture.
7. Pops up **centered on the output under the cursor**.

## Non-goals

- Power menu (statusbar's power button keeps calling `powermenu.sh`).
- labwc: it keeps rofi and yambar's `rofi -show combi` (Woodhouse needs sway IPC).
- Alfred extras not asked for: calculator, clipboard history, snippets, workflows, file
  search, plugins, configurability, desktop-entry Actions.
- Rofi's mode tabs (Ctrl+Tab Apps → Web → Run): replaced by one merged list.
- Importing anything from rofi (Matt, 2026-12-08): usage and query history start empty.

## Anti-goals (failure even if it "works")

- Noticeable delay between keypress and the card appearing (rofi is near-instant).
- CPU while hidden beyond handling sway/inotify events; full-size capture buffers or GPU
  textures held while hidden (one-shot cache captures allocate and free within the capture).
- Alt+Tab that doesn't go to the *previous* window on a quick tap.
- Losing typed text or launching something other than the highlighted row.

## Constraints

- swayfx 0.6.1 (sway 1.12, wlroots 0.20), one 5120×1440 output today (`HDMI-A-1`), scale 1, AMD Navi 10.
  `focus_follows_mouse no`, so the focused output and the cursor's output can differ once
  there are two.
- Widget conventions from the `sway-widget` skill: Rust 2024, Catppuccin Mocha, MesloLGM
  Nerd Font, single instance via `flock` on `$XDG_RUNTIME_DIR/woodhouse.lock`, never block
  the UI thread, never panic on data files, ~0 % idle CPU, minimal dependencies (each with
  a reason), install with `cargo install --path . --root ~/.local`.
- sway's `exec` PATH lacks `~/.local/bin` (the statusbar exec line uses an absolute path).

## Approaches considered

1. **Resident process on the statusbar's stack** — chosen by Matt (2026-12-08). Runs as a
   systemd user service started by sway, stays running; `woodhouse apps` / `woodhouse windows` tell it to show. Layer-shell
   overlay like rofi (covers fullscreen windows, never appears in its own window list),
   instant to appear, tracks sway focus events for a true most-recent window order. Reuses
   the statusbar's capture, icon and sway code. Cost: ~35 MB RAM held.
2. **Inside the statusbar process.** Least code, no extra process; rejected because a
   launcher bug takes the bar down and Woodhouse isn't its own thing.
3. **Per-launch eframe popup like fantical.** Rejected: eframe can't use the statusbar's
   capture path (thumbnails would need a separate Wayland connection and CPU downscaling),
   cold start ~70 ms+ every time, no focus history for Alt+Tab, hides behind fullscreen.

## Decided

### Stack (copied from `~/widgets/statusbar`, egui 0.38)

`smithay-client-toolkit` 0.21 (layer shell, seat, keyboard, pointer, outputs,
`ext_foreign_toplevel_list`), `wayland-protocols` 0.32 (ext-image-copy-capture,
ext-image-capture-source, linux-dmabuf), `egui` + `egui_glow` 0.38, `khronos-egl` +
`wayland-egl`, `serde_json` (sway IPC), `resvg` (SVG icons), `libc` (flock). Copy, don't
share a crate (separate repos; a shared crate is a later refactor if both keep growing):
`src/wl/*` (EGL/GL, dma-buf, capture, input), `src/sway/ipc.rs`, `src/icons.rs`,
`src/lock.rs`, `src/theme.rs`. Keyboard input is new (the bar has
`KeyboardInteractivity::None`): use sctk's keyboard handler with xkb keymap, map to egui
key/text events, and **track modifiers** (needed for Alt release).

### Processes and commands

- `woodhouse daemon` — the resident process, run as **`woodhouse.service`, a systemd user
  service** like weatherd (Matt, 2026-12-08). One process: the indexes and thumbnail cache
  live where they're drawn (a separate weatherd-style data process would have to ship
  images over a socket on every show). Unit kept in `~/.dotfiles/config/systemd/user/` and
  symlinked as a single file into `~/.config/systemd/user/`, as weatherd is:
  ```ini
  [Unit]
  Description=Woodhouse launcher and window switcher

  [Service]
  ExecStart=%h/.local/bin/woodhouse daemon
  Restart=on-failure
  RestartSec=2
  ```
  No `[Install]`: lingering is on, so a boot-time start would run before sway exists.
  sway starts it instead: `exec systemctl --user start woodhouse`, placed **after** the
  `include /etc/sway/config.d/*` line (that include imports `WAYLAND_DISPLAY`/`SWAYSOCK`
  into the systemd user environment; `graphical-session.target` is never started here, so
  don't depend on it). When the Wayland connection or sway IPC goes away, the daemon exits
  **0**, so systemd doesn't restart it into a dead session; a crash restarts it. Logs to
  stderr → `journalctl --user -u woodhouse`.
- `woodhouse apps` — show the launcher; if it's already showing, close it (toggle).
- `woodhouse windows` / `woodhouse windows --prev` — show the switcher, or step
  next/previous if it's already showing.
- Clients talk to the daemon over a Unix socket at `$XDG_RUNTIME_DIR/woodhouse.sock` (one
  line per command). The client mode must not initialise Wayland/GL (it runs on every
  keypress). If the socket doesn't answer, the client runs `systemctl --user start woodhouse`,
  waits briefly for the socket, and resends (first show is slow; that's acceptable).

### Showing: which output, and the surface

- On show, find the output under the cursor: map a transparent, input-accepting
  full-output overlay layer surface (`KeyboardInteractivity::None`) on every output; the
  one that receives `wl_pointer.enter` wins; destroy the rest. If no enter arrives within
  ~100 ms, use sway's focused output (`get_outputs` → `focused`). With one output, skip the
  probe.
  **Unverified:** that sway sends `wl_pointer.enter` to a newly mapped surface under a
  stationary cursor. Test it first on the headless sway (add a second output with
  `swaymsg create_output`, move the virtual pointer with `examples/click.rs`). If it
  doesn't, fall back to the focused output and tell Matt.
- The visible surface: `Layer::Overlay`, anchored to all edges, `exclusive_zone -1` (covers
  the bar), `KeyboardInteractivity::Exclusive`. It paints a dim scrim
  (Mocha crust at ~40 % alpha) and the card centered. Clicking the scrim closes.
- On hide, destroy the layer surface(s) and their EGL surfaces and stop every capture
  session; keep the EGL context, icon textures and indexes.

### The launcher card (`woodhouse apps`)

```
┌──────────────────────────────────────────────────────────────────────────┐
│  Search…                                                               │
├───────────────────────────────────────┬──────────────────────────────────┤
│ 🦊 Firefox                  running │  ┌────────────────────────────┐  │
│ 👻 Ghostty                          │  │   live thumbnail of the    │  │
│ ▢  Woodhouse design — Firefox  win │  │   selected app's window     │  │
│ $  fire… (command)                  │  └────────────────────────────┘  │
│ 🌐 Search the web for "fire"        │  Firefox — workspace 2           │
└───────────────────────────────────────┴──────────────────────────────────┘
```

- Fixed-size card (my call: ~1040 px wide = 600 list + ~420 preview pane, 12 visible rows,
  like rofi's `lines: 12`), so the layout never jumps. Rofi's look carried over: 2 px accent
  border, 10 px radius, selected row on `#45475a`, match highlight bold `#f9e2af`.
- When the selected row isn't running, the preview pane shows the app's icon large plus its
  `Comment`/`GenericName` (my call; empty otherwise).
- **One merged list, in this order:**
  1. **Apps** — fuzzy subsequence match (own ~50-line scorer, tested; no crate) against
     Name (strongest), GenericName, Keywords, Exec basename. Within apps, rank by match
     score plus a usage-count boost. Running apps show a "running" tag.
  2. **Windows** — open windows (scratchpad included) whose **title** matches; row shows
     app icon, title, workspace (or "scratchpad"). Replaces rofi's typed window filtering.
     Only shown when the query is non-empty.
  3. **Commands** — executables on `$PATH` (plus `~/.local/bin`), matched by **prefix**
     only (4,811 binaries here; fuzzy would bury everything), capped at a few rows.
     If the query's first word is an executable and it has arguments, offer "Run `<query>`".
  4. **Search the web** — always the last row. Selected when it is the only row.
- **Keys:** Up/Down (and Ctrl+N/P, Tab/Shift+Tab) move; Enter activates the row; Shift+Enter
  on an app starts a new instance even if running; Ctrl+Enter runs the typed text with
  `sh -c`; Esc clears the text, or closes when it's empty; `woodhouse apps` again closes.
- **Activating an app:** if any window maps to this desktop entry (window `app_id`, or X11
  `window_properties.class`, → `.desktop` via the statusbar's `find_desktop`, compared by
  desktop ID; Steam games: an `Exec` of `steam steam://rungameid/<id>` matches X11 class
  `steam_app_<id>`, my call), focus the most recently focused one: hidden scratchpad →
  `[con_id=N] scratchpad show, focus`; otherwise `[con_id=N] focus` (sway switches
  workspace). Otherwise launch.
- **Launching:** `Exec` with field codes (`%f %F %u %U %i %c %k`) removed and `%%` → `%`;
  `Terminal=true` → `ghostty -e …`; `Path=` as working dir. Spawn detached (`setsid`, null
  stdio) from the daemon, with `~/.local/bin` prepended to `PATH` if missing.
- **Desktop entries:** `$XDG_DATA_HOME/applications` overrides `$XDG_DATA_DIRS/*/applications`
  by desktop ID; skip `NoDisplay=true`, `Hidden=true`, and `OnlyShowIn`/`NotShowIn` that
  exclude `sway`; skip unreadable or malformed files. Icons: `breeze` then `hicolor`, exactly as the
  statusbar does (my call: matches the bar and Matt's GTK theme; rofi used Papirus-Dark),
  loaded on a worker, cached as textures.
- **Indexes kept current** (Matt, 2026-12-08): the daemon watches every applications dir
  and every `$PATH` dir (plus `~/.local/bin`) with inotify via `libc`
  (`IN_CREATE | IN_DELETE | IN_MOVED_TO | IN_MOVED_FROM | IN_CLOSE_WRITE | IN_ATTRIB`, no
  new crate) on a worker thread, debounces ~500 ms, re-reads only the changed directory, and
  swaps the index in; new apps' icons load on the icon worker. A watched dir that doesn't
  exist yet is watched via its parent or retried on the next show. Nothing is re-scanned on
  show.
- **History:** usage counts per desktop ID and per command in
  `$XDG_STATE_HOME/woodhouse/history.tsv`, written to a temp file then renamed, after a
  successful launch. Starts empty.
- **Typed-search history, Alfred-style** (Matt, 2026-12-08): with the field empty, Up shows
  past queries as the list (most recent first); arrows move, Enter puts the query in the
  field and searches, Esc goes back. Last 100 kept in `$XDG_STATE_HOME/woodhouse/queries.txt` (temp + rename). Starts empty.

### The switcher (`woodhouse windows`, bound to Alt+Tab)

```
        ┌──────────┐ ┏━━━━━━━━━━┓ ┌──────────┐ ┌──────────┐
        │  thumb   │ ┃  thumb   ┃ │  thumb   │ │  thumb   │
        │          │ ┃(selected)┃ │          │ │          │
        └──────────┘ ┗━━━━━━━━━━┛ └──────────┘ └──────────┘
         🦊 Firefox   👻 ghostty    ▢ Slack     ▢ fantical
```

- **Order:** most recently focused first, every window including hidden scratchpad
  windows. The daemon keeps an MRU list of `con_id`s from sway `window` events (`focus`,
  `new`, `close`); at start, seed it by walking the tree's `focus` arrays. **Hiding a window
  to the scratchpad moves it to the end** (Matt, 2026-12-08: minimized windows go last, as
  on Windows/macOS), detected from `window` `move` events where it lands under
  `__i3_scratch`; a hidden window that is focused again rejoins at the front. So a quick tap
  goes to the window that was visible before. Pure function, tested.
- **Hold and release:** shows with the *second* entry selected. While Alt is held, each
  Alt+Tab (sway still owns that binding and re-runs `woodhouse windows`) steps forward,
  Alt+Shift+Tab back, wrapping. When the surface sees Alt released (`wl_keyboard.modifiers`),
  it switches to the selected window and closes. If Alt is already up when the keyboard
  enters (a quick tap), switch immediately: a quick Alt+Tab toggles to the previous window.
  Arrows also move and Enter switches; Esc cancels without switching.
- **Switching:** same as activating a window above (scratchpad show, or focus).
- **Layout:** a row of tiles centered on the output, each thumbnail fitted to ~320 px wide,
  app icon and title under it; wraps into rows past ~80 % of the output width. Selected tile
  has the 2 px accent border.
- One window or none: show the single tile / "No windows" and close on Alt release.

### Thumbnails (both views)

Reuse the statusbar's capture path exactly: con → `foreign_toplevel_identifier` (sway tree)
→ `ext_foreign_toplevel_handle` → capture source → `ext_image_copy_capture` session,
dma-buf preferred (avoid the 2-plane DCC modifier; it fails past 2560 px), GPU downscale,
shm fallback, per-capture timeout with the large app icon as fallback, reopen on `stopped`.
Hidden scratchpad windows capture fine; the first frame may be stale.

The protocol fixes the capture buffer at the window's exact size (no scaled capture;
swayfx adds nothing here). So (Matt, 2026-12-08):

- **Shared capture buffers.** Windows are captured through a small pool of full-size
  buffers keyed by size and format/modifier, reused from window to window (a different
  size reallocates). Each captured frame is downscaled on the GPU and the buffer goes back
  to the pool. The pool is freed when nothing is capturing; never one buffer per window.
- **Thumbnail cache, in memory.** Per window (`con_id`), the latest small copy: fitted to
  the largest size it is drawn at (~420 px wide, the launcher preview), never above 1/4 of
  the window's size; RGBA on the CPU, ~200 KB each. Dropped on window `close`. Not on disk
  (con ids don't survive a sway restart).
- **When the cache refreshes:** a one-shot capture of a window when it **loses focus**
  (shows it as last seen), rate-limited to once per window per ~2 s; one-shot captures of
  every window, one at a time, at daemon start; and every live frame while a view is shown.
  While hidden there is no egui surface: run the GPU downscale on a surfaceless EGL context
  (`EGL_KHR_surfaceless_context`), else shm + CPU downscale.
- **Showing:** the first frame of either view draws every thumbnail from the cache
  (uploaded as textures on show, freed on hide); a window with no cache entry shows its
  large icon. Then live capture takes over. Launcher: one live window (the selection's).
  Switcher: live tiles **round-robin** through the pool, the selected tile first, each
  frame requested when the previous one is done (my call; if it looks choppy, grow the
  pool to two buffers).

### Wiring (`~/.dotfiles`, Matt may have uncommitted edits — change only these lines)

- `config/systemd/user/woodhouse.service` (new) → symlink into `~/.config/systemd/user/`,
  `systemctl --user daemon-reload`.
- `config/sway/config`: `exec systemctl --user start woodhouse` after the `include` line; `set $menu /home/matt/.local/bin/woodhouse apps`;
  `bindsym Mod1+Tab exec /home/matt/.local/bin/woodhouse windows`; add
  `bindsym Mod1+Shift+Tab exec /home/matt/.local/bin/woodhouse windows --prev`.
- `~/widgets/statusbar/src/actions.rs`: the Apps button runs `woodhouse apps` (update its test).
- yambar configs unchanged (labwc keeps rofi; sway runs the statusbar).
- `docs/linux-desktop/README.md`: hotkeys table, a Woodhouse section, rofi section notes it
  is now only the power menu and labwc launcher.
- Validate with `sway -C -c …`; apply with `swaymsg reload` only after Matt agrees.

## Left to the builder

- Exact sizes, spacing and colours beyond those above; the fuzzy scorer's weights; the
  usage-boost formula.
- Module layout. Keep pure, tested modules with no egui/Wayland in them: desktop-entry
  parsing and Exec field-code stripping, the matcher and list merge/ranking, MRU tracking,
  app ↔ window mapping, history file read/write, inotify event → which index to
  re-read, thumbnail fit size, client/daemon socket protocol.
- Whether the socket and IPC event reader share the statusbar's worker pattern
  (`mpsc` + `request_repaint`) — they should.

## Testing

- Unit tests for every pure module above. `cargo clippy --all-targets` clean.
- Everything visual or input-driven on the headless sway (`~/widgets/statusbar/scripts/headless`):
  show/hide timing (log time from socket command to first frame), cursor-output probe with
  two outputs, Alt hold/release (`wtype` isn't installed: write a small virtual-keyboard
  example alongside the statusbar's `examples/click.rs`), thumbnails of hidden scratchpad windows. Never drive the live session.
- Idle CPU with `top` while hidden must read 0.0 %; `systemctl --user status woodhouse`
  healthy; after `pkill -9 -f 'woodhouse daemon'` systemd restarts it.
- Install a dummy `.desktop` file and a script in `~/.local/bin`: both appear on the next
  show with no rescan.
- Hand Matt a checklist for the things only his eyes can confirm.
