# Woodhouse

A resident launcher and Alt+Tab window switcher for sway (swayfx), written in Rust with
egui on a Wayland layer-shell overlay. It runs as a systemd user service, appears
instantly, covers fullscreen windows, and shows live window thumbnails.

Design: [docs/superpowers/specs/2026-12-08-woodhouse-design.md](docs/superpowers/specs/2026-12-08-woodhouse-design.md)

## Commands

| Command | What it does |
|---|---|
| `woodhouse daemon` | The resident process (run by systemd; a second copy exits 0) |
| `woodhouse apps` | Show the launcher; toggles it closed if already showing |
| `woodhouse windows` | Show the switcher, or step to the next window if showing |
| `woodhouse windows --prev` | Same, stepping backwards |

Clients talk to the daemon over `$XDG_RUNTIME_DIR/woodhouse.sock`; if it is not
running they start the service and retry.

## Keys

Launcher (Super+Space / Super+D / the bar's Apps button):

- An empty search lists the apps you opened most recently, a faint line, then every
  other app by how often you open it.
- Type to fuzzy-search apps, running windows, commands on `$PATH` and a web-search row.
- Maths shows its result as the first row: `3*3+2`, `sqrt(2)*pi`, `sin(30°)`,
  `5 km/h -> mph`, `100 °F to °C`, `30 min + 2 h` ([numbat](https://numbat.dev/) syntax).
  Enter copies it to the clipboard, and the row below searches the web for it instead.
  Text needs an operator, a call or a conversion to count, so `42` or `e` search as usual;
  a leading `=` always calculates (`=e`, `=5 km`) and lists nothing else. Currencies
  (`10 USD -> EUR`) use the ECB's daily rates, downloaded with `curl` when the daemon starts.
- Enter launches (or focuses the running app); Shift+Enter opens a second instance.
- Up on an empty query shows past searches. `!w`, `!aw`, `!yt` etc. are DuckDuckGo bangs.
- Ctrl+Enter runs the typed text as a shell command.
- Ctrl+V or Shift+Insert pastes the clipboard into the search.
- Esc clears the typed text; Esc on an empty search closes. A click outside also closes.

Switcher (Alt+Tab / Alt+Shift+Tab): windows in most-recently-used order, minimized
ones last. A quick tap goes to the previous window; hold Alt to step, release to switch.

## Configuration

`$XDG_CONFIG_HOME/woodhouse/woodhouse.ini` (usually `~/.config/woodhouse/woodhouse.ini`),
written with the defaults on first start and read when the daemon starts, so restart the
service after editing it.

| Key | Default | What it does |
|---|---|---|
| `recent_items_count` | `6` | Recently opened apps listed first on an empty search; `0` lists none |

Recently opened apps are kept in `$XDG_STATE_HOME/woodhouse/recents.txt`.

## Install

```sh
cargo install --path . --root ~/.local
```

## systemd

The unit is [systemd/woodhouse.service](systemd/woodhouse.service). Copy it to
`~/.dotfiles/config/systemd/user/` and symlink that single file into
`~/.config/systemd/user/`, then `systemctl --user daemon-reload`. There is no
`[Install]`: sway starts it with `exec systemctl --user start woodhouse` after its
`include /etc/sway/config.d/*` line. Logs: `journalctl --user -u woodhouse`.

## Testing

```sh
cargo test
cargo clippy --all-targets
```

Visual and input tests run on the headless sway (`~/widgets/statusbar/scripts/headless`,
see that repo's AGENTS.md), never on the live session.
