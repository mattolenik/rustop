# rustop

A desktop for [sway](https://swaywm.org/) in small native programs: a status bar, a launcher
and window switcher, a notification daemon, a settings app, a file manager, an image viewer, and a set of popups the bar opens
(calendar, weather, volume, Wi-Fi, Bluetooth, AirDrop, brightness, processes, messages, Signal,
mouse, themes, about this computer), and the dialogs that scripts and other applications ask for.
Everything
is Rust with [egui](https://github.com/emilk/egui). They share one base16
[colour theme](#themes) that you can switch while they run, by hand or at sunrise and sunset,
and are built to use no CPU while they sit idle.

<picture><source media="(prefers-color-scheme: dark)" srcset="statusbar/docs/screenshots/desktop-dark.png"><img alt="The right end of the bar with the calendar popup open under the clock" src="statusbar/docs/screenshots/desktop-light.png"></picture>

Every screenshot comes in two themes, Atelier Cave Light and Twilight; you see the one that
matches your browser's light or dark setting. They show corners of 8 px and, on top of the focused
window, the [accent edge](#system-settings).

Each product is its own Cargo project in its own folder, with its own tests and `Makefile`. The
projects are members of one Cargo workspace, so they share the root `Cargo.lock` and `target/`. This file is the manual for all of them. Every screenshot below was taken on an
off-screen sway with sample data.

## Contents

- [The products](#the-products)
- [Requirements](#requirements)
- [Build and test](#build-and-test)
- [Install](#install)
- [The Rustop session](#the-rustop-session)
- [Sway setup](#sway-setup)
- [How the popups behave](#how-the-popups-behave)
- [Themes](#themes)
- Manual: [statusbar](#statusbar) · [woodhouse](#woodhouse) · [notifications](#notifications) ·
  [activity-monitor](#activity-monitor) · [weather](#weather) · [fantical](#fantical) ·
  [volume-panel](#volume-panel) · [brightness-panel](#brightness-panel) ·
  [wifi-panel](#wifi-panel) · [bluetooth-panel](#bluetooth-panel) ·
  [airdrop-panel](#airdrop-panel) · [blueferry-panel](#blueferry-panel) ·
  [signal-panel](#signal-panel) · [maccel-panel](#maccel-panel) · [about-computer](#about-computer) ·
  [system-settings](#system-settings) · [theme-panel](#theme-panel) · [themed](#themed) ·
  [rustop-dialog](#rustop-dialog) · [file-preview](#file-preview) · [file-explorer](#file-explorer)
- [Built for one machine](#built-for-one-machine)
- [Development](#development)

## The products

| Folder | What it is | How you reach it |
|---|---|---|
| [statusbar](#statusbar) | The bar: workspaces, scratchpad, title, the focused app's menu, tray, system items | Started by sway |
| [woodhouse](#woodhouse) | Launcher, clipboard history and Alt+Tab switcher | Super+Space, Alt+Tab, the bar's Apps button |
| [notifications](#notifications) | Notification daemon: bubbles and a panel of recent ones | Started by sway; the bar's bell |
| [activity-monitor](#activity-monitor) | Process tree and system stats | The bar's CPU or memory item |
| [weather](#weather) | Forecast popup and its cache daemon `weatherd` | The bar's weather item |
| [fantical](#fantical) | Calendar with natural-language quick add | The bar's clock, or Super+C |
| [volume-panel](#volume-panel) | Outputs, per-app volume, microphone, media keys | The bar's volume item |
| [brightness-panel](#brightness-panel) | Monitor backlight and night light | The bar's brightness item |
| [wifi-panel](#wifi-panel) | Wi-Fi networks | The bar's network item |
| [bluetooth-panel](#bluetooth-panel) | Bluetooth on/off | The bar's Bluetooth item |
| [airdrop-panel](#airdrop-panel) | Whether Bluetooth is ready for AirDrop | The bar's AirDrop item |
| [blueferry-panel](#blueferry-panel) | iPhone messages through BlueFerry | The bar's messages item |
| [signal-panel](#signal-panel) | Signal conversations, and its daemon `signald` that runs signal-cli | The bar's Signal item |
| [maccel-panel](#maccel-panel) | Mouse acceleration curve editor | The bar's mouse item |
| [about-computer](#about-computer) | What this machine is: system, hardware, memory and disk | The bar's ♣ menu |
| [system-settings](#system-settings) | The settings app: themes, what the bar shows, and how windows look | The bar's ♣ menu, or Settings… in the bar's right-click menu |
| [theme-panel](#theme-panel) | Picks the light and dark schemes and which is in use | The bar's theme item, or Super+T |
| [themed](#themed) | Theme daemon: switches the scheme, tells the desktop light or dark, and can make [other apps follow](#other-apps-follow) | Started by systemd; a Unix socket |
| [dialog](#rustop-dialog) | `rustop-dialog`: message boxes, lists, the file picker and other dialogs, in place of zenity, qarma and kdialog, and for the desktop portal | A script or an application asks for one |
| [file-preview](#file-preview) | Image viewer: one picture large, its folder's others to move through, zoom and pan | The launcher, as File preview; `file-preview <image or folder>` |
| [file-explorer](#file-explorer) | File manager: icons, list and columns, tabs and split view, search, the Trash, copying with progress and Undo | Super+Shift+F, the launcher, as Files; "Show in folder" of other programs; `file-explorer <folder or file>` |
| [wm](#the-rustop-session) | Not a program: the Rustop session's sway config, its start script and the scripts behind the bar's + button and the Print keys. `make install` prints its one step that needs root | Rustop at the login screen |
| `rustop-common` | Not a program: the library the others are built with (colour themes, and the code and scripts more than one of them needs) | |
| `rustop-skill` | Not a program: the Claude skill `rustop` and its templates, for writing or changing any of these, a popup or an app with a window of its own | |

## Requirements

### To build

| Need | Arch package | Notes |
|---|---|---|
| Rust and Cargo | `rust` | 1.95 at the least, which egui 0.38 asks for; built and tested here with 1.100.1 |
| `make` | `make` | For the Makefiles; plain `cargo` works too |
| `dbus-daemon` | `dbus` | Only for `make test`: the tests of `themed`, `rustop-common` and `file-explorer` start private buses with it |
| A C compiler and linker | `gcc` | The TLS libraries contain C code |
| `pkg-config` | `pkgconf` | Finds the Wayland libraries for statusbar, notifications and woodhouse |
| Wayland and xkbcommon libraries | `wayland`, `libxkbcommon` | statusbar, notifications and woodhouse link them |

All Rust dependencies come from crates.io; TLS is rustls, so no OpenSSL is needed.

### To run, for everything

| Need | Arch package | Notes |
|---|---|---|
| sway | `sway` or `swayfx` | The bar, woodhouse and notifications use wlr-layer-shell; the popups ask sway to place and close them. [The Rustop session](#the-rustop-session)'s config, and so `make test`, needs swayfx; the bar's [App menu](#statusbar) and some [window settings](#system-settings) need Matt's fork of it |
| OpenGL through EGL | `mesa`, `libglvnd` | wifi-panel and fantical use eframe's default wgpu renderer instead |
| `swaymsg`, `jq` | `sway`, `jq` | Every `*-toggle` and `*-detach` script but `notifications-toggle`; each popup also runs `swaymsg` itself, to read whether a click elsewhere should close it |
| MesloLGM Nerd Font | `ttf-meslo-nerd` | Read from `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf`; without it egui's built-in font is used and icons may not draw |
| Noto Sans | `noto-fonts` | fantical only |

### To run, per product

Each product works without the others, but an item on the bar only does something when the
program behind it is installed.

| Product | Programs it runs | Services and files |
|---|---|---|
| statusbar | `nmcli`, `pactl`, `wpctl`, `ddcutil`, `sunsetr`, `setsid`, the `*-toggle` scripts, `rustop-new-workspace` (the + button; from `wm/`), `woodhouse`, `system-settings`; from the ♣ menu `swaylock`, `systemctl`, `swaymsg`, `busctl` | sway IPC, `weatherd`'s socket, sunsetr's event socket, the session D-Bus (the notification daemon, the tray, and the [App menu](#statusbar), which also needs Matt's swayfx fork), systemd-logind, `/proc`, `/sys/class/rfkill` |
| woodhouse | `wl-copy`, `wl-paste`, `fd`, `plocate`, `firefox`, `xdg-open`, `busctl`, `systemctl`, `systemd-run`, `setsid`, `swaymsg`, `swaylock`; `ghostty` for terminal apps | sway IPC; the European Central Bank's daily rates over HTTPS |
| notifications | `busctl` (toggle script) | Session D-Bus, name `org.freedesktop.Notifications` |
| activity-monitor | | `/proc`, `/sys/block`, `/etc/passwd` |
| weather | `notify-send` | Open-Meteo and Nominatim over HTTPS, no API key |
| fantical | `vdirsyncer`, `xdg-open`, and the `password.fetch` command of vdirsyncer's config, if it has one | Calendars as `.ics` files under `~/.local/share/calendars/fastmail/`; when discovering calendars, the CalDAV server over HTTPS, with the account from vdirsyncer's config |
| volume-panel | `pactl`, `parec`, `playerctl`, `pavucontrol` | PulseAudio, or PipeWire with pipewire-pulse |
| brightness-panel | `ddcutil`, `sunsetr` | A monitor that answers DDC/CI; sunsetr's event socket |
| wifi-panel | `nmcli`, `iw`, `ghostty` with `nmtui` | NetworkManager |
| bluetooth-panel | `bluetoothctl`, `systemctl`, `rfkill` | `bluetooth.service`, `/sys/class/rfkill`; permission to write `/dev/rfkill`, for `rfkill` |
| airdrop-panel | `bluetoothctl`, `systemctl` | `bluetooth.service`; `owly` does the sending |
| blueferry-panel | `blueferry`, `busctl`, `gdbus` | The [BlueFerry](https://github.com/erikwb/blueferry) backend and a paired iPhone; xdg-desktop-portal, to open links |
| signal-panel | `signal-cli` and `notify-send` (run by `signald`), `xdg-open`, `wl-paste`, `zenity` | `signald`'s socket; a [signal-cli](https://github.com/AsamK/signal-cli) account, registered or linked; xdg-desktop-portal, to open links |
| maccel-panel | `maccel` | The [maccel](https://github.com/Gnarus-G/maccel) kernel module; your user in the `maccel` group |
| about-computer | `fastfetch` | |
| system-settings | `swaymsg` | `themed`'s socket; the bar's `layout.json` and its socket; sway IPC; `windows` and `sway-settings` in `~/.config/rustop/` |
| theme-panel | | `themed`'s socket |
| themed | `gsettings`, `swaymsg` (for the window settings); for [other apps](#other-apps-follow) also `systemctl`, `sha1sum`, `plasma-apply-colorscheme` | A systemd user session, to start it as a service. For the [rest of the desktop](#the-rest-of-the-desktop): the session D-Bus and xdg-desktop-portal with its gtk backend. For auto: `weatherd`'s socket. `socat` only if you switch from scripts |
| rustop-dialog | `xdg-open`, for a link in a dialog's text; the real `zenity`, `qarma` or `kdialog`, if installed, for [what it hands over](#rustop-dialog) | The notification daemon on D-Bus, for the notification modes. For the [portal steps](#install): the session D-Bus and xdg-desktop-portal, with its gtk backend for the rest |
| file-preview | `swaymsg` (a second launch has sway bring the open window forward) | For the folder chooser: the session D-Bus and xdg-desktop-portal with a file-chooser backend ([rustop-dialog](#rustop-dialog)'s after the [portal steps](#install), or gtk's) |
| file-explorer | `gio` (applications for a type, starting them), `bsdtar` (archives), the installed thumbnailers (`thumbnailers/` in the data folders), `fc-match` (fontconfig: the fonts for names in other scripts), a terminal; `rg`, optional, to search in files | UDisks2 on the system bus, for volumes; without it only what is mounted is listed. The session D-Bus: it owns `org.freedesktop.FileManager1`, and asks xdg-desktop-portal for the folder chooser and "Open with" ([rustop-dialog](#rustop-dialog)'s after the [portal steps](#install)), e-mail, print, holding off sleep and notifications. sway IPC, to come forward. The shared MIME database, GTK's bookmarks and the shared thumbnail cache |
| wm ([the Rustop session](#the-rustop-session)) | `ghostty`, `swaymsg`, `swaynag`, `jq`, `pactl`, `wpctl`, `playerctl`, `brightnessctl`, `sunsetr`, `systemctl`; for screenshots `grim`, `slurp`, `wl-copy`, `notify-send`, `xdg-open`; `soteria` for password prompts | swayfx; xdg-desktop-portal with its gtk and wlr backends |

Arch packages for those programs: `networkmanager`, `iw`, `libpulse` (`pactl`, `parec`),
`wireplumber` (`wpctl`), `playerctl`, `pavucontrol`, `ddcutil`, `bluez-utils`, `vdirsyncer`,
`libnotify`, `wl-clipboard`, `zenity`, `fd`, `plocate`, `swaylock`, `xdg-utils`, `ghostty`, `firefox`, `socat`, `fastfetch`,
`glib2` (`gio`) and `gsettings-desktop-schemas` (`gsettings`), `libarchive` (`bsdtar`), `ripgrep` (`rg`), `udisks2`, `shared-mime-info`, `xdg-desktop-portal`, `xdg-desktop-portal-gtk`, `xdg-desktop-portal-wlr` (screen sharing), `grim`, `slurp`,
`brightnessctl`.
`sunsetr`, `maccel`, `owly`, `signal-cli` and BlueFerry are installed from their own projects. The optional packages
for making Qt and GTK apps follow the theme are listed under [Other apps follow](#other-apps-follow).

## Build and test

From the repository root:

```sh
make build              # cargo build --release in every project
make test               # cargo test in every project; in wm, sway checks the session's config
make install            # install every project into ~/.local
make build-weather      # one project
make test-weather
make install-weather
```

Or inside a project: `make build`, `make test`, or plain `cargo`. Every project builds into the
`target/` at the root, so a program is `target/release/<name>` there. Tests that touch the live system (the real NetworkManager, Bluetooth adapter,
mouse driver, or an off-screen desktop) are marked `#[ignore]`, so `make test` skips them; run
those by hand with `cargo test -- --ignored` after reading the project's own README.

The root `Makefile` treats every folder that has a `Makefile` as a project, so a new widget
joins `make build`, `make test` and `make install` by having one, once its folder is in `members` in
the root `Cargo.toml`. `rustop-common` is a library,
so its `install` builds nothing: it copies the [colour schemes](#themes) to
`~/.local/share/rustop/themes/`. Its `test` builds every optional part.

## Install

```sh
make install              # every project
make install-weather      # one project
```

Each program's `install` target builds its release binaries with the versions in the root
`Cargo.lock` and copies them, with the project's `*-toggle` and `*-detach` scripts, to
`~/.local/bin`. `make install` inside a project folder does the same for that project. To
install somewhere else, set `PREFIX`: `make install PREFIX=$HOME/opt` puts the programs in
`~/opt/bin` and the rest (the colour schemes, the session's config, the launcher entries of file-preview and file-explorer, file-explorer's D-Bus service)
under `~/opt/share`; the session's portal file still goes to `~/.config`, and file-explorer's
`rustop-mimeapps.list`, which makes it the session's program for folders, is written there only by an install into `~/.local`. The bar and the sway setup
below expect `~/.local/bin`, and the programs look for the schemes only in
`~/.local/share/rustop/themes/` (or under `XDG_DATA_HOME`) and `~/.config/rustop/themes/`.

A program that is running keeps running the old binary until it is restarted. After an
upgrade `themed` must be restarted (`systemctl --user restart themed`); until then, if the old one
is from before the light and dark picks, the picker shows "themed needs a restart" and changes
nothing. A `themed` from before [Other apps follow](#other-apps-follow) only hides that switch.
On its first start the new one [works out the two picks](themed/API.md#state-files) from
the scheme you had saved.

Five products need one more step:

- **notifications**: let D-Bus start it on demand.
  `install -Dm644 notifications/assets/org.freedesktop.Notifications.service ~/.local/share/dbus-1/services/org.freedesktop.Notifications.service`
  (the file names `/home/matt/.local/bin/notifications`; change the path for another user).
- **weather**: run the cache daemon as a user service.
  `install -Dm644 weather/systemd/weatherd.service ~/.config/systemd/user/weatherd.service && systemctl --user enable --now weatherd`
- **themed**: run the theme daemon as a user service.
  `install -Dm644 themed/systemd/themed.service ~/.config/systemd/user/themed.service && systemctl --user enable --now themed`
- **signal-panel**: run the Signal daemon as a user service.
  `install -Dm644 signal-panel/systemd/signald.service ~/.config/systemd/user/signald.service && systemctl --user enable --now signald`
- **brightness-panel**: give sunsetr the presets the On and Off buttons use.
  `mkdir -p ~/.config/sunsetr && cp -rn brightness-panel/assets/sunsetr/. ~/.config/sunsetr/`
  The sample config's coordinates are Seattle's; the panel replaces them with the weather
  popup's place once one is chosen.

**The desktop portal (optional).** These steps make `themed` the source of the light/dark
preference and the accent colour that other applications get from xdg-desktop-portal. With
[Other apps follow](#other-apps-follow) on, they are also how running GTK 4 and libadwaita apps are
told to read their colours again. Before you run them:

- The second command **replaces** a `sway-portals.conf` of your own. If you have one, skip that
  command and add `org.freedesktop.impl.portal.Settings=rustop;gtk` under your file's
  `[preferred]` section instead. If you do run it, the file it replaces is kept beside the new one
  as `sway-portals.conf.~1~` (then `.~2~` and so on).
- The third command restarts the portal, which ends a running screen share or an open file dialog.

From the repository root:

```sh
install -Dm644 themed/portal/rustop.portal ~/.local/share/xdg-desktop-portal/portals/rustop.portal
install --backup=numbered -Dm644 themed/portal/sway-portals.conf ~/.config/xdg-desktop-portal/sway-portals.conf
systemctl --user restart xdg-desktop-portal
```

- If you keep `~/.config` in a dotfiles repository, add `sway-portals.conf` there.
- [sway-portals.conf](themed/portal/sway-portals.conf) is for sway: it repeats the lines of the
  system's `/usr/share/xdg-desktop-portal/sway-portals.conf` on Arch and adds the `Settings`
  line and the three lines for [rustop-dialog](#rustop-dialog), which name gtk next and so change
  nothing until its own steps below are done. Another desktop needs its own file name (`<desktop>-portals.conf`) and its own base
  lines.
- Only `xdg-desktop-portal` needs the restart, not its backends.
- [The Rustop session](#the-rustop-session) reads `rustop-portals.conf` instead, which `make install-wm`
  puts in place with the `Settings` line and the three lines of the dialog steps below. For that
  session leave out the `sway-portals.conf` command here and the three lines there; the other
  commands are still needed.

Without these steps the rustop programs still switch, and `themed` still sets GNOME's
`color-scheme` with `gsettings`, so applications that read that setting through the gtk backend
still follow light and dark. No other application gets the accent colour from the portal, and with
Other apps follow on, GTK 4 and libadwaita apps take a new scheme only when they next start. With
the steps done,
stopping `themed` makes the portal fall back to the gtk backend at once.

**rustop's dialogs in the desktop portal (optional).** With these steps, applications that ask the
portal for a file chooser, a permission prompt or an "Open with…" list get
[rustop-dialog](#rustop-dialog)'s. From the repository root:

```sh
make install-dialog
install -Dm644 dialog/assets/rustop-dialog.portal ~/.local/share/xdg-desktop-portal/portals/rustop-dialog.portal
install -Dm644 dialog/assets/org.freedesktop.impl.portal.desktop.rustop_dialog.service ~/.local/share/dbus-1/services/org.freedesktop.impl.portal.desktop.rustop_dialog.service
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig
# add the three lines below to ~/.config/xdg-desktop-portal/sway-portals.conf, then:
systemctl --user restart xdg-desktop-portal
```

- The `busctl` line has the session bus read its service files again. It notices a new one by itself
  only if the folder was there when the bus started.
- The three lines go under `[preferred]`. They are in
  [sway-portals.conf](themed/portal/sway-portals.conf), so if you install that file with themed's
  steps above you have them; if you installed it before they were there, add them to your own copy:

  ```
  org.freedesktop.impl.portal.FileChooser=rustop-dialog;gtk
  org.freedesktop.impl.portal.Access=rustop-dialog;gtk
  org.freedesktop.impl.portal.AppChooser=rustop-dialog;gtk
  ```

- The service file names `/home/matt/.local/bin/rustop-dialog`; change the path for another user.
- The restart ends a running screen share or an open file dialog, as above.
- To undo it, take the three lines out and restart the portal again. In the Rustop session, whose
  file every install replaces, delete `~/.local/share/xdg-desktop-portal/portals/rustop-dialog.portal`
  instead: each line names gtk as the next choice.

**The dialog shims.** `make install-dialog` also puts `zenity`, `qarma` and `kdialog` in
`~/.local/bin/rustop/`. The bar and woodhouse give that folder to what they start, so after the first
install put in their current builds too (`make install-statusbar install-woodhouse`) and restart both
once. To undo it, delete the folder.

[The Rustop session](#the-rustop-session) does the rest by itself. In a plain sway session, that
leaves out what sway starts itself: a terminal opened by a key binding, and so every script
run from it. For every program of the session to find the shims, put the folder first in `PATH`
before sway starts. Under a greeter that reads `~/.profile` first (greetd with `source_profile`, its
default), these lines there do it, for sway sessions only; they take effect at the next login:

```sh
if [ "$XDG_SESSION_DESKTOP" = sway ] && [ -d "$HOME/.local/bin/rustop" ]; then
    export PATH="$HOME/.local/bin/rustop:$PATH"
    export GTK_USE_PORTAL=1    # GTK 3 programs then ask the portal for the file chooser
    # and, since they then no longer ask themed for it, the module that recolours running GTK 3 apps and Firefox
    export GTK_MODULES="${GTK_MODULES:+$GTK_MODULES:}colorreload-gtk-module"
fi
```

## The Rustop session

rustop is a desktop of its own at the login screen: an entry named **Rustop** beside Sway. It runs
sway with rustop's own config, [wm/sway/config](wm/sway/config), which is the whole of it: look,
input, keys, workspaces, window rules and what starts with the session. It never reads
`~/.config/sway/config`, so a plain Sway session and rustop no longer share a file. The config
needs swayfx: plain sway refuses its lines for corners and shadows. The windows'
[accent edge](#system-settings) needs Matt's fork of it.

```sh
make install-wm install-statusbar
sudo install -Dm644 wm/rustop.desktop /usr/share/wayland-sessions/rustop.desktop
```

The bar goes in with it because its + button runs a script that `wm` installs: a bar from before
this session still runs the one in `~/.config/sway/scripts/`. Restart the bar afterwards.
The bar's [App menu](#statusbar) item needs Matt's swayfx fork with the `appmenu` IPC field: install
it first, and log in again. Under a sway without it the item shows nothing and takes no menubar away.
`make install-wm` installs these, and prints the `sudo` line, which needs root once (a greeter can
only list a session file outside your home folder):

| File | What it is |
|---|---|
| `~/.local/bin/rustop-session` | What the greeter runs. If rustop-dialog is installed, it puts the [dialog shims](#rustop-dialog) first in `PATH` for every program of the session, sets `GTK_USE_PORTAL=1` and adds `colorreload-gtk-module` to `GTK_MODULES` (with the first set, GTK 3 no longer asks `themed` for its modules, and [running GTK 3 apps and Firefox](#other-apps-follow) would keep the last scheme's colours). Always, it names the desktop `rustop`, sets `ELECTRON_FORCE_WINDOW_MENU_BAR=1` and starts sway with the config below |
| `~/.local/share/rustop/sway/config` | The config. Replaced by every install: don't edit it |
| `~/.config/rustop/sway.d/*.conf` | Yours: read last. To replace one of rustop's keys write `bindsym --no-warn …` (sway otherwise warns at every login), with `--locked` where rustop's line has it. The folder is made empty and never written again. System settings and the popups read only the main config, so a setting changed here does not show there |
| `~/.config/xdg-desktop-portal/rustop-portals.conf` | Which portal backend answers what in this session: as `sway-portals.conf` in the [portal steps](#install), under the session's own name. Replaced by every install too |
| `~/.local/bin/rustop-new-workspace`, `rustop-screenshot` | The bar's + button, and the Print keys |

- At the greeter, pick Rustop from the session list (F3 in tuigreet; with `--remember-user-session`
  it stays picked). Sway is still there beside it, and is the way back if a change to the config
  breaks the session.
- The session is `rustop:sway:wlroots` to programs that ask (`XDG_CURRENT_DESKTOP`), so what
  looks for sway or wlroots still finds it.
- Electron apps keep their menubar in the window: the session sets
  `ELECTRON_FORCE_WINDOW_MENU_BAR=1`. Electron does not say which window a menu belongs to
  (electron/electron issue 34335), so the bar cannot show it. The line goes when Electron sends the
  address per window (pull request 54629). The session's start script sets the variable and sway
  hands it to systemd and the bus, where it stays until the user manager stops, so another session
  started under the same manager may still have it. All it does anywhere is make Electron apps draw
  their own menubar.
- After changing `wm/sway/config`: `make test-wm` (sway checks the file without starting anything),
  `make install-wm`, then Super+Shift+C.
- The off-screen test sway takes its look and window rules from this file in the checkout.
- The session's own keys and lines also run `ghostty` (Super+Return), `grim`, `slurp`, `wl-copy` and
  `notify-send` (the Print keys), `pactl`, `wpctl`, `playerctl` and `brightnessctl` (the media keys),
  `sunsetr` (the night light) and `soteria` (password prompts).

## Sway setup

To run rustop under a sway you start yourself, with your own config, these are the lines it needs;
they are the same as in [wm/sway/config](wm/sway/config), except that the Rustop session passes its
environment to systemd by itself and your config keeps `include /etc/sway/config.d/*` for that.
sway's `PATH` does not include `~/.local/bin`, so use absolute paths.

Under a sway you start yourself that has the menu protocol (the fork), set
`ELECTRON_FORCE_WINDOW_MENU_BAR=1` in its environment, or Electron apps lose their menubar and
the bar shows none. For programs that systemd or D-Bus starts, add
`exec dbus-update-activation-environment --systemd ELECTRON_FORCE_WINDOW_MENU_BAR`.

```
# The bar and the notification daemon, restarted two seconds after a crash.
# The bar waits for the theme daemon first.
exec sh -c 'systemctl --user start themed.service; until /home/matt/.local/bin/statusbar; do sleep 2; done'
exec sh -c '[ "$WLR_BACKENDS" = headless ] || until /home/matt/.local/bin/notifications; do sleep 2; done'
# Clicking a notification focuses its app; sway's default only marks the window urgent
focus_on_window_activation focus
# The night light, for brightness-panel
exec sh -c '[ "$WLR_BACKENDS" = headless ] || exec /home/matt/.local/bin/sunsetr'
# Once systemd knows this sway's socket, have themed send the saved window settings and the windows'
# look and apply the theme again; exec_always, since a reload puts the config's own settings back
exec_always sh -c 'n=0; until systemctl --user show-environment | grep -qxF "SWAYSOCK=$SWAYSOCK" || [ $n -ge 25 ]; do n=$((n+1)); sleep 0.2; done; systemctl --user start themed.service; exec /home/matt/.local/bin/themed'

# Woodhouse: one daemon per sway; `woodhouse apps|windows` starts it again if it died
exec /home/matt/.local/bin/woodhouse daemon
set $menu /home/matt/.local/bin/woodhouse apps
bindsym $mod+space exec $menu
bindsym $mod+d exec $menu
bindsym Mod1+Tab exec /home/matt/.local/bin/woodhouse windows
bindsym Mod1+Shift+Tab exec /home/matt/.local/bin/woodhouse windows --prev
bindsym $mod+Shift+v exec /home/matt/.local/bin/woodhouse clipboard
bindsym $mod+c exec ~/.local/bin/fantical-toggle
# The bar's theme item opens the picker too; the key is only a suggestion
bindsym $mod+t exec ~/.local/bin/theme-panel-toggle

# Clicking another window closes an open popup only with this
focus_follows_mouse no

# The popups float under the bar. The bar moves each one under the item that opened it;
# the positions here are for a single 5120x1440 output.
# Each height in a `resize set` is the program's own plus the 3 px of the border on top.
for_window [app_id="me.olenik.fantical"] floating enable, sticky enable, resize set 380 643, move position 4730 0
for_window [app_id="me.olenik.weather"] floating enable, sticky enable, resize set 640 1003, move position 4470 0
for_window [app_id="me.olenik.activity-monitor"] floating enable, sticky enable, resize set 640 1103, move position 4470 0
for_window [app_id="me.olenik.volume-panel"] floating enable, sticky enable, move position 4368 0
for_window [app_id="me.olenik.brightness-panel"] floating enable, sticky enable, move position 4368 0
for_window [app_id="me.olenik.maccel-panel"] floating enable, sticky enable, move position 4368 0
for_window [app_id="me.olenik.wifi-panel"] floating enable, sticky enable, resize set 380 395, move position 3852 0
for_window [app_id="me.olenik.bluetooth-panel"] floating enable, sticky enable, resize set 380 131, move position 3852 0
for_window [app_id="me.olenik.airdrop-panel"] floating enable, sticky enable, resize set 380 101, move position 3852 0
for_window [app_id="me.olenik.blueferry-panel"] floating enable, sticky enable, resize set 380 523, move position 3852 0
for_window [app_id="me.olenik.signal-panel"] floating enable, sticky enable, resize set 380 523, move position 3852 0
for_window [app_id="me.olenik.about-computer"] floating enable, sticky enable, resize set 640 443, move position 10 0
for_window [app_id="me.olenik.theme-panel"] floating enable, sticky enable, resize set 400 643, move position 4710 0
for_window [app_id="me.olenik.nmtui"] floating enable, resize set 900 703, move position center
# The settings app is a window of its own: not sticky, so a click on the bar leaves it open
for_window [app_id="me.olenik.system-settings"] floating enable, resize set 860 643, move position center
# Dialogs size themselves; not sticky either, so a click on the bar leaves one open
for_window [app_id="me.olenik.rustop-dialog"] floating enable, move position center
```

The bar's line starts [themed](#themed) and waits until it is ready, so the scheme to use is
settled before the bar is first drawn. The wait is at most 5 seconds (the unit's start
timeout), and the bar starts even if `themed` fails or is not installed.

The `themed` line is what sends the saved window settings to sway and gives the windows their
[one look](#system-settings): without it both are gone at the next login. It is also for [Other apps follow](#other-apps-follow): `themed` starts before sway has
told systemd about the session, so without the line other apps can keep the last session's colours
until the next scheme change. The line waits up to about 5 seconds for systemd to show this sway's
socket and never changes systemd's environment itself. Then it starts the unit, which does nothing if
it is running, and runs `themed` once more: a second `themed` only asks the running one to apply its
theme again, after sending this sway the window settings. With no unit installed, the line starts `themed` itself. Keep the two in this order: a
`themed` started from sway while the unit is stopped would keep the unit from starting, and systemd
would try again every 5 seconds, each time making every program read its colours again. The line is
`exec_always`, not `exec`, because a reload puts back the window settings of sway's config. For the socket to get to systemd, keep
`include /etc/sway/config.d/*` in your config (Arch's default config has it): a file there passes
`XDG_CURRENT_DESKTOP=sway` and `SWAYSOCK` to the systemd user session.

## How the popups behave

Every popup (all products except statusbar, woodhouse, notifications, themed, and system-settings,
rustop-dialog, file-preview and file-explorer, which open windows of their own) follows the same rules:

- **One instance.** A second copy exits at once; the lock is `$XDG_RUNTIME_DIR/<name>.lock`.
- **Toggle.** `<name>-toggle` closes the popup if it is open and starts it otherwise. The bar
  runs these scripts; you can bind them to keys too.
- **Escape** goes back one step (a typed search, an open detail view), then closes the popup.
  In [theme-panel](#theme-panel) it also puts back the previous picks and mode.
- **Clicking elsewhere** closes it, but only when sway's config has `focus_follows_mouse no`;
  otherwise the pointer passing over another window would close it. A popup stays open while
  you are in the middle of something: typing a Wi-Fi password, writing a reply. A click on the
  bar closes it in any case.
- **Detach.** activity-monitor, weather, fantical, blueferry-panel, signal-panel and theme-panel
  have a detach button (top right, left of the ×) that turns the popup into a tiled column at
  the nearer edge of the workspace. A detached window no longer closes on Escape or on a click
  elsewhere, and cannot be reattached.
- **Floating and position** come from the `for_window` rules above, not from the programs. The bar
  then moves a popup it opened under its item; one opened by a key stays where the rule puts it.

## Themes

All the programs take their colours from one [base16](https://github.com/tinted-theming/home)
scheme, through the `rustop-common` library. A switch repaints the running ones at once.

You choose two schemes, a **light pick** and a **dark pick**, and a **mode** that says which is
in use: Light, Dark or Auto. Set all three in [theme-panel](#theme-panel) or on the Themes
page of [system-settings](#system-settings); [themed](#themed) saves them. To begin with the picks are `gruvbox-light-medium` and `gruvbox-dark-medium` and the
mode is Dark.

**Auto** uses the light pick from sunrise to sunset and the dark pick otherwise, at the place
chosen in the [weather](#weather) popup. `themed` does this itself, with no window open: it sets
one timer for the next sunrise or sunset and sleeps until then. With no place chosen, or no sun
times from `weatherd`, day is 07:00 to 19:00 on the machine's clock. Details are in
[themed/API.md](themed/API.md#auto).

**Themes and schemes.** A scheme is one set of colours. The picker shows a light scheme and a
dark scheme whose names differ only in `light`, `dark` or `night` as one theme. 78 of the
themes rustop comes with have both; 190 are dark only, Twilight and Dracula among them, and 28
light only. The two picks are free: the light one of one theme goes with the dark one of another.

rustop comes with 374 schemes, 268 dark and 106 light: every base16 scheme of
[tinted-theming/schemes](https://github.com/tinted-theming/schemes), from 0x96f to Zenburn. The
picker's list scrolls, and opens at the theme in use. They are unmodified files of that
repository, MIT-licensed; see [SOURCE.md](rustop-common/schemes/SOURCE.md).

**Schemes are files.** `make install` (or `make install-rustop-common`) copies them to
`~/.local/share/rustop/themes/` (`$XDG_DATA_HOME/rustop/themes/`), read-only. No program has them
compiled in, so a new or changed scheme needs no rebuild. `~/.local/state/rustop/theme` is a
symlink to the file of the scheme in use: `themed` points it, and every program reads the file it
leads to, and again each time it is pointed. Only Gruvbox medium, dark and light, is compiled in:
it is what a program shows when the link is missing or leads to no scheme it can read, and what
`themed` has to pick from before the files are installed, when it can point the link at nothing
and says so in its log.

**Your own schemes.** Put a base16 YAML file (either layout: colours under `palette:`, or the
older flat one) in `~/.config/rustop/themes/` (`$XDG_CONFIG_HOME/rustop/themes/`). Its file name
without `.yaml` is its id, and a file with the id of an installed one replaces it. A file missing
one of the 16 colours, or larger than 64 KiB, is skipped. Reopen the picker to see a new file.
The folder is not watched: after editing a scheme in use, apply it again (click its colour
strip in the picker, or send `{"choose":{}}`) to re-apply it everywhere. If the file of a picked
scheme is missing, unreadable or of the other kind when `themed` starts, accepts a change or
switches at sunrise or sunset, the default replaces that pick for good: mend the file, then pick
the scheme again.

Two files whose ids differ only by the words `light`, `dark` or `night` between hyphens
(`mine-light.yaml` and `mine-dark.yaml`) make one theme, provided they are exactly two and one is
light and the other dark, judged by their colours. Installed schemes count towards the two: a
light `twilight-light.yaml` joins the installed Twilight as one theme, while a `solarized-night.yaml`
makes three, which splits Solarized into three single-scheme themes. A scheme with no pair is a
light-only or dark-only theme of its own.

**Readability.** Colours come from the scheme. Where text would fall below a 3:1 contrast ratio
against its background they are adjusted, so a few colours in some schemes differ, and secondary
text is a blend of two of the scheme's greys. Emphasised text is the scheme's `base07`, or its
`base05` or `base06` where one of those stands out more from the background: some schemes put
another colour at `base07`, even the background again.

### Other apps follow

The switch **Other apps follow** in [theme-panel](#theme-panel) (key `O`) makes Qt 6 and KDE apps,
GTK 3, GTK 4 and libadwaita apps, Firefox with its system theme, and the [Herdr desktop
app](#the-herdr-desktop-app) take the colours of the scheme in use. It is off until you turn it on.
While it is on, every change of scheme reaches them too, running windows included, within about a
second. It works only under sway. Running GTK 4 and libadwaita windows also need the [portal
steps](#install), and an app that gets its settings from the portal. That is the normal case, on a
session bus that can start the portal on demand.

**What it changes on your machine** (every file and setting, one by one, is
[listed below](#what-rustops-theming-changes-in-your-home-folder)):

- The GTK theme becomes `Breeze`. The icon theme switches between `breeze` and `breeze-dark`, only
  if yours is one of the two.
- The KDE colour scheme becomes one of rustop's own, `RustopA` or `RustopB`, both kept in
  `~/.local/share/color-schemes/`.
- `colors.css` in `~/.config/gtk-3.0/` and `~/.config/gtk-4.0/` is replaced, and
  `gtk-4.0/rustop.css` is written.
- `@import` lines are added to the top of `gtk-3.0/gtk.css` and `gtk-4.0/gtk.css`. If `gtk.css` is a
  symbolic link, into a dotfiles repository for instance, the file it points to is edited.
- The desktop's font setting gains or loses a space before its size. The font is the same; the
  change is what makes Firefox read its colours again.
- `rustop.json` is written in `~/.config/herdr-app/themes/`, if that folder exists.

**Turning it off** puts back your GTK theme, icon theme, KDE colour scheme (unless you have chosen
another since) and both `colors.css`, as saved before the first change. A `colors.css` that was a
link is a link again. Deliberately left behind: the `@import` lines, an empty `rustop.css`, an empty
`colors.css` where you had none (GTK would report a missing file at every app start), the two
`Rustop` colour schemes, possibly a `ColorScheme=` line in `~/.config/kdeglobals`, the font
setting's spacing, and Herdr's `rustop.json`: Herdr keeps the last colours until you choose another
theme of each kind there.

Turn it off before you uninstall rustop and before downgrading `themed`: a `themed` from before this
switch drops it from its `choice` file at its first start, and your originals stay saved, not
restored, until a newer `themed` starts and puts them back.

**What each part needs** (Arch packages). A missing part is skipped on its own, and the picker
names it under the switch:

| Part | Needs | Note in the picker when missing |
|---|---|---|
| Everything | A sway session that systemd's user environment knows about ([sway setup](#sway-setup)) | `not a sway session` |
| Setting the GTK and icon theme | `glib2` and `gsettings-desktop-schemas` (`gsettings`) | `GTK: gsettings not installed` |
| GTK 3 and GTK 4 colours (libadwaita apps follow without it) | `breeze-gtk` | `GTK: Breeze theme not installed` |
| Running GTK 3 apps | `kde-gtk-config` | `GTK 3: live reload not installed` |
| Running GTK 4 and libadwaita apps | The [portal steps](#install), and an app that gets its settings from the portal (the app is not checked) | `GTK 4: live reload needs the portal steps` |
| Qt 6 and KDE apps | `plasma-workspace` (`plasma-apply-colorscheme`) | `Qt: plasma-apply-colorscheme not installed` |
| Qt 6 and KDE apps | `plasma-integration`, and `QT_QPA_PLATFORMTHEME=kde` in your session's environment | None: not checked |
| The Herdr desktop app | The app installed, that is, the folder `~/.config/herdr-app/themes`; and **rustop** [chosen in it](#the-herdr-desktop-app) | None |

Without the live-reload parts, running apps take a new scheme when they next start.

**Only under sway.** In a Plasma or GNOME login, `themed` writes and sets nothing for other apps,
and the picker shows `not a sway session` under the switch. What the last sway session set stays:
Breeze and rustop's colours. To have your own back there, turn the switch off; that works in any
session. The light or dark preference is separate: with mode Auto, `themed` still switches it at
sunrise and sunset there, as it does with this switch off (GNOME's `color-scheme`, and the portal
where it is set up to ask `themed`). The colour files keep the last palette written under sway until
the next sway session, so the two can disagree.

**Limits:**

- **One restart, once.** libadwaita apps (and GTK 4 apps whose `gtk.css` did not already import
  `colors.css`) that are running the first time you turn the switch on need one restart.
- **Firefox:** tab bar, sidebar, menus, text and accent follow. The toolbar is the window colour
  mixed with white, web pages and the blank tab keep their own colours, a change between light and
  dark shows Firefox's own colours for about half a second, and on some schemes (Solarized, Nord)
  the accent looks like the window colour.
- **Hard to read:** a selected row under the pointer in a GTK 3 list (Breeze does this with its own
  colours too), and, on many schemes (Gruvbox medium, for instance), selected text in an entry box
  or spin button of an unfocused window.
- **Tuned on five families.** How far a selected row, disabled text and secondary text stand apart
  was measured on the Gruvbox, Atelier, Tomorrow, Solarized and Twilight schemes. In the other
  schemes text is as readable, but these can be closer together, and in a scheme whose
  `base01` and `base02` are one colour the Herdr app's selected row looks like the others.
- **KDE's helper** `kded6` runs in a Plasma login, and once System Settings has been opened. When it
  starts, it sets the icon theme to KDE's own. If that is `breeze` or `breeze-dark`, rustop's next
  change sets the one that fits the scheme; any other is left alone. While it runs, it rewrites
  both `colors.css` just after each change, in its own rendering of the same scheme: window, text and
  selection colours are the same; disabled, unfocused and border colours differ.
- **KDE's own day and night look.** If Plasma's automatic day/night switching is on
  (`AutomaticLookAndFeel=true` under `[KDE]` in `~/.config/kdeglobals`), `kded6` applies KDE's
  light or dark look by its own clock while it runs, over rustop's colours. Seen once: the desktop
  turned light 17 minutes before rustop's sunrise. Use one switcher, not both. To turn KDE's off:
  `kwriteconfig6 --file kdeglobals --group KDE --key AutomaticLookAndFeel --type bool --notify false`
  (a Plasma login then no longer switches by itself either).
- **Left alone:** the terminal (Herdr's panes do follow), fonts, and sway's colours apart from the
  [windows' accent edge](#system-settings) and shadows, which `themed` sets with this switch on or
  off. KDE applications such as Dolphin and Kate, Flatpak, Chromium and Electron apps have not been
  tried.

#### The Herdr desktop app

`themed` only writes the theme; you choose it in Herdr, under **Settings**, **Look**, **Theme**, where
it is called **rustop**. Or run:

```sh
herdr-app do app.theme '{"name":"rustop"}'
```

Do this twice: once while a dark scheme is in use and once while a light one is. Herdr keeps a light
and a dark theme and, with its **Appearance** on **System**, changes between them with the desktop.
rustop is listed under the kind it is at that moment, and choosing it sets only that one. After the
first time alone, a scheme of the other kind shows Herdr's own theme. Each Herdr layout keeps its
own two.

If you have never picked a theme on the Herdr layout (the main one), one line in
`~/.config/herdr-app/settings.json` does for both kinds at once: `"theme": "rustop"`. Add it only
once `~/.config/herdr-app/themes/rustop.json` exists: a theme name with no file drops the window to
Herdr's built-in theme and leaves an error until a restart. Terminals and Herdr 98 set a theme of
their own, so the line does not work there. A theme picked in the menu wins over it.

Without a desktop portal running, Herdr stays in its light appearance. rustop picked under a dark
scheme then shows nothing until you set Herdr's **Appearance** to **Dark**, or pick it again while a
light scheme is in use.

From then on the window and its terminal panes follow each change while Herdr runs, text already on
screen included. This was tried with Herdr 0.1.18 on the Herdr layout. Terminals brings its own
background and takes only the terminal colours from rustop, so under a light scheme text can be hard
to read there. Herdr 98 has a look of its own and was not tried. The terminal app `herdr` is not
covered.

### The rest of the desktop

`themed` also tells other applications what rustop is showing:

| What | How | Needs |
|---|---|---|
| Light or dark preference | The portal's `org.freedesktop.appearance` `color-scheme` | The [portal steps](#install) |
| Accent colour, the scheme's | The portal's `org.freedesktop.appearance` `accent-color` | The [portal steps](#install) |
| Light or dark preference | GNOME's `org.gnome.desktop.interface color-scheme`, set with `gsettings` to `prefer-dark` or `prefer-light` | `gsettings` |

Applications set to follow the system's appearance read these, such as libadwaita applications
and browsers set to follow the device. With [Other apps follow](#other-apps-follow) off, that is all
they get: the terminal, GTK and Qt colours, contrast and fonts are left as they are. sway itself is
sent the accent for the [windows' edge](#system-settings), and any shadow colour picked from the
theme, at every change, switch on or off. (These
settings were checked by watching the portal's signals, not with real applications.)

### What rustop's theming changes in your home folder

Every file and setting outside rustop's own that the theming writes, by whose it is. "On" means
[Other apps follow](#other-apps-follow) is on and the session is sway. `~/.config` stands for
`$XDG_CONFIG_HOME` and `~/.local/share` for `$XDG_DATA_HOME` where those are set.

**GNOME and GTK** (also read by Budgie, Cinnamon, Xfce and anything else built on GTK):

| File or setting | What rustop does | When | Turning the switch off |
|---|---|---|---|
| GNOME setting `org.gnome.desktop.interface color-scheme` | Set to `prefer-dark` or `prefer-light` | Each time `themed` starts and at every change between light and dark, switch on or off, in any session | Not put back: rustop keeps setting it |
| GNOME setting `org.gnome.desktop.interface gtk-theme` | Set to `Breeze` | On, with the Breeze GTK theme installed | Your saved value is put back |
| GNOME setting `org.gnome.desktop.interface icon-theme` | Set to `breeze` or `breeze-dark` to fit the scheme; only if it already is one of the two | On | Your saved value is put back |
| GNOME setting `org.gnome.desktop.interface font-name` | One space or two before the size, the other each time; the font is the same | On, after each change of scheme | Changed once more; the spacing you had is not kept |
| `~/.config/gtk-3.0/colors.css`, `~/.config/gtk-4.0/colors.css` | Replaced with rustop's colours under the names the Breeze theme reads. A symbolic link is replaced by a file; the file it pointed to is left alone | On, with the Breeze GTK theme installed | Your file or link is put back; where you had none, an empty file is left |
| `~/.config/gtk-4.0/rustop.css` | Written: libadwaita's named colours | On | Emptied, not removed |
| `~/.config/gtk-3.0/gtk.css`, `~/.config/gtk-4.0/gtk.css` | Lines added at the top, unless already there: `@import 'colors.css';` in both (only with the Breeze GTK theme installed), and `@import 'rustop.css';` in the GTK 4 one. Nothing else in the file is touched. A symbolic link is followed, so the file it points to gains the line | On, the first time | The lines stay |

The GNOME settings are kept by dconf, in `~/.config/dconf/user`; rustop changes them with
`gsettings` and never writes that file itself. rustop reads `org.gnome.desktop.a11y.interface
high-contrast` and never writes it.

**KDE and Qt:**

| File or setting | What rustop does | When | Turning the switch off |
|---|---|---|---|
| `~/.local/share/color-schemes/RustopA.colors`, `RustopB.colors` | Written: the scheme as a KDE colour scheme. The two take turns | On | The files stay |
| `~/.config/kdeglobals` | Not written by rustop itself. rustop runs KDE's `plasma-apply-colorscheme`, which copies the scheme's colours into this file and names it under `[General]` `ColorScheme` | On, at each change of scheme | The same tool applies the scheme you had, or Breeze Light if none was named, unless you have chosen another since. A `ColorScheme=` line can remain where there was none |

**The desktop portal** (the [portal steps](#install), which you run yourself; rustop never writes
these):

| File | What the steps do | Undo |
|---|---|---|
| `~/.local/share/xdg-desktop-portal/portals/rustop.portal` | Added: tells the portal that `themed` can answer for settings | Delete it |
| `~/.config/xdg-desktop-portal/sway-portals.conf` | Added, or replaced with your old one kept beside it as `sway-portals.conf.~1~`: puts `themed` first for settings | Delete it, or put yours back; then restart `xdg-desktop-portal` |
| `~/.config/xdg-desktop-portal/rustop-portals.conf` | The same for the [Rustop session](#the-rustop-session). Not one of the steps: `make install-wm` writes it, and replaces it at every install | Delete it; then restart `xdg-desktop-portal` |

**The Herdr desktop app:**

| File | What rustop does | When | Turning the switch off |
|---|---|---|---|
| `~/.config/herdr-app/themes/rustop.json` | Written, whole, by renaming a finished file over it | On, where that folder exists | The file stays, with the last colours |

**rustop's own,** in `~/.local/state/rustop/` (`$XDG_STATE_HOME/rustop/`): `theme` and `choice` (what
is picked), and while the switch is on `apps-saved`, `apps-saved-gtk3.css` and `apps-saved-gtk4.css`:
your GTK theme, icon theme, KDE colour scheme and both `colors.css` as they were before the first
change. Turning the switch off restores from them and removes them.

**Never written by rustop:** `settings.ini` in the GTK folders, `~/.gtkrc-2.0`, `~/.config/xsettingsd/`,
`~/.config/kdedefaults/`, Qt's `qt5ct`, `qt6ct` and Kvantum settings, Firefox's profile, Herdr's
`settings.json` and layouts, your sway config, and `high-contrast`. KDE's helper `kded6`, when it is
running, writes some of these itself: when it starts, `~/.gtkrc-2.0`,
`~/.config/xsettingsd/xsettingsd.conf` and several GNOME settings (fonts, cursor, icon theme); and
both `colors.css` again each time the KDE colour scheme changes.

These files are shared: a Plasma, GNOME or Budgie login on the same account reads them too, and
shows Breeze and rustop's colours until you turn the switch off.

### From a script

Send `themed` a request (the whole protocol is in [themed/API.md](themed/API.md)):

```sh
sock="$XDG_RUNTIME_DIR/themed.sock"
# Follow the sun
printf '{"choose":{"mode":"auto"}}\n' | socat - UNIX-CONNECT:"$sock"
# Change both picks, leaving the mode alone
printf '{"choose":{"light":"solarized-light","dark":"twilight"}}\n' | socat - UNIX-CONNECT:"$sock"
# Show one scheme now: it becomes the pick of its kind, and the mode follows (this ends auto)
printf '{"set":"solarized-light"}\n' | socat - UNIX-CONNECT:"$sock"
```

`~/.local/state/rustop/theme` (`$XDG_STATE_HOME/rustop/theme`) is a symlink to the file of the
scheme in use, whose name without `.yaml` is its id:
`basename "$(readlink ~/.local/state/rustop/theme)" .yaml`. The picks, the mode and the
[Other apps follow](#other-apps-follow) switch are in `choice` beside it. Treat both as read only:
`themed` is the one that writes them, and **what is written to `theme` goes into the scheme file it
points at**. If `themed` is not running, the programs keep their colours and only switching stops.

## statusbar

The bar across the top of the output, drawn on a layer-shell surface. One instance per
compositor.

<picture><source media="(prefers-color-scheme: dark)" srcset="statusbar/docs/screenshots/bar-left-dark.png"><img alt="The left end of the bar: Apps, workspaces, back, forward, new workspace" src="statusbar/docs/screenshots/bar-left-light.png"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="statusbar/docs/screenshots/bar-right-dark.png"><img alt="The right end of the bar" src="statusbar/docs/screenshots/bar-right-light.png"></picture>

Left to right:

| Item | Shows | Click | Other |
|---|---|---|---|
| ♣ | | Opens the system menu (below) | Always first: it cannot be hidden or moved |
| Apps | | Opens the [woodhouse](#woodhouse) launcher | |
| Workspaces | One button each, the focused one lit; then sway's binding mode, unless it is the default | Switches to it | Right-click moves the focused window there; the wheel steps through workspaces |
| ← → + | | Previous, next, new workspace | Right-click on + takes the focused window to the new workspace |
| Scratchpad | An icon per scratchpad window; hover for a preview | Shows or focuses the window | Right-click puts it back in the layout |
| Title | The focused window's title | | |
| App menu | The focused window's own menu (File, Edit, View…), when it has one | Opens that menu; a submenu opens in place | A long menu scrolls with the wheel; see below |
| Tray | StatusNotifierItem icons | The app's own action, or its menu if it has no action | Right-click opens its menu; middle-click is the app's second action |
| AirDrop, Bluetooth | State icons | Open [airdrop-panel](#airdrop-panel), [bluetooth-panel](#bluetooth-panel) | Hidden on a machine without a Bluetooth adapter |
| Network | Wi-Fi name and signal, or "offline"; "wired" with a cable in | Opens [wifi-panel](#wifi-panel) | |
| CPU, memory | CPU %, memory and swap in use | Open [activity-monitor](#activity-monitor) sorted by CPU or by memory | |
| Messages | | Opens [blueferry-panel](#blueferry-panel) | |
| Signal | | Opens [signal-panel](#signal-panel) | |
| Mouse | | Opens [maccel-panel](#maccel-panel) | |
| Brightness | Backlight %, or `--` when the monitor does not answer | Opens [brightness-panel](#brightness-panel) | The wheel steps 5 % |
| Theme | | Opens [theme-panel](#theme-panel) | |
| Volume | Output volume, mute | Opens [volume-panel](#volume-panel) | The wheel steps 5 %, up to 100 % |
| Weather | Icon, temperature, and when rain or snow starts or stops in the next 12 hours ("light rain in 20 min", "light rain for 20 min") | Opens [weather](#weather) | Needs `weatherd`; `--` without it, before a place is chosen, or once the forecast is 6 hours old |
| Clock | Date and time | Opens [fantical](#fantical) | |
| Bell | Count of waiting notifications, do not disturb | Opens the [notifications](#notifications) panel | Right-click toggles do not disturb |

**The system menu.** ♣ opens a menu of nine rows: About this computer
([about-computer](#about-computer)), System settings… ([system-settings](#system-settings)),
Force Quit… ([activity-monitor](#activity-monitor), where Kill and Force end a program), Sleep,
Restart…, Hibernate, Shut Down…, Lock Screen and Log Out *you*…. **Restart, Shut Down and Log Out
need a second click**: the first turns the row into "Click again to restart" and leaves the menu
open; Escape, another row or closing the menu calls it off. Sleep, Hibernate and Lock Screen act
at once. Hibernate is greyed out when systemd-logind says the machine cannot hibernate.

<picture><source media="(prefers-color-scheme: dark)" srcset="statusbar/docs/screenshots/system-menu-dark.png"><img alt="The system menu open under ♣" src="statusbar/docs/screenshots/system-menu-light.png"></picture>

**App menu.** It shows the menu of Qt 6 and Chromium windows on Wayland and of X11 apps that
register one; GTK apps are not covered. It needs the `appmenu` IPC field of Matt's swayfx fork, so
install the fork before the bar; under a sway without the fork's menu protocol the item shows
nothing and apps keep their own menubars. While the item is shown under the fork the bar owns
`com.canonical.AppMenu.Registrar`, and apps decide once, at their start: hiding the item gives apps
started afterwards their own menubar back, and an app started while it was hidden keeps its own
menubar until it is restarted. Apps started while it was shown have no menu anywhere once it is
hidden, until they are restarted or it is shown again. With the menubar in the bar, Alt+F no longer
opens a menu (the bar's menu is pointer only), and a dialog shows no menu. An entry's keyboard
shortcut is shown beside it. Menus that do not fit in the room left on the bar are left out. The
menus X11 apps register are kept in `$XDG_RUNTIME_DIR/statusbar-appmenu-<WAYLAND_DISPLAY>`, so a
restart of the bar keeps them. Electron
apps keep their menubar in [the Rustop session](#the-rustop-session), which sets a variable for that;
under another sway with the fork, set `ELECTRON_FORCE_WINDOW_MENU_BAR=1` in its environment yourself,
or they have no menu anywhere.

<picture><source media="(prefers-color-scheme: dark)" srcset="statusbar/docs/screenshots/app-menu-dark.png"><img alt="The bar with a Qt window's menu titles after the window title, and its View menu open: a ticked entry and shortcuts at the right" src="statusbar/docs/screenshots/app-menu-light.png"></picture>

**Arranging the bar.** Right-click an empty part of the bar for its menu: Rearrange, and
Settings…, which opens [system-settings](#system-settings) on its Status bar page, where each
item is shown or hidden. With Rearrange the items of both sides jiggle and can be dragged into a
new order; an item stays on its side until it is dragged past the middle of the bar, and belongs
to the other side from there. Escape or Done ends it. The layout is kept in
`~/.config/statusbar/layout.json`: the bar saves it at every step of a drag and takes up a
change to the file at once, which is how it and [system-settings](#system-settings) follow
each other.

**The bar's socket.** Each bar listens on `$XDG_RUNTIME_DIR/statusbar-<WAYLAND_DISPLAY>.sock`
for one-line messages. There is one so far: `highlight <item id>` lights that item's background
on the bar and `highlight` alone puts it out, as does closing the connection, so a program that
goes away never leaves the bar lit. [system-settings](#system-settings) sends it while the
pointer is on an item in its list. The ids are those in `layout.json`.

**Tray.** The bar is the StatusNotifierWatcher when nothing else is, and draws the apps'
DBusMenu menus itself. Start the bar before tray apps, since many look for a watcher only when
they start. Apps that only know the old X11 tray need `snixembed`.

**Night light and fullscreen.** With "Off while an app is fullscreen" ticked in
[brightness-panel](#brightness-panel), the bar switches sunsetr to its `day` preset while a
window on a visible workspace is fullscreen, and back afterwards.

More, including the test hooks: [statusbar/README.md](statusbar/README.md).

## woodhouse

A launcher, clipboard history and Alt+Tab window switcher in one resident daemon. It appears at
once, covers fullscreen windows, and shows live window thumbnails.

<picture><source media="(prefers-color-scheme: dark)" srcset="woodhouse/docs/screenshots/launcher-dark.png"><img alt="The launcher on an empty search" src="woodhouse/docs/screenshots/launcher-light.png"></picture>

| Command | What it does |
|---|---|
| `woodhouse daemon` | The resident process, started by sway |
| `woodhouse apps` | Show the launcher, or close it if it is showing |
| `woodhouse windows` / `windows --prev` | Show the switcher, or step to the next or previous window |
| `woodhouse clipboard` | Show the clipboard history, or close it if it is showing |

rustop's sway config binds them: Super+Space and Super+D open the launcher, Alt+Tab and Alt+Shift+Tab
the switcher, and Super+Shift+V the clipboard history.

**Launcher.** An empty search lists the apps you opened most recently, then the rest by how
often you open them. Typing fuzzy-searches apps, open windows, snippets and
session commands (lock, suspend, reboot…), lists commands on `$PATH` that start with the text, and
ends with a web search row (DuckDuckGo, in Firefox). Enter on an
app that is already running focuses it; Shift+Enter opens another instance. Log out, Reboot and
Power off need a second Enter; any other key calls it off.

What you type first chooses a mode:

| Typed first | Lists |
|---|---|
| `=` | The calculator only: arithmetic, functions, units and currencies, by [numbat](https://numbat.dev/) |
| `:` | Emoji, by name or shortcode |
| `;` | The clipboard history: text and images, pin with Ctrl+S, delete with Ctrl+D |
| `~` or `/` | Files in a folder; Tab goes into the selected folder |
| `'` | Files found by name |

Maths typed without the `=` shows its result as the first row; Enter copies it.

<picture><source media="(prefers-color-scheme: dark)" srcset="woodhouse/docs/screenshots/calc-dark.png"><img alt="5 km/h -&gt; mph in the launcher" src="woodhouse/docs/screenshots/calc-light.png"></picture>

**Switcher.** Hold Alt and press Tab to step through live thumbnails, most recently used
first; release Alt to switch. A quick Alt+Tab goes straight to the previous window.

<picture><source media="(prefers-color-scheme: dark)" srcset="woodhouse/docs/screenshots/switcher-dark.png"><img alt="The window switcher" src="woodhouse/docs/screenshots/switcher-light.png"></picture>

**Settings** are in `~/.config/woodhouse/woodhouse.ini`, written with the defaults on first
start: how many recent apps to list, how much clipboard history to keep and for how long, and
your snippets. Restart the daemon after editing: `pkill -f 'woodhouse daemon'` stops it, and the next
`woodhouse apps`, `windows` or `clipboard` starts it again.

Every key, every mode with a screenshot, and the clipboard's privacy rules:
[woodhouse/README.md](woodhouse/README.md).

## notifications

A notification daemon for the freedesktop Desktop Notifications spec, version 1.3. New
notifications appear as bubbles at the top right; the bell at the far right of the bar opens a
panel of the recent ones.

| Bubbles | Panel |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="notifications/docs/screenshots/bubbles-dark.png"><img alt="Four notification bubbles" src="notifications/docs/screenshots/bubbles-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="notifications/docs/screenshots/panel-dark.png"><img alt="The notifications panel with four entries" src="notifications/docs/screenshots/panel-light.png"></picture> |

- In the panel, × dismisses one notification and **Clear all** dismisses the lot.
- A bubble stays 8 seconds (4 for low urgency) or as long as its sender asks; a critical one stays until
  clicked. At most five show at once, and none while the panel is open.
- Left click runs a notification's default action, or else hides the bubble; right click dismisses it.
- The panel keeps the last 100, in memory only, so a restart of the daemon empties it and switches do
  not disturb off. Escape or a click elsewhere closes it. More:
  [notifications/README.md](notifications/README.md).
- **Do not disturb** (in the panel, or right-click the bell) stops the bubbles, except for
  critical notifications. Everything still arrives in the panel.
- `notifications-toggle` opens and closes the panel; `notifications-toggle dnd` toggles do not
  disturb.
- For scripts, the daemon also offers the interface `me.olenik.Notifications` on
  `/org/freedesktop/Notifications`: `TogglePanel`, `ToggleDnd`, `GetState` (count, do not
  disturb) and the signal `StateChanged`.

Only one notification daemon can own the D-Bus name, so stop any other one first.

## activity-monitor

A process tree with system stats above it, refreshed every second.

<picture><source media="(prefers-color-scheme: dark)" srcset="activity-monitor/docs/screenshots/activity-monitor-dark.png"><img alt="The activity monitor with two process trees expanded" src="activity-monitor/docs/screenshots/activity-monitor-light.png"></picture>

**Header.** CPU and memory use with a one-minute sparkline each, a bar per core, load averages,
uptime, I/O wait, swap (yellow when any is in use), pressure for CPU, memory and I/O (yellow
from 10 %, red from 40 %), and disk read and write rates.

**The list.** Programs started by the session are the top rows, with their child processes
under them. A collapsed parent shows the totals for its whole subtree and the number of
processes in it; expanded, it shows its own values. 100 % CPU is one busy core.

| To | Do this |
|---|---|
| Sort | Click the PID, Name, CPU% or Mem heading; click again to reverse |
| Expand or collapse | Click the ▸ or ▾, or select the row and press Right or Left (not while filtering) |
| Filter | Type; matches by process name, with their parents kept in view |
| Select a process | Click it, or press Up or Down; Enter in the filter takes the first match. Delete works only once a row is selected this way |
| Show kernel threads | Tick the box beside the filter |
| End a process | Select it, then **Kill** or Delete (SIGTERM, that process only) |
| Force a process tree to end | **Force** or Shift+Delete (SIGKILL, the process and everything under it) |

Kill and Force act at once, with no confirmation; the result appears in the line at the
bottom. Row order holds still ("sorting paused") while the pointer is over the list or a row is
selected, so a row does not move away as you reach for it.

`activity-monitor --sort cpu|mem|name|pid` chooses the starting order (by name without it; `cpu` and `mem` put the biggest first), and
`activity-monitor-toggle cpu|mem|name|pid` does the same when it opens the popup.

## weather

A forecast popup, and `weatherd`, a small daemon that fetches and caches the forecast for it
and for the bar. Forecasts come from [Open-Meteo](https://open-meteo.com/) and place names from
OpenStreetMap's Nominatim; neither needs an account.

<picture><source media="(prefers-color-scheme: dark)" srcset="weather/docs/screenshots/weather-dark.png"><img alt="The weather popup for Seattle" src="weather/docs/screenshots/weather-light.png"></picture>

- **Today:** conditions, temperature, high and low, how today compares with yesterday, chance
  of rain, feels-like, wind and gusts, humidity, UV, sunrise and sunset, and the US air quality
  index.
- **Graph:** the chance of precipitation hour by hour, night drawn darker, with a line at now. Press
  or drag on it to read the conditions at another time of day.
- **Days:** seven days. Click one, or use the arrow keys, to see that day's summary and graph.
- **Place:** click the place name or press `/`, type a name and press Enter. One match is used
  straight away; several are listed to pick from. The popup asks for a place the first time.
- **Refresh:** `weatherd` fetches every 15 minutes. `R` fetches now. The foot of the popup says
  when the data was fetched, in yellow once it is an hour old.
- **Rain warning:** when rain or snow is about to start within half an hour, `weatherd` sends a
  desktop notification, once per spell.

Units are fixed: °F, mph and 24-hour times. The chosen place is kept in
`~/.local/state/weather/location`. `weatherd` listens on `$XDG_RUNTIME_DIR/weatherd.sock`;
without it the popup says "weatherd isn't running".

## fantical

A calendar popup in the manner of Fantastical: type an event in plain words, see the month and
the coming weeks.

<picture><source media="(prefers-color-scheme: dark)" srcset="fantical/docs/screenshots/fantical-dark.png"><img alt="The calendar popup" src="fantical/docs/screenshots/fantical-light.png"></picture>

**Quick add.** Type in the field at the top; a preview shows how it was understood, and Enter
saves it.

| Typed | Makes |
|---|---|
| `Dentist tomorrow 3pm` | A one-hour event tomorrow at 15:00 |
| `Lunch with Sam friday at noon for 90 min @ Joe's Cafe` | 90 minutes, with a location |
| `Team sync every tuesday 10-10:30am #work` | A weekly event in the calendar named "work" |
| `Vacation dec 20 - dec 27` | An all-day event over several days |
| `Pay rent monthly 12/1 until 6/1/27` | A monthly event with an end date |
| `Call mom in 2 days at 6pm !15m` | An event with a reminder 15 minutes before |
| `Birthday party next sat 8pm-1am @ Alex's place :: bring cake` | Location after `@`, notes after `::` |

`#name` picks the calendar (the start of its name is enough), `@` a location, `::` notes, and
`!15m`, `!2h` or `!1d` a reminder; without one the event gets the calendar's default reminders, the ones set in Fastmail, which adds them on its side (none if that calendar has no defaults there). Dates with a slash are month/day. `sat` is the first Saturday from today on, `next sat` the one a week after it. A time with no date means
today, or tomorrow if that time has passed.

**Month and agenda.** Dots under a day are the calendars with events on it, in their
colours, three at most. Click a day
to scroll the agenda to it; ‹ and › change the month. Up and Down move through the agenda, and
a click on an event, or Enter on an empty field for the highlighted one, opens it: its calendar, time, location, repeat,
reminders, attendees, notes and links.

<picture><source media="(prefers-color-scheme: dark)" srcset="fantical/docs/screenshots/event-dark.png"><img alt="An opened event with its reminders" src="fantical/docs/screenshots/event-light.png"></picture>

**Reminders.** An opened event lists its reminders, the nearest to the event first. `×` removes
one, and the field under them adds one: a number and `m`, `h` or `d`, then Enter. On an all-day
event they read as clock times (`16:00 the day before`), and an amount counts back from midnight
at the start of the day. In a repeating event the whole series changes, except occurrences that
were changed on their own: those keep their own reminders. A new event says "Fastmail's defaults,
arriving with the next sync" until the default reminders are there, and cannot be changed before
that. This is normally a matter of seconds; if the popup closes within a second or two of a quick
add, they come with the next sync. In a read-only calendar the reminders are only listed.
If a sync changes the event while an edit is being saved, the edit is dropped, and the card says so
and reloads.
fantical does not fire reminders: Fastmail and the phone do.

**Settings** (the gear): show or hide calendars (a hidden one is not synced either), choose the default calendar for new events,
and discover calendars added on the server.

**Sync.** fantical reads and writes `.ics` files and runs `vdirsyncer` to sync them: when it
opens, after adding an event (twice then, to fetch the default reminders the server added),
after changing an event's reminders,
when it gets the focus back more than 30 seconds after the last sync, after discovering
calendars, and from the refresh button, which also fetches the calendars' names and colours.
Its icon turns red if a sync fails.

Only an event's reminders can be changed here: nothing else about it can be edited, events cannot
be deleted, and invitations cannot be answered; use the calendar's own app for those.

**Setting up.** fantical expects a working vdirsyncer whose pair is named `fastmail_cal` and
whose local storage is `~/.local/share/calendars/fastmail/`, one folder per calendar. The server
must be the pair's `b` side, and every pair in the config needs `collections = ["from b"]`:
**Discover new calendars** answers yes to all of vdirsyncer's questions, and with `"from a"` that
would create calendars on the server. Its own
settings are in `~/.config/fantical/`.

## volume-panel

A mixer for PulseAudio, or PipeWire with pipewire-pulse. It updates as things change.

<picture><source media="(prefers-color-scheme: dark)" srcset="volume-panel/docs/screenshots/volume-panel-dark.png"><img alt="The volume panel" src="volume-panel/docs/screenshots/volume-panel-light.png"></picture>

- **Now playing:** the current track with previous, play/pause and next. Shown when a media
  player is running and `playerctl` is installed.
- **Output:** mute and volume for the default output, then every output. Clicking one makes it
  the default and moves everything that is playing to it. The ⋯ beside an output chooses its
  card profile.
- **Apps:** each app that is playing, with its own volume, mute, and the output it plays on.
- **Microphone:** which microphone to use, its volume and mute, and a live level bar that
  turns yellow near the top of its range.
- **Open pavucontrol** for everything else.

Sliders run from 0 to 100 %.

## brightness-panel

The external monitor's backlight over DDC/CI, and the
[sunsetr](https://github.com/psi4j/sunsetr) night light.

<picture><source media="(prefers-color-scheme: dark)" srcset="brightness-panel/docs/screenshots/brightness-panel-dark.png"><img alt="The brightness panel" src="brightness-panel/docs/screenshots/brightness-panel-light.png"></picture>

- **Brightness:** drag to set the backlight. It reads `--` until the monitor answers, and
  "Monitor did not answer" if it does not.
- **Night light:** Auto follows sunsetr's schedule, On is warm now, Off is neutral now. When the
  panel opens it gives sunsetr the place chosen in [weather](#weather), so sunset and sunrise are
  that place's.
- **Warmth:** the night colour temperature, from 6000 K to 2500 K.
- The line under the slider says what the night light is doing: `Night · 3300 K · until 07:55`.
- **Off while an app is fullscreen:** the [statusbar](#statusbar) turns the night light off
  while a window is fullscreen. The bar must be running for this.

The night light controls need sunsetr running; without it the panel says so. On and Off use
the `warm` and `day` presets from `brightness-panel/assets/sunsetr` (see [Install](#install)).

## wifi-panel

Wi-Fi through NetworkManager.

<picture><source media="(prefers-color-scheme: dark)" srcset="wifi-panel/docs/screenshots/wifi-panel-dark.png"><img alt="The Wi-Fi panel" src="wifi-panel/docs/screenshots/wifi-panel-light.png"></picture>

- Click a network to join it. A new secured network asks for its password. One
  that needs more than a password (802.1X, at work or a university) or uses WEP is not joined here:
  the panel says "Use Network settings for this network".
- Click the connected network (in the accent colour), or right-click any saved one, for its
  details. From there you can connect, disconnect, or forget it.
- The switch at the top right turns the Wi-Fi radio on and off; the arrow beside it rescans.
- **Network settings** opens `nmtui` in ghostty for everything else.

## bluetooth-panel

<picture><source media="(prefers-color-scheme: dark)" srcset="bluetooth-panel/docs/screenshots/bluetooth-panel-dark.png"><img alt="The Bluetooth panel" src="bluetooth-panel/docs/screenshots/bluetooth-panel-light.png"></picture>

A switch for Bluetooth, with a line saying whether the adapter came up, or why not. If Bluetooth is
unblocked but the adapter is off, a **Power on** button turns it on. It needs
`bluetooth.service` running (`sudo systemctl enable --now bluetooth`, once) and says so if it
is not. Switching needs no password.

## airdrop-panel

<picture><source media="(prefers-color-scheme: dark)" srcset="airdrop-panel/docs/screenshots/airdrop-panel-dark.png"><img alt="The AirDrop panel" src="airdrop-panel/docs/screenshots/airdrop-panel-light.png"></picture>

Says whether Bluetooth is ready for AirDrop with owly, or what is in the way: Bluetooth
blocked, the service not running, or the adapter off or unable to advertise. It only reads;
turn Bluetooth on in [bluetooth-panel](#bluetooth-panel). The files themselves travel over
Wi-Fi, which `owly doctor` checks.

## blueferry-panel

The iPhone's SMS and iMessage conversations on the desktop, through the
[BlueFerry](https://github.com/erikwb/blueferry) daemon.

<picture><source media="(prefers-color-scheme: dark)" srcset="blueferry-panel/docs/screenshots/conversations-dark.png"><img alt="The messages panel listing three conversations" src="blueferry-panel/docs/screenshots/conversations-light.png"></picture>

- The newest 50 conversations, unread ones marked with a dot. Click one to read it; that marks
  it read on the iPhone too.
- Type a reply and press Enter. The text stays in the field until the daemon confirms it went
  out; if sending is refused, the reason is shown and the text is kept.
- A click on a web link in a message opens it, through the desktop portal.
- Group conversations can be read but not answered here.
- The first time, the panel walks through pairing: it checks the Bluetooth adapter, scans, and
  pairs the iPhone you pick after you compare a six-digit code.

It needs the BlueFerry backend installed; without it the panel says "BlueFerry isn't running".
Pairing options, history unlocking and how to try the panel without a phone:
[blueferry-panel/README.md](blueferry-panel/README.md).

## signal-panel

Signal conversations on the desktop: `signald`, a user service that keeps
[signal-cli](https://github.com/AsamK/signal-cli) running and holds the history, and a popup
that shows what it has.

<picture><source media="(prefers-color-scheme: dark)" srcset="signal-panel/docs/screenshots/conversations-dark.png"><img alt="The Signal panel listing two conversations" src="signal-panel/docs/screenshots/conversations-light.png"></picture>

- Conversations newest first, unread ones marked with a dot. Click one to read it; that marks
  it read on your other devices too, and tells the senders if the account has read receipts on.
- Type a reply and press Enter, to a person or a group. The text stays in the field until
  `signald` confirms it went out; if sending is refused, the reason is shown and the text is
  kept.
- A reply shows what it answers; a click on that goes to the original, if it is among the messages
  shown. ↩ beside a message answers it, and Escape or × drops that again.
- `+` beside the reply field opens the file picker ([rustop-dialog](#rustop-dialog)'s, once its shims
  are installed) for a picture to send, and Ctrl+V
  attaches the one on the clipboard. It is shown small above the field; Enter sends it, with
  what is typed as its caption or alone. One picture a message: JPEG, PNG, WebP or GIF.
- `+` beside the title, or Ctrl+N in the list, starts a new conversation with a person or group
  signal-cli knows, found by name or number, or with any number typed in full with its `+` and
  country code.
- Reactions show under a message, with who made them on hover. The smiley beside a message adds
  yours, from six common emoji or a search over all of them; a new one replaces it, and a click
  on your own takes it back. Emoji are in colour where Noto Color Emoji is installed, and skin
  tones aren't offered.
- Text, pictures, edits and deletions are shown; a click on a picture opens it
  whole, and one on a web link opens it, through the desktop portal. Other attachments are named, not shown, and `signald` deletes their files: open those on the phone.
- signal-cli keeps no history, so `signald` keeps its own, from the day it first ran. It
  receives messages whether or not the popup is open, so the popup opens at once with
  what has arrived. A conversation shows its newest 200 messages. A new message from someone else is announced as a desktop notification.

`signald` listens on `$XDG_RUNTIME_DIR/signald.sock`; without it the popup says "signald isn't
running". It needs `signal-cli` with an account. The message log, the socket's protocol, what
is left out and how to try it without an account:
[signal-panel/README.md](signal-panel/README.md).

## maccel-panel

Tunes the [maccel](https://github.com/Gnarus-G/maccel) mouse acceleration driver while you
watch the curve change.

<picture><source media="(prefers-color-scheme: dark)" srcset="maccel-panel/docs/screenshots/synchronous-dark.png"><img alt="The panel in Synchronous mode" src="maccel-panel/docs/screenshots/synchronous-light.png"></picture>

- **Mode:** Linear, Natural, Synchronous, or Off.
- **Sliders:** the chosen mode's parameters, then sensitivity, Y/X ratio, mouse DPI and
  rotation. A change applies as you drag; a typed number applies on Enter.
- **Graph:** sensitivity against hand speed, drawn with the driver's own fixed-point
  arithmetic, so it shows what the driver really does.
- **Revert** puts back the values from when the panel opened.

Settings are written through the `maccel` CLI, so they survive a reboot. The other modes, the
driver's quirks and the stub for trying it without the driver:
[maccel-panel/README.md](maccel-panel/README.md).

## about-computer

<picture><source media="(prefers-color-scheme: dark)" srcset="about-computer/docs/screenshots/about-computer-dark.png"><img alt="About this computer: the user, host and system, then a table of hardware" src="about-computer/docs/screenshots/about-computer-light.png"></picture>

Opened by **About this computer** in the bar's ♣ menu, as a popup under it. It shows the user and
host name and the system's name, then what `fastfetch` reports: the machine's model (as "Host"), kernel, uptime, packages,
displays, window manager, CPU, GPU, memory, swap and disks. What fastfetch cannot find on a
machine is left out. The figures are read again each time the window gets the focus back. Escape,
or a click on another window, closes it.

## system-settings

The settings app, opened by **System settings…** in the bar's ♣ menu, or on its Status bar page by **Settings…** in the bar's right-click menu. Unlike the popups it is a
window of its own: it stays open when the focus leaves it, a click on the bar does not close it,
and Escape does nothing. The buttons at its top right are Detach, which makes it a tiled column
at the nearer edge of the workspace, and Close. Starting it again brings the open window forward. `system-settings themes`, `system-settings statusbar` and
`system-settings windows` open it on that page.

| Themes | Status bar |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="system-settings/docs/screenshots/themes-dark.png"><img alt="The Themes page" src="system-settings/docs/screenshots/themes-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="system-settings/docs/screenshots/statusbar-dark.png"><img alt="The Status bar page: a switch for each item" src="system-settings/docs/screenshots/statusbar-light.png"></picture> |
| **Windows** | **A shadow colour's picker** |
| <picture><source media="(prefers-color-scheme: dark)" srcset="system-settings/docs/screenshots/windows-dark.png"><img alt="The Windows page, with nothing changed yet" src="system-settings/docs/screenshots/windows-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="system-settings/docs/screenshots/picker-dark.png"><img alt="The colour picker, with the theme&#x27;s sixteen colours at the top" src="system-settings/docs/screenshots/picker-light.png"></picture> |

- **Themes** is the picker of [theme-panel](#theme-panel), with the same mouse and keys, except
  that Enter and Escape do not close anything, so there is no putting back the previous picks.
  The popup on the bar is still there.
- **Status bar** lists every item of the bar in the bar's order, the left side's first, each
  with a switch that shows or hides it at once (a click on the name does the same). **Drag a
  name** to move its item: past its neighbours, and over the Right side heading to the other
  side. Hidden items can be moved too. The bar follows at every step of the drag, and the list
  follows a drag on the bar (Rearrange) the same way; both go through `layout.json`. The ♣
  button is not in the list. **With the pointer on an item** (its switch or its name) the name
  is lit, and so is that item on the bar, so you can see which one it is; during a drag the
  light stays with the dragged item. That goes to the bar as a message on its socket, not
  through the file.
- **Windows** has its settings on cards, each row a name at the left and its control at the
  right. **Layout** has the space between tiled windows, a switch for a space of the same width
  under the bar, the radius of the windows' corners (8 px by default), and **Smart corners** (swayfx's
  `smart_corner_radius`): on, it squares the corners on a workspace without a gap at the top. It is
  off by default, which is sent at login even if never touched, whatever sway's config says.
  **Pointer** has how long a dragged window rests on a spot before the windows rearrange, whether the gap under the pointer is marked as
  draggable (both are commands of Matt's swayfx fork: `tiling_drag_delay`, `divider_hint`), and
  whether focus follows the pointer. **Effects** has shadows with their size, their
  colour for the focused window and for the others (black at 65 % and 40 %, sent at login even if
  never touched; in the fork only floating windows have shadows), blur
  and its strength, the dimming of unfocused windows, and the length of animations. The picker of
  a shadow colour has the theme's sixteen colours at its top: one picked there is saved as its
  place in the theme and its alpha (`shadow_color base0Dff`), so a new theme brings its own colour
  for that place. Making it see-through keeps the place; any other change makes it a fixed colour.
  While the two shadow colours are equal, sway moves the unfocused windows' one with the focused
  window's; the page goes on showing the old one until the next login, which sends both again.
- The sliders go from 0 to 40 px (space between windows), 0 to 24 px (radius), 200 to 800 ms (drag
  delay, 400 by default), 0 to 60 px (shadow size), 0 to 10 (blur strength), 0 to 50 % (dimming) and
  0 to 500 ms (animations).

  The space between windows is sway's inner gap, which Matt's swayfx fork lets the pointer drag
  to resize; on another sway it cannot be dragged. sway puts that gap at the screen's edges
  too, so the page takes it away again there with an outer gap as wide the other way, on every
  side but, with the space under the bar switched on, the top. Each gap is set for the
  workspaces that are open and for the ones opened later.
  Windows one above the other are sent 3 px less space than windows side by side (no space down at all
  for a setting of 3 px or less), because each window's top 3 px are its border's and empty unless it
  is focused or under the pointer. This takes `gaps inner_vertical`, a command of Matt's swayfx
  fork; a sway without it refuses it and keeps one space for both directions.

  **The windows have one look**, and nothing on the page changes it. Every tiled window, and every
  floating one that sway decorates, has a real border of 3 px on top and none at the sides or the
  bottom, and gives up those 3 px whether they are painted or not, so its size does not change with
  the focus and the mark needs no gap above the window (the empty 3 px are why less space is sent
  down than across). Without it are fullscreen windows, the
  windows inside a tabbed or stacked container, which have their title bar, and floating windows
  that draw their own decorations. The border is painted in the theme's accent on the focused window
  and, at half strength, on the window under the pointer when that is not the focused one; on the
  others it is fully see-through. With rounded corners it thins to nothing round the two top
  corners. For this [themed](#themed) sends at each start `border_sides top`,
  `border_inset disable`, `hide_edge_borders none` (so the windows at the top keep it),
  `border_line none`, `border_line_hover none`, a border of 3 px for new windows, tiled and
  floating, for the open tiled ones and for rustop's own open floating ones, and the colours
  `client.unfocused`, `client.focused_inactive`, `client.focused` and `client.hovered`; the last two
  again when the theme changes. sway sets the five colours of such a line together, so the other
  four go with each as its config has them (`client.hovered` takes those of `client.unfocused`).
  themed writes all four from the colours in sway's main config file at every start, so lines for
  those classes in an included file
  (`sway.d`) lose their effect. A window that floats itself gets the border too; another program's
  floating window that was open before themed ran keeps what it had. An urgent window has the
  config's `client.urgent` colour. `border_sides` and `client.hovered` are commands of Matt's swayfx
  fork: a sway without them refuses them, unseen, shows the focused window a border all round and
  does not mark the window under the pointer.

  Smart corners, Effects, and Pointer but the delay come from one table,
  `rustop_common::sway_settings`: a setting sway takes over IPC is one more row there. Only the
  ones that were changed on the page are saved, in `~/.config/rustop/sway-settings`, and sent;
  for the rest sway's config stands, and the page shows what its main file has: a line in an included file (`sway.d`) works but does not show here. The exceptions are Smart
  corners and the two shadow colours, whose defaults are the page's own (above). On stock swayfx `shadows` and `blur` reach only the focused window, and the fork's own
  commands are refused, unseen.

  **Nothing is written to sway's config.** A change goes to the running sway at once, as sway
  commands, and is saved in `~/.config/rustop/windows`. That file has the space, the space under the bar, the radius and the drag delay, always all four: once one was changed, sway's config no longer decides the others. [themed](#themed) sends the saved
  settings to sway each time it starts, which sway's config has it do at every login. Before anything is saved the page shows the gaps and the drag delay of sway's config, and the default
  radius, which `themed` sends at login whatever that config says; opening the page changes
  nothing.
  `swaymsg reload` puts back the config's radius for every window, its borders' sides and colours,
  and its border's width for windows opened from then on; the `themed` line in [Sway setup](#sway-setup) sets the windows up again. The radius reaches the windows
  that are open too, although swayfx by itself gives a new `corner_radius` only to windows
  opened later: it is set from a workspace that is empty for the length of one message, where
  swayfx resets every window. Nothing shows of that, but a program listening to sway hears a
  workspace come and go and the focus leave and return, at each step of the slider and when
  themed starts. woodhouse's launcher and switcher always have the 3 px accent edge, with the saved radius and shadow; the bar's
  menus have the saved radius and shadow and no border, their top meeting the bar.

## theme-panel

Picks the light scheme, the dark scheme and the mode for all the programs, and turns
[Other apps follow](#other-apps-follow) on and off.

<picture><source media="(prefers-color-scheme: dark)" srcset="theme-panel/docs/screenshots/theme-panel-dark.png"><img alt="The theme picker: a Light, Dark and Auto switch, an Other apps follow box, not ticked, then the list of themes with their colour strips, opened at the theme in use" src="theme-panel/docs/screenshots/theme-panel-light.png"></picture>

*With Atelier Cave as the light pick and Twilight as the dark one. The light picture is in Light
mode: the list has opened at Atelier Cave, which has a dash because it gives only one of the two
picks. The dark picture is in Dark mode, at Twilight, which is dark only and so is ticked.*

At the top is the Light / Dark / Auto switch, and below it **Other apps follow**, with a line for
each part that cannot run on this machine when it is on. The switch is not shown without `themed`,
or with one from before it. Then the themes are listed by name in up to
three groups: **Themes** (those with a light and a dark scheme), **Light** (light only) and
**Dark** (dark only). A group with nothing in it is not shown. The list scrolls, with the wheel
or the keys below, and opens at the theme in use. A theme's strips show the background and eight
hues, the light scheme in the left column and the dark one in the right.

| To | Mouse | Keys |
|---|---|---|
| Move the highlight (changes nothing) | | Up, Down |
| Set both picks from a theme | Click its row | Space |
| Set only the light pick | Click its light strip | L |
| Set only the dark pick | Click its dark strip | D |
| Change the mode | Click a segment of the switch | Left, Right |
| Turn Other apps follow on or off | Click its row | O, or Tab to it and Space or Enter |

**Each strip of a theme can be clicked on its own.** Nothing on screen says so except the
pointer, which turns into a hand over a strip. A theme with one scheme sets that one pick from
anywhere on its row.

The mark beside a theme is a tick when it supplies both picks (or is a single scheme that is
picked), a dash when it supplies one of the two, and empty otherwise. A picked strip is
outlined. Everything applies at once, though a pick the mode is not using shows only when the
mode turns to it. A held Space, L or D acts once.

- Enter closes the popup and keeps the choice (on the Other apps follow row it only turns the
  switch; on a theme reached with Tab, not the arrows, it picks that theme first). So does `theme-panel-toggle`, and clicking elsewhere.
- Escape puts back both picks and the mode found when the popup opened, then closes. It leaves
  Other apps follow as it is.
- The buttons at the top right are Detach and Close. A detached picker is a tiled column; it
  closes from × (or the toggle script) only, not on Enter, Escape or a click elsewhere.

The same picker is the Themes page of [system-settings](#system-settings).

It switches through [themed](#themed). Without it the list still shows, under the line
"themed isn't running", and nothing can be chosen; "themed needs a restart" means that an older
`themed` is still running after an [upgrade](#install). See [Sway setup](#sway-setup) for its key
and window rule.

## themed

It also sets the windows up: started from a sway session, `themed` sends that sway the settings
saved by the Windows page of [system-settings](#system-settings) (space between windows,
corner radius, space under the bar, the drag delay, whichever of the page's other settings were changed there, and the ones with a default of the page's
own even if they were not: corners of 8 px, Smart corners and the shadow colours) and
[the windows' one border](#system-settings), before it does anything else. That happens whether it becomes the daemon or finds one running, and does nothing
when there is no sway. At every scheme change the daemon sends the new accent, and a
shadow colour that comes from the theme, to each
sway whose socket is in `$XDG_RUNTIME_DIR`.

The theme daemon, the one writer of the picks, the mode and the scheme in use. It listens on
`$XDG_RUNTIME_DIR/themed.sock` for four requests: `get` (what is chosen and in use), `choose`
(change the picks, the mode or
Other apps follow), `set` (show one scheme) and `list` (all schemes); the protocol
is in [themed/API.md](themed/API.md). The programs do not talk to it: they watch
`~/.local/state/rustop/theme`, a symlink that `themed` points at the file of the scheme in use, so
they keep their colours when it is down. The picks, the mode and Other apps follow are saved beside
it, in `choice`.

It also switches at sunrise and sunset in auto, makes [other apps follow](#other-apps-follow) when
that is on, and serves the light/dark and accent settings to
[the rest of the desktop](#the-rest-of-the-desktop). If there is no session D-Bus, or another
program has its portal name, it says so in its log and carries on without the portal part.

At startup it points that link at the scheme to use, repairing a missing or unusable choice, then tells
systemd it is ready, which is what lets the bar wait for it. It takes no arguments and has no
config file of its own (it reads the two that [system-settings](#system-settings) saves for the
windows); its log is in `journalctl --user -u themed`.

A second `themed` asks the running one to apply its theme again (`{"choose":{}}`) and exits; if
the running one does not answer, it exits with status 1 and one line in its log. So if you start one
by hand and then start the systemd unit, the unit's instance exits, and systemd retries it every 5
seconds until you stop the one you started.

## rustop-dialog

The dialogs that scripts and other applications ask for, in rustop's look. It stands in for `zenity`,
`qarma` and `kdialog`, with their options, output and exit codes, and answers the desktop portal's
requests for a file chooser, a permission prompt and an "Open with…" list. Its folder is `dialog/`.

| Alert | Checklist |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="dialog/docs/screenshots/alert-dark.png"><img alt="A question with Keep and Delete" src="dialog/docs/screenshots/alert-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="dialog/docs/screenshots/checklist-dark.png"><img alt="A checklist with a filter above it" src="dialog/docs/screenshots/checklist-light.png"></picture> |

**How it is reached.** `rustop-dialog zenity`, `rustop-dialog qarma` or `rustop-dialog kdialog`,
followed by that program's own arguments. Scripts need no change: programs started from the
[statusbar](#statusbar) or [woodhouse](#woodhouse) find shims with the three names first in their
`PATH`, in `~/.local/bin/rustop/`. In the [Rustop session](#the-rustop-session) every program does, a
terminal opened by a sway key binding included. In a plain sway session that takes the
[lines for `~/.profile`](#install); without them the real programs run there. The portal part needs [its own steps](#install).

**What it shows.** Message boxes, text, password and number entry, lists (plain, check, radio, with
pictures), progress, a slider, a calendar, a colour picker, a text or a picture, forms, and the file
picker. Enter presses the outlined button and Escape closes; a click on another window does not.
The notification modes of zenity and kdialog go to the notification daemon.

<picture><source media="(prefers-color-scheme: dark)" srcset="dialog/docs/screenshots/open-dark.png"><img alt="The file picker with a picture selected and its preview at the right" src="dialog/docs/screenshots/open-light.png"></picture>

| In the file picker, to | Do this |
|---|---|
| Filter the folder | Type; Escape clears it |
| Go to a path | Type `/` or `~`, or press Ctrl+L; Tab completes |
| Go back, go up | Alt+Left, Alt+Up |
| Show hidden files | Ctrl+H |
| Bookmark the folder shown | Ctrl+D; right-click a folder in the list to add that one, or a bookmark to remove it |

The bookmarks are GTK's own. One selected picture is previewed at the right. When saving there is a
name field and a **New folder** button, and replacing a file is always asked about.

<picture><source media="(prefers-color-scheme: dark)" srcset="dialog/docs/screenshots/save-dark.png"><img alt="The file picker saving a file" src="dialog/docs/screenshots/save-light.png"></picture>

**What it writes:** the last folder used, in `~/.local/state/rustop-dialog/last-folder`; GTK's
bookmarks file (`~/.config/gtk-3.0/bookmarks`) when you change one; the KDE config file named by
kdialog's `--dontagain`; and a new folder you ask for.

**Handed to the real program**, if it is installed: qarma's `--font-selection` and `--dzen`, kdialog's
`--geticon`, and every call when no window can be opened.

**Limits.** Qt and KDE applications with `QT_QPA_PLATFORMTHEME=kde` keep KDE's file dialog. A dialog is
centred on the screen, not tied to the window that asked. Extra options an application adds to the
portal's dialogs are not shown. Not tried yet: the real portal in front of it, Chromium and
Firefox, and Steam, spotify-launcher, umu-launcher, protontricks and winetricks with the shims.

All the limits, what else is not verified, and the comparison with the real zenity and kdialog:
[dialog/README.md](dialog/README.md).

## file-preview

<picture><source media="(prefers-color-scheme: dark)" srcset="file-preview/docs/screenshots/file-preview-dark.png"><img alt="File preview: a picture, the previous and next buttons each side, and the folder&#x27;s thumbnails under it" src="file-preview/docs/screenshots/file-preview-light.png"></picture>

An image viewer in the manner of macOS Preview: one picture large, and the other pictures of its
folder to move through. It is an app, not a popup: the launcher lists it as **File preview**, its
window tiles like any other and stays open when the focus leaves it, and Escape never closes it.
The × at its top right does.

```sh
file-preview photo.jpg      # that picture, among the others of its folder
file-preview ~/Pictures     # the folder's first picture
file-preview                # nothing open, which is how the launcher starts it
```

Starting it again with a path shows that picture in the open window and brings the window
forward. From the launcher it opens empty, with an **Open a folder…** button. Only the first path is used if there are several. A folder without pictures empties the window, which then says so.

**Opening a folder.** Ctrl+O, or that button, asks the desktop's file chooser (the XDG portal's:
[rustop-dialog](#rustop-dialog)'s once its [portal steps](#install) are done) for a folder, starting at the folder of
the picture shown, and opens its first picture. Cancel changes nothing. If the portal cannot be
reached, the reason is shown: in place of the line under the picture until you move on, or in the
empty window.

- **What it reads.** png, jpg, webp, gif (its first frame) and svg. A file that is missing,
  damaged or not a picture is still shown in its place among the folder's pictures, with the
  reason where the picture would be.
- **Order.** As in a file manager: capitals count for nothing and a number counts as a number
  (`img2` before `img10`). Hidden files are left out. The folder is read when a path is opened,
  not watched.
- **The picture** is fitted to the window and centred, and never shown larger than it is unless
  you zoom in. The line under it has its name, its place in the folder, its size in pixels and
  the zoom.
- **Previous and next.** The buttons at the left and right edges, or the arrow keys. At the
  first picture there is no previous button and at the last no next one; nothing wraps around.
- **Thumbnails.** The strip at the bottom has the picture shown in the middle, outlined, the
  ones before it to its left and the ones after it to its right, as many as fit. A click on one
  goes to it.

| Key or pointer | What it does |
|---|---|
| ← → | The previous or next picture |
| Ctrl+O | Choose a folder to open |
| + or =, with or without Ctrl | Zoom in a step (a quarter more), stopping at 100 % on the way; at most 800 % |
| −, with or without Ctrl | Zoom out a step; at the fitting size it is fitted again |
| 0, Ctrl+0, Escape | Back to fitted |
| Ctrl and the wheel | Zoom around the pointer |
| Drag with the left button; the wheel or the touchpad | Move a picture that is larger than its space. It cannot be moved out of view |

Moving to another picture shows it fitted again.

**Memory.** Only the picture shown is kept in full, at up to 32 megapixels (128 MiB of pixels,
about 170 MiB of GPU memory with its mipmaps): a 24-megapixel photo zooms to its own pixels, and
a larger picture is loaded scaled down to 32 megapixels. Up to 64 thumbnails each side of it
are kept, 8 MiB in all. The rest is freed as you move on. Files over 64 MiB, or that would take
more than 256 MiB decoded, are refused with a message. An svg is drawn once, into a square of
2048 px, so it blurs when zoomed past that.

## file-explorer

<picture><source media="(prefers-color-scheme: dark)" srcset="file-explorer/docs/screenshots/list-dark.png"><img alt="Files: a folder as a list, the sidebar at the left, and the preview of the selected picture at the right" src="file-explorer/docs/screenshots/list-light.png"></picture>

The file manager, which the launcher calls **Files**. It is an app like file-preview: it tiles, stays open when the focus
leaves it, and Escape goes back a step but never closes it.

```sh
file-explorer                     # Home
file-explorer ~/Downloads /tmp    # each folder in a tab
file-explorer notes.txt           # its folder, with it selected
```

Super+Shift+F opens it, and so does "Show in folder" of other programs. A later launch adds tabs to the open window and
brings that forward; Ctrl+N opens another window.

- **Views.** Icons with thumbnails, a list whose columns you choose, and columns side by side. The preview pane (F11) and
  Quick Look (Space) show a file without opening it. Names in any script are drawn, with the system's fonts.
- **Menus.** A right click anywhere in a row of the list is the item's. The folder's own menu (New folder, Paste, Sort
  by, Open terminal here…) is under the last row, on the last part of the location, and in **⋯**. A tab's has Close,
  Close others and Duplicate. The toolbar has a button for New folder.
- **Finding.** Type a name's first letters to go to it, Ctrl+I to filter the folder, Ctrl+F to search it and those in it, in
  the files' text too if `rg` is installed. Recent lists the files used last.
- **Opening.** A file opens with its type's default application. **Open with ▸** has the others, and Properties changes the
  default.
- **Copying and moving** go on beside the window, with progress, Pause and Cancel. A name that is taken is asked about:
  Replace, Skip, Keep both, or Merge for folders. Nothing half copied is left under its name, and a link never
  replaces what it leads to. In a question Tab reaches the button that gives up first.
- **Undo** (Ctrl+Z) takes back copying, moving, renaming and trashing, but not Delete, Empty Trash, extracting, or a file that
  Replace overwrote.
- **Drag and drop**, cut, copy and paste work with other programs.
- **The sidebar** has your folders, the Trash, GTK's bookmarks, which [rustop-dialog](#rustop-dialog)'s file picker shows
  too, and the volumes: a click mounts one, ⏏ lets go of it.

<picture><source media="(prefers-color-scheme: dark)" srcset="file-explorer/docs/screenshots/split-dark.png"><img alt="Files: two folders side by side, and under them a copy with its progress, Pause and Cancel" src="file-explorer/docs/screenshots/split-light.png"></picture>

| Key | What it does |
|---|---|
| Alt+← → ↑, Backspace | Back, forward, the folder above, back |
| Ctrl+1, 2, 3 | Icons, list, columns |
| Ctrl+L, or type `/` or `~` | Type a path; Tab completes, ↓ and ↑ go through what it found |
| Ctrl+T, Ctrl+W, F3 | New tab, close it, split view |
| Ctrl+H, F9, F11 | Hidden files, the sidebar, the preview pane |
| F2 | Rename; several at once with a rule |
| Ctrl+Shift+N, Ctrl+Shift+D | New folder, duplicate |
| Delete, Shift+Delete | To the Trash; for good, after a question |
| Alt+Enter, Shift+F4, Ctrl+, | Properties, a terminal here, settings |

**What it writes:** its settings in `~/.config/file-explorer/`, how the window was left in `~/.local/state/file-explorer/`,
GTK's bookmarks file when you change one, the shared thumbnail cache, and the Trash.

**Folders open in it** in the Rustop session only: `make install` writes `~/.config/rustop-mimeapps.list` for that, or
prints the line to add if the file is there. For every session:
`xdg-mime default me.olenik.file-explorer.desktop inode/directory`. To remove it again, do what
[its manual says](file-explorer/README.md#what-is-yours-to-do): without that "Show in folder" stops working everywhere.

**Limits.** No servers of its own (what is mounted is browsed), no looking into archives, no index or tags. Not tried
yet: the real portals, real volumes through polkit, and drag and drop with other real programs.

Every key, the rules of each operation, all the limits and what is still to be tried:
[file-explorer/README.md](file-explorer/README.md).

## Built for one machine

These were written for one desktop, and some of that is still in the code. To use them
elsewhere, expect to change:

- **Paths.** The bar runs `/home/matt/.local/bin/<name>-toggle`, and `woodhouse`, `system-settings` and
  `rustop-new-workspace` in the same folder (`statusbar/src/actions.rs`), and
  `wm/rustop.desktop` and `wm/sway/config` name the same folder. The
  D-Bus service files of notifications, rustop-dialog and file-explorer name the same home folder, and so do
  `file-preview/file-preview.desktop` and `file-explorer/file-explorer.desktop`.
- **Screen.** The `for_window` positions are for one 5120×1440 output.
- **Network devices.** The bar reads Wi-Fi from `wlan0` and the cable from `enp4s0`
  (`statusbar/src/net.rs`).
- **Calendar.** fantical's folder and vdirsyncer pair are named for Fastmail.
- **Units.** weather is °F, mph and inches.
- **Fonts.** MesloLGM Nerd Font, and Noto Sans for fantical, are read from fixed paths under `/usr/share/fonts/`.

## Development

- **Layout.** One folder per product: `src/`, `scripts/` (the toggle and detach scripts),
  `docs/screenshots/`, and often `docs/superpowers/` with the design notes and plans it was
  built from. Thirteen products have a README of their own with more detail than this manual.
  `rustop-common/` is the library they all depend on by path.
- **Shared code lives in `rustop-common`, not in copies.** Besides the colour themes it holds
  the single-instance lock (`single_instance`), closing a popup when it loses focus (`Focus`),
  the XDG folders and `write_atomic` (`dirs`), the Close, Detach, Back and on/off buttons
  (`chrome`), a command runner with a time limit (`run`), Bluetooth state (`bt`), sway IPC
  (`sway`), the session and power commands (`power`), the window settings (`windows`,
  `sway_settings`) and the environment that lets a started program find the dialog shims
  (`launch_env`), the natural order of names (`natural`), the names of users (`users`) and reading and
  writing another program's pipe with a limit (`pipe`). Five parts are Cargo features, so only the programs that need them build their
  dependencies: `bar` (the bar's layout file and socket messages), `icons` (app-icon lookup, SVG and PNG loading),
  `dialogs` (what dialogs are drawn with: markup text, alert icons and buttons, the list, the month
  grid, the progress bar, pictures and the file picker), `portal` (requests to the desktop's portal, and its
  folder chooser) and `layer` (pointer input,
  dma-buf capture support and a test helper for the layer-shell programs). Before writing a
  helper in a widget, look there; when a second widget needs one, move it there.
- **One toggle script, one detach script.** `rustop-common/scripts/rustop-toggle` and
  `rustop-detach` read the popup's name from the name they are run as. The toggle starts the
  program with `--popup`, for programs that are also apps; only the [template](rustop-skill/assets/main.rs) reads it so far. A project's
  `scripts/<name>-toggle` and `scripts/<name>-detach` are links to them, installed under the
  project's own names. `activity-monitor-toggle` and `notifications-toggle` are their own
  scripts.
- **Never test on the live session.** Anything that opens windows, clicks or places popups
  runs on an off-screen sway: `statusbar/scripts/headless start`, then
  `eval "$(statusbar/scripts/headless env)"`. [statusbar/AGENTS.md](statusbar/AGENTS.md) has
  the rules, including the private D-Bus the bar and the notification daemon need.
- **Stand-ins.** `blueferry-panel/scripts/fake-daemon`, `signal-panel/scripts/fake-signal-cli`,
  `brightness-panel/dev/stubs` with `examples/fake_sunsetr`, and `maccel-panel/dev/stubs` let
  those panels run without a phone, a Signal account, a DDC monitor or the driver.
- **A new program.** `rustop-skill/SKILL.md` (the Claude skill `rustop`: link the folder as
  `~/.claude/skills/rustop`) describes the conventions for popups and for apps with a window of
  their own, how a program takes its colours and what `themed` does for it, and the swayfx fork
  the desktop runs under. `rustop-skill/assets/`
  holds the templates (`Cargo.toml`, `Makefile`, `main.rs`, `ui.rs`, `app.desktop`) of a program
  with one view and two ways to open: its toggle script starts it with `--popup`, as the popup
  under the bar (app id `me.olenik.<name>`), and a plain launch is an app in a window like any
  other (`me.olenik.app.<name>`), with a `.desktop` entry for the launcher if it stands on its
  own. Colours and shared helpers come from `rustop-common`; a program defines no colour and
  copies no helper. Its `Makefile` is what makes the root `make build`, `make test` and
  `make install` pick it up. Add its folder to `members` in the root `Cargo.toml`.
