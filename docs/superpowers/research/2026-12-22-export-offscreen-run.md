# Task 7 report: the whole chain off screen, and kded6

Captures, logs and scripts: `/tmp/claude-1000/s/573654115157/scratchpad/export/task7/` (`cap/` holds the captures named below; the folder is temporary).
Machine: swayfx 0.6.1, GTK 3.24.52, GTK 4.24.2, libadwaita 1.10.0, Firefox 162.0.1, plasma-workspace 6.8.4, kde-gtk-config 6.8.4, kded 6.33.0.

## Isolation, proved first

Everything ran through `task7/run` (`env -i`, scratch folders, private bus, keyfile settings, `systemctl` stub):

    gsettings get org.gnome.desktop.interface gtk-theme   ->  'Adwaita'
    $DBUS_SESSION_BUS_ADDRESS  ->  unix:path=/run/user/1000/export-task7-headless/bus
    $SWAYSOCK                  ->  /run/user/1000/export-task7-headless/run/sway-ipc.1000.1128128.sock
    swaymsg -t get_version     ->  0.6.1, config /run/user/1000/export-task7-headless/sway.config

Starting state: copies of the user's `kdeglobals`, `kdedefaults`, and GTK folders; `gtk-theme` `Materia-dark` (chosen so that it differs from the live `Materia`), `icon-theme` `breeze`, `font-name` `Noto Sans  10`.
`gsettings` and `plasma-apply-colorscheme` on `PATH` were one-line scripts that log the call and its duration and run the real tool.
`themed` ran with **the environment systemd gives it at a login**: no `WAYLAND_DISPLAY`, no `QT_*`. That is what exposed defect 1.

## A. The main result

First run, branch as delivered (9d10f01), switch on in Gruvbox dark: two of four toolkits were wrong. Both are fixed (see "Defects fixed"). Captures `02-…-nofix`, `03-…-nofix`.

- Qt 6: never changed. `plasma-apply-colorscheme` aborted (exit 134, core dump).
- GTK 3, already running: switched to Breeze but showed Breeze's stock `#202326`, not `#282828`, until the next scheme change. Firefox the same.

Second run, with the fixes. Window background, and ms after the request at which the window reached its final colour:

| Step | expected bg | GTK 3 | plain GTK 4 | libadwaita | Qt 6 | Firefox tab bar | capture |
|---|---|---|---|---|---|---|---|
| on, Gruvbox dark | `#282828` | yes, 771 | yes, 416 | **no** (see below) | yes, 88 | `#3c3836`, 1105 | `10-on-gruvbox` |
| Solarized dark | `#002b36` | yes, 746 | yes, 313 | yes, 401 | yes, 77 | yes, 1092 | `11-…` |
| mode light, Solarized light | `#fdf6e3` | yes, 774 | yes, 350 | yes, 430 | yes, 86 | yes, 1193 | `12-light` |
| mode dark, Solarized dark | `#002b36` | yes, 718 | yes, 368 | yes, 368 | yes, 84 | yes, 1233 | `13-…` |
| Gruvbox dark | `#282828` | yes, 689 | yes, 330 | yes, 415 | yes, 81 | yes, 1034 | `14-…` |
| off | as before | yes, 673 | yes, 673 | yes, 316 | yes, 71 | yes, 1087 | `20-off`, `21-…` |

- Text equals `text` exactly (Gruvbox `#d5c4a1`, Solarized `#93a1a1` / `#586e75`) in focused windows. Unfocused GTK 3 and plain GTK 4 windows use the dimmer `subtle` (`#bdae93`), as designed (`16-gtk3-focused`, `17-gtk4-focused`). Header and selection match `surface` and `accent`; Qt paints its list selection as a mix of accent and background when the window is unfocused.
- **GTK 4 and libadwaita never stay on the old colours after a light/dark change.** The flip repairs them, with `themed`'s own portal backend answering first.
- **Firefox ends on Breeze colours**, not its built-in ones, in every step, about 1.0 to 1.2 s after the request. In between it shows its built-in `#222226` / `#fafafb` for about half a second. Over Marionette: header `#3c3836`, dialog and sidebar `#282828`, text `#d5c4a1`, accent `#83a598`. Its tab bar shows header colour when focused, window colour when not. On Solarized its accent reads as the dark window colour, as the trial saw on Nord.
- After every step: `high-contrast` `false`, no `apps-flip`.
- After "off": settings and both `colors.css` identical to the start, every window's top colours identical to `01-before`, `org.gtk.Settings` given up, originals file gone. Left behind: the import line (by design), an empty `rustop.css`, `RustopA/B.colors`, and `ColorScheme=BreezeDark` written into `kdeglobals`, where before only `ColorSchemeHash` was and the name came from `kdedefaults`.

**libadwaita at the very first turn-on.** An app that is already running when `gtk-4.0/gtk.css` gains its `@import 'rustop.css'` line never follows until it is restarted; every app started later follows live. Tried by hand: import added by rename, in place, or `gtk.css` created from nothing, each followed by a flip: no change in any (0 pixels). With the line there at start: follows. The line stays after "off", so this happens once per user. Plain GTK 4 has the same limit where `gtk.css` did not import `colors.css` before (not seen here, KDE had put the line in; inferred).

**A white flash.** During the 0.3 s flip every GTK 3 window turns to the light High Contrast theme (`#f6f5f4`), also on a dark scheme: seen in every step, for about 0.25 to 0.35 s (`watch.py` output; not a rendering guess, the sampled pixel). Some steps then show `#000000` for under 100 ms. This happens on each scheme change, sunrise and sunset. It is a cost of the approved approach, not fixed; see "Limits".

## B. Questions left by earlier tasks

1. **Yes**: `plasma-apply-colorscheme ID` writes `[General] ColorScheme=ID`. Same scheme twice: only two `gsettings get` calls, no flip, no nudge, and every file's time unchanged. A→B→A: ids went A, B, A and Qt followed each time.
2. About 31 to 35 ms offscreen. The first run, on a Wayland display with cold caches, took 235 ms. No timeout note and no 5 s limit reached.
3. **Yes, `gsettings set` can exit 0 and change nothing**: with `GSETTINGS_BACKEND=memory`, with dconf and no dconf service on the bus, and with dconf and no bus (only a warning on stderr). An unwritable keyfile gives exit 1. With dconf broken like that nothing was ever changed either, so nothing is wrongly left; but if dconf breaks between "on" and "off", the restore counts as done and the originals are forgotten.
4. **No, barely readable**: GTK 3 `GtkListBox` row, selected and hovered: `#d5c4a1` on `#83a598`, contrast 1.57 (`hover.png`, panels 1 to 3; panel 4 and 5 without hover are fine). The same happens **without hovering in any unfocused window**, GTK 3 (`hover.png` panel 6) and GTK 4 (`z.png`): `#bdae93` on `#83a598`, contrast 1.24, and on Solarized light 1.21. That case was not on the earlier list and is far more common than the hover.
5. The GTK 3 window stays up, takes its restored colours, and follows again when the switch goes on again (`22-on-again`, `23-solar`).
6. **Works on swayfx.** Sway stopped at 22:30:44.278; at the first look, 22:30:44.540, the name had no owner. `themed` logged nothing, kept running, used no CPU.
7. The picker toggles with `O` both ways against the real stack; settings and windows followed (`p.png`: on, off, on).

## C. kded6

**Two hazards, for anyone who repeats this.**
- `gtkconfig` runs `pgrep xsettingsd`, signals the pid it finds, and starts `xsettingsd`. The user has a live one. So `kded6` ran in `bwrap` with its own pid and network namespace, the whole file system read-only except the scratch folders, and no system bus.
- On the first start 33 modules loaded, networking, bluetooth and mounting among them: `kded6` reads its module switches from **`kded5rc`**, not `kded6rc`. I stopped it at once (it ran about 5 s). The sandbox meant it had no system bus, no network and nothing real to write to; the live `kded6` (907244) and `xsettingsd` (907344) kept their pids. After that the sandbox showed it a plugin folder holding only `gtkconfig.so`, and `loadedModules` printed `['gtkconfig']` every time.

Runs were made with `QT_QPA_PLATFORM=offscreen`, and with `wayland` on the headless sway, because offscreen `kded6` never offers `org.gtk.Settings`. Both `settings.ini` files held `gtk-theme-name=Materia`.

| At its start, switch on | Result |
|---|---|
| `gtk-theme` | **stays `Breeze`**, dark and light. `settings.ini` keeps `Materia` and is not applied |
| `icon-theme` | **set to KDE's own**: `breeze-dark` became `breeze` on a dark scheme, so dark icons on dark until rustop's next change |
| `color-scheme`, `high-contrast` | unchanged, dark and light |
| `font-name` | KDE's spelling (`Noto Sans  10`), same font |
| also written | cursor, monospace and document fonts, `toolbar-style`, `button-layout`, `~/.gtkrc-2.0`, `xsettingsd.conf` |
| both `colors.css` | rewritten in KDE's rendering: 84 names of rustop's 86 (without `print_paper_backdrop` and `unfocused_insensitive_color`). 36 identical, 5 within 8 per channel, 43 further off |

The windows still show the scheme: window, view, header, selection and text are identical; what differs is disabled, unfocused and border colours. KDE's unfocused selection is a mix (`#36423d` with text `#d5c4a1`), which is readable where ours is not.

`org.gtk.Settings`: if `themed` has it, `themed` keeps it and `kded6` goes without. If `kded6` has it, `themed` logs "name already taken" once and leaves it; `kded6` offers the same module, so GTK 3 still follows live. When `kded6` ends, `themed` takes the name at its next update.

**After the next rustop change everything is rustop's except the two `colors.css`.** `kded6` answers the KDE colour change by writing them again: rustop writes at about 32 to 46 ms, `kded6` at about 220 to 235 ms, so KDE's rendering is what stays. The spec's "until rustop's next update writes its own again" is therefore wrong while `kded6` runs, as it does on this desktop now. A publish with nothing new (`{"choose":{}}`) does put rustop's files back and they stay, because Qt is not applied. `icon-theme` is right after the next change.

**Switch off with `kded6` running restores the originals**: `gtk-theme`, `icon-theme`, KDE scheme, both `colors.css` byte for byte, both `settings.ini` contents. When `kded6` owned `org.gtk.Settings` it keeps it. (The originals here were KDE's own rendering of BreezeDark; a hand-made `colors.css` would probably be overwritten by `kded6` about 0.2 s later: not tested.)

## D. What was done about it

`kded6` does not set `gtk-theme` back, so the `settings.ini` part of Step 4 was not needed and not written.

## Defects fixed

1. **Qt never followed after a login.** systemd starts `themed` before sway, so it has no `WAYLAND_DISPLAY`, and `plasma-apply-colorscheme` aborts without a display. `Installed::run` now sets `QT_QPA_PLATFORM=offscreen` for what it runs. The live `themed` would have hidden this: it was restarted inside the session and has the variable. Test `a_qt_program_needs_no_display`: red with the line removed (`exit status: 1`), green with it.
2. **GTK 3 apps and Firefox already running missed the first update.** The reload module does not read `colors.css` when it loads, it only watches it, and `themed` offered the module after writing the files. It is now offered once the session is known to be sway, before the first write (`update` takes a `begin` callback). Test `begin_comes_before_the_first_change_and_only_in_sway`: red without the call, green with it. Off screen, a fresh GTK 3 window each time and `themed` started with a changed scheme: 6 of 6 right.

   **Rest of the defect:** without `plasma-apply-colorscheme` installed the files are written before the app has loaded the module: 6 of 6 stale until the next change. Marked with a `shortcut:` comment. The margin with Qt is only about 30 ms, so a loaded machine could also lose it.

## Decisions for the controller (design, so not changed)

- **Unfocused selected rows are unreadable** in GTK 3 and GTK 4 (B4). Proposed: `theme_unfocused_selected_bg_color` and its `_alt` become the accent mixed about 25% into `bg`, and `theme_unfocused_selected_fg_color` becomes `text`, as KDE's own generator does. It reverses part of what Task 1's review settled for unfocused links and disabled selected text, so those need checking again.
- **Offer race**: wait 0.2 s after offering `org.gtk.Settings` when it was not held before. It adds a wait the spec does not have.
- **White flash in GTK 3 at every change** (A). Avoiding it needs another way than `high-contrast` to make GTK 4 re-read; none is known.

## Limits for the documentation

- libadwaita apps (and GTK 4 apps, where `gtk.css` lacked the `colors.css` import) that run when the switch is turned on for the very first time need one restart.
- GTK 3 windows flash light for about 0.3 s at each scheme change. Firefox shows its own colours for about half a second.
- A selected GTK 3 list row is hard to read under the pointer.
- Firefox: toolbar is a mix, pages and blank tab are its own; on some schemes its accent is the window colour.
- While `kded6` runs, disabled, unfocused and border colours in GTK apps are KDE's; starting it sets the icon theme to KDE's until the next change.
- "Off" leaves the import lines, an empty `rustop.css`, the two `Rustop*.colors` files and a named `ColorScheme` in `kdeglobals`.

## Not tested

- The live session; real apps other than Firefox; Dolphin, Kate and the like.
- Real dconf storage (the scratch setup used a keyfile).
- Firefox together with `kded6`; `kded6` with a hand-made original `colors.css`; `kded6` with its other modules.
- Popovers, menus, tooltips and disabled Qt widgets.

## E. The whole repository

Build and test ran at the same time, scratch folders exported, no bus: `make -k build` exit 0, `make -k test` exit 0, **1153 passed, 0 failed, 68 ignored** (18 projects). `themed` alone: 145 passed; clippy and rustfmt clean on what changed.

       Compiling woodhouse v0.1.0 (/home/matt/widgets/rustop/.worktrees/theme-export/woodhouse)
        Finished `release` profile [optimized] target(s) in 2m 25s
    make[1]: Leaving directory '/home/matt/widgets/rustop/.worktrees/theme-export/woodhouse'

    test watch::tests::new_subdir_desktop_file_reported ... ok
    test watch::tests::recreated_dir_picked_up_after_poke ... ok
    
    test result: ok. 242 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 3.39s
    
    make[1]: Leaving directory '/home/matt/widgets/rustop/.worktrees/theme-export/woodhouse'

## F. Nothing left behind

Times noted before the start: gtk-3.0 20:28:56.791635109, gtk-4.0 20:28:56.791765514, kdeglobals 20:28:28.925622859. From a clean shell at the end:

    gtk-theme 'Materia'
    icon-theme 'breeze'
    color-scheme 'prefer-dark'
    font-name 'Noto Sans  10'
    high-contrast false
    2026-12-22 20:28:56.791635109 -0800 /home/matt/.config/gtk-3.0/colors.css
    2026-12-22 20:28:56.791765514 -0800 /home/matt/.config/gtk-4.0/colors.css
    2026-12-22 20:28:28.925622859 -0800 /home/matt/.config/kdeglobals
    ls: cannot access '/home/matt/.config/gtk-4.0/rustop.css': No such file or directory
    ls: cannot access '/home/matt/.local/share/color-schemes': No such file or directory
    themed: active
    907244 /usr/bin/kded6
    907344 /usr/bin/xsettingsd
    processes with the scratch paths:
    /proc/1128174/environ
    (end)

That one was my private bus, which an earlier stop had missed. Stopped by pid; a second scan found nothing.

The aborts of `plasma-apply-colorscheme` before the fix left three core dumps in the system core dump store.

Commit: 2b4d243 (code), trailer Claude Opus 5.6 as this session was told, not the name in constraints.md.
