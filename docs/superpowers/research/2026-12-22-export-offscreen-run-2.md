# Task 7b report: reload through the portal, readable unfocused rows, a wait after the offer

**R10 and R12 work as ruled, with the real `themed`, portal and apps. R11 could not be done as written: one of the two names it wanted mixed is left on the accent (decision needed, see R11).**

Commits (trailer Claude Opus 5.6, as this session was told, not the name in constraints.md):

- 3c69139 `fix(themed): a readable selection in unfocused GTK windows` (R11)
- 7133903 `fix(themed): make GTK 4 re-read through the portal, not by flipping high-contrast` (R10)
- eb63357 `fix(themed): give GTK 3 apps time to load the reload module` (R12)

R11 was first committed as ruled, then folded into one commit after the off-screen run showed the problem. That rebase touched only my own three unpushed commits.

Scratch (temporary): `/tmp/claude-1000/s/573654115157/scratchpad/export/task7b/`, captures in its `cap/`, output in its `log/`.

## R10: the reload goes through the portal

**Changed**
- `update.rs`: `flip`, `unflip`, `before_flip`, `repair`, the marker and the 300 ms wait are gone, with their tests and the fake's `failing_once`. `update` and `restore` take a callback `reread(bool)`, called between the two 200 ms waits with the value of `gsettings get … high-contrast` (`false` if that fails).
- `desktop.rs`: new `Message::Reread(bool)` on the existing channel. The bus thread emits `contrast` `1 - current`, then `current`. An error from emitting is ignored.
- `unavailable`: the sixth text, `GTK 4: live reload needs the portal steps`.

**Behaviour to know**
- Without `gsettings` the reread now still happens (it needs no `gsettings`); only the second wait and the font nudge are skipped.
- The note for that case is now `gsettings: not installed, GTK settings skipped` (it said "settings and reload skipped").

**Red**
- `tests/portal.rs` `gtk_4_apps_are_told_to_read_their_files_again` on the old sources: `a signal: Timeout`.
- The unit tests could not compile against the old signatures, so I checked them by breaking the new code. Each break failed the tests meant for it: contrast value ignored; each half of the portal condition dropped; a `set high-contrast` added; the pair fixed at 1, 0; the pair reversed.

**Green**: see Verification.

## R12: 200 ms after a new offer

**Changed**
- `begin` returns whether the offer is new; `update` then waits 200 ms before anything else. The `shortcut:` comment is gone.
- The export thread reads a flag the bus thread keeps at "I have the name `org.gtk.Settings`". The last decision sent was not enough: it cannot show that the name was found taken.

**Behaviour to know**
- The wait comes before `update` can know whether anything will change, so the first update after a start waits 200 ms even if nothing is new.
- While another program (`kded6`) holds the name, every update waits.
- Without the module installed there is no wait.

**Red**: by breaking the code: no wait after `begin`; always waiting; ignoring the flag; ignoring the module; counting a taken name as held. Each failed at least one test.

**Tests**: the two named in the brief, plus two on a private bus (`an_update_waits_after_each_new_offer_only`, `without_the_module_no_update_waits_for_it`).

## R11: unfocused selections

**What I found.** With both names mixed, as ruled, the off-screen windows showed two new faults (`rowsA-*.png`; top half of `look-gruvbox-dark-medium.png`):
- **Tree views became unreadable.** Breeze fills an unfocused selected `GtkTreeView` row with `theme_unfocused_selected_bg_color` but keeps the *focused* text colour, `theme_selected_fg_color`. That is made for the accent; on the mix it is under 3:1 in 22 of 33 schemes (worst 1.29). It was readable before.
- **Links in unfocused windows nearly vanished**, because they are written in that same name.

No fill suits both: tree text is often the background colour, row labels are `subtle`.

**What is committed**

| Name | Value |
|---|---|
| `theme_unfocused_selected_bg_color_alt` (list rows) | 23% accent in `bg` |
| `theme_unfocused_selected_bg_color` (tree views, entry selections, links) | the accent, as before |
| `theme_unfocused_selected_fg_color` | `text` |
| `theme_unfocused_fg_color`, `theme_unfocused_text_color` | `subtle`, moved further only if the row fill needs it |

- **Fraction: 23%.** At 25% `subtle` misses 3:1 in three schemes, at 24% in two, at 23% only in `tomorrow`. No useful fraction fixes `tomorrow` (2.91 even at 8%), so there the unfocused text goes from `#8e908f` to about `#797b7a`.

Over all 33 schemes:

| Pair | Worst |
|---|---|
| row label on row fill | 3.05 (before: 1.01) |
| icon or flat button on row fill | 3.59 |
| row fill against the view | 1.25, so the 1.15 test holds |
| tree row text, and disabled tree text, on the accent | 3.91 |
| unfocused link on the window | 3.21 |

**What this costs.** Selected text inside an *entry* in an unfocused window is now hard to read: under 3:1 in all 33 schemes, worst 1.02 (Gruvbox 1.57, Solarized light 1.46). It was readable before. It shares its text colour with the icons and flat buttons of selected list rows, and I gave those priority.

**Decision for the controller:** keep this, or
- set `theme_unfocused_selected_fg_color` back to `on_fill(accent)`: entry selections are right, icons and flat buttons in selected unfocused rows are not; or
- mix both names as ruled: tree views and links are lost.

**Task 1's pairs.** Its asserted pairs all still hold and are still in the test. Its "still under 3:1" list is unchanged, except that a disabled label in an unfocused selected row is better (worst 2.24, was 1.01). I did not repeat its full stylesheet sweep.

**Red**: `text_is_readable_on_every_fill` failed on the original colours (`gruvbox-dark-hard: theme_unfocused_fg_color`), and again on the version as ruled once the tree view and link pairs were in. `an_unfocused_selection_is_still_visible` passed before the change too, since the accent is visible.

## The off-screen run

**Isolation, first**, through the wrapper:

    gsettings get org.gnome.desktop.interface gtk-theme   'Materia-dark'   (live: 'Materia')
    $DBUS_SESSION_BUS_ADDRESS   unix:path=/run/user/1000/export-task7b-headless/bus
    $SWAYSOCK                   /run/user/1000/export-task7b-headless/run/sway-ipc.1000.1435265.sock
    swaymsg -t get_version      "human_readable": "0.6.1", config /run/user/1000/export-task7b-headless/sway.config

`themed` had no `WAYLAND_DISPLAY`. The real portal and gtk backend ran, with `rustop;gtk` for Settings. The figures below are from the final code.

### 1. The five steps: right every time

Window background at the end, and ms after the request when it got there (`c10`…`c20`; one frame about every 34 ms, longest gap 69):

| Step | Colour | GTK 3 | GTK 4 | libadwaita | Qt 6 | Firefox tab bar |
|---|---|---|---|---|---|---|
| on, Gruvbox dark | `#282828` | 470 | 580 | 615 | 282 | 714 |
| Solarized dark | `#002b36` | 192 | 326 | 373 | 51 | 715 |
| Solarized light | `#fdf6e3` | 233 | 336 | 384 | 67 | 726 |
| Solarized dark | `#002b36` | 193 | 345 | 390 | 77 | 729 |
| Gruvbox dark | `#282828` | 164 | 326 | 362 | 38 | 706 |
| off | as before | 149 | 101 | 382 | 66 | 428 |

- **Text** is exactly the scheme's in the focused GTK 3 window, libadwaita and Qt. The unfocused GTK 4 window uses `subtle`, as designed.
- **The white flash is gone.** In three full runs the GTK 3 background went straight from old to new. At most 1.4% of its pixels were in neither end state, for a frame or so: check boxes and switches playing their own transition (`b11-solar-win3.py-odd.png`).
- **`high-contrast` never changed.** The key never appeared in the scratch keyfile (read at every frame), and the tool log has no `set` of it. The file's own time does change, from the other settings.
- **Signals.** The monitor saw the pair from `themed` 10 to 20 microseconds apart, and passed on by the portal within about 1.6 ms, at every step.
- **GTK 4 at switch-on only:** for about 0.1 to 0.25 s it shows Breeze with the *old* `colors.css` (`#141618`), between the `gtk-theme` change and the reread.
- **Firefox** ends on Breeze colours. Within dark it goes straight there. On a light/dark change it shows its own colours (`#fafafb` or `#222226`) for about 0.4 to 0.5 s.
- **libadwaita at the very first turn-on** still needs one restart (`10-on`): the known limit. The runs in the table had the import line from the start.

### 2. Unfocused selected rows

Sampled from `rowsB-*.png`:

| Row | Gruvbox dark | Solarized light | Tomorrow |
|---|---|---|---|
| list row, GTK 3 and GTK 4, also `GtkListView` | `#bdae93` on `#3d4542`, 4.53 | `#657b83` on `#ccdddf`, 3.18 | `#797b7a` on `#d4deec`, 3.14 |
| tree row, GTK 3 and GTK 4 | `#282828` on `#83a598`, 5.48 | `#002b36` on `#268bd2`, 4.08 | `#ffffff` on `#4271ae`, 4.99 |
| text selected in an entry | 1.57 | 1.46 | 2.26 |

List and tree rows are readable and plainly visible. They no longer look alike in an unfocused window: list rows are muted, tree rows keep the full accent.

### 3. Without `plasma-apply-colorscheme`: 6 of 6 right at once

Task 7 had 0 of 6. Each run had a fresh GTK 3 window that was running before the switch went on.

### 4. High contrast on beforehand: follows, and stays on

Three changes (dark, light, dark): GTK 4 and libadwaita took the colours at 304 to 367 ms and ended in high contrast. The portal answered `contrast` 1 before and after. The first and last captures, same scheme, are identical. The signals were 0, then 1.

### 5. `rustop.portal` removed, `themed` restarted

The reply carries `GTK 4: live reload needs the portal steps`; with the file back, no note. I read it from the reply to an empty `choose`; my `get` was misspelt and refused. Both replies are built from the same list.

## Verification

- `themed`: `cargo build --release` ok; `cargo test` five times, 164 passed and 0 failed each time; clippy and rustfmt clean.
- `theme-panel`: 33 passed.
- Whole repository, scratch folders, no bus: `make -k build` exit 0, `make -k test` exit 0, **1155 passed, 0 failed, 68 ignored**, 18 projects.

Clean-up: everything was stopped by recorded pid. From a clean shell:

    gtk-theme 'Materia'   icon-theme 'breeze'   color-scheme 'prefer-dark'   font-name 'Noto Sans  10'   high-contrast false
    2026-12-22 20:28:56.791635109 ~/.config/gtk-3.0/colors.css    (same before)
    2026-12-22 20:28:56.791765514 ~/.config/gtk-4.0/colors.css    (same before)
    2026-12-22 20:28:28.925622859 ~/.config/kdeglobals            (same before)
    ~/.config/gtk-4.0/rustop.css, ~/.local/share/color-schemes: do not exist
    themed: active
    processes with my scratch paths: none

## Statements now false in the documents

`README.md`, `themed/README.md` and `themed/API.md` say nothing about the flip, so nothing there became false.

Spec, `docs/superpowers/specs/2026-12-22-theme-export-design.md`:
- Line 51: the failure "`high-contrast` is left on after `themed` touched it": `themed` never writes it.
- Lines 80-81: GTK 4 and libadwaita re-read "only when `color-scheme` changes or … `high-contrast` is flipped": the portal's `contrast` signal does it too.
- Line 94: the proved order, with the flip and 0.3 s.
- Step 5 of the update (line 146), and lines 155-156 ("the flip in step 5 … never skipped").
- The steps lack the 0.2 s wait after a new offer.
- Line 163: "no flip, no nudge … quiet": still no reload, but the first update after a start waits 0.2 s.
- Lines 181-182: unfocused names get "the role one step dimmer": the row fill is a mix.
- Line 237: restore's "one reload (flip and nudge)".
- Lines 241-243: the crash-safe flip and its file.
- "Without the tools", `gsettings` row: "reload and nudge skipped": the GTK 4 reread still runs. A row for missing portal steps is needed.
- Line 285 (crash-repair tests), line 300 (the 0.3 s wait), line 305 ("always does the reload flip").

Plan, `docs/superpowers/plans/2026-12-22-theme-export.md`: lines 21, 22, 36, 119, 121, 125, 129, 131, 132, 134, 136, 140, 142, 164, 165, and 237 (which asks `API.md` to describe the flip marker).

Task 7's limit "GTK 3 windows flash light for about 0.3 s" no longer applies and should not go into the documentation.

## Not tested

- The live session and dbus-broker; a Flatpak app; Chromium or Electron, which may also listen for `contrast`.
- `kded6` together with this version. While it runs it rewrites both `colors.css`, so its own colours for unfocused rows apply.
- A GTK 4 app that does not take its settings from the portal: it no longer gets any reload signal.
- The four ways the wait can be needed again (restore, taken name, and so on) were tested on a private bus, not with real windows.
- Firefox's unfocused selections; symbolic icons and flat buttons beyond a look at the captures.
