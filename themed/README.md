# themed

The theme daemon for the rustop programs (Rust, no window). It holds a light pick, a dark pick
and a mode (light, dark or auto), is the one writer of them and of the colour scheme in use
(`~/.local/state/rustop/choice` and `theme`), and serves `get`, `choose`, `set` and `list`
requests on a Unix socket. In auto it switches at sunrise and sunset. It tells the rest of the
desktop through the XDG portal's `color-scheme` and `accent-color` and GNOME's `color-scheme`
setting. When its other-apps switch is on, it also makes Qt 6/KDE, GTK 3, GTK 4 and libadwaita
apps [follow the scheme](../README.md#other-apps-follow), under sway only. Started from a sway session it first sends
that sway the window settings saved by [system-settings](../README.md#system-settings) and the
windows' one border, and at each change of scheme it sends the new accent. The rustop programs watch the `theme` file, so they keep their colours when the daemon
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
[portal steps](../README.md#install) too. For Other apps follow, add the
[second sway line](../README.md#sway-setup) and the packages listed
[there](../README.md#other-apps-follow).

A second `themed` asks the running one to publish again and exits with status 0, or with status 1
if it gets no answer. If one started by hand holds the lock, the unit's instance exits and systemd
retries it every 5 s until the hand-started one is stopped. That is why the second sway line
starts the unit before it runs `themed`.

## Tests

```sh
cargo test                  # temporary directories and private buses; needs dbus-daemon
```

To run it by hand, keep it away from the real socket, saved choice, colour files, session bus,
sway and GNOME settings:

```sh
mkdir -p /tmp/themed-test
env -u SWAYSOCK XDG_RUNTIME_DIR=/tmp/themed-test XDG_STATE_HOME=/tmp/themed-test XDG_CONFIG_HOME=/tmp/themed-test \
XDG_DATA_HOME=/tmp/themed-test XDG_CACHE_HOME=/tmp/themed-test \
DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent GSETTINGS_BACKEND=memory cargo run
```

Never start it without all of these, on the headless sway either (there, keep that sway's own
`SWAYSOCK`): the saved theme is shared by the whole desktop, a `themed` on the real session bus
takes over the portal's settings, it runs `gsettings set`, and with the live `SWAYSOCK` it sends
window settings to the real sway.

Not verified: the portal part was tested on dbus-daemon, not dbus-broker; no change of the machine's
clock and no suspend was exercised; and no real GTK or Qt application was watched reacting to the
light/dark or accent setting. Other apps follow was watched with real GTK 3, GTK 4, libadwaita, Qt 6
and Firefox windows on an off-screen sway, with a private bus and settings in a keyfile: not on a
live session or with dconf, and not with KDE apps such as Dolphin or Kate, Flatpak, Chromium or
Electron apps. The Herdr desktop app was watched at 0.1.18, on an off-screen sway only.

| File | What it holds |
|---|---|
| `src/main.rs` | The single instance, the socket, startup, and the window settings, border and accent sent to sway |
| `src/proto.rs` | The requests and replies, and the client call (`themed::proto`) |
| `src/choice.rs` | The two picks and the mode, their file, repair and migration |
| `src/sun.rs` | Sun times from `weatherd` or the clock, and the timer |
| `src/desktop.rs` | The portal backend, GNOME's setting, `org.gtk.Settings` and the other-apps thread |
| `src/export/` | Other apps: the four colour formats, the files, the order of an update and the restore |
| `src/tools.rs` | The programs an update runs |
| `src/daemon.rs` | The socket server, the scheduler, applying a change, the readiness message |
| `portal/` | `rustop.portal` and the sway portal configuration |
| `systemd/themed.service` | The user unit |
