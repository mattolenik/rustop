# rustop-dialog

One set of dialogs for whatever asks for one: scripts written for `zenity`, `qarma` or `kdialog`,
and applications that ask the desktop portal for a file chooser, a permission prompt or an
"Open with…" list. A script gets the options, output and exit codes of the program it was written
for; the window is rustop's. Each dialog is a process of its own and nothing stays running, except
the small portal service once it has been asked for something.

| Alert | Checklist |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/alert-dark.png"><img alt="A question with Keep and Delete" src="docs/screenshots/alert-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/checklist-dark.png"><img alt="A checklist with a filter above it" src="docs/screenshots/checklist-light.png"></picture> |

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/open-dark.png"><img alt="The file picker with a picture selected and its preview at the right" src="docs/screenshots/open-light.png"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/save-dark.png"><img alt="The file picker saving a file" src="docs/screenshots/save-light.png"></picture>

The install steps, the portal steps and the sway rule are in the [root README](../README.md#install).
After the portal's service file is installed, the session bus has to read it:

```sh
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig
```

dbus-broker and dbus-daemon notice a new file by themselves only if the folder it is in was there when
they started.

## How it is called

| Command | What it does |
|---|---|
| `rustop-dialog zenity <zenity's arguments>` | Any zenity dialog |
| `rustop-dialog qarma <qarma's arguments>` | The same, with qarma's additions and output formats |
| `rustop-dialog kdialog <kdialog's arguments>` | Any kdialog dialog |
| `rustop-dialog portal` | The portal service, started by D-Bus on the first request |
| `rustop-dialog request` | Used by the portal service: one dialog as JSON on stdin, the answer as JSON on stdout |

`make install-dialog` puts the program in `~/.local/bin` and three shims, `zenity`, `qarma` and
`kdialog`, in `~/.local/bin/rustop/`. That folder is not on your `PATH`. The bar and the woodhouse
daemon put it first in the `PATH` of what they start, and set `GTK_USE_PORTAL=1` there, so that
GTK 3 applications ask the portal; both only while the folder exists. With that variable GTK 3 no
longer asks `themed` which modules to load, so they also add `colorreload-gtk-module` to
`GTK_MODULES`: without it running GTK 3 apps and Firefox keep the last scheme's colours. Everything else on the
machine keeps the real programs. To try a script with the shims:

```sh
PATH="$HOME/.local/bin/rustop:$PATH" ./script
```

`RUSTOP_DIALOG_BIN` makes the shims run another build.

**The portal.** `rustop-dialog portal` serves FileChooser, Access (permission prompts) and AppChooser
("Open with…") as `org.freedesktop.impl.portal.desktop.rustop_dialog`, and starts one child per
request. The gtk backend keeps every other interface but Screenshot and ScreenCast, which are wlr's.

**Handed to the real program**, if one is on `PATH`: qarma's `--font-selection` and `--dzen`,
kdialog's `--geticon`, and any call when no window can be opened (no display, or GPU libraries that
do not load). A call is handed over once; `RUSTOP_DIALOG_HANDED_OVER` in the environment marks it.

**Notifications.** zenity's `--notification` and kdialog's `--passivepopup` go to the notification
daemon.

## The windows

- Enter presses the outlined button and Escape closes, which a script sees as it would from the
  real program. A click on another window never closes a dialog.
- In a list, type to filter, and click a heading to sort. Space or a click ticks a row; in a plain
  list Enter or a double click accepts it.

**The file picker**

| To | Do this |
|---|---|
| Filter the folder | Type; Escape clears it, and closes when there is nothing to clear |
| Go to a path | Type `/` or `~`, or press Ctrl+L; Tab completes |
| Go back, go up | Alt+Left, Alt+Up, or the buttons; Backspace with nothing typed goes up too |
| Show hidden files | Ctrl+H |
| Bookmark the folder shown | Ctrl+D; right-click a folder to add that one, or a bookmark to remove it |
| Select several, where the caller allows it | Ctrl+click, Shift+click |
| Sort | Click Name, Size or Modified |

- The sidebar has your XDG user folders, GTK's bookmarks and the mounted removable and network
  drives.
- One selected picture (png, jpg, webp, gif) is shown at the right.
- It opens in the folder the caller named, else in the last one used, else at home.
- When saving, **New folder** makes one, and replacing a file is always asked about.

**What it writes:** `$XDG_STATE_HOME/rustop-dialog/last-folder`; GTK's
`~/.config/gtk-3.0/bookmarks`, when you add or remove one; the KDE config file a script names with
kdialog's `--dontagain file:entry` (`~/.config/<file>`, shared with the real kdialog); and a new
folder you ask for. The chosen files themselves are the caller's to write.

## Limits

- **Qt and KDE applications** under `QT_QPA_PLATFORMTHEME=kde` use KDE's own file dialog, and ask
  neither kdialog nor the portal.
- **What sway itself starts** gets the shims only with the lines for `~/.profile` in the root
  README's Install section, which put the folder first in `PATH` before sway starts. Without them a
  terminal or a popup opened by one of sway's key bindings runs the real zenity and kdialog, and
  only what the bar and woodhouse start gets the shims.
- **Programs that D-Bus or systemd start** (not sway, the bar or woodhouse) have the session
  manager's `PATH`, not sway's, and run the real zenity and kdialog.
- **Not tied to the caller's window.** `--attach`, `--embed`, `--modal` and the portal's
  `parent_window` do nothing; a dialog is centred on the screen.
- **zenity:** `--about`, `--html`, `--url` and `--no-interaction` fail as unknown options, and
  `--help` is a short usage. A list or scale that cannot be shown (no columns, a minimum above the
  maximum) exits 255 where zenity exits 0.
- **A list in zenity's `--forms`** follows zenity 4.4: its first row is selected at the start, and the
  cells of a row are printed with commas between them. The installed 4.2.2 selects it only when the
  list is the first field, prints a last field's cells with nothing between them, and otherwise a
  comma too many.
- **kdialog:** `--getcolor` does not start with a colour from the clipboard, MIME filters show their
  patterns instead of KDE's descriptions, and some of its warnings on stderr are not printed.
- **qarma:** titles, texts and exit codes that qarma would choose itself are zenity's, and
  notification hints are not passed on.
- **Bytes that are not UTF-8** in a list's cells, in kdialog's tags and in an entry's text are answered
  as U+FFFD, the replacement character, where the originals answer the bytes. File names keep theirs.
- **The portal's `choices`** (extra options in a file chooser or a permission prompt) are not shown,
  and none is returned.
- **Local files only.** `--getopenurl` and `--getsaveurl` pick local files and print `file://`
  addresses.
- **A mount that hangs** holds up the sidebar and every later folder in that dialog. Cancel and
  Escape still work.
- **Long texts.** A read-only text keeps a selection only while it is in view and has no select-all.
  An editable one over 256 KiB is shown read-only and returned unchanged. Of a text
  file or a pipe the first 64 MiB are read, with a warning on stderr if there is more; what OK
  prints from an editable text is then cut off too.
- **A list fed by an endless stdin** grows without limit, as zenity's does.
- **A library that stops the program from loading at all** (a broken one on `LD_LIBRARY_PATH`, exit
  code 127) also stops it from handing over to the real one.
- **Two sways at once:** the portal service has one environment, so its dialogs open on the sway
  whose socket D-Bus knows.

## Not verified

- The real `xdg-desktop-portal` in front of the service, D-Bus starting it from its service file,
  and the fall back to the gtk backend when it does not start. Its interfaces were called directly on
  a private bus.
- That Chromium and Firefox ask the portal on this setup.
- Steam, spotify-launcher, umu-launcher, protontricks and winetricks with the shims, Steam's runtime
  above all.
- Not seen on screen: the mouse wheel; Ctrl+click and Shift+click, Ctrl+H, Ctrl+D, Alt+Left, Alt+Up
  and the devices in the file picker (their code has tests, the wheel has none); kdialog's
  `--newpassword` and `--imginputbox`; a click on a notification shown by the real daemon.
- What [the catalogue](docs/superpowers/research/2026-12-28-cli-contracts.md) of the three command
  lines lists as not checked, at the end of each of its parts.

## Testing

`make test` opens no window. What the programs answer is tested as tables, arguments to dialog and
answer to output, against [the catalogue](docs/superpowers/research/2026-12-28-cli-contracts.md) of
the three command lines.

`tests/real.rs` runs the installed zenity and kdialog beside `rustop-dialog` and compares stdout and
exit codes. It needs an off-screen sway, a private D-Bus **and** a scratch home, and refuses to run
without them: on the live session a real program's dialog would open on your desktop. From the
repository root, in `sh` or `bash`:

```sh
( cd statusbar
  export STATUSBAR_HEADLESS_DIR=/run/user/$(id -u)/rustop-dialog-test
  scripts/headless start && eval "$(scripts/headless env)" || exit 1
  export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" HOME="$(mktemp -d)"
  export XDG_CONFIG_HOME="$HOME/.config" XDG_STATE_HOME="$HOME/.local/state" XDG_CACHE_HOME="$HOME/.cache" XDG_DATA_HOME="$HOME/.local/share"
  unset DISPLAY PULSE_SERVER PIPEWIRE_RUNTIME_DIR
  cd .. && dbus-run-session -- cargo test -p rustop-dialog --test real -- --ignored --test-threads=1
  statusbar/scripts/headless stop )
```

It takes about two minutes. File choosers and notifications are left out: the real ones go through
the portal and the notification daemon. Where the two differ on purpose, the test says so and checks
both answers.
