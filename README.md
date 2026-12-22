# blueferry-panel

A small Messages popup for the sway desktop (Rust + eframe, Catppuccin Mocha): the
iPhone's SMS and iMessage conversations through the
[BlueFerry](https://github.com/erikwb/blueferry) daemon (source in `~/blueferry`).
It lists the newest 50 conversations, opens one to read it, and replies to one-to-one
conversations. Group conversations are read-only: reply to those on the iPhone.

It needs the BlueFerry backend installed and an iPhone paired (BlueFerry's README:
`./build.sh -si`, then `blueferry pair-setup`). Without it the panel says "BlueFerry isn't
running".

## Opening it

Clicking the messages icon in the statusbar runs `~/.local/bin/blueferry-panel-toggle`,
which closes the popup if it is open and launches it otherwise. A sway `for_window` rule
for app id `me.olenik.blueferry-panel` makes it a floating, sticky 380x520 window; the
statusbar moves it under the icon. Only one instance runs (lock in `$XDG_RUNTIME_DIR`).

- Click a conversation to read it. That marks it read, on the iPhone too.
- Enter sends the reply. The text stays in the field until the daemon says it went out;
  a refused send shows the daemon's reason and keeps the text.
- Escape goes back one step: typed text, then the conversation, then the window.
- Clicking elsewhere closes it when sway focuses on click, except while a reply is typed
  or being sent.

## How it talks to BlueFerry

The daemon's session D-Bus API (`io.weirdware.BlueFerry`, `Messages1`) answers in JSON.
The panel calls `GetStatus`, `ListThreads`, `MarkThreadRead` and `SendToThreadChecked`
through `busctl`, and runs `gdbus monitor` to refresh when the daemon signals
`HistoryChanged` or `StatusChanged`, or starts or stops. It also refreshes when the window
regains focus.

## Build and install

```sh
cargo install --path . --root ~/.local
install -m755 scripts/blueferry-panel-toggle ~/.local/bin/
```

## Tests

`cargo test` decodes `src/testdata/threads.json`, which BlueFerry's own `build_threads`
made from sample events, so the fixture has the daemon's real shape.

To try the panel without a phone, run the stand-in daemon on a private bus (never on the
session bus of a real BlueFerry: it takes the same name):

```sh
bus=$XDG_RUNTIME_DIR/blueferry-test-bus
dbus-daemon --session --fork --address="unix:path=$bus" --print-pid   # kill this pid when done
export DBUS_SESSION_BUS_ADDRESS="unix:path=$bus"
scripts/fake-daemon &        # a reply "fail" is refused; kill -USR1 delivers a message
target/release/blueferry-panel
```

Windows and clicks are tested on the headless sway from `~/widgets/statusbar/scripts/headless`.
