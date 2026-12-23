# Desktop theme sources and targets for rustop

Research for milestones 3 (import) and 4 (export) of
[the theme system design](../specs/2026-12-22-theme-system-design.md). Date: 2026-12-22.

**How claims are marked.** *Verified* means it was read in current source code or documentation, read
on this machine, or observed in a test described in [Tests run](#tests-run). *Inferred* means it
follows from something verified, or comes from general knowledge that was not checked. A mark at the
end of a paragraph, bullet or table applies to all of it unless a part is marked separately. Source
links point at development branches unless a version is shown, so a link can move ahead of an
installed release.

## Contents

1. [Main conclusions](#main-conclusions)
2. [Summary table](#summary-table)
3. [Popularity ranking](#popularity-ranking)
4. [Desktops: what can be imported](#desktops-what-can-be-imported)
5. [Toolkits: how to export](#toolkits-how-to-export)
6. [Recommended mapping and extrapolation](#recommended-mapping-and-extrapolation)
7. [What this machine has](#what-this-machine-has)
8. [Tests run](#tests-run)
9. [Open questions and unverified points](#open-questions-and-unverified-points)

## Main conclusions

1. **Build four importers, not ten.** They are the KDE colour scheme, the COSMIC palette, the LXQt
   palette, and "the current GTK theme". The GTK importer covers Xfce, Cinnamon, MATE, LXDE and
   Budgie. GNOME needs a small extra: a fixed colour table plus the chosen accent.
2. **No desktop supplies all 16 base16 colours.** COSMIC comes closest, with every hue except brown.
   KDE supplies about five hues. GTK themes usually supply an accent, red, yellow and green.
3. **The rustop palette has nowhere to put an accent that is not blue.** The design defines `accent`
   as base0D, the blue slot. A desktop with a pink accent either loses it or gets pink where apps ask
   for "blue". This needs a decision before milestone 3; see
   [The accent problem](#the-accent-problem).
4. **Qt 6 export already works live on this machine.** `plasma-apply-colorscheme` recoloured a running
   Qt 6 app with no Plasma session. It has two traps where it reports success and changes nothing.
5. **GTK is the biggest obstacle under sway.** Many GTK 3 themes, including the one selected here
   (Materia), have their colours written in as fixed values, so overriding named colours barely
   affects them. Colour export needs a theme built on named colours: `adw-gtk3` or Breeze.
6. **Running GTK 4 apps can be recoloured without a new process.** `gtk.css` must import the colour
   file, and one accessibility setting must be flipped and restored. The key step was tested; the
   whole chain was not.
7. **The settings are shared between desktops.** Writing `kdeglobals` or the GNOME interface settings
   also changes what Plasma, GNOME and Budgie show at their next login.

## Summary table

"Live reload" means that running apps change colour under sway without a restart.

| Desktop | Rank | Import | Colours available | Export route | Live reload |
|---|---|---|---|---|---|
| KDE Plasma | 1 | Straightforward | 12 roles in each of 7 groups; about 5 distinct hues | `.colors` file plus `plasma-apply-colorscheme` | Yes for Qt 6 (tested) |
| GNOME | 2 | Possible with caveats | Light/dark, 9 accents, and libadwaita's fixed palette | Named colours in `gtk.css` | GTK 4 yes with the flip; GTK 3 see below |
| Xfce | 3 | Possible with caveats | Those of the GTK theme | GTK route | As GTK |
| Cinnamon | 4 | Possible with caveats | Those of the GTK theme, plus an accent | GTK route | As GTK |
| MATE | 5 | Possible with caveats | Those of the GTK theme | GTK route | As GTK |
| COSMIC | 6 | Straightforward | 32 palette colours, plus derived roles | Light/dark only is practical | Light/dark: expected |
| LXQt | 7 | Straightforward | 10 roles, usually 2 or 3 hues | `lxqt.conf`, only for its own Qt plugin | Only with that plugin |
| LXDE | 8 | Possible with caveats | Those of the GTK theme | GTK route | As GTK |
| Enlightenment | 9 | Not feasible | Binary palette file | None | No |
| Budgie | 10 | Possible with caveats | Those of the GTK theme | GTK route | As GTK |
| *Pantheon* (near the cut) | 11 | Possible with caveats | 11 accents and a fixed palette | GTK route | As GTK |
| *Deepin* (near the cut) | 12 | Possible, low value | Light/dark and one accent | None recommended | No |

The rank basis is described in the next section.

## Popularity ranking

There is no authoritative count. A search for a 2026 survey with desktop shares found nothing with a
stated method. This ranking combines three live counts, read on 2026-12-22 (all verified):

- **Arch pkgstats**, November 2026: share of 33,571 reporting systems with the package installed.
  Example: [plasma-workspace](https://pkgstats.archlinux.de/api/packages/plasma-workspace).
- **[Debian popularity contest](https://popcon.debian.org/by_inst)**: installs among about 298,000
  reporting systems.
- **[GamingOnLinux user survey](https://www.gamingonlinux.com/users/statistics/)**: 631 answers to
  "Desktop Environment".

| Rank | Desktop | Arch | Debian installs | GamingOnLinux |
|---|---|---|---|---|
| 1 | KDE Plasma (`plasma-workspace`) | 44.0% | 34,455 | 60.9% |
| 2 | GNOME (`gnome-shell`) | 16.3% | 70,661 | 15.7% |
| 3 | Xfce (`xfce4-session`) | 9.8% | 34,312 | 3.8% |
| 4 | Cinnamon | 2.6% | 11,793 | 6.7% |
| 5 | MATE (`mate-panel`) | 1.3% | 10,397 | 1.3% |
| 6 | COSMIC (`cosmic-session`) | 2.6% | 51 | 1.7% |
| 7 | LXQt (`lxqt-session`) | 2.0% | 6,158 | 0.6% |
| 8 | LXDE (`lxde-common`; Debian figure is `lxsession`) | 1.7% | 7,135 | not listed |
| 9 | Enlightenment | 0.8% | 283 | not listed |
| 10 | Budgie (`budgie-desktop`; Debian figure is `budgie-core`) | 0.5% | 212 | 0.2% |
| 11 | Pantheon (`gala`) | 0.1% | 1 | 0.3% |
| 12 | Deepin (`deepin-session-shell`; Debian figure is `dde-session-shell`) | 0.1% | 3 | not listed |

**Confidence.** High for the first four as a group and for Plasma and GNOME leading. Which of those
two is first depends on the source: Debian installs GNOME far more often. Medium for ranks 5 to 7.
Low for 8 to 12, for these reasons:

- Installed does not mean used, and one machine can report several desktops.
- `lxsession` is also installed by people who do not run LXDE, so its figure is inflated (inferred).
- Pantheon and Deepin are mainly used on elementary OS and deepin, which none of these sources count
  (inferred). Both are therefore covered below.
- COSMIC is the default on Pop!_OS, also not counted here (inferred). It releases often:
  [1.12.0 came out on 2026-12-01](https://github.com/pop-os/cosmic-epoch/releases) (verified).

**Tiling window managers.** The sources count these beside desktops. On Arch, Hyprland has 20.8%, more
than GNOME, and sway 11.8%, i3 9.6% and niri 8.2%. GamingOnLinux lists "Window Manager Only" at 6.5%
(verified). They are excluded as requested, and define no toolkit theme of their own (inferred).

## Desktops: what can be imported

### KDE Plasma

**Rating: straightforward.**

**Where the colours are.** `~/.config/kdeglobals` is an INI file. When a scheme is applied, its colours
are copied into it, so the file holds the final result, accent included. The groups are
`[Colors:View]`, `[Colors:Window]`, `[Colors:Button]`, `[Colors:Selection]`, `[Colors:Tooltip]`,
`[Colors:Complementary]` and, optionally, `[Colors:Header]`. Values are `red,green,blue` in decimal
(verified: [colorsapplicator.cpp](https://invent.kde.org/plasma/plasma-workspace/-/blob/master/kcms/colors/colorsapplicator.cpp), and this machine).

Scheme files are `color-schemes/<id>.colors` under `~/.local/share` or `/usr/share`, in the same format
(verified: [plasma-apply-colorscheme.cpp](https://invent.kde.org/plasma/plasma-workspace/-/blob/master/kcms/colors/plasma-apply-colorscheme.cpp)).

**What is defined.** Each group has 12 roles (verified):

- `BackgroundNormal`, `BackgroundAlternate`
- `ForegroundNormal`, `ForegroundInactive`, `ForegroundActive`, `ForegroundLink`, `ForegroundVisited`
- `ForegroundNegative` (error), `ForegroundNeutral` (warning), `ForegroundPositive` (success)
- `DecorationFocus`, `DecorationHover` (both follow the accent)

There is no terminal colour set here. Konsole keeps one separately, with `Color0` to `Color7` and
`Intense` variants (verified: [Breeze.colorscheme](https://github.com/KDE/konsole/blob/master/data/color-schemes/Breeze.colorscheme)).

**Which theme is active.** The name is `[General] ColorScheme`, and the default is `BreezeLight`
(verified: [colorssettings.kcfg](https://invent.kde.org/plasma/plasma-workspace/-/blob/master/kcms/colors/colorssettings.kcfg)).
There is a catch. If the scheme came from a Global Theme, the name can be only in
`~/.config/kdedefaults/kdeglobals`. That is the case on this machine. Plasma adds that folder to the
search path itself at startup, so it is not searched under sway
(verified: [startplasma.cpp](https://invent.kde.org/plasma/plasma-workspace/-/blob/master/startkde/startplasma.cpp)).

Find the name in this order:

1. `~/.config/kdeglobals`, `[General] ColorScheme`.
2. `~/.config/kdedefaults/kdeglobals`, the same key.
3. `[General] ColorSchemeHash` in `kdeglobals`. It is the SHA-1 of the `.colors` file. Hash the
   installed scheme files and compare. On this machine it matched `BreezeDark.colors` (verified).

A separate `[General] AccentColor` may be set (verified). For light or dark, compare the background
with the text rather than trusting the name; KDE itself decides from the window background
(verified: [khintssettings.cpp](https://invent.kde.org/plasma/plasma-integration/-/blob/master/qt6/src/platformtheme/khintssettings.cpp)).

**Without the session:** yes, these are plain files (verified). If `kdeglobals` has no `Colors:` groups,
read the scheme file by name.

**Licensing and stability.** The format has been stable for years (inferred). Breeze Dark is
`LGPL-2.0-or-later` (verified on this machine). Importing at run time on the user's machine
redistributes nothing; do not commit an imported scheme to the repository.

### GNOME

**Rating: possible with caveats.** GNOME has no user-selectable colour scheme, only light/dark and an
accent. The rest is libadwaita's fixed design.

**Active settings**, in the GSettings schema `org.gnome.desktop.interface`:

| Key | Meaning |
|---|---|
| `color-scheme` | `default`, `prefer-dark` or `prefer-light` |
| `accent-color` | a name from the list below |
| `gtk-theme` | theme for GTK 3 and for GTK 4 apps that do not use libadwaita |

The first two were read on this machine (verified).

**The nine accents** (verified: [adw-accent-color.c](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-accent-color.c)):

| blue | teal | green | yellow | orange | red | pink | purple | slate |
|---|---|---|---|---|---|---|---|---|
| `#3584e4` | `#2190a4` | `#3a944a` | `#c88800` | `#ed5b00` | `#e62d42` | `#d56199` | `#9141ac` | `#6f8396` |

**The fixed colours** (verified: [_colors.scss](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/stylesheet/_colors.scss),
[CSS variables](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/doc/css-variables.md)):

| Role | Light | Dark |
|---|---|---|
| window background | `#fafafb` | `#222226` |
| view background | `#ffffff` | `#1d1d20` |
| header bar | `#ffffff` | `#2e2e32` |
| dialog background | `#fafafb` | `#36363a` |
| text | near-black at 80% opacity | white |

There is also a named palette with five shades each of blue, green, yellow, orange, red, purple and
brown. The middle shades are `#3584e4`, `#33d17a`, `#f6d32d`, `#ff7800`, `#e01b24`, `#9141ac` and
`#986a44` (verified). That covers every base16 hue except cyan, for which the teal accent is a natural
stand-in. The installed libadwaita 1.10.0 stylesheet has 108 distinct named colours (verified).

**Caveats.**

- The result looks almost the same for every GNOME user. A built-in "Adwaita dark/light" table plus
  the accent is all there is to import.
- The colours change between releases, so record the version the table came from.
- If the user has their own `~/.config/gtk-4.0/gtk.css`, its `@define-color` lines should win.

**Without the session:** yes, `gsettings get` works under sway (verified).

### Xfce

**Rating: possible with caveats.** Xfce only names a GTK theme.

- The active theme is the `xsettings` channel property `/Net/ThemeName`; the default is `Adwaita`
  (verified: [xsettings.xml](https://github.com/xfce-mirror/xfce4-settings/blob/master/xfsettingsd/xsettings.xml)).
  It is stored in `~/.config/xfce4/xfconf/xfce-perchannel-xml/xsettings.xml` (inferred). A missing
  file means the defaults.
- There is no separate colour or accent setting. Light/dark is derived from the theme name and copied
  to the GNOME `color-scheme` key
  (verified: [appearance-settings](https://github.com/xfce-mirror/xfce4-settings/blob/master/dialogs/appearance-settings/main.c)).
- Newer versions can also switch themes on a schedule, so the active name may change by itself
  (verified: [theme-schedule.c](https://github.com/xfce-mirror/xfce4-settings/blob/master/xfsettingsd/theme-schedule.c)).
- Its terminal keeps a palette in the `xfce4-terminal` channel, preference `color-palette`
  (verified: [terminal-preferences.c](https://github.com/xfce-mirror/xfce4-terminal/blob/master/terminal/terminal-preferences.c)).

The file can be read without the session (inferred). The colours come from the GTK theme; see
[Reading colours from a GTK theme](#reading-colours-from-a-gtk-theme).

### Cinnamon

**Rating: possible with caveats.**

- GTK theme: `org.cinnamon.desktop.interface gtk-theme`, default `Adwaita`
  (verified: [schema](https://github.com/linuxmint/cinnamon-desktop/blob/master/schemas/org.cinnamon.desktop.interface.gschema.xml.in)).
- Panel and menu theme: `org.cinnamon.theme name`, a separate CSS theme
  (verified: [schema](https://github.com/linuxmint/cinnamon/blob/master/data/org.cinnamon.gschema.xml)). Ignore it.
- Light/dark and accent: `org.x.apps.portal`, keys `color-scheme` and `accent-rgb` (a hex string,
  empty by default) (verified: [schema](https://github.com/linuxmint/xapp/blob/master/schemas/org.x.apps.gschema.xml)).
- Cinnamon's portal takes the accent from the GTK theme's `accent_color` first and uses `accent-rgb`
  only if that is missing (verified: [settings.c](https://github.com/linuxmint/xdg-desktop-portal-xapp/blob/master/src/settings.c)).
  The importer should do the same.
- Mint's own style files in `/usr/share/cinnamon/styles.d/*.styles` are JSON. They link theme names to
  a display `color` (verified: [cs_themes.py](https://github.com/linuxmint/cinnamon/blob/master/files/usr/share/cinnamon/cinnamon-settings/modules/cs_themes.py)).
  This is an internal format; use it only as a fallback for the accent.

The settings can be read without the session, through `gsettings` or `dconf` (inferred).

### MATE

**Rating: possible with caveats.**

- GTK theme: `org.mate.interface gtk-theme`, default `Menta`.
- `org.mate.interface gtk-color-scheme` is a list of `name:color` lines, empty by default. When set,
  it should override the theme's colours. It is a leftover from GTK 2 and rarely set (the last part is
  inferred).
- Do not mistake `gtk-color-palette` for a theme. It is the swatch list of the colour picker.

(Verified: [schema](https://github.com/mate-desktop/mate-desktop/blob/master/schemas/org.mate.interface.gschema.xml).)

MATE Terminal has a real 16-colour `palette`, and `use-theme-colors`, which is on by default
(verified: [schema](https://github.com/mate-desktop/mate-terminal/blob/master/src/org.mate.terminal.gschema.xml.in)).
The settings can be read without the session (inferred).

### COSMIC

**Rating: straightforward, and the richest source.**

**Where the colours are.** COSMIC stores one small file per setting, in RON (Rusty Object Notation, a
text format that resembles Rust values). The folders are under `~/.config/cosmic/`
(verified: [theme.rs](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/model/theme.rs),
[mode.rs](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/model/mode.rs),
[cosmic-config](https://github.com/pop-os/libcosmic/blob/master/cosmic-config/src/lib.rs)):

| Path | Contents |
|---|---|
| `com.system76.CosmicTheme.Mode/v1/is_dark` | which theme is active |
| `com.system76.CosmicTheme.Mode/v1/auto_switch` | whether it follows day and night |
| `com.system76.CosmicTheme.Dark/v2/` and `…Light/v2/` | the finished theme |
| `com.system76.CosmicTheme.Dark.Builder/v2/` and `…Light.Builder/v2/` | the user's choices |

Files needed from the finished theme are `palette`, `background`, `accent`, `success`, `warning`,
`destructive` and `name`. System defaults can be in `/usr/share/cosmic/` with the same layout.

**What is defined** (verified: [cosmic_palette.rs](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/model/cosmic_palette.rs)).
The palette has a name and 32 colours:

- `bright_red`, `bright_green`, `bright_orange`
- `gray_1`, `gray_2`, and `neutral_0` to `neutral_10`
- `accent_blue`, `_indigo`, `_purple`, `_pink`, `_red`, `_orange`, `_yellow`, `_green`, `_warm_grey`
- `ext_warm_grey`, `ext_orange`, `ext_yellow`, `ext_blue`, `ext_purple`, `ext_pink`, `ext_indigo`

`background`, `primary` and `secondary` add `base` (fill), `on` (text) and `component` colours.

**Caveats.**

- The format is versioned and internal. Version 2 is current; COSMIC itself falls back to the previous
  version's folder (verified). The importer should accept `v2`, then `v1`.
- A colour can be a hex string with alpha, or a structure of red, green, blue and alpha numbers
  (verified: [color.rs](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/model/color.rs)).
  A parser has to accept both.
- Folders can exist without files. That is the case on this machine (verified), so test for files.
- An untouched COSMIC may have written no theme files (inferred). The fallback is its built-in
  [dark.ron](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/model/dark.ron) or
  [light.ron](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/model/light.ron).
- libcosmic is under the Mozilla Public License 2.0 (verified:
  [LICENSE](https://github.com/pop-os/libcosmic/blob/master/LICENSE)). Copying those two files needs
  that notice.
- The project rule against new dependencies rules out using libcosmic or the `ron` crate. A small
  hand-written reader for these few files is enough (inferred).

### LXQt

**Rating: straightforward, but few colours.**

`~/.config/lxqt/lxqt.conf`, group `[Palette]`, holds ten hex colours (verified:
[lxqtplatformtheme.cpp](https://github.com/lxqt/lxqt-qtplugin/blob/master/src/lxqtplatformtheme.cpp)):

- `window_color`, `window_text_color`, `base_color`, `text_color`
- `highlight_color`, `highlighted_text_color`
- `link_color`, `link_visited_color`
- `tooltip_base_color`, `tooltip_text_color`

Only `window_color` has a default there (`#efefef`); others can be absent. There are no error, warning
or success colours (verified).

The configuration does not appear to record a palette name; only colours are read (verified in the
plugin). Saved palettes are separate files in the same format, installed in LXQt's `palettes` folder
(verified: [lxqt-themes](https://github.com/lxqt/lxqt-themes/tree/master/palettes)). To get a name,
compare the colours with those files. The `theme` key names the panel's style sheet, not the app
colours; ignore it.

The file can be read without the session (inferred).

### LXDE

**Rating: possible with caveats, low priority.**

The default configuration names the theme as `sNet/ThemeName=Clearlooks`
(verified: [desktop.conf](https://github.com/lxde/lxde-common/blob/master/desktop.conf)). The user's copy
is `~/.config/lxsession/LXDE/desktop.conf` (inferred). LXDE also has an `sGtk/ColorScheme` key that can
override colours (inferred). Its default Clearlooks is a GTK 2 theme, which the GTK 3 importer cannot
read (inferred). The file can be read without the session (inferred).

### Enlightenment

**Rating: not feasible at reasonable cost.**

Its toolkit does have named palettes, stored as `colors/<name>.pal`. They are binary files in the
project's own Eet format (verified:
[elm_config.c](https://github.com/Enlightenment/efl/blob/master/src/lib/elementary/elm_config.c)).
Reading them needs the Enlightenment libraries or a decoder for that format, and few users would
benefit. If it is ever wanted, its command-line decoder `eet` could be run when installed (inferred).

### Budgie

**Rating: possible with caveats.**

Budgie uses GNOME's keys: `org.gnome.desktop.interface gtk-theme`, plus its own
`com.solus-project.budgie-panel dark-theme`, which it copies to the GNOME `color-scheme` key
(verified: [settings.vala](https://github.com/BuddiesOfBudgie/budgie-desktop/blob/main/src/daemon/settings.vala),
[schema](https://github.com/BuddiesOfBudgie/budgie-desktop/blob/main/src/panel/com.solus-project.budgie-panel.gschema.xml)).
It also writes the theme names to `~/.config/gtk-3.0/settings.ini` (verified, same file).

**One key, several desktops.** GNOME, Budgie, Plasma's GTK helper and COSMIC all write the same
`gtk-theme` key. When several are installed, the value belongs to whichever ran last, and it cannot be
attributed. This machine has that situation. The picker should therefore offer "Current GTK theme
(Materia)", not "Budgie".

### Pantheon (elementary OS)

**Rating: possible with caveats.** It works like GNOME: a fixed palette plus an accent.

- The accent is `io.elementary.settings-daemon.interface accent-color`: `automatic`, `red`, `orange`,
  `yellow`, `green`, `mint`, `blue`, `purple`, `pink`, `brown`, `gray` or `latte`
  (verified: [schema](https://github.com/elementary/settings-daemon/blob/main/data/io.elementary.settings-daemon.gschema.xml)).
- The GTK theme name encodes the result, for example `io.elementary.stylesheet.blueberry`. That also
  resolves `automatic`, which follows the wallpaper (verified:
  [AccentColorManager.vala](https://github.com/elementary/settings-daemon/blob/main/src/Backends/AccentColorManager.vala)).
- The stylesheet exports its palette as named colours, five shades per hue, such as `STRAWBERRY_500`
  (`#c6262e`) (verified: [_palette.scss](https://github.com/elementary/stylesheet/blob/main/src/gtk-4.0/_palette.scss)).
  Red, orange, yellow, green, mint, blue, purple and brown all exist, so every base16 hue has a source.
- Light/dark is `io.elementary.settings-daemon.prefers-color-scheme color-scheme` (verified, same schema).

### Deepin

**Rating: possible, but low value.**

Settings use Deepin's own store, identified as `org.deepin.dde.appearance`. Keys include
`Global_Theme` (default `nirvana.light`, so the variant is in the name), `Gtk_Theme` and
`Active_Colors` (verified: [defaults](https://github.com/linuxdeepin/dde-appearance/blob/master/misc/dconfig/org.deepin.dde.appearance.json)).
User values are kept below `~/.config/dsg/configs/`
(verified: [dconfigfile.cpp](https://github.com/linuxdeepin/dtkcore/blob/master/src/dconfigfile.cpp)); the exact
file name was not confirmed. The other colours are in program code (inferred), so the import would give
light/dark and one accent.

### Reading colours from a GTK theme

Xfce, Cinnamon, MATE, LXDE and Budgie all lead here.

1. Find `<name>/gtk-3.0/gtk.css` in `~/.local/share/themes`, `~/.themes`, then `/usr/share/themes`
   (inferred search order).
2. Read the `@define-color <name> <value>;` lines. Follow references such as `@other_name` and
   `@import` of files in the theme folder.
3. Flatten transparent colours onto the background. Materia's text, for example, is
   `rgba(255, 255, 255, 0.87)`.

GTK's own list of public names includes `theme_bg_color`, `theme_fg_color`, `theme_base_color`,
`theme_text_color`, `theme_selected_bg_color`, `theme_selected_fg_color`, `insensitive_fg_color`,
`borders`, `warning_color`, `error_color` and `success_color`
(verified: [_colors-public.scss](https://gitlab.gnome.org/GNOME/gtk/-/blob/gtk-3-24/gtk/theme/Adwaita/_colors-public.scss)).

| Theme here | Named colours | Note |
|---|---|---|
| Materia-dark | 31 | uses the public names |
| Breeze-Dark | 101 | names end in `_breeze` |
| Adwaita, Adwaita-dark | 0 | a short stub; the real theme is inside the GTK library |

(Verified on this machine.) So the importer needs a built-in Adwaita table, `_breeze` as an accepted
suffix, and a clear "this theme does not state its colours" result. Do not guess colours from other CSS
rules.

### Terminal palettes as a better source of hues

A terminal profile is the one place where a desktop user often has a full set of eight or 16 hues.
Konsole, MATE Terminal, Xfce Terminal and GNOME Terminal all store one (verified for the first three
above; GNOME Terminal: [schema](https://github.com/GNOME/gnome-terminal/blob/master/src/org.gnome.Terminal.gschema.xml)).

This is not recommended as the default. The terminal colours are often unrelated to the desktop
theme, and choosing the active profile adds work. It is a good later option for filling missing hues.

## Toolkits: how to export

### GTK 3

**Selecting a theme.** On Wayland, GTK 3 reads `org.gnome.desktop.interface gtk-theme` directly and
follows changes while running. It uses the settings portal only when sandboxed
(verified: [gdkscreen-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/gtk-3-24/gdk/wayland/gdkscreen-wayland.c)).
No GNOME settings daemon is needed.

- The theme name in `settings.ini` is overridden by that key on Wayland. This is
  [documented by sway](https://github.com/swaywm/sway/wiki/GTK-3-settings-on-Wayland) (verified).
- GTK 3 does not follow `color-scheme`. Dark is chosen by theme name or by
  `gtk-application-prefer-dark-theme` in `settings.ini` (verified: the key is absent from that source
  file, and sway's page says the setting is still read from `settings.ini`).
- The `GTK_THEME` environment variable overrides everything (verified:
  [gtksettings.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/gtk-3-24/gtk/gtksettings.c)). It should stay unset.

**Applying arbitrary colours.** `~/.config/gtk-3.0/gtk.css` can redefine named colours, but only has an
effect where the theme refers to them:

| GTK 3 theme | References to named colours | Fixed colour values | Can be recoloured |
|---|---|---|---|
| Adwaita-dark (GTK's own) | 1 | 1,247 | No |
| Materia-dark (selected family here) | 1 | 1,161 | No |
| Breeze-Dark (installed) | 889 | 131 | Yes, `_breeze` names |
| adw-gtk3-dark (not installed) | 1,188 | 317 | Yes, libadwaita names |

(Verified by counting in each stylesheet.)

**Recommendation.** Use [adw-gtk3](https://github.com/lassekongo83/adw-gtk3). It takes the same colour
names as libadwaita, so one generated file serves GTK 3 and GTK 4. COSMIC does the same: it selects
`adw-gtk3` when present
(verified: [theme.rs](https://github.com/pop-os/cosmic-settings-daemon/blob/master/src/theme.rs)). It is in the
Arch repositories as `adw-gtk-theme`, and licensed LGPL-2.1 (verified). Breeze is the fallback here
because it is already installed.

**Live reload.** GTK 3 reads the user's `gtk.css` once (verified). There are two ways round this:

- KDE's `colorreload-gtk-module` watches `~/.config/gtk-3.0/colors.css`, exactly that name, and reloads
  it (verified: [reloader.c](https://invent.kde.org/plasma/kde-gtk-config/-/blob/master/color-reload-module/reloader.c)).
  It is installed and enabled here (verified). It should work under sway (inferred, not tested).
- Generate complete themes under two alternating names and switch `gtk-theme` between them. This needs
  no module but does need a full theme per scheme (inferred).

### GTK 4 and libadwaita

**Selecting a theme.** On Wayland, GTK 4.24.2 gets its settings only from the settings portal. Without
one it uses built-in defaults (verified:
[gdksettings-wayland.c, 4.24.2](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.24.2/gdk/wayland/gdksettings-wayland.c)).
`xdg-desktop-portal-gtk` is therefore required under sway. It serves the GNOME keys and announces
changes (verified: [settings.c](https://github.com/flatpak/xdg-desktop-portal-gtk/blob/main/src/settings.c)).

libadwaita apps ignore `gtk-theme`: the library sets an empty theme and loads its own stylesheet
(verified: [adw-style-manager.c, 1.10.0](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/1.10.0/src/adw-style-manager.c)).
They can only be recoloured, not switched to a named theme.

**Applying arbitrary colours.** `~/.config/gtk-4.0/gtk.css` is loaded at user priority, above the
library's stylesheet (verified: [gtksettings.c, 4.24.2](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.24.2/gtk/gtksettings.c)).
libadwaita 1.10 still takes its colours from `@define-color` names such as `window_bg_color`,
`view_bg_color`, `headerbar_bg_color`, `sidebar_bg_color`, `card_bg_color`, `dialog_bg_color`,
`popover_bg_color`, `accent_bg_color`, `error_bg_color`, `warning_bg_color` and `success_bg_color`,
each with an `_fg_color` partner (verified, `_colors.scss` above). GNOME documents these overrides for
applications, not for users, so a release may rename them (the second part is inferred).

Two existing mappings to copy from: [Stylix's template](https://github.com/nix-community/stylix/blob/master/modules/gtk/gtk.css.mustache),
which starts from base16, and [COSMIC's exporter](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/output/gtk4_output.rs).

**Live reload, without a daemon.** GTK 4.24 re-parses the user stylesheet when the light/dark or
contrast preference changes. It re-uses its saved copy of `gtk.css`, but reads imported files again
from disk (verified in [gtkcssprovider.c, 4.24.2](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.24.2/gtk/gtkcssprovider.c),
and by [test 1](#tests-run)). The method is therefore:

1. Keep `gtk.css` constant, with a line `@import 'rustop.css';`.
2. Write the new colours to `rustop.css` beside it.
3. Flip `org.gnome.desktop.a11y.interface high-contrast`, wait for the change to be announced, and
   restore it.

KDE uses this trick. It waits for the portal's announcement or 250 ms, and saves the original value
first so that a crash cannot leave high contrast on
(verified: [gtkconfig.cpp](https://invent.kde.org/plasma/kde-gtk-config/-/blob/master/kded/gtkconfig.cpp)).
rustop should do the same. Side effects: apps may flicker briefly, and an app that was started before
the import line existed needs one restart (inferred).

**File ownership.** Other programs write these files too (verified):

- Plasma's helper adds `@import 'colors.css';` to `gtk.css` and rewrites `colors.css`
  ([custom_css.cpp](https://invent.kde.org/plasma/kde-gtk-config/-/blob/master/kded/config_editor/custom_css.cpp)).
- COSMIC replaces `gtk.css` with a symbolic link and renames the old file to `gtk.css.bak`.

rustop should add one import line and own only `rustop.css`. It must check whether `gtk.css` is a
symbolic link before writing, because configuration files on this machine often are.

### GTK apps under XWayland

Apps using X11 read their theme from an XSettings daemon such as `xsettingsd`. It reloads
`~/.config/xsettingsd/xsettingsd.conf` on a `HUP` signal
(verified: [README](https://codeberg.org/derat/xsettingsd)). It is installed here but was not running.
This route selects a named theme and carries no colours. It matters only for old apps.

### Qt 6

**Which plugin decides.** `QT_QPA_PLATFORMTHEME` selects the platform theme. It is `kde` in this sway
session, and Plasma's plugin (`KDEPlasmaPlatformTheme6.so`) is installed (verified). The plugin takes
its palette from the `Colors:` groups of `kdeglobals`. It reloads when it receives the D-Bus signal
`org.kde.KGlobalSettings.notifyChange` with first argument 0 (verified: `khintssettings.cpp` above).
None of this needs a Plasma session.

**Applying a scheme.** Write `~/.local/share/color-schemes/<Id>.colors`, then run
`plasma-apply-colorscheme <Id>`. In [test 2](#tests-run) this recoloured a running Qt 6 app with no
Plasma, no window manager and `XDG_CURRENT_DESKTOP=sway`. Writing the keys and sending the signal by
hand worked too, so the tool is optional.

**Two traps, both reproduced in tests.** In each, the tool says the scheme is "already set", exits with
success and changes nothing:

1. *Same name, new content.* Regenerating a scheme under the same id does nothing. Use a separate id
   per rustop scheme, such as `Rustop-gruvbox-dark-medium`, or alternate two ids.
2. *Missing name under sway.* If the name is only in `kdedefaults`, the tool assumes `BreezeLight`. A
   request for `BreezeLight` is then skipped even though dark colours are active. Write
   `[General] ColorScheme` explicitly before relying on the tool.

**Apps built on KDE Frameworks.** With the `kde` platform theme they follow `kdeglobals`. With any other
platform theme they choose Breeze Light or Breeze Dark by the system's light/dark preference, unless the
app has its own scheme set (verified:
[kcolorschememanager.cpp](https://invent.kde.org/frameworks/kcolorscheme/-/blob/master/src/kcolorschememanager.cpp)).
This is why `qt6ct` users see KDE apps ignore their colours.

**qt6ct** (not installed). It takes a palette file through `color_scheme_path` and `custom_palette` in
`~/.config/qt6ct/qt6ct.conf`. It watches its folder and applies changes to running widget apps after
three seconds (verified: [qt6ctplatformtheme.cpp](https://github.com/trialuser02/qt6ct/blob/master/src/qt6ct-qtplugin/qt6ctplatformtheme.cpp),
an archived mirror). Development moved to [opencode.net](https://www.opencode.net/trialuser/qt6ct); Arch
packages 0.11 (verified). KDE apps need the patched
[qt6ct-kde](https://aur.archlinux.org/packages/qt6ct-kde). COSMIC writes qt5ct and qt6ct palettes and
[stopped writing `kdeglobals`](https://github.com/pop-os/libcosmic/pull/1366) in 2026, because sandboxed
Flatpak apps cannot use that file (verified). qt6ct is the fallback for systems without Plasma.

**Kvantum** (not installed) draws widgets from image-based themes. Recolouring it means generating a
theme, as [Stylix does](https://github.com/nix-community/stylix/tree/master/modules/qt) (verified). No
documented live reload was found. It is not recommended as a target.

### Qt 5

Qt 5 apps on this machine probably cannot be themed as things stand. There is no KDE plugin for Qt 5
installed (verified). Qt 5's built-in KDE theme requires `KDE_SESSION_VERSION`, which is unset under
sway (verified: [qgenericunixthemes.cpp, 5.15](https://github.com/qt/qtbase/blob/5.15/src/platformsupport/themes/genericunix/qgenericunixthemes.cpp)).
They should therefore fall back to Qt's default light palette (inferred). The fix is `qt5ct` or a Qt 5
build of Plasma's plugin, plus an environment change. Consider leaving Qt 5 out of milestone 4.

### The appearance portal

The namespace `org.freedesktop.appearance` has `color-scheme` (0 no preference, 1 dark, 2 light) and
`accent-color` (three numbers from 0 to 1)
(verified: [specification](https://github.com/flatpak/xdg-desktop-portal/blob/main/data/org.freedesktop.portal.Settings.xml)).
Apps can only read them. Values come from the configured backends:

| Backend | `color-scheme` | `accent-color` | Source of the value |
|---|---|---|---|
| gtk (used by sway here) | Yes | **No** | `gsettings` |
| kde | Yes | Yes | the KDE palette: window background and highlight |
| darkman | Yes | No | its own state |

(Verified: [gtk](https://github.com/flatpak/xdg-desktop-portal-gtk/blob/main/src/settings.c),
[kde](https://invent.kde.org/plasma/xdg-desktop-portal-kde/-/blob/master/src/settings.cpp),
[darkman](https://gitlab.com/WhyNotHugo/darkman/-/blob/main/portal.go).)

- **Light/dark is easy:** run `gsettings set org.gnome.desktop.interface color-scheme prefer-dark` or
  `prefer-light`. The gtk backend announces it (verified in source).
- **Accent is not available** in the default sway setup. This session's portal returned only
  `color-scheme` and `contrast` (verified).
- **Possible fix:** several backends can be listed for one interface, and the first with a value wins
  (verified: [settings.c](https://github.com/flatpak/xdg-desktop-portal/blob/main/desktop-portal/settings.c)). Setting
  `org.freedesktop.impl.portal.Settings=kde;gtk` in `~/.config/xdg-desktop-portal/sway-portals.conf`
  should add the accent from `kdeglobals` (inferred, not tested). A user file replaces the system one,
  so it must repeat the other lines (inferred). It would also mean another running process.
- libadwaita rounds a portal accent to the nearest of its nine (verified:
  [source](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-settings-impl-portal.c)). The
  `gtk.css` route gives the exact colour.

### COSMIC apps outside COSMIC

- libcosmic listens to the portal for light/dark and contrast (verified:
  [portal.rs](https://github.com/pop-os/libcosmic/blob/master/src/theme/portal.rs)).
- Full colours would mean writing a complete finished theme. COSMIC computes that with its own library
  (verified), so rustop would have to reproduce the calculation. That is not recommended.
- Writing `com.system76.CosmicTheme.Mode/v1/is_dark` is simple and selects the user's own COSMIC light
  or dark theme.
- Other iced apps choose their own themes (inferred).

### Chromium and Electron

- Chromium reads the portal's accent for web content and its interface
  (verified: [change](https://chromium.googlesource.com/chromium/src/+/4e1c63a05bda3af72503c16fbbe5d8746b356d6d)),
  and follows the portal's light/dark (inferred). In its GTK appearance mode it takes colours from the
  GTK theme (verified: [gtk_ui.cc](https://github.com/chromium/chromium/blob/main/ui/gtk/gtk_ui.cc)).
- Electron apps usually draw themselves; most follow only light/dark (inferred). Electron
  [added the accent on Linux](https://releases.electronjs.org/release/v39.0.0-beta.5) in version 39.

### Firefox

- Firefox follows the portal's light/dark, contrast and accent live, and uses the GTK 3 theme's colours
  for its interface (verified:
  [nsLookAndFeel.cpp](https://github.com/mozilla-firefox/firefox/blob/main/widget/gtk/nsLookAndFeel.cpp)).
- It watches `colors.css` for changes only when it detects KDE (verified). Under sway, exact colours
  probably need a restart (inferred).
- An [open Mozilla bug](https://bugzilla.mozilla.org/show_bug.cgi?id=2003691) says Firefox overrides user
  colours in `gtk.css` for the Adwaita family of themes (verified: status NEW). This may affect the
  adw-gtk3 route.

### Switching back to the imported theme

| Toolkit | Possible | Identifier to store | How to restore |
|---|---|---|---|
| Qt and KDE | Yes | scheme id (the file name without `.colors`), plus `AccentColor` if set | write the accent, then `plasma-apply-colorscheme <id>`, avoiding the two traps |
| GTK 3, and GTK 4 without libadwaita | Yes | `gtk-theme` name and `color-scheme` | `gsettings set`, and remove rustop's import line |
| libadwaita | Only "stock" | `color-scheme` and `accent-color` names | empty `rustop.css`, set both keys, do the flip |
| COSMIC | Nothing was changed | `is_dark` | write `is_dark` |
| LXQt | Partly; no name is recorded | the ten colours, and the palette file name if one matched | write the `[Palette]` group |

Suggested keys in the imported scheme file. The rustop parser already ignores unknown keys:

```yaml
system: "base16"
name: "Breeze Dark (from KDE)"
variant: "dark"
imported-from: "kde"            # kde | gtk | gnome | cosmic | lxqt | pantheon
imported-id: "BreezeDark"       # what the switch-back uses
imported-accent: "3daee9"       # the original accent, exact
imported-color-scheme: "prefer-dark"
imported-hash: "27363f57…"      # detects that the source has changed since
imported-derived: "base01 base02 base03 base04 base06 base07 base0A base0C base0F"
palette:
  base00: "202326"
```

Points for the design:

- **A named theme may be gone** by the time of switching back. Check that it exists, and otherwise
  generate one.
- **Only the source toolkit switches back.** A scheme imported from KDE still needs a generated GTK
  theme. For Breeze, the matching GTK theme is also named Breeze.
- **Save the state before the first export.** `kdeglobals` and the GNOME keys are shared with the other
  desktops. Record their values once and offer "stop theming other apps" to restore them.
- **Something has to run the export.** All the steps are one-off commands, so whoever writes the scheme
  choice can do them. Choices made with `echo` need the watcher that milestone 2 is also looking for.

## Recommended mapping and extrapolation

### How existing tools do it

| Tool | Neutral colours | Missing hues |
|---|---|---|
| [tinty and tinted-theming](https://github.com/tinted-theming/home/blob/main/styling.md) | none: a scheme must be complete | none; [base24](https://github.com/tinted-theming/base24/blob/main/styling.md) falls back to base16 slots |
| [flavours](https://github.com/Misterio77/flavours/blob/master/src/operations/generate.rs) | equal 20% steps in RGB; base06 and base07 move 15% and 30% towards white or black | dominant image colours at an evened brightness, in no hue order |
| [pywal16](https://github.com/eylles/pywal16/blob/master/pywal/colors.py) | darkens or lightens the background by fixed amounts | image colours, lightened or darkened 25% for the second eight |
| [matugen](https://github.com/InioX/matugen/blob/main/src/color/base16.rs) | equal RGB steps across all eight | from one accent: pulls its hue 80% of the way to a fixed red and green, and adds 60° for a second accent, in Google's HCT colour space |
| [Stylix](https://github.com/nix-community/stylix/blob/master/palette-generator/Stylix/Palette.hs) | genetic search towards lightness 10, 30, 45, 65, 75, 90, 95, 95 | image colours, as different as possible at a common lightness |
| [COSMIC](https://github.com/pop-os/libcosmic/blob/master/cosmic-theme/src/steps.rs) | varies lightness at fixed hue and chroma in OKLCH, 100 steps | none: uses its built-in palette |
| [base16 KDE template](https://github.com/tinted-theming/base16-kdeplasma/blob/master/templates/default.mustache) | the reverse direction, base16 to KDE | not applicable |

(All verified by reading the linked files.) No tool was found that turns an installed KDE or GTK theme
into base16. [Themix](https://github.com/themix-project/themix-plugin-base16) converts between its own
theme format and base16.

**Colour space terms.** OKLab describes a colour as lightness plus two colour axes, spaced to match what
people see. OKLCH is the same space written as lightness, chroma (colourfulness) and hue angle. KDE uses
OKLab for its own accent tinting (verified: `colorsapplicator.cpp`), and COSMIC uses OKLCH. The
conversion is about 20 lines of arithmetic and needs no dependency.

### Recommended method

Work in OKLab. Keep every colour the source defines exactly, and derive only what is missing.

**Step 1: anchors.** base00 is the window background; base05 is normal text. If either is missing, the
import fails.

**Step 2: neutral slots.** Use a source colour if there is one *and* its lightness falls in order between
its neighbours. Otherwise blend from base00 to base05 by this fraction:

| Slot | Dark schemes | Light schemes |
|---|---|---|
| base01 | 0.10 | 0.09 |
| base02 | 0.24 | 0.20 |
| base03 | 0.49 | 0.58 |
| base04 | 0.81 | 0.82 |
| base06 | 1.08 (lightness only) | 1.12 (lightness only) |
| base07 | 1.17 (lightness only) | 1.25 (lightness only) |

These are the median positions in 373 schemes of the
[tinted-theming collection](https://github.com/tinted-theming/schemes/tree/spec-0.11/base16): 267 dark and
106 light (verified by measurement). base06 and base07 lie beyond base05, so only their lightness moves,
and it stops at white or black.

**Step 3: place the known hues.** Take the source's semantic colours. Assign each to the slot whose hue
is nearest in the table below. Error goes to red and success to green unless more than 45° away. If two
colours claim one slot, the nearer wins. Ignore near-greys (chroma below 0.04).

| Slot | base08 red | base09 orange | base0A yellow | base0B green | base0C cyan | base0D blue | base0E purple | base0F brown |
|---|---|---|---|---|---|---|---|---|
| Hue angle | 23° | 53° | 83° | 139° | 195° | 250° | 316° | 33° |

These are the collection's median hues, mostly between the dark and light values (verified by
measurement).

**Step 4: fill the empty hues.** Use the hue from the table, with the median lightness and median chroma
of the known hues. For brown, lower the lightness by 0.08. If there are no known hues, use lightness 0.72
(dark) or 0.57 (light) and chroma 0.13. If the result cannot be shown on screen, reduce the chroma until
it can.

**Step 5: readability.** Nothing extra. Milestone 1's 3:1 floor already adjusts colours when the palette
is built, so the file keeps the source's exact values.

**Why fixed hues and not a rotation of the accent.** rustop uses red for errors and green for success.
Rotating from a pink accent would put some other colour in the red slot. Fixed angles keep the meaning,
while the lightness and chroma still come from the source.

### Mapping per source

"Derived" means steps 2 and 4.

| Slot | KDE | GTK theme | GNOME (libadwaita) | COSMIC | LXQt |
|---|---|---|---|---|---|
| base00 | Window `BackgroundNormal` | `theme_bg_color` | `window_bg_color` | `background.base` | `window_color` |
| base01 | Button `BackgroundNormal` | derived | `headerbar_bg_color` | `background.component.base` | derived |
| base02 | derived | derived | derived | derived | derived |
| base03 | derived | `insensitive_fg_color`, if in order | derived | derived | derived |
| base04 | View `ForegroundInactive`, if in order | derived | derived | derived | derived |
| base05 | Window `ForegroundNormal` | `theme_fg_color` | `window_fg_color` | `background.on` | `window_text_color` |
| base06, 07 | derived | derived | derived | derived | derived |
| base08 red | `ForegroundNegative` | `error_color` | `red_3` | `accent_red` | derived |
| base09 orange | `ForegroundNeutral`, by hue | `warning_color`, by hue | `orange_3` | `accent_orange` | derived |
| base0A yellow | `ForegroundNeutral`, by hue | `warning_color`, by hue | `yellow_3` | `accent_yellow` | derived |
| base0B green | `ForegroundPositive` | `success_color` | `green_3` | `accent_green` | derived |
| base0C cyan | derived | derived | teal accent | `accent_blue`, by hue | derived |
| base0D blue | `DecorationFocus` or `ForegroundLink`, by hue | `theme_selected_bg_color`, by hue | `blue_3` | `accent_indigo`, by hue | `link_color`, by hue |
| base0E purple | `ForegroundVisited` | derived | `purple_3` | `accent_purple` | `link_visited_color`, by hue |
| base0F brown | derived | derived | `brown_3` | derived | derived |
| accent | `DecorationFocus` | `theme_selected_bg_color` | `accent-color` | `accent.base` | `highlight_color` |

- Breeze's `ForegroundNeutral` is orange (`#f67400`), not yellow, which is why warnings are placed by
  hue. Its yellow slot is then derived, and rustop's `warn` role uses yellow.
- COSMIC's "blue" (`#63d0df`) is cyan by hue, and its "indigo" (`#a1c0eb`) is blue.
- For Pantheon, use its `_500` shades and mint for cyan.

### Results from a prototype

Colours marked `*` were derived:

| Source | base00 to base07 | base08 to base0F |
|---|---|---|
| Breeze Dark | `202326` `292c30` `*4e5053` `*838587` `*cdcecf` `fcfcfc` `*ffffff` `*ffffff` | `da4453` `f67400` `*bb8a08` `27ae60` `*08a8a8` `3daee9` `9b59b6` `*c84e36` |
| Materia-dark | `121212` `*232323` `*3c3c3c` `*6e6e6e` `*b4b4b4` `e0e0e0` `*f3f3f3` `*ffffff` | `f28b82` `*ef9f6b` `fdd663` `81c995` `*3ccbcb` `8ab4f8` `*d29de7` `*da7f6b` |
| Adwaita dark, accent only | `222226` `*343438` `*505054` `*868688` `*d0d0d1` `ffffff` `*ffffff` `*ffffff` | `*d55354` `*c96404` `*a87c05` `*499a2e` `*129797` `3584e4` `*aa60c6` `*b93c24` |

Known schemes were then tested by hiding slots and deriving them from background, text, red, yellow,
green and blue. The figures are the median OKLab distance from the scheme's real colour; lower is
better:

| | base01 | base02 | base03 | base04 | base09 | base0C | base0E | base0F |
|---|---|---|---|---|---|---|---|---|
| This method | 0.025 | 0.056 | 0.077 | 0.048 | 0.069 | 0.083 | 0.089 | 0.138 |
| Equal 20% RGB steps | 0.071 | 0.122 | 0.095 | 0.049 | – | – | – | – |

The fractions and hues came from the same collection they were tested on, so this shows fit, not
performance on unseen schemes. The code was a throwaway script and is not in the repository.

### Known weaknesses

- **Brown is the least accurate.** Schemes disagree about base0F, and the derived value is close to red.
- **White text leaves no room above it.** Where text is almost white, base05, base06 and base07 are
  nearly the same. rustop's palette does not use the last two directly, except as the direction for
  readability corrections.
- **Themes with little or tinted colour lose character.** A deliberately muted theme gets evenly
  coloured additions, though step 4 limits their strength.
- **Light GNOME needs large corrections.** Its palette is made for fills: on `#fafafb`, yellow reaches
  1.4:1, green 1.9:1 and orange 2.5:1. For light schemes use the darker `_5` shades, or let the floor
  correct them.
- **Different themes can look alike** when they supply only a background and an accent.

### The accent problem

The design sets `accent` to `blue`, which is base0D. For an imported scheme there are three choices:

1. **Add an optional `accent:` key to the scheme file (recommended).** `rustop-theme` uses it when
   present, and base0D otherwise. The hues stay truthful and the accent is exact. The cost is one
   parser key, one palette line and applying the readability floor to it. Such files remain valid base16
   for other tools, which ignore the key (inferred).
2. **Put the accent in base0D.** No code change, but calendar colours called "blue" can turn pink.
3. **Drop the accent.** This loses the most recognisable part of a GNOME, Cinnamon or Pantheon theme.

## What this machine has

Read-only inspection. No personal data is included.

**Desktops.**

| Installed | Not installed |
|---|---|
| Plasma 6.8.4, Budgie 10.10.2, swayfx 0.6.1 | GNOME Shell, Cinnamon, MATE, Xfce, LXQt, COSMIC session and settings |

Parts of GNOME (settings daemon 51.1, schemas 51.0) and COSMIC's portal and icons are present. Login
sessions exist for Budgie, labwc, Plasma and sway.

**Toolkits and tools.**

| Installed | Not installed |
|---|---|
| GTK 3.24.52, GTK 4.24.2, libadwaita 1.10.0 | adw-gtk-theme |
| Qt 5.15.19, Qt 6.12.1, Plasma's Qt 6 plugin | qt5ct, qt6ct, Kvantum, a KDE plugin for Qt 5 |
| kde-gtk-config, xsettingsd, tinty | darkman |
| Portal backends: gtk, kde, gnome, cosmic, wlr | |
| Firefox 162, Chromium 159, Electron 43 | |

**Configuration locations.**

| Exists | Absent |
|---|---|
| `~/.config/kdeglobals` | `~/.local/share/color-schemes` |
| `~/.config/kdedefaults/` | `~/.local/share/themes`, `~/.themes` |
| `~/.config/gtk-3.0/` and `gtk-4.0/`: `settings.ini`, `gtk.css`, `colors.css` | `~/.config/qt5ct`, `qt6ct`, `Kvantum` |
| `~/.config/xsettingsd/xsettingsd.conf`, `~/.gtkrc-2.0` | `~/.config/xfce4`, `lxqt`, `~/.cinnamon` |
| `~/.config/cosmic/` (folders only, no files) | `~/.config/darkman`, `~/.config/xdg-desktop-portal` |
| `~/.config/dconf/user` | `~/.cache/wal` |

`kdeglobals`, the GTK folders, `gtk-3.0/gtk.css`, and the xsettingsd and COSMIC folders are not symbolic
links.

**Current state.**

- KDE's scheme is Breeze Dark. The name is only in `kdedefaults`; the hash confirms it.
- `gtk-theme` is `Materia` and `color-scheme` is `prefer-dark`. GTK 3 apps may therefore take the light
  Materia unless the dark preference in `settings.ini` applies (inferred).
- `gtk.css` imports KDE's `colors.css`, which defines only names ending in `_breeze`. Materia and
  libadwaita do not use those names, so the file currently has no visible effect (inferred).
- Portal settings come from the gtk backend.

**What can be imported here today:** KDE (complete) and the GTK theme Materia. COSMIC has no data.

## Tests run

All used temporary folders. The KDE tests used a private D-Bus and Qt's offscreen display. No system
setting was changed.

1. **GTK 4.24.2 reload.** A stylesheet importing a second file was loaded, then the second file was
   changed. Nothing changed until the contrast preference was flipped; then the new colour was in use.
   This tested GTK's stylesheet object directly, not an app through the portal.
2. **Qt 6 live switch.** A running Qt 6 test app, with `QT_QPA_PLATFORMTHEME=kde` and
   `XDG_CURRENT_DESKTOP=sway`, changed its window colour after each of: applying scheme A, applying
   scheme B, and writing `kdeglobals` by hand followed by the D-Bus signal.
3. **Same id, changed file.** Applying a scheme again after editing its file printed "already set" and
   left the old colours.
4. **Missing name.** With dark colours but no scheme name in `kdeglobals`, a request for `BreezeLight`
   printed "already set" and left the dark colours.
5. **Extrapolation.** The measurements in the section above.

## Open questions and unverified points

**Decisions for the design**

1. How should a non-blue accent be stored? See [The accent problem](#the-accent-problem).
2. May export change settings shared with Plasma, GNOME and Budgie? If not, KDE and GTK export are
   largely impossible.
3. May milestone 4 depend on `adw-gtk-theme`? Without it, GTK 3 export has to use Breeze.
4. Is Qt 5 in scope? It needs an extra package and an environment change.
5. Should an imported scheme follow later changes in its source, or stay a snapshot? `imported-hash`
   supports a "source has changed" notice.

**Not tested or not confirmed**

- The complete GTK 4 chain in a real app under sway: `gsettings` flip, portal announcement, reload.
- KDE's GTK 3 reload module under sway.
- The `kde;gtk` portal setting, and whether the KDE backend behaves outside Plasma.
- adw-gtk3 with rustop colours in GTK 3 apps and in Firefox, given the open Mozilla bug.
- Qt 5 behaviour under sway.
- Qt Quick and Kirigami apps. The live test used a Qt Widgets app.
- Flatpak apps. They cannot read `~/.config` or the host's themes by default (inferred), so exported
  colours will mostly not reach them. Light/dark through the portal should.
- On-disk paths for Xfce, LXDE and Deepin. None of these is installed here.
- COSMIC files as written by a real session. The format was read from source; there were no samples.
- Whether Kvantum updates running apps.
- The ranking below fourth place, for the reasons given there.
