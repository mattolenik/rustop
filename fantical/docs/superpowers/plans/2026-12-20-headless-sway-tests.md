# Headless sway test suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run the real `fantical` binary and its two sway scripts on a private headless sway, with one test per assumption listed in the spec.

**Architecture:** `scripts/test-headless` starts a private agent-desktop, then runs four ignored Rust integration-test crates that share one helper module. Each test builds a throwaway "world" (home folder, calendars, lock folder, stand-in programs first in `PATH`) and starts the app with a cleared environment. Results are read from sway's tree, files, a call log, `/proc` and three pixel probes.

**Tech Stack:** Rust integration tests (std only, plus the crate's existing dev-visible deps), POSIX sh, `~/agent-desktop/bin/agent-desktop`, `swaymsg`, `grim`, `jq`, vdirsyncer 0.21, libfaketime.

**Spec:** `docs/superpowers/specs/2026-12-20-headless-sway-tests-design.md`. Read it first; the case tables there (W, S, V, T, U) are the list of tests and are not repeated here.

## Global Constraints

- Never touch the live sway session, its windows, pointer or clipboard. Every `swaymsg`, `grim` and `agent-desktop` call runs with the private `XDG_RUNTIME_DIR` exported by `scripts/test-headless`.
- Never run the real `vdirsyncer` config and never read or write `~/.config/fantical`, `~/.local/share/calendars` or `~/.local/bin`.
- No product code changes (`src/` stays as it is, except the two unit tests U1 and U2 in `src/events.rs`).
- Plain `cargo test` must stay fast and need no sway: every headless test is `#[ignore]`.
- A test that fails because the assumption is false stays red and is reported; no assertion is flipped and no product code is fixed in this work.
- No fixed sleeps except to assert that something did not happen.
- Do not run `cargo fmt`. Do not copy `target/` anywhere (it is several GB and `/tmp` is a 16 GB tmpfs).
- Stop only processes you started. Never `pkill -f`.

## Review Focus

- A test started without `scripts/test-headless`: it must fail at once with "run scripts/test-headless", never fall through to the live session (helper guard, Task 1).
- A test that panics midway: the app, the stand-in server and the world's processes must not be left running (Drop on `App`, Task 1).
- A run that starts within two minutes of local midnight: date-dependent fixtures would straddle the day change (wait it out in `World::new`, Task 1).
- A stale desktop from a crashed earlier run: `scripts/test-headless` must stop it and start fresh (Task 1).
- The real `vdirsyncer` started with a config outside the world: the guard shim refuses with exit 97 (V0, Task 4).

## File structure

| File | Responsibility |
|---|---|
| `scripts/test-headless` | Start the private desktop, set the window rule and filler, build, run the four test crates, stop the desktop on any exit. `scripts/test-headless start|env|stop` for hand use. |
| `tests/headless/mod.rs` | Shared helpers: guard, `World`, `App`, input, waiting, sway tree, probes, click targets. |
| `tests/headless_window.rs` | Cases W1–W11. |
| `tests/headless_sync.rs` | Cases S1–S20. |
| `tests/headless_vdirsyncer.rs` | Cases V0–V14. |
| `tests/headless_clock.rs` | Cases T1–T2. |
| `tests/shims/vdirsyncer-stub` | Logs each call, then sources `world/scenario/<subcommand>` if it exists. |
| `tests/shims/vdirsyncer-real` | Refuses (exit 97) unless `VDIRSYNCER_CONFIG` is inside the world; logs; runs `/usr/bin/vdirsyncer`. |
| `tests/shims/swaymsg` | Answers `-t get_config` from `world/sway-config`; passes everything else to `/usr/bin/swaymsg`. |
| `tests/shims/xdg-open` | Logs its argument; opens nothing. |

Four test crates instead of the spec's single `tests/headless.rs`: each compiles alone, so the groups can be written in parallel and one group's compile error does not block another.

---

### Task 1: The desktop script, the shims, the shared helpers, and W1–W4

**Files:** create `scripts/test-headless`, `tests/headless/mod.rs`, `tests/shims/*`, `tests/headless_window.rs` (W1–W4 only).

**Produces** (in `tests/headless/mod.rs`; later tasks rely on these names):

```rust
pub struct World { pub dir: PathBuf }
impl World {
    pub fn new(name: &str) -> World;                 // guard, fresh folder, shims in bin/, stub vdirsyncer, sway-config without the focus line
    pub fn calendar(&self, id: &str, display_name: &str) -> PathBuf;   // local folder with displayname + color
    pub fn event(&self, cal_id: &str, uid: &str, summary: &str, start: chrono::NaiveDateTime, minutes: i64) -> PathBuf;
    pub fn fantical_config(&self, name: &str) -> PathBuf;              // home/.config/fantical/<name>
    pub fn click_to_focus(&self, on: bool);                            // writes sway-config with or without `focus_follows_mouse no`
    pub fn scenario(&self, subcommand: &str, sh: &str);                // sh snippet the stub sources for sync|metasync|discover
    pub fn calls(&self) -> Vec<Call>;
    pub fn open(&self) -> App;                                         // via scripts/fantical-toggle; waits for the window
    pub fn toggle(&self);                                              // runs scripts/fantical-toggle once more
    pub fn command(&self, program: &Path) -> std::process::Command;    // cleared env + the world's env
}
pub struct Call { pub args: Vec<String>, pub exit: Option<i32>, pub yes_lines: usize }   // exit None while still running
pub struct App { pub pid: u32 }                                        // Drop: closes the window, waits, kills if needed
impl App {
    pub fn window(&self) -> Option<Win>;
    pub fn alive(&self) -> bool;
    pub fn children(&self) -> Vec<(u32, char)>;                        // (pid, state letter from /proc/<pid>/stat)
    pub fn cpu_ticks(&self) -> u64;                                    // utime + stime
    pub fn stderr(&self) -> String;
}
pub struct Win { pub floating: bool, pub sticky: bool, pub focused: bool, pub x: i32, pub y: i32, pub width: i32, pub height: i32 }
pub fn type_text(text: &str);  pub fn key(name: &str);  pub fn click(at: (i32, i32));
pub fn wait_until(what: &str, timeout: Duration, condition: impl FnMut() -> bool);   // panics naming `what`
pub fn holds_for(what: &str, time: Duration, condition: impl FnMut() -> bool);       // panics if it ever turns false
pub fn footer_is_red() -> bool;  pub fn today_cell() -> Option<(u32, u32)>;  pub fn list_hash() -> u64;
pub mod at { pub const SYNC_BUTTON: (i32, i32); GEAR; DETACH; CLOSE; FILLER; DISCOVER; BACK; /* output pixels */ }
```

World layout, app environment, the popup rule (`floating enable, sticky enable, resize set 380 640, move position 880 20`), the filler window and the `FANTICAL_TEST_DESKTOP=1` guard are as in the spec's "Design" section. `scripts/test-headless` takes the runtime folder from `FANTICAL_TEST_RUNTIME` (default `/run/user/$UID/ftd`), so several desktops can run side by side.

- [ ] **Step 1:** Write `scripts/test-headless` (`start`, `env`, `stop`, and no argument = start, build release, run `cargo test --release --test headless_window --test headless_sync --test headless_vdirsyncer --test headless_clock -- --ignored --test-threads=1`, stop). Verify by hand: `start`, `eval "$(scripts/test-headless env)"`, `swaymsg -t get_tree` shows the filler, `stop`.
- [ ] **Step 2:** Write the four shims. Verify each alone with a throwaway world folder.
- [ ] **Step 3:** Write W1 in `tests/headless_window.rs` against helper names that do not exist yet; see it fail to compile. Write `tests/headless/mod.rs` until W1 passes on the desktop.
- [ ] **Step 4:** Check the guard: run `cargo test --release --test headless_window -- --ignored` in a plain shell (no test desktop); every test must fail with "run scripts/test-headless" and nothing may appear on the live session.
- [ ] **Step 5:** Add W2, W3, W4. Read the click targets in `at` once from a screenshot.
- [ ] **Step 6:** `cargo test` (plain) still passes and stays fast; `cargo clippy --all-targets` is clean.

### Task 2: W5–W11 (details card, blur, detach)

**Files:** modify `tests/headless_window.rs`. **Consumes:** Task 1's helpers.

- [ ] Write each case from the spec's W table, one at a time, run it, keep it. W8: try to produce the blip; if it cannot be made reliable, leave the test out and say so in the report.

### Task 3: S1–S20 and T1–T2

**Files:** create `tests/headless_sync.rs`, `tests/headless_clock.rs`. **Consumes:** Task 1's helpers.

- [ ] Write each case from the spec's S and T tables. S20's stand-in server is a `std::net::TcpListener` thread in the test, as in `src/permissions.rs`'s tests. T2 starts the app through `faketime '@YYYY-MM-DD 23:59:45'` (local time) and is skipped with a printed note if `faketime` is not installed.

### Task 4: V0–V14 (the real vdirsyncer)

**Files:** create `tests/headless_vdirsyncer.rs`. **Consumes:** Task 1's helpers. Adds, in its own file, a helper that writes the world's vdirsyncer config (pair `fastmail_cal`, filesystem to filesystem, as in the spec), creates `world/server/<id>/`, swaps `bin/vdirsyncer` to the guard shim, and runs `discover` once.

- [ ] Write V0 first and see the guard refuse. Then V1–V6 (no window), then V7–V14 (with the app).

### Task 5: U1, U2 and the full run

**Files:** modify `src/events.rs` (tests only).

- [ ] Add U1 and U2 from the spec to `src/events.rs`'s tests.
- [ ] Run `scripts/test-headless` end to end. Report every red case with what was seen instead. Record the run time.
