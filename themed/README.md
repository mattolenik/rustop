# themed

The theme daemon for the rustop programs (Rust, no window). It is the one writer of the saved
colour scheme, `~/.local/state/rustop/theme`, and serves `get`, `set` and `list` requests on a
Unix socket. The programs watch the file, so they keep their colours when the daemon is down.
The protocol, the state file and the startup behaviour are in [API.md](API.md).

## Build and install

```sh
make install                # themed into ~/.local/bin
install -Dm644 systemd/themed.service ~/.config/systemd/user/themed.service
systemctl --user enable --now themed
```

The unit is `Type=notify`, so `systemctl --user start themed` returns once the daemon is ready;
the bar's [sway line](../README.md#sway-setup) relies on that.

A second `themed` exits with status 0. If one started by hand holds the lock, the unit's instance
exits and systemd retries it every 5 s until the hand-started one is stopped.

## Tests

```sh
cargo test                  # everything runs in temporary directories
```

To run it by hand, keep it away from the real socket and saved choice:

```sh
mkdir -p /tmp/themed-test
XDG_RUNTIME_DIR=/tmp/themed-test XDG_STATE_HOME=/tmp/themed-test XDG_CONFIG_HOME=/tmp/themed-test cargo run
```

Never start it without scratch `XDG_STATE_HOME` and `XDG_CONFIG_HOME`, on the headless sway either: the saved theme is shared by the whole desktop.

| File | What it holds |
|---|---|
| `src/proto.rs` | The requests and replies, and the client call (`themed::proto`) |
| `src/daemon.rs` | Startup repair, the socket server, the readiness message |
| `src/lock.rs` | Single instance |
| `systemd/themed.service` | The user unit |
