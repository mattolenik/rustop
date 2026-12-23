# The Herdr desktop app follows the rustop theme: design

Date: 2026-12-23. Status: approved by Matt on 2026-12-23 (desktop app only; he picks the theme in Herdr himself).

A small addition to ["Other apps follow"](2026-12-22-theme-export-design.md). Evidence:
[the trial with the real app](../research/2026-12-23-herdr-app-theme-trial.md).

## Intent

Matt runs the Herdr desktop app (`herdr-app`, 0.1.18) all day; it shows his terminals and coding
agents. With "Other apps follow" on, it should show the rustop scheme in effect, terminal panes
included, and change with it while it runs. The terminal app `herdr` is out of scope for now.

## What the trial proved

- A file `~/.config/herdr-app/themes/<name>.json` holding `background`, `foreground`,
  `selection`, `cursor`, 16 `ansi` colours and an optional `colors` table is a theme. The app
  re-reads it within 0.1 s when it is replaced, open terminals included, with no command.
- The format is strict: one unknown top-level key rejects the whole file.
- If the file of the theme being shown is deleted or invalid, the window drops at once to the
  built-in `graphite` theme and an error stays in `herdr-app status` until a restart.
- The app remembers a picked theme per layout, in a file of its own, and that pick wins over
  `settings.json`.
- The app never rewrites a theme file it did not ship.

## Goals

- With the switch on, under sway, each change of the scheme in effect rewrites one theme file,
  `themes/rustop.json`, in the Herdr app's folder. A running app that shows that theme
  recolours live.
- Nothing else of Herdr's is written: not `settings.json`, not a layout, no command is sent to
  the app.
- No Herdr app installed (no `herdr-app` folder in the user's config folder): this part is
  skipped silently, with no note in the picker.

## Non-goals

- Selecting the theme inside Herdr. The user picks **rustop** once in Herdr's own theme menu.
- The terminal app `herdr` and its `config.toml`.
- A light and a dark file. One file holds the scheme in effect, so Herdr needs no light/dark
  logic of its own for it: it shows whatever rustop shows.

## Anti-goals

- The file is ever missing or half-written while the switch is on (the window would drop to
  `graphite`). It is replaced by rename only, and never removed.
- `themed` creates `~/.config/herdr-app` or its `themes` folder on a machine without the app.
- A change of this file alone triggers the GTK reload and the Firefox nudge.

## Approaches

1. **Write the file; the user picks it once in Herdr (chosen by Matt).** Smallest;
   `themed` touches one file it owns. Costs one manual step, documented.
2. **Also select it automatically** with `herdr-app do app.theme` when the switch comes on, and
   put the user's earlier pick back when it goes off. No manual step, but it only works while
   the app is running, changes a file the app owns, has to save and restore the earlier pick,
   and the app decides which half of its light/dark pair a name goes into by the colours the
   file has at that moment.
3. **Write `theme` into Herdr's `settings.json`.** Has no effect on a layout where a theme was
   ever picked, and `themed` would be editing a file the app rewrites itself.

## Design

- **Where:** in the export's update, beside the other files, after the session check. So it is
  sway-only like the rest, and it runs at each change of the scheme in effect.
- **The file:** `CONFIG/herdr-app/themes/rustop.json`, written only when
  `CONFIG/herdr-app/themes` exists, with the same compare-then-rename helper the other files
  use. Its change does not count towards "something changed" for the reload sequence.
- **Content,** all from the palette's roles, as `#rrggbb`:
  - `background` `bg`; `foreground` and `cursor` `text`; `selection` `raised`;
  - `ansi`: black `bg`, red, green, yellow, blue, purple, cyan from the palette's hues, white
    `text`; bright black `faint` made readable enough to see on `bg`, the six hues again, bright
    white `strong`;
  - `colors`: `foreground` and `solid` `text`; `surface` and `canvas` `bg`; `chrome` and
    `popover` `surface`; `raised`, `selected` and `border` `raised`; `input` `faint`; `accent`,
    `ring` and `done` `accent`; `working` `warn`; `blocked` `error`; `accent_foreground` and
    `solid_foreground` whichever of `bg` and `strong` reads better on the fill; `muted`
    `subtle`; `dim`, `idle` and `unknown` `dim`. `hover` is left out (the app's own is a
    translucent white).
  - No other key. In particular no "written by rustop" marker: the app would reject the file.
- **Turning the switch off** leaves the file as it is: Herdr keeps the last scheme until the
  user picks another theme there. (Removing it would drop a window that shows it to `graphite`.)
- **Documents:** one row in the README's parts table and two sentences: pick **rustop** in
  Herdr's theme menu once; turning the switch off leaves the last colours there.

## Testing

- The generator is pure: for every built-in scheme the output parses as JSON, has exactly the
  five top-level keys plus `colors`, 16 `ansi` entries, every value `#rrggbb`, and text is
  readable (3:1) on `background`, on `chrome` and on the accent fill.
- The update, with the fake tools and temp folders: writes the file when the `themes` folder
  exists; creates nothing when it does not; a second update with the same palette writes
  nothing; a change of only this file runs no reload and no nudge; restore leaves the file;
  outside sway nothing is written.
- Once, off screen, with the real app in its own home and runtime folders (the trial's "How it
  was run"): pick `rustop`, change the scheme through `themed`, and sample the window.

## Left to the builder

- Where the generator lives beside the other three, and its names.
- The exact role for a name not listed above, if the app turns out to need one.

## Changes made during the build (2026-12-23)

Decided by the controller from review findings and from a run with the real app driven by
`themed`. Recorded with reasons in the build ledger
(`../plans/2026-12-23-herdr-app-theme-ledger.md`). Matt has not yet agreed to these. Where this
section and the text above disagree, this section is what was built.

- **"Pick rustop once" is wrong.** Herdr keeps a light and a dark theme for each layout, and a
  pick fills only the half that matches the theme's background at that moment. So the user
  picks it twice, once under a dark scheme and once under a light one; or, on the main layout
  where no theme was ever picked, puts `"theme": "rustop"` into Herdr's `settings.json` once
  the file exists. Herdr does have light/dark logic of its own that matters here: with its
  Appearance on System it follows the desktop portal, and with no portal it stays light.
- **The role table changed for readability,** after reading which colour the app paints on
  which surface. The focused agent row (`selected`) is `surface` moved 35% of the way to
  `raised`, not `raised`: on `raised` there was no room for secondary text below the main
  text in 22 of the 33 built-in schemes. `muted` and `dim` (with `idle`, `unknown`) are made
  readable on that fill, and `dim` is never stronger than `muted`. The status colours
  `working`, `blocked` and `done` are made readable on the sidebar, where the app uses them
  as text. Bright black is `faint` made readable (3:1) on the background, because shells and
  coding agents print real secondary text in it.
- **Other layouts.** Tried on the main layout only. Terminals brings its own background and
  took only the terminal colours from rustop in the trial.
- **Seen with the real app** (0.1.18, off screen, in its own home and runtime folders, driven
  by `themed`): the file written about 20 ms after a request and the window right in a shot
  finished about 130 ms after it; all sampled colours exact; no app error; off leaves the file.
  That run was before the last role changes (focused row, bright black), which have been
  checked by tests only.
- **Not exercised:** the live session; selected text in a terminal; the Herdr 98 layout; a
  linked themes folder; Herdr versions other than 0.1.18.

## My calls (Matt approved the design with these in it)

- One file for the scheme in effect, not a light and a dark file.
- The user picks the theme in Herdr once; `themed` does not select it.
- Off leaves the file.
- No note in the picker when the Herdr app is not installed.
