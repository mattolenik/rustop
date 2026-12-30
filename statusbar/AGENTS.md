# Agent rules for statusbar

Matt's live bar runs on his real sway. Test anything that draws, clicks, or places windows
off screen, on the headless sway from `scripts/headless`. Never move his cursor or click on
the live session, `swaymsg seat … cursor` included.

## Headless sway

`scripts/headless start` starts a sway with one 5120×1440 output, like the live one. It copies
the live config's font, borders and their colours, gaps, corners, shadows and `me.olenik.*` window
rules, so popups size and place as they do live. The borders it copies are the config's, not the
live look (the accent edge on top), which comes from `themed`. It has its own `XDG_RUNTIME_DIR`, so
the bar's and the popups' single-instance locks never collide with the live ones. Audio uses the
real PipeWire/Pulse sockets.

```sh
scripts/headless start
eval "$(scripts/headless env)"          # this shell now talks only to the headless sway
export XDG_STATE_HOME="$(mktemp -d)" XDG_CONFIG_HOME="$(mktemp -d)"  # scratch: the saved theme is shared with the live desktop
eval "$(scripts/headless bus)"           # starts the test bus, which the env already points at; `stop` ends it
cargo build --release && (../target/release/statusbar >/dev/null 2>&1 &)
grim -g "2560,0 2560x48" bar.png         # look at the right half of the bar
scripts/headless click 4900              # left click at output x 4900, y 20 (the bar is y 0–47)
scripts/headless click 4900 20 right     # right (or middle) click
scripts/headless drag 4700 4900          # left press at x 4700, move to 4900 in ten steps, release
scripts/headless wheel 4900 300 5        # turn the wheel five steps down there (-5: up)
scripts/headless key                     # press Escape (or another evdev key code)
swaymsg -t get_tree | jq '.. | objects | select(.app_id? == "me.olenik.fantical") | .rect'
scripts/headless stop                    # the bar and popups inside it exit with it
```

- Item positions differ from the live bar (the data differs): screenshot the bar first and
  read the x of the item to click.
- The headless seat has no input devices, so `swaymsg seat - cursor …` reaches no client.
  `click` uses `examples/click.rs`, which clicks through a wlroots virtual pointer.
- Popups launched from the headless bar are the installed `~/.local/bin/<name>-toggle` and
  binaries, and they inherit the headless env.
- Don't `pkill -f` a pattern containing `statusbar-headless`: it matches your own shell.
  Use `scripts/headless stop`.
- Run every headless bar on the test bus, as above. A test bus must not be able to start
  services (a portal, a notification daemon), so `scripts/headless bus` gives it no service
  folders. The headless env points `DBUS_SESSION_BUS_ADDRESS` at the test bus whether or not it
  runs: until `bus` starts it, programs find no bus at all. Never set the live address back: a bar
  or menu registrar there takes the menubars out of Matt's own apps, shows his live tray apps (it
  is their StatusNotifierWatcher), and its notifications item acts on the live notification
  daemon. Tray test apps need the same address.
- Before starting anything on the headless sway, export `XDG_STATE_HOME` and `XDG_CONFIG_HOME`
  to scratch directories; the headless env leaves both on the real ones. Never start `themed` or
  `theme-panel` without them: the saved theme (`~/.local/state/rustop/theme`) is shared by the
  whole desktop, so a write there repaints Matt's live bar and apps.
- `SWAY=/path/to/sway scripts/headless start` runs another build (the binary must be named
  `sway`). `STATUSBAR_HEADLESS_XWAYLAND=1` at `start` enables XWayland and puts its `DISPLAY` in
  the env; without it `env` unsets `DISPLAY`, so an X11 app finds no display.
- `scripts/appmenu-fixture` (Qt, several windows; `--late`, `--swap`) and
  `scripts/appmenu-electron-fixture` test menus in the bar.
- If `scripts/headless env` fails, the headless sway is gone: stop there, or `grim` and
  `swaymsg` fall through to the live session.
- Wait for a popup to be gone before clicking its item again: a toggle that still sees the
  closing window kills it instead of opening a new one.
- The headless `env` sets `STATUSBAR_LAYOUT=$dir/layout.json` (deleted on `start`): a headless
  bar saves its layout there, never to `~/.config/statusbar/layout.json`.
- Another session may be using the default headless sway (and stop it under you): set
  `STATUSBAR_HEADLESS_DIR` to a directory of your own under `/run/user/$UID` first.
