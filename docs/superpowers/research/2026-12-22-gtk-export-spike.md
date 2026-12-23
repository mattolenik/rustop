# Trial: Breeze plus `colors.css` as the way to recolour GTK apps

Run on 2026-12-22 on an off-screen sway, with a private D-Bus and scratch folders. It tests what
[the source research](2026-12-22-desktop-theme-sources.md) only inferred. Versions: GTK 3.24.52,
GTK 4.24.2, libadwaita 1.10.0, breeze-gtk 6.8.4, kde-gtk-config 6.8.4, Firefox 162.0.1,
xdg-desktop-portal 1.22.2.

Words used here: **saw** means observed in this trial, **source** means read in the program's code,
**inferred** means neither. "Nudge" means changing a setting only to make running apps re-read colours.

Captures are in `/tmp/claude-1000/s/573654115157/scratchpad/gtk-spike/cap/`, named below without the
folder. That folder is temporary.

## Answers

| # | Question | Answer |
|---|---|---|
| 1 | Does Breeze (GTK 3) take its colours from `colors.css`? | **Yes**, every surface sampled |
| 2 | Does `Breeze` or `Breeze-Dark`, or the dark preference, matter? | **No for GTK 3. Yes for GTK 4**: always use `Breeze`. The icon theme does have to change |
| 3 | Does it recolour live? | **Yes**, once the module is loaded. Under sway, `settings.ini` does not load it |
| 4 | Does Firefox follow? | **Partly**: its interface does at start; live only after a nudge; some parts never do |
| 5 | Do plain GTK 4 apps follow? | **Yes** at start; live after a nudge |
| 6 | Do libadwaita apps follow? | **Yes** at start; live after a nudge, tested with a real portal |

One update sequence recoloured GTK 3, GTK 4, libadwaita and Firefox, live, for dark to another dark,
dark to light, and light to dark. It is in [What a generator must write](#what-a-generator-must-write).

### 1. Colours from `colors.css`: yes

Breeze does not import the user's file. `~/.config/gtk-3.0/gtk.css` must contain `@import 'colors.css';`.

Values written (Gruvbox) and sampled. Captures `dark.png`, `light-inplace.png`.

| Surface | Name that drives it (focused window) | Dark | Light |
|---|---|---|---|
| Window | `theme_bg_color_breeze` | `#282828` | `#fbf1c7` |
| Header bar, its flat buttons | `theme_titlebar_background_breeze`, text `theme_titlebar_foreground_breeze` | `#3c3836` | `#ebdbb2` |
| Menu bar | `theme_header_background_breeze`, text `theme_fg_color_breeze` | `#3c3836` | `#ebdbb2` |
| List, text view, entry | `theme_base_color_breeze`, text `theme_text_color_breeze` | `#1d2021` | `#f9f5d7` |
| Button, column header, slider and switch knob | `theme_button_background_normal_breeze`, text `theme_button_foreground_normal_breeze` | `#3c3836` | `#ebdbb2` |
| Selected row, selected text, active tab line | `theme_selected_bg_color_breeze`, text `theme_selected_fg_color_breeze` | `#83a598` | `#076678` |
| Label, check box and tab text | `theme_fg_color_breeze` | `#ebdbb2` | `#3c3836` |
| Borders | `borders_breeze` | `#504945` | `#bdae93` |
| Check, radio, switch, progress, slider | `theme_button_decoration_hover_breeze`, partly mixed with the background | `#83a598` | `#076678` |
| Popover | `theme_bg_color_breeze` | not sampled | not sampled |
| Menu | about 70% `theme_bg_color_breeze` and 30% `theme_base_color_breeze` | `#242526` | `#fbf3cc` |
| Link | `link_color_breeze` | `#83a598` | `#076678` |
| Disabled button / entry | `theme_button_background_insensitive_breeze` / `insensitive_base_color_breeze`, border `insensitive_borders_breeze` | `#32302f` / `#1d2021` | `#f3e6bc` / `#f9f5d7` |
| Scrollbar | track `theme_bg_color_breeze`; the thumb is a mix, not one name | `#282828` | `#fbf1c7` |

The names come from a third run in which every name had its own colour, so each pixel could be traced
back (`probe.png`, `probe-menu.png`, `probe-pop.png`). The popover was traced only there.
Destructive buttons are a mix that includes `error_color_breeze` (inferred from the red).

**An unfocused window uses a different set** (saw, `probe-backdrop.png`):
`theme_unfocused_bg_color_breeze`, `theme_unfocused_base_color_breeze`,
`theme_unfocused_text_color_breeze`, `theme_unfocused_fg_color_breeze`,
`theme_unfocused_selected_bg_color_breeze`, `unfocused_borders_breeze`,
`theme_titlebar_background_backdrop_breeze`, `theme_titlebar_foreground_backdrop_breeze`,
`theme_header_background_backdrop_breeze`, `theme_unfocused_view_bg_color_breeze`,
`theme_unfocused_view_text_color_breeze`, `insensitive_unfocused_fg_color_breeze`,
`unfocused_insensitive_borders_breeze`. Leave them out and windows change to stock Breeze colours when
they lose focus.

**Fixed colours.** No sampled surface kept a stock Breeze colour. In the stylesheet, what stays fixed is
black and white translucent shadows and highlights (a one-pixel white line at the top of the header bar
showed on the light palette), and one separator under sidebar headers, `mix(#232629,#eff0f1,0.1)`.

### 2. Theme name and dark preference

**GTK 3: no difference.** For each palette, all four combinations of `Breeze`/`Breeze-Dark` and
`gtk-application-prefer-dark-theme` false/true gave captures with 0 differing pixels, with and without
a menu open (`m-*.png`). The two stylesheets differ only in their default colours and the one separator
above.

**GTK 4: use `Breeze`.** With `color-scheme` dark and the theme named `Breeze-Dark`, GTK 4 showed its own
dark Adwaita (`#2d2d2d`, `#353535`) instead. Cause (source): for a dark preference it looks for
`gtk-dark.css`, which `Breeze` has and `Breeze-Dark` does not. `Breeze` worked for both.

**Icons: the icon theme must follow.** Breeze's ordinary icons are fixed colours. Icon theme `breeze` on
a dark palette is nearly invisible, and `breeze-dark` on a light one likewise (`icons-montage.png`).
Symbolic icons and window buttons follow the palette by themselves. Changing `icon-theme` took effect
in a running app (`mat1.png`, `mat2.png`). The user's real setting is `breeze` with a dark scheme, so this
problem exists on the desktop today.

### 3. Live reload: yes, but the module has to be loaded another way

| How the module is requested | Loaded under sway? |
|---|---|
| `gtk-modules=` in `settings.ini` | **No.** Tested from Python and from a C program |
| `GTK_MODULES=colorreload-gtk-module` in the app's environment | **Yes** |
| A D-Bus service named `org.gtk.Settings`, object `/org/gtk/Settings`, string property `Modules` | **Yes**, including for an app started before the service |

On Wayland, GTK 3 replaces the `settings.ini` value with whatever `org.gtk.Settings` says, or nothing
(source, `gdkscreen-wayland.c`). On this machine KDE's `kded6` provides that service (source), but it is
not normally running under sway. It was running during the trial because System Settings had been
opened a few minutes earlier (user journal).

| Write method | Result |
|---|---|
| In place | Recoloured, first update after about 2 ms |
| Atomic rename over the file | Recoloured, after about 102 ms |
| `colors.css` missing at start, created later | Recoloured |
| The folder `gtk-3.0` is a symbolic link | Recoloured |
| `colors.css` itself is a symbolic link and its target is rewritten | **Not recoloured** |
| Module not loaded | Not recoloured until restart |

Nothing was left stale. After each switch the window matched its earlier capture exactly, and a menu open
during the change matched a freshly opened one (0 pixels different). An app started on Materia
recoloured fully when `gtk-theme` was switched to Breeze.

### 4. Firefox: partly

**At start** it takes the palette. Computed colours, and captures `ff-dark-menus.png`,
`ff-light-menus.png`:

| Part | Dark | Light | Source of the colour |
|---|---|---|---|
| Tab bar | `#3c3836` | `#ebdbb2` | menu bar colour, so `theme_header_background_breeze` |
| Toolbar, selected tab | `#484848` | `#fcf3cf` | window colour mixed with 15% white: never an exact match |
| Text | `#ebdbb2` | `#3c3836` | |
| Sidebar, app menu | `#1d2021` | `#f9f5d7` | `theme_base_color_breeze` |
| Accent | `#83a598` | `#076678` | |
| Blank page | `#2b2a33` | `#f9f9fb` | Firefox's own, does not follow |
| Promotional cards | purple | lilac | Firefox's own, do not follow |

On a third palette (Nord) the reported accent was the dark window colour, not the accent. Not investigated.

**Rewriting `colors.css` alone changes nothing**, with or without the module. With
`XDG_CURRENT_DESKTOP=KDE` *and* the module it does recolour live; with KDE alone it does not. The
session is `sway`, so a nudge is needed.

**What works as a nudge**, given the module is loaded: a change of `gtk-theme` (to `Breeze-Dark` and
straight back is enough), or of `font-name`, even one that only changes spacing (`Noto Sans 10` to
`Noto Sans  10`). `icon-theme` and `cursor-blink-time` were tried only in a state that could not show
a result.

**With a portal running, which is the live situation, two things make Firefox drop Breeze** for its
built-in Adwaita colours (`#2e2e32` dark, `#ebebed` light):

- the palette and `color-scheme` disagree about light or dark, at start or later. After a
  `color-scheme` change with no nudge, it judges the new preference against the old colours and drops
  Breeze even though the files are right;
- `high-contrast` is flipped, even with everything matching. It stays wrong after the flip is undone
  (checked for 6 seconds).

A `font-name` or `gtk-theme` nudge afterwards repaired both. So the Firefox nudge must come last.

### 5. Plain GTK 4: yes

Breeze's GTK 4 stylesheet reads the same 69 names. `~/.config/gtk-4.0/gtk.css` must import `colors.css`.

| Setup | Theme used | Palette applied |
|---|---|---|
| No portal, nothing set | Adwaita, light | No |
| No portal, `gtk-theme-name=Breeze` in `gtk-4.0/settings.ini` | Breeze | Yes (`g4-dark-ini.png`) |
| No portal, `GTK_THEME=Breeze` | Breeze | Yes |
| Portal, `gtk-theme` set to `Breeze` | Breeze | Yes (`g4q-dark.png`) |

`GTK_THEME` is therefore not needed. Rewriting the file does nothing by itself. A `high-contrast` flip
or a `color-scheme` change makes the app re-read it. A `font-name` change was seen to pick up new colours
too, in one test.

### 6. libadwaita: yes

`gtk-4.0/gtk.css` imported a second file, `rustop.css`, holding the libadwaita names. At start the window,
view, header bar, cards and accent took the colours (`adwp-dark.png`). With the real portal and its gtk
backend on the private bus:

- rewriting the file alone: no change;
- `color-scheme` changed: re-read;
- `high-contrast` set to true, then false: re-read, with a 0.3 s pause and with none;
- the flip also worked with no portal at all, but `color-scheme` did not.

Final captures: `seq-winadw.py-nord.png`, `-light.png`, `-dark.png`.

## What a generator must write

**Files**

1. `~/.config/gtk-3.0/colors.css` and `~/.config/gtk-4.0/colors.css`: the same content, one
   `@define-color NAME #rrggbb;` line per name. Make each a real file, not a link.
2. `~/.config/gtk-4.0/rustop.css`: libadwaita names. Used here: `window_`, `view_`, `headerbar_`,
   `sidebar_`, `secondary_sidebar_`, `card_`, `dialog_`, `popover_`, `accent_`, `destructive_`, `error_`,
   `warning_` and `success_`, each with `bg_color` and `fg_color`; plus `accent_color`,
   `destructive_color`, `error_color`, `warning_color`, `success_color`, `headerbar_backdrop_color`,
   `headerbar_border_color` and `sidebar_backdrop_color`.
3. `~/.config/gtk-3.0/gtk.css` must contain `@import 'colors.css';`. `~/.config/gtk-4.0/gtk.css` must
   contain that line and `@import 'rustop.css';`. The `colors.css` lines are already there.

**Settings**, in `org.gnome.desktop.interface`

| Key | Dark scheme | Light scheme |
|---|---|---|
| `gtk-theme` | `Breeze` | `Breeze` |
| `color-scheme` | `prefer-dark` | `prefer-light` |
| `icon-theme` | `breeze-dark` | `breeze` |

`gtk-application-prefer-dark-theme` had no effect with Breeze in GTK 3. Setting it to match is harmless.

**Loading the module.** Either put `GTK_MODULES=colorreload-gtk-module` in the session environment
(apps already running miss it), or have `themed` own `org.gtk.Settings` with `Modules` set to
`colorreload-gtk-module`. The second reaches running apps but competes with `kded6` for the name.

**Order of an update** (this exact sequence was run):

1. Write all three colour files. GTK 3 files by atomic rename; the GTK 4 files were written in place.
2. Wait 0.2 s, so the GTK 3 module has reloaded (it needs about 0.1 s after a rename).
3. Set `color-scheme`.
4. Set `high-contrast` in `org.gnome.desktop.a11y.interface` to true, wait 0.3 s, restore it. This is for
   GTK 4 and libadwaita when light/dark did not change.
5. Wait 0.2 s, then nudge Firefox by changing the spacing in `font-name`.

`icon-theme` was not part of that run. Step 5 could instead flip `gtk-theme` to `Breeze-Dark` and back,
but running GTK 4 apps in dark mode show Adwaita in between.

**Names Breeze reads: 69**, the same in GTK 3 and GTK 4. All end in `_breeze`, omitted here. **Bold** means
seen painting a surface in this trial.

- Window and text: **theme_bg_color**, **theme_fg_color**, **theme_base_color**, **theme_text_color**,
  **theme_selected_bg_color**, **theme_selected_fg_color**, theme_hovering_selected_bg_color,
  content_view_bg, theme_view_active_decoration_color, theme_view_hover_decoration_color,
  **link_color**, link_visited_color, print_paper_backdrop
- Unfocused: **theme_unfocused_bg_color**, **theme_unfocused_fg_color**, **theme_unfocused_base_color**,
  **theme_unfocused_text_color**, **theme_unfocused_selected_bg_color**,
  theme_unfocused_selected_bg_color_alt, theme_unfocused_selected_fg_color,
  **theme_unfocused_view_bg_color**, **theme_unfocused_view_text_color**, unfocused_insensitive_color
- Borders: **borders**, **unfocused_borders**, **insensitive_borders**, **unfocused_insensitive_borders**
- Disabled: insensitive_bg_color, **insensitive_fg_color**, **insensitive_base_color**,
  **insensitive_base_fg_color**, insensitive_selected_fg_color, insensitive_unfocused_bg_color,
  **insensitive_unfocused_fg_color**, insensitive_unfocused_selected_fg_color
- Buttons, each starting `theme_button_`: **background_normal**, **background_insensitive**,
  **background_backdrop**, background_backdrop_insensitive, **decoration_hover**,
  decoration_hover_insensitive, **decoration_focus**, decoration_focus_insensitive,
  decoration_focus_backdrop, **foreground_normal**, foreground_insensitive, foreground_active,
  foreground_active_insensitive, foreground_backdrop, foreground_backdrop_insensitive
- Header: **theme_titlebar_background**, **theme_titlebar_background_backdrop**,
  theme_titlebar_background_light, **theme_titlebar_foreground**, **theme_titlebar_foreground_backdrop**,
  theme_titlebar_foreground_insensitive, **theme_header_background**, **theme_header_background_backdrop**
- Status: error_color, error_color_backdrop, warning_color, warning_color_backdrop,
  warning_color_insensitive, warning_color_insensitive_backdrop, success_color, success_color_backdrop
- Tooltips: tooltip_background, tooltip_text, tooltip_border

"Not bold" does not mean unused: hover, pressed, tooltip and warning states were not exercised. Write all
69. KDE's own file has 84 names; it lacks `print_paper_backdrop_breeze` and
`unfocused_insensitive_color_breeze`, and has 17 that Breeze does not read. The trial wrote all 86.
Breeze reads but never defines `theme_header_background_breeze`, `theme_header_background_backdrop_breeze`
and `unfocused_insensitive_color_breeze`, so those have no fallback.

## Traps

1. **KDE overwrites the files.** When `kded6` starts, it applies all its settings: it rewrites both
   `colors.css` files and also sets `color-scheme`, icon theme and fonts (source). The real files carry the
   time 20:28:56, two seconds after `kded6` started at 20:28:54 when System Settings was in use. It also
   rewrites on KDE colour changes. rustop's export will be lost unless KDE's own colours match, or `themed`
   notices and writes again, or that kded module is disabled.
2. **`gtk-modules=` in `settings.ini` looks right and does nothing under sway.** Live reload may seem to
   work on days when `kded6` happens to be running.
3. **The high-contrast flip breaks Firefox** until a later nudge.
4. **`Breeze-Dark` is wrong for GTK 4** in dark mode.
5. **A mismatch between palette and `color-scheme`** makes Firefox drop Breeze.
6. **The font nudge must differ from the current value.** The real `font-name` is already `Noto Sans  10`
   with two spaces. A crash between nudge and restore is harmless, because both spellings are the same font.
   A crash during the high-contrast flip is not, so save the original value first.
7. **With the theme named exactly `Breeze`**, `kded6` also installs its own window button images and a
   second module, `window-decorations-gtk-module` (source; not tested).
8. GTK 4 uses the portal only if the bus lists it as *activatable* (source). The private bus lists nothing,
   so the GTK 4 portal tests used `GDK_DEBUG=portals`. The live bus should not need it (inferred).

## Not tested

- Any real app other than Firefox, and anything on the live session.
- Firefox with the module loaded through `org.gtk.Settings`; the trial used `GTK_MODULES`. The live Firefox
  does have the module loaded without that variable.
- Hover, pressed and tooltip colours; the headless seat has no pointer.
- Apps under XWayland, GTK 2 and Flatpak apps.
- `kded6` and rustop writing at the same time.
- Whether the brief high-contrast flip is visible to the eye.
- The font nudge's effect on layout in large apps.

## How it was run

- Off-screen sway from `statusbar/scripts/headless start`, with `STATUSBAR_HEADLESS_DIR` in its own folder
  under `/run/user/1000`.
- Private bus: `dbus-daemon --fork --print-pid --config-file=blueferry-panel/scripts/test-bus.conf
  --address=unix:path=…`. Do not add `--session`: it conflicts with `--config-file` and the bus does not start.
- Every program ran through a wrapper using `env -i`, so nothing from the live session leaked in. It set
  scratch `HOME` and `XDG_*` folders, `GSETTINGS_BACKEND=keyfile`, `XDG_CURRENT_DESKTOP=sway`, the headless
  display and the private bus. Under it `gtk-theme` first read `'Adwaita'`, not the real `'Materia'`.
- Test windows were small PyGObject programs. Colours were counted per widget from `grim` captures.
- Portal: `/usr/lib/xdg-desktop-portal-gtk`, then `/usr/lib/xdg-desktop-portal`, with
  `DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent`.
- Firefox: `--profile … --no-remote --new-instance --marionette --remote-allow-system-access` with
  `MOZ_REMOTE_ALLOW_SYSTEM_ACCESS=1`; its colours were read over Marionette. The striped address bar in the
  captures is Firefox's sign of remote control. Set `toolkit.startup.max_resumed_crashes` to `-1`, or
  repeated kills make it start in its safe-mode prompt.
- Scripts are beside the captures: `run`, `lib.sh`, `gen.py` (palette to names), `genadw.py`, `win3.py`,
  `win4.py`, `winadw.py`, `gtksettings_provider.py`, `timing.py`, `mar.py`.

Checked at the end: the real `gtk-theme` is `'Materia'`, `color-scheme` is `'prefer-dark'`, the real GTK files and settings database have not changed since before the trial, and nothing started by the trial is still running.
