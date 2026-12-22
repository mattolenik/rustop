# Brightness Panel Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A `brightness-panel` popup behind the statusbar's brightness item: backlight slider, sunsetr night light (Auto / On / Off, Warmth), and an "off while an app is fullscreen" toggle that the statusbar enforces.

**Architecture:** The panel is a thin remote. One worker thread runs `ddcutil` and the `sunsetr` CLI; a reader thread follows sunsetr's event socket. The statusbar gains a click on its brightness item, a re-read rule, and a small night-light worker that switches sunsetr's preset when a fullscreen window appears or goes. Panel and bar share two flag files.

**Tech Stack:** Rust 2024, eframe 0.38 (glow), `libc`, `serde_json`; sunsetr 0.12.8 (cargo-installed), `ddcutil`; sway IPC in the statusbar.

**Spec:** `/home/matt/widgets/brightness-panel/docs/superpowers/specs/2026-12-20-brightness-panel-design.md`

## Global Constraints

- Repos: tasks 1–5 in `~/widgets/brightness-panel`, tasks 6–8 in `~/widgets/statusbar`, task 9 in `~/.dotfiles` plus installs. Commit in each repo as its task ends; **never commit `~/.dotfiles`** (Matt has uncommitted edits there: change only the lines named, never stash/checkout/restore).
- `~/widgets/statusbar` has an untracked `docs/superpowers/plans/2026-12-20-audit-fixes.md`. Before task 6 run `git status --short` there: if any tracked file is modified, stop and tell Matt (another session may be mid-change).
- App id `me.olenik.brightness-panel`, window title `Brightness Panel`, binary and lock name `brightness-panel`.
- Dependencies of the panel: `libc`, `serde_json`, `eframe = { version = "0.38", default-features = false, features = ["glow", "accesskit", "wayland", "default_fonts"] }`. Nothing else. The statusbar gains no dependency.
- `ddcutil` and `sunsetr` are found through `PATH`; state, config and runtime paths through `XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR` (defaults `~/.local/state`, `~/.config`, `/tmp`). Tests and headless runs depend on this.
- sunsetr rules, everywhere: every `set` passes `-t`; never run `preset X` when X is already active; kill any `sunsetr` call after 5 s; make no `sunsetr` call unless `$XDG_RUNTIME_DIR/sunsetr-events.sock` accepts a connection. Preset names: `default`, `warm`, `day`.
- `ddcutil` calls are killed after 10 s.
- Never block the UI thread; idle at ~0 % CPU (no `request_repaint_after`); cursor blink off; `raw_input_hook` caps `max_texture_side` at 2048.
- Live session: tinting the screen for a few seconds through the sunsetr CLI is allowed. Clicking, moving the cursor or shifting focus on the live session is not. Anything that clicks runs on `~/widgets/statusbar/scripts/headless` (read `~/widgets/statusbar/AGENTS.md` first), with stub `ddcutil`/`sunsetr` first on `PATH` and `XDG_STATE_HOME`/`XDG_CONFIG_HOME` pointed at a temp dir, because the headless sway shares `$HOME` and the real monitor.
- Every task ends with `cargo test` and `cargo clippy --all-targets` warning-free in its repo.
- Shortcuts get a `// shortcut: <limit>, <when to upgrade>` comment.

## Review Focus

1. **sunsetr exits while the panel is open** (socket EOF): the night-light section must flip to "sunsetr is not running" with controls disabled, no busy loop, no hang. → test in task 4 (`follow_reports_state_then_loss`).
2. **`ddcutil` hangs** (monitor asleep or bus stuck): the UI stays responsive and the error line appears within the 10 s limit. → test in task 1 (`run_kills_at_the_limit`).
3. **Events the panel does not expect**: an unknown preset (Matt adds `gaming`), an unknown period, missing `next_period`/`target_temp`, a non-`state_applied` event, a truncated line. No panic; no mode button lit for an unknown preset. → tests in task 2 (`parse_event_*`, `status_line_*`).
4. **Hand-edited config**: `night_temp` missing, outside 2500–6000, or with a trailing comment; coordinates missing. The slider shows a clamped value and writes nothing until moved; no location `set` is issued. → tests in task 2 (`toml_number_*`, `clamp_warmth_*`) and task 4 (`location_argv_*`).
5. **Fullscreen flapping and a bad `paused` file**: enter/leave/enter within a second acts once on the final state; an empty or garbage `paused` never reaches `sunsetr preset`. → tests in task 8 (`latest_wins`, `restore_rejects_garbage`).

---

## File Structure

`~/widgets/brightness-panel/`

| File | Responsibility |
|---|---|
| `Cargo.toml`, `src/main.rs`, `src/lib.rs` | package, lock + window options, module list |
| `src/lock.rs`, `src/theme.rs` | from `~/.claude/skills/sway-widget/assets/` (theme: drop unused colours) |
| `src/sway_focus.rs` | copied unchanged from `~/widgets/volume-panel/src/sway_focus.rs` |
| `src/run.rs` | run a command with a time limit |
| `src/ddc.rs` | VCP parsing, percent ↔ raw, read/write the backlight |
| `src/sunsetr.rs` | pure: event parsing, mode, status text, config/place parsing, paths |
| `src/pause.rs` | the two flag files and the restore decision |
| `src/worker.rs` | command thread + event-socket reader |
| `src/ui.rs` | the window |
| `scripts/brightness-panel-toggle` | from `assets/toggle-popup.sh` |
| `assets/sunsetr/…` | sunsetr config and the `warm`/`day` presets |
| `dev/stubs/ddcutil`, `dev/stubs/sunsetr`, `examples/fake_sunsetr.rs` | off-screen stand-ins |

`~/widgets/statusbar/`: modify `src/sway/tree.rs`, `src/sway/ipc.rs`, `src/model.rs`, `src/brightness.rs`, `src/workers.rs`, `src/actions.rs`, `src/ui.rs`, `src/main.rs`, `README.md`; create `src/nightlight.rs`.

---

### Task 1: Repo scaffold, sunsetr on the machine, `run` and `ddc`

**Files:**
- Create: `Cargo.toml`, `src/main.rs`, `src/lib.rs`, `src/lock.rs`, `src/theme.rs`, `src/run.rs`, `src/ddc.rs`, `assets/sunsetr/sunsetr.toml`, `assets/sunsetr/presets/warm/sunsetr.toml`, `assets/sunsetr/presets/day/sunsetr.toml`

**Interfaces:**
- Produces:
  - `run::run(argv: &[&str], limit: Duration) -> Result<String, String>`: stdout on success; `Err` is `"timed out"` or the last non-empty line of stderr (else stdout) with ANSI escapes removed.
  - `ddc::parse_vcp(&str) -> Option<(u32, u32)>`, `ddc::percent(cur: u32, max: u32) -> u32`, `ddc::raw_for(pct: u32, max: u32) -> u32`
  - `ddc::read() -> Result<(u32, u32), String>` (`ddcutil getvcp 10 --brief`), `ddc::write(raw: u32) -> Result<(), String>` (`ddcutil setvcp 10 <raw>`), both with a 10 s limit.

- [ ] **Step 1: Scaffold.** `Cargo.toml` with the dependencies from Global Constraints and `[profile.release] strip = true`. `src/lock.rs` and `src/theme.rs` from the skill assets. `src/main.rs` modelled on `~/widgets/volume-panel/src/main.rs` (lock `brightness-panel.lock`, title `Brightness Panel`); until task 5 it may open an empty window. `src/lib.rs` lists the modules as they appear.

- [ ] **Step 2: Write the sunsetr assets.** `assets/sunsetr/sunsetr.toml`:

```toml
backend = "wayland"
transition_mode = "geo"
smoothing = true
startup_duration = 0.5
shutdown_duration = 0.5
adaptive_interval = 1
night_temp = 3300
day_temp = 6500
night_gamma = 100
day_gamma = 100
update_interval = "auto"
static_temp = 6500
static_gamma = 100
sunset = "19:00:00"
sunrise = "06:00:00"
transition_duration = 45
latitude = 47.6038321
longitude = -122.330062
```

`presets/warm/sunsetr.toml`: `transition_mode = "static"`, `static_temp = 3300`, `static_gamma = 100`. `presets/day/sunsetr.toml`: the same with `static_temp = 6500`.

- [ ] **Step 3: Install sunsetr and its config.**

```bash
cargo install sunsetr --locked --root ~/.local
mkdir -p ~/.config/sunsetr && cp -rn assets/sunsetr/. ~/.config/sunsetr/
~/.local/bin/sunsetr --version
```
Expected: version 0.12.x; `~/.config/sunsetr` is a real directory holding the three files.

- [ ] **Step 4: Prove the design on the live screen (tints it for a few seconds).** Pick the working `SWAYSOCK` first (skill note). Start with `swaymsg exec /home/matt/.local/bin/sunsetr`, then, 3 s apart: `sunsetr status --json`; `sunsetr preset warm`; `sunsetr set -t warm static_temp=4500`; `sunsetr status --json`; `sunsetr preset day`; `sunsetr preset default`; `sunsetr preset active`; `sunsetr stop`.
Expected: after `preset warm` status shows `"active_preset":"warm"`, `current_temp` near 3300; after the `set`, `current_temp` reaches 4500 without a restart (the watcher sees `presets/`); `preset active` prints `default`; after `stop`, `pgrep -x sunsetr` is empty. Restore `static_temp = 3300` in the warm preset. Note the exact stdout of `preset active` and of one failing call (`sunsetr preset nosuch`) for tasks 4 and 8. If a partial preset fails to load, write full configs into both presets and say so in the commit.

- [ ] **Step 5: Write the failing tests** in `src/run.rs` and `src/ddc.rs`:

```rust
// run.rs
#[test] fn run_returns_stdout() { assert_eq!(run(&["printf", "hi"], Duration::from_secs(2)).unwrap(), "hi"); }
#[test] fn run_kills_at_the_limit() {
    let t = Instant::now();
    assert_eq!(run(&["sleep", "5"], Duration::from_millis(200)), Err("timed out".into()));
    assert!(t.elapsed() < Duration::from_secs(1));
}
#[test] fn run_reports_the_last_error_line() {
    assert_eq!(run(&["sh", "-c", "echo a >&2; printf '\\033[31mbad\\033[0m\\n' >&2; exit 3"], Duration::from_secs(2)), Err("bad".into()));
}
#[test] fn run_missing_binary_is_an_error() { assert!(run(&["no-such-binary-xyz"], Duration::from_secs(1)).is_err()); }
// ddc.rs
#[test] fn parses_brief_output() {
    assert_eq!(parse_vcp("VCP 10 C 37 80"), Some((37, 80)));
    assert_eq!(parse_vcp("VCP 10 ERR"), None);
    assert_eq!(parse_vcp("VCP 10 C 5 0"), None);
}
#[test] fn percent_and_raw() {
    assert_eq!(percent(40, 80), 50);
    assert_eq!(raw_for(50, 80), 40);
    assert_eq!(raw_for(100, 100), 100);
    assert_eq!(raw_for(250, 100), 100); // clamped
    assert_eq!(raw_for(0, 100), 0);
}
```

- [ ] **Step 6: Run** `cargo test` — expected: FAIL (functions missing).
- [ ] **Step 7: Implement** `run` (pattern: `exec` in `~/widgets/volume-panel/src/worker.rs`; stdin null, child killed and reaped at the limit) and `ddc` (`parse_vcp`, `percent` copied from `~/widgets/statusbar/src/brightness.rs`).
- [ ] **Step 8: Run** `cargo test && cargo clippy --all-targets` — expected: PASS, no warnings.
- [ ] **Step 9: Check DDC under contention (read-only).** Run `ddcutil getvcp 10 --brief` twice at the same moment, five rounds. If any call fails, make `ddc::read` and `ddc::write` retry once after 300 ms and record that in the commit message and for task 7.
- [ ] **Step 10: Commit** `feat: scaffold, command runner, DDC backlight, sunsetr config`.

### Task 2: Pure night-light logic (`sunsetr.rs`, `pause.rs`)

**Files:**
- Create: `src/sunsetr.rs`, `src/pause.rs`

**Interfaces:**
- Produces, in `sunsetr`:
  - `pub struct State { pub preset: String, pub period: String, pub temp: u32, pub target: Option<u32>, pub next: Option<String> }` (`Debug, Clone, PartialEq`)
  - `parse_event(line: &str) -> Option<State>` (only `event_type == "state_applied"`)
  - `pub enum Mode { Auto, On, Off }` (`Copy, PartialEq, Debug`), `Mode::preset(self) -> &'static str` (`default`/`warm`/`day`), `mode(preset: &str) -> Option<Mode>`
  - `status_line(s: &State) -> String`
  - `toml_number(text: &str, key: &str) -> Option<f64>`, `place(json: &str) -> Option<(f64, f64)>`, `differs(a: (f64, f64), b: (f64, f64)) -> bool`
  - `pub const WARMTH: std::ops::RangeInclusive<u32> = 2500..=6000;`, `clamp_warmth(k: f64) -> u32`
  - `socket_path() -> PathBuf` (`$XDG_RUNTIME_DIR/sunsetr-events.sock`), `config_path() -> PathBuf` (`$XDG_CONFIG_HOME/sunsetr/sunsetr.toml`), `place_path() -> PathBuf` (`$XDG_STATE_HOME/weather/location`)
- Produces, in `pause`:
  - `dir() -> PathBuf` (`$XDG_STATE_HOME/brightness-panel`), `enabled(dir: &Path) -> bool`, `set_enabled(dir: &Path, on: bool) -> io::Result<()>` (file `pause-fullscreen`)
  - `valid_preset(s: &str) -> bool`: 1–64 chars of `[A-Za-z0-9_-]`
  - `take_restore(dir: &Path, active: &str) -> Option<String>`: removes `paused`; returns the saved preset only when `active == "day"`, the saved name is valid and is not `day`.

- [ ] **Step 1: Write the failing tests.**

```rust
// sunsetr.rs
const NIGHT: &str = r#"{"event_type":"state_applied","active_preset":"default","period":"night","state":"stable","current_temp":3300,"current_gamma":100.0,"target_temp":3300,"target_gamma":100.0,"next_period":"2026-12-21T07:55:10.000679991-08:00"}"#;
const FADING: &str = r#"{"event_type":"state_applied","active_preset":"default","period":"sunset","state":"transitioning","progress":0.46,"current_temp":5470,"current_gamma":100.0,"target_temp":3300,"target_gamma":100.0,"next_period":"2026-12-20T16:49:25-08:00"}"#;
const STATIC: &str = r#"{"event_type":"state_applied","active_preset":"warm","period":"static","state":"static","current_temp":3300,"current_gamma":100.0}"#;
fn st(s: &str) -> State { parse_event(s).unwrap() }

#[test] fn parse_event_reads_state_applied() {
    assert_eq!(st(NIGHT), State { preset: "default".into(), period: "night".into(), temp: 3300, target: Some(3300), next: Some("2026-12-21T07:55:10.000679991-08:00".into()) });
    assert_eq!(st(STATIC).next, None);
}
#[test] fn parse_event_ignores_everything_else() {
    assert_eq!(parse_event(r#"{"event_type":"config_changed","target_temp":3300}"#), None);
    assert_eq!(parse_event(r#"{"event_type":"state_applied","active_pre"#), None);
    assert_eq!(parse_event(""), None);
    assert_eq!(parse_event(r#"{"event_type":"state_applied","period":"night"}"#), None); // no temp
}
#[test] fn mode_from_preset() {
    assert_eq!(mode("default"), Some(Mode::Auto));
    assert_eq!(mode("warm"), Some(Mode::On));
    assert_eq!(mode("day"), Some(Mode::Off));
    assert_eq!(mode("gaming"), None);
    assert_eq!(Mode::On.preset(), "warm");
}
#[test] fn status_line_wording() {
    assert_eq!(status_line(&st(NIGHT)), "Night · 3300 K · until 07:55");
    assert_eq!(status_line(&st(FADING)), "Sunset · 5470 K → 3300 K");
    assert_eq!(status_line(&st(STATIC)), "On · 3300 K");
    assert_eq!(status_line(&State { preset: "day".into(), ..st(STATIC) }), "Off");
    assert_eq!(status_line(&State { preset: "gaming".into(), temp: 4700, ..st(STATIC) }), "gaming · 4700 K");
    assert_eq!(status_line(&State { next: None, ..st(NIGHT) }), "Night · 3300 K");
    assert_eq!(status_line(&State { next: Some("soon".into()), ..st(NIGHT) }), "Night · 3300 K");
    assert_eq!(status_line(&State { period: String::new(), ..st(NIGHT) }), "3300 K · until 07:55");
}
#[test] fn toml_number_reads_plain_lines() {
    let t = "night_temp = 3300   # warm\nlatitude = 47.6038321\nlongitude=-122.330062\nsunset = \"19:00:00\"\n#day_temp = 1\n";
    assert_eq!(toml_number(t, "night_temp"), Some(3300.0));
    assert_eq!(toml_number(t, "longitude"), Some(-122.330062));
    assert_eq!(toml_number(t, "sunset"), None);
    assert_eq!(toml_number(t, "day_temp"), None);
    assert_eq!(toml_number(t, "temp"), None); // whole key only
}
#[test] fn clamp_warmth_to_slider() {
    assert_eq!(clamp_warmth(3300.0), 3300);
    assert_eq!(clamp_warmth(2000.0), 2500);
    assert_eq!(clamp_warmth(6500.0), 6000);
    assert_eq!(clamp_warmth(3349.0), 3300);
    assert_eq!(clamp_warmth(f64::NAN), 3300);
}
#[test] fn place_and_differs() {
    assert_eq!(place(r#"{"osm":"relation/237385","name":"Seattle","lat":47.6038321,"lon":-122.330062}"#), Some((47.6038321, -122.330062)));
    assert_eq!(place(r#"{"name":"x"}"#), None);
    assert_eq!(place(r#"{"lat":91.0,"lon":0.0}"#), None); // out of range
    assert_eq!(place("not json"), None);
    assert!(!differs((47.6038, -122.3301), (47.6, -122.33)));
    assert!(differs((47.6, -122.33), (45.52, -122.68)));
}
// pause.rs (each test in its own temp dir)
#[test] fn toggle_file_round_trip() { /* enabled false → set_enabled(true) → true → set_enabled(false) → false; set_enabled(false) twice is Ok */ }
#[test] fn valid_preset_names() { assert!(valid_preset("warm")); assert!(!valid_preset("")); assert!(!valid_preset("a b")); assert!(!valid_preset("../x")); assert!(!valid_preset(&"a".repeat(65))); }
#[test] fn take_restore_rules() {
    // paused="warm\n", active "day" → Some("warm"), file gone
    // paused="default", active "warm" (Matt changed it) → None, file gone
    // paused="day", active "day" → None; paused="", active "day" → None; paused="rm -rf", active "day" → None
    // no file → None
}
```
Write the three commented tests out in full with the listed cases. In `status_line`, the time is characters 11..16 of `next` when they look like `HH:MM`; add `// shortcut: trusts sunsetr to print next_period in local time, parse the offset if it ever differs`. The period is shown with its first letter capitalised.

- [ ] **Step 2: Run** `cargo test` — expected: FAIL.
- [ ] **Step 3: Implement** both modules. `clamp_warmth` rounds to the nearest 100 after clamping; NaN gives 3300. `toml_number` is line-based (key, `=`, number, optional `#` comment); add `// shortcut: ignores geo.toml and TOML tables, which this setup never writes`. `set_enabled(true)` creates the directory; all writes are temp-name-then-rename.
- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets` — expected: PASS, no warnings.
- [ ] **Step 5: Commit** `feat: sunsetr event, config and pause-file logic`.

### Task 3: Off-screen stand-ins

**Files:**
- Create: `dev/stubs/ddcutil`, `dev/stubs/sunsetr` (both `chmod +x`), `examples/fake_sunsetr.rs`

**Interfaces:**
- Produces: stubs that append their arguments as one line to `$STUB_LOG` (`ddcutil …` / `sunsetr …`). `ddcutil getvcp 10 --brief` prints `VCP 10 C 75 100`; `sunsetr preset active` prints `${STUB_ACTIVE:-default}`; everything else prints nothing and exits 0; either exits 1 with `stub failure` on stderr when `$STUB_FAIL` is set.
- Produces: `cargo run --example fake_sunsetr -- <file>` binds `$XDG_RUNTIME_DIR/sunsetr-events.sock` (removing a stale one), sends every line of `<file>` to each client that connects, then keeps the connection open until killed. With `--close` it closes each connection after sending.

- [ ] **Step 1: Write** the two stubs (POSIX `sh`) and the example.
- [ ] **Step 2: Verify.** `STUB_LOG=$(mktemp) PATH=dev/stubs:$PATH sh -c 'ddcutil getvcp 10 --brief; sunsetr preset warm; cat $STUB_LOG'` prints `VCP 10 C 75 100`, then the two logged lines. With `XDG_RUNTIME_DIR=$(mktemp -d)`, run the example on a file holding task 2's `NIGHT` line and read it back with a three-line Rust or `python3` unix-socket client (not `sunsetr status`, which would find the real instance).
- [ ] **Step 3: Commit** `test: stub ddcutil and sunsetr, fake event socket`.

### Task 4: Worker

**Files:**
- Create: `src/worker.rs`

**Interfaces:**
- Consumes: `run::run`, `ddc::*`, `sunsetr::*`, `pause::*` as defined above.
- Produces:
  - `pub enum Cmd { Brightness(u32), Mode(Mode), Warmth(u32), Pause(bool) }` (`Debug, Clone, PartialEq`; `Brightness` is percent)
  - `pub enum Msg { Brightness(Result<u32, String>), Night(Option<State>), Warmth(u32), Pause(bool), Error(String) }` (`Debug, Clone, PartialEq`; `Brightness(Ok)` is percent read back; `Night(None)` = sunsetr not reachable)
  - `coalesce(cmds: Vec<Cmd>) -> Vec<Cmd>`: only the last `Brightness` and the last `Warmth` survive, each at its first position; other commands keep their order.
  - `argvs(cmd: &Cmd, active: &str) -> Vec<Vec<String>>`: the `sunsetr` calls for a command.
  - `location_argv(place_json: &str, config_toml: &str) -> Option<Vec<String>>`
  - `follow(path: &Path, on: impl FnMut(Option<State>))`: connects, calls `on(Some(_))` per `state_applied` line, calls `on(None)` once on connect failure or EOF, returns.
  - `spawn(ctx: egui::Context) -> (Sender<Cmd>, Receiver<Msg>)`

- [ ] **Step 1: Write the failing tests.**

```rust
fn v(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }

#[test] fn coalesce_keeps_latest_slider_values() {
    use Cmd::*;
    assert_eq!(coalesce(vec![Brightness(10), Warmth(3000), Brightness(20), Mode(sunsetr::Mode::On), Warmth(3100), Brightness(30)]),
               vec![Brightness(30), Warmth(3100), Mode(sunsetr::Mode::On)]);
    assert_eq!(coalesce(vec![Pause(true), Pause(false)]), vec![Pause(true), Pause(false)]);
}
#[test] fn argv_table() {
    use sunsetr::Mode::*;
    assert_eq!(argvs(&Cmd::Mode(On), "default"), vec![v(&["sunsetr", "preset", "warm"])]);
    assert_eq!(argvs(&Cmd::Mode(Auto), "day"), vec![v(&["sunsetr", "preset", "default"])]);
    assert!(argvs(&Cmd::Mode(On), "warm").is_empty());      // would toggle back to default
    assert!(argvs(&Cmd::Mode(Auto), "default").is_empty());
    assert_eq!(argvs(&Cmd::Warmth(3500), "day"), vec![
        v(&["sunsetr", "set", "-t", "default", "night_temp=3500"]),
        v(&["sunsetr", "set", "-t", "warm", "static_temp=3500"])]);
    assert!(argvs(&Cmd::Brightness(50), "default").is_empty());
    assert!(argvs(&Cmd::Pause(true), "default").is_empty());
}
#[test] fn location_argv_only_when_it_moved() {
    let cfg = "latitude = 47.6038321\nlongitude = -122.330062\n";
    assert_eq!(location_argv(r#"{"lat":47.6038321,"lon":-122.330062}"#, cfg), None);
    assert_eq!(location_argv(r#"{"lat":45.52,"lon":-122.68}"#, cfg),
               Some(v(&["sunsetr", "set", "-t", "default", "latitude=45.52", "longitude=-122.68"])));
    assert_eq!(location_argv("garbage", cfg), None);
    assert_eq!(location_argv(r#"{"lat":45.52,"lon":-122.68}"#, "night_temp = 3300\n"), None); // config has no coordinates
}
#[test] fn follow_reports_state_then_loss() {
    // UnixListener in a temp dir; the server thread writes NIGHT + "\n" + a config_changed line + "\n", then drops the stream.
    // Collected callbacks == [Some(night state), None]; follow returns within 2 s.
}
#[test] fn follow_reports_loss_when_nothing_listens() {
    // path does not exist → callbacks == [None]
}
```
Write the two socket tests out in full.

- [ ] **Step 2: Run** `cargo test worker` — expected: FAIL.
- [ ] **Step 3: Implement.** One command thread owns everything slow. Its inbox is an internal enum of `Cmd` and `Option<State>` from the `follow` thread, so it always knows the active preset (`None` = not running). In order, on start: send `Msg::Pause(pause::enabled(..))` and `Msg::Warmth(clamp_warmth(night_temp from config, 3300 if absent))`, then `ddc::read()` → `Msg::Brightness`. Then loop: block for one inbox item, drain the rest, `coalesce` the commands, and for each:
  - `Brightness(p)`: `ddc::write(raw_for(p, max))` then `ddc::read()`; send `Msg::Brightness(Ok(read-back percent))`, or on failure `Msg::Brightness(Err("Monitor did not answer"))` followed by `Msg::Brightness(Ok(last good percent))` when one is known. If `max` is unknown, read first.
  - `Mode`/`Warmth`: skipped when not connected; else each `argvs` entry through `run` with a 5 s limit; the first failure becomes `Msg::Error(text)`.
  - `Pause(on)`: `pause::set_enabled`; when turning off and connected, `pause::take_restore(dir, active)` → `sunsetr preset <saved>` (skip if it equals the active preset).
  - a state from `follow`: forward as `Msg::Night`; on the first `Some`, run `location_argv(place file, config file)` if it yields a call.
  Every `Msg` send is followed by `ctx.request_repaint()`. `follow` runs once per process on its own thread; when it returns the section stays "not running" (the spec tries once per open).
- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets` — expected: PASS, no warnings.
- [ ] **Step 5: Commit** `feat: worker for DDC, sunsetr commands and the event socket`.

### Task 5: The window

**Files:**
- Create: `src/ui.rs`, `src/sway_focus.rs`, `scripts/brightness-panel-toggle`
- Modify: `src/main.rs`, `src/lib.rs`

**Interfaces:**
- Consumes: `worker::{spawn, Cmd, Msg}`, `sunsetr::{State, Mode, mode, status_line, WARMTH}`.
- Produces: `ui::WIDTH: f32 = 380.0`, `ui::START_HEIGHT: f32`, `ui::App::new(cc: &eframe::CreationContext) -> App`.

- [ ] **Step 1: Write the failing test** for the one pure rule the window owns:

```rust
/// A slider shows what the user set until the worker confirms a value, then follows the worker.
#[test] fn slider_value_rules() {
    assert_eq!(shown(Some(40), None, false), Some(40));        // worker value
    assert_eq!(shown(Some(40), Some(60), true), Some(60));     // being dragged
    assert_eq!(shown(Some(40), Some(60), false), Some(60));    // released, not yet confirmed
    assert_eq!(shown(None, None, false), None);                // nothing read yet: slider disabled
}
```
with `fn shown(confirmed: Option<u32>, pending: Option<u32>, dragging: bool) -> Option<u32>`; a `Msg::Brightness`/`Msg::Warmth` that arrives while not dragging clears `pending`.

- [ ] **Step 2: Run** `cargo test ui` — expected: FAIL.
- [ ] **Step 3: Build the window**, top to bottom as in the spec's sketch, using volume-panel's `ui.rs` as the shape (`theme::apply`, `fit_height`, `sway_focus` close-on-click-off, Escape closes, `raw_input_hook`):
  - `󰃠  Brightness` + percent right-aligned; slider 0–100, disabled until the first `Msg::Brightness(Ok)`; a change sends `Cmd::Brightness`. A `Msg::Brightness(Err(e))` shows `e` as one red line under the slider until the next `Ok` that follows a user change.
  - `󰖔  Night light`; three exclusive buttons `Auto` `On` `Off`, the lit one from `mode(&state.preset)` (none lit for another preset); a click sends `Cmd::Mode`.
  - `Warmth` slider over `WARMTH` in steps of 100, **warmer to the right** (the right end is 2500 K), value shown as `3300 K`; a change sends `Cmd::Warmth`. Enabled in every mode.
  - the status line (`status_line`), dim.
  - checkbox `Off while an app is fullscreen`, from `Msg::Pause`; a click sends `Cmd::Pause`.
  - With `Msg::Night(None)`: buttons, Warmth and the status line are replaced by one dim line `sunsetr is not running`; the checkbox stays usable. A `Msg::Error(e)` shows `e` as a red line under the night-light section until the next successful state event.
- [ ] **Step 4: Toggle script** from `~/.claude/skills/sway-widget/assets/toggle-popup.sh` with the names replaced.
- [ ] **Step 5: Run** `cargo test && cargo clippy --all-targets && cargo build --release` — expected: PASS, no warnings.
- [ ] **Step 6: Look at it off screen.** Start the headless sway under a private `STATUSBAR_HEADLESS_DIR`, `eval` its env, then with `PATH=$PWD/dev/stubs:$PATH`, `STUB_LOG`, and `XDG_STATE_HOME`/`XDG_CONFIG_HOME` set to a temp dir holding a copy of `assets/sunsetr`: run `fake_sunsetr` on the `NIGHT` line, launch `target/release/brightness-panel`, `grim` it. Then click each control with `scripts/headless click X Y` and check `$STUB_LOG`:
  - On → `sunsetr preset warm`; clicking Auto while the fake still reports `default` → no new line.
  - a Warmth click → the two `set -t` lines with the same value.
  - a Brightness click → one `ddcutil setvcp 10 N`.
  - the checkbox → `$XDG_STATE_HOME/brightness-panel/pause-fullscreen` appears, then disappears on a second click.
  - Escape closes the window.
  Repeat the launch with no fake socket (expect `sunsetr is not running`, brightness still works), with `fake_sunsetr --close` (the section flips to not running), with the `FADING` and `STATIC` lines, and with `STUB_FAIL=1` (both red lines appear; the window stays responsive). Read every screenshot: no clipped text, window height fits the content. Stop the headless sway.
- [ ] **Step 7: Measure.** Time to first frame (log it once to stderr behind `BRIGHTNESS_PANEL_TIMING`) and idle CPU over 20 s with `top -b -n 2 -d 20 -p $(pgrep -x brightness-pane)`: expected first frame under ~150 ms, 0.0 % idle.
- [ ] **Step 8: Commit** `feat: brightness panel window and toggle script`.

### Task 6: Statusbar — what the sway tree says

**Files (in `~/widgets/statusbar`):**
- Modify: `src/sway/tree.rs`, `src/sway/ipc.rs` (`snapshot`), `src/model.rs` (`SwayState`)

**Interfaces:**
- Produces: `tree::fullscreen_visible(tree: &Value) -> bool`, `tree::has_app(tree: &Value, app_id: &str) -> bool`; `SwayState` gains `pub fullscreen: bool` and `pub brightness_panel: bool`, filled by `snapshot` (`has_app(&t, "me.olenik.brightness-panel")`).

- [ ] **Step 1: Write the failing tests** in `tree.rs`:

```rust
#[test] fn fullscreen_counts_only_visible_windows() {
    let ws = |nodes: Value| json!({"type":"root","nodes":[{"type":"output","nodes":[{"type":"workspace","fullscreen_mode":1,"nodes":nodes,"floating_nodes":[]}]}]});
    assert!(!fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":0,"visible":true}]))));   // sway reports workspaces themselves as mode 1
    assert!(fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":1,"visible":true}]))));
    assert!(fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":2,"visible":true}]))));
    assert!(!fullscreen_visible(&ws(json!([{"type":"con","fullscreen_mode":1,"visible":false}])))); // on a hidden workspace
    assert!(fullscreen_visible(&ws(json!([{"type":"con","nodes":[{"type":"con","fullscreen_mode":1,"visible":true}]}])))); // nested
    assert!(!fullscreen_visible(&json!({})));
}
#[test] fn has_app_finds_floating_windows() {
    let t = json!({"nodes":[{"nodes":[],"floating_nodes":[{"app_id":"me.olenik.brightness-panel"}]}]});
    assert!(has_app(&t, "me.olenik.brightness-panel"));
    assert!(!has_app(&t, "me.olenik.volume-panel"));
}
```

- [ ] **Step 2: Run** `cargo test tree` — expected: FAIL.
- [ ] **Step 3: Implement** with the existing `children` helper; only nodes of type `con` or `floating_con` count for fullscreen. Confirm the field names against the live tree, read-only: `swaymsg -t get_tree | jq '[.. | objects | select(.fullscreen_mode? != null) | {type, fullscreen_mode, visible}] | unique'`. Fix every `SwayState { .. }` literal the compiler flags.
- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets` — expected: PASS, no warnings.
- [ ] **Step 5: Commit** `feat(sway): track fullscreen windows and the brightness panel`.

### Task 7: Statusbar — brightness item opens the panel and stays honest

**Files:**
- Modify: `src/brightness.rs`, `src/workers.rs`, `src/actions.rs`, `src/ui.rs`, `src/main.rs`, `README.md`

**Interfaces:**
- Consumes: `SwayState::brightness_panel` (task 6).
- Produces: `brightness::Msg { Step(i32), Panel(bool) }`; `brightness::spawn_worker(tx) -> mpsc::Sender<Msg>` (so `workers::spawn_all` returns `Sender<brightness::Msg>`); `brightness::plan(msgs: &[Msg], panel: &mut bool) -> (i32, bool)` = (summed step, re-read first); `actions::brightness_panel(center: f32, right: f32) -> Action`.

- [ ] **Step 1: Write the failing tests.**

```rust
// brightness.rs
#[test] fn plan_rereads_around_the_panel() {
    use Msg::*;
    let mut open = false;
    assert_eq!(plan(&[Step(5), Step(5)], &mut open), (10, false));          // plain wheel burst
    assert_eq!(plan(&[Panel(true)], &mut open), (0, false)); assert!(open);
    assert_eq!(plan(&[Step(5)], &mut open), (5, true));                      // panel open: never step from a stale value
    assert_eq!(plan(&[Panel(false)], &mut open), (0, true)); assert!(!open); // panel closed: show what it left
    assert_eq!(plan(&[Step(-5)], &mut open), (-5, false));
}
// actions.rs, in the existing popup test
let b = pop(&["/home/matt/.local/bin/brightness-panel-toggle"], "me.olenik.brightness-panel");
assert_eq!(brightness_panel(1.0, 2.0), b);
```

- [ ] **Step 2: Run** `cargo test` — expected: FAIL.
- [ ] **Step 3: Implement.**
  - Worker loop: block for one `Msg`, drain the rest, `plan` them. When re-read is asked, `read()` and publish before stepping; a step of 0 then stops there. Keep the existing optimistic publish and write-then-publish for real steps. Apply task 1 step 9's retry here too if it was needed.
  - `main.rs`: `Action::Brightness(d)` sends `Msg::Step(d)`; in `on_update`, when an `Update::Sway` arrives whose `brightness_panel` differs from the last one seen, send `Msg::Panel(..)` (the closure needs a clone of the sender).
  - `ui.rs`: `shows(Item::Brightness, _)` is always true. With `s.brightness == None` draw `\u{f00df}  --` in `DIM`. A click on the item pushes `actions::brightness_panel(r.rect.center().x, right)` as the volume item does; the wheel still pushes `Action::Brightness(±5)` in both states.
  - `README.md` and the `Update::Brightness` doc comment: the item no longer hides; click opens the panel.
- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets` — expected: PASS, no warnings.
- [ ] **Step 5: Check off screen.** Install the panel's toggle and binary first (`cargo install --path ~/widgets/brightness-panel --root ~/.local`, `install -m755 ~/widgets/brightness-panel/scripts/brightness-panel-toggle ~/.local/bin/`). On the headless sway with a private bus (AGENTS.md), the stub `PATH` and temp `XDG_STATE_HOME`/`XDG_CONFIG_HOME` exported before the bar starts: screenshot the bar, click the brightness item, confirm with `swaymsg -t get_tree` that `me.olenik.brightness-panel` exists and is centred under the item, click the item again and confirm it is gone, and confirm `$STUB_LOG` gained a `ddcutil getvcp 10 --brief` line after the close.
- [ ] **Step 6: Commit** `feat: brightness item opens brightness-panel, re-reads around it, never hides`.

### Task 8: Statusbar — night light off while an app is fullscreen

**Files:**
- Create: `src/nightlight.rs`
- Modify: `src/main.rs` (`mod nightlight;`, forward `SwayState::fullscreen`), `README.md`

**Interfaces:**
- Consumes: `SwayState::fullscreen` (task 6); the files `pause-fullscreen` and `paused` under `$XDG_STATE_HOME/brightness-panel/` (panel task 2).
- Produces:
  - `pub struct Env { pub sunsetr: PathBuf, pub socket: PathBuf, pub state: PathBuf, pub headless: bool }`, `Env::real()` (`sunsetr` from `PATH`, `$XDG_RUNTIME_DIR/sunsetr-events.sock`, `$XDG_STATE_HOME/brightness-panel`, `headless = WLR_BACKENDS == "headless"`)
  - `enter(enabled: bool, active: &str) -> Option<&str>`: the preset to save, when `enabled`, `active != "day"` and the name is valid
  - `restore<'a>(saved: &'a str, active: &str) -> Option<&'a str>`: `saved` when `active == "day"`, `saved` is valid and is not `day`
  - `latest(first: bool, rx: &mpsc::Receiver<bool>) -> bool`
  - `step(env: &Env, was: Option<bool>, now: bool)`
  - `spawn_worker() -> mpsc::Sender<bool>`

- [ ] **Step 1: Write the failing tests.**

```rust
#[test] fn enter_saves_only_when_it_will_change_something() {
    assert_eq!(enter(true, "default"), Some("default"));
    assert_eq!(enter(true, "warm"), Some("warm"));
    assert_eq!(enter(true, "day"), None);       // already neutral
    assert_eq!(enter(false, "warm"), None);     // box not ticked
    assert_eq!(enter(true, ""), None);
}
#[test] fn restore_rejects_garbage() {
    assert_eq!(restore("warm", "day"), Some("warm"));
    assert_eq!(restore("default", "day"), Some("default"));
    assert_eq!(restore("warm", "default"), None);   // Matt changed the mode meanwhile
    assert_eq!(restore("day", "day"), None);
    assert_eq!(restore("", "day"), None);
    assert_eq!(restore("x; rm -rf ~", "day"), None);
}
#[test] fn latest_wins() {
    let (tx, rx) = mpsc::channel();
    for b in [false, true, false] { tx.send(b).unwrap(); }
    assert!(!latest(true, &rx));   // enter, leave, enter, leave → acts once, on "not fullscreen"
    assert!(latest(true, &rx));    // nothing queued: the first value stands
}
#[test] fn step_pauses_and_restores_through_the_cli() {
    // temp dir: stub `sunsetr` that logs its args and prints the content of `$dir/active` for `preset active`;
    // a bound UnixListener as the socket; state dir with `pause-fullscreen`.
    // active=warm; step(&env, Some(false), true)  → log ends with "preset day";  paused == "warm"
    // active=day;  step(&env, Some(true), false)  → log ends with "preset warm"; paused is gone
    // active=day, paused="default" on disk; step(&env, None, false) → "preset default" (bar start after a crash)
    // active=default; step(&env, Some(true), false) with paused="warm" → no preset call; paused is gone
}
#[test] fn step_does_nothing_when_it_must_not() {
    // same fixture: socket not listening → log empty and no paused file; headless: true → the same;
    // pause-fullscreen absent → entering logs nothing.
}
```
Write the two fixture tests out in full.

- [ ] **Step 2: Run** `cargo test nightlight` — expected: FAIL.
- [ ] **Step 3: Implement.** `step`: return at once when `env.headless` (the VNC sway shares the runtime dir with the live one and must not steer the live screen) or when the socket does not accept a connection. Entering is `was == Some(false) && now`; leaving is `was == Some(true) && !now`, or `was == None && !now` with a `paused` file present. Read the active preset as the last non-empty stdout line of `sunsetr preset active` (5 s limit; adjust to the exact output noted in task 1 step 4). Entering: `enter(pause-fullscreen exists, active)` → write `paused` (temp name then rename) then `sunsetr preset day`. Leaving: read and remove `paused`, then `restore(saved, active)` → `sunsetr preset <saved>`. The worker thread blocks on its channel, takes `latest`, and calls `step` only when the value differs from the last one acted on. `main.rs` creates it with `spawn_worker()` and sends `sw.fullscreen` from `on_update` whenever an `Update::Sway` carries a different value than the last sent (and once for the first). Command timeouts reuse whatever the file needs locally: a 20-line kill-at-deadline helper is fine, no new dependency.
- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets && cargo build --release` — expected: PASS, no warnings.
- [ ] **Step 5: README** — a short section: what the toggle does, the two files, the headless guard.
- [ ] **Step 6: Commit** `feat: night light goes neutral while a window is fullscreen`.

### Task 9: Install, wire, verify live, hand off

**Files:**
- Modify: `~/.dotfiles/config/sway/config`, `~/.dotfiles/docs/linux-desktop/README.md` (not committed)

- [ ] **Step 1: Install.** `cargo install --path . --root ~/.local` in both repos; `install -m755 scripts/brightness-panel-toggle ~/.local/bin/`.
- [ ] **Step 2: sway config.** Re-read the file, then add next to the volume-panel rule:

```
# Brightness popup (statusbar brightness click); the bar moves it under the item. shortcut: fixed position for the single 5120x1440 output
for_window [app_id="me.olenik.brightness-panel"] floating enable, sticky enable, move position 4368 0
```
and after the notifications `exec`:

```
# Night light (sunsetr; controls in ~/widgets/brightness-panel). Not under the VNC sway: it shares
# XDG_RUNTIME_DIR, sunsetr allows one instance there, and a headless output has no gamma to set.
exec sh -c '[ "$WLR_BACKENDS" = headless ] || exec /home/matt/.local/bin/sunsetr'
```
Validate: `sway -C -c ~/.dotfiles/config/sway/config` — expected: no errors.
- [ ] **Step 3: Desktop docs.** In `docs/linux-desktop/README.md`: the Brightness row (click toggles `brightness-panel`; shows `--` instead of hiding), the popup list near line 141, the window rule, a "Night light" paragraph (sunsetr from cargo, `~/.config/sunsetr` is a real directory not in dotfiles, the three presets, the fullscreen toggle and its files). Leave the `brightnessctl` rows alone.
- [ ] **Step 4: Apply.** `swaymsg reload`; start the night light for good with `swaymsg exec /home/matt/.local/bin/sunsetr`. The running bars were not started by this session: **ask Matt before restarting them** (killing the `statusbar` processes lets their `until` loops relaunch the new binary within 2 s; confirm with `pgrep -x statusbar`). Until then the old bar keeps running and the click does nothing.
- [ ] **Step 5: Verify live, without clicking.**
  - `sunsetr status --json` answers; at night `current_temp` is 3300.
  - `timeout 8 ~/.local/bin/brightness-panel` exits by timeout with nothing on stderr.
  - The exec guard: `WLR_BACKENDS=headless sh -c '[ "$WLR_BACKENDS" = headless ] || echo start'` prints nothing; without the variable it prints `start`.
  - The fullscreen pause cannot be exercised live without driving Matt's session. It rests on task 8's tests and goes on his list; say so in the hand-off.
- [ ] **Step 6: Hand-off checklist for Matt** (in the final message, not a file): click the bar's brightness item; drag Brightness; Auto / On / Off and what the status line says; drag Warmth in On; tick the fullscreen box, fullscreen a window, watch it go neutral and come back; Escape and click-off close; the bar percent after closing; the evening fade; behaviour after suspend; the bar item showing `--` if the monitor is off.
- [ ] **Step 7: Commit** anything left in the two widget repos. Do not commit dotfiles.
