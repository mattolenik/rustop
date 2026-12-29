# rustop-dialog: one set of dialogs for zenity, qarma, kdialog and the desktop portal

Date: 2026-12-28. Status: design. Matt asked on the same day that it be built without waiting
for his approval, with further assumptions made as needed; those are in "My calls".
What Matt decided is under "Decided with Matt"; everything under "My calls" was not put to him
first.

## Intent

Any dialog a script or an application opens on Matt's desktop should look and behave like the
rest of rustop: one message box, one list, one file picker, whoever asked for it. Today those
come from GTK (zenity, the portal's file chooser) and would come from Qt (kdialog, qarma), each
with its own look.

`rustop-dialog` is one program that stands in for `zenity`, `qarma` and `kdialog` and also
answers the desktop portal's requests for a file chooser, a permission prompt and an
"Open with…" chooser. All four draw with the same components from `rustop-common`.

## Goals

- A script written for zenity, qarma or kdialog keeps working unchanged: same options, same
  text on stdout, same exit codes, same stdin protocols. The full contracts are in
  [the catalogue](../research/2026-12-28-cli-contracts.md).
- A dialog looks the same whichever of the four asked for it.
- The new GUI components live in `rustop-common`, so other rustop programs can use them.
- The replacements run only inside rustop, or when someone names them explicitly.
- Applications that ask the portal get rustop's file chooser, permission prompt and app chooser.

## Non-goals

- A long-running dialog server or a preloaded process to fork from (see Approaches).
- Qt and KDE applications' own file dialog. With `QT_QPA_PLATFORMTHEME=kde`, as set here, they
  use KDE's dialog and ask neither kdialog nor the portal.
- The portal's Print, Account, Email, Inhibit, DynamicLauncher, Lockdown and Notification
  interfaces: they stay with the gtk backend. Screenshot and ScreenCast stay with wlr.
- Making a dialog a child of the caller's window (`--attach`, `--embed`, the portal's
  `parent_window`): sway offers another process no way to do it. Dialogs are centred instead.
- Remote locations in the file picker. `--getopenurl` and `--getsaveurl` pick local files and
  print them as `file://` URLs.
- Other rustop programs showing these dialogs in their own process. The components allow it;
  nothing here does it.

## Anti-goals

- A script that gets a different answer than the real program would have given it: a different
  exit code, another separator, a missing newline. A dialog that looks right and prints wrong
  is a failure.
- A dialog that closes by itself (on a click elsewhere, on losing focus) while a script waits.
- Copying a bug of the originals that no script can sensibly rely on.

## Constraints

- rustop's conventions as in [rustop-skill/SKILL.md](../../../rustop-skill/SKILL.md) and the
  root README: Rust 2024, eframe 0.38 with glow, colours only from `rustop_common::cur()`, no
  work on the UI thread, about 0 % CPU while idle, few dependencies.
- New dependencies need a reason. Already in the workspace's lock file and so free to use:
  `zbus` 5.19 (themed, notifications, statusbar), `image` 0.25 with jpeg, png, webp and gif
  (signal-panel), `chrono` (fantical), `serde_json`, `resvg` (the `icons` feature).
- A window can't be tested on the live desktop, and anything that reaches a D-Bus service
  lands there even from the off-screen sway. See Testing.
- Floating windows have no title bar on this sway, so a dialog draws its own title.

## Approaches

Three ways were on the table for how the dialogs and the portal fit together.

1. **One program, one fresh process per dialog. Chosen.** Each front-end turns its input into
   the same internal request; one set of components draws it; each front-end formats the answer
   its own way. The portal part is a small windowless D-Bus service that starts one
   `rustop-dialog` child per request. Nothing runs while no dialog is open, and a crashed dialog
   takes nothing else down.
2. **One dialog server that is always running**, the shims and the portal being its clients.
   Dialogs would open a little faster. It would hold a GL context all day, and exit codes would
   have to be relayed. eframe expects one window loop per process, so several dialogs at once
   work against it.
3. **The portal part inside `themed`**, which already owns rustop's portal name. One `.portal`
   file less; but the theme daemon would answer for file dialogs, and a restart of it would
   cancel the open ones.

Matt also asked whether a preloaded process could be forked for each dialog. It would work, but
measured on `about-computer` (off-screen sway, six starts, warm cache) a start takes about 39 ms
to the first frame, and only about 10 to 15 ms of that (loading the GPU libraries) can be held
by a parent: the Wayland connection and the GL context belong to the process that made them.
Against that stand a resident single-threaded process, a socket that passes arguments, the
environment and file descriptors, and relayed exit codes and signals. Matt chose plain option 1.
The fork can be added later behind the same command without a script noticing.

## Decided with Matt

- **Scope.** Every dialog kind a script can reasonably depend on gets a rustop window: all of
  zenity's and kdialog's, and qarma's additions to zenity's. Three rarities are handed to the
  real program if it is installed: qarma's `--font-selection` and `--dzen`, kdialog's
  `--geticon`. The notification modes go to the notification daemon.
- **Invocation.** `rustop-dialog zenity <zenity's arguments>`, `rustop-dialog kdialog <…>`,
  `rustop-dialog qarma <…>`. The first word picks whose options, output and exit codes apply.
- **Install.** The binary goes to `~/.local/bin/rustop-dialog`, like every other program. The
  shims `zenity`, `kdialog` and `qarma` go to `~/.local/bin/rustop/`.
- **PATH.** `~/.local/bin/rustop` is put first in `PATH` where rustop is launched.
- **The portal is part of this project.**
- **One fresh process per dialog**, with no server and no preloaded parent.
- **Alerts use the classic layout**: icon at the left, title and text beside it, buttons at the
  bottom right.
- **The file picker is layout C**: sidebar and columns, with a preview pane for pictures.

The mockups he chose from are in the repo's `.superpowers/brainstorm/157303-1798488546/content/`
(`alert-layout.html`, `file-picker.html`).

## The parts

```
zenity / qarma / kdialog shim            an app, through xdg-desktop-portal
          │ exec                                    │ D-Bus
          ▼                                         ▼
rustop-dialog <name> <args>              rustop-dialog portal   (windowless service)
   front-end: arguments → Request                   │ starts a child, Request as JSON
          │                                         ▼
          └────────────►  the dialog window  ◄── rustop-dialog request
                          (components from rustop-common)
          ┌─────────────  Answer  ───────────────────┐
          ▼                                          ▼
   front-end: Answer → stdout, exit code      service: Answer → D-Bus reply
```

- **`dialog/`** is the Cargo project (package and binary `rustop-dialog`, app id
  `me.olenik.rustop-dialog`), a member of the workspace with a `Makefile` like the others.
- **`rustop-common`** gains the components (below), behind one Cargo feature so the programs
  that don't use them build none of it.
- A **front-end** is pure code: arguments (and for the portal, D-Bus options) in, a `Request`
  out; an `Answer` in, bytes for stdout and an exit code out. No egui in it.
- A **`Request`** names one dialog kind and everything it shows; an **`Answer`** is what the
  user did (which button, the value, or closed, or timed out). The kinds:

  | Kind | Asked for by |
  |---|---|
  | Message (info, warning, error, question; buttons, details, "don't ask again") | zenity `--info --warning --error --question`; kdialog's eleven message boxes; the portal's Access |
  | Entry (text, hidden text, number, or an editable combo) | zenity `--entry`; kdialog `--inputbox --combobox`; qarma `--values --int --float` |
  | Password (with username, or with a verify field) | zenity `--password`; kdialog `--password --newpassword` |
  | List (plain, multiple, check, radio, with pictures; filter; editable) | zenity `--list`; kdialog `--menu --checklist --radiolist`; the portal's AppChooser |
  | Progress | zenity `--progress` (stdin); kdialog `--progressbar` (D-Bus) |
  | Scale | zenity `--scale`; kdialog `--slider` |
  | Calendar | zenity `--calendar`; kdialog `--calendar` |
  | Colour | zenity `--color-selection`; kdialog `--getcolor` |
  | Text (read-only or editable, fed from a file or stdin, optional checkbox) | zenity `--text-info`; kdialog `--textbox --textinputbox` |
  | Picture (with or without an input line) | kdialog `--imgbox --imginputbox` |
  | Form (entries, passwords, multi-line, calendars, lists, combos, checkboxes) | zenity `--forms` and qarma's additions |
  | Files (open one, open several, save, a folder, several folders) | zenity `--file-selection`; kdialog `--getopenfilename --getsavefilename --getexistingdirectory --getopenurl --getsaveurl`; the portal's FileChooser |

- **Notifications** open no window: zenity `--notification` (also with `--listen`) and kdialog
  `--passivepopup` call `org.freedesktop.Notifications.Notify`, which rustop's notification
  daemon shows.

## The three command-line front-ends

The catalogue is the contract. The rules that settle what it leaves open:

- **Whose rules.** The name decides. Where zenity and qarma differ in what a script sees, each
  name gets its own: a colour prints as `rgb(r,g,b)` for zenity and `#rrggbb` for qarma; a date
  pattern is strftime for zenity and a Qt pattern for qarma; `--print-column=ALL` joins a row's
  cells with the separator for zenity and with a tab for qarma. Exit codes are zenity's for both
  names, a timeout's 5 included. kdialog keeps exit code 2 for Escape and a closed window on
  message boxes.
- **Versions.** For zenity follow the 4.4 source where it differs from the installed 4.2.2: it
  accepts more and fixes bugs (the catalogue's zenity section 10). `--version` prints a plain
  `4.x` number for zenity and qarma-as-zenity, and `kdialog X.Y.Z` for kdialog.
- **Bugs.** Follow what the original evidently meant, not the bug, unless a script can see and
  rely on the behaviour. Not copied: qarma's section 7 list (plain `--list` printing column 2,
  `--confirm-overwrite` turning the question off, and the rest); kdialog showing the
  description of `pattern|Description` as a second filter; kdialog treating `~/x` and `./x` as
  web addresses; kdialog's `--passivepopup` hanging without a notification server. Copied,
  because scripts see it: kdialog's exit codes, its checklist output with quotes and a trailing
  space, zenity printing nothing when nothing is selected, the `ZENITY_*` and `DIALOG_*` exit
  code variables.
- **Errors.** An unknown option, a second mode or a bad number fails with the original's exit
  code (255 for zenity, 1 for kdialog) and its message on stderr. qarma's habit of treating
  unknown options as list cells is not copied.
- **Hand-over.** For qarma `--font-selection` and `--dzen` and kdialog `--geticon`, look for
  the real program by name along `PATH`, skipping `~/.local/bin/rustop` and anything that
  resolves to `rustop-dialog` itself, and `exec` it with the original arguments. If there is
  none, fail as the original does on an unknown option.
- **No window.** If `rustop-dialog` cannot open a window at all (no display, or the GPU
  libraries fail to load, as may happen inside Steam's runtime), it hands the call over to the
  real program in the same way, before it has read anything from stdin. With no real program,
  it fails as zenity does without a display: a line on stderr and exit code 1.
- **Text.** One small markup reader serves all three: zenity's Pango tags (`b i u s tt big
  small span` with colour, size and weight, `a href`) and the Qt subset kdialog and qarma
  accept (`b i u br p font color a`). Unknown tags are dropped; text that fails to parse is
  shown as it is. Backslash escapes follow each program's own rule (catalogue, zenity section 8
  and kdialog section 7).
- **Window options.** `--width`, `--height` and kdialog's `--geometry` size the window; a
  position in `--geometry` is ignored. `--attach`, `--embed` and `--modal` are accepted and do
  nothing. `--print-winid` prints `winId: 0`.
- **stdin.** zenity's progress, list and text protocols and qarma's variants are read on a
  thread, line by line, and the window repaints as lines arrive. `--auto-kill` signals the
  process that started `rustop-dialog`.
- **kdialog's progress bar.** `rustop-dialog kdialog --progressbar` starts a detached copy of
  itself with its standard streams on `/dev/null`, waits until that copy owns
  `org.kde.kdialog-<its pid>`, prints `org.kde.kdialog-<pid> /ProgressDialog` and exits 0. The
  copy shows the window and serves `org.kde.kdialog.ProgressDialog` with the standard
  Properties and Introspectable interfaces, until `close`, Cancel or a closed window.
- **`--dontagain file:entry`** reads and writes the same KDE config file kdialog would
  (`~/.config/<file>`, group `[Notification Messages]`), so answers saved by either are shared.

## What the dialogs look like

Colours, font and widget shapes are the ones every rustop window has. Common to all:

- No title bar. The title is drawn at the top left (17 px), a close button at the top right.
  Closing it is "Escape or window closed" for the front-end's exit code. A progress dialog
  with `--no-cancel` has neither Cancel nor the close button.
- Buttons at the bottom right, the default one last and outlined in the accent colour. Enter
  presses the default button, Escape closes. Extra buttons (zenity `--extra-button`) come
  before Cancel.
- A dialog is as large as its content needs, within limits, unless the caller gave a size.
  Lists, text views and the file picker have a default size and can be resized.

```
Alert (classic)                              Entry
┌──────────────────────────────────── ✕ ┐    ┌───────────────────────── ✕ ┐
│ (?)  Delete 3 pictures?               │    │ Rename                     │
│      They will be removed from        │    │ New name for the album:    │
│      ~/Pictures/trip. This cannot     │    │ ┌────────────────────────┐ │
│      be undone.                       │    │ │ Lisbon 2026            │ │
│               [Cancel] [No] [ Yes ]   │    │ └────────────────────────┘ │
└───────────────────────────────────────┘    │           [Cancel] [ OK ]  │
                                             └────────────────────────────┘
List (checklist)                             Progress
┌──────────────────────────────── ✕ ┐        ┌────────────────────────────┐
│ Winetricks                        │        │ Steam                      │
│ Which components should be…       │        │ Downloading update (2 of 3)│
│ ┌ Type to filter ───────────────┐ │        │ ████████████░░░░░░░░       │
│ ☑ corefonts   Microsoft core f… │ │        │ 62 % · about 0:40 left     │
│ ☐ d3dx9       DirectX 9 librar… │ │        │                  [Cancel]  │
│ ☑ vcrun2022   Visual C++ runti… │ │        └────────────────────────────┘
│                  [Cancel] [ OK ]  │
└───────────────────────────────────┘
```

- The alert's icon is painted, not a font glyph, and coloured by meaning: accent for
  information and questions, `warn`, `error`. `--icon` with a file or an icon name replaces it.
- Lists: several columns get a header row, and a click on a header sorts. Typing filters the
  rows. Enter or a double click on a row accepts in a plain list; a click toggles in a check or
  radio list.
- Calendar: a month grid, weeks starting on Sunday. Scale: a slider with its value. Colour:
  egui's colour picker. Text: a scrolling monospace view. Form: labels at the left, fields at
  the right, in the order given.

### The file picker

```
┌─────────────────────────────────────────────────────────────────────────── ✕ ┐
│ Send a picture                                                                │
│ [‹] [↑]  Home › Pictures › trip                            [ Type to filter ] │
├────────────┬────────────────────────────────────────────┬─────────────────────┤
│ Places     │ Name ▴                  Size      Modified │ ┌─────────────────┐ │
│  Home      │ ▣ raw               12 items  Dec 20 09:14 │ │                 │ │
│  Desktop   │ ▣ edited             4 items  Dec 27 18:40 │ │    (picture)    │ │
│  Documents │ ▢ alfama-01.jpg       3.2 MB  Dec 19 16:02 │ │                 │ │
│  Downloads │ ▢ alfama-02.jpg       2.9 MB  Dec 19 16:03 │ └─────────────────┘ │
│ ▸Pictures  │ ▢ belem-tower.png     8.1 MB  Dec 20 11:27 │ alfama-02.jpg       │
│  Videos    │ ▢ tram-28.webp        640 kB  Dec 21 08:55 │ 4032 × 3024         │
│ Bookmarks  │                                            │ 2.9 MB              │
│  widgets   │                                            │ Dec 19 16:03        │
│ Devices    │                                            │                     │
│  backup    │                                            │                     │
├────────────┴────────────────────────────────────────────┴─────────────────────┤
│ [Pictures (*.png *.jpg *.webp *.gif) ▾]                    [Cancel] [ Open ]  │
└───────────────────────────────────────────────────────────────────────────────┘
```

- **Sidebar.** Places are the XDG user folders that exist. Bookmarks are GTK's own file,
  `~/.config/gtk-3.0/bookmarks`, so they are shared with GTK applications. Devices are the
  mounted volumes a user would expect to see (removable and network mounts).
- **Path.** A click on a part goes there. Typing `/` or `~`, or Ctrl+L, turns it into a text
  field with Tab completion. Back and Up are buttons and also Alt+Left and Alt+Up.
- **List.** Folders first; a click on a header sorts. Typing filters the folder. Ctrl+H shows
  hidden files, as in GTK. Enter or a double click goes into a folder or accepts a file. With
  several files allowed, Ctrl and Shift select more.
- **Filter.** The caller's file types in a dropdown at the bottom left. Patterns match without
  regard to case.
- **Preview.** The pane is there only while one picture (png, jpg, webp, gif) is selected. It
  is decoded and scaled down on the worker thread.
- **Folders.** In the folder modes only folders are listed, and Open takes the selected one or,
  with none selected, the one shown.
- **Saving.** A Name field on top, with the name before the extension selected, and a New
  folder button. Before an existing file is replaced a question is shown inside the window
  (always, whatever `--confirm-overwrite` says). Nothing is written or created except a new
  folder the user asked for.
- **Where it opens.** The folder the caller named; else the folder last used; else home.
- **Escape** clears a typed filter first, then closes.

## The portal

- `rustop-dialog portal` is a windowless service on the session bus, owning
  `org.freedesktop.impl.portal.desktop.rustop_dialog` and started by D-Bus on the first request
  (a service file, as `notifications` has). It keeps running; it holds no window and no GL
  context.
- It implements three backend interfaces:

  | Interface | Method | Dialog | What is honoured |
  |---|---|---|---|
  | `FileChooser` | `OpenFile`, `SaveFile`, `SaveFiles` | Files | title, `accept_label`, `multiple`, `directory`, `filters` (patterns and MIME types), `current_filter`, `current_name`, `current_folder`, `current_file`, `files`. `SaveFiles` picks a folder |
  | `Access` | `AccessDialog` | Message | title, subtitle, body, `grant_label`, `deny_label`, `icon` |
  | `AppChooser` | `ChooseApplication`, `UpdateChoices` | List, with the applications' icons | the choices, `last_choice`, the file name or type shown in the text |

- Each request starts `rustop-dialog request`, an internal mode that reads one `Request` as
  JSON on stdin and writes one `Answer` as JSON on stdout. The service turns the answer into the
  D-Bus reply (response 0 for accepted, 1 for cancelled, 2 for a failure).
- Each request's `handle` is exported as an `org.freedesktop.impl.portal.Request` object;
  `Close` on it ends the child.
- MIME type filters are turned into file patterns with the system's own table
  (`/usr/share/mime/globs2`).
- Install pieces: `rustop-dialog.portal` (the name and the three interfaces), the D-Bus service
  file, and three lines for `sway-portals.conf`:

  ```
  org.freedesktop.impl.portal.FileChooser=rustop-dialog;gtk
  org.freedesktop.impl.portal.Access=rustop-dialog;gtk
  org.freedesktop.impl.portal.AppChooser=rustop-dialog;gtk
  ```

  Like themed's portal steps, these are steps the README describes and Matt runs; `make
  install` writes nothing outside `~/.local/bin`.

## Install, PATH and sway

- `make install-dialog` builds `rustop-dialog` into `~/.local/bin` and installs the shims into
  `~/.local/bin/rustop/`. The shims are one script and three links to it, as with the toggle
  scripts: it runs `rustop-dialog` from the folder above its own, with its own file name as the
  first argument and the caller's arguments after it.
- **PATH.** rustop has no single start: sway's config starts each program. The two that start
  other programs are the bar and the woodhouse daemon, so every program either of them starts
  gets `~/.local/bin/rustop` first in its `PATH`, through one function in `rustop-common`.
  woodhouse already builds the `PATH` of what it launches (`path_dirs` in
  `woodhouse/src/actions.rs`). signal-panel then needs no change: its `zenity` is the shim.
- **sway rule**, beside the others in `~/.dotfiles/config/sway/config`:

  ```
  for_window [app_id="me.olenik.rustop-dialog"] floating enable, move position center
  ```

  Not sticky, and with no size: the program sizes its own window. It does not use `Focus` and
  takes no single-instance lock.
- The README gets a section for the program, its row in the products table, the portal and
  PATH steps, and what the program runs. `~/.dotfiles/docs/linux-desktop/README.md` gets the
  rule and the shims.

## Components in rustop-common

Behind one feature (name left to the builder), each usable on its own by any rustop program:

- the markup reader (text with tags in, an egui layout job out);
- the painted alert icons and the button row with a default button;
- the filterable, sortable list with check, radio and multiple selection;
- the month grid (fantical draws one for its own purposes: share it if that comes out
  simpler than two);
- the progress bar;
- the file picker: a model (listing on a worker thread, places, bookmarks, devices, filters,
  sorting, selection) with no egui in it, and its view;
- the picture preview.

Sliders, combo boxes, text fields and the colour picker are egui's own, already styled by
`rustop_common::init`.

## Testing

- **Front-ends, as tables.** Arguments in, `Request` out; `Answer` in, stdout bytes and exit
  code out. One table per program, the rows taken from the catalogue. These are most of the
  contract and need no window.
- **Against the real programs.** An `#[ignore]` test runs the installed zenity and kdialog and
  `rustop-dialog` with the same arguments and a way to end them without input (`--timeout=1`
  prints the current value in zenity; kdialog needs a key press from `scripts/headless key`),
  and compares stdout and the exit code. If they disagree in something this document does not
  name, stop and ask Matt.
- **Windows**, on the off-screen sway only ([statusbar/AGENTS.md](../../../statusbar/AGENTS.md)):
  each dialog kind opened, clicked and typed into with `scripts/headless click` and `key`, and
  a screenshot looked at.
- **The portal**, on a private session bus with the service started by hand, calling the
  backend interfaces directly with `busctl`. `xdg-desktop-portal` itself is not needed for that.
- **Never** start the real zenity's or kdialog's file dialog, or anything else that reaches the
  portal, with the live session bus in the environment: it opens on Matt's desktop.
- **Idle CPU** of an open dialog, with `top`, and of the idle portal service.
- **For Matt to check by hand**, since they need his session and real applications: Steam,
  spotify-launcher, umu-launcher, protontricks and winetricks with the shims in `PATH`;
  signal-panel's `+`; a file chooser from Chromium, Firefox and a GTK 4 application.

## Build order

Each stage leaves something that works by itself.

1. The components for the simple dialogs, and `rustop-dialog zenity` for everything except
   files; the shims, the install and the sway rule.
2. The file picker, and `--file-selection`.
3. The kdialog front-end, with its progress service and `--dontagain`; then qarma's differences.
4. The portal service and its install pieces.
5. PATH in the bar and woodhouse, the README and the dotfiles' documentation.

## My calls

Not put to Matt; each can be changed without touching the rest.

- **The folder is `dialog/`**, which Matt had made, though the package and binary are
  `rustop-dialog` and every other folder has its program's name.
- **Which portal dialogs**: file chooser, permission prompt, app chooser. He saw this list and
  did not object.
- **PATH through the bar and woodhouse.** He said "add it to the launching of rustop", and I
  told him this reading.
- **When no window can be opened, the real program is run instead** (the reviewer's point:
  Steam changes the library path of what it starts, and nobody has run the shims under it yet).
- **The `qarma` name uses zenity's exit codes** throughout: 5 on a timeout, 255 on a bad or
  unknown option. qarma's own values are accidents of its Qt version, and it is not installed.
- **The terminal binding in the sway config is not changed.** Scripts run from a terminal that
  sway's own key opened keep the real zenity; a terminal opened from woodhouse gets the shims.
  (Superseded on the day of the install: Matt asked that any program get the shims, a terminal
  included. `~/.profile`, which greetd reads before it starts sway, now puts the folder first in
  `PATH` for sway sessions; the README has the lines.)
- **`GTK_USE_PORTAL=1`** is set next to `PATH` for the programs the bar and woodhouse start, so
  that GTK 3 applications (Firefox among them) ask the portal for the file chooser. GTK 3 reads
  that variable (the name is in `libgtk-3`); that Firefox follows it is not verified.
- **No change to signal-panel**, given PATH: an earlier idea was to give it the full path.
- **Bookmarks can be added and removed in the picker** (the folder shown, with Ctrl+D or from
  a right click on a folder; a right click on a bookmark removes it), written to GTK's file.
  Without that the section would stay empty here: the file does not exist yet.
- **One remembered folder for the whole desktop**, not one per application.
- **File patterns match without regard to case.** GTK's are case-sensitive, which is why
  signal-panel lists `*.png` and `*.PNG`.
- **The portal's `choices`** (extra dropdowns an application can add to a file chooser, and the
  options of a permission prompt) are not shown and none is returned.
- **`--about`** and zenity's WebKit options (`--html`, `--url`, absent from the installed
  build) fail as unknown options do.
- **A dialog's title is drawn in the window** and closing uses a button there, since sway draws
  no title bar.
- **The portal service keeps running** once started.
- **The catalogue is a file in the repo**, since the builder needs it and it took three long
  readings to make.

## Left to the builder

- The exact types of `Request` and `Answer`, the module layout, and the name of the feature.
- How a window gets the size of its content (volume-panel does this) and its limits.
- Whether the month grid is shared with fantical.
- Which mounts count as devices.
- Notifications through `zbus`, which the program links anyway, or through `notify-send`.
- Where `PATH` is set in the bar: once at its start, or on each program it starts.

## Not verified

- That `xdg-desktop-portal` falls back to gtk for an interface when `rustop-dialog`'s service
  fails to start. For Settings it does; for the others it may pick one backend at its start.
- That Chromium and Firefox ask the portal on this setup.
- With two sways running (the real one and the VNC one), the portal service has one
  environment, so its dialogs open on the sway whose socket D-Bus knows.
- The catalogue's own unchecked items, listed at the end of each of its three parts.
