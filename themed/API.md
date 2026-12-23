# themed API

`themed` is a per-user daemon that controls which colour scheme the rustop apps use. It holds
two **picks**, a light scheme and a dark scheme, and a **mode** (`light`, `dark` or `auto`), and
puts one of the picks into effect. It is the one writer of both; the apps read and watch the
saved-scheme file and never talk to the daemon. Other processes reach it in these ways:

| Channel | Direction | Use it for |
|---|---|---|
| [Unix socket](#socket) | request and reply | Choosing, asking what is chosen and in use, listing schemes |
| [State files](#state-files) | read only | The scheme in use, the picks and the mode, without the daemon |
| [Settings portal](#settings-portal) | D-Bus | Light or dark and the accent colour, for other applications |

The daemon takes no arguments and has no config file. It reads `XDG_RUNTIME_DIR`,
`XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `HOME`, `NOTIFY_SOCKET`, `DBUS_SESSION_BUS_ADDRESS`,
`PATH` (to find `gsettings`) and the machine's time zone, and logs to stderr
(`journalctl --user -u themed`).

## Socket

### Transport

- **Address:** a Unix stream socket at `$XDG_RUNTIME_DIR/themed.sock`, or `/tmp/themed.sock`
  when `XDG_RUNTIME_DIR` is unset or empty.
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
{"dark":false,"dark_id":"gruvbox-dark-medium","day":null,"id":"solarized-light","light_id":"solarized-light","mode":"light","name":"Solarized Light","ok":true}
```

Rust code calls `themed::proto::request(&Request::Get)`, which returns a `Reply`
([src/proto.rs](src/proto.rs)).

### Requests

A request is an object with exactly one key. A second key, an unknown command or a wrong value
is a `bad request` error.

| Request | Does | Successful reply |
|---|---|---|
| `{"get":"current"}` | Reports the choice and the scheme in use | [state](#reply) |
| `{"choose":{"light":"<id>","dark":"<id>","mode":"light"\|"dark"\|"auto"}}` | Stores any of the three in one step | [state](#reply) |
| `{"set":"<id>"}` | Puts that scheme into effect: makes it the pick of its kind and sets the mode to its kind | [state](#reply) |
| `{"list":"schemes"}` | Lists built-in and user schemes, sorted by name | `ok`, `schemes` |

- **`choose`:** each of `light`, `dark` and `mode` may be left out; `{"choose":{}}` changes
  nothing and applies the current choice again (use it after editing a scheme file). `light`
  must name a light scheme and `dark` a dark one. All of it is checked first: a refused request
  changes nothing, even if only one key is wrong.
- **`set`** leaves the other pick alone. Since it sets the mode to `light` or `dark`, it ends
  auto.
- A pick that is not in effect can be changed without anything changing on screen.
- **Every accepted `choose` and `set` rewrites the saved-scheme file,** also when the scheme in
  use stays the same. That is how an open picker learns of a change.
- A request that begins auto can take up to 2 s, the limit on asking `weatherd`.

A scheme's id is its file name without `.yaml`. User schemes are the `*.yaml` files in
`$XDG_CONFIG_HOME/rustop/themes/` (default `~/.config/rustop/themes/`); one with the id of a
built-in replaces it. The folder is read on every request, so new files need no restart.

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
| `schemes` | array of `{id, name, dark}` | `list` |
| `error` | string | When `ok` is false |

Key order is not fixed. Ignore keys you do not know.

### Errors

A failed request is `{"ok":false,"error":"<message>"}`.

| `error` | Meaning |
|---|---|
| `no scheme "<id>"` | `set` or `choose` named no known scheme. Nothing was changed |
| `"<name>" is a dark scheme`, `"<name>" is a light scheme` | `choose` offered a scheme for the wrong pick. Nothing was changed |
| `bad request: <detail>` | Not a valid request (this includes `unknown key "<key>"` and `unknown mode "<mode>"` in `choose`), or 5 s passed without data before it was complete. Nothing was changed |
| `request too long` | The line was over 4096 bytes |
| `write <path>: <detail>` | A state file could not be written. If it was the saved-scheme file, `choice` already holds the new choice |

## State files

Both are in `$XDG_STATE_HOME/rustop/`, or `~/.local/state/rustop/` when `XDG_STATE_HOME` is
unset or not an absolute path. Each is written by writing a temporary file and renaming it.

| File | Content | Written |
|---|---|---|
| `theme` | The id of the scheme in use, on one line. This is what the apps read and watch | At startup, on every accepted `choose` or `set`, and on an automatic switch |
| `choice` | The picks and the mode, one line of JSON: `{"dark":"<id>","light":"<id>","mode":"dark"}` | The same times |

Treat both as read only. `themed` overwrites a hand edit of `theme` the next time it writes, so
use `choose` or `set`.

`themed` and the apps must see the same `XDG_STATE_HOME` and `XDG_CONFIG_HOME`. Variables
exported only in a shell profile do not reach a systemd user service; then a request replies
`ok` and the apps do not change.

**Defaults and repair.** The defaults are light `gruvbox-light-medium`, dark
`gruvbox-dark-medium`, mode `dark`. A pick that names no known scheme, or one of the wrong kind,
is read as its default (if a user file has given the default the other kind's colours, as the
first scheme of the right kind by name); an unknown mode is read as `dark`. The repaired choice is
saved at startup, on the next accepted `choose` or `set` and on an automatic switch, so a user
scheme that cannot be read at that moment is replaced by the default for good and must be chosen
again.

**Without a `choice` file** (the first start after a version that saved one scheme only), the
choice is worked out from `theme`. If that scheme is half of a light and dark pair, both picks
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
  value changes.
- Without a session bus, or when the name is taken, `themed` logs one line and runs without the
  portal. It does not replace an owner and cannot be replaced.

How to make the portal use it: the [install steps](../README.md#install), with
[portal/rustop.portal](portal/rustop.portal) and
[portal/sway-portals.conf](portal/sway-portals.conf). No D-Bus activation file is needed.

**GNOME's setting.** Separately from the portal, `themed` runs
`gsettings set org.gnome.desktop.interface color-scheme prefer-dark` (or `prefer-light`) at
startup and whenever the scheme in use changes between dark and light. If `gsettings` is
missing or fails, that is logged once per run of `themed`, and it is run again on the next accepted
`choose` or `set` or automatic switch. It never reads the desktop's preference back.

## Daemon behaviour

| Behaviour | Value |
|---|---|
| Startup | Replaces a stale socket file, binds, reads or works out the choice (in auto asking `weatherd`), writes both state files, sends `READY=1` to `NOTIFY_SOCKET`, then tells the portal and GNOME. Nothing on D-Bus or `gsettings` delays `READY=1` |
| Idle | Its threads sleep: no polling, and a timer only in auto |
| Single instance | A lock on `themed.lock` beside the socket. A second `themed` exits with status 0 |

The user unit [systemd/themed.service](systemd/themed.service) is `Type=notify`, so
`systemctl --user start themed` returns only once the scheme to use is written and the socket is
bound. Install it after the binary (`make install`):

```sh
install -Dm644 systemd/themed.service ~/.config/systemd/user/themed.service
systemctl --user enable --now themed
```
