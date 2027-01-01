---
name: rustop
description: Use when building or changing anything in rustop, Matt's Rust/egui desktop for his swayfx fork (Wayland), in ~/widgets/rustop - a new desktop app with a window of its own (viewer, editor, file manager, settings, any "real app"), a popup, widget, panel or bar-launched tool, or an existing program - statusbar (the sway bar, not Claude Code's status line), woodhouse, notifications, activity-monitor, weather, fantical, the volume, brightness, wifi, bluetooth, airdrop, blueferry, signal and maccel panels, about-computer, system-settings, theme-panel, themed, rustop-dialog (zenity, kdialog and portal dialogs), the Rustop session's sway config (wm) - or the library rustop-common. Also when the work touches colours, themes or schemes, light/dark switching, the windows' border or accent edge, the theme daemon, or testing on the off-screen sway, even if he doesn't say rustop, Rust, egui or eframe.
---

# rustop: Matt's desktop in native Rust programs

`~/widgets/rustop` is one git repo holding a whole desktop: the bar (`statusbar`), the launcher
(`woodhouse`), the notification daemon, the theme daemon (`themed`), the settings app, the
dialogs, a dozen popups opened from the bar or a key, the session's sway config (`wm`), and the
library they share, `rustop-common`. Each folder is its own Cargo project with its own
`Makefile`, and all are members of one Cargo workspace: the root `Cargo.toml` lists them and
holds the build profiles, and they share the root `Cargo.lock` and `target/`.

Read the root `README.md` first: "The Rustop session", "How the popups behave", "Themes",
"Development" and the section of the program you are changing. Then read the current program
nearest to the task:

| Kind | Read | For |
|---|---|---|
| App | `system-settings` | one window with pages; a second launch hands its argument to the open one; embeds `theme-panel`'s picker; floats by a rule |
| App | `file-explorer` | the largest: tabs and panes, a worker with a thread for each kind of request, long jobs with progress and undo, hand-over over a socket, a D-Bus name, drag and drop, an off-screen test kit (`dev/`) |
| App | `dialog` | `rustop-dialog`: one process per window, resizable, sizes itself, a front-end per caller and one set of views; floats by a rule too |
| Popup | `about-computer` | the smallest complete popup: one command run on a thread, refreshed on refocus |
| Popup | `bluetooth-panel` | a worker thread, requests coalesced, refresh on refocus |
| Popup | `volume-panel` | a window as tall as its content; app icons |
| Popup | `signal-panel` | Detach, list → conversation → Escape back, text fields, a file chooser, its own daemon |
| Popup | `fantical` | text parsing, files on disk, a sync tool |
| Layer shell | `statusbar`, `notifications`, `woodhouse` | no eframe; the templates here don't fit them |
| Daemon | `themed` | no window: a socket, state files, an `API.md` |

## The sway underneath is Matt's swayfx fork

rustop runs under Matt's fork of swayfx (`~/widgets/swayfx`, branch `fork`) and nothing else.
It is installed as `sway`, first on `PATH` (`/usr/local/bin/sway`). `statusbar/scripts/headless`,
`make test-wm` and the session all run plain `sway`, so **the off-screen sway is the fork without
any setup**. Never name another binary, and write no fallback for stock sway or upstream swayfx.

- Confirm it: `sway --version` prints `swayfx version … branch 'fork'`.
- `themed` sends commands only the fork has (`border_sides`, `border_inset`, `border_line`,
  `client.hovered`, `gaps inner_vertical`); any other sway refuses them and nobody sees it.
- To learn whether the installed build has a command, send it to the off-screen sway:
  `swaymsg border_sides top` answers with an error where it is unknown. Don't go by the hash in
  `sway --version`: it is from meson's last configure and can be older than the code built. If
  a command rustop sends is refused, tell Matt: he installs the fork (it needs sudo) and logs in
  again.
- A feature rustop needs from sway goes into the fork first, then into rustop.

## One program, opened two ways

A program has one view, and how it is started decides the window that shows it. The templates
in `assets/` build exactly this, so begin from them.

| | Popup | App |
|---|---|---|
| Started by | `<name>-toggle`, run by the bar's item or a key; it passes `--popup` | a plain launch: the launcher through its `.desktop` entry, a terminal, another program |
| App id | `me.olenik.<name>` | `me.olenik.app.<name>` |
| In sway | its rule floats it under the bar, sticky, at a fixed size | no rule matches it, so it tiles like any window |
| Focus leaves | it closes (`Focus`) | it stays |
| Escape | back one level, then closes | back one level; never closes the window |
| Size | `WIDTH` × `HEIGHT` | whatever sway gives it |

Either way there is one process: a second launch of either kind brings the open window forward
and exits.

Two questions decide what a program gets:

- **Does it stand on its own?** Something Matt opens to use, bar or no bar, gets a `.desktop`
  entry, so the launcher lists it: weather, fantical, theme-panel (Themes), signal-panel,
  blueferry-panel (Messages), activity-monitor, file-preview (File preview), file-explorer (Files), and any new app such as an editor.
  A control that belongs to its bar item gets none and is only ever opened from there: wifi,
  bluetooth, brightness, volume, the clock, notifications.
- **Does the bar or a key open it?** Then it has the toggle link and a sway rule for its popup.
  A program with neither a bar item nor a key has no toggle and no rule.

The first six named above were written as popups only and are not launchable yet. One becomes so by
taking the shape of the templates' `main.rs` and `ui.rs` (`--popup`, the two ids, `focus` as
an `Option`) and a `.desktop` entry; check its view at sizes other than its popup's.

**The id must not contain another one.** sway matches a rule's `app_id` as a pattern anywhere in
the id, so the popup's rule would also take `me.olenik.<name>.app`. That is why the word comes
before the name.

## Shared code comes from `rustop-common`

**Never copy a helper into a program, from another program or from memory.** There is no
per-program `lock.rs`, focus code, theme file, Close/Detach button or toggle script. Before
writing any helper, look in `rustop-common/src/`. When a second program needs something that
lives in a first one, move it to `rustop-common` and use it from both; put it behind a Cargo
feature if it needs a heavy dependency.

Used as `rustop_common::…`:

| Item | Use it for |
|---|---|
| `init(&ctx)` | once, in `App::new`: font, visuals, repaint on every theme change. An app that loads its own fonts calls `follow` instead (fantical) |
| `cur()`, `current_id()` | the palette, read at draw time; the id of the scheme in use |
| `system_fonts(&ctx)` | after `init`, only in a program that shows text of any script (file names): the system's fonts for what the house font and egui's own lack. fontconfig is asked on a thread; a font's file is mapped when a character first needs it (read, if it is one the user can write to), so a window without such text pays nothing |
| `single_instance("<name>")` | first line of `main`; `None` means another copy runs. Bind it to `_lock`, not `_`, which would drop the lock at once |
| `lock::acquire(&path)` | a lock at another path (daemons): `io::Result<Option<File>>` |
| `Focus` | popups only. `Focus::new()` in `App::new`, `focus.tick(ctx, keep)` once a frame: closes the popup on a click elsewhere, and returns true on the frame focus arrives. `focused()` tells whether the window has it |
| `window_buttons(ui, "<name>", &detached)`, `close_button(ui)` | the Close and Detach buttons of a floating window, in a right-to-left layout; Close alone |
| `MARGIN`, `close_corner(ui, window)` | the space between a window's edge and its content (the panel's `inner_margin`), which also places the window buttons; Close at that place in a window with no row for it (`file-preview`) |
| `back_button(ui)`, `toggle(ui, on, "Wi-Fi")`, `clipped(…)` | the back chevron, the on/off switch, one line of text cut off with … |
| `accent_edge(painter, rect, radius)`, `ACCENT_EDGE` | the accent edge on a card that sway does not frame (see "Theme") |
| `run(&argv, limit)` | run a command with a time limit: stdout, or its last error line. The arguments are any `AsRef<OsStr>`, since a file's name need not be text. It blocks, so call it on a worker thread. `run_tied` is the same of a command that is to die with the thread that runs it, and `run::tied(&mut command)` makes any `Command` so |
| `runtime_dir()`, `state_dir()`, `config_dir()`, `data_dir()`, `cache_dir()`, `home_dir()` | the XDG folders (these are the roots: join your program's name) |
| `windows::{Windows, load, save, file}` | how the windows are set up (space between them, corner radius, space under the bar, drag delay) and the sway commands for it: saved by system-settings, sent to sway by it and by themed at start |
| `sway_settings::{SETTINGS, Values, load, save, file}` | the table of sway's other settings on system-settings' Windows page: to offer another, add a row to `SETTINGS`. The windows' border is not one of them: `border_commands`, sent by themed, is their one look |
| `sway::run_now(&socket, &cmds, limit)` | send sway commands and wait for the answers, in a program about to exit |
| `natural(a, b)` | the order of names: without case, numbers as numbers |
| `write_atomic(&path, contents)` | write a file through a temporary one and a rename. It **replaces** what is there, a link too: give it the link's target to keep the link. Two calls at once do not disturb each other |
| `users::Users::{load, groups}` | the name of a user or a group by its number |
| `pipe::{read_capped, write_timed}` | read or write another program's pipe (clipboard, drag and drop) with a cap and a time limit. They block |
| `watch_path(path, f)` | call `f`, on another thread, when a file is written, replaced or deleted |
| `power::{LOCK, SUSPEND, …}`, `power::can_hibernate()` | the session and power commands, and logind's answer on hibernation (blocks) |
| `bar::{Item, Layout, load, save, path}` (feature `bar`) | statusbar's layout file: which items are shown, their side and order |
| `bar::{socket_path, highlight_line, parse_highlight}` | the bar's socket and the one message it takes: light an item's background |
| `bt::snapshot(parse)` | Bluetooth state: rfkill and BlueZ; `parse` reads `bluetoothctl show`. Blocks |
| `sway::{Conn, Commander, socket_path}` | sway IPC from a program |
| `icons::…` (feature `icons`) | find an app's icon and load SVG/PNG. `load` takes only a plain file of at most 64 MiB, a PNG of at most 64 megapixels, no packed SVG, and reads nothing an SVG names: use it for every icon, also one another program names. `app_dirs` and `icon_roots` are every folder of `$XDG_DATA_DIRS`, Flatpak's too; `themes(cur().dark)` is the order of icon themes for the fill it is drawn on |
| `launch_env(&mut cmd, &path, &home)` | the environment of a program started for the user: the dialog shims first in `PATH`, `GTK_USE_PORTAL=1` |
| `dialog::markup::{spans, label}` (feature `dialogs`, as all of `dialog`) | text with Pango or simple HTML tags as a label |
| `dialog::frame::{icon, title_row, button_row, outline}` | the painted alert icons, a title with Close, buttons with a default one, a field's outline. `button_row_from_first` is the same row with Tab reaching the first button first: for a sheet whose last button cannot be taken back |
| `dialog::list::List` | a list that filters and sorts: plain, multiple, check or radio, with pictures, editable |
| `dialog::calendar::show`, `dialog::progress::bar` | a month grid; a progress bar, `None` pulses |
| `dialog::picture::{load, size}` | a picture file scaled down to a side, with a memory limit. Blocks |
| `dialog::picture::{fit, Tiles}` | the size a picture is drawn at; one of any size as textures, and painting it |
| `dialog::files::…` | the file picker: `Picker` is the view, `Model` its rules without egui. Its parts, for a program that shows files: `PathField`, `crumbs`, `place_row`, `sidebar`, `bookmark`, `date_text`, `bytes_text`, `items_text`, and `places` (user folders, bookmarks, devices, `file://` URIs) |
| `portal::{choose_folder, request, session}` (feature `portal`) | the desktop's folder chooser; any other portal request and its answer. They block |
| `links::{spans, open}` (feature `portal`) | the web links in a plain text, drawn with `dialog::markup::clickable`; `open` has the portal open one, and blocks |
| `layer::…` (feature `layer`) | pointer input and dma-buf capture for layer-shell programs |

A change to `rustop-common` reaches every program: run `make test` at the root, not only in your
project (in a new worktree, first see "Disk" below). If any project's dependencies changed,
commit the root `Cargo.lock` too, because `make install` builds with `--locked`.

## Theme: themed decides, every program follows

This part of rustop changes often. Before relying on what is written here, read
`themed/API.md` and run
`git log --oneline -15 -- themed rustop-common/src/{lib,state,palette,visuals,scheme,theme,sway_settings,windows,chrome}.rs`.
Where they disagree with this skill they are right: correct the skill in the same change. A
change of yours to this contract updates `themed/API.md`, the README's "Themes" and this section.

**Who does what**

- `themed` holds a light pick, a dark pick and a mode (light, dark, auto by the sun). It is the
  one writer of `$XDG_STATE_HOME/rustop/theme`, a symlink to the file of the scheme in use, and
  of `choice`.
- Schemes are files, never compiled in (but Gruvbox medium, the fallback): `make install` copies
  `rustop-common/schemes/` to `$XDG_DATA_HOME/rustop/themes/`, and the user's own are in
  `$XDG_CONFIG_HOME/rustop/themes/`. A new scheme is a new file; no program is rebuilt for it.
  `BUILTIN` is the checkout's files for tests only.
- Every program reads the file `theme` leads to, and watches the link, through `rustop-common`. **No program asks
  the daemon for its colours**, so they keep them while it is down.
- sway draws each window's frame, and `themed` tells it how: a 3 px border on top only, the
  **accent edge**, in the accent on the focused window, at half strength on the one under the
  pointer, see-through on the rest; the corners' radius, the gaps and the shadows as
  system-settings saved them (`~/.config/rustop/windows`, `sway-settings`). It sends these when
  it starts and the accent again at every change of scheme.

**In an eframe program**

- `rustop_common::init(&cc.egui_ctx)` once in `App::new`: the font, egui's visuals, and a watcher
  that loads the new palette and repaints. It starts a thread, so once per process. With fonts
  of its own a program calls `follow` instead; without egui, `watch(|| …)` and `cur()`.
- Read `rustop_common::cur()` when drawing. Never define or store a colour, and never call
  `ctx.set_visuals`.
- Fills are `bg`, `surface`, `raised`; text is `text`, `subtle`, `dim` (`faint` is too weak for
  text), `strong` for emphasis. Use `accent`, `warn`, `error`, `ok` only where the colour means
  that, the hue names (`blue`, `yellow`, …) otherwise, and `base[i]` to pick one of the scheme's
  sixteen by its place.
- Text colours are readable on `bg`. On `surface` or `raised` (hovered, selected) pass a hue or
  dim text through `t.on(fill, colour)`. On any other fill `on` promises nothing.
- Whatever has a colour baked in (a texture, a rendered SVG, laid-out coloured text, a drawn
  picture) is rebuilt when the palette changes: keep the `Palette` it was made with (it is
  `Copy` and `PartialEq`) and compare it with `cur()`. The id is not enough, since a scheme file
  can be edited and applied again under the same id.
- `t.dark` chooses between two assets. It never chooses a colour.
- The window is not the program's to frame. Fill it with `t.bg` to its edges; draw no border,
  title bar, shadow or rounded window corners, and leave decorations and transparency as eframe
  has them. A floating rule's height is the content's plus 3 (`ACCENT_EDGE`).
- A surface sway does not frame (a layer-shell card: the bar's menus, woodhouse) paints the edge
  itself: `accent_edge(painter, rect, radius)`, then the card over it.

**Talking to themed** is only for a program that shows or changes the choice.

- `themed::proto::request(&Request::…)` with `themed = { path = "../themed" }`: `get`, `choose`,
  `set`, `list`. It can take 2 s, so call it on a worker (`theme-panel/src/ui.rs`).
- Never write `theme` or `choice`. Text written to `theme` lands in the scheme file it points at:
  a test that needs a saved scheme calls `point_at`, never `fs::write`.
- A picker in another program is `theme-panel`'s, used as a library, as system-settings does.
- Another setting of sway's look is a row in `sway_settings::SETTINGS`, not a line in a program.
- GTK, Qt and Herdr apps following the scheme, and the portal's light/dark and accent, are
  themed's own business (`themed/src/export/`, `desktop.rs`). A rustop program needs none of it.

**Check both kinds.** Look at every window in a dark and a light scheme, with the frame themed
gives it: "Testing" has the commands.

## What "this style" means

Native, quick to appear, and costing nothing while open.

- **Rust 2024, `eframe` 0.38 with glow** (features as in `assets/Cargo.toml`; add `clipboard`
  if there are text fields). eframe's default wgpu renderer takes about 200 MB more GPU memory;
  fantical and wifi-panel still use it, so don't copy their `eframe` line. Cap the font atlas
  with `raw_input_hook`, as in `assets/ui.rs`.
- **Few dependencies.** Each needs a reason. Prefer a few lines over a crate, and an existing
  tool's data (`/proc`, `/sys`, `nmcli`, …) over reimplementing it.
- **Dense layout.** 24-hour times (`%H:%M`, en dash for ranges), en_US, weeks start on Sunday,
  local zone.
- **App ids** `me.olenik.<name>` for the popup, which the scripts, the sway rule and the bar
  find it by, and `me.olenik.app.<name>` for the app.
- **~0 % CPU while idle.** egui repaints on input only. Call `request_repaint_after` only while
  the data really changes with time.
- **Never block the UI thread** on disk, commands, decoding or parsing. One worker thread takes
  requests over an `mpsc` channel, coalesced so only the latest counts, and answers over
  another, then calls `ctx.request_repaint()`: `bluetooth-panel/src/worker.rs`.
- **Fast to appear.** Draw the first frame at once and fill in data when the worker answers.

## How a popup behaves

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
  focus.tick(ctx, self.detached.get());   // in `logic`, where `focus` is the popup's
  // Escape: still goes back a level, but closes only if !self.detached.get()
  if self.focus.is_some() {               // the app has nothing to detach
      ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
          rustop_common::window_buttons(ui, "<name>", &self.detached);
      });
  }
  ```

  plus the `<name>-detach` link below.

## How an app behaves

- **It tiles.** sway decides its size, and that changes while it runs. The one view serves the
  popup's fixed size and any size the app is given: lay out from `ui.available_size()`, and
  check it narrow, wide and short. `WIDTH` and `HEIGHT` are also the app's size while Matt
  floats it, and `MIN` the least it can have then.
- **It stays.** In the app `focus` is `None`: nothing closes it but sway (Super+Shift+Q), and
  Escape only goes back a level.
- **Instances.** The templates keep one process and have a second launch focus the open
  window. An app that takes arguments also hands them over: `hand_over` and `take_request` in
  `system-settings/src/pages.rs` (a request file written with `write_atomic`, watched with
  `watch_path`). That one carries a single word. Files are handed over as absolute paths, since
  the second process has another working folder, and a request that arrives before the last one
  was read must not replace it. For one window per document, drop the lock: one process each,
  as `dialog`.
- **Arguments** (`<name> <file>…`) are parsed in a pure module with tests. A file that is
  missing, unreadable or not what it claims shows its error in the window; nothing panics.
- **It is open for hours.** Bound what it keeps: decoded pictures, textures, caches and history
  all have a limit (`dialog::picture::load` takes one). Free what a closed document held.
  Measure memory and idle CPU after real use, not at start.
- **A file chooser** is the XDG portal's, asked over D-Bus on a thread of its own, as
  `portal::choose_folder` does (its tests answer it from a stand-in portal on a private
  bus: `rustop-common/tests/bus/`), or `zenity --file-selection` run on the worker, as `signal-panel/src/worker.rs` does.
  In the session both end at rustop-dialog's picker. Embed `dialog::files::Picker` only if the
  picker must be part of the window.
- **Starting another program** for the user goes through `launch_env`.
- **Its own files** are under `state_dir()`, `config_dir()` or `data_dir()` joined with its
  name, written with `write_atomic`.
- **The launcher.** woodhouse lists the `.desktop` files of the `applications` folders. The
  entry is `<name>.desktop` in the project, from `assets/app.desktop`, installed as
  `me.olenik.<name>.desktop`. `StartupWMClass` names the app's id, which is how
  `icons::find_desktop` ties that window to the entry; the popup's is tied by the file's name.
  `Exec` is the full path because woodhouse's `PATH` has no `~/.local/bin`. Add `Icon`,
  `Comment` and, for a program that opens files, `MimeType` and `%F` as the design says.
  woodhouse drops the `%F`, so from the launcher the app starts without a file: decide what it
  shows then.

## Building a new one

1. **Understand the ask.** For anything beyond a tweak Matt uses brainstorming → design doc →
   plan, kept in the project's `docs/superpowers/specs/` and `plans/`. Settle whether it stands
   on its own, whether the bar or a key opens it, what it shows, what it lets him do, where the
   data comes from, and for a popup whether it detaches.
2. **Scaffold**, from the repo root, with `S` the folder of this skill:

   ```sh
   n=my-app t='My app'
   mkdir -p $n/src
   cp $S/assets/Cargo.toml $S/assets/Makefile $n/ && cp $S/assets/main.rs $S/assets/ui.rs $n/src/
   cp $S/assets/app.desktop $n/$n.desktop
   sed -i "s/__NAME__/$n/g; s/__TITLE__/$t/g" $n/Cargo.toml $n/Makefile $n/$n.desktop $n/src/*.rs
   sed -i "s/^    \"about-computer\",/&\n    \"$n\",/" Cargo.toml          # a member of the workspace
   # Opened from the bar or a key:
   mkdir -p $n/scripts && ln -s ../../rustop-common/scripts/rustop-toggle $n/scripts/$n-toggle
   # Only with a Detach button; then add scripts/$n-detach to the Makefile's toggle line too:
   # ln -s ../../rustop-common/scripts/rustop-detach $n/scripts/$n-detach
   ```

   Then take out what it does not get. Not opened from the bar or a key: no `scripts/`, and
   delete the Makefile's toggle line. Belongs to the bar: delete `$n.desktop` and the Makefile's
   `.desktop` line.

   The scripts read the program's name from their own file name, so they stay links: don't copy
   or edit them. Only a toggle that takes arguments has a script of its own
   (`activity-monitor-toggle`); it passes `--popup` once its program is an app too. The `Makefile` is what makes the
   root `make build`, `make test` and `make install` include the project, and the line in
   `members` is what lets cargo build it. Commit the root `Cargo.toml` and `Cargo.lock`.

   **Disk.** It is small. A new git worktree has no `target/`; copy the main checkout's with
   `cp -a --reflink=always <main>/target target`, which takes no space (btrfs), and only what
   differs is then rebuilt. A worktree of a commit from before the workspace still has one
   `target/` and `Cargo.lock` per project.
3. **Pure modules first, with tests**: loading, parsing, formatting, state rules; no egui in
   them. Then `src/ui.rs` and the worker. Mark tests that touch the live system `#[ignore]`.
4. **Verify**: `cargo test`, `cargo clippy --all-targets` without warnings,
   `cargo build --release`, then the window itself off screen (next section).
5. **Wire it up** (below), **document it** in the root `README.md` (contents, products table,
   what it runs, its `for_window` rule if it has one, a manual section), and **commit** with a
   conventional subject (`feat(<name>): …`).

## Testing: never on the live desktop

Anything that opens windows, clicks or checks placement runs on the off-screen sway, which is
the fork (above). **Read `statusbar/AGENTS.md` before starting it**: it has the commands and the
traps.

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

**The real frame, and both kinds of scheme.** The off-screen sway starts with the config's
borders, not the accent edge, and the scratch state has no theme. Start a `themed` of its own
there, once (build it if `target/release/themed` is missing or old), with every one of these;
without them it would write Matt's saved theme, take over the portal on his session bus or run
`gsettings set`:

```sh
. /path/to/offscreen.sh
make -s -C ../rustop-common install XDG_DATA_HOME="$STATUSBAR_HEADLESS_DIR/data"   # its schemes
env XDG_DATA_HOME="$STATUSBAR_HEADLESS_DIR/data" XDG_CACHE_HOME="$STATUSBAR_HEADLESS_DIR/cache" \
  DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent GSETTINGS_BACKEND=memory \
  ../target/release/themed >"$STATUSBAR_HEADLESS_DIR/themed.log" 2>&1 &
echo $! >"$STATUSBAR_HEADLESS_DIR/themed.pid"
```

Then, with the window open, switch and look. Each reply names the scheme in use:

```sh
. /path/to/offscreen.sh
printf '{"set":"solarized-light"}\n' | socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/themed.sock"
sleep 1; grim /path/to/light.png
printf '{"set":"gruvbox-dark-medium"}\n' | socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/themed.sock"
sleep 1; grim /path/to/dark.png
```

The window must change without a restart, and the edge on top is the scheme's accent. With the
scratch config this `themed` sends the defaults (8 px corners, no gaps), not what Matt saved: to
see his, copy `~/.config/rustop/windows` and `sway-settings` into `$XDG_CONFIG_HOME/rustop/`
before starting it. When done, stop it before the sway:
`kill "$(cat "$STATUSBAR_HEADLESS_DIR/themed.pid")"`, then `scripts/headless stop`.

- **An app alone fills the output**, 5120 px wide. Open a second window beside it, or run
  `swaymsg '[app_id="me.olenik.<name>"] floating enable, resize set 700 500'`, and look at it
  small as well as large.
- The off-screen sway copies the `me.olenik.*` rules from `wm/sway/config` in the checkout when
  it starts, but not `focus_follows_mouse no`, without which `Focus` never closes a popup. To
  test that, append the line to `$STATUSBAR_HEADLESS_DIR/sway.config`, run `swaymsg reload`, then
  start the popup. A new rule goes into `wm/sway/config` first; restart the off-screen sway to
  pick it up.
- **Test both windows of the one build.** `../target/release/<name>` is the app and the same
  with `--popup` the popup. To run the popup through its toggle script, set `<NAME>_BIN`
  (`MY_APP_BIN`) to your build; without it the script starts the installed program. `<NAME>_DETACH` does the same for the
  Detach button.
- Its env points D-Bus at a private test bus that does not run until `scripts/headless bus`
  starts it, as `AGENTS.md` shows: do that to run the bar, notifications or anything that acts on
  D-Bus. `zenity`, `kdialog` and anything else that asks the portal (a file chooser) find no
  portal there: test the caller with a stand-in first in `PATH`.
- Data and devices are still the real ones. Several panels have stand-ins (root `README.md`,
  "Development").
- Check idle CPU there too, `top -b -n 3 -p <pid>`, and an app's memory after real use, `ps -o rss= -p <pid>`.

## Wiring into the desktop

**The bar** (`statusbar/src/`; commit 04065e7 is a complete example). An item that opens a popup
needs: a function calling `popup("<name>", …)` in `actions.rs`; an `Item` in `rustop-common/src/bar.rs` (enum,
`ALL` and its length, `id`, `name`; system-settings then lists it by itself); its case in `shows` and its glyph and click in `ui.rs`; and
the tests that list the items; describe it in `statusbar/README.md` too. The bar runs the
installed `~/.local/bin/<name>-toggle`, so install the popup before you test its item, and
centres the popup under the item. Matt's saved layout puts an item it doesn't know at the left of
the right side; he can move it with Rearrange.

**sway** (`wm/sway/config`, the Rustop session's own config), beside the other rules. A popup:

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

The app's window gets **no line**: without a rule it tiles. Only one that should float has a
rule, never sticky, so a click on the bar leaves it open, as system-settings (whose one id is
from before the two):

```
for_window [app_id="me.olenik.app.<name>"] floating enable, resize set W H, move position center
```

**Changing the config**

- Validate with `make test-wm`, then `make install-wm`. The rule and key work only after a
  reload of the live sway: ask Matt to press Super+Shift+C, or for leave to run `swaymsg reload`.
- Rules reach a running sway from the config file only. `swaymsg` splits a `for_window` at its
  commas and runs the tail on the focused window.
- If `~/.dotfiles/config/sway/config` still has `me.olenik` rules, Matt also logs into plain Sway
  with rustop in it: add the lines there too, and validate with
  `sway -C -c ~/.dotfiles/config/sway/config`. He often has uncommitted edits in `~/.dotfiles`:
  re-read each file, change only your lines, never stash, checkout or restore, and commit only if
  he asks. `~/.dotfiles/AGENTS.md` asks that `docs/linux-desktop/README.md` (hotkeys, bar items,
  window rules) be updated with any desktop change.
- Two sways run: the real one and a VNC one. `SWAYSOCK` in your shell may be stale or name the
  wrong one; the real one's `swaymsg -t get_outputs` shows 5120×1440 on a physical output, not
  `HEADLESS-1`.

**Install.** `make install-<name>` puts the program and its scripts in `~/.local/bin`. Matt
expects a finished change installed, not only built. Before replacing a program that is already
installed, check where it came from (`grep <name> ~/.local/.crates.toml`): it may be a build of
an old checkout in `~/widgets/<name>` or of a worktree. If that source is gone, or has changes
yours lacks (`diff -r` the two `src/`), ask him first. A new program needs no check. A popup runs
the new build the next time it opens, and an app the next time it starts. The bar needs a
restart: kill the `statusbar` processes by pid, and sway's loop starts them again within 2 s.
`themed` is restarted with `systemctl --user restart themed`; ask first, since every window
reads its colours again.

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
