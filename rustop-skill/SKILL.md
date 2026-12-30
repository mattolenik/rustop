---
name: rustop-skill
description: Build or change a small native desktop app ("widget") in rustop, Matt's monorepo of Rust/egui programs for his sway (Wayland) Linux desktop at ~/widgets/rustop. Use this whenever Matt wants a new widget, popup, panel, mini app, tray-style tool or bar-launched utility on his Linux desktop (a clipboard viewer, network panel, timer, notes popup, system info…), says "like activity-monitor/fantical", or wants any existing rustop program extended, fixed, restyled or rewired - statusbar (the sway bar, not Claude Code's status line), woodhouse, notifications, activity-monitor, weather, fantical, volume-panel, brightness-panel, wifi-panel, bluetooth-panel, airdrop-panel, blueferry-panel, signal-panel, maccel-panel, about-computer, system-settings, theme-panel, themed, rustop-dialog (folder dialog; zenity, kdialog and portal dialogs) - or the shared library rustop-common, even if he doesn't say "widget", "rustop", Rust or eframe.
---

# rustop: tiny native apps for Matt's desktop

Matt's desktop is sway on Wayland (CachyOS). `~/widgets/rustop` is one git repo holding every
program: the bar (`statusbar`), the launcher (`woodhouse`), the notification daemon, the theme
daemon (`themed`), a dozen popups opened from the bar or a sway key, and the library they share,
`rustop-common`. Each folder is its own Cargo project with its own `Makefile`, and all are members of one
Cargo workspace: the root `Cargo.toml` lists them and holds the build profiles, and they share
the root `Cargo.lock` and `target/`.

Read the root `README.md` first: "How the popups behave", "Development" and the section of the
program you are changing. Then read the current widget nearest to the task:

| Read | For |
|---|---|
| `about-computer` | the smallest complete popup: one command run on a thread, refreshed on refocus |
| `system-settings` | a window of its own (not a popup) with pages; it embeds `theme-panel`'s picker and edits the bar's layout file |
| `dialog` | `rustop-dialog`: windows of their own, one process per dialog, with a front-end per caller (zenity, qarma, kdialog, the portal) and one set of views |
| `bluetooth-panel` | a worker thread, requests coalesced, refresh on refocus |
| `volume-panel` | a window as tall as its content; app icons |
| `signal-panel` | Detach, list → conversation → Escape back, text fields, its own daemon |
| `fantical` | text parsing, files on disk, a sync tool |
| `statusbar`, `notifications`, `woodhouse` | layer-shell programs. They don't use eframe; the templates here don't fit them |

## Shared code comes from `rustop-common`

**Never copy a helper into a widget, from another widget or from memory.** There is no
per-widget `lock.rs`, focus code, theme file, Close/Detach button or toggle script. Before
writing any helper, look in `rustop-common/src/`. When a second widget needs something that lives
in a first one, move it to `rustop-common` and use it from both; put it behind a Cargo feature
if it needs a heavy dependency.

Used as `rustop_common::…`:

| Item | Use it for |
|---|---|
| `init(&ctx)` | once, in `App::new`: font, visuals, repaint on every theme change. An app that loads its own fonts calls `follow` instead (fantical) |
| `cur()` | the palette, read at draw time |
| `single_instance("<name>")` | first line of `main`; `None` means another copy runs, so return. Bind it to `_lock`, not `_`, which would drop the lock at once |
| `lock::acquire(&path)` | a lock at another path (daemons): `io::Result<Option<File>>` |
| `Focus` | `Focus::new()` in `App::new`, `focus.tick(ctx, keep)` once a frame: closes the popup on a click elsewhere, and returns true on the frame focus arrives. `focused()` tells whether the window has it |
| `window_buttons(ui, "<name>", &detached)` | the Close and Detach buttons, in a right-to-left layout |
| `back_button(ui)`, `toggle(ui, on, "Wi-Fi")`, `clipped(…)` | the back chevron, the on/off switch, one line of text cut off with … |
| `run(&argv, limit)` | run a command with a time limit: stdout, or its last error line. It blocks, so call it on a worker thread |
| `runtime_dir()`, `state_dir()`, `config_dir()`, `data_dir()` | the XDG folders (these are the roots: join your program's name) |
| `windows::{Windows, load, save, file}` | how the windows are set up (space between them, corner radius, space under the bar, drag delay) and the sway commands for it: saved by system-settings, sent to sway by it and by themed at start |
| `sway_settings::{SETTINGS, Values, load, save, file}` | the table of sway's other settings on system-settings' Windows page: to offer another, add a row to `SETTINGS`. The windows' border is not one of them: `border_commands`, sent by themed, is their one look |
| `sway::run_now(&socket, &cmds, limit)` | send sway commands and wait for the answers, in a program about to exit |
| `write_atomic(&path, contents)` | write a file through a temporary one and a rename. It **replaces** what is there |
| `watch_path(path, f)` | call `f`, on another thread, when a file is written, replaced or deleted |
| `power::{LOCK, SUSPEND, …}`, `power::can_hibernate()` | the session and power commands, and logind's answer on hibernation (blocks) |
| `bar::{Item, Layout, load, save, path}` (feature `bar`) | statusbar's layout file: which items are shown, their side and order |
| `bar::{socket_path, highlight_line, parse_highlight}` | the bar's socket and the one message it takes: light an item's background |
| `bt::snapshot(parse)` | Bluetooth state: rfkill and BlueZ; `parse` reads `bluetoothctl show`. Blocks |
| `sway::{Conn, Commander, socket_path}` | sway IPC from a program |
| `icons::…` (feature `icons`) | find an app's icon and load SVG/PNG |
| `launch_env(&mut cmd, &path, &home)` | the environment of a program started for the user: the dialog shims first in `PATH`, `GTK_USE_PORTAL=1` |
| `dialog::markup::{spans, label}` (feature `dialogs`, as all of `dialog`) | text with Pango or simple HTML tags as a label |
| `dialog::frame::{icon, title_row, button_row, outline}` | the painted alert icons, a title with Close, buttons with a default one, a field's outline |
| `dialog::list::List` | a list that filters and sorts: plain, multiple, check or radio, with pictures, editable |
| `dialog::calendar::show`, `dialog::progress::bar` | a month grid; a progress bar, `None` pulses |
| `dialog::picture::{load, size}` | a picture file scaled down to a side, with a memory limit. Blocks |
| `dialog::files::…` | the file picker: `Picker` is the view, `Model` its rules without egui |
| `layer::…` (feature `layer`) | pointer input and dma-buf capture for layer-shell programs |

A change to `rustop-common` reaches every program: run `make test` at the root, not only in your
widget (in a new worktree, first see "Disk" below). If any project's dependencies changed, commit the root `Cargo.lock`
too, because `make install` builds with `--locked`.

## What "this style" means

A quick glance-and-go tool that feels native and costs nothing while open.

- **Rust 2024, `eframe` 0.38 with glow** (features as in `assets/Cargo.toml`; add `clipboard`
  if there are text fields). eframe's default wgpu renderer takes about 200 MB more GPU memory;
  fantical and wifi-panel still use it, so don't copy their `eframe` line. Cap the font atlas
  with `raw_input_hook`, as in `assets/ui.rs`.
- **Few dependencies.** Each needs a reason. Prefer a few lines over a crate, and an existing
  tool's data (`/proc`, `/sys`, `nmcli`, …) over reimplementing it.
- **Colours only from `rustop_common::cur()`**, read when drawing. Never define or store a
  colour, and never call `ctx.set_visuals`; rebuild a texture that has a colour baked in when
  the palette changes. Fills are `bg`, `surface`, `raised`; text is `text`, `subtle`, `dim`
  (`faint` is too weak for text). Use `accent`, `warn`, `error`, `ok` only where the colour means
  that, the hue names (`blue`, `yellow`, …) otherwise. Text colours are readable on `bg`; on
  `surface` or `raised` (hovered, selected) pass a hue or dim text through `t.on(fill, colour)`.
- **Dense layout.** 24-hour times (`%H:%M`, en dash for ranges), en_US, weeks start on Sunday,
  local zone.
- **App id `me.olenik.<name>`.** The scripts, the sway rule and the bar all find the window by it.
- **~0 % CPU while idle.** egui repaints on input only. Call `request_repaint_after` only while
  the data really changes with time.
- **Never block the UI thread** on disk, commands or parsing. One worker thread takes requests
  over an `mpsc` channel, coalesced so only the latest counts, and answers over another, then
  calls `ctx.request_repaint()`: `bluetooth-panel/src/worker.rs`.
- **Fast to appear.** Draw the first frame at once and fill in data when the worker answers.

## How a popup behaves

Every widget opens as a floating popup under the bar; there is no separate tiled mode.

- **Toggle.** `<name>-toggle` closes it if open, else starts it.
- **Escape goes back one level**: typed text → cleared, details → list, nothing left → close.
- **Clicking elsewhere closes it**, through `Focus`. Never write your own close-on-blur: when
  focus follows the mouse it closes the popup as the pointer leaves, and `Focus` checks for that.
- **`keep` in `Focus::tick`** is true while closing would lose something: a typed draft, a
  password prompt, a message being sent, or a detached window.
- **Refresh on refocus** when `tick` returns true, rate-limited. The first focus after opening
  counts too, so start the limiter at the first load (`refocus_due` in `bluetooth-panel/src/ui.rs`).
- **Detach (optional)** makes the popup a tiled column, one way. Offer it for windows worth
  keeping open. It needs a `detached: Cell<bool>` in `App` and:

  ```rust
  self.focus.tick(ctx, self.detached.get());
  // Escape: still goes back a level, but closes only if !self.detached.get()
  ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
      rustop_common::window_buttons(ui, "<name>", &self.detached);
  });
  ```

  plus the `<name>-detach` link below.

## Building a new one

1. **Understand the ask.** For anything beyond a tweak Matt uses brainstorming → design doc →
   plan, kept in the widget's `docs/superpowers/specs/` and `plans/`. Settle what it shows, what
   it lets him do, where it opens from, where the data comes from, and whether it detaches.
2. **Scaffold**, from the repo root, with `S` the folder of this skill:

   ```sh
   n=my-panel t='My panel'
   mkdir -p $n/src $n/scripts
   cp $S/assets/Cargo.toml $n/ && cp $S/assets/main.rs $S/assets/ui.rs $n/src/
   sed -i "s/__NAME__/$n/g; s/__TITLE__/$t/g" $n/Cargo.toml $n/src/*.rs
   sed "s/about-computer/$n/g" about-computer/Makefile > $n/Makefile
   sed -i "s/^    \"about-computer\",/&\n    \"$n\",/" Cargo.toml          # a member of the workspace
   ln -s ../../rustop-common/scripts/rustop-toggle $n/scripts/$n-toggle
   # Only with a Detach button; then add scripts/$n-detach to the Makefile's install line too:
   # ln -s ../../rustop-common/scripts/rustop-detach $n/scripts/$n-detach
   ```

   The scripts read the popup's name from their own file name, so they stay links: don't copy or
   edit them. Only a toggle that takes arguments has a script of its own
   (`activity-monitor-toggle`). The `Makefile` is what makes the root `make build`, `make test`
   and `make install` include the project, and the line in `members` is what lets cargo build it.
   Commit the root `Cargo.toml` and `Cargo.lock`.

   **Disk.** It is small. A new git worktree has no `target/`; copy the main checkout's with
   `cp -a --reflink=always <main>/target target`, which takes no space (btrfs), and only what
   differs is then rebuilt. A worktree of a commit from before the workspace still has one
   `target/` and `Cargo.lock` per project.
3. **Pure modules first, with tests**: loading, parsing, formatting, state rules; no egui in
   them. Then `src/ui.rs` and the worker. Mark tests that touch the live system `#[ignore]`.
4. **Verify**: `cargo test`, `cargo clippy --all-targets` without warnings,
   `cargo build --release`, then the window itself off screen (next section).
5. **Wire it up** (below), **document it** in the root `README.md` (contents, products table,
   what it runs, `for_window` rule, a manual section), and **commit** with a conventional
   subject (`feat(<name>): …`).

## Testing: never on the live desktop

Anything that opens windows, clicks or checks placement runs on the off-screen sway. **Read
`statusbar/AGENTS.md` before starting it**: it has the commands and the traps.

The variables that point at it last only as long as the shell, and an agent's shell calls each
start a new one, where `swaymsg` and `grim` reach **Matt's live desktop**. `eval "$(scripts/headless
env)"` also succeeds when `env` fails. So put this in a scratch file, say `/path/to/offscreen.sh`:

```sh
cd ~/widgets/rustop/statusbar || exit 1                          # or your worktree's
export STATUSBAR_HEADLESS_DIR=/run/user/$(id -u)/my-panel-test   # yours alone; another session may use the default
scripts/headless start && eval "$(scripts/headless env)"         # does nothing if it already runs
case "$SWAYSOCK" in "$STATUSBAR_HEADLESS_DIR"/*) ;; *) echo 'not the off-screen sway' >&2; exit 1 ;; esac
export XDG_STATE_HOME="$STATUSBAR_HEADLESS_DIR/state" XDG_CONFIG_HOME="$STATUSBAR_HEADLESS_DIR/config"  # the saved theme is shared with the live desktop
mkdir -p "$XDG_STATE_HOME" "$XDG_CONFIG_HOME"
```

and begin **every** shell call that tests with it, on a line of its own:

```sh
. /path/to/offscreen.sh
../target/release/my-panel >/dev/null 2>&1 &
sleep 1; grim /path/to/shot.png
scripts/headless click 4900 200    # output coordinates
scripts/headless key               # Escape
```

When done, source it once more and run `scripts/headless stop`.

- It copies the `me.olenik.*` rules from `wm/sway/config` in the checkout when it starts, but not
  `focus_follows_mouse no`, without which `Focus` never closes a popup. To test that, append the
  line to `$STATUSBAR_HEADLESS_DIR/sway.config`, run `swaymsg reload`, then start the widget. A
  new widget's rule goes into `wm/sway/config` first; restart the off-screen sway to pick it up.
- To run it through its toggle script, set `<NAME>_BIN` (`MY_PANEL_BIN`) to your build; without
  it the script starts the installed program. `<NAME>_DETACH` does the same for the Detach button.
- Its env points D-Bus at a private test bus that does not run yet. To run the bar, notifications
  or anything that acts on D-Bus, start it with `scripts/headless bus`, as `AGENTS.md` shows.
- Data and devices are still the real ones. Several panels have stand-ins (root `README.md`,
  "Development").
- Check idle CPU there too: `top -b -n 3 -p <pid>`.

## Wiring into the desktop

**The bar** (`statusbar/src/`; commit 04065e7 is a complete example). An item that opens a popup
needs: a function calling `popup("<name>", …)` in `actions.rs`; an `Item` in `rustop-common/src/bar.rs` (enum,
`ALL` and its length, `id`, `name`; system-settings then lists it by itself); its case in `shows` and its glyph and click in `ui.rs`; and
the tests that list the items; describe it in `statusbar/README.md` too. The bar runs the
installed `~/.local/bin/<name>-toggle`, so install the popup before you test its item, and
centres the popup under the item. Matt's saved layout puts an item it doesn't know at the left of
the right side; he can move it with Rearrange.

**sway** (`wm/sway/config`, the Rustop session's own config), beside the other rules:

```
for_window [app_id="me.olenik.<name>"] floating enable, sticky enable, resize set W H, move position X 0
bindsym $mod+<key> exec ~/.local/bin/<name>-toggle
```

- Keep `sticky enable`: the bar closes only sticky popups when it is clicked.
- The position is where a key opens it. `y` counts from below the bar, and `X` is at most
  5120 − W − 10 on the single 5120×1440 output. Mark it with a `shortcut:` comment naming that
  limit, like its neighbours.
- `W` is `WIDTH` in `ui.rs`, and `H` is `HEIGHT` plus 3 for the border on top. Leave `resize set`
  out if the window sizes itself to its content (`volume-panel`).

**Dotfiles rules**

- Matt often has his own uncommitted edits there. Re-read each file, change only your lines,
  never stash, checkout or restore, and commit only if he asks.
- `~/.dotfiles/AGENTS.md` asks that `docs/linux-desktop/README.md` (hotkeys, bar items, window
  rules) be updated with any desktop change.
- Validate with `make test-wm`, then `make install-wm`. The rule and key work only after a
  reload of the live sway: ask Matt to press Super+Shift+C, or for leave to run `swaymsg reload`.
- If `~/.dotfiles/config/sway/config` still has `me.olenik` rules, Matt also logs into plain Sway
  with rustop in it: add the lines there too (the Dotfiles rules above apply), and validate with
  `sway -C -c ~/.dotfiles/config/sway/config`.
- Two sways run: the real one and a VNC one. `SWAYSOCK` in your shell may be stale or name the
  wrong one; the real one's `swaymsg -t get_outputs` shows 5120×1440 on a physical output, not
  `HEADLESS-1`.

**Install.** `make install-<name>` puts the program and its scripts in `~/.local/bin`. Matt
expects a finished change installed, not only built. Before replacing a program that is already
installed, check where it came from (`grep <name> ~/.local/.crates.toml`): it may be a build of
an old checkout in `~/widgets/<name>` or of a worktree. If that source is gone, or has changes
yours lacks (`diff -r` the two `src/`), ask him first. A new program needs no check. A popup runs
the new build the next time it opens. The bar needs a restart: kill the `statusbar` processes by
pid, and sway's loop starts them again within 2 s.

## Lessons that cost a round-trip

- **A window can stay open for hours.** Compute "today" and "now" per frame, and refresh outside
  data on refocus. Test such rules as pure functions.
- **Never panic on user input or data files.** Checked date and number arithmetic, skip
  unreadable files, and wrap a third-party parser in `catch_unwind` per item, so one bad file
  can't drop the whole batch.
- **Never lose what the user typed.** Clear the input only after the write or send succeeded,
  show errors inline, and never write over a file the user made: a new item gets a new name.
- **What the preview shows is what gets written**: keep the parse from the last keystroke and
  write exactly that on Enter.
- **Reuse an existing sync instead of talking to services.** fantical reads and writes
  events in vdirsyncer's folder and starts `vdirsyncer sync` instead of syncing them itself.
- **Check a new data layer against a known-good tool** before building UI on it: fantical's
  `matches_khal` compares every occurrence with `khal list`, an `#[ignore]` test run by hand. If
  they disagree, stop and ask Matt.

## Hand-off

Say what you checked on the off-screen sway, and list for Matt the visual and click-through
checks you could not make, rather than claiming them. Ask before anything that drives his live
desktop: he has refused moving focus between his windows, clicking and moving his cursor.
