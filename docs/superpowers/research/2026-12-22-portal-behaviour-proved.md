# Task 1 report: portal behaviour proved on a private stack

Status: DONE. The fall-through holds, so the design stands. Five details in the spec need adjusting (section 4).
Versions: xdg-desktop-portal 1.22.2-1.1, xdg-desktop-portal-gtk 1.15.3-2.1. Nothing written to the repository; no commits.

## 1. What to install

`rustop.portal` goes in `$XDG_DATA_HOME/xdg-desktop-portal/portals/`, i.e. `~/.local/share/xdg-desktop-portal/portals/rustop.portal`. No root needed.
The basename (`rustop`) is the name used in the config. Exact contents that worked:

```ini
[portal]
DBusName=org.freedesktop.impl.portal.desktop.rustop
Interfaces=org.freedesktop.impl.portal.Settings
```

`~/.config/xdg-desktop-portal/sway-portals.conf`, exact contents that worked:

```ini
[preferred]
# Use xdg-desktop-portal-gtk for every portal interface...
default=gtk
# ... except for the ScreenCast and Screenshot
org.freedesktop.impl.portal.ScreenCast=wlr
org.freedesktop.impl.portal.Screenshot=wlr
# ... and rustop first for Settings (gtk answers what rustop refuses)
org.freedesktop.impl.portal.Settings=rustop;gtk
```

A two-line file also worked, with identical backend choices for every interface (check B):

```ini
[preferred]
org.freedesktop.impl.portal.Settings=rustop;gtk
```

Restart: only `xdg-desktop-portal`. Neither file is noticed while it runs (check A: still `0` three seconds after adding them). The gtk backend was not restarted.

`XDG_DESKTOP_PORTAL_DIR` was not needed and not run. By source, when it is set all other directories are ignored, for `.portal` files and config alike, so it is a poor fallback.

Source agrees with observation: `src/xdp-portal-config.c`, `load_installed_portals()` searches `$XDG_DATA_HOME/xdg-desktop-portal/portals`, then each `$XDG_DATA_DIRS/xdg-desktop-portal/portals`, then the build-time datadir. A name already found is not replaced.

## 2. What the backend must provide

| Item | Value |
|---|---|
| Name | `org.freedesktop.impl.portal.desktop.rustop` |
| Object path | `/org/freedesktop/portal/desktop` |
| Interface | `org.freedesktop.impl.portal.Settings` |
| `Read` | in `ss` (namespace, key), out `v`; D-Bus error for anything not served |
| `ReadAll` | in `as`, out `a{sa{sv}}`; empty map when nothing matches |
| Signal `SettingChanged` | `ssv` (namespace, key, value) |
| Property `version` | `u`, `2`, read-only |

- The stand-in's refusal was `org.freedesktop.portal.Error.NotFound`. By source, any error falls through.
- `Read` returns one variant (`v u 2`). The portal's deprecated `Read` adds the second layer (`v v u 2`) itself; the backend must not.
- The portal reads properties when it creates its proxy (`get … version` in the stand-in's log). Export the object before requesting the name.
- The portal passes namespace patterns through unexpanded, so the backend must match them itself. Exercised: empty list, exact name, `org.freedesktop.*`, a non-matching name. `""` was covered only by the stand-in's own assert, not through the portal.

## 3. Results

| Question | Result |
|---|---|
| `ReadOne` color-scheme / accent-color | `u 2` / `(ddd) 0.2 0.4 0.6` |
| Fall-through for `ReadOne` and `Read` | Holds: `font-name`, `cursor-theme`, `contrast` still come from gtk |
| `ReadAll` merge | Holds, key by key: `contrast` from gtk beside both rustop keys; rustop wins on `color-scheme` |
| `SettingChanged` | Re-emitted on `org.freedesktop.portal.Settings`, under 3 ms later |
| Listed but not running (stopped later, or absent at portal start) | Falls through to gtk at once, 4-6 ms. `accent-color` becomes "not found". `ReadAll` logs one warning per call |
| Backend starts or restarts later | Used immediately, signals included; no portal restart |
| Backend owns the name but does not answer | `ReadOne` took 25.1 s, then fell through. A portal restart took 25.1 s to own its name |
| Second backend emits a contradicting `SettingChanged` | Re-emitted unfiltered: apps hear `2` while `ReadOne` says `1` |

So stopping `themed` leaves the desktop on GNOME's setting, which the design keeps in step; only the accent colour is lost. The absent case was measured under dbus-daemon with no service files. The live bus is dbus-broker; there is likewise no activation file for this name, so the same is expected but was not run.

## 4. What did not match the spec

1. "`sway-portals.conf` replaces the system file and so repeats its lines": not in 1.22.2. Config files are consulted in order and an interface missing from one is looked up in the next. Repeating the lines is harmless; the two-line file also keeps up with later changes to the system file. Older portal versions were not checked.
2. "The portal connects to `themed` only when asked for settings": it also reads its properties when the portal starts. If `themed` holds the name but is not serving, portal start-up blocks for 25 s. Task 5 must never hold the name without answering, and must not hold a lock across a slow operation in `Read`, `ReadAll` or the property getter. By source, settings calls to backends are synchronous.
3. "`SettingChanged` for each key whose value changed" is not enough at start. The portal announces nothing when a backend appears or goes, so an app that asked while `themed` was down keeps the old value. `themed` should emit both keys once after acquiring the name.
4. The gtk backend's `SettingChanged` for `color-scheme` also reaches apps. When `themed` runs `gsettings set`, expect a second signal; it is harmless while the values agree. If another program changes GNOME's setting, apps hear that value though the portal still answers `themed`'s. Shown with a stand-in under gtk's name, since no `gsettings set` was allowed.
5. The gtk backend serves no `org.freedesktop.appearance accent-color` with default settings, so without `themed` it is "not found", not a default colour.

## 5. The setup, for Task 7

Scripts, all in `/tmp/claude-1000/s/573654115157/scratchpad/portal/`:

- `common.sh`: addresses, the cleared environment, start/stop helpers
- `up.sh`: bus, off-screen sway, gtk backend, portal. `down.sh`: stops all of it
- `standin.py`: the stand-in backend (PyGObject/Gio; `dbus` is installed too, `dbus_next` is not). SIGUSR1 flips `color-scheme` and emits
- `reads.sh`: Steps 1, 3, 4. `restart-portal.sh`: restarts the private portal. `extra.sh`, `f2.sh`: checks A-F
- `src/`: `settings.c`, `xdp-portal-config.c`, `xdp-main.c` from tag 1.22.2. `logs/`: raw outputs

To repeat: `bash up.sh`, start the stand-in with common.sh's `start standin /usr/bin/python3 -I $S/standin.py $BUS`, `bash restart-portal.sh`, `bash reads.sh`, `bash extra.sh`, `bash f2.sh`, `bash down.sh`. Use bash: zsh does not split `$P`.

Notes:
- The portal starts without a document portal, permission store, PipeWire or system bus. It logs warnings for the document mount, RealtimeKit and PipeWire; none affected Settings. The gtk backend logs a missing accessibility bus and one failed connection.
- `DBUS_SYSTEM_BUS_ADDRESS` was set to `unix:path=/nonexistent` so nothing reached the real system bus.
- `XDG_DATA_DIRS` was `/usr/local/share:/usr/share`, the standard default, not Matt's session value, which also has two flatpak directories first.
- `scripts/headless start` ran with the real `HOME`, because it reads the live sway config, but with the private bus. Every portal process had scratch `HOME`.

The live portal's relevant environment (read from `/proc`, read-only):

```
HOME=/home/matt
XDG_DATA_DIRS=/home/matt/.local/share/flatpak/exports/share:/var/lib/flatpak/exports/share:/usr/local/share/:/usr/share/
XDG_CURRENT_DESKTOP=sway
```

## 6. Commands and outputs

`q` in the scripts prints a shortened command; the full form is `busctl --address=unix:path=/tmp/claude-1000/s/573654115157/scratchpad/portal/bus --timeout=60 call org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.Settings <method> <signature> <args>`. Long `ReadAll` replies are cut, followed by the matching keys.

### Step 1, gtk only

```
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance accent-color
Call failed: Requested setting not found
  (rc=1, 4 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance contrast
v u 0
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.gnome.desktop.interface font-name
v s "Adwaita Sans 11"
  (rc=0, 2 ms)
$ busctl call … Settings ReadOne ss org.gnome.desktop.interface cursor-theme
v s "Adwaita"
  (rc=0, 3 ms)
$ busctl call … Settings Read ss org.freedesktop.appearance color-scheme
v v u 0
  (rc=0, 3 ms)
$ busctl call … Settings Read ss org.gnome.desktop.interface font-name
v v s "Adwaita Sans 11"
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance no-such-key
Call failed: Requested setting not found
  (rc=1, 3 ms)
$ busctl call … Settings ReadAll as 0
a{sa{sv}} 12 "org.gnome.fontconfig" 1 "serial" i 0 "org.gnome.desktop.privacy" 16 "disable-microphone" b false "disable-camera" b false "old-files-age" u 30 "remember-recent-files" b true "disable-sound-output" b false "send-software-usage-stats" b false "report-technical-problems" b false "remove-old-trash-files" b false "remove-old-temp-files" b false "privacy-screen" b false "usb-protection" b 
true "usb-protection-level" s "lockscreen" "remember-app-usage" b true "show-full-name-in-top-bar" b true "hide-identity" b false "recent-files-max-age" i -1 "org.gnome.desktop.a11y.interface" 4 "keyboard-focus-visible-timeout" i -1 "reduced-motion" s "no-preference" "show-status-shapes" b false "high-contrast" b false "org.gnome.desktop.a11y" 2 "always-show-universal-access-status" b false "alway
s-show-text-caret" b false "org.gnome.desktop.interface" 4
"org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0 "org.gnome.desktop.input-sources" 7 "sources" a(ss) 0 "mru-sources" a(ss) 0 "show-all-sources" b false "cu
"font-name" s "Adwaita Sans 11"
$ busctl call … Settings ReadAll as 1 org.freedesktop.appearance
a{sa{sv}} 1 "org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0
  (rc=0, 3 ms)

"org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0
$ busctl call … Settings ReadAll as 1 org.freedesktop.*
a{sa{sv}} 1 "org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0
  (rc=0, 4 ms)

"org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0
$ busctl call … Settings ReadAll as 1 org.gnome.desktop.interface
a{sa{sv}} 1 "org.gnome.desktop.interface" 45 "toolkit-accessibility" b false "gtk-color-palette" s "black:white:gray50:red:purple:blue:light blue:green:yellow:orange:lavender:brown:goldenrod4:dodger blue:pink:light green:gray10:gray30:gray75:gray90" "can-change-accels" b false "document-font-name" s "Adwaita Sans 12" "enable-animations" b true "cursor-blink" b true "clock-show-weekday" b false "ic
on-theme" s "Adwaita" "gtk-im-preedit-style" s "callback" "scaling-factor" u 0 "menus-have-tearoff" b false "cursor-size" i 24 "clock-show-seconds" b false "gtk-im-module" s "" "gtk-timeout-initial" i 200 "accent-color" s "blue" "gtk-theme" s "Adwaita" "gtk-color-scheme" s "" "clock-show-date" b true "cursor-blink-time" i 1200 "toolbar-icons-size" s "large" "font-antialiasing" s "grayscale" "toolb
ar-style" s "both-horiz" "enab
"font-name" s "Adwaita Sans 11"
```

### Steps 3 and 4, with the stand-in

```
starting portal on unix:path=/tmp/claude-1000/s/573654115157/scratchpad/portal/bus
portal up after 59 ms
XDP: load portals from /tmp/claude-1000/s/573654115157/scratchpad/portal/data/xdg-desktop-portal/portals
XDP: loading /tmp/claude-1000/s/573654115157/scratchpad/portal/data/xdg-desktop-portal/portals/rustop.portal
XDP: portal implementation supports org.freedesktop.impl.portal.Settings
XDP: load portals from /usr/local/share/xdg-desktop-portal/portals
XDP: load portals from /usr/share/xdg-desktop-portal/portals
XDP: portal implementation supports org.freedesktop.impl.portal.Settings
XDP: portal implementation supports org.freedesktop.impl.portal.Settings
XDP: portal implementation supports org.freedesktop.impl.portal.Settings
XDP: portal implementation supports org.freedesktop.impl.portal.Settings
XDP: load portals from /usr/share/xdg-desktop-portal/portals
XDP: Preferred portals for interface 'org.freedesktop.impl.portal.Settings': rustop, gtk
(/usr/lib/xdg-desktop-portal:525643): xdg-desktop-portal-WARNING **: 17:32:08.214: Document portal fuse mount point unknown: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Documents was not provided by any .service files
(/usr/lib/xdg-desktop-portal:525643): xdg-desktop-portal-WARNING **: 17:32:08.221: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Found 'rustop;gtk' in configuration for org.freedesktop.impl.portal.Settings
XDP: Using rustop.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Providing portal org.freedesktop.portal.Settings
(/usr/lib/xdg-desktop-portal:525643): xdg-desktop-portal-WARNING **: 17:32:08.225: Failed to connect to PipeWire: Couldn't connect to PipeWire
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 2
  (rc=0, 5 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance accent-color
v (ddd) 0.2 0.4 0.6
  (rc=0, 3 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance contrast
v u 0
  (rc=0, 3 ms)
$ busctl call … Settings ReadOne ss org.gnome.desktop.interface font-name
v s "Adwaita Sans 11"
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.gnome.desktop.interface cursor-theme
v s "Adwaita"
  (rc=0, 3 ms)
$ busctl call … Settings Read ss org.freedesktop.appearance color-scheme
v v u 2
  (rc=0, 2 ms)
$ busctl call … Settings Read ss org.gnome.desktop.interface font-name
v v s "Adwaita Sans 11"
  (rc=0, 3 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance no-such-key
Call failed: Requested setting not found
  (rc=1, 3 ms)
$ busctl call … Settings ReadAll as 0
a{sa{sv}} 12 "org.gnome.fontconfig" 1 "serial" i 0 "org.gnome.desktop.privacy" 16 "disable-microphone" b false "disable-camera" b false "old-files-age" u 30 "remember-recent-files" b true "disable-sound-output" b false "send-software-usage-stats" b false "report-technical-problems" b false "remove-old-trash-files" b false "remove-old-temp-files" b false "privacy-screen" b false "usb-protection" b 
true "usb-protection-level" s "lockscreen" "remember-app-usage" b true "show-full-name-in-top-bar" b true "hide-identity" b false "recent-files-max-age" i -1 "org.gnome.desktop.a11y.interface" 4 "keyboard-focus-visible-timeout" i -1 "reduced-motion" s "no-preference" "show-status-shapes" b false "high-contrast" b false "org.gnome.desktop.a11y" 2 "always-show-universal-access-status" b false "alway
s-show-text-caret" b false "org.gnome.desktop.interface" 4
"org.freedesktop.appearance" 3 "contrast" u 0 "color-scheme" u 2 "accent-color" (ddd) 0.2 0.4 0.6 "org.gnome.desktop.input-sources" 7 "sources" a(ss) 0 "mru-sources" a(ss)
"font-name" s "Adwaita Sans 11"
$ busctl call … Settings ReadAll as 1 org.freedesktop.appearance
a{sa{sv}} 1 "org.freedesktop.appearance" 3 "contrast" u 0 "color-scheme" u 2 "accent-color" (ddd) 0.2 0.4 0.6
  (rc=0, 4 ms)

"org.freedesktop.appearance" 3 "contrast" u 0 "color-scheme" u 2 "accent-color" (ddd) 0.2 0.4 0.6
$ busctl call … Settings ReadAll as 1 org.freedesktop.*
a{sa{sv}} 1 "org.freedesktop.appearance" 3 "contrast" u 0 "color-scheme" u 2 "accent-color" (ddd) 0.2 0.4 0.6
  (rc=0, 4 ms)

"org.freedesktop.appearance" 3 "contrast" u 0 "color-scheme" u 2 "accent-color" (ddd) 0.2 0.4 0.6
$ busctl call … Settings ReadAll as 1 org.gnome.desktop.interface
a{sa{sv}} 1 "org.gnome.desktop.interface" 45 "toolkit-accessibility" b false "gtk-color-palette" s "black:white:gray50:red:purple:blue:light blue:green:yellow:orange:lavender:brown:goldenrod4:dodger blue:pink:light green:gray10:gray30:gray75:gray90" "can-change-accels" b false "document-font-name" s "Adwaita Sans 12" "enable-animations" b true "cursor-blink" b true "clock-show-weekday" b false "ic
on-theme" s "Adwaita" "gtk-im-preedit-style" s "callback" "scaling-factor" u 0 "menus-have-tearoff" b false "cursor-size" i 24 "clock-show-seconds" b false "gtk-im-module" s "" "gtk-timeout-initial" i 200 "accent-color" s "blue" "gtk-theme" s "Adwaita" "gtk-color-scheme" s "" "clock-show-date" b true "cursor-blink-time" i 1200 "toolbar-icons-size" s "large" "font-antialiasing" s "grayscale" "toolb
ar-style" s "both-horiz" "enab
"font-name" s "Adwaita Sans 11"
```

### Checks A-F (C is Step 4 signal; D and E are the not-running checks)

```
##### A. pick-up needs a restart
portal up after 59 ms
(/usr/lib/xdg-desktop-portal:526149): xdg-desktop-portal-WARNING **: 17:32:28.633: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
(/usr/lib/xdg-desktop-portal:526149): xdg-desktop-portal-WARNING **: 17:32:28.637: Failed to connect to PipeWire: Couldn't connect to PipeWire
[no files]
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 4 ms)
[files added, 3 s later, no restart]
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 3 ms)
portal up after 60 ms
(/usr/lib/xdg-desktop-portal:526281): xdg-desktop-portal-WARNING **: 17:32:31.771: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Using rustop.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
(/usr/lib/xdg-desktop-portal:526281): xdg-desktop-portal-WARNING **: 17:32:31.775: Failed to connect to PipeWire: Couldn't connect to PipeWire
[portal alone restarted; gtk backend pid 525142 untouched]
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 2
  (rc=0, 4 ms)
##### B. a config with only the Settings line
portal up after 60 ms
(/usr/lib/xdg-desktop-portal:526315): xdg-desktop-portal-WARNING **: 17:32:31.899: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Using rustop.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
(/usr/lib/xdg-desktop-portal:526315): xdg-desktop-portal-WARNING **: 17:32:31.903: Failed to connect to PipeWire: Couldn't connect to PipeWire
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 2
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.gnome.desktop.interface font-name
v s "Adwaita Sans 11"
  (rc=0, 3 ms)
portal up after 59 ms
(/usr/lib/xdg-desktop-portal:526353): xdg-desktop-portal-WARNING **: 17:32:32.036: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Using rustop.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
(/usr/lib/xdg-desktop-portal:526353): xdg-desktop-portal-WARNING **: 17:32:32.040: Failed to connect to PipeWire: Couldn't connect to PipeWire
diff of backend choices, full vs minimal:
identical
##### C. SettingChanged
--- monitor sig1
signal time=1797989552.586869 sender=:1.22 -> destination=(null destination) serial=22 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.impl.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
signal time=1797989552.587066 sender=:1.55 -> destination=(null destination) serial=107 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
--- owners:
s ":1.55"
s ":1.22"
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 1
  (rc=0, 9 ms)
##### D1. backend stopped while the portal runs
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 4 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance accent-color
Call failed: Requested setting not found
  (rc=1, 4 ms)
$ busctl call … Settings ReadOne ss org.gnome.desktop.interface font-name
v s "Adwaita Sans 11"
  (rc=0, 4 ms)
$ busctl call … Settings ReadAll as 1 org.freedesktop.appearance
a{sa{sv}} 1 "org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0
  (rc=0, 4 ms)
##### D2. backend back, portal not restarted
starting standin on unix:path=/tmp/claude-1000/s/573654115157/scratchpad/portal/bus
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 2
  (rc=0, 5 ms)
--- monitor sig2
signal time=1797989553.816611 sender=:1.68 -> destination=(null destination) serial=5 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.impl.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
signal time=1797989553.817194 sender=:1.55 -> destination=(null destination) serial=135 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
--- owners:
s ":1.55"
s ":1.68"
##### D3. portal started while the backend is absent
portal up after 65 ms
(/usr/lib/xdg-desktop-portal:526722): xdg-desktop-portal-WARNING **: 17:32:34.461: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Using rustop.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
(/usr/lib/xdg-desktop-portal:526722): xdg-desktop-portal-WARNING **: 17:32:34.469: Failed to connect to PipeWire: Couldn't connect to PipeWire
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 6 ms)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance accent-color
Call failed: Requested setting not found
  (rc=1, 4 ms)
$ busctl call … Settings ReadAll as 1 org.freedesktop.appearance
a{sa{sv}} 1 "org.freedesktop.appearance" 2 "contrast" u 0 "color-scheme" u 0
  (rc=0, 5 ms)
XDP: Failed to Read() from Settings implementation: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.impl.portal.desktop.rustop was not provided by any .service files
XDP: Failed to Read() from Settings implementation: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.impl.portal.desktop.rustop was not provided by any .service files
XDP: Failed to Read() from Settings implementation: GDBus.Error:org.freedesktop.portal.Error.NotFound: Requested setting not found
(/usr/lib/xdg-desktop-portal:526722): xdg-desktop-portal-WARNING **: 17:32:34.527: Failed to ReadAll() from Settings implementation: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.impl.portal.desktop.rustop was not provided by any .service files
##### D4. then the backend starts
starting standin on unix:path=/tmp/claude-1000/s/573654115157/scratchpad/portal/bus
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 2
  (rc=0, 4 ms)
--- monitor sig3
signal time=1797989555.162532 sender=:1.82 -> destination=(null destination) serial=5 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.impl.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
signal time=1797989555.164838 sender=:1.75 -> destination=(null destination) serial=122 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
--- owners:
s ":1.75"
s ":1.82"
##### E1. backend owns its name but does not answer (SIGSTOP)
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 0
  (rc=0, 25116 ms)
##### E2. portal restarted while the backend is hung
portal up after 25101 ms
(/usr/lib/xdg-desktop-portal:527945): xdg-desktop-portal-WARNING **: 17:33:00.888: Failed to create RealtimeKit proxy: Could not connect: No such file or directory
XDP: Using rustop.portal for org.freedesktop.impl.portal.Settings (config)
XDP: Using gtk.portal for org.freedesktop.impl.portal.Settings (config)
(/usr/lib/xdg-desktop-portal:527945): xdg-desktop-portal-WARNING **: 17:33:25.918: Failed to connect to PipeWire: Couldn't connect to PipeWire
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 1
  (rc=0, 4 ms)
##### F. a contradicting SettingChanged from the second backend (stand-in under gtk's name)
starting gtk on unix:path=/tmp/claude-1000/s/573654115157/scratchpad/portal/bus
[before]
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 1
  (rc=0, 4 ms)
--- monitor sig4
signal time=1797989606.659663 sender=:1.520 -> destination=(null destination) serial=14 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.impl.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
signal time=1797989606.659785 sender=:1.90 -> destination=(null destination) serial=126 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 1
--- owners:
s ":1.90"
s ":1.82"
[after]
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 1
  (rc=0, 5 ms)
##### F2. second backend emits 2 while rustop says 1
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 1
  (rc=0, 3 ms)
signal time=1797989621.195398 sender=:1.520 -> destination=(null destination) serial=15 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.impl.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 2
signal time=1797989621.195553 sender=:1.90 -> destination=(null destination) serial=133 path=/org/freedesktop/portal/desktop; interface=org.freedesktop.portal.Settings; member=SettingChanged
   string "org.freedesktop.appearance"
   string "color-scheme"
   variant       uint32 2
$ busctl call … Settings ReadOne ss org.freedesktop.appearance color-scheme
v u 1
  (rc=0, 3 ms)
```

Two of my own attempts were invalid and are superseded: a first "not restarted" read failed on zsh quoting (redone as A), and F emitted a value equal to rustop's (redone as F2).

## 7. Processes

Started (name pid):

```
bus 525080
sway 525091
gtk 525142
portal 525158
standin 525613
portal 525643
portal 526149
portal 526281
portal 526315
portal 526353
monitor 526377
standin 526605
monitor 526623
portal 526722
standin 526749
monitor 526765
portal 527945
gtk 529899
monitor 529926
```

Plus one `dbus-monitor` in `f2.sh`, ended by its 2 s timeout. After `down.sh`:

```
--- recorded pids still alive with our command:
--- pgrep:
1104 /usr/bin/sway -c /run/user/1000/sway-vnc.conf
1388 sway
1513 /usr/lib/xdg-desktop-portal
1543 /usr/lib/xdg-permission-store
1552 /usr/lib/xdg-document-portal
1573 /usr/lib/xdg-desktop-portal-gtk
1611 /usr/lib/xdg-desktop-portal-wlr
219671 swaybg -o * -c #000000
220300 swaybg -o * -c #000000
529580 sway -c /tmp/claude-1000/s/334306477503/scratchpad/hl/sway.config
```

None of these is mine: 1104-1611 and swaybg were running before I started; 529580 is a sway from another session's scratch directory. My headless directory is removed, and `~/.config/xdg-desktop-portal` and `~/.local/share/xdg-desktop-portal` still do not exist.
