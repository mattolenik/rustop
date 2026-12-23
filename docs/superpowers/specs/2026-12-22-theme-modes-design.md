# Light, dark and auto for rustop themes: design (milestone 2)

Date: 2026-12-22. Status: awaiting Matt's approval. This builds on milestone 1
(`2026-12-22-theme-system-design.md`), which is merged: the shared crate `rustop-theme`, the
daemon `themed`, the picker `theme-panel`, and the bar's theme item.

## Intent

Matt wants the theme picker to manage light, dark and auto, not only which scheme is in use,
and wants the rest of the desktop to follow: apps with a "system" appearance mode should turn
light or dark when rustop does. This is the "auto mode" milestone he defined earlier (light by
day, dark by night, from weatherd), widened by decisions he made on 2026-12-22:

- the picker has a Light / Dark / Auto switch;
- the user holds two picks, a light scheme and a dark scheme, chosen separately and freely
  mixable, and the switch decides which is in effect;
- rustop drives the desktop's light/dark preference by making `themed` the settings source of
  the XDG desktop portal.

## Goals

- **Two picks and a mode.** `themed` holds a light scheme, a dark scheme and a mode (light,
  dark or auto). The scheme in effect is the light pick or the dark pick, according to the
  mode; in auto, light by day and dark by night at the place weatherd watches.
- **The switch is always available.** There is no locked state.
- **The picker lists themes in three groups:** "Themes" (those with both a light and a dark
  scheme), "Light" (light-only) and "Dark" (dark-only).
  - Choosing a both-theme whole sets both picks to it.
  - Choosing a light-only theme replaces only the light pick; a dark-only theme only the dark
    pick.
  - Halves are mixable: the light half of one both-theme can be combined with the dark half of
    another (Solarized by day, Gruvbox by night).
  - A both-theme shows a full check when it supplies both picks, a half check when it supplies
    one, and none when it supplies neither.
- `themed` switches at sunrise and sunset by itself, with no rustop app open.
- rustop drives the desktop's preference (Matt's decision): `themed` serves the portal settings
  `color-scheme` and `accent-color`, and keeps GNOME's `color-scheme` setting in step.
- The rustop apps do not change: they still read one scheme id from the saved-choice file.

## Non-goals

- The portal's `contrast` and `reduced-motion` settings, GNOME keys such as fonts, cursor and
  GTK theme name, and a rustop namespace carrying the whole palette. All were discussed and
  left for later.
- Recolouring GTK or Qt apps beyond light/dark and accent (milestone 4), and importing themes
  from other desktops (milestone 3).
- Following a preference set elsewhere. rustop is the source; `themed` does not read the
  desktop's preference back.
- Pairing information inside scheme files. Pairing comes from file names only.
- A per-app mode.

## Anti-goals

- A rustop app that needs `themed`, weatherd or D-Bus in order to have colours. If any of them
  is missing, apps keep the colours last written.
- Polling. `themed` sleeps until the next sunrise or sunset; it does not wake to check the
  time.
- A `themed` that fails to become ready, or delays the bar, because the session bus, the portal
  or weatherd is not there.
- rustop telling the desktop "light" while showing a dark scheme, or the reverse.
- Breaking GTK 4 apps' fonts and cursors by displacing the portal backend they depend on.
- A picker in which a choice cannot be made from the keyboard.

## Constraints

- Everything in milestone 1's design still binds, including its testing rules: off-screen sway
  only, a private D-Bus bus from `blueferry-panel/scripts/test-bus.conf`, scratch
  `XDG_STATE_HOME` and `XDG_CONFIG_HOME` exported before anything is started (now written in
  `statusbar/AGENTS.md`), no input to the live session, stop only what you started.
- New for this milestone: tests that touch D-Bus use a private bus, never the session bus. A
  test `themed` on the real session bus would take over the real portal's settings and switch
  Matt's desktop. A test must also never run `gsettings set` against the real settings: the
  command is injected or stubbed in tests.
- The apps and `rustop-theme` gain no dependency. `themed` may add a D-Bus library; `zbus` 5 is
  already used by `notifications` and `statusbar`.
- `themed` stays a `Type=notify` unit that is ready before the bar. Nothing added here may sit
  between start and `READY=1` if it can block: D-Bus, weatherd and `gsettings` are all dealt
  with after readiness, or with short bounded waits.
- On this machine: `XDG_CURRENT_DESKTOP=sway`; xdg-desktop-portal 1.22.2 with the gtk, wlr and
  kde backends installed; `/usr/share/xdg-desktop-portal/sway-portals.conf` says `default=gtk`
  with ScreenCast and Screenshot on `wlr`; the portal serves `color-scheme` (currently "prefer
  dark") and `contrast` in `org.freedesktop.appearance`, and no accent colour. GTK 4 apps get
  their GNOME settings (fonts, cursor) through the portal's gtk backend, so it must stay.
- `~/.config` is managed through `~/.dotfiles` (rcm): new config files go into the dotfiles
  tree and are symlinked. The build does not edit Matt's dotfiles or restart his portal; those
  are install steps, documented, done when he asks.

## Approaches

**How rustop drives the desktop's light/dark preference.** Three were laid out:

1. **Set the GNOME key.** `themed` runs `gsettings set org.gnome.desktop.interface
   color-scheme …`; the gtk portal backend already announces it. Smallest. Carries light/dark
   only, no accent.
2. **`themed` becomes the portal's settings source (chosen).** It implements the portal
   backend interface for Settings and is listed before gtk in the portal config. Apps keep
   asking the portal as always and never learn about `themed`. It can also serve the scheme's
   accent colour. Costs a D-Bus library in `themed`, a `.portal` file and a portal config.
3. **darkman.** An existing tool that switches by sunrise and serves the portal, with rustop as
   one of its hooks. A second daemon and a second source of sun times beside weatherd, and it
   takes auto out of `themed`.

Matt chose 2, with `color-scheme` and `accent-color`, and asked that the GNOME setting be kept
in step as well (the one command from approach 1), so programs that bypass the portal agree.

**What a choice is.** Two were considered:

- **One theme and a mode, with the switch locked for single-mode themes.** The first draft.
  A theme that has only a dark scheme forces dark.
- **A light pick, a dark pick and a mode (chosen, Matt's design).** The switch never locks, a
  light-only and a dark-only theme can be combined, and halves of two both-themes can be
  mixed. It is also simpler underneath: the daemon stores two scheme ids and its API speaks
  scheme ids only.

**Where day and night come from.** Two were considered; this was not put to Matt as a choice
because he had already said "from weatherd":

- **Ask weatherd for today's sunrise and sunset (chosen, his instruction).** A `get` of the
  watched place on weatherd's socket returns `daily[].sunrise` and `sunset`. Needs weatherd
  running and its forecast fetched, so `themed` needs a fallback and a short retry at login.
- **Read the place from weatherd's state file and compute sun times in `themed`.** Always
  available and needs no retry, but adds astronomy code and does not use weatherd's data.

## Design

### Themes from scheme files (`rustop-theme`)

A new part of the crate groups schemes into themes, for the picker's three groups. It is pure.

- **Key.** A scheme's theme key is its id with the tokens `light`, `dark` and `night` removed
  (ids are split on `-`). `gruvbox-dark-medium` and `gruvbox-light-medium` both give
  `gruvbox-medium`; `atelier-cave` and `atelier-cave-light` give `atelier-cave`; `tomorrow` and
  `tomorrow-night` give `tomorrow`.
- **Pairing.** Schemes with the same key form one both-theme only when there are exactly two
  and one is light and the other dark (by the colours, as `Scheme::is_dark` already decides).
  Anything else stays unpaired: each scheme is a theme of its own, light-only or dark-only.
- **Name.** A both-theme's name is the dark scheme's display name with the words "dark",
  "light" and "night" removed and the punctuation tidied ("Gruvbox dark, medium" becomes
  "Gruvbox, medium"; "Tomorrow Night" becomes "Tomorrow"). An unpaired theme keeps its scheme's
  name unchanged.
- **Built-ins.** The 33 schemes give 18 themes: 15 both-themes (ten Atelier, Gruvbox hard,
  medium and soft, Solarized, Tomorrow) and three dark-only (Gruvbox dark pale, Tomorrow Night
  Eighties, Twilight). None is light-only. A test pins exactly this list.
- **User schemes** follow the same rule. A user file that overrides a built-in id takes its
  place in the pairing.

```rust
pub struct Theme { pub name: String, pub light: Option<Scheme>, pub dark: Option<Scheme> }
pub fn themes_in(user: &Path) -> Vec<Theme>;      // built-ins + user files, sorted by name
pub fn themes() -> Vec<Theme>;
```

Themes have no id of their own: everything outside the picker's list speaks scheme ids.

### What `themed` remembers

- **The choice,** in a new file `$XDG_STATE_HOME/rustop/choice`: the light pick (a scheme id),
  the dark pick (a scheme id) and the mode (`light`, `dark` or `auto`), written atomically like
  the saved-choice file. Only `themed` reads or writes it.
- **The saved-choice file** `$XDG_STATE_HOME/rustop/theme` stays exactly what the apps read
  today: the id of the scheme in effect.
- **A pick is always of its kind.** The light pick is a light scheme and the dark pick a dark
  one, so what rustop tells the desktop matches what it shows.
- **First start after milestone 1.** With no `choice` file, `themed` derives one from the
  saved-choice file. If that scheme is half of a both-theme, both picks come from that theme;
  otherwise it fills its own pick and the other pick is the default. The mode is that scheme's
  own kind. A saved `atelier-cave` becomes light `atelier-cave-light`, dark `atelier-cave`,
  mode dark.
- **Defaults and repair.** The defaults are light `gruvbox-light-medium`, dark
  `gruvbox-dark-medium`, mode dark (today's look). A pick that names a scheme which no longer
  exists, or one of the wrong kind, is replaced by its default; an unknown mode becomes dark.

### Which scheme is in effect

```
mode light -> the light pick
mode dark  -> the dark pick
mode auto  -> day ? the light pick : the dark pick
```

### Auto

- **Day or night.** `themed` asks weatherd for the watched place (`{"get":"watched"}` on
  `$XDG_RUNTIME_DIR/weatherd.sock`, its own small client, 2 s timeout) and reads
  `utc_offset_seconds` and the `daily` entries' `sunrise` and `sunset` (local times of the
  place, as `weather/API.md` describes). It is day from today's sunrise until today's sunset.
- **One wake-up.** After working out the effective scheme, `themed` arms one timer for the next
  sunrise or sunset and sleeps. The timer is on the wall clock (a `timerfd` on
  `CLOCK_REALTIME`, absolute, cancelled when the clock is set), so it fires at the right moment
  after a suspend or a clock change; on a clock change `themed` works everything out again.
  When it fires, `themed` asks weatherd again, since sun times move daily and the watched place
  can change.
- **A timer only in auto.** In light or dark mode there is no timer.
- **Without sun times.** If weatherd is not running, has no place, is still restoring, or
  gives empty sun times, `themed` uses 07:00 and 19:00 in the machine's local time. At start
  weatherd is often still fetching, so `themed` asks again after 30 seconds, at most five
  times, then waits for the next 07:00 or 19:00 and asks again then.
- **At login** the bar's sway line already waits for `themed` to be ready, and readiness now
  comes after the effective scheme is worked out with whatever is known at that moment (the
  2 s limit on weatherd bounds it). If weatherd answers a few seconds later with different sun
  times, the desktop may switch once shortly after login.

### Driving the desktop

Whenever the effective scheme changes, and once at start:

1. **The saved-choice file** is rewritten (rustop apps repaint).
2. **The portal** is told. `themed` owns the D-Bus name
   `org.freedesktop.impl.portal.desktop.rustop` on the session bus and implements
   `org.freedesktop.impl.portal.Settings` (version 2), serving the namespace
   `org.freedesktop.appearance` with `color-scheme` (`u`: 1 dark, 2 light, from the effective
   scheme's kind) and `accent-color` (`(ddd)`: the effective palette's `accent`, each channel
   from 0 to 1). It emits `SettingChanged` for each key whose value changed. What it does not
   serve it must refuse, not answer emptily, because of how the portal combines backends (read
   in the source of xdg-desktop-portal 1.22.2, `src/settings.c`):
   - `Read` returns the first backend reply that is not an error and only then stops. So
     `themed` answers `Read` for its two keys and returns a D-Bus error for every other key,
     including other keys of `org.freedesktop.appearance` such as `contrast`, and for every
     other namespace. A successful empty reply would hide the gtk backend's fonts and cursor
     settings.
   - `ReadAll` is merged key by key across backends. `themed` returns its two keys when the
     requested namespaces match `org.freedesktop.appearance` and nothing otherwise, and accepts
     the patterns the gtk backend accepts: an empty list, `""`, and a trailing `*`.
3. **GNOME's setting** is kept in step by running
   `gsettings set org.gnome.desktop.interface color-scheme prefer-dark` (or `prefer-light`),
   only when light/dark changed. A missing `gsettings` or a failure is logged once and ignored.

How the portal comes to ask `themed` (install steps, in the README, not done by the build):

- `rustop.portal`, declaring the D-Bus name and the one interface, where the portal looks for
  backend descriptions.
- `~/.config/xdg-desktop-portal/sway-portals.conf`, which replaces the system file and so
  repeats its lines, with one added: `org.freedesktop.impl.portal.Settings=rustop;gtk`.
- One restart of `xdg-desktop-portal`.

Robustness:

- If the session bus is absent, or the name is taken, `themed` logs one line and runs without
  the portal part. Everything else works.
- The portal connects to `themed` only when asked for settings, and `themed` is already
  running by then, so no D-Bus activation file is needed.
- D-Bus work happens on its own thread, after `READY=1`. It never holds the lock that socket
  requests use while it waits on the bus.

### The socket API (`themed/API.md`)

| Request | Does | Reply |
|---|---|---|
| `{"get":"current"}` | Reports the state | `ok`; `light_id`, `dark_id` (the two picks), `mode`, `day` (bool, or null when the mode is not auto); and, as in milestone 1, `id`, `name` and `dark` for the scheme in effect |
| `{"choose":{"light":"<scheme id>","dark":"<scheme id>","mode":"light"\|"dark"\|"auto"}}` | Stores any of the three in one step; each key may be left out | as `get` |
| `{"set":"<scheme id>"}` | As in milestone 1: puts that scheme into effect, by storing it as the pick of its kind and setting the mode to its kind | as `get` |
| `{"list":"schemes"}` | Unchanged from milestone 1 | |

- **Errors.** An unknown id is `no scheme "<id>"`, as before. A scheme offered for the wrong
  pick is `"<name>" is a dark scheme` (or `is a light scheme`). An unknown mode is a
  `bad request`. A refused request changes nothing, also when only one of its keys is wrong.
- **`choose` is one step,** so restoring both picks and the mode together (the picker's
  Escape) never passes through a third state and never shows an unwanted scheme in between.
- **Every accepted `choose` or `set` rewrites the saved-choice file,** also when the scheme in
  effect is the same as before. That is how an open picker learns that a pick or the mode
  changed, and it keeps "select it again to re-apply an edited scheme" working.
- A pick that is not in effect can be changed without anything changing on screen: choosing a
  light scheme while the mode is dark only takes effect when the mode next gives light.
- `id`, `name` and `dark` keep their milestone 1 meaning, and `set` behaves as scripts expect.

### The picker (`theme-panel`)

```
┌ Theme ────────────────────────────────────┐
│        [ Light │ Dark │ Auto ]            │
│ Themes                                    │
│ [ ] Atelier Cave        ▇▇▇▇▇  ▇▇▇▇▇      │
│ [x] Gruvbox, medium     ▇▇▇▇▇  ▇▇▇▇▇      │
│ [o] Solarized           ▇▇▇▇▇  ▇▇▇▇▇      │
│     …                                     │
│ Light                                     │
│ [ ] (a light-only theme)  ▇▇▇▇▇           │
│ Dark                                      │
│ [ ] Gruvbox dark, pale           ▇▇▇▇▇    │
│ [x] Twilight                     ▇▇▇▇▇    │
└───────────────────────────────────────────┘
```

- **The switch** has three segments, shows the mode, and is always enabled.
- **Three groups,** in this order and with these labels: "Themes" (both-themes), "Light"
  (light-only), "Dark" (dark-only). A group with no themes is not shown; out of the box there
  is no "Light" group. Each group is sorted by name.
- **A both-theme's row** shows two colour strips, its light scheme's and its dark scheme's. A
  click on the row (its name or check mark) sets both picks to this theme. A click on one
  strip sets only that pick.
- **A single-mode theme's row** shows one strip, in the light or dark column. A click anywhere
  on the row sets that one pick.
- **The check mark** on a both-theme is full when it supplies both picks, half when it
  supplies one, and empty otherwise. On a single-mode theme it is full or empty. The strip
  that is a current pick is also marked (an outline), so with two half-checked themes it is
  plain which half comes from where.
- **Keys.** Up and Down move a highlight through the rows without applying anything, because
  applying on every step would overwrite a mix while passing through the list. Space applies
  the highlighted row as a click on the row would. `L` applies only its light scheme and `D`
  only its dark scheme, where the row has one. Left and Right move the switch and apply at
  once. Enter closes and keeps. Escape restores both picks and the mode that the picker found
  when it opened, with one `choose`, then closes; it stays final, as fixed in milestone 1.
- **Requests.** Every change the picker makes is one `choose` carrying the whole wanted state:
  both picks and the mode. Its worker already keeps only the newest waiting request, which is
  then always right.
- **Without `themed`** the list shows from the crate, the line "themed isn't running" appears,
  and nothing in the picker changes anything.
- The picker gains no timer; it learns of an auto switch the way it learns of any outside
  change today, from the saved-choice file changing, and then asks `themed` for the state. It
  may need to be wider than today's 400 px to fit two strips; the window rule in the README
  follows whatever width it ends up with.

### Documentation

- `themed/API.md`: the new request and reply keys, the `choice` file, auto and its fallback,
  the portal interface it serves, and the install steps for the portal.
- Root README: the Themes section (picks and modes, auto, what the rest of the desktop sees),
  the picker's section and a new screenshot of it, `themed`'s section, and the Install section
  (the `.portal` file, the portal config, the restart).
- `theme-panel/README.md` and `themed/README.md`.

### Tests

- **Themes (`rustop-theme`):** the 18 built-in themes exactly, with names and which scheme is
  light and which dark; two same-kind schemes with one key stay unpaired; three with one key
  stay unpaired; a user pair; a user file overriding half of a built-in pair.
- **Choice and effective scheme (`themed`, pure functions):** every mode with mixed and
  matching picks; the migration from a milestone 1 saved choice, for a paired scheme and for a
  single one; a missing pick, a pick of the wrong kind, an unknown mode.
- **Auto (pure functions, with a clock passed in):** day or night and the next wake-up from
  sunrise and sunset strings and an offset, across midnight, at a place in another time zone,
  with empty sun times, and with yesterday's data; the 07:00/19:00 fallback; the retry count.
- **Socket:** `get` (with `day` in auto and null otherwise); `choose` with each key alone and
  with all three; a light scheme offered as the dark pick refused with nothing changed; a
  `choose` with one good key and one bad key changing nothing; a pick changed while not in
  effect leaving the scheme in effect alone; `set` with a both-theme's dark scheme and with a
  dark-only scheme; the saved-choice file rewritten on every accepted request; against a served
  socket as in milestone 1.
- **Portal (private bus only):** `Read` and `ReadAll` for both keys; `Read` of `contrast` and
  of a foreign namespace returning an error, not an empty reply; `ReadAll` with an empty list,
  `""`, `org.freedesktop.*` and a foreign namespace; `SettingChanged` on a light/dark change
  and on a scheme change within one kind; `themed` starting with no session bus.
- **`gsettings`:** the command and arguments it would run, through an injected runner; a
  failing runner does not disturb a request.
- **Weatherd client:** against a fake socket: a normal reply, `no place set`, `restoring`, no
  socket, a slow server (the 2 s limit).
- **Readiness:** `READY=1` still arrives when weatherd and the session bus are both absent.
- **Picker model:** the three groups and their order, with an empty group hidden; the check
  state of every row for whole, half and mixed picks, including the sequence in Matt's
  description (a both-theme whole, then a light-only theme, then a dark-only theme, then a
  both-theme whole again) and two both-themes each supplying one half; row, strip, Space, `L`
  and `D`; `L` on a dark-only row doing nothing; Left and Right; Escape restoring both picks
  and the mode with one request; no request sent while offline.
- **On the off-screen sway:** the picker with the switch in each position, with a whole pick
  and with a mixed pick; clicking a strip; an auto switch made to happen by a fake weatherd
  whose sunset is a few seconds away, with the bar and one popup repainting; the portal's
  answer read with `busctl` on the private bus before and after.

## What the plan's first task proved (2026-12-22)

Run on a private bus with a private copy of xdg-desktop-portal 1.22.2 and its gtk backend; the
commands and outputs are in the build workspace's `task-1-report.md`.

- **The `.portal` file** is read from `~/.local/share/xdg-desktop-portal/portals/rustop.portal`.
  No root is needed. A new or changed file, or a changed config, is picked up when
  `xdg-desktop-portal` alone is restarted.
- **The fall-through holds.** With `org.freedesktop.impl.portal.Settings=rustop;gtk`, a `Read`
  that rustop refuses is answered by gtk, and `ReadAll` is merged key by key with rustop
  winning. `SettingChanged` from the backend is re-emitted by the portal within milliseconds.
- **If `themed` is listed but not running,** reads fall through to gtk in a few milliseconds;
  only `accent-color` becomes "not found", since gtk serves none. When `themed` starts later it
  is used without a portal restart.
- **Corrections to this design,** all binding on the build:
  1. The portal reads the backend's `version` property when the portal itself starts, not only
     when an app asks. A backend that owns the name without answering blocks the portal's
     start for 25 s. So `themed` exports its object before it requests the name, and answers
     from a value it already holds, never while holding a lock across something slow.
  2. The portal announces nothing when a backend appears. So `themed` emits `SettingChanged`
     for both keys once after it acquires the name, or apps that asked earlier keep the old
     value.
  3. On 1.22.2 a user `sway-portals.conf` is consulted before the system file and does not
     replace it; a file with only the Settings line works. The repository ships the full copy
     anyway, which works on older portal versions too.
  4. The gtk backend's own `SettingChanged` for `color-scheme` reaches apps as well. When
     `themed` sets GNOME's setting, apps hear a second, agreeing signal. If another program
     changes GNOME's setting, apps hear that value although reads still return `themed`'s.
- Not run: the live session bus is dbus-broker, the private one was dbus-daemon.

## Changes made during the build (2026-12-22)

Decided by the controller while executing the plan, from review findings. Each is recorded with
its reason in the build ledger. Matt has not yet agreed to these.

- **Sun times are kept.** With weatherd away or still starting, `themed` uses its last good
  answer, which covers several days, before the 07:00 and 19:00 clock. The clock applies when
  there is no usable data: nothing kept that covers today, weatherd saying no place is set, or
  weatherd answering with sun times that cannot be used. This departs from "Without sun
  times" above, which goes straight to the clock.
- **A repaired pick is always of its kind,** also when the user has overridden a default
  scheme with one of the opposite kind: the first scheme of the right kind is used. A repaired
  pick is written back, so a scheme that was unreadable at that moment must be chosen again.
- **`themed` starts even when its state folder cannot be written.** It logs once, becomes
  ready and serves; requests that need a write fail with the write error.
- **At start, the desktop is told what the saved file says,** not what `themed` intended, so a
  failed start-up write cannot make the portal say light while the apps show dark.
- **A failed `gsettings` run is tried again** on the next publish, and logged once. The design
  said "logged once and ignored".
- **The picker:** Space, `L` and `D` act once per key press and not with a modifier held; the
  keyboard highlight has an edge mark that hover does not hide; a strip shows a pointing-hand
  cursor. When `themed` answers with a reply the picker cannot read (an older `themed` after an
  upgrade) the line is "themed needs a restart"; "themed isn't running" is for no answer.
- **The portal config** shipped is the full copy of the system file plus one line, and the
  install step keeps a numbered backup of an existing file.
- **zbus** is opened on a socket `themed` connects itself, because the library's default
  connection starts a helper thread that wakes twice a second.
- Not exercised by anyone: dbus-broker (the live session bus), a real clock step or suspend, a
  real GTK or Qt app listening to the portal.

## My calls (not yet agreed by Matt)

- Pairing by file name, with the tokens `light`, `dark` and `night`, and only for exactly one
  light and one dark scheme.
- A both-theme's name is made from the dark scheme's name.
- A pick only accepts a scheme of its kind; a wrong one is refused.
- `set` with a scheme id stores it as the pick of its kind and sets the mode to that kind,
  leaving the other pick alone.
- When there is no `choice` file and the saved scheme is a single one, the other pick starts
  as the Gruvbox default.
- Every accepted request rewrites the saved-choice file, so all apps reload once per change
  even when the scheme is the same.
- The 07:00 and 19:00 fallback, and five retries 30 seconds apart at start.
- Readiness waits at most 2 seconds for weatherd, so a late answer can cause one switch
  shortly after login.
- The accent sent to the portal is the palette's `accent` (the scheme's blue, adjusted for
  readability where needed).
- `themed` serves only the two keys and leaves every other namespace to the gtk backend.
- GNOME's `accent-color` setting, which takes one of nine names, is not set.
- Keys: arrows move a highlight and Space applies, `L` and `D` apply one half, Left and Right
  move the switch. This replaces milestone 1's "arrows apply at once".
- The picked strip is outlined, in addition to the row's check mark.
- Empty groups are hidden.
- Choosing a light scheme while the mode is dark (or the reverse) changes nothing on screen;
  the check mark and outline are the only feedback.
- `themed` does not notice the saved-choice file being edited by hand; the portal's answer
  would then be stale until the next change through `themed`.
- If another program sets GNOME's `color-scheme`, the portal passes that change signal on to
  apps too, although `themed` answers reads. `themed` does not fight it; its next change wins.
- No D-Bus activation file for `themed`.

## Left to the builder

- The D-Bus library's configuration and threading in `themed`, within the constraints above.
- The exact shape of the `choice` file.
- How the picker draws the switch, the check marks, the strips and the group labels in the
  house style, and its final width.
- The order of work. Suggested: themes in the crate; choice, effective scheme and API in
  `themed`; auto; the portal and `gsettings`; the picker; documentation.
