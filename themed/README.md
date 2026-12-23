# themed

The theme daemon for the rustop programs (Rust, no window). It holds a light pick, a dark pick
and a mode (light, dark or auto), is the one writer of them and of the colour scheme in use
(`~/.local/state/rustop/choice` and `theme`), and serves `get`, `choose`, `set` and `list`
requests on a Unix socket. In auto it switches at sunrise and sunset. It tells the rest of the
desktop through the XDG portal's `color-scheme` and `accent-color` and GNOME's `color-scheme`
setting. The rustop programs watch the `theme` file, so they keep their colours when the daemon
is down. The protocol, the files and the behaviour are in [API.md](API.md).

## Build and install

```sh
make install                # themed into ~/.local/bin
install -Dm644 systemd/themed.service ~/.config/systemd/user/themed.service
systemctl --user enable --now themed
```

The unit is `Type=notify`, so `systemctl --user start themed` returns once the daemon is ready;
the bar's [sway line](../README.md#sway-setup) relies on that. For other applications to get the
light/dark and accent settings from the portal, do the
[portal steps](../README.md#install) too.

A second `themed` exits with status 0. If one started by hand holds the lock, the unit's instance
exits and systemd retries it every 5 s until the hand-started one is stopped.

## Tests

```sh
cargo test                  # temporary directories and private buses; needs dbus-daemon
```

To run it by hand, keep it away from the real socket, saved choice, session bus and GNOME
settings:

```sh
mkdir -p /tmp/themed-test
XDG_RUNTIME_DIR=/tmp/themed-test XDG_STATE_HOME=/tmp/themed-test XDG_CONFIG_HOME=/tmp/themed-test \
DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent GSETTINGS_BACKEND=memory cargo run
```

Never start it without all of these, on the headless sway either: the saved theme is shared by
the whole desktop, a `themed` on the real session bus takes over the portal's settings, and it
runs `gsettings set`.

Not verified: the portal part was tested on dbus-daemon, not dbus-broker; no change of the
machine's clock and no suspend was exercised; and no real GTK or Qt application was watched
reacting to the portal.

| File | What it holds |
|---|---|
| `src/main.rs` | The single instance, the socket, startup |
| `src/proto.rs` | The requests and replies, and the client call (`themed::proto`) |
| `src/choice.rs` | The two picks and the mode, their file, repair and migration |
| `src/sun.rs` | Sun times from `weatherd` or the clock, and the timer |
| `src/desktop.rs` | The portal backend and GNOME's setting |
| `src/daemon.rs` | The socket server, the scheduler, applying a change, the readiness message |
| `src/lock.rs` | Single instance |
| `portal/` | `rustop.portal` and the sway portal configuration |
| `systemd/themed.service` | The user unit |
