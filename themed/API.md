# themed API

`themed` is a per-user daemon that controls which colour scheme the rustop apps use. It holds
two **picks**, a light scheme and a dark scheme, and a **mode** (`light`, `dark` or `auto`), and
puts one of the picks into effect. It is the one writer of both; the apps read and watch the
saved-scheme file and never talk to the daemon. When asked to, it also makes [other toolkits'
apps](#other-apps) follow. Other processes reach it in these ways:

| Channel | Direction | Use it for |
|---|---|---|
| [Unix socket](#socket) | request and reply | Choosing, asking what is chosen and in use, listing schemes |
| [State files](#state-files) | read only | The scheme in use, the picks and the mode, without the daemon |
| [Settings portal](#settings-portal) | D-Bus | Light or dark and the accent colour, for other applications |

The daemon takes no arguments and has no config file of its own; it reads the window settings that
system-settings saves in `$XDG_CONFIG_HOME/rustop/windows` and `sway-settings`. It reads
`SWAYSOCK`, `XDG_RUNTIME_DIR`,
`XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `HOME`, `NOTIFY_SOCKET`,
`DBUS_SESSION_BUS_ADDRESS`, `PATH` (to find the programs it runs) and the machine's time zone, and logs to stderr
(`journalctl --user -u themed`).

## Socket

### Transport

- **Address:** a Unix stream socket at `$XDG_RUNTIME_DIR/themed.sock`, or `/tmp/themed.sock`
  when `XDG_RUNTIME_DIR` is unset or not an absolute path.
- **Framing:** send one JSON object followed by `\n`. The daemon answers with one JSON object
  followed by `\n` and closes the connection. Closing your write side in place of the `\n` also
  works.
- **One request per connection.** Anything after the first line is ignored.
- **Request size:** at most 4096 bytes, not counting the `\n`.
- **Daemon timeouts:** 5 s without data while receiving the request line (each read starts it
  again, so the total time has no limit), 5 s per write of the reply.
- **Access control:** file permissions only (the socket is mode `0600`). There is no
  authentication and no version field.
- **Not running:** the connect fails (no socket file, or connection refused).

### Quick start

```sh
printf '{"set":"solarized-light"}\n' \
  | socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/themed.sock"
```

```json
{"apps":false,"apps_notes":[],"dark":false,"dark_id":"gruvbox-dark-medium","day":null,"id":"solarized-light","light_id":"solarized-light","mode":"light","name":"Solarized Light","ok":true}
```

Rust code calls `themed::proto::request(&Request::Get)`, which returns a `Reply`
([src/proto.rs](src/proto.rs)).

### Requests

A request is an object with exactly one key. A second key, an unknown command or a wrong value
is a `bad request` error.

| Request | Does | Successful reply |
|---|---|---|
| `{"get":"current"}` | Reports the choice and the scheme in use | [state](#reply) |
| `{"choose":{"light":"<id>","dark":"<id>","mode":"light"\|"dark"\|"auto","apps":true\|false}}` | Stores any of the four in one step | [state](#reply) |
| `{"set":"<id>"}` | Puts that scheme into effect: makes it the pick of its kind and sets the mode to its kind | [state](#reply) |
| `{"list":"schemes"}` | Lists the installed and the user's schemes, sorted by name | `ok`, `schemes` |

- **`choose`:** each of `light`, `dark`, `mode` and `apps` may be left out; `{"choose":{}}` changes
  nothing and applies the current choice again (use it after editing a scheme file). `light`
  must name a light scheme and `dark` a dark one. All of it is checked first: a refused request
  changes nothing, even if only one key is wrong. `apps` is a boolean: whether [other toolkits'
  apps](#other-apps) follow the scheme.
- **`set`** leaves the other pick alone. Since it sets the mode to `light` or `dark`, it ends
  auto.
- A pick that is not in effect can be changed without anything changing on screen.
- **Every accepted `choose` and `set` rewrites the saved-scheme file,** also when the scheme in
  use stays the same. That is how an open picker learns of a change.
- A request that begins auto can take up to 2 s, the limit on asking `weatherd`.

A scheme's id is its file name without `.yaml`. The schemes are the `*.yaml` files in two
folders: those `make install` puts in `$XDG_DATA_HOME/rustop/themes/` (default
`~/.local/share/rustop/themes/`), then the user's in `$XDG_CONFIG_HOME/rustop/themes/` (default
`~/.config/rustop/themes/`), where one with the id of an installed scheme replaces it. Both are
read on every request, so new files need no restart and no rebuild. `gruvbox-dark-medium` and
`gruvbox-light-medium` are also compiled in, so the defaults are always listed; a scheme that has
no file cannot be put into effect, and the request is refused with `no file for the scheme …`.

`get` never writes.

### Reply

| Key | Type | Present |
|---|---|---|
| `ok` | bool | Always |
| `light_id` | string | `get`, `choose`, `set`: the light pick |
| `dark_id` | string | `get`, `choose`, `set`: the dark pick |
| `mode` | string | `get`, `choose`, `set`: `light`, `dark` or `auto` |
| `day` | bool or null | `get`, `choose`, `set`: whether it is day; null unless the mode is auto |
| `id` | string | `get`, `choose`, `set`: the scheme in use |
| `name` | string | `get`, `choose`, `set`: its display name |
| `dark` | bool | `get`, `choose`, `set`: true when its background is darker than the text |
| `apps` | bool | `get`, `choose`, `set`: whether other toolkits' apps follow. A `themed` from before this leaves it out |
| `apps_notes` | array of strings | `get`, `choose`, `set`: the [parts that cannot run](#notes) on this machine; empty when `apps` is false |
| `schemes` | array of `{id, name, dark}` | `list` |
| `error` | string | When `ok` is false |

Key order is not fixed. Ignore keys you do not know.

### Errors

A failed request is `{"ok":false,"error":"<message>"}`.

| `error` | Meaning |
|---|---|
| `no scheme "<id>"` | `set` or `choose` named no known scheme. Nothing was changed |
| `"<name>" is a dark scheme`, `"<name>" is a light scheme` | `choose` offered a scheme for the wrong pick. Nothing was changed |
| `other apps: no home or config folder` | `choose` asked for `"apps":true`, but neither `HOME` nor the `XDG_CONFIG_HOME` and `XDG_DATA_HOME` pair gives a folder. Nothing was changed |
| `bad request: <detail>` | Not a valid request (this includes `unknown key "<key>"`, `unknown mode "<mode>"` and an `apps` that is not a boolean, `expected a boolean`, in `choose`), or 5 s passed without data before it was complete. Nothing was changed |
| `request too long` | The line was over 4096 bytes |
| `write <path>: <detail>` | A state file could not be written. If it was the saved-scheme file, `choice` already holds the new choice |

## State files

Both are in `$XDG_STATE_HOME/rustop/`, or `~/.local/state/rustop/` when `XDG_STATE_HOME` is
unset or not an absolute path. Each is made beside its place under a temporary name and renamed.

| File | Content | Written |
|---|---|---|
| `theme` | A symlink to the file of the scheme in use, by its absolute path. The apps read the file it leads to, and take its name without `.yaml` as the id | At startup, on every accepted `choose` or `set`, and on an automatic switch |
| `choice` | The picks, the mode and the other-apps switch, one line of JSON: `{"apps":false,"dark":"<id>","light":"<id>","mode":"dark"}` | The same times |

The folder also holds [the saved originals](#files-and-settings) while other apps follow.

Treat both as read only, and use `choose` or `set`. `themed` points `theme` again the next time
it writes, and text written to `theme` goes into the scheme file it leads to (the installed ones
are read-only for that reason).

**What the apps watch.** The folder, for its entry `theme`: they read the scheme again when the
link is renamed into place (as `themed` does it), made in place (`ln -s`), moved away or deleted.
They do not watch the scheme file: after editing the one in use, send `{"choose":{}}`, which
points the link again. A `theme` that is no symlink, as versions before the link wrote it, or one
that leads to no readable scheme, shows `gruvbox-dark-medium`; `themed` replaces it at its start.

`themed` and the apps must see the same `XDG_STATE_HOME`, and `themed` and the pickers the same
`XDG_DATA_HOME` and `XDG_CONFIG_HOME`. Variables
exported only in a shell profile do not reach a systemd user service; then a request replies
`ok` and the apps do not change.

**Defaults and repair.** The defaults are light `gruvbox-light-medium`, dark
`gruvbox-dark-medium`, mode `dark`, `apps` false (also when the key is missing or not a boolean). A pick that names no known scheme, or one of the wrong kind,
is read as its default (if a user file has given the default the other kind's colours, as the
first scheme of the right kind by name); an unknown mode is read as `dark`. The repaired choice is
saved at startup, on the next accepted `choose` or `set` and on an automatic switch, so a user
scheme that cannot be read at that moment is replaced by the default for good and must be chosen
again.

**Without a `choice` file**, the choice is worked out from the scheme `theme` names. If that scheme is half of a light and dark pair, both picks
come from the pair; otherwise it fills the pick of its kind and the other is the default. The
mode is the scheme's kind. A saved `atelier-cave` becomes light `atelier-cave-light`, dark
`atelier-cave`, mode `dark`. With no usable `theme` either, the defaults apply.

**Pairs.** Two schemes are a pair when their ids are the same once the hyphen-separated words
`light`, `dark` and `night` are removed, they are the only two such schemes, and one is light and
the other dark by their colours.

## Auto

In `auto` the light pick is in use by day and the dark pick by night. Day runs from today's
sunrise to today's sunset at the place `weatherd` watches (the one chosen in the weather popup).

- **Sun times** come from [`weatherd`](../weather/API.md): `{"get":"watched"}` on
  `$XDG_RUNTIME_DIR/weatherd.sock`, given at most 2 s.
- **One timer.** `themed` sets a wall-clock timer for the next sunrise or sunset and sleeps. It
  asks `weatherd` again when the timer fires or the machine's clock is set, so a new watched
  place is picked up then. To pick it up at once, leave auto and choose it again. Outside auto
  there is no timer.
- **While `weatherd` is away** (not running, too slow, still restoring), the last good answer
  is used for as long as it covers today and tomorrow. It is not saved across restarts.
- **Otherwise** day is 07:00 to 19:00 in the machine's local time: no good answer yet, no place
  set, or a forecast without usable sunrise and sunset for today and tomorrow.
- **Clock changes.** Tomorrow's sunrise, from `weatherd` or the clock, is worked out with today's
  UTC offset. So on the two mornings a year when the clocks change (at the watched place, or for
  the 07:00 in the machine's zone) the switch can be an hour off, until the timer fires and
  everything is worked out again.
- **At startup** in auto, if there are no sun times yet, it asks again every 30 s, at most five
  times. So the desktop may switch once, shortly after login.

## Settings portal

For xdg-desktop-portal, `themed` is a Settings backend on the session bus.

| | |
|---|---|
| Bus name | `org.freedesktop.impl.portal.desktop.rustop` |
| Object | `/org/freedesktop/portal/desktop` |
| Interface | `org.freedesktop.impl.portal.Settings`, `version` 2: `Read`, `ReadAll`, `SettingChanged` |

It serves two keys of the namespace `org.freedesktop.appearance`:

| Key | Type | Value |
|---|---|---|
| `color-scheme` | `u` | 1 when the scheme in use is dark, 2 when it is light |
| `accent-color` | `(ddd)` | The scheme's accent colour, red, green and blue from 0 to 1 |

- `Read` of anything else is the error `org.freedesktop.portal.Error.NotFound`, so that the
  portal asks its next backend (gtk) for it, `contrast` included.
- `ReadAll` returns the two keys when the list of namespaces is empty or has `""`,
  `org.freedesktop.appearance` or a prefix of it ending in `*`; otherwise nothing.
- `SettingChanged` is sent for both keys once when the name is acquired, then for each key whose
  value changes. It is also sent for `contrast` when [other apps](#order-of-an-update) are to read
  their colours again, though `Read` and `ReadAll` never give that key.
- Without a session bus, or when the name is taken, `themed` logs one line and runs without the
  portal. It does not replace an owner and cannot be replaced.

How to make the portal use it: the [install steps](../README.md#install), with
[portal/rustop.portal](portal/rustop.portal) and
[portal/sway-portals.conf](portal/sway-portals.conf). No D-Bus activation file is needed.

**GNOME's setting.** Separately from the portal, `themed` runs
`gsettings set org.gnome.desktop.interface color-scheme prefer-dark` (or `prefer-light`) at
startup and whenever the scheme in use changes between dark and light. If `gsettings` is
missing or fails, that is logged once per run of `themed`, and it is run again on the next accepted
`choose` or `set` or automatic switch. It never reads this preference back.

## Other apps

With `apps` true, `themed` makes Qt 6 and KDE, GTK 3, GTK 4 and libadwaita apps (and Firefox,
through GTK) and the Herdr desktop app show the scheme in use. What a user needs installed and what
they will notice is in the [manual](../README.md#other-apps-follow).

### Sway only

`themed` changes things only in a sway session, checked at each update: `systemctl --user
show-environment` must print an `XDG_CURRENT_DESKTOP=` line whose value, split on `:`, contains
`sway` (case ignored) and, if it prints a `SWAYSOCK=` line, that socket must accept a connection. A
failed command means not sway. The command is given 5 s for an update and 1 s for a reply, so a
slow `systemctl` can put `not a sway session` in a reply while updates still run.

After an update with `SWAYSOCK` set, `themed` holds one idle connection to sway's socket. When sway
closes it, `themed` checks again and gives `org.gtk.Settings` up. Without `SWAYSOCK` in systemd's
user environment that happens only at the next publish.

At a login, `themed` can be running before sway has passed its environment to systemd. Running
`themed` again then makes the running one apply the choice again. If none is running, the new one
becomes the daemon and keeps the systemd unit from starting, so the line for this in the
[sway setup](../README.md#sway-setup) starts the unit first.

### Files and settings

`config` is `$XDG_CONFIG_HOME` or `~/.config`, `data` is `$XDG_DATA_HOME` or `~/.local/share`
(a relative value counts as unset), and `state` is the folder of the [state files](#state-files).

| What | Written | When `apps` is turned off |
|---|---|---|
| `data/color-schemes/RustopA.colors`, `RustopB.colors` | The KDE colour scheme. The one not in use is written and applied with `plasma-apply-colorscheme <id>`, so two ids take turns | Files stay. If KDE still names one of them, the saved scheme is applied, or `BreezeLight` when none was saved; skipped if that scheme is not installed |
| `config/gtk-3.0/colors.css`, `config/gtk-4.0/colors.css` | Breeze's named colours; only with the Breeze GTK theme installed. A symbolic link is replaced by a file | Put back: the old content or link, or left as an empty file if there was none, since `gtk.css` still imports it |
| `config/gtk-4.0/rustop.css` | libadwaita's named colours | Emptied |
| `config/herdr-app/themes/rustop.json` | The Herdr desktop app's theme; only where the folder `config/herdr-app/themes` exists, which `themed` never creates. Replaced by renaming a temporary file, since Herdr reads it again at once. Its change alone does not start the reload (steps 7 to 9 [below](#order-of-an-update)) | File stays: a Herdr window that shows it would drop to a built-in theme without it |
| `config/gtk-3.0/gtk.css`, `config/gtk-4.0/gtk.css` | `@import 'colors.css';` added at the top of both, only with the Breeze GTK theme installed, and `@import 'rustop.css';` of the GTK 4 one, with or without it; each unless already imported. A link is followed | Lines stay |
| `org.gnome.desktop.interface gtk-theme` | `Breeze`; only with the Breeze GTK theme installed | Saved value |
| `org.gnome.desktop.interface icon-theme` | `breeze` or `breeze-dark`; only if it is one of those two | Saved value |
| `org.gnome.desktop.interface font-name` | One space or two before the size, the other each time, so that Firefox reads again | Changed once more; the original spacing is not saved |
| `state/apps-saved` | Before the first change: the GTK theme, icon theme and KDE scheme name (never one of rustop's own), and the target of a `colors.css` that was a link, as JSON | Removed |
| `state/apps-saved-gtk3.css`, `state/apps-saved-gtk4.css` | Before the first change: a copy of each `colors.css` that was a file | Removed |

`themed` also reads `org.gnome.desktop.a11y.interface high-contrast`; it never writes an
accessibility setting. The settings are read and set with `gsettings`, and `sha1sum` is used to
find the name of a KDE scheme that `kdeglobals` gives by hash only. The programs of an update are
run with `QT_QPA_PLATFORM=offscreen`, since KDE's tool needs a display or that.

If the originals cannot be saved, nothing is changed. A setting whose original could not be read is
left alone. If something fails while turning off, the saved files stay and the next publish tries
again. Failures are logged, once per message while updating.

### Order of an update

An update runs at startup, on every accepted `choose` or `set` and on an automatic switch, while
`apps` is true. Newer changes that arrive during one are merged into the next.

1. The sway check. If it is not sway, `org.gtk.Settings` is given up and nothing else happens.
2. `org.gtk.Settings` is offered, if the reload module is installed, then 200 ms if it was not
   offered already.
3. The originals are saved (first time only).
4. The KDE colour scheme is written and applied.
5. The CSS files and import lines are written, then Herdr's theme.
6. `gtk-theme` and `icon-theme` are set.
7. 200 ms.
8. `SettingChanged("org.freedesktop.appearance", "contrast", …)` is emitted twice, with the opposite
   of the user's high-contrast value and then the value itself. GTK 4 and libadwaita apps read their
   colour files again on this; it needs the [portal](#settings-portal) set up.
9. 200 ms, then the `font-name` change.

If nothing would differ from what is there, steps 4 to 9 change nothing. Turning `apps` off restores
in any session, not only sway, and ends with the same reload.

### GTK 3's reload module

To have running GTK 3 apps load KDE's `colorreload-gtk-module` (from `kde-gtk-config`), `themed`
takes a second name on the session bus:

| | |
|---|---|
| Bus name | `org.gtk.Settings` |
| Object | `/org/gtk/Settings` |
| Interface | `org.gtk.Settings`, property `Modules` = `"colorreload-gtk-module"` |

It is requested only while other apps follow, in sway, with the module installed, and released
otherwise. It is not queued for or taken from another owner: while `kded6` has it, `themed` logs
that once and tries again at each update.

### Notes

The texts of `apps_notes`, in this order. Each is checked when a reply is made.

| Note | When |
|---|---|
| `not a sway session` | The [sway check](#sway-only) fails within 1 s |
| `GTK: gsettings not installed` | No executable `gsettings` on `PATH` |
| `GTK: Breeze theme not installed` | Neither `/usr/share/themes/Breeze` nor `data/themes/Breeze` has a `gtk-3.0` folder |
| `GTK 3: live reload not installed` | No `gtk-3.0/modules/libcolorreload-gtk-module.so` under `/usr/lib`, `/usr/lib64` or a folder in `/usr/lib` |
| `GTK 4: live reload needs the portal steps` | No `xdg-desktop-portal/portals/rustop.portal` in `data` or `/usr/share`, or no file ending in `portals.conf` that mentions `rustop` in `config/xdg-desktop-portal` or `/etc/xdg/xdg-desktop-portal` |
| `Qt: plasma-apply-colorscheme not installed` | No executable `plasma-apply-colorscheme` on `PATH` |
| `other apps: no home or config folder` | Alone: the switch was saved as on, but there is no folder to write to |

## Daemon behaviour

| Behaviour | Value |
|---|---|
| Startup | With `SWAYSOCK` set, sends that sway the window settings. Then replaces a stale socket file, binds, reads or works out the choice (in auto asking `weatherd`), writes both state files, sends `READY=1` to `NOTIFY_SOCKET`, then tells the portal and GNOME. Nothing on D-Bus or `gsettings` delays `READY=1` |
| Idle | Its threads sleep: no polling, and a timer only in auto. The only other waits are the short ones inside an [update](#order-of-an-update) |
| Window settings | Those saved by system-settings, or 8 px corners when none are, the settings with a default of rustop's own, and the windows' one border: 3 px on top, painted in the accent on the focused window, at half strength on the one under the pointer and not at all on the others |
| Window colours | At every write of `theme`, sends the accent, and a shadow colour that comes from the scheme, to each sway whose `sway-ipc.*` socket in `$XDG_RUNTIME_DIR` accepts a connection |
| Single instance | A lock on `themed.lock` beside the socket. A second `themed` also sends the window settings when `SWAYSOCK` is set, then sends the running one `{"choose":{}}`, so that it publishes again, and exits with status 0; if it gets no answer, or an error, it logs one line and exits with status 1 |

The user unit [systemd/themed.service](systemd/themed.service) is `Type=notify`, so
`systemctl --user start themed` returns only once the scheme to use is written and the socket is
bound. Install it after the binary (`make install`):

```sh
install -Dm644 systemd/themed.service ~/.config/systemd/user/themed.service
systemctl --user enable --now themed
```
