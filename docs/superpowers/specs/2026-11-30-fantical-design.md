# Fantical — Design

Date: 2026-11-30
Status: approved 2026-11-30

## Intent

A Fantastical-style calendar popup for Matt's Linux desktop (sway on
Wayland), written in Rust with eframe, following the pattern of
`~/widgets/activity-monitor`.

**Why:** the current setup works, but it's clunky: viewing the calendar
means `ikhal` (a terminal UI), and quick add means a fuzzel prompt plus a
Python script (`qcal`). Matt wants something that feels like the real
Fantastical: view the calendar and events, and add events in natural
language with a live preview of how the text is read. The parsing is
rule-based, **never AI**.

It is the Fantastical **mini window** (the menu bar popover): a quick-add
field, a month grid and an upcoming-events list in one narrow popup. The
full app with day and week time grids is not part of this.

## Goals

- Open instantly from the yambar clock (and `$mod+c`) as a popup at the
  top right, and close as easily.
- Show the month and the upcoming events from all of Matt's Fastmail
  calendars, in each calendar's colour.
- Clicking an event zooms into a details card; Escape zooms back out.
- Quick add in natural language with a live preview, written in Rust
  (port of `qcal`'s rules), creating the event on Fastmail.
- Replace `ikhal` (clock click) and `qcal` + fuzzel (`$mod+c`) as the
  desktop entry points (qcal itself is kept). No Python
  in the path; khal is no longer used by this app.

## Non-goals

- Day/week/month time-grid views (Fantastical's full app). Possible
  later, as a mode in the same app.
- Editing or deleting events. View-only; changes happen on Fastmail's
  website.
- An "Open in Fastmail" button. Fastmail's web app has no documented
  per-event link, and CalDAV addresses only download the raw file
  (investigated; decided by Matt to drop it).
- Talking to Fastmail directly. vdirsyncer keeps doing all sync.
- Hiding or filtering calendars, settings UI, config files.
- Reminders/notifications, tasks (VTODO), invitations/RSVP.
- AI or fuzzy natural-language parsing (e.g. `dateparser`, LLMs).

## Anti-goals (failures even if it "works")

- **Wrong events:** missing occurrences, phantom occurrences, or wrong
  times. 204 of Matt's 3,223 event files repeat (RRULE in a VEVENT; most
  other RRULE lines are daylight-saving rules inside VTIMEZONE blocks);
  32 have moved/changed occurrences (RECURRENCE-ID) and 19 have
  cancelled ones (EXDATE).
- Slow to appear after clicking. It's a glance-and-go popup.
- A quick-add parse that silently differs from what the preview showed.
- Losing a typed event (e.g. Enter appears to succeed but nothing is
  written).
- Burning CPU/GPU while open.

## Constraints

- **Toolkit (from the template):** Rust, edition 2024, `eframe` 0.37 with
  default backend and features (winit + wgpu), native Wayland.
- **Calendar library (decided by Matt):** `calcard` (Stalwart) for
  parsing, recurrence expansion, time zones, and writing new events.
  `chrono` and `uuid` come with it; `libc` for `flock`, as in the
  template. Anything else needs a reason.
- Data lives where vdirsyncer puts it (see `~/.dotfiles/CALENDAR.md`):
  - `~/.local/share/calendars/fastmail/<calendar-id>/*.ics`, one event
    per file, 3,223 files, 14 MB. Reading all of it takes ~0.04 s.
  - Each calendar directory has `displayname` (e.g. `Matt Olenik`) and
    `color` (e.g. `#A47AE2`, sometimes 8-digit `#711A76FF`) files.
  - Calendars: Matt Olenik (main, 2,559 events), Family, House Stuff,
    Calendar, Contacts (birthdays), Holidays in United States, Tasks.
  - Time zones: almost all IANA (`America/Los_Angeles` etc.), but a few
    Windows names (`Pacific Standard Time`, `Central Standard Time`).
  - Some events are malformed (khal warns: RRULE UNTIL before DTSTART,
    recurrences that never occur, DTSTART == DTEND). Skip what can't be
    read; never crash on a bad file.
- vdirsyncer: a systemd timer syncs every 15 min (+ metasync). New local
  files are uploaded on the next sync; the app also starts one itself.
- Target: CachyOS, sway, US locale, `America/Los_Angeles`, week starts
  Sunday. rustc 1.100.
- Look: same as activity-monitor and yambar — Catppuccin Mocha palette and
  MesloLGM Nerd Font (copy `theme.rs` from the template).

## Approaches considered

### Event data
1. **khal as a subprocess** (`khal list --json`, `khal new`). khal already
   expands recurrences correctly. Costs ~0.35 s just to start, Python in
   the path. Was the first plan; replaced.
2. **`calcard`** — one crate built for Stalwart's CalDAV server: parse,
   expand recurrences, time zones (including Windows names), write.
   **Chosen by Matt.** Risk: I'm not fully sure its expansion API is
   usable directly by a client; verified as build step 1 (below).
3. `icalendar` + `rrule` + `chrono-tz`, with our own glue for overrides,
   EXDATE, all-day rules and Windows time zones. Rejected: the glue is
   where calendar bugs live.

### Quick-add parser
Port `qcal`'s rules to Rust (decided by Matt: no Python). Calling the
Python script per keystroke would be too slow for a live preview anyway.

### Window
A normal eframe window that sway floats, as `ikhal` is today. A real
bar-style popup (layer-shell) isn't supported by eframe; switching
toolkits would abandon the template. Only sensible option.

## The design

### Window and launch

- Binary `fantical`, title `Fantical`, Wayland app_id
  `me.olenik.fantical`. Installed with `cargo install --path . --root
  ~/.local` (as the template).
- Single instance: `flock` on `$XDG_RUNTIME_DIR/fantical.lock` (copy the
  template's `lock.rs`); a second launch exits immediately.
- **Modal popup (decided by Matt):** sway rule, in
  `~/.dotfiles/config/sway/config`:
  `for_window [app_id="me.olenik.fantical"] floating enable, sticky enable, resize set 380 640, move position <x> <y>`
  placing it at the top right just under the bar (exact position: my
  call, to fit the bar's 28 px height and 10 px margin; e.g.
  `move absolute position` computed in the toggle script, or
  `move position 100 ppt` then nudged).
- **Closes** on: Escape at the top level, clicking the clock again, or
  **losing keyboard focus** (clicking anywhere else). Close by sending
  `ViewportCommand::Close` when `ctx.input(|i| i.viewport().focused)`
  turns false *after having been true* (so it doesn't close before first
  focus).
- **Toggle script** `scripts/fantical-toggle` → `~/.local/bin`: if the
  window exists, `swaymsg '[app_id=me.olenik.fantical] kill'`; otherwise
  launch it. Clicking yambar doesn't move sway's keyboard focus, so the
  popup is still open and focused when the clock click arrives.
  `$mod+c` uses the same script: the quick-add field is always focused
  on open, so no separate "add" mode is needed.
- Adding an event does **not** close the popup.
- **Wiring (in `~/.dotfiles`):**
  - `config/yambar/sway.yml` and `config/yambar/config.yml`: the clock's
    date and time `on-click` → `~/.local/bin/fantical-toggle` (replacing
    the `ghostty … ikhal` command).
  - `config/sway/config`: replace the `me.olenik.ikhal` rule with the
    fantical rule; `bindsym $mod+c exec ~/.local/bin/fantical-toggle`
    (replacing `qcal --launcher`).
  - Then **restart yambar** so the clock click takes effect (decided by
    Matt): run `pkill -x yambar`, wait for it to exit, then
    `swaymsg exec 'yambar -c ~/.config/yambar/sway.yml'`. Don't put both
    in one `swaymsg exec` pair; they race and the kill can take out the
    new bar. Reload sway (`swaymsg reload`) for the new rule and binding.
  - `CALENDAR.md`: document fantical as the desktop calendar; note that
    ikhal is no longer wired to the clock and `$mod+c` now opens
    fantical.
  - **`~/.local/bin/qcal` stays (decided by Matt).** It is no longer bound
    to `$mod+c` but remains usable from a shell. khal stays installed.

### Layout (mini window, ~380 × 640)

```
┌───────────────────────────┐
│ 📅 Lunch w/ Sam fri noon_  │  quick-add field (focused on open)
│  ↳ Lunch w/ Sam · Fri Dec 4│  live preview / yellow error
│    12:00–13:00 · Matt Olen…│
├───────────────────────────┤
│   December 2026     ‹ ›   │  month grid
│ S  M  T  W  T  F  S       │
│       1• 2  3• 4  5•      │
│ ...                       │
├───────────────────────────┤
│ TODAY · Mon Nov 30        │  upcoming list (scrolls)
│  Nothing scheduled        │
│ TUE DEC 1                 │
│  ● 17:00–21:00 Games      │
│ THU DEC 3                 │
│  ● 19:00–20:00 Games with…│
└───────────────────────────┘
```

### Month grid

- Six rows, weeks start Sunday. Today is circled (blue). Days outside the
  month are dimmed.
- Each day shows up to 3 coloured dots, one per distinct calendar with
  events that day (my call; Fantastical-like).
- ‹ › change the month. Clicking a day scrolls the list to that day (and
  selects it); if the day is beyond the loaded range, the range extends.

### Upcoming list

- Starts at today; covers about 6 weeks ahead of the first visible day
  (my call). Grouped under day headings (`TODAY · Mon Nov 30`,
  `TUE DEC 1`). Days with no events are skipped, except Today, which
  shows "Nothing scheduled".
- Row: calendar colour dot, time (`17:00–21:00`, `all-day`), title,
  ellipsized.
- **All times display in 24-hour format (decided by Matt)**, `%H:%M`,
  matching the bar clock: list rows, the quick-add preview and the
  details card. (Quick-add *input* still accepts `3pm`, `noon` etc.)
- All-day and multi-day events appear on every day they cover (my call),
  listed first in each day. Timed events crossing midnight appear on
  both days.
- Arrow keys move a highlight through rows; Enter opens details.

### Details card (zoom)

- Clicking an event (list row or, if implemented, a grid day's event)
  replaces the popup content with a details card, with a short zoom
  animation (egui `animate_value_with_time`, ~150 ms; my call).
- Shows: title; date and time (with time zone if it differs from local);
  calendar name with its colour; location; repeat rule in plain words
  (`Every Thursday`, `Yearly`, `Every 2 weeks until Mar 1` — best effort
  from RRULE, fall back to "Repeats"); notes (DESCRIPTION), with URLs
  clickable (opened via `xdg-open`; my call); organizer and attendees if
  present.
- `‹ Back` button at the top. No edit, delete or "Open in Fastmail".

### Escape (decided by Matt + my call for the field)

Escape always goes back one level:
1. Details card → back to the main view, the originating row still
   highlighted.
2. Main view with text in the quick-add field → clear the field.
3. Main view, empty field → close the popup.

### Quick add

- The field has keyboard focus on open.
- Every keystroke re-parses (pure Rust, microseconds) and updates the
  preview line: `title · date time · calendar`, plus `@ location`,
  `↻ repeat`, `🔔 alarm` when present. A parse error shows in yellow
  with the reason (e.g. `no date or time found`).
- **Enter creates immediately** (no confirm step; the preview is the
  confirmation). Enter on an error does nothing.
- On create: write the new `.ics` file into the chosen calendar's
  directory (temp file + rename so vdirsyncer never sees a partial
  file), reload, highlight and scroll to the new event, clear the field,
  then start `vdirsyncer sync` detached in the background (stdout/stderr
  to null). If writing fails, keep the text in the field and show the
  error; never clear on failure.
- The event written: `VCALENDAR` with one `VEVENT`: `UID` (new UUID v4),
  `DTSTAMP`, `SUMMARY`, `DTSTART`/`DTEND` (timed: `TZID=` the system
  zone; all-day: `VALUE=DATE`, DTEND exclusive = last day + 1), optional
  `LOCATION`, `DESCRIPTION`, `RRULE` (`FREQ=…` and `UNTIL`), `VALARM`
  (`TRIGGER:-PT15M`, `ACTION:DISPLAY`). File name `<uid>.ics`. Include a
  `VTIMEZONE` only if calcard requires it (Fastmail accepts TZID with
  IANA names).

#### Parser rules (port of `qcal`)

Source of truth: `~/.local/bin/qcal` (Python). Port its behaviour, not
its regex style; any internal structure is fine. Syntax, any order,
leftover words become the title:

| Kind | Examples |
|---|---|
| Date | `today` `tonight` `tomorrow`/`tmrw`/`tmr` `day after tomorrow` `fri` `next fri` `in 3 days` `in 2 weeks` `in a month` `dec 5` `december 5th 2027` `5th of march` `12/5` `12/5/27` `2026-12-05` |
| Time | `3pm` `3:30p` `noon` `midnight` `15:00` (bare `9:30` is 24-hour) |
| Range | `3-4pm` `11-1pm` (=11am–1pm) `8pm-1am` (next day) `3pm to 5pm` `dec 20 - dec 27` `jan 12-14` |
| Duration | `for 90 min` `2h` `1h30m` `1.5 hours` `half an hour` `an hour` (default 1 h) |
| Repeat | `daily` `weekly` `monthly` `yearly`/`annually` `every day/week/month/year` `every tuesday`, then optional `until <date>` |
| Calendar | `#fam`: case-insensitive exact, then prefix, then substring match on display names of **writable** calendars; ambiguous or no match is an error |
| Alarm | `!15m` `!1h` `!1d` |
| Location | `@ Joe's Cafe` (rest of the text after `@`, once date/time tokens are removed) |
| Notes | `:: free text` |

Rules: no time → all-day. Time but no date → today, or tomorrow if that
time has passed. Bare weekday → next occurrence, today counts; `next
<weekday>` = +7 days. Month/day without year that has passed → next
year. `12/5` is month/day (US). Invalid dates (`feb 30`) are errors.
Default calendar when no `#`: **Matt Olenik** (constant in code, my call:
no config file).

**Read-only calendars (decided by Matt):** `Contacts` (birthdays generated
from contacts) and `Holidays in United States` (subscribed feed). They are
shown in the popup but quick add never writes to them: a hard-coded list
of display names in code. `#` matching skips them; if a `#tag` would only
match a read-only calendar, the preview shows a yellow error such as
`Holidays in United States is read-only`, and Enter does nothing. All
other calendars are writable. (Why: Fastmail would reject the upload, and
the detached background sync hides the error, so the event would appear
locally but never reach Fastmail.)

Test cases to port (expected results for "now" = Sat 2026-11-28 10:00):

| Input | Expected |
|---|---|
| `Dentist tomorrow 3pm` | Sun Nov 29 15:00–16:00 |
| `Lunch with Sam friday at noon for 90 min @ Joe's Cafe` | Fri Dec 4 12:00–13:30, location `Joe's Cafe` |
| `Team sync every tuesday 10-10:30am #work` | Tue Dec 1 10:00–10:30, weekly, calendar `work` |
| `Flight to NYC dec 5 7:15am-9:40am` | Sat Dec 5 07:15–09:40 |
| `Vacation dec 20 - dec 27` | all-day Dec 20–27 inclusive |
| `Conference jan 12-14` | all-day 2027-01-12–14 |
| `Call mom in 2 days at 6pm !15m` | Mon Nov 30 18:00–19:00, alarm 15m |
| `Gym 7am` | Sun Nov 29 07:00 (passed today) |
| `Review 11-1pm` | Sat Nov 28 11:00–13:00 |
| `Pay rent monthly 12/1 until 6/1/27` | all-day Dec 1, monthly until 2027-06-01 |
| `Birthday party next sat 8pm-1am @ Alex's place :: bring cake` | Sat Dec 5 20:00 – Sun Dec 6 01:00, location, notes |
| `Standup daily 9:30 15m` | Sun Nov 29 09:30–09:45, daily |
| `Movie tonight 7:30pm 2h30m` | Sat Nov 28 19:30–22:00 |
| `Mom's birthday 3rd of march yearly` | all-day 2027-03-03, yearly |
| `Meeting at the office 2pm for half an hour` | Sat Nov 28 14:00–14:30, title `Meeting at the office` |
| `Sprint planning 2026-12-07 13:00 to 14:30` | Mon Dec 7 13:00–14:30 |
| `nothing here` | error: no date or time found |
| `tomorrow 3pm` | error: no title |
| `Thing feb 30` | error: invalid date |

(`#work` doesn't exist in Matt's calendars; in the app it's an error.
The parser test should check the raw `#` token; calendar matching is
tested separately against the real names.)

### Loading and refresh

- On open: draw immediately; load calendars on a background thread
  (parse all files once, expand occurrences for the visible range: the
  displayed month's 6 weeks ∪ the list's range). Show events as soon as
  loaded. Expected well under 0.2 s; measure.
- Reload after creating an event, and when the month/range changes
  beyond what's expanded (re-expand from parsed data; no re-read needed).
- No file watching: each open starts fresh. (shortcut: the popup is
  short-lived; add a watcher only if Matt keeps it open.)
- Repaint only on input or animation, like the template; near-zero idle
  cost.

### Correctness check against khal (build step 1, gate)

Before building UI, a test binary/`#[test]` (ignored by default, run
manually) loads the real data with calcard, expands
`2026-11-29 .. +42 days`, and compares with
`khal list --json title --json start --json end --json all-day --json calendar --json uid --day-format '' 2026-11-29 42d`
(khal's output is known-good). Compare as sets of
`(calendar, uid, title, start, end, all-day)`. Any difference not
explained by khal's own skipped-malformed-event warnings **stops the
build** and goes back to Matt: fix the gap, or fall back to khal.

### Testing

- Unit tests: every parser case above (with a fixed "now"); calendar
  name matching, including `#hol` → read-only error and `#con` never
  matching Contacts; ICS output round-trips through calcard (written event
  parses back to the same title/times/rrule/alarm); colour parsing
  (`#RRGGBB` and `#RRGGBBAA`); list grouping (all-day first, multi-day
  on each day, Today always present); repeat-rule wording.
- The khal comparison above.
- By hand: open from the clock and `$mod+c`; click away closes; Escape
  levels; add an event and see it on Fastmail's web after the sync;
  measure launch-to-first-frame and idle CPU.

## Left to the builder

- Module layout and internal data structures.
- Exact popup position math, grid and row styling within the theme.
- How the zoom animation looks, within ~150 ms.
- Repeat-rule wording beyond the common cases.
- Whether a grid day's click also offers its events directly (the list
  jump is required; more is optional).
