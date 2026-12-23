# Trial: contrast announced by the portal backend only

**It works.** `SettingChanged("org.freedesktop.appearance", "contrast", <uint32 1>)` then `<uint32 0>` from the rustop backend makes running GTK 4 and libadwaita windows re-read their colour files. No setting is touched, GTK 3 shows no change, and no gap between the two signals is needed.

Captures (`cap/`), logs (`log/`) and scripts: `/tmp/claude-1000/s/573654115157/scratchpad/export/trial-contrast/` (temporary). `standin.py` is the backend, `trial.py` the watcher: it took a full frame about every 21 ms (longest gap 60) and compared each window's whole area with the frame before. "Changed" means any pixel.
GTK 3.24.52, GTK 4.24.2, libadwaita 1.10.0, xdg-desktop-portal 1.22.2, output 1600x1000. Palettes: A Gruvbox dark `#282828`, C `#002b36` (A with Solarized dark's main colours), L Solarized light `#fdf6e3`. Files were renamed into place.

## Isolation proof

Through the wrapper `run` (`env -i`, scratch folders, keyfile settings):

    gsettings get org.gnome.desktop.interface gtk-theme              'Breeze'   (live: 'Materia')
    gsettings get org.gnome.desktop.a11y.interface high-contrast     false
    $DBUS_SESSION_BUS_ADDRESS   unix:path=/run/user/1000/export-trial-headless/bus
    $SWAYSOCK                   /run/user/1000/export-trial-headless/run/sway-ipc.1000.1369823.sock
    swaymsg -t get_version      "human_readable": "0.6.1"

`headless start` reported failure, the known false alarm; its sway was running.

## 1. Does it work? Yes

After the files alone were rewritten, no window changed (`1a`, 1.2 s watched; `1a-contrast`, 0.5 s before the signal).

| Emitted | plain GTK 4 | libadwaita |
|---|---|---|
| (a) `org.freedesktop.appearance` `contrast` `u` 1, 0.3 s, 0 | `#282828` -> `#002b36`, about 25 ms after the "1" | same |
| (b) `org.gnome.desktop.a11y.interface` `high-contrast` `b` true, 0.3 s, false | no change | no change |
| (c) both | as (a) | as (a) |
| `contrast` 0 while already 0 | no change | no change |
| `contrast` 2, then 0 | re-reads (`gtk-interface-contrast` 3, "less") | **no change** |
| 1 only | re-reads, stays in high contrast | same |
| 1 again while at 1 | no change | no change |
| 0 after that | re-reads | re-reads |
| 1, 0.05 s, 0 | re-reads | re-reads |
| **1, 0 with no gap, straight after the files** | re-reads, new colour at 40 ms | re-reads, at 72 ms |

- Only (a) is needed. Either edge causes a re-read; the change back is needed only to leave high contrast.
- No gap: 40 of 40 scheme changes right, and 40 of 40 again with all 10 cores busy (`loop.py`, both windows sampled). Each app received both changes (`notify` lines in `log/gtk4.log`, `log/adw.log`).
- The listening key was decided by experiment; the sources were not read.

## 2. Does the frontend pass it on? Yes

Monitor on the private bus (`log/mon.log`): 257 backend signals, 257 frontend signals over the whole trial (the gtk backend's included). The pairs read by eye had the same content and were 0.2 to 1.6 ms apart. It does so although the backend refuses `Read` of both keys (`log/standin.log`: "contrast refused").

`ReadOne` contrast: `v u 0` before, during ("1" announced) and after; `Read` during: `v v u 0`; `high-contrast` during: `v b false`. All from the gtk backend.

## 3. GTK 3 sees nothing: yes

- No pixel of the GTK 3 window changed in any frame around the contrast signals, in any run, and the app logged no setting or style change from them. The one GTK 3 change in the later runs is its own reload of `colors.css`.
- Also with `GTK_USE_PORTAL=1`, meant to mimic a Flatpak app: it asked the portal for its settings, and neither key changed a pixel.
- `high-contrast` read `false` after every run of questions 1 to 5 and 7; it was never set there.
- With `org.gtk.Settings` offered (question 7), GTK 3 went straight from old to new colours, no white: `#282828` -> `#002b36` at 22 ms.

## 4. What shows during the 0.3 s

- libadwaita: high-contrast outlines around buttons, entry, cards and header (`4-on-above-off-below.png`, top half). About 1% of the window; background, text and accent stay. Example pixel `#3f585e` on, `#001e28` off. It lasts exactly as long as the gap.
- plain GTK 4 with Breeze: no lasting difference. The check mark replays its transition for about 100 ms after each signal (an 18x18 px area).
- **With no gap: libadwaita goes from old to new colours in one step, no outlines captured.**

## 5. Light/dark at the same time: right in both orders

| Order | Result |
|---|---|
| files, `color-scheme`, 1, 0.3 s, 0 | right (`5a`) |
| `color-scheme`, 0.03 s, files, 1, 0.3 s, 0 | right (`5b`) |
| `color-scheme`, 0.3 s, files, 1, 0.3 s, 0 | right (`5c`); old background until the files come |
| files, `color-scheme`, 1, 0 | right (`5d`) |
| `color-scheme`, files, 1, 0 (today's order) | right (`5e`) |
| files, `color-scheme`, no contrast | right (`5f`): the light/dark change alone re-reads |
| `color-scheme`, 0.1 s, files, no contrast | **stays on the old colours** (`5g`) |

## 6. The user has high contrast on: yes, with the opposite value first

Scratch `high-contrast` set to `true` once; the portal then answers contrast `u 1`. Emitting 0, 0.3 s, 1: libadwaita took the new colours and ended with high contrast on. Screens before and after an emission with unchanged files are identical (`6z-before`, `6z-after`). No gap works too (`6b`).
- During the 0.3 s about 17% of the plain GTK 4 window changes (it uses GTK's own high-contrast theme then, not the exported colours). With no gap: no captured change.
- **A fixed 1 then 0 is wrong here:** libadwaita and GTK 4 end out of high contrast while the setting says on (`6c`).
- Set back to `false` afterwards.

## 7. Firefox: ends on Breeze colours

The stand-in also offered `org.gtk.Settings`, as `themed` does. Tab bar pixel:

| Steps | Tab bar |
|---|---|
| files, 1, 0.3 s, 0, 0.2 s, font nudge (`7a`) | `#3c3836` -> `#073642` about 0.1 to 0.2 s after the nudge; until then the old colours |
| files, 1, 0, 0.5 s, nudge (`7b`) | same |
| files, nudge, no contrast (`7c`) | same: contrast is not needed for Firefox |
| to light, no gap (`7e`) | `#073642` -> built-in `#ebebed` for about 0.5 s -> `#eee8d5` |
| to dark, 0.3 s gap (`7f`) | `#eee8d5` -> built-in `#2e2e32` for about 0.5 s -> `#3c3836` |

- With an unchanged light/dark mode Firefox never shows its built-in colours, unlike the earlier run with the real flip. A light/dark change still does, until the nudge.
- About 2% of its window changes while contrast is on (not looked at closely).

## What an implementation must emit

From object `/org/freedesktop/portal/desktop`, interface `org.freedesktop.impl.portal.Settings`, after the colour files are in place:

    SettingChanged("org.freedesktop.appearance", "contrast", <uint32 1 - current>)
    SettingChanged("org.freedesktop.appearance", "contrast", <uint32 current>)

- `current` is 1 when the user's `high-contrast` is true, else 0. No wait between the two, `Read` keeps refusing `contrast`.
- The font nudge for Firefox stays, and GTK 3 still needs `org.gtk.Settings`.

Inferred: the `gsettings set high-contrast` calls, their marker file and the 300 ms wait can go.

## Costs and traps

- The pair must come after the files, and the backend must be running. The export needs a way to ask the backend thread to emit.
- Get `current` from `gsettings get`, not by asking the portal from the backend's own thread: the portal would call back into it (inferred from the 25 s stall in the portal research).
- Apps remember the last value announced. If the second signal is lost, they stay in the wrong contrast until the next change; with no gap that window is tiny.
- Do not use value 2: libadwaita ignores it.
- The first-turn-on limit (an app started before `gtk.css` had the import) was not examined and is presumably unchanged.

## Not tested

- The real `themed`, live session, dbus-broker. The GTK 4 apps ran with `GDK_DEBUG=portals`.
- A real Flatpak app; Chromium or Electron apps, which may also listen for contrast. A Qt 6 window showed no change (`8-qt`).
- A GTK 4 app that does not get its settings from the portal: it would not hear this. The real flip might have reached it.
- The user changing high contrast at the very moment of an emission.
- `themed`'s own `gsettings set color-scheme` alongside, which makes the gtk backend announce the same value again.

## Clean-up

All processes stopped by recorded pid. From a clean shell:

    gtk-theme 'Materia'    high-contrast false    color-scheme 'prefer-dark'    font-name 'Noto Sans  10'
    themed: active
    gtk-3.0/colors.css 20:28:56.791635109, gtk-4.0/colors.css 20:28:56.791765514, kdeglobals 20:28:28.925622859 (as before the trial)
    processes with the scratch paths: none
