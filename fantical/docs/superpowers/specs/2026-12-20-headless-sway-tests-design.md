# Fantical: test suite on a headless sway

Date: 2026-12-20. Status: approved 2026-12-20.

## Intent

`cargo test` covers the pure parts (parser, expansion, formatting). Everything that
needs a window, a compositor or another program is unchecked: focus and close-on-blur,
the two sway scripts, what gets passed to `vdirsyncer`, child processes, the red
"sync failed" icon, the midnight wake-up. The audit and the fixes of 2026-12-20 left a
list of things that were assumed, not seen. This suite runs the real binary on a
private headless sway and turns each of those assumptions into a test that passes or
fails.

## Goals

- Run the real `fantical` binary and the repo's `scripts/fantical-toggle` and
  `scripts/fantical-detach` on a sway nobody is looking at.
- One test per assumption from this session (the table in "Test cases" names the source
  of each).
- One command to run it all: `scripts/test-headless`.
- Every test builds its own small world (home folder, calendars, lock folder), so tests
  do not depend on each other or on the machine's real data.

## Non-goals

- Replacing the unit tests. Parser and expansion logic stays in `cargo test`.
- Pixel-perfect screenshot comparison. Looks are checked by eye; the suite saves
  screenshots for that.
- CI. The suite runs by hand on this machine.
- Testing Fastmail. No test uses the network.

## Anti-goals (the suite has failed if any of these happen)

- It touches the live sway session: its windows, focus, pointer or clipboard.
- It runs the real `vdirsyncer` config, or reads or writes `~/.config/fantical`,
  `~/.local/share/calendars` or `~/.local/bin`.
- Product code changes only to make a test possible (state dumps, test flags, fake clocks).
- Plain `cargo test` gets slow or starts needing sway.

## What the recon found

- The app can be redirected with environment variables alone. `HOME` moves the calendar
  root, `~/.config/fantical` and the detach script path; `XDG_RUNTIME_DIR` moves the
  single-instance lock; `PATH` decides which `vdirsyncer`, `swaymsg` and `xdg-open` it
  runs; `FANTICAL_BIN` and `FANTICAL_DETACH` point the scripts at a build. A probe on
  2026-12-20 confirmed it: fixture home, stand-in `vdirsyncer`, typed "Dentist tomorrow
  3pm" + Enter, and the event file appeared in the fixture calendar.
- The time zone comes from `/etc/localtime` and cannot be redirected. Tests compute
  expected dates in the machine's zone.
- The list and the month grid are painted by hand, so they are not in any accessibility
  tree. A test cannot read "Dentist" off the screen as text.
- The app decides close-on-blur from `swaymsg -r -t get_config`, read once at start.
- Installed: sway (swayfx 0.6.1), swaymsg, grim, jq, vdirsyncer 0.21, ImageMagick,
  bwrap, libfaketime (installed 2026-12-20). Missing: wtype, ydotool.
- `~/agent-desktop/bin/agent-desktop` starts a private headless sway and has `type`,
  `key`, `click`, `screenshot`, `wait` and `windows`. Started with a private
  `XDG_RUNTIME_DIR` it is fully separate: sway's own sockets land in that folder too.
  `~/widgets/weather/scripts/test-desktop` already wraps it this way.
  (`AGENT_DESKTOP_RUNTIME` alone is not enough: it moves agent-desktop's state files, but
  sway's sockets stay in the real `/run/user/$UID`.)
- `~/widgets/statusbar/scripts/headless` is the other headless sway in use. It can click
  and press one key by code. It cannot type text.

## Approaches

1. **Rust integration tests driving a private agent-desktop (chosen).** `tests/headless.rs`,
   every test `#[ignore]`, run by `scripts/test-headless`. The tests start the app with
   `std::process::Command` and an explicit environment, send input through the
   `agent-desktop` command line, and look at sway's tree, files, process state and a few
   pixels. Same language as the rest of the repo, same pattern as the existing ignored
   `matches_khal` test and as weather's `tests/daemon.rs`. No new crate.
2. **Shell cases on statusbar's `scripts/headless`.** Follows the widget convention, but
   that helper cannot type, so quick add would need a new typing tool first, and about
   45 cases with assertions in `sh` and `jq` are hard to keep readable.
3. **In-process UI tests (egui_kittest), no sway.** Fast, but it cannot see what was
   actually assumed here: focus, blur, sway scripts, child processes. It also adds a
   dependency. Not what was asked for.

Choice: 1, my call (the request named the outcome, not the tooling).

## Design

### Pieces

| Piece | What it does |
|---|---|
| `scripts/test-headless` | Starts a private desktop, builds, runs the tests, stops the desktop (also on failure or Ctrl-C). |
| `tests/headless.rs` | The test cases and their small helpers. |
| `tests/shims/vdirsyncer-stub` | Stand-in `vdirsyncer`: logs each call, then does what the test's scenario file says. |
| `tests/shims/vdirsyncer-real` | Guard in front of the real `vdirsyncer`: refuses unless its config is inside the test's world, then logs and runs it. |
| `tests/shims/swaymsg` | Answers `-t get_config` from a file in the world; passes every other call to the real `swaymsg`. |

Whether `tests/headless.rs` is one file or a small module folder is the builder's call.

### The desktop

`scripts/test-headless` starts agent-desktop with a private `XDG_RUNTIME_DIR`,
`/run/user/$UID/ftd` (a short path: socket paths are limited to 108 bytes), the same way
weather's `scripts/test-desktop` does, and the default 1280x800 output. Every later
`agent-desktop` call from the tests runs with that same `XDG_RUNTIME_DIR`. Then, through `swaymsg` on that desktop only:

- `for_window [app_id="me.olenik.fantical"] floating enable, sticky enable, resize set 380 640, move position 880 20`
  (the live rule, moved to fit the smaller output; the popup sits in the right half);
- `layout splith`, and one filler window (alacritty, as weather's helper uses) so there is
  something to click on and to tile next to.

It exports `WAYLAND_DISPLAY` as an absolute path, `SWAYSOCK`, the agent-desktop variables
and `FANTICAL_TEST_DESKTOP=1`, then runs
`cargo test --release --test headless -- --ignored --test-threads=1`.
Release, because a debug build takes 2 s to expand the calendars and timing tests would lie.
One thread, because all tests share the one desktop.

Every test first checks `FANTICAL_TEST_DESKTOP=1` and that `SWAYSOCK` and
`WAYLAND_DISPLAY` lie under `/run/user/$UID/ftd`. If not, it fails with "run scripts/test-headless". This is the
guard against driving the live session.

### The world (one per test)

A fresh temp folder:

```
world/
  home/.local/share/calendars/fastmail/<id>/{displayname,color,*.ics}
  home/.config/fantical/{hidden,default}        only when the test wants them
  home/.config/vdirsyncer/config                real-vdirsyncer tests, and S20
  server/<id>/…                                 real-vdirsyncer tests only: the "Fastmail" side
  run/                                          XDG_RUNTIME_DIR: the lock
  bin/{vdirsyncer,swaymsg,xdg-open}             the shims, first in PATH
  sway-config                                   what the swaymsg shim answers
  scenario                                      what the vdirsyncer stub does
  calls.log  app-stderr.log  shots/
```

The app is started with a cleared environment plus exactly: `HOME`, `XDG_RUNTIME_DIR`,
`XDG_CONFIG_HOME` and `XDG_DATA_HOME` (inside `home`), `PATH` (`world/bin` then
`/usr/bin`), `WAYLAND_DISPLAY`, `SWAYSOCK`, `VDIRSYNCER_CONFIG`, `FANTICAL_BIN`
(cargo's build), `FANTICAL_DETACH` (the repo's script). The app's own CalDAV question (which calendars are
read-only) goes to whatever URL the world's vdirsyncer cache names, so a world never
names a real server. Its stderr goes to
`app-stderr.log`. Nothing from the real session leaks in.

Fixture events are generated relative to today's date at test start. A test that starts
within two minutes of local midnight waits it out first.

### The stand-in vdirsyncer

Each call appends a line to `calls.log`: arguments, start time, end time, exit code, how
many `y` lines arrived on stdin. The `scenario` file says, per subcommand (`sync`,
`metasync`, `discover`): exit code, seconds to sleep first, a marker line to print on
stderr, and files to copy into or remove from the calendar folders (this plays the part
of the server changing things).

### The real vdirsyncer

For the tests that are about vdirsyncer itself. The world's config mirrors the live one
except for the storage type: pair `fastmail_cal`, `a` = filesystem at the fixture
calendar root, `b` = filesystem at `world/server`, `collections = ["from b"]`,
`metadata = ["color", "displayname"]`, `conflict_resolution = "b wins"`, `status_path`
inside the world. A calendar that rejects writes is a server folder with write
permission removed.

### Driving and looking

- **Input:** `agent-desktop type`, `key`, `click`. Click coordinates are output pixels;
  the popup's place and size are fixed, so the builder reads each target once from a
  screenshot and names it (`SYNC_BUTTON`, `GEAR`, `DETACH`, `CLOSE`, `FILLER`).
- **Waiting:** a `wait_until(condition, timeout)` poll. No fixed sleeps, except where a
  test asserts that something did not happen ("still open after 1 s").
- **What a test may look at**, in this order of preference:
  1. sway's tree: is there a window, floating or tiled, its rectangle, is it focused;
  2. files in the world: event files, `hidden`, `default`, `server/`;
  3. `calls.log`;
  4. the process table: is the app alive, its children, any in state Z, CPU ticks from `/proc/<pid>/stat`;
  5. `app-stderr.log`;
  6. pixels, through three named probes only:
     - `footer_is_red`: pixels near `#f38ba8` in the bottom 44 px of the popup;
     - `today_cell`: which grid cell holds the filled red circle;
     - `list_changed`: a hash of the list area differs from an earlier one.
- Screenshots come from `grim -t ppm` on the private desktop and are read by hand
  (a PPM is a short header and raw RGB), so no image crate is needed. Each test saves a
  final screenshot to `world/shots/`; failed tests keep their world and print its path.

## Test cases

Source column: A = audit "Not checked", F = "not verified" after the fixes, L = one of
the smaller items left out of the audit, C = judged from code only.

### Window, focus and the two scripts

| ID | Assumption | Steps | Passes when |
|---|---|---|---|
| W1 | The popup opens as a floating 380x640 window and takes focus (C) | run `fantical-toggle` | tree has `me.olenik.fantical`, floating, 380x640, focused, within 2 s; no "panicked" in stderr |
| W2 | `fantical-toggle` closes an open popup (A: scripts not run) | toggle twice, then a third time | after the 2nd: no window, process gone; after the 3rd: a window again (the lock was released) |
| W3 | Only one copy runs (C) | start the binary while the popup is open | the 2nd process exits 0 within 1 s; still one window |
| W4 | Escape clears text first, then closes (C) | type `abc`, Escape, Escape | window still there after the 1st, gone after the 2nd |
| W5 | Escape leaves the details card before anything else (C) | fixture event today; Down, Enter, Escape | `list_changed` after Enter, back to the first hash after Escape; window still open |
| W6 | With `focus_follows_mouse no`, clicking another window closes the popup (C) | sway-config has the line; click the filler | popup gone within 1 s |
| W7 | Without that line it stays open (C) | sway-config without it; click the filler | popup still there after 1 s |
| W8 | A focus blip shorter than 150 ms does not close it (C) | config as W6; one `swaymsg` call that focuses the filler and then the popup | popup still there after 1 s. Builder: drop this case if the blip cannot be produced reliably, and say so. |
| W9 | Detach turns the popup into the rightmost tiled column, 380 wide (A) | click `DETACH` | tree: not floating, not sticky, last column of the workspace, width 380 |
| W10 | A popup in the left half detaches to the left edge (A) | move it to x=20 first; click `DETACH` | first column of the workspace |
| W11 | A detached window ignores Escape and blur; its close button works (C) | after W9, config as W6: Escape, click filler, click `CLOSE` | still there after each of the first two; gone after the third |

### Sync, with the stand-in vdirsyncer

| ID | Assumption | Steps | Passes when |
|---|---|---|---|
| S1 | Opening runs one event sync, no metasync (C) | open | `calls.log`: exactly one `sync` within 2 s |
| S2 | A failed sync shows; a good one clears it (F) | scenario: sync exits 1; open; then exit 0; click `SYNC_BUTTON` | `footer_is_red` after open; not red after the click settles; log shows `sync` then `metasync` |
| S3 | The metasync runs even when the sync failed (C) | sync exits 1, metasync exits 0; click `SYNC_BUTTON` | both calls logged; red |
| S4 | A failed metasync alone also shows (C) | sync 0, metasync 1; open, then click | not red after open; red after the click |
| S5 | The list reloads after a failed sync (audit finding 3) | on `sync` the stub copies an event for today into the calendar, then exits 1 | `list_changed`, and red |
| S6 | The icon stays red while a retry runs (F) | red; scenario: sleep 3 s then exit 0; click | still red 1 s after the click; not red once the call has ended |
| S7 | Quick add writes one file, syncs once through the tracked path, and leaves no dead process (F) | type `Dentist tomorrow 3pm` + Enter | one new `.ics` in the default calendar with `SUMMARY:Dentist` and tomorrow 15:00; one more `sync` in the log; after it ends the app has no children and none in state Z; a second Enter creates nothing (the field was cleared) |
| S8 | Bad input writes nothing | type `nothing here` + Enter | no new file, no new call |
| S9 | The parser fixes hold end to end | `Lunch 12-12:30` + Enter; then `Trip dec 20 - dec 27 9am` + Enter | first: `DTSTART…T120000`; second: no file |
| S10 | With some calendars hidden, only the shown ones are named to vdirsyncer (C) | two calendars; `hidden` lists B before start; click `SYNC_BUTTON` | calls are `sync fastmail_cal/<A>` and `metasync fastmail_cal/<A>`; B's events never show (`today_cell` row has no B event: compare `list_changed` with a world that has only A) |
| S11 | With none hidden, the calls have no arguments (C) | no `hidden` file; click | `sync` and `metasync` bare |
| S12 | With all hidden, nothing runs and nothing turns red (fix 1 decision) | `hidden` lists every id; open; click | no calls at all; not red |
| S13 | Unchecking a calendar in settings writes the file (C) | click `GEAR`, click B's checkbox | `hidden` contains B's id; a `sync` click afterwards names only A |
| S14 | The default calendar, tags and read-only names route quick adds (C) | `default` = B; `x tomorrow 3pm`; `y tomorrow 3pm #a`; a calendar named "Holidays in United States" and `z tomorrow #hol` | file in B; file in A; no file |
| S15 | Regaining focus syncs again only after 30 s (C) | config as W7; focus filler and back at once; then again after 31 s | no new call the first time; one new `sync` the second. Slow: about 35 s. |
| S16 | vdirsyncer's error text reaches the launcher's log (F) | stub prints a marker on stderr | marker is in `app-stderr.log` |
| S17 | A sync still finishes when the popup closes under it (A) | stub sleeps 2 s then logs its end; close the popup at once | the call's end line appears |
| S18 | Discover says yes, then syncs events, names and colours (C) | stub `discover` creates calendar folder C; `GEAR`, click Discover | calls in order: `discover` (with `y` lines on stdin), `sync`, `metasync`; then `x tomorrow 3pm #<C's name>` + Enter writes into C |
| S20 | Discover asks the server which calendars we may only read, and quick add then refuses them (added 2026-12-20) | the world's vdirsyncer config and cached collection list point at a stand-in server on `127.0.0.1` that answers the PROPFIND with calendar B lacking `bind`; `GEAR`, click Discover; then `x tomorrow 3pm #<B's name>` + Enter | the server got one `PROPFIND` with `Depth: 1` and a login; `home/.config/fantical/readonly` holds B's id; no file is written into B. With the server answering 401, an existing `readonly` file is left as it was. |
| S21 | Enter in the same burst as the last typed character saves the whole text (added 2026-12-20, after S9 failed one run in three) | sixteen times: type an input and Enter in one call, alternating `Lunch 12-12:30` and `Call 10am tomorrow` | each is saved with its own title; sixteen files in all |
| S19 | 3,300 files load fast (audit: 0.19 s) | generate 3,300 events, 100 of them daily rules | the list is drawn (not "Loading…", by `list_changed` against the loading frame) within 2 s of the window appearing |

### The real vdirsyncer

`V1` to `V6` run vdirsyncer alone, no window: they test what we assumed about the tool.
If one fails, the assumption was wrong and the code built on it needs another look.
`V7` to `V14` run the app with the real tool.

| ID | Assumption | Steps | Passes when |
|---|---|---|---|
| V0 | The guard works | run the shim with a config outside the world | it refuses, exit 97, and the real tool is not started |
| V1 | One failing calendar makes the run exit non-zero while the others still sync (audit finding 3, not provoked) | calendars A, B; a local event waits in B; server B is not writable; a new server event waits in A; `sync` | exit code is not 0, and A's event arrived locally |
| V2 | `sync` and `metasync` accept `pair/collection` (C) | `sync fastmail_cal/A`, `metasync fastmail_cal/A`, with changes waiting in A and B | exit 0; only A changed |
| V3 | Naming a folder the server does not have fails the whole run (A) | local folder S only; `sync fastmail_cal/A fastmail_cal/S` | exit code is not 0 and A did not sync |
| V4 | Two syncs at once do no harm (A) | add a local event; start two `sync` at the same moment; 10 rounds | server holds exactly one copy of each; local files intact; a following single `sync` exits 0 |
| V5 | Saying yes to `discover` only ever creates local folders (the `shortcut:` in `write.rs`) | new server folder C; local-only folder S; `discover` with 100 `y` lines | C exists locally; S does not exist on the server; exit 0 |
| V6 | `metasync` brings names and colours down (C) | change `displayname` and `color` on the server side | the local files match after `metasync` |
| V7 | A quick add reaches the server | type an event + Enter | the file is in `server/<default>/`; not red |
| V8 | A server change shows after the sync button | add an event file on the server; click | the file is local; `list_changed` |
| V9 | A server delete removes it here | delete on the server; click | local file gone |
| V10 | A calendar that rejects writes: the event stays local, the failure shows, the others still refresh (A: the "Partiful" question; findings 1 and 3) | server P not writable; `x tomorrow 3pm #p` + Enter; a server event waits in A | file in local P, not in server P; red; A's event arrived |
| V11 | A hidden calendar is not synced | B hidden; server events wait in A and B; click | A's arrived, B's did not |
| V12 | A stale local folder plus a hidden calendar: the shown calendars still sync (A; fixed 2026-12-20, it used to stop every sync) | local S not on the server, B hidden; server events wait in A and B; click | every call is `sync fastmail_cal/A` or `metasync fastmail_cal/A` and exits 0; A's event arrived, B's did not; not red |
| V13 | The discover button brings in a new server calendar | new server folder C with events; `GEAR`, Discover | local C exists with its events and `displayname` |
| V14 | A quick add during the opening sync is safe (A) | 2,000 events on the server so the first sync takes seconds; open; quick add at once | in the end the server holds one copy; a later sync exits 0; not red |

### Time and idle

| ID | Assumption | Steps | Passes when |
|---|---|---|---|
| T1 | The popup uses no CPU when idle, with the midnight timer armed (F) | open; wait for the opening sync to end; watch 10 s; repeat detached and unfocused | at most 1 CPU tick in each 10 s |
| T2 | "Today" moves at midnight with no input (F) | start under `faketime` at 23:59:45 local; note `today_cell`; wait 25 s, touching nothing | `today_cell` is the next cell; at most 5 CPU ticks during the wait |

`T2` needs libfaketime (installed 2026-12-20). On a machine without it the test prints
"skipped: install libfaketime" and passes. Faking the clock from outside is the only way that
keeps test hooks out of the app.

### Additions to the plain unit tests (no window needed)

Two things were seen only in a throwaway probe. They belong in `cargo test`:

| ID | Assumption | Test |
|---|---|---|
| U1 | A timed event with no end is shown as lasting until 23:59:59 that day | `events.rs`: `DTSTART` at 10:00, no `DTEND`; expect end 23:59:59 |
| U2 | A `STATUS:CANCELLED` event is listed like any other | `events.rs`: such an event is in `occurrences`. Flip the assertion if the product later hides them. |

### Assumptions this suite cannot settle

- **Which calendars are read-only on Fastmail.** That is a fact about the real account.
  Settled by hand on 2026-12-20 with one read-only PROPFIND: "Partiful" and "Holidays in
  United States" lack the `write`, `write-content`, `bind` and `unbind` privileges; the
  other six have them, "Contacts" included. Fastmail does not mark a subscription in
  any other way over CalDAV (the resource type is a plain calendar, there is no source
  property), and vdirsyncer syncs none of this. So the app offers "Partiful" as writable
  today, and `V10` is that case.
- **Real CalDAV failures** (revoked password, 403, 412). The folder-to-folder pair stands
  in for them with permission errors; the exit-code behaviour is assumed to be the same.
- **Glyphs and looks.** A missing Nerd Font still paints something. The saved screenshots
  are for a human.
- **The live wiring:** the `$mod+c` binding, the yambar click, the live window rule.
- **A `focus_follows_mouse` change at runtime.** The code documents this as a known limit.
- **Known odd parses left out of the audit** ("Buy 2 a batteries tomorrow" as 02:00) are
  not pinned; a test that asserts a bug would only get in the way of fixing it.

## When a test fails

A red test is a finding, not something to make green inside this work. The builder
writes every case to assert the assumption as stated, runs the suite, and reports which
cases fail and what was seen instead. No product code is changed and no assertion is
flipped to match. `scripts/test-headless` exits non-zero until the product is fixed in a
later task, or until the assertion is changed on purpose. Each case stands on its own:
`V10`, for example, is written without relying on `V1` holding.

## Calls I made (correct any of these)

- A failing test stays red and is reported; this work fixes no product code (section above).

- agent-desktop as the driver, not statusbar's `scripts/headless`: it can type.
- A 1280x800 output with the popup rule moved to x=880, not a copy of the 5120x1440
  live output: smaller screenshots, same behaviour.
- The suite owns its window rule and does not copy the live sway config, so a change to
  the live config cannot break or bend the tests.
- A `swaymsg` shim supplies the config text, so both focus modes run on one desktop.
- Release build, one thread, one shared desktop, one fresh world per test.
- `V12` first asserted "the failure is visible", not "the other calendars still sync":
  the second was a product gap. The later fix closed it, and `V12` now asserts the second.
- `T2` is skipped, not failed, when libfaketime is missing.

## Left to the builder

- Exact click coordinates and probe rectangles, read once from screenshots.
- Helper names and file layout under `tests/`.
- Whether `W8` can be produced reliably.
- A first spike of `T2` to confirm the app runs correctly under libfaketime (it fakes
  the monotonic clock too, which the repaint timer uses). If libfaketime is not
  installed when the suite is built, `T2` is written as a skipped stub with a note, and
  the midnight assumption moves to "cannot settle".
- The filler app, if alacritty is not installed.

## Expected cost

About 45 cases. Most take 1 to 3 s; `S15`, `T1`, `T2` and `V14` take 10 to 40 s each.
A full run should stay under 5 minutes.

## As built (2026-12-20)

50 headless cases in four crates (`tests/headless_window.rs`, `_sync.rs`, `_vdirsyncer.rs`,
`_clock.rs`) over `tests/headless/mod.rs`, plus one unit test for U1 and U2. A full
`scripts/test-headless` run takes about 2.6 minutes. Every case passes; none is red.

Where the build differs from the design above:

- **Four test crates, not one file**, so each group compiles alone.
- **The seat has a keyboard only while an input call is in flight.** agent-desktop's
  input devices belong to WayVNC, which has them only while a client is connected. The
  app reads the gap as losing focus. `hold_keyboard` keeps a client connected; the blur
  cases (W6, W8), S15 and T1 use it.
- **Pointer position matters to the pixel probes.** A pointer resting on a button raises
  a tooltip, and one over a list row changes its shade. Cases that hash the list or
  count CPU ticks park the pointer first.
- **T2 sets `LD_PRELOAD` and `FAKETIME` itself.** The `faketime` wrapper forks, so the
  window would belong to another pid.
- **V14 uses 10,000 server events**, not 2,000: with 2,000 the opening sync took 0.6 s.
- **V9 deletes one of two events.** vdirsyncer refuses to sync a calendar whose every
  event vanished on one side.
- **S20 is two cases** (an answer, and a 401).
- **The guard also checks folder paths**, not only storage types.
- **A detached popup has a 27 px title bar here**, because agent-desktop's sway config
  has `workspace_layout tabbed`.

What the suite settled about the assumptions:

- One failing calendar makes `vdirsyncer sync` exit 1 while the others still sync (V1).
- `sync` and `metasync` accept `pair/collection` and touch only that one (V2).
- Naming a collection the server lacks fails the whole run before anything syncs (V3),
  so a stale local folder plus a hidden calendar stopped every sync. Fixed afterwards:
  the app names only the collections in vdirsyncer's own list
  (`<status_path>/fastmail_cal.collections`), and falls back to the local folders only
  when that list cannot be read (V12). The stale folder itself stays, and stays listed.
- Two syncs at once are safe: each takes a lock on the status database (V4). A sync
  that waits longer than about 5 s for that lock fails with "table meta already exists"
  and the next one succeeds; seen in a one-off run with 40,000 events, not in the suite.
- A bug the suite found by being flaky: Enter was handled before the quick-add field
  took in the frame's characters, so an Enter in the same frame as the last character
  acted on the text without it. Fixed, and pinned by S21.
- Saying yes to `discover` creates local folders only (V5).
- The midnight wake-up fires and costs one CPU tick; the popup is otherwise idle (T1, T2).
- vdirsyncer's error text reaches the launcher's log, a quick add leaves no dead
  process, and a successful sync clears the red icon (S16, S7, S2).
