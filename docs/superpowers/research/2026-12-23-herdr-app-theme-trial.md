# Herdr desktop app: theme file trial

Date: 2026-12-23. `herdr-app` 0.1.18 (`herdr-app-bin`), run off-screen in full isolation from the live app.
Labels: **seen** = observed in this trial; **guide** = the app's own `AGENTS.md` / `herdr.d.ts`; **inferred** = my conclusion.

Scratch folder, called `T` below: `/tmp/claude-1000/s/573654115157/scratchpad/herdr-trial/`. Shots are in `T/shots/`, raw output in `T/evidence/`.

## Short answers

| # | Question | Answer |
|---|---|---|
| 1 | Theme file works as planned | Yes, also without a `colors` block |
| 2 | Live reload | Yes, for in-place writes and renames, in open panes too |
| 3 | Selecting | `settings.json` works live. `app.theme` works too, is saved elsewhere, and beats `settings.json` from then on |
| 4 | Light and dark | Yes: `appearance`, else the desktop portal, both live |
| 5 | Removal and bad files | The app drops to its built-in theme at once and recovers when a good file is back. Write atomically |
| 6 | App rewrites our files | No, byte-identical |
| 7 | App closed | Files are picked up at the next start. No harm seen |

## Isolation proof (before the app was started)

```
$ ./run sh -c 'echo $HOME $HERDR_APP_HOME $XDG_RUNTIME_DIR $DBUS_SESSION_BUS_ADDRESS $WAYLAND_DISPLAY; ...'
/tmp/claude-1000/s/573654115157/scratchpad/herdr-trial/home /tmp/claude-1000/s/573654115157/scratchpad/herdr-trial/app /run/user/1000/herdr-trial-run unix:path=/run/user/1000/herdr-trial-run/bus wayland-trial
/tmp/claude-1000/s/573654115157/scratchpad/herdr-trial/home/.local/bin/herdr-core
srwxrwxrwx  1 matt matt    0 Dec 23 00:55 bus
lrwxrwxrwx  1 matt matt   49 Dec 23 00:55 wayland-trial -> /run/user/1000/herdr-trial-headless/run/wayland-1
no HC_/SWAY variables
$ ./run herdr-app status
herdr-app: no Herdr window at /tmp/claude-1000/s/573654115157/scratchpad/herdr-trial/app/herdr-app.sock: No such file or directory (os error 2)
exit 2
```

No `herdr-core` folder existed in the private runtime directory. After the start, one appeared there and the trial ran its own `connect`, `serve` and `hold`.

Live processes and files, recorded before and after: `diff` of the two records is empty.

```
    PID                  STARTED CMD
   1702 Tue Dec 22 12:52:22 2026 herdr-app
   1704 Tue Dec 22 12:52:22 2026 /home/matt/.local/bin/herdr-core connect
   1728 Tue Dec 22 12:52:22 2026 /home/matt/.local/bin/herdr-core serve
   1740 Tue Dec 22 12:52:23 2026 /home/matt/.local/bin/herdr-core hold --socket /run/user/1000/herdr-core/default.holder.39c87a6e.sock
```

The same comparison covers the modification times of `settings.json`, `themes/` with its two files, and `layouts/*.json`, plus checksums of the settings and layouts.

## 1. Does a theme file work as planned? Yes

**Seen**, Gruvbox dark, no `colors` block (`T/shots/11-c-dark-appdark.png`). Every written colour is drawn exactly:

| What | Written | Sampled |
|---|---|---|
| terminal background | `#282828` | `#282828` |
| cursor (= foreground) | `#d5c4a1` | `#d5c4a1` |
| ANSI 1 to 7 | `#fb4934 #b8bb26 #fabd2f #83a598 #d3869b #8ec07c #d5c4a1` | the same |
| ANSI 8, 15 | `#665c54`, `#fbf1c7` | the same |

What the app derives by itself (read from its own `theme()` through a small scratch mod; chrome and canvas also sampled):

- Accent and `done` = ANSI blue, `working` = yellow, `blocked` = red.
- `chrome` (sidebar and bars) `#1b1b1b` and `canvas` `#222222`: the background, darkened. With Solarized dark they are `#001d25` and `#00242d`, so they keep the tint.
- `foreground` for panels is `#eeeeef`, **not** the file's foreground. That one goes to `terminal_foreground`.
- `muted` `#9f9f9f`, `dim` `#737374`: neutral greys here.

It looks right without `colors`: coherent and readable, but panel text is grey-white instead of the scheme's cream.

**Seen**, with `colors`:

- The block proposed in the brief (`muted` base04, `dim` base03, `chrome` base01) is honoured, but `dim` is real text in this app (section titles, "Add machine", the pane's path). Base03 on base01 has contrast 1.78 for Gruvbox dark, 1.59 for Gruvbox light, 2.92 for Solarized dark. It is barely legible (`T/shots/14-dark-colors.png`).
- The recipe below makes panels follow the scheme fully and keeps `dim` legible in dark: 3.51, against 3.64 for the app's own derived value. In Gruvbox light it is 2.72, against the app's own 2.74 (`T/shots/70-best-dark.png`, `71-best-light.png`).
- `hover` = base01 is invisible on a base01 sidebar. Leave `hover` out: the app's translucent default works on anything.
- The space's teal tile did not follow the theme in any shot.

## 2. Live reload. Yes

**Seen.** With `rustop-dark` showing and nothing else touched, Gruvbox to Solarized by writing in place, then back by temporary file and rename:

| Shot after | In place | Rename |
|---|---|---|
| first shot, requested 0.1 s after the write | `#002b36`, accent `#268bd2` | `#282828`, accent `#83a598` |
| later shots, to about 5 s | unchanged | unchanged |

- The open terminal recolours, including text already on screen.
- Six renames 20 ms apart ended on the last file.
- Rewriting the half that is not showing changes nothing visible.
- Broken `.rustop-dark.json.tmp` and `rustop-dark.json.tmp` files left in `themes/` caused no error.
- No command, `settings.json` touch or restart was needed, so the fallbacks in the brief were not compared.

## 3. Selecting the theme, and what remembers it

| Way | Live | File written | Content |
|---|---|---|---|
| (a) `"theme": "rustop-dark"` in `settings.json` | yes | none by the app | Shows it in light appearance too |
| (b) `"theme": {"light", "dark"}` in `settings.json` | yes | none by the app | Follows the appearance |
| (c) `app.theme {name}` | yes, if that half is showing | `layouts/.state/main.json` | see below |

**Seen for (c)**, from the user's state (no `theme` in `settings.json` or `layouts/main.json`). One call with `rustop-dark` creates `layouts/.state/main.json`; `settings.json`, `layouts/main.json` and `view.json` do not change:

```json
{ "theme": { "light": "paper", "dark": "rustop-dark" }, "file": { ...a copy of layouts/main.json... } }
```

- The other half is filled with the built-in default. A second call with `rustop-light` replaces it, giving the full pair.
- The half is chosen by the theme's **current background**, not its name. The appearance is not switched: calling it with the light theme while dark shows changes nothing visible.
- After a pick, changing `theme` in `settings.json` has no effect on that layout. `layout.reset {"name":"main"}` undoes the pick, and also resets the layout's other clicks and leaves a `main.json.old-<time>`.
- A pick belongs to one layout. On `terminals`, whose layout has its own `colors`, a pick changed only the ANSI colours; the background and panels kept the layout's.
- An unknown name returns `{"error": "no theme \"nope\""}`.

The guide says not to edit `layouts/.state/`.

**Seen:** the app rewrites `settings.json` itself (zooming did). It kept our `theme` key and reformatted numbers (`1` became `1.0`).

## 4. Light and dark. Yes

All **seen**, with pair (b):

- `"appearance": "light"` / `"dark"` applies live and beats the portal. Removing the key returns to the portal's value.
- Without `appearance`, the app follows the portal's `org.freedesktop.appearance` `color-scheme`, tested with the real `xdg-desktop-portal` and its gtk backend on a private bus. A change was visible in a shot requested 0.3 s later.
- Portal value 0 (no preference) shows light. No portal shows light. `gsettings` without a portal does nothing.
- If the portal starts after the app, the app stays light until the next change is announced, then follows.
- The app sets each theme's `light` flag from its content: `rustop-dark` was `light: false`, and became `true` when rewritten with a light background.
- Dark half rewritten with a light background: it is still shown as the dark half, in light colours, without error. But `app.theme rustop-dark` at that moment wrote it into the **light** half, so both halves said `rustop-dark`.
- Rewriting the dark file and switching the portal right after worked in the order tried.

## 5. Removal and bad files

**Seen.** Deleting the selected file: within 0.3 s the window shows the built-in `graphite` (`#17191d`). It does not keep the last colours. The same after a restart. The selection is kept, and putting the file back restores the theme at once, with no command.

`herdr-app status` reports an error and the app writes the same text to `layout.error` in its home:

```
layouts/main.json was not applied: theme "rustop-dark" is not one of graphite, ink, moss, paper and there is no themes/rustop-dark.json
```

I saw no message in the window. The error **stays after the file is good again**; further good writes and `app.theme` did not clear it, a restart or `layout.reset` did.

| File content | Result |
|---|---|
| truncated JSON, empty file | falls back to `graphite`, error |
| 15 or 17 colours in `ansi` | same |
| no `background`, or no `selection` | same |
| any unknown top-level key (tried `generated_by`) | same: `unknown field ... expected one of background, foreground, selection, cursor, ansi, colors` |
| a colour that is not `#rrggbb` or `#rrggbbaa` in `colors` | same |
| unknown name inside `colors` | accepted |
| upper-case hex, `#rrggbbaa` in `colors` | accepted |
| the half not showing is missing | the shown colours stay, but the error is recorded |

An empty file left for 0.3 s before its content was written showed `graphite` in between. So `themed` must write to a temporary file and rename.

## 6. Does the app rewrite a theme file? No

**Seen.** After a restart both files were byte-identical (`cmp`) to what was last written. At its first start the app added its two shipped files beside ours and left ours alone.

## 7. Missing or closed app

**Seen.** Files written while the app was closed were used at the next start. Files that existed before the app's very first start were also kept. I saw no harm. **Inferred:** if the app's home does not exist, `themed` should skip it rather than create it.

## What an exporter must write

One file per half, `<home>/themes/rustop-dark.json` and `rustop-light.json`, by temporary file and rename. Only the six top-level keys are allowed, so there is no room for a "written by rustop" marker.

```
{
  "background": base00, "foreground": base05, "selection": base02, "cursor": base05,
  "ansi": [ base00, base08, base0B, base0A, base0D, base0E, base0C, base05,
            base03, base08, base0B, base0A, base0D, base0E, base0C, base07 ],
  "colors": {
    "foreground": base05, "surface": base00, "canvas": base00,
    "chrome": base01, "popover": base01, "raised": base02, "selected": base02,
    "border": base02, "input": base03,
    "muted": base05 mixed 20% toward base01,
    "dim":   base05 mixed 40% toward base01,
    "accent": base0D, "accent_foreground": base00, "ring": base0D,
    "solid": base05, "solid_foreground": base00,
    "working": base0A, "blocked": base08, "done": base0D,
    "idle": as dim, "unknown": as dim
  }
}
```

The exact files used: `T/src/gdark-best.json` and `T/src/glight-best.json`. The simplest alternative is to omit `colors`: it looks good and the app picks readable greys.

**Making a running app show a change:** rename the new file over the old one. Nothing else.

**Selecting, once:** `"theme": {"light": "rustop-light", "dark": "rustop-dark"}` in `settings.json`, or one `app.theme` call for each name. Write both files first. With no `appearance` key, the light/dark switch then follows the portal.

## Traps

- A user's theme pick in the app silently wins over `settings.json` for that layout.
- `app.theme` sorts by the file's present background. If the user's "dark" scheme has a light background, both halves can end up on one name.
- Both files must exist whenever the pair is selected, or an error is recorded.
- Deleting the files while selected drops the user to `graphite`. To turn the feature off cleanly, undo the selection first, or leave the files.
- `layout.error` can be stale; it does not prove that the current file is bad.
- Terminals and Herdr 98 have their own look and do not follow `settings.json`. The user's `main` layout has none and does.
- `settings.json` has two writers, the app and possibly `themed`.

## Not tested

- Simultaneous writes to `settings.json` by the app and another program.
- The rustop portal backend with this app; only the gtk backend was used.
- Whether programs in a terminal are told that the colours changed.
- Working and blocked agent colours, dialogs, menus, the Files and Changes panels, and text selection on screen.
- Schemes other than Gruvbox and Solarized dark; Solarized only without `colors` on screen.
- Picking through the app's settings window instead of the command.
- A symlinked theme file or themes folder.

## How it was run

- `statusbar/scripts/headless` with `STATUSBAR_HEADLESS_DIR=/run/user/1000/herdr-trial-headless`, output set to 1600x1000. Its Wayland socket was **symlinked** into the private runtime directory `/run/user/1000/herdr-trial-run` (mode 0700).
- Every `herdr-app` and `herdr-core` run in the trial went through `T/run`, which starts with `env -i`. The exceptions were `--help` calls with an empty environment.
- `herdr-core` was a **copy**, not a symlink as suggested: an update could have written through a symlink into the user's binary. `HERDR_RELEASES_URL` pointed at a dead local address, so nothing was downloaded; the log shows the failed check.
- `dbus-daemon` refuses `--session` together with `--config-file`, so `--session` was dropped. The config file already declares a session bus.
- The welcome dialog was closed with one click from `statusbar/examples/click` on the off-screen sway.
- Everything started was stopped by pid after checking its environment for the scratch home. Both directories under `/run/user/1000` were removed.

Key shots, in `T/key-shots/`:

- `1-gruvbox-dark-with-colors.png`
- `2-gruvbox-dark-no-colors.png`
- `3-gruvbox-light-with-colors.png`
- `4-theme-file-deleted-fallback.png`
