# Theme Modes (Light / Dark / Auto) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The picker manages a light pick, a dark pick and a Light / Dark / Auto switch; `themed` puts the right scheme into effect, switches at sunrise and sunset from weatherd, and tells the rest of the desktop through the XDG portal's settings and GNOME's `color-scheme`.

**Architecture:** `rustop-theme` gains a pure grouping of schemes into themes. `themed` gains a `choice` file (two scheme ids and a mode), a `choose` request, a sun module with one wall-clock timer, and a D-Bus thread that implements the portal's Settings backend for two keys. The apps are untouched: they still read one scheme id from the saved-choice file. `theme-panel` is rebuilt around the two picks.

**Tech Stack:** Rust 2024, egui/eframe 0.38, `libc` (timerfd), `serde_json`, `zbus` 5 (in `themed` only), xdg-desktop-portal 1.22, systemd user units.

**Spec:** `/home/matt/widgets/rustop/docs/superpowers/specs/2026-12-22-theme-modes-design.md`. It builds on `2026-12-22-theme-system-design.md` in the same folder (milestone 1, merged), whose rules still bind. Read both; the request table, the picker's behaviour and the portal's refusal rule live in the spec and are not repeated here.

## Global Constraints

- Work in a git worktree `/home/matt/widgets/rustop/.worktrees/theme-modes` on a new branch `theme-modes` cut from `main`. The main checkout is used by another session: never build, commit or switch branches there. Commit per task. Never push.
- The apps and `rustop-theme` gain no dependency. `themed` may add `zbus = "5"`; nothing else new.
- No polling. `themed`'s only timer is the one wall-clock timer armed in auto mode, plus the bounded start-up retry (30 s apart, at most five).
- `themed` must send `READY=1` whether or not the session bus, the portal or weatherd is there, and must not wait on any of them for more than the 2 s weatherd limit before it.
- A real `themed` is running on this machine as a systemd user service, with its socket at `/run/user/<uid>/themed.sock`, its state in `~/.local/state/rustop/` and, after this work is installed, its name on the session bus. Tests and manual runs must never touch any of them:
  - every test and manual run uses scratch `XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME` and `HOME` (set on the child with `Command::env`, never in-process);
  - anything that speaks D-Bus connects to a private bus started from `blueferry-panel/scripts/test-bus.conf` by explicit address, never through `DBUS_SESSION_BUS_ADDRESS` of the session and never the real session bus;
  - `gsettings set` is never run for real: the command goes through an injected runner, and tests inject a recorder;
  - never `systemctl` start, stop, restart or reload `themed`, `xdg-desktop-portal` or any unit; never write under `~/.config`, `~/.dotfiles` or `~/.local/share`.
- From `statusbar/AGENTS.md`, which applies unchanged (read it in full before any off-screen run): test anything that draws on the off-screen sway from `statusbar/scripts/headless`; never move the live cursor, click or type on the live session; export `XDG_STATE_HOME` and `XDG_CONFIG_HOME` to scratch directories before starting anything there; if `scripts/headless env` fails, stop; do not `pkill -f` a pattern containing `statusbar-headless`; use your own `STATUSBAR_HEADLESS_DIR` under `/run/user/$UID`.
- Stop only processes you started, by pid.
- Defaults: light `gruvbox-light-medium`, dark `gruvbox-dark-medium`, mode dark. Fallback sun times: 07:00 and 19:00 machine-local.

## Review Focus

1. The clock jumping (suspend overnight, NTP step, DST change) while `themed` sleeps in auto. Expected: on waking early or late it works out day or night again from the clock and the newest sun times, and re-arms; it never switches to the wrong one and never spins. (Task 4)
2. weatherd answering with unusable sun times: empty strings, sunset before sunrise (polar day or night), only one `daily` entry, a place in a far time zone. Expected: no panic; the fallback hours are used for that day. (Task 4)
3. The `choice` file hand-edited, half-written, empty, or naming schemes that were deleted. Expected: repaired to the defaults pick by pick, never a crash or a refusal to start. (Task 3)
4. A D-Bus client sending the backend unexpected arguments, or the bus name already owned by another process. Expected: a D-Bus error for the call, and for a taken name one log line and a `themed` that runs without the portal part. (Task 5)
5. A scheme that is a current pick disappearing while the picker is open (a user file deleted), or `themed` refusing a `choose`. Expected: the picker shows no check for the missing pick, does not panic, and resynchronises from `themed`'s next reply. (Task 6)

---

### Task 1: Prove the portal behaviour the design rests on

**Files:**
- Create: nothing in the repository. Findings go to the report file named in the dispatch; scratch programs go under the session scratchpad.

**Interfaces:**
- Produces: two verified facts for Tasks 5, 7 and 8: (a) the directory where xdg-desktop-portal 1.22 finds a per-user `.portal` file; (b) that with `org.freedesktop.impl.portal.Settings=rustop;gtk` a `Read` refused by the first backend is answered by the second, and `ReadAll` merges both.

- [ ] **Step 1: Build a private portal stack.** On a private bus (from `blueferry-panel/scripts/test-bus.conf`, explicit address), with scratch `XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `HOME`, `XDG_CURRENT_DESKTOP=sway`, and (for the gtk backend's display) the off-screen sway: start `/usr/lib/xdg-desktop-portal-gtk` and then `/usr/lib/xdg-desktop-portal` on that bus, both as children you record by pid. Confirm with `busctl --address=<private> call org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.Settings ReadOne ss org.freedesktop.appearance color-scheme` that the private portal answers.
- [ ] **Step 2: Add a stand-in backend.** A scratch program (Python with `dbus`/`gi` if installed, otherwise a small Rust binary with `zbus` built in the scratchpad) that owns `org.freedesktop.impl.portal.desktop.rustop` on the private bus and implements `org.freedesktop.impl.portal.Settings` at `/org/freedesktop/portal/desktop`: `Read` answers `org.freedesktop.appearance` `color-scheme` with `u 2` and `accent-color` with `(ddd)` `0.2 0.4 0.6` and returns a D-Bus error for anything else; `ReadAll` returns those two keys for a matching namespace list and an empty map otherwise; property `version` is `2`.
- [ ] **Step 3: Find where the `.portal` file must go.** Write `rustop.portal` (`[portal]`, `DBusName=org.freedesktop.impl.portal.desktop.rustop`, `Interfaces=org.freedesktop.impl.portal.Settings`) into `$XDG_DATA_HOME/xdg-desktop-portal/portals/` and a `sway-portals.conf` into `$XDG_CONFIG_HOME/xdg-desktop-portal/` that repeats `/usr/share/xdg-desktop-portal/sway-portals.conf` plus `org.freedesktop.impl.portal.Settings=rustop;gtk`. Restart only your private portal. Expected: `ReadOne … color-scheme` now returns `2`, `ReadOne … accent-color` returns the triple. If the per-user directory is not read, try `XDG_DESKTOP_PORTAL_DIR` on the private portal's command line and record which works.
- [ ] **Step 4: Prove the fall-through.** Through the private portal: `ReadOne org.gnome.desktop.interface font-name` still returns the gtk backend's value; `ReadOne org.freedesktop.appearance contrast` still returns a value; `ReadAll` with an empty list contains `org.gnome.desktop.interface` keys and both rustop keys. Then change the stand-in's value and emit `SettingChanged`; confirm with `busctl --address=<private> monitor` (or `dbus-monitor`) that the portal re-emits it on `org.freedesktop.portal.Settings`.
- [ ] **Step 5: Stop everything and report.** Stop each pid, the private bus and the off-screen sway; confirm with `pgrep` that nothing remains. Report the exact file locations and config text that worked, the commands and their outputs, and anything that differed from the spec. If the fall-through does not hold, report BLOCKED: the design must change before Task 5.

### Task 2: Themes in `rustop-theme`

**Files:**
- Create: `rustop-theme/src/theme.rs`
- Modify: `rustop-theme/src/lib.rs`

**Interfaces:**
- Consumes: `Scheme`, `Scheme::is_dark`, `schemes_in`, `user_dir`, `parse`, `BUILTIN`.
- Produces (re-exported at the crate root):

```rust
pub const DEFAULT_LIGHT_ID: &str = "gruvbox-light-medium";   // DEFAULT_ID stays the dark default
#[derive(Clone, Debug, PartialEq)]
pub struct Theme { pub name: String, pub light: Option<Scheme>, pub dark: Option<Scheme> }
pub fn group(schemes: Vec<Scheme>) -> Vec<Theme>;   // pure; sorted by name
pub fn themes_in(user: &Path) -> Vec<Theme>;        // group(schemes_in(user))
pub fn themes() -> Vec<Theme>;                      // themes_in(&user_dir())
```

- [ ] **Step 1: Write the failing tests** in `src/theme.rs`, building schemes with `parse` over `BUILTIN` or small literals (never `schemes()`):

```rust
#[test] fn builtins_give_eighteen_themes() { /* group(all 33): len 18; 15 with both; 3 dark-only named exactly "Gruvbox dark, pale", "Tomorrow Night Eighties", "Twilight"; none light-only */ }
#[test] fn pairs_and_names() { /* "Gruvbox, medium": light gruvbox-light-medium, dark gruvbox-dark-medium; "Atelier Cave": atelier-cave-light / atelier-cave; "Solarized": solarized-light / solarized-dark; "Tomorrow": tomorrow / tomorrow-night */ }
#[test] fn sorted_by_name() { /* names are in ascending order, compared case-insensitively */ }
#[test] fn same_kind_does_not_pair() { /* two dark schemes "x-dark" and "x-night": two dark-only themes with their own names */ }
#[test] fn three_do_not_pair() { /* "y", "y-light", "y-dark": three single themes */ }
#[test] fn user_pair() { /* literals "mine-light" (light colours) and "mine-dark": one theme, name from the dark one's display name without the mode word */ }
#[test] fn a_name_that_is_only_the_mode_word_keeps_something() { /* a pair whose dark display name is "Dark": the theme name is not empty (falls back to the key) */ }
```

- [ ] **Step 2: Run them.** `cd rustop-theme && cargo test theme` — expect a compile failure.
- [ ] **Step 3: Implement** per the spec's "Themes from scheme files": key = id split on `-` with the tokens `light`, `dark`, `night` dropped; pair only exactly one light plus one dark; name = the dark scheme's display name with the whole words dark/light/night removed (case-insensitive), spaces collapsed, a space before a comma removed, trimmed, falling back to the key when that leaves nothing.
- [ ] **Step 4: Run them.** `cargo test` passes; `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit.** `git add rustop-theme && git commit -m "feat(rustop-theme): group schemes into themes"`

### Task 3: The choice, `choose`, and the scheme in effect

**Files:**
- Create: `themed/src/choice.rs`
- Modify: `themed/src/lib.rs`, `themed/src/proto.rs`, `themed/src/daemon.rs`, `themed/src/main.rs`, `themed/tests/daemon.rs`

**Interfaces:**
- Consumes: `rustop_theme::{Scheme, group, schemes_in, read_id, write_id, DEFAULT_ID, DEFAULT_LIGHT_ID}`.
- Produces:

```rust
// themed::choice
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Mode { Light, Dark, Auto }
impl Mode { pub fn as_str(self) -> &'static str; pub fn parse(s: &str) -> Option<Mode>; }
#[derive(Clone, Debug, PartialEq)] pub struct Choice { pub light: String, pub dark: String, pub mode: Mode }
pub fn choice_file(saved: &Path) -> PathBuf;                         // the file "choice" beside the saved-choice file
pub fn load(choice: &Path, saved: &Path, all: &[Scheme]) -> Choice;   // read, migrate from the saved scheme, repair; never fails
pub fn save(choice: &Path, c: &Choice) -> io::Result<()>;            // atomic, like write_id
pub fn changed(c: &Choice, light: Option<&str>, dark: Option<&str>, mode: Option<&str>, all: &[Scheme]) -> Result<Choice, String>;
pub fn from_scheme(c: &Choice, id: &str, all: &[Scheme]) -> Result<Choice, String>;   // the `set` request
pub fn effective<'a>(c: &'a Choice, day: bool) -> &'a str;           // the scheme id in effect
// themed::proto
pub enum Request { Get, Set(String), Choose { light: Option<String>, dark: Option<String>, mode: Option<String> }, List }
pub struct State { pub light_id: String, pub dark_id: String, pub mode: String, pub day: Option<bool>, pub id: String, pub name: String, pub dark: bool }
pub enum Reply { Current(State), Schemes(Vec<Info>), Error(String) }
// themed::daemon
pub fn day_by_clock(now_local_secs_of_day: u32) -> bool;             // 07:00 <= t < 19:00; replaced by Task 4's sun module at the call site
```

  Error texts: `no scheme "<id>"`; `"<scheme name>" is a dark scheme`; `"<scheme name>" is a light scheme`; `bad request: <detail>`.

- [ ] **Step 1: Write the failing tests.** In `choice.rs`, pure, with schemes from `parse` over `BUILTIN`:

```rust
#[test] fn effective_by_mode() { /* light gruvbox-light-medium, dark twilight: Light -> the light id; Dark -> "twilight"; Auto day -> light, night -> "twilight" */ }
#[test] fn migrates_a_paired_scheme() { /* no choice file, saved "atelier-cave": light "atelier-cave-light", dark "atelier-cave", Mode::Dark */ }
#[test] fn migrates_a_single_scheme() { /* saved "twilight": dark "twilight", light DEFAULT_LIGHT_ID, Mode::Dark */ }
#[test] fn migrates_nothing_saved() { /* no files: defaults, Mode::Dark */ }
#[test] fn repairs_pick_by_pick() { /* choice file naming light "gone", dark "solarized-dark", mode "auto": light becomes the default, dark and mode stay; a dark scheme stored as the light pick is replaced; mode "sideways" becomes Dark */ }
#[test] fn garbage_file_is_repaired() { /* empty file, "{", 10 kB of 0xff: defaults or migration, no panic */ }
#[test] fn save_then_load_round_trips() { /* and leaves no temp file */ }
#[test] fn changed_validates() { /* light Some("twilight") -> Err "\"Twilight\" is a dark scheme"; dark Some("nope") -> Err "no scheme \"nope\""; mode Some("dim") -> Err starting "bad request"; one good key and one bad key -> Err and the input choice is untouched; all three good -> the new choice */ }
#[test] fn from_scheme_keeps_the_other_pick() { /* choice light A, dark B, auto; from_scheme("solarized-light") -> light "solarized-light", dark B, Mode::Light */ }
```

  In `tests/daemon.rs` (spawned binary, scratch environment as the existing tests do) and beside the existing socket tests:

```rust
#[test] fn get_reports_picks_and_mode() { /* fresh state: light_id "gruvbox-light-medium", dark_id "gruvbox-dark-medium", mode "dark", day null, id "gruvbox-dark-medium", dark true */ }
#[test] fn choose_each_key_and_all() { /* {"choose":{"mode":"light"}} -> id "gruvbox-light-medium", dark false, saved file reads it; {"choose":{"dark":"twilight"}} while light -> id unchanged; {"choose":{"light":"solarized-light","dark":"twilight","mode":"dark"}} -> id "twilight" */ }
#[test] fn refused_choose_changes_nothing() { /* {"choose":{"light":"twilight","mode":"light"}} -> ok false; get equals the state before; saved file bytes and mtime unchanged */ }
#[test] fn every_accepted_request_rewrites_the_saved_file() { /* choose the pick that is not in effect: the saved file's content is the same and its mtime (or inode) changed */ }
#[test] fn set_still_means_one_scheme() { /* {"set":"atelier-cave"} from any state -> id "atelier-cave", mode "dark", dark_id "atelier-cave", light pick unchanged */ }
#[test] fn choice_survives_a_restart() { /* choose, kill, start again with the same scratch state: get reports the same picks and mode */ }
```

- [ ] **Step 2: Run them.** `cd themed && cargo test` — expect compile failures.
- [ ] **Step 3: Implement.** `load` reads the choice file (the shape is yours; keep it line-based or JSON), repairs each field against `all`, and when the file is absent derives the choice from the saved scheme as the spec's "First start after milestone 1" says. The daemon keeps the choice behind the existing write lock; `handle` for `Get`, `Set`, `Choose` builds the new choice, saves it, writes `effective(..)` to the saved-choice file on every accepted request, and replies with `State`. Auto uses `day_by_clock` with the machine's local time for now, and `day` is `Some` only in auto. `ensure_valid` at start goes through `load` and writes both files. Keep `List`, the size limit, timeouts, the stale-socket handling and `READY=1` order exactly as they are.
- [ ] **Step 4: Run them.** `cargo test` passes five times in a row; clippy and `cargo fmt --check` clean.
- [ ] **Step 5: Commit.** `git commit -am "feat(themed): a light pick, a dark pick and a mode"` (add `choice.rs` by name).

### Task 4: Auto from weatherd

**Files:**
- Create: `themed/src/sun.rs`
- Modify: `themed/src/lib.rs`, `themed/src/daemon.rs`, `themed/src/main.rs`, `themed/tests/daemon.rs`

**Interfaces:**
- Consumes: Task 3's `Choice`, `effective`, the daemon's state and its "put into effect" path.
- Produces:

```rust
// themed::sun — everything but `ask` and `Timer` is pure
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Day { pub rise: i64, pub set: i64 }   // unix seconds
pub fn from_weatherd(reply: &str, now: i64) -> Option<(Day, Day)>;   // the place's today and tomorrow; None when unusable
pub fn by_clock(now: i64, utc_offset_secs: i32) -> (Day, Day);       // 07:00 and 19:00 machine-local, today and tomorrow
pub fn is_day(now: i64, today: Day) -> bool;                         // rise <= now < set
pub fn next_change(now: i64, today: Day, tomorrow: Day) -> i64;      // the first rise or set after now
pub fn ask(sock: &Path, timeout: Duration) -> io::Result<String>;    // one {"get":"watched"} line to weatherd
pub struct Timer;                                                    // timerfd, CLOCK_REALTIME, absolute, cancel-on-set
impl Timer { pub fn new() -> io::Result<Timer>; pub fn arm(&self, at: i64) -> io::Result<()>; pub fn disarm(&self) -> io::Result<()>; pub fn wait(&self) -> Woke; }
pub enum Woke { Fired, ClockChanged }
```

- [ ] **Step 1: Write the failing tests** in `sun.rs`, pure, with literal weatherd replies modelled on `weather/API.md` and `weather/tests/fixtures`:

```rust
#[test] fn reads_today_and_tomorrow() { /* utc_offset_seconds -28800, daily[1] sunrise "2026-12-22T07:54" sunset "2026-12-22T16:20", daily[2] the next day: rise and set as unix seconds, checked against hand-computed values */ }
#[test] fn day_and_night_and_next() { /* one minute before rise: night, next = rise; between: day, next = set; after set: night, next = tomorrow's rise */ }
#[test] fn picks_today_by_date_not_by_index() { /* a reply fetched yesterday, so "today" is daily[2]: still right; now past the last daily entry: None */ }
#[test] fn far_time_zone() { /* place offset +46800 while now is given in unix seconds: day/night is by the place's sun */ }
#[test] fn unusable_replies_are_none() { /* {"ok":false,"error":"no place set"}; error starting "restoring"; empty sunrise or sunset; sunset before sunrise; one daily entry; not JSON */ }
#[test] fn clock_fallback() { /* by_clock at 06:59, 07:00, 18:59, 19:00 local with offsets -28800 and +3600; next_change across midnight */ }
#[test] fn late_wake_is_recomputed() { /* woken four hours after the armed time (a suspend): is_day(now) and next_change(now) are right for now, not for the armed time */ }
```

  And against a fake weatherd socket in a temp directory: `ask` returns the line; a missing socket is an error at once; a server that accepts and never answers is an error after the timeout (test with 200 ms).

  In `tests/daemon.rs`, with a fake weatherd socket in the child's scratch `XDG_RUNTIME_DIR` whose sunset is three seconds away:

```rust
#[test] fn auto_switches_at_sunset() { /* choose mode auto: get reports day true and the light pick; within 6 s the saved file holds the dark pick and get reports day false */ }
#[test] fn auto_without_weatherd_uses_the_clock() { /* no weatherd socket: READY=1 still arrives within 3 s; choose mode auto: day equals 07:00 <= local time < 19:00 */ }
#[test] fn no_timer_outside_auto() { /* mode dark: the process's thread CPU time does not advance over 3 s and nothing is written */ }
```

- [ ] **Step 2: Run them.** `cargo test sun` — expect compile failures.
- [ ] **Step 3: Implement.** One scheduler thread owns the `Timer` and a channel on which the request path reports "the choice changed". It keeps the newest sun times; on start, on `Fired`, on `ClockChanged` and on a change to or from auto it asks weatherd (2 s), falls back to `by_clock`, puts the effective scheme into effect through the same path requests use, and arms the next change, or disarms outside auto. After a failed ask at start it asks again every 30 s, at most five times, then only at each change. `get`'s `day` comes from the scheduler's latest answer. Readiness: the first evaluation happens before `READY=1`, bounded by the 2 s limit; the socket is already bound by then, as today.
- [ ] **Step 4: Run them.** `cargo test` passes five times in a row; clippy and fmt clean. Hand check with scratch directories: start it in auto with no weatherd, confirm `ps -o time=` does not move over 10 s, kill it.
- [ ] **Step 5: Commit.** `git commit -am "feat(themed): auto from weatherd's sunrise and sunset"` (add `sun.rs` by name).

### Task 5: The portal's settings backend and GNOME's setting

**Files:**
- Create: `themed/src/desktop.rs`, `themed/portal/rustop.portal`, `themed/portal/sway-portals.conf`, `themed/tests/portal.rs`
- Modify: `themed/Cargo.toml`, `themed/Cargo.lock`, `themed/src/lib.rs`, `themed/src/daemon.rs`, `themed/src/main.rs`

**Interfaces:**
- Consumes: the "put into effect" path from Tasks 3 and 4; `rustop_theme::Palette::from_scheme` for the accent; Task 1's findings (where the `.portal` file goes, the working config text).
- Produces:

```rust
// themed::desktop
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Appearance { pub dark: bool, pub accent: [f64; 3] }   // accent channels 0.0..=1.0
pub fn appearance(scheme: &Scheme) -> Appearance;
pub fn gsettings_args(dark: bool) -> [&'static str; 5];      // ["gsettings","set","org.gnome.desktop.interface","color-scheme","prefer-dark"|"prefer-light"]
pub type Runner = Box<dyn Fn(&[&str]) -> io::Result<()> + Send>;
pub struct Desktop;                                           // owns the D-Bus thread and the runner
impl Desktop { pub fn start(bus: Option<String>, run: Runner) -> Desktop; pub fn publish(&self, a: Appearance); }
// bus: None -> the session bus from the environment; Some(address) -> that bus (tests). No bus or a taken name: one log line, and publish only runs the runner.
```

  D-Bus surface, exactly: name `org.freedesktop.impl.portal.desktop.rustop`, path `/org/freedesktop/portal/desktop`, interface `org.freedesktop.impl.portal.Settings`, property `version` = `2` (`u`), methods `Read(ss) -> v` and `ReadAll(as) -> a{sa{sv}}`, signal `SettingChanged(ssv)`; namespace `org.freedesktop.appearance`, keys `color-scheme` (`u`, 1 dark, 2 light) and `accent-color` (`(ddd)`).

- [ ] **Step 1: Write the failing tests.** Unit tests in `desktop.rs`: `appearance` for `gruvbox-dark-medium` (dark true, accent equal to its palette's `accent` channels divided by 255) and for `solarized-light` (dark false); `gsettings_args(true)` and `(false)` exactly; the namespace matcher (`[]`, `[""]`, `["org.freedesktop.appearance"]`, `["org.freedesktop.*"]` match; `["org.gnome.desktop.interface"]`, `["org.freedesktop.appearanc"]` do not).

  In `tests/portal.rs`, each test starting its own `dbus-daemon --config-file=<repo>/blueferry-panel/scripts/test-bus.conf --print-address --nofork` child and passing the address explicitly (`Desktop::start(Some(addr), recorder)`), with a second plain `zbus` connection to that bus as the client:

```rust
#[test] fn read_serves_two_keys_and_refuses_the_rest() { /* after publish(dark, accent a): Read(appearance, color-scheme) == 1u32; Read(appearance, accent-color) == (a0,a1,a2); Read(appearance, "contrast") is an error; Read("org.gnome.desktop.interface","font-name") is an error */ }
#[test] fn read_all_matches_patterns() { /* [] and ["org.freedesktop.*"] contain both keys; ["org.gnome.desktop.interface"] is an empty map */ }
#[test] fn setting_changed_only_for_what_changed() { /* publish dark->light with a new accent: two signals; publish the same again: none; publish light with another accent: one signal, accent-color */ }
#[test] fn runner_is_called_on_a_light_dark_change_only() { /* recorder sees gsettings_args(false) once for dark->light, nothing for a same-kind accent change; a runner returning Err does not stop the portal value changing */ }
#[test] fn a_taken_name_does_not_stop_publish() { /* own the name first from the test; Desktop::start then publish: no panic, the runner is still called */ }
#[test] fn no_bus_at_all() { /* Desktop::start(Some("unix:path=/nonexistent/bus"), recorder): returns at once, publish calls the runner */ }
#[test] fn bad_arguments_get_an_error() { /* a raw call of Read with signature (s) or (su): a D-Bus error reply, and a following correct Read still works */ }
```

  And in `tests/daemon.rs`: `ready_without_a_bus` — the child gets `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent` and no weatherd; `READY=1` arrives within 3 s and `get` answers.

- [ ] **Step 2: Run them.** `cargo test` — expect compile failures.
- [ ] **Step 3: Implement.** `zbus` with the smallest feature set that gives a blocking server on one thread (compare `notifications/Cargo.toml` and `statusbar/Cargo.toml`; say in the report what it adds to the lock file and to the binary's size). `Desktop::start` must return at once: connecting and requesting the name happen on the D-Bus thread. `publish` hands the new value to that thread and, when `dark` changed since the last publish (and on the first one), runs the runner with `gsettings_args`. In `main`, start it after `READY=1` with the real runner (`std::process::Command`, output discarded, a failure logged once), and publish from the same place the saved-choice file is written. `portal/rustop.portal` and `portal/sway-portals.conf` hold exactly the text Task 1 proved.
- [ ] **Step 4: Run them.** `cargo test` passes five times in a row; clippy and fmt clean; the idle check from Task 4 again, now with a private bus address in the child's environment.
- [ ] **Step 5: Commit.** `git add themed && git commit -m "feat(themed): serve the portal's appearance settings; keep GNOME's in step"`

### Task 6: The picker

**Files:**
- Modify: `theme-panel/src/model.rs`, `theme-panel/src/ui.rs`, `theme-panel/Cargo.lock`
- Read first: the current `theme-panel/src/*.rs` (it has gained dock and close buttons from `rustop_theme::window_buttons` since milestone 1) and the spec's section "The picker".

**Interfaces:**
- Consumes: `rustop_theme::{themes, Theme, Palette, init, cur}`; `themed::proto::{request, Request, Reply, State}` from Task 3.
- Produces, in `theme-panel/src/model.rs`:

```rust
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Kind { Both, LightOnly, DarkOnly }
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Check { None, Half, Full }
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Part { Row, Light, Dark }        // what was clicked or keyed
pub struct Row { pub name: String, pub kind: Kind, pub light: Option<String>, pub dark: Option<String>, pub light_strip: Option<[Color32; 9]>, pub dark_strip: Option<[Color32; 9]> }
#[derive(Clone, Debug, PartialEq)] pub struct Want { pub light: String, pub dark: String, pub mode: Mode }   // one `choose`
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Mode { Light, Dark, Auto }
pub struct Model { /* rows in display order, the highlight, the current Want, the Want found at open, escaped */ }
impl Model {
    pub fn new(themes: Vec<Theme>, now: Want) -> Model;
    pub fn groups(&self) -> Vec<(&'static str, std::ops::Range<usize>)>;   // ("Themes"|"Light"|"Dark", rows), empty groups left out
    pub fn check(&self, row: usize) -> Check;
    pub fn picked(&self, row: usize, part: Part) -> bool;                  // is this strip a current pick
    pub fn step(&mut self, delta: isize);                                  // moves the highlight only
    pub fn apply(&mut self, row: usize, part: Part) -> Option<Want>;       // None when nothing changes or the row has no such part
    pub fn switch(&mut self, delta: isize) -> Option<Want>;                // Left / Right
    pub fn escape(&mut self) -> Option<Want>;                              // the Want found at open, if different; final
    pub fn sync(&mut self, now: Want);                                     // from themed's reply
}
```

- [ ] **Step 1: Write the failing tests** in `model.rs` (themes from `rustop_theme::group` over `parse`d built-ins plus one literal light-only scheme):

```rust
#[test] fn three_groups_in_order_and_empty_ones_hidden() { /* built-ins only: [("Themes", 0..15), ("Dark", 15..18)]; with the light-only literal: Themes, Light, Dark; each group sorted by name */ }
#[test] fn matts_sequence() { /* start: Solarized whole -> Solarized Full. apply(light-only, Row) -> Solarized Half, light-only Full. apply(Twilight, Row) -> Solarized None, light-only Full, Twilight Full. apply(Solarized, Row) -> Solarized Full, the other two None. Each apply returns the Want with exactly the picks described. */ }
#[test] fn halves_of_two_both_themes() { /* apply(Solarized, Part::Light) then apply(Gruvbox medium, Part::Dark): both Half; picked(Solarized, Light) and picked(Gruvbox, Dark) true, the other two strips false; Want is solarized-light + gruvbox-dark-medium */ }
#[test] fn a_part_the_row_lacks_does_nothing() { /* apply(Twilight, Part::Light) == None and nothing changes; apply(light-only, Part::Dark) likewise */ }
#[test] fn applying_what_is_already_picked_still_sends() { /* apply(Solarized, Row) when Solarized is already whole: Some(same Want) — the re-apply path */ }
#[test] fn step_only_moves_the_highlight() { /* step over every row: no Want, the picks unchanged; clamps at both ends */ }
#[test] fn switch_moves_and_clamps() { /* Dark -Right-> Auto; Auto -Right-> None (no change); Light -Left-> None */ }
#[test] fn escape_restores_everything_once() { /* change a pick and the mode, escape -> Some(the Want at open); afterwards apply, switch and sync change nothing and return None; escape with nothing changed -> None */ }
#[test] fn a_pick_that_is_not_in_the_list() { /* Want naming "gone-light": no row is checked for the light pick, check() and picked() do not panic, apply still works */ }
```

- [ ] **Step 2: Run them.** `cd theme-panel && cargo test` — expect compile failures.
- [ ] **Step 3: Implement the model, then the view.** The switch is a three-segment control above the list, always enabled, showing the mode. Rows per the spec: a check mark (empty, half, full), the name, then the strips in two fixed columns (light, dark) so single-mode rows line up under the right column; the strip that is a current pick has an outline in `accent`; the highlight is the row's `surface` fill. A click on a strip is `Part::Light` or `Part::Dark`; a click elsewhere on the row is `Part::Row`. Keys: Up/Down `step`; Space `apply(highlight, Row)`; `L` and `D` the halves; Left/Right `switch`; Enter closes; Escape `escape` then closes. Every `Some(Want)` becomes one `Request::Choose` with all three keys through the existing worker. `sync` runs when the saved-choice file changes and when a reply arrives, from a `Request::Get`. A refused `choose` (`Reply::Error`) is printed to stderr and followed by a `Get`. Offline behaviour, close-on-blur, the dock and close buttons and zero idle CPU stay as they are. Text and marks drawn on a `surface` or `raised` fill go through `t.on(fill, colour)`. Each row's accessible label is the theme name with its state ("Solarized, light half picked"); each strip is reachable by `L`/`D`, so nothing is mouse-only.
- [ ] **Step 4: Verify.** `cargo test`, clippy and fmt clean. On the off-screen sway (own `STATUSBAR_HEADLESS_DIR`, scratch state and config, `themed` from the worktree started inside the headless environment with no session bus address so it runs without the portal part): capture the picker with the switch on each position; after `Space` on a both-theme; after a click on one strip of another both-theme (two half checks, two outlines); after Escape (the state file and `get` back to the start). Read each capture. Measure the picker's width and say what it now needs. Stop what you started.
- [ ] **Step 5: Commit.** `git commit -am "feat(theme-panel): light and dark picks with a Light / Dark / Auto switch"`

### Task 7: End to end on the off-screen sway

**Files:** whatever the run shows needs fixing, in `themed/` or `theme-panel/`.

- [ ] **Step 1: The whole chain, privately.** Off-screen sway; a private bus; Task 1's private portal stack (`xdg-desktop-portal-gtk`, `xdg-desktop-portal`) with `themed/portal/rustop.portal` and `themed/portal/sway-portals.conf` placed in the scratch data and config directories exactly where Task 1 found they must go; a fake weatherd socket in the headless `XDG_RUNTIME_DIR` whose sunset is 20 seconds away; `themed` from the worktree with that private bus address; the bar from the worktree; one popup; the picker. For `gsettings`, put a stub named `gsettings` first on `themed`'s `PATH` that appends its arguments to a file.
- [ ] **Step 2: Watch one auto switch.** Set mode auto through the picker (Right to Auto). Before sunset: `busctl --address=<private> call org.freedesktop.portal.Desktop … Settings ReadOne ss org.freedesktop.appearance color-scheme` returns `2`, the bar and popup are in the light pick. After the fake sunset, with no input: `ReadOne` returns `1`, `accent-color` equals the dark pick's accent, a `busctl monitor` started beforehand shows the portal's `SettingChanged`, the bar, popup and picker have repainted in the dark pick (captures), and the `gsettings` stub's file ends with `set org.gnome.desktop.interface color-scheme prefer-dark`. `ReadOne org.gnome.desktop.interface font-name` still answers.
- [ ] **Step 3: Fix what it shows,** test first where a rule is testable, and repeat the affected part. Whole-repo check from the worktree root with scratch `XDG_STATE_HOME`/`XDG_CONFIG_HOME`: `make -k build` and `make -k test` exit 0.
- [ ] **Step 4: Stop everything** by pid, `scripts/headless stop`, confirm with `pgrep`. Commit fixes per project: `fix(<project>): <what>`.

### Task 8: Documentation

**Files:**
- Modify: `README.md`, `themed/API.md`, `themed/README.md`, `theme-panel/README.md`
- Replace: `theme-panel/docs/screenshots/theme-panel.png`

- [ ] **Step 1: Screenshot.** The picker alone on the off-screen sway (nothing else in the capture: no bar, no other window), under the defaults, with a mixed pick showing a full, a half and an empty check. Look at it: no personal data.
- [ ] **Step 2: `themed/API.md`.** The reply keys of `get`; `choose`; what `set` now does to the picks; the errors; the `choice` file (read-only, like the saved-choice file); auto (weatherd, the fallback hours, the retry, the one timer); the D-Bus name, interface and two keys it serves and that it refuses everything else; that it runs without the portal part when there is no bus. Check every statement against the code.
- [ ] **Step 3: READMEs.** Root README: the Themes section (two picks and a mode; auto; what other apps see and which need the portal steps), the picker's and `themed`'s sections, the picker's window rule if its width changed, and in Install the portal steps exactly as Task 1 proved them: where `themed/portal/rustop.portal` goes, the `sway-portals.conf` to put in `~/.config/xdg-desktop-portal/` (through the dotfiles), and the one `systemctl --user restart xdg-desktop-portal`. Document the commands; run none of them. Per-project READMEs to match.
- [ ] **Step 4: Verify.** Every added link and image path resolves (`test -e`); the catppuccin/mocha grep from milestone 1 still prints nothing; re-read each changed document from the top for contradictions.
- [ ] **Step 5: Commit.** `git commit -am "docs: light, dark and auto; the portal settings"` (add the screenshot by name).
