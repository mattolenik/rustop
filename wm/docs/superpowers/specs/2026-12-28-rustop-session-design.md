# The Rustop session: design

Date: 2026-12-28. Status: built the same day. Matt asked how rustop could be a login session of
its own, decoupled from the regular sway config, and chose the first of two ways put to him. The
calls marked "my call" were not put to him first.

## What Matt asked for

- A Rustop entry at the greeter, isolated from the regular sway session.
- rustop decoupled from `~/.config/sway/config`.
- Earlier the same day: any program of the session finds the dialog shims
  (`~/.local/bin/rustop`), a terminal opened by a sway key included.

## Approaches

1. **Rustop ships the complete sway config. Chosen.** Look, input, keys, workspaces, window rules
   and start-up are all in the repo; personal lines go in an included folder. The session never
   reads `~/.config/sway/config`, and a plain Sway session needs no rustop in its config.
2. **Rustop ships only its own parts** (start-up, rules, its keys) and includes a personal file for
   everything else. Less to move, but the session would still depend on a file kept elsewhere.

## The design

- **`wm/rustop.desktop`**, installed by root to `/usr/share/wayland-sessions/`: the greeter's
  entry. `Exec=/home/matt/.local/bin/rustop-session`, `DesktopNames=rustop;sway;wlroots`. A greeter
  cannot read a session file in a home folder of mode 700, hence the one root step.
- **`wm/rustop-session`**: puts `~/.local/bin/rustop` first in `PATH` (only if it exists) and sets
  `GTK_USE_PORTAL=1` with it, names the desktop `rustop`, and runs sway with the config below. It
  finds the shims and the config relative to its own place; the config, the bar and the session
  file still name `~/.local/bin`, so another `PREFIX` is only half honoured.
- **`wm/sway/config`**, installed to `~/.local/share/rustop/sway/config`: Matt's config of that day,
  moved in whole. Changed only where it pointed at the regular config: the screenshot keys run
  `rustop-screenshot`, and `include /etc/sway/config.d/*` became two lines of its own that pass the
  session's environment to systemd and D-Bus with the desktop's real name (the system's file calls
  it plain `sway`), and not under a headless sway, so the VNC desktop can use this config without
  taking the session over. It ends with `include ~/.config/rustop/sway.d/*.conf`.
- **`wm/scripts/`**: `rustop-new-workspace` (the bar's + button) and `rustop-screenshot`, moved
  from `~/.config/sway/scripts/` and installed to `~/.local/bin`. The bar runs the first by its new
  path.
- **`wm/rustop-portals.conf`**, installed to `~/.config/xdg-desktop-portal/`: the portal config
  under the session's own name.
- **`statusbar/scripts/headless`** takes the look and the `me.olenik.*` rules from `wm/sway/config`
  in the checkout, not from the live config.
- `make test-wm` lets sway check the config (`sway -C`, which starts nothing) and the shell the
  scripts. `make install-wm` installs everything but the session file, and prints that step.

## My calls

- **Nothing of the regular setup is removed yet.** `~/.config/sway/config` keeps its rustop lines
  and `~/.profile` its lines for the shims, so the Sway session works as before and is the way back.
  Once Matt has logged into Rustop and it holds: strip the rustop lines from the regular config,
  drop the `~/.profile` lines, and point `sway-vnc.service` at the new config. Those are his files.
- **The installed config is replaced by every install**; personal lines go in
  `~/.config/rustop/sway.d/`, which install creates empty and never writes again.
- **The config keeps its `/home/matt` paths**, as the rest of the repo does: it is the config that
  ran that day, changed as little as possible.
- **`PATH` is not passed to systemd or D-Bus.** It would stay in the user manager after the session
  ends and reach other desktops. So programs that D-Bus or systemd start still get the real zenity
  and kdialog.
- **`rustop-portals.conf` is installed by `make install-wm`**, though the other portal files are
  steps the README leaves to the reader: it is a file of rustop's own name that replaces nothing.
  Without it the portal falls back to `sway-portals.conf`, the second name of the session.
- **Not tried:** a login through the greeter. The config is checked by `sway -C`, the start script
  against a stand-in sway, and the off-screen sway starts with the rules taken from the new file.
