# themed API

`themed` is a per-user daemon that controls which colour scheme the rustop apps use. It is the
one writer of the saved choice; the apps read and watch that file and never talk to the daemon.
Other processes reach it in two ways:

| Channel | Direction | Use it for |
|---|---|---|
| [Unix socket](#socket) | request and reply | Switching schemes, asking which is in use, listing them |
| [State file](#state-file) | read only | The saved scheme id, without the daemon |

The daemon takes no arguments and has no config file. It reads `XDG_RUNTIME_DIR`,
`XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `HOME` and `NOTIFY_SOCKET`, and logs to stderr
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
{"dark":false,"id":"solarized-light","name":"Solarized Light","ok":true}
```

Rust code calls `themed::proto::request(&Request::Get)`, which returns a `Reply`
([src/proto.rs](src/proto.rs)).

### Requests

A request is an object with exactly one key. A second key, an unknown command or a wrong value
is a `bad request` error.

| Request | Does | Successful reply |
|---|---|---|
| `{"get":"current"}` | Reports the scheme in use | `ok`, `id`, `name`, `dark` |
| `{"set":"<id>"}` | Makes that scheme the saved choice | `ok`, `id`, `name`, `dark` |
| `{"list":"schemes"}` | Lists built-in and user schemes, sorted by name | `ok`, `schemes` |

A scheme's id is its file name without `.yaml`. User schemes are the `*.yaml` files in
`$XDG_CONFIG_HOME/rustop/themes/` (default `~/.config/rustop/themes/`); one with the id of a
built-in replaces it. The folder is read on every request, so new files need no restart.

`get` never writes. If the saved choice is missing, empty or names no known scheme, it reports
the default, `gruvbox-dark-medium`, which is what the apps show.

### Reply

| Key | Type | Present |
|---|---|---|
| `ok` | bool | Always |
| `id` | string | `get`, `set` |
| `name` | string | `get`, `set`: the display name |
| `dark` | bool | `get`, `set`: true when the background is darker than the text |
| `schemes` | array of `{id, name, dark}` | `list` |
| `error` | string | When `ok` is false |

Key order is not fixed. Ignore keys you do not know.

### Errors

A failed request is `{"ok":false,"error":"<message>"}`.

| `error` | Meaning |
|---|---|
| `no scheme "<id>"` | `set` named no known scheme. Nothing was changed |
| `bad request: <detail>` | The line was not a valid request, or 5 s passed without data before it was complete |
| `request too long` | The line was over 4096 bytes |
| `write <path>: <detail>` | `set` could not save the choice |

## State file

- **Path:** `$XDG_STATE_HOME/rustop/theme`, or `~/.local/state/rustop/theme` when
  `XDG_STATE_HOME` is unset or not an absolute path.
- **Content:** a scheme id on one line.
- **Written:** at startup if needed and on `set`, by writing a temporary file and renaming it.

`themed` and the apps must see the same `XDG_STATE_HOME` and `XDG_CONFIG_HOME`. Variables
exported only in a shell profile do not reach a systemd user service; then a `set` replies `ok`
and the apps do not change.

Treat it as read only. Editing it by hand still repaints the rustop apps, but goes around the
daemon; use `set`.

## Daemon behaviour

| Behaviour | Value |
|---|---|
| Startup | Writes the default over a missing, empty or unknown saved choice, replaces a stale socket file, binds, then sends `READY=1` to `NOTIFY_SOCKET` |
| Idle | Blocks in `accept()`; no timers, no polling |
| Single instance | A lock on `themed.lock` beside the socket. A second `themed` exits with status 0 |

The user unit [systemd/themed.service](systemd/themed.service) is `Type=notify`, so
`systemctl --user start themed` returns only once the saved choice is valid and the socket
accepts connections. Install it after the binary (`make install`):

```sh
install -Dm644 systemd/themed.service ~/.config/systemd/user/themed.service
systemctl --user enable --now themed
```
