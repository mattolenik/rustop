# blueferry-panel

A small Messages popup for the sway desktop (Rust + eframe, colours from the [shared theme](../README.md#themes)): the
iPhone's SMS and iMessage conversations through the
[BlueFerry](https://github.com/erikwb/blueferry) daemon (source in `~/blueferry`).
It lists the newest 50 conversations, opens one to read it, and replies to one-to-one
conversations. Group conversations are read-only: reply to those on the iPhone.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/conversations-dark.png"><img alt="The messages panel listing three conversations" src="docs/screenshots/conversations-light.png"></picture>

It needs the BlueFerry backend installed (BlueFerry's README: `./build.sh -si`, or the
`blueferry-backend` package). Without it the panel says "BlueFerry isn't running".

## Setting up

While no iPhone is configured the daemon refuses to start, and the panel shows setup
instead of conversations: it checks the Bluetooth adapter, scans (24 seconds), and pairs
the iPhone you pick. Compare the six-digit code with the one on the iPhone and answer;
the last screen lists what is left to switch on on the iPhone. Stop pairing ends the
helper.

Setup runs BlueFerry's own helpers, the ones its GTK, Qt and Quickshell clients run
(`blueferry pairing-compatibility-json`, `pairing-devices-json`, and `pairing-complete`,
which pairs, writes `~/.config/blueferry/local.env` and starts the daemon). Not offered
here: the two pairing options, switching on BlueFerry's bluetoothd settings, replacing or
forgetting a paired phone. `blueferry pair-setup` in a terminal does those.

BlueFerry encrypts its saved history with a key in the desktop keyring. When the daemon
reports that history locked (after the first pairing, or with the keyring locked), the
panel asks it to unlock once on opening, which may bring up the keyring's prompt. If that
fails or is dismissed, the reason and an Unlock history button stay in the list.

## Opening it

Clicking the messages icon in the statusbar runs `~/.local/bin/blueferry-panel-toggle`,
which closes the popup if it is open and launches it otherwise. A sway `for_window` rule
for app id `me.olenik.blueferry-panel` makes it a floating, sticky 380x520 window; the
statusbar moves it under the icon. Only one instance runs (lock in `$XDG_RUNTIME_DIR`).

- Click a conversation to read it. That marks it read, on the iPhone too.
- Enter sends the reply. The text stays in the field until the daemon says it went out;
  a refused send shows the daemon's reason and keeps the text.
- Escape goes back one step: typed text, then the conversation, then the window.
- The buttons at the top right: × closes; Detach turns the popup into a tiled column at the
  edge of the workspace (`scripts/blueferry-panel-detach`). It is one-way, and a detached window closes
  from × only: Escape stops at the list and a click elsewhere leaves it open.
- Clicking elsewhere closes it when sway focuses on click, except while a reply is typed or being sent, an iPhone is
being paired, or the history is being unlocked.

## How it talks to BlueFerry

The daemon's session D-Bus API (`io.weirdware.BlueFerry`, `Messages1`) answers in JSON.
The panel calls `GetStatus`, `ListThreads`, `MarkThreadRead`, `SendToThreadChecked` and
`UnlockStorage` through `busctl`, and runs `gdbus monitor` to refresh when the daemon signals
`HistoryChanged` or `StatusChanged`, or starts or stops. It also refreshes when the window regains focus (at most every 10 seconds, and not during setup).

## Build and install

```sh
make install        # the program and its toggle and detach scripts, into ~/.local/bin
```

## Tests

`cargo test` decodes `src/testdata/threads.json`, which BlueFerry's own `build_threads`
made from sample events, so the fixture has the daemon's real shape.

The setup fixture `src/testdata/compatibility.json` is what `blueferry` 0.9.1 printed on
this machine.

To try the panel without a phone, use the stand-ins on a private bus. Start that bus
with `scripts/test-bus.conf`, never with plain `dbus-daemon --session`: a session bus
starts installed services on demand, so the panel's first call would start the real
BlueFerry daemon on it.

```sh
bus=$XDG_RUNTIME_DIR/blueferry-test-bus
dbus-daemon --config-file=scripts/test-bus.conf --fork --address="unix:path=$bus" --print-pid   # kill this pid when done
export DBUS_SESSION_BUS_ADDRESS="unix:path=$bus"

# Conversations: a reply "fail" is refused; kill -USR1 delivers a message.
# FAKE_LOCKED=1 starts with the history locked; FAKE_LOCKED=refuse also fails the unlock.
python3 scripts/fake-daemon &
../target/release/blueferry-panel

# Setup instead: no daemon, and a stand-in `blueferry` first in PATH. Its "pairing" asks
# for the code 012345 and then starts fake-daemon.
mkdir -p /tmp/fake-bin && ln -sf "$PWD/scripts/fake-blueferry" /tmp/fake-bin/blueferry
PATH=/tmp/fake-bin:$PATH FAKE_BLUEFERRY_STATE=/tmp/fake-paired ../target/release/blueferry-panel
```

Windows and clicks are tested on the headless sway from `~/widgets/rustop/statusbar/scripts/headless`.
