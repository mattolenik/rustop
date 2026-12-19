# bluetooth-panel Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Bluetooth on/off popup that says whether owly can use Bluetooth for AirDrop, opened from a new statusbar icon.

**Architecture:** A small eframe popup (copied skeleton from `~/widgets/power-button`). A pure `bt` module reads rfkill sysfs, parses `bluetoothctl show` and maps both to one status line. One worker thread runs the commands. The switch is `rfkill block|unblock bluetooth`. statusbar gets a `Bt` item that reads rfkill sysfs in its existing 5 s net loop.

**Tech Stack:** Rust 2024, `eframe 0.38` (glow), `libc`; `rfkill`, `bluetoothctl`, `systemctl` at runtime.

**Spec:** `docs/superpowers/specs/2026-12-10-bluetooth-panel-design.md`

## Global Constraints

- Cargo deps exactly power-button's: `libc = "0.2"`, `eframe = { version = "0.38", default-features = false, features = ["glow", "accesskit", "wayland", "default_fonts"] }`, `[profile.release] strip = true`. No other crates.
- App id `me.olenik.bluetooth-panel`, title `Bluetooth`, lock `$XDG_RUNTIME_DIR/bluetooth-panel.lock`, binary + `bluetooth-panel-toggle` in `~/.local/bin`.
- Window 380 wide; height fits three lines (builder measures; the sway rule uses the same number).
- `raw_input_hook` sets `max_texture_side = Some(2048)`; text cursor blink off; no repaint timer while idle.
- Never block the UI thread: every subprocess runs on the worker. Subprocesses get `LC_MESSAGES=C` and a 3 s timeout.
- The switch and the bar icon show the rfkill soft/hard block only; readiness lives on the status line.
- Never run anything needing root. Never move Matt's cursor or click on the live session; window/click tests run on `~/widgets/statusbar/scripts/headless`.
- Don't commit dotfiles. Ask Matt before installing statusbar and restarting his live bar.

## Facts recorded on the machine (2026-12-19)

- rfkill: `/sys/class/rfkill/rfkill0` has `type=bluetooth name=hci0`; `rfkill1` is `wlan`. Index not stable: search by `type`.
- `rfkill unblock bluetooth` as Matt: exit 0, and BlueZ reports `PowerState: on` within 0.5 s (AutoEnable works; no `bluetoothctl power on` needed after an unblock).
- `bluetoothctl show` fixtures: `src/testdata/show_blocked.txt` (`Powered: no`, `PowerState: off-blocked`) and `src/testdata/show_on.txt` (`Powered: yes`, `PowerState: on`). LE advertising support = `SupportedInstances: 0x06 (6)` under `Advertising Features:`. `Alias` is the host name (`cachyos-x8664`); the adapter's model name isn't in the output.
- With no bluetoothd, `bluetoothctl show` prints nothing on stdout and hangs (killed by `timeout`). So check the service first with `systemctl is-active --quiet bluetooth` (fast), and treat a timeout or output without a `Controller ` line as "no controller".
- Since the spec, every sibling widget closes on focus loss **only when** sway is click-to-focus (`src/sway_focus.rs`, copied in each repo); Matt's config now has `focus_follows_mouse no`. Follow the siblings (my call; it keeps the spec's intent of never closing on mouse-out).

## Review Focus

1. Service stopped (or bluetoothd crashed): the panel must show the service line within ~3 s, never hang on "Loading…" and never show Ready.
2. Toggling repeatedly fast: the switch must end showing the real rfkill state, not the last click; requests coalesce in the worker.
3. `rfkill` fails (no ACL, missing binary): the error text shows in red; the switch stays at the read state.
4. Window left open for hours, then refocused after Matt toggled from elsewhere (`rfkill` in a terminal): refocus refreshes (rate-limited 10 s).
5. Adapter unplugged / no Bluetooth rfkill entry: panel says "No Bluetooth adapter", switch hidden; bar hides the icon.

---

### Task 1: Scaffold the window

**Files:**
- Create: `Cargo.toml`, `.gitignore` (`/target`), `src/main.rs`, `src/lock.rs`, `src/sway_focus.rs`, `src/theme.rs`, `src/ui.rs`, `scripts/bluetooth-panel-toggle`, `README.md`

**Interfaces:**
- Produces: `ui::App::new(cc: &eframe::CreationContext) -> App`, `ui::WIDTH: f32 = 380.0`, `ui::HEIGHT: f32`.

- [ ] **Step 1:** Copy `lock.rs`, `sway_focus.rs`, `theme.rs` verbatim from `~/widgets/power-button/src/`; `main.rs` from power-button with `power-button`→`bluetooth-panel`, `Power`→`Bluetooth`, `mod power`→ (none yet). Delete palette colours unused at the end (Task 4) to stay warning-free.
- [ ] **Step 2:** `src/ui.rs`: App with power-button's `tick` (blur close), Escape → close, `raw_input_hook`, blink off, and a panel drawing the heading "Bluetooth" and "Loading…".
- [ ] **Step 3:** `scripts/bluetooth-panel-toggle` = power-button's toggle with `APP_ID=me.olenik.bluetooth-panel` and the binary name.
- [ ] **Step 4:** Verify: `cargo build --release && cargo clippy --all-targets` warning-free; `timeout 5 target/release/bluetooth-panel; echo $?` prints `124` (window ran, no panic); launching twice: second exits `0` at once.
- [ ] **Step 5:** Commit `feat: scaffold bluetooth-panel window`.

### Task 2: `bt` module — rfkill, `bluetoothctl show`, status

**Files:**
- Create: `src/bt.rs` (pure + sysfs read, with `#[cfg(test)] mod tests`); fixtures already in `src/testdata/`.

**Interfaces:**
- Produces:
  - `pub struct Rfkill { pub soft: bool, pub hard: bool }` and `pub fn read_rfkill(root: &Path) -> Option<Rfkill>`: first `root/*/type == "bluetooth"` entry (sorted by name), reading `soft`/`hard` (`"1"` = blocked). Unreadable entries skipped.
  - `pub struct Adapter { pub alias: String, pub powered: bool, pub power_state: String, pub le_adv: bool }` and `pub fn parse_show(out: &str) -> Option<Adapter>`: `None` without a `Controller ` line; `le_adv` = `SupportedInstances` value in parens `> 0`; unknown lines ignored, never panics.
  - `pub enum Bluez { NotRunning, NoController, Adapter(Adapter) }`
  - `pub struct Snapshot { pub rfkill: Option<Rfkill>, pub bluez: Bluez }`
  - `pub enum Switch { Hidden, Disabled, Off, On }`, `pub enum Tone { Dim, Text, Warn, Bad, Good }`
  - `pub struct Status { pub switch: Switch, pub line: String, pub tone: Tone, pub power_button: bool }`
  - `pub fn status(s: &Snapshot, since_unblock: Option<Duration>) -> Status` — the spec's table, in its order. "Turning on…" when not powered and `since_unblock < 3 s`; otherwise "Adapter is off" with `power_button: true`. Line 2 text (`"{alias} · hci0"`) is the UI's job, not here.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn show_on_parses() { let a = parse_show(include_str!("testdata/show_on.txt")).unwrap();
    assert_eq!((a.alias.as_str(), a.powered, a.power_state.as_str(), a.le_adv), ("cachyos-x8664", true, "on", true)); }
#[test] fn show_blocked_parses() { let a = parse_show(include_str!("testdata/show_blocked.txt")).unwrap();
    assert_eq!((a.powered, a.power_state.as_str()), (false, "off-blocked")); }
#[test] fn show_garbage_is_none() { assert!(parse_show("").is_none()); assert!(parse_show("No default controller available\n").is_none()); }
#[test] fn rfkill_found_by_type() // temp dir with rfkill0 (wlan, soft 0) and rfkill3 (bluetooth, soft 1, hard 0) → Some(Rfkill{soft:true,hard:false})
#[test] fn rfkill_missing() // temp dir with only wlan → None
#[test] fn status_table() // one assert per row, in order:
//   rfkill None                      → Switch::Hidden, "No Bluetooth adapter", Bad
//   hard                              → Disabled, "Blocked by a hardware switch"
//   soft                              → Off, "Off", Dim
//   unblocked + NotRunning            → On, line contains "sudo systemctl enable --now bluetooth", Warn
//   unblocked + NoController          → On, "No Bluetooth adapter", Bad
//   unblocked + not powered, since 1s → On, "Turning on…", power_button false
//   unblocked + not powered, since 5s → On, "Adapter is off", power_button true
//   unblocked + not powered, None     → "Adapter is off", power_button true
//   powered, le_adv false             → On, contains "can't advertise", Warn
//   powered, le_adv true              → On, "● Ready for AirDrop", Good
#[test] fn soft_block_wins_over_bluez_state() // soft + Adapter(powered) → Off
```

- [ ] **Step 2:** `cargo test bt::` — FAIL (module missing).
- [ ] **Step 3:** Implement the interfaces above in `src/bt.rs`; temp dirs in tests under `std::env::temp_dir()` with a unique name, removed at the end.
- [ ] **Step 4:** `cargo test bt::` — PASS; clippy clean.
- [ ] **Step 5:** Commit `feat: rfkill and bluetoothctl status`.

### Task 3: Worker

**Files:**
- Create: `src/worker.rs`

**Interfaces:**
- Consumes: `bt::{read_rfkill, parse_show, Snapshot, Bluez}`.
- Produces:
  - `pub enum Req { Refresh, Set(bool), PowerOn }`
  - `pub enum Reply { Snapshot(Snapshot), Failed(String) }` (`Failed` = the command line + its stderr or "timed out")
  - `pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>)`: one thread; drains the channel before acting (a later `Set` wins over earlier ones; any `Refresh` is folded into the snapshot that follows an action); after every request sends a fresh `Snapshot`, then `ctx.request_repaint()`.
  - `fn run(argv: &[&str], timeout: Duration) -> Result<String, String>`: `LC_MESSAGES=C`, stdin null, poll `try_wait` every 20 ms, kill + reap on timeout → `Err("<argv> timed out")`; non-zero exit → `Err` with trimmed stderr (or `exit N`).
  - `fn snapshot() -> Snapshot`: `read_rfkill("/sys/class/rfkill")`; `systemctl is-active --quiet bluetooth` failing → `NotRunning`; else `bluetoothctl show` (3 s) → `parse_show` → `Adapter` or `NoController`.
  - Actions: `Set(b)` → `rfkill unblock|block bluetooth`; `PowerOn` → `bluetoothctl power on`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn run_ok() { assert_eq!(run(&["echo", "hi"], Duration::from_secs(1)).unwrap(), "hi\n"); }
#[test] fn run_fails_with_stderr() { let e = run(&["sh", "-c", "echo boom >&2; exit 3"], Duration::from_secs(1)).unwrap_err(); assert!(e.contains("boom")); }
#[test] fn run_times_out() { let t = Instant::now(); let e = run(&["sleep", "10"], Duration::from_millis(200)).unwrap_err();
    assert!(e.contains("timed out")); assert!(t.elapsed() < Duration::from_secs(2)); }
#[test] fn run_missing_binary() { assert!(run(&["no-such-binary-xyz"], Duration::from_secs(1)).is_err()); }
#[test] fn coalesce_keeps_last_set() // coalesce(vec![Set(true), Refresh, Set(false)]) == Some(Set(false)); coalesce(vec![Refresh, Refresh]) == Some(Refresh); coalesce(vec![PowerOn, Refresh]) == Some(PowerOn)
#[test] #[ignore] fn live_snapshot_matches_tools() // snapshot() vs `rfkill list bluetooth` (Soft blocked yes/no) and `bluetoothctl show` (Powered)
```

- [ ] **Step 2:** `cargo test worker::` — FAIL.
- [ ] **Step 3:** Implement; `fn coalesce(reqs: Vec<Req>) -> Option<Req>` is the pure drain rule (last action wins; `Refresh` only if no action).
- [ ] **Step 4:** `cargo test worker::` PASS; `cargo test -- --ignored live_snapshot` PASS on the machine.
- [ ] **Step 5:** Commit `feat: worker runs rfkill and bluetoothctl off the UI thread`.

### Task 4: Panel UI

**Files:**
- Modify: `src/ui.rs`, `src/main.rs` (`mod bt; mod worker;`), `src/theme.rs` (drop unused colours)

**Interfaces:**
- Consumes: `worker::{spawn, Req, Reply}`, `bt::{status, Status, Switch, Tone, Bluez}`.
- Produces: `fn refocus_due(last: Option<Instant>, now: Instant) -> bool` (true if `None` or ≥ 10 s), `fn follow_ups(at: Instant) -> [Instant; 2]` (`at + 1 s`, `at + 3 s`).

- [ ] **Step 1: Failing tests** in `ui.rs`: `refocus_due(None, t)`; `!refocus_due(Some(t), t + 9 s)`; `refocus_due(Some(t), t + 10 s)`; `follow_ups(t) == [t + 1 s, t + 3 s]`.
- [ ] **Step 2:** `cargo test ui::` FAIL; implement the two fns; PASS.
- [ ] **Step 3:** Layout (spec sketch): row 1 "Bluetooth" + a toggle switch on the right (egui toggle drawn like wifi-panel's radio switch; `Hidden` → not drawn; `Disabled` → drawn off, not clickable); row 2 dim `"{alias} · hci0"` when `Bluez::Adapter`, else empty; row 3 the status line coloured by `Tone` (Dim→OVERLAY0, Text→TEXT, Warn→YELLOW, Bad→RED, Good→GREEN) plus a "Power on" button when `power_button`. A `Reply::Failed` replaces the line in red until the next action.
- [ ] **Step 4:** Behaviour: send `Refresh` on start ("Loading…" until the first snapshot). Clicking the switch sends `Set(!on)`, records `unblocked_at` when turning on, and schedules `follow_ups` (store the instants; in `logic`, when one passes send `Refresh`; `request_repaint_after` only until the last follow-up). On gaining focus, if `refocus_due`, send `Refresh`. Switch shows the snapshot, never the click.
- [ ] **Step 5:** Verify: `cargo test`, clippy clean, `cargo build --release`. Launch `timeout 6 target/release/bluetooth-panel` runs without panic; `top -b -n 3 -d 2 -p $(pgrep bluetooth-panel)` shows ~0 % CPU while idle.
- [ ] **Step 6:** Commit `feat: bluetooth-panel UI`.

### Task 5: Install and wire into sway

**Files:**
- Modify: `~/.dotfiles/config/sway/config` (re-read first; Matt may have uncommitted edits; change only these lines), `~/.dotfiles/docs/linux-desktop/README.md`, `README.md` (this repo)

- [ ] **Step 1:** `cargo install --path . --root ~/.local && install -m755 scripts/bluetooth-panel-toggle ~/.local/bin/`.
- [ ] **Step 2:** Add after the power-button rule: `for_window [app_id="me.olenik.bluetooth-panel"] floating enable, sticky enable, resize set 380 <HEIGHT>, move position <X> 0` with a `# shortcut:` comment naming the single 5120×1440 output, matching the neighbouring rules' style (X used only when opened by key; statusbar re-places it).
- [ ] **Step 3:** `sway -C -c ~/.dotfiles/config/sway/config` passes; `swaymsg reload` (pick the working socket from `/run/user/1000/sway-ipc.*.sock`).
- [ ] **Step 4:** Docs: tools table row, window-rules row, and add bluetooth-panel to the "Opened by clicking the statusbar" list in `docs/linux-desktop/README.md`; repo `README.md` like power-button's (what it is, opening, build/install, tests incl. `--ignored`).
- [ ] **Step 5:** Headless check: `~/widgets/statusbar/scripts/headless start; eval "$(… env)"`; run `~/.local/bin/bluetooth-panel-toggle`; `swaymsg -t get_tree` shows the window floating at 380×HEIGHT; `grim` screenshot looks right (three lines, status coloured); run the toggle again → window gone; `headless stop`.
- [ ] **Step 6:** Commit (widget repo only) `feat: install script and sway wiring notes`.

### Task 6: statusbar Bluetooth item

**Files (in `~/widgets/statusbar`):**
- Modify: `src/model.rs` (`Bt`, `Update::Bluetooth`, `BarState.bt`), `src/net.rs` (`bt_state`, send in `spawn_worker` loop), `src/ui.rs` (apply update; draw item right after the net items), `src/actions.rs` (`bluetooth_panel` + test)

**Interfaces:**
- Produces: `pub enum Bt { #[default] Hidden, Off, On }` (derive like `Net`); `Update::Bluetooth(Bt)`; `pub fn bt_state(root: &Path) -> Bt` in `net.rs` — first `type == "bluetooth"` entry, `On` iff `soft` and `hard` are both `0`, `Hidden` if none (comment: "Copied from bluetooth-panel/src/bt.rs `read_rfkill`", as net.rs does for wifi-panel); `pub fn bluetooth_panel(center: f32, right: f32) -> Action` = `popup("bluetooth-panel", &[], center, right)`.

- [ ] **Step 1: Failing tests:** in `net.rs`, `bt_state` over temp dirs: bluetooth soft 0 hard 0 → `On`; soft 1 → `Off`; hard 1 → `Off`; only wlan → `Hidden`. In `actions.rs`, add `assert_eq!(bluetooth_panel(1.0, 2.0), pop(&["/home/matt/.local/bin/bluetooth-panel-toggle"], "me.olenik.bluetooth-panel"));` to the existing test.
- [ ] **Step 2:** `cargo test` FAIL; implement; the net loop sends `Update::Bluetooth` only when it changed (same `last` pattern); ui draws `"\u{f00af}"` (󰂯) in TEXT for `On`, `"\u{f00b2}"` (󰂲) in DIM for `Off`, nothing for `Hidden`, with `sep(ui)` like the net items; click → `actions::bluetooth_panel(r.rect.center().x, right)`. Add the `# shortcut:` comment from the spec (5 s poll; `rfkill event` if the lag bothers Matt).
- [ ] **Step 3:** `cargo test`, `cargo clippy --all-targets` clean, `cargo build --release`.
- [ ] **Step 4:** Headless check per `~/widgets/statusbar/AGENTS.md`, **with a private session bus** for the bar (it would otherwise take the live tray's StatusNotifierWatcher role): start, screenshot the bar, find the icon's x, `click` it → panel appears under it; click again → gone; `stop`.
- [ ] **Step 5:** Commit in statusbar: `feat: Bluetooth item opens bluetooth-panel`. Update `docs/linux-desktop/README.md` bar-items table (dotfiles; not committed).
- [ ] **Step 6:** Ask Matt before `cargo install` of statusbar and restarting his live bar.

### Hand-off checklist for Matt (not claimed by the builder)

- Icon placement and look next to the network item; panel under it.
- Switch on → "Turning on…" → "● Ready for AirDrop" within ~1 s; bar icon catches up within 5 s.
- `owly send --url https://example.com` to his phone while Ready; then switch off.
- Escape closes; clicking elsewhere closes (click-to-focus); clicking the icon again closes.
