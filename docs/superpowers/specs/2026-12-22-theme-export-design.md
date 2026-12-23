# Other apps follow the rustop theme: design

Date: 2026-12-22. Status: approved by Matt on 2026-12-22, including sway-only.

This is the theme system's third build. It was "milestone 4" in
[the first design](2026-12-22-theme-system-design.md); Matt moved it ahead of importing themes
from other desktops, which is deferred. It builds on [theme modes](2026-12-22-theme-modes-design.md).

## Intent

Someone who runs rustop still runs apps from other desktops: a Qt file manager, a GTK settings
window, Firefox. Today those follow rustop's light or dark and its accent, through the portal and
GNOME's setting, but keep their own colours. Matt wants Qt/KDE and GTK apps running under rustop
to show the scheme rustop shows, and to change with it while they run, so the desktop reads as
one thing.

## Goals

- With the feature on, these take the colours of the scheme in effect and change live when it
  changes (a new pick, a mode change, sunrise or sunset):
  - Qt 6 apps that use Plasma's platform theme (`QT_QPA_PLATFORMTHEME=kde`), KDE apps included;
  - GTK 3 apps, through the Breeze GTK theme;
  - GTK 4 apps that use a theme, through Breeze's GTK 4 theme;
  - libadwaita apps, through named colours.
- Firefox follows as far as it can (see Constraints).
- One switch in the picker turns it on and off. It starts off. Turning it off puts back what was
  there before it was first turned on.
- `themed` does the work, at the one place where it already puts a scheme into effect.
- It acts only while the user's running session is sway. `themed` also starts in a Plasma or
  Budgie login; there it exports nothing, and those desktops keep whatever was last written.

## Non-goals

- Qt 5 apps, Qt 6 apps under another platform theme (`qt6ct`, Kvantum), Flatpak apps, GTK 2,
  apps under XWayland, COSMIC apps, Electron, Chromium and Steam. They keep following light/dark
  and the accent as they do now.
- Any GTK 3 theme other than Breeze. No theme is generated and none is installed.
- Importing a theme from another desktop, and switching a toolkit back to the theme a scheme was
  imported from. Deferred with the import milestone.
- Widget shapes, fonts, icons and cursors. Only colours follow. The one exception is the Breeze
  icon variant, below.
- Keeping `kded6` (KDE's background helper) from rewriting the GTK colour files. See "Living with
  kded6".

## Anti-goals

The build has failed, even if colours match, if any of these can happen:

- A rustop app, `themed`'s readiness, or a theme change inside rustop waits on, or fails because
  of, the export. Export runs after and apart from everything milestone 1 and 2 do.
- `high-contrast` is left on after `themed` touched it, including after a crash or a kill.
- With the switch off, or never turned on, `themed` writes any file or setting outside rustop's
  own state. (The portal and GNOME `color-scheme` from theme modes are unchanged and stay on.)
- Turning it off leaves the user's GTK theme, icon theme or KDE colour scheme different from what
  they were before it was first turned on, when those originals still exist.
- A missing tool or theme (no Breeze GTK theme, no `plasma-apply-colorscheme`, no `gsettings`)
  breaks anything else. Each part is skipped alone and the picker says which.
- Polling. Nothing wakes on a timer except the short fixed waits inside one update.
- A light scheme is shown while the desktop is told dark, or the reverse, for longer than one
  update. (Firefox drops the theme when they disagree.)
- An update runs while the user is logged into Plasma, GNOME or Budgie and not sway. Plasma
  switches its own look by day and night on this machine (`AutomaticLookAndFeel=true`), and
  `kded6` there needs `org.gtk.Settings` for itself.

## Constraints (proved in the trial)

Source: [the GTK trial](../research/2026-12-22-gtk-export-spike.md) and
[the earlier research](../research/2026-12-22-desktop-theme-sources.md), sections "Qt 6",
"GTK 3", "GTK 4 and libadwaita". Read both before planning. What binds the design:

- **Breeze GTK** reads 69 colour names ending `_breeze` from `colors.css`, the same in GTK 3 and
  GTK 4. The user's `gtk-3.0/gtk.css` and `gtk-4.0/gtk.css` must import `colors.css`. `colors.css`
  must be a real file: live reload fails when it is a symbolic link.
- **The theme name is always `Breeze`**, for light and dark. `Breeze-Dark` falls back to Adwaita
  in GTK 4.
- **Live reload in GTK 3** needs KDE's `colorreload-gtk-module` loaded in each app. Under sway
  `gtk-modules=` in `settings.ini` does nothing. A D-Bus service named `org.gtk.Settings`, object
  `/org/gtk/Settings`, with the string property `Modules`, loads it, also into apps already
  running. `kded6` owns that name when it runs.
- **GTK 4 and libadwaita** re-read imported colour files only when `color-scheme` changes or
  `org.gnome.desktop.a11y.interface high-contrast` is flipped.
- **libadwaita** takes its colours from named colours in a file `gtk-4.0/gtk.css` imports.
- **Firefox** takes the palette at start: tab bar, sidebar, menus, text, accent. Its toolbar is
  the window colour mixed with 15% white, and its pages are its own. It recolours live only after
  a change of `gtk-theme` or `font-name`, and it drops Breeze after a `high-contrast` flip or
  when palette and `color-scheme` disagree, until the next such nudge. So its nudge comes last.
- **Qt 6**: writing `~/.local/share/color-schemes/<Id>.colors` and running
  `plasma-apply-colorscheme <Id>` recolours running apps with no Plasma session. Applying an id
  that is already current does nothing, even if the file changed. If the current name is missing
  from `kdeglobals` the tool assumes `BreezeLight`.
- **These settings are shared** with the user's Plasma, GNOME and Budgie logins: `kdeglobals`,
  the GNOME interface keys, the GTK config folders.
- **The proved order of one update:** write the colour files; wait 0.2 s; set `color-scheme`;
  flip `high-contrast` and restore it after 0.3 s; wait 0.2 s; nudge `font-name`.

## Approaches

1. **`themed` writes everything itself (chosen by Matt).** It generates the KDE colour scheme, the
   Breeze colour file and the libadwaita colour file, and runs the reload sequence. Works on any
   sway machine with the Breeze GTK theme, with no KDE daemon; rustop controls order and colours.
   Most code.
2. **Write only the KDE scheme and let `kded6` do GTK.** Least code, but `kded6` must run all
   the time under sway, people without Plasma get nothing for GTK, and Firefox still needs
   rustop's nudge.
3. **Files only, no live reload.** Smallest; drops "in real time", which Matt asked for from the
   start.

## Design

### The switch

- `themed` keeps one more setting beside the picks and the mode: whether other apps follow.
  It is off until the user turns it on. It lives in `themed`'s `choice` file; a file without it
  reads as off.
- The `choose` request accepts it alongside the picks and mode, and every state reply carries
  it, plus a list of the parts that cannot run on this machine, with a short reason each (empty
  when all can). That list is worked out when the reply is made, from cheap checks (is the
  Breeze theme there, is the tool on `PATH`, is the session sway), so it is right in the reply
  to the request that turns the switch on. What goes wrong while an update runs goes to the log
  only. Older pickers ignore the new reply keys. An older `themed` rejects a `choose` with a key
  it does not know, and its replies lack the new keys: the picker hides the switch, and never
  sends the new key, until a reply has shown them.
- The picker shows one switch below the Light / Dark / Auto control, labelled
  **Other apps follow**, with one line under it when on and something was skipped, for example
  "GTK: Breeze theme not installed". It is reachable from the keyboard like the rest.

### What an update does

An update runs when the scheme in effect changes while the switch is on, when the switch is
turned on, and once after start-up if the switch is on. It runs on a thread of its own, fed by
the same hand-off that feeds the portal and the `gsettings` runner today; if several changes
queue up, only the newest is applied. Start-up never waits for it.

It needs the whole scheme, not only light/dark and accent, so what is handed off grows to carry
the scheme's palette.

Steps, in this order. Each part is independent: a part whose prerequisite is missing is skipped
and named in the skipped list; the others still run.

1. **Qt.** Write the KDE colour scheme and apply it (see "The three generators" and "Qt").
2. **GTK files.** Write `colors.css` for GTK 3 and GTK 4 and `rustop.css` for libadwaita; make
   sure the two `gtk.css` files have their import lines.
3. **GTK settings.** Set `gtk-theme` to `Breeze`. Switch the icon theme only if it is `breeze`
   or `breeze-dark`: to `breeze-dark` for a dark scheme and `breeze` for a light one.
4. Wait 0.2 s.
5. **GTK 4 reload.** Flip `high-contrast` and restore it after 0.3 s, always, also when
   light/dark changed.
6. Wait 0.2 s.
7. **Firefox nudge.** Change only the spacing in `font-name`: one space before the size becomes
   two, two become one. If the value has no size at the end, skip the nudge.

**Light/dark is not part of the update.** Theme modes announces it at once, on the portal and
through `gsettings`, and that stays so: nothing from milestones 1 and 2 waits for the export.
So apps may hear the new light/dark a moment before the colour files are written, re-read the
old files, and Firefox may drop Breeze for that moment. The flip in step 5 and the nudge in
step 7 run after the files exist and put both right; that is why the flip is never skipped.
This differs from the trial's order (files, then `color-scheme`) and from its portal setup (the
trial had only the gtk backend; live, `themed`'s own backend answers `color-scheme` first), so
the end-to-end test must run this exact chain, with `themed`'s backend in it, for a change of
light/dark and for a change within dark.

If nothing would change (every generated file already has that content and every setting already
has that value) the update does nothing: no flip, no nudge. This keeps a login quiet.

### The three generators

Pure functions from the scheme in effect to file text. They take colours from the palette roles
`rustop-theme` already computes (`bg`, `surface`, `raised`, `faint`, `dim`, `subtle`, `text`,
`strong`, the hues, `accent`, `warn`, `error`, `ok`), so the readability floor applies and other
apps get the same colours rustop's own apps show. No colour value is written by hand.

- **KDE colour scheme** (`.colors`): the groups and keys of `/usr/share/color-schemes/BreezeDark.colors`
  (`Colors:Window`, `View`, `Button`, `Selection`, `Tooltip`, `Complementary`, `Header`,
  `Header][Inactive`, the two `ColorEffects` groups, `General`, `KDE`, `WM`). Window background
  is `bg`, view background one step from it, selection is `accent`, negative/neutral/positive are
  `error`/`warn`/`ok`, links the blue and purple hues. The
  [base16 KDE template](https://github.com/tinted-theming/base16-kdeplasma/blob/master/templates/default.mustache)
  is a reference for the rest.
- **Breeze colour file** (`colors.css`): all 69 names the trial lists, plus the 17 that KDE's own
  file has and Breeze does not read (so a file KDE later compares or merges is complete), one
  `@define-color` each. The trial's table says which name paints which surface. Unfocused and
  disabled names get the role one step dimmer than their focused partner.
- **libadwaita colour file** (`rustop.css`): the names the trial used (`window_`, `view_`,
  `headerbar_`, `sidebar_`, `secondary_sidebar_`, `card_`, `dialog_`, `popover_`, `accent_`,
  `destructive_`, `error_`, `warning_`, `success_` with `bg_color` and `fg_color`; `accent_color`,
  `destructive_color`, `error_color`, `warning_color`, `success_color`,
  `headerbar_backdrop_color`, `headerbar_border_color`, `sidebar_backdrop_color`).
  [Stylix's template](https://github.com/nix-community/stylix/blob/master/modules/gtk/gtk.css.mustache)
  is a reference.

The exact role for each name is left to the builder, within these rules: text on a fill is
readable (3:1 or better) in every built-in scheme. On `bg`, `surface` and `raised` the palette's
own readable-on helper guarantees that; on the accent, error, warning and success fills it does
not, and `bg` as the text colour does (the design's reviewer measured all 33 schemes). The three
files agree with each other on
window, view, header, selection and text, so a Qt app, a GTK 3 app and a libadwaita app side by
side show the same five colours.

### Qt

- Two scheme ids, `RustopA` and `RustopB`, both named "rustop" for display. Each update writes
  the one that is not current and applies it. This avoids the "already set" trap without a file
  per scheme.
- Applied with `plasma-apply-colorscheme`, with a time limit so a hung tool cannot hold up the
  GTK steps. If it is not installed, the Qt part is skipped.
- Before the first apply, the original scheme name is saved (see "Saving and restoring").

### GTK files

- `~/.config/gtk-3.0/colors.css` and `~/.config/gtk-4.0/colors.css`: same content, written by
  atomic rename as real files. If one is a symbolic link, the link is replaced by a real file
  (the link's target is left alone), because live reload fails through a link.
- `~/.config/gtk-4.0/rustop.css`: written the same way.
- `gtk.css` in both folders: the line `@import 'colors.css';` is added if absent, and in
  `gtk-4.0` also `@import 'rustop.css';`. Nothing else in the file is touched. If `gtk.css` is a
  symbolic link the line is added through it (the file it points to gains the line).
- The GTK part is skipped when `/usr/share/themes/Breeze` (or the same under the user's data
  folder) does not exist. The libadwaita file is still written: it needs no theme.

### Live reload in GTK 3

While the switch is on, `themed` offers `org.gtk.Settings` on the session bus, on the connection
it already has, with `Modules` set to `colorreload-gtk-module`. If the name is taken (by `kded6`),
`themed` leaves it and tries again at each update. When the switch goes off it gives the name up.
If the module file is not installed, GTK 3 apps match from their next start, and the skipped
list says live reload is unavailable.

### Saving and restoring

- When the switch is first turned on, before anything is written, `themed` saves to a file in
  its state folder: the `gtk-theme` and `icon-theme` values, the KDE colour scheme's name (from
  `kdeglobals`, else `kdedefaults/kdeglobals`, else by matching `ColorSchemeHash` against the
  installed scheme files), and copies of the two `colors.css` files if they exist. An existing
  save file is never overwritten: the originals are the values from before the first turn-on.
- Turning the switch off restores those: the two settings, the KDE scheme by
  `plasma-apply-colorscheme`, the two `colors.css` files (or removes them if there were none),
  and empties `rustop.css`. The import lines stay; they are harmless. Then one reload (flip and
  nudge) so running apps show it, and the save file is removed. A saved KDE scheme or GTK theme
  that no longer exists is skipped with a log line.
- `color-scheme` is not saved or restored: theme modes owns it, on or off.
- **The high-contrast flip is crash-safe.** Before flipping, the original value is written to
  the state folder; it is removed after the restore. At start, if that file exists, `themed`
  restores the value first.

### Changes made elsewhere

While the switch is on, rustop wins: if the user picks another GTK theme, icon theme or KDE
colour scheme in some settings program, the next update sets rustop's again, and turning the
switch off restores the values from before it was first turned on, not that later choice.
`themed` keeps no record of what it last wrote and compares nothing.

### Living with kded6

`kded6` runs under Plasma and whenever System Settings is opened. At its start and on KDE colour
changes it rewrites both `colors.css` files from the KDE colour scheme, and sets `color-scheme`
and fonts. With the switch on, the KDE scheme is rustop's, so what it writes is KDE's own
rendering of the same colours: close, not identical, until rustop's next update writes its own
again. `themed` does not watch the files or fight for them. Two things are not known and the
build must find out, on the off-screen sway with a scratch configuration:

- whether `kded6` at start sets `gtk-theme` back from `settings.ini`. If it does, the update
  also writes `gtk-theme-name=Breeze` into the two `settings.ini` files, and the save and
  restore cover that key;
- whether it changes anything else the update set.

### Without the tools

| Missing | Effect |
|---|---|
| `gsettings` | GTK settings, reload and nudge skipped; files still written |
| Breeze GTK theme | GTK 3 and themed GTK 4 skipped; libadwaita still done |
| `colorreload-gtk-module` | GTK 3 apps match from their next start |
| `plasma-apply-colorscheme` | Qt skipped |
| Session bus | `org.gtk.Settings` not offered; everything else runs |
| A sway session | Nothing runs; the picker's line says so |

## Testing

- The generators are pure: unit tests for every name present, for agreement between the three
  files on the five shared surfaces, and for readable text on every fill, across all built-in
  schemes.
- The update is tested with the commands injected, as theme modes tests its `gsettings` runner:
  the order of steps, the quiet no-op, nothing at all outside a sway session, a missing tool
  skipping only its part, the save file written once, restore, and the crash repair of
  `high-contrast`.
- End to end on the off-screen sway with a private bus and scratch folders, as the trial ran it:
  a GTK 3 window, a libadwaita window, a Qt 6 window and Firefox, sampled pixels before and after
  a scheme change and after turning the switch off.
- Nothing in tests or trials touches the real session bus, the real settings or the real config
  folders. The trial report's "How it was run" is the recipe.

## Left to the builder

- The role chosen for each of the names, within the rules above.
- Module and file layout inside `themed`, and the names of the new request and reply keys.
- How `themed` tells that the running session is sway. It must decide at each update, not at
  start-up (the service can start before the session's environment exists), and be right when
  the user is logged into sway only, and into Plasma or Budgie only.
- The switch's look in the picker, within the existing style.
- Whether the waits are exactly 0.2 s and 0.3 s; they must not be shorter.

## Changes made during the build (2026-12-22)

Decided by the controller while executing the plan, from review findings and from an off-screen
run with real apps. Each is recorded with its reason in the build ledger
(`../plans/2026-12-22-theme-export-ledger.md`). Matt has not yet agreed to these. Where this
section and the Design section above disagree, this section is what was built.

- **No `high-contrast` flip.** The run showed that flipping the real setting turns every GTK 3
  window to the light High Contrast theme for about 0.3 s at each change. A trial then proved
  that GTK 4 and libadwaita re-read their colour files when `themed`'s own portal Settings
  backend announces `org.freedesktop.appearance` `contrast` changed and changed back (the
  opposite of the user's value, then the user's value, no wait). So `themed` never writes an
  accessibility setting; the marker file, the start-up repair and the 300 ms wait are gone, and
  the anti-goal about `high-contrast` holds by construction. The cost: live reload of GTK 4
  and libadwaita apps needs the portal steps installed; without them those apps follow from
  their next start, and the picker's note says so.
- **Order of one update as built:** session check; offer the GTK 3 reload module, and wait
  200 ms if it was not already offered; save the originals (first time); Qt; the colour files
  and import lines; `gtk-theme`, `icon-theme`; 200 ms; the two portal signals; 200 ms; the
  `font-name` nudge. The module is offered before the first write because it only watches the
  file and does not read it when loaded.
- **The session tells `themed` when it is up.** `themed` starts with the systemd user manager,
  before sway has passed its environment on, and where the manager lingers it is not restarted
  at a login. Starting `themed` while one is running now asks the running one to publish again,
  and the sway config gets one line that does this once systemd knows this sway's socket.
- **"Is this sway" also needs a live sway socket,** when `SWAYSOCK` is in systemd's
  environment; and `themed` holds one idle connection to that socket, so that it notices the
  end of the session and gives `org.gtk.Settings` up before a Plasma login needs it. Where
  `SWAYSOCK` is not passed to systemd the name is given up at the next scheme change.
- **A reply's session check gives up after one second,** so that the export can never make a
  reply run into the picker's own timeout. On a machine where `systemctl` needs longer the
  note says "not a sway session" while updates still run.
- **Restoring:** the GTK theme is always set back, with no check that it still exists (GTK
  falls back by itself; a check cannot know built-in themes). The KDE scheme is restored only
  while `kdeglobals` still names one of rustop's two ids, and to `BreezeLight`, KDE's own
  default, when no name had been saved. A `colors.css` that was a symbolic link, also a
  dangling one, comes back as that link. The saved originals are flushed to disk before
  anything is overwritten, and restore carries on past a folder it cannot write.
- **`themed` runs its tools with `QT_QPA_PLATFORM=offscreen`:** KDE's tool aborts without a
  display, and `themed` has none when systemd starts it.
- **Colours:** disabled text is `dim` made readable, one step further than the design's "one
  step dimmer", because one step did not read as disabled. Text on the accent, error, warning
  and success fills is whichever of `bg` and `strong` reads better. In unfocused windows only
  the fill of selected list rows is softened (accent mixed 23% into `bg`): Breeze uses the
  other unfocused-selection name both as a fill and as link text.
- **Living with kded6, as found:** it does not set `gtk-theme` back. At its start it sets the
  icon theme to KDE's own until rustop's next change. While it runs it rewrites both
  `colors.css` about 0.2 s after every rustop change, so the sentence above, "until rustop's
  next update writes its own again", is wrong while it runs: the five main colours are
  identical, disabled, unfocused and border colours are KDE's.
- **Known limits, seen with real apps:** libadwaita apps (and GTK 4 apps where `gtk.css` lacked
  the import) running at the very first turn-on need one restart. Firefox shows its own
  colours for about half a second on a light/dark change. A selected GTK 3 row under the
  pointer, and text selected in an entry of an unfocused window, are hard to read: Breeze
  paints normal text on the selection there. Off leaves the import lines, an empty
  `rustop.css`, the two `Rustop*.colors` files and a named scheme in `kdeglobals`.
- **After the final review:** where there was no `colors.css` before, turning off leaves an
  empty one instead of removing it (the import line stays, and GTK reports an error for a
  missing imported file; "Saving and restoring" above says "removes"). One of rustop's own two
  KDE ids is never saved as the user's original. The sway line starts the unit first and runs
  once per login; if the unit is installed but cannot start, the line still starts `themed`
  itself and systemd keeps retrying, which the README does not yet say.
- **Not exercised by anyone:** the live session; dbus-broker with the new signals; real dconf
  storage; KDE apps such as Dolphin; Flatpak, Chromium and Electron apps (every portal client
  is told "high contrast on, then off" at each change); `kded6` together with the final
  version. GTK 4 and libadwaita windows were first run with `GDK_DEBUG=portals` forced; a last
  run without it, on a private dbus-daemon that starts the portal on demand, also followed.

## My calls (Matt approved the design with these in it)

- The export acts only under sway, and leaves its last colours in place for other logins.
- Light/dark is still announced at once; the export follows it and always does the reload flip.
- While the switch is on, rustop's values win over a theme chosen elsewhere.
- The picker's line lists what cannot run on this machine, not what failed in the last update.
- The switch starts off and is labelled "Other apps follow".
- `themed` offers `org.gtk.Settings` itself, so live reload reaches apps already running and
  needs no change to the login environment.
- Qt is applied with `plasma-apply-colorscheme` and two alternating ids, not by editing
  `kdeglobals` directly.
- The icon theme is switched only within the Breeze pair.
- The Firefox nudge is the `font-name` spacing change.
- A `colors.css` that is a symbolic link is replaced by a real file; a `gtk.css` that is a link
  gets its import line through the link.
- `themed` does not fight `kded6` for the colour files.
- Turning off keeps the import lines in `gtk.css`.
