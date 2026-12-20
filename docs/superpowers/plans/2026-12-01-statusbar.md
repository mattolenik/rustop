# statusbar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A persistent egui top bar for sway that reaches parity with Matt's yambar bar and adds scratchpad app icons with live thumbnail previews on hover.

**Architecture:** One binary. Pure data modules (sway model, /proc parsing, nmcli/pactl parsing, clock, icon lookup, actions) are tested without a display. Worker threads feed `Update`s through `calloop::channel`s into a single calloop event loop on the main thread. That loop owns the sctk Wayland state (a layer surface for the bar, an xdg_popup for previews, ext-image-copy-capture sessions) and renders egui through egui_glow on EGL.

**Tech Stack:** Rust 2024; egui + egui_glow 0.38; smithay-client-toolkit 0.21.1 (with calloop); wayland-protocols 0.32 (ext capture bindings); khronos-egl 6 + wayland-egl 0.32; serde_json; resvg 0.46; libc.

**Spec:** `docs/superpowers/specs/2026-12-01-statusbar-design.md` (read it; this plan argues from it). Background: `docs/research/2026-12-01-renderer-backends.md`.

## Global Constraints

- Rust edition 2024. Install: `cargo install --path . --root ~/.local`.
- Dependencies are limited to the stack above. Any other crate needs a reason in its commit message.
- Single instance: exclusive `flock` on `$XDG_RUNTIME_DIR/statusbar.lock`; a second launch exits 0 silently. (Since 2026-12-10 the lock is per compositor, `statusbar-$WAYLAND_DISPLAY.lock`; see the spec.)
- Layer surface: namespace `statusbar`, layer Top, anchor top|left|right, width 0, height 48, exclusive zone 48, `KeyboardInteractivity::None`.
- Layout: left/right padding 17 px, 10 px between items. Font `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf`, sized to match yambar's `size=19` (fontconfig points). Background `#000000`.
- Palette: fg `cdd6f4`, dim `6c7086`, accent `89b4fa`, warn `f9e2af`, line `45475a`, urgent/power `f38ba8`, dark text on highlights `1e1e2e`.
- `eglSwapInterval(0)` always. Redraw only on input, a data change that alters visible text, the minute tick, or egui's own `repaint_delay`.
- Font atlas: set `RawInput.max_texture_side = Some(2048)` every frame.
- The UI thread never blocks on disk, subprocesses, sockets or parsing.
- External commands are spawned detached with null stdio and never waited on by the UI thread.
- No panics on data: every parser returns `Option`/`Result`; skip bad items.
- Hard-coded values (interfaces `wlan0`/`enp4s0`, single output, integer scale) each get a `shortcut:` comment naming the upgrade.
- Commits: conventional subjects (`feat:`, `fix:`, `test:`, `docs:`), each ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **sway restarts or its IPC socket drops.** The bar should keep showing the last state, reconnect with backoff, and refresh on reconnect. If the Wayland connection dies, it should exit cleanly. → Task 3 test `reconnects_after_socket_close`.
2. **A window is closed or un-scratchpadded while its preview is open.** The popup should close, and the capture session should be destroyed without panicking or leaking the buffer. → Task 12 step "toplevel closed mid-capture".
3. **Hostile titles and names:** a 2,000-character title, emoji/CJK, `\n`, or an SSID containing `:`. Titles truncate to 80 chars on a char boundary with no newlines, and SSIDs are unescaped. → Task 2 test `title_is_truncated_and_single_line`, Task 5 test `ssid_with_escaped_colon`.
4. **A data source is missing or broken:** no `pactl`, NetworkManager stopped, `nmcli` absent, unreadable `/proc` line. The affected item hides and the others keep updating. → Task 5 test `nmcli_failure_hides_wifi`, Task 6 test `pactl_garbage_is_none`.
5. **The bar is hidden behind a fullscreen window while data keeps changing.** The event loop must never block in swap or present; the bar shows current data when it reappears. → Task 10 manual step "fullscreen cover test".

---

## File Structure

```
Cargo.toml
src/main.rs        lock, logging to stderr, build State, run event loop
src/lock.rs        copied verbatim from ~/widgets/sway-widget/assets/lock.rs
src/theme.rs       palette consts + fonts + visuals (egui only, no eframe)
src/model.rs       BarState and the item structs every module fills in (no logic)
src/sway/mod.rs    pub use; Update::Sway producer (worker)
src/sway/ipc.rs    i3-ipc framing (pure) + blocking Conn (socket)
src/sway/tree.rs   JSON → Workspaces / mode / title / scratchpad (pure)
src/sys.rs         /proc/stat CPU delta, /proc/meminfo mem+swap (pure + reader)
src/net.rs         nmcli/sysfs parsing → NetState (pure + poll fn)
src/volume.rs      pactl parsing → Volume (pure) + subscribe worker
src/clock.rs       format + seconds-to-next-minute (pure, libc localtime_r/strftime)
src/actions.rs     Action enum → argv (pure) + spawn_detached
src/icons.rs       app_id → icon path (pure over roots) + rasterise → egui::ColorImage
src/workers.rs     spawns all workers; one calloop::channel::Sender<Update>
src/ui.rs          draws the bar from BarState; returns Vec<Action>; hover target
src/wl/mod.rs      App state: sctk delegates, layer surface, popup, calloop wiring
src/wl/gl.rs       EGL display/context/surface via khronos-egl + wayland-egl; egui_glow Painter
src/wl/input.rs    sctk pointer events → egui::Event (pure mapping)
src/wl/capture.rs  ext-image-copy-capture session state machine (shm, then dma-buf)
tests/fixtures/    sway JSON samples (tree.json, workspaces.json), /proc samples
```

`model.rs` holds the shared types so pure modules don't depend on each other:

```rust
pub struct Workspace { pub name: String, pub focused: bool, pub visible: bool, pub urgent: bool }
pub struct ScratchWin { pub con_id: i64, pub app_id: String, pub title: String,
                        pub shown: bool, pub ft_ident: Option<String> }
pub struct SwayState { pub workspaces: Vec<Workspace>, pub mode: String,
                       pub title: Option<String>, pub scratch: Vec<ScratchWin> }
pub struct Mem { pub used_gib: f32, pub total_gib: f32, pub swap_used_gib: f32 }
pub enum Net { Wifi { ssid: String, signal: u8 }, WifiOffline, Wired, Hidden }
pub struct Volume { pub percent: u32, pub muted: bool }
pub struct BarState { pub sway: SwayState, pub cpu: Option<u8>, pub mem: Option<Mem>,
                      pub net: Vec<Net>, pub volume: Option<Volume>, pub clock: (String, String) }
pub enum Update { Sway(SwayState), Cpu(u8), Mem(Mem), Net(Vec<Net>), Volume(Option<Volume>), Tick }
```

Derive `Debug, Clone, PartialEq, Default` where they apply. For `Net`, the default is `Hidden`.

---

### Task 1: Scaffold, lock, theme, model

**Files:** Create `Cargo.toml`, `.gitignore` (already present: `/target`), `src/main.rs`, `src/lock.rs`, `src/theme.rs`, `src/model.rs`.

**Interfaces:**
- Produces: `lock::acquire(&Path) -> io::Result<Option<File>>`; `theme::{TEXT, DIM, ACCENT, WARN, LINE, URGENT, DARK, BG}: egui::Color32`; `theme::apply(&egui::Context)`; all `model` types above.

- [ ] **Step 1:** Write `Cargo.toml`: package `statusbar`, edition 2024, and these dependencies:
  - `egui = "0.38"`
  - `egui_glow = "0.38"`
  - `smithay-client-toolkit = { version = "0.21.1", features = ["calloop"] }`
  - `wayland-client = "0.31"`
  - `wayland-backend = { version = "0.3", features = ["client_system"] }`
  - `wayland-protocols = { version = "0.32", features = ["client", "staging"] }`
  - `khronos-egl = { version = "6", features = ["dynamic"] }`
  - `wayland-egl = "0.32"`
  - `serde_json = "1"`
  - `resvg = { version = "0.46", default-features = false }`
  - `libc = "0.2"`

  Set `[profile.release] strip = true`. Check exact feature names against `~/.cargo/registry/src/*/<crate>/Cargo.toml`.
- [ ] **Step 2:** Copy `~/widgets/sway-widget/assets/lock.rs` verbatim. Write `theme.rs` adapted from `assets/theme.rs`:
  - Import `egui` directly, not through eframe.
  - Keep only the colours in Global Constraints. Name them as in the Interfaces block (`DARK` = `1e1e2e`, `BG` = black).
- [ ] **Step 3:** Write `model.rs` exactly as in File Structure. In `main.rs`:
  - Acquire the lock. If it's taken, exit 0.
  - Then print `statusbar: scaffold` and exit (replaced in Task 10).
- [ ] **Step 4:** Run `cargo test` and expect `second_acquire_is_refused ... ok`. Run `cargo clippy --all-targets` and expect no warnings; `#[allow(dead_code)]` on `model` is fine until Task 11.
- [ ] **Step 5:** Commit `feat: scaffold statusbar crate`.

### Task 2: sway tree → SwayState

**Files:** Create `src/sway/tree.rs`, `src/sway/mod.rs`, `tests/fixtures/tree.json`, `tests/fixtures/workspaces.json`.

**Interfaces:**
- Produces:
  - `tree::workspaces(json: &serde_json::Value) -> Vec<Workspace>`
  - `tree::focused_title(tree: &Value) -> Option<String>`
  - `tree::scratch(tree: &Value) -> Vec<ScratchWin>`
  - `tree::stable_order(prev: &[ScratchWin], now: Vec<ScratchWin>) -> Vec<ScratchWin>`

Fixtures: capture the real data with `swaymsg -t get_tree` and `-t get_workspaces`, after moving one window to the scratchpad and showing another. Then hand-edit them down to about 3 windows, plus one con under `__i3_scratch` (hidden, `scratchpad_state: "fresh"`) and one floating con on a workspace with `scratchpad_state: "changed"` (shown). The fixture shape from the yambar test in this repo's history is fine: ids 50 (firefox, hidden), 60 (foot, tiled, `none`), 70 (class `Signal`, shown).

- [ ] **Step 1:** Write the failing tests in `tree.rs`:
  - `scratch_finds_hidden_and_shown`: `scratch(&fixture)` gives ids `[50, 70]` with `shown == [false, true]`. App ids are `"firefox"` and `"Signal"`; fall back to `window_properties.class` when `app_id` is null.
  - `non_scratch_windows_excluded`: id 60 is absent.
  - `stable_order_keeps_first_appearance`: `prev = [A, B]`, `now = [B, A, C]` gives `[A, B, C]`. A window missing from `now` is dropped.
  - `workspaces_flags`: from `workspaces.json`, the names are in native order and the flags match the fixture.
  - `title_is_truncated_and_single_line`: a con with a 2,000-char title containing `\n` and emoji, focused. The result has 80 `char`s or fewer and contains no `\n`. Replace newlines with spaces, then truncate on a char boundary and append `…`, counting `…` in the 80.
  - `focused_title_none_when_workspace_focused`: when no con is focused, the result is `None`.
- [ ] **Step 2:** Run `cargo test sway::tree` and confirm the tests fail to compile or fail.
- [ ] **Step 3:** Implement the four functions. How each one works:
  - **`scratch`:** walk `nodes` and `floating_nodes` recursively. A window counts when `type` is `"con"` or `"floating_con"` and `scratchpad_state` is present and not `"none"`. It is hidden when it has an ancestor named `__i3_scratch`. Copy `foreign_toplevel_identifier` into `ft_ident`.
  - **`focused_title`:** take the focused con's `name`.
  - **`workspaces`:** read each workspace's `name`, `focused`, `visible` and `urgent`.
- [ ] **Step 4:** Run `cargo test sway::tree` and expect all tests to pass.
- [ ] **Step 5:** Commit `feat: parse sway tree into bar state`.

### Task 3: sway IPC client + worker

**Files:** Create `src/sway/ipc.rs`; modify `src/sway/mod.rs`.

**Interfaces:**
- Consumes: Task 2 functions.
- Produces:
  - `ipc::encode(kind: u32, payload: &[u8]) -> Vec<u8>`
  - `ipc::decode_header(buf: &[u8; 14]) -> Option<(u32 /*len*/, u32 /*kind*/)>`
  - `ipc::Conn::connect(path: &Path) -> io::Result<Conn>`
  - `Conn::request(&mut self, kind: u32, payload: &str) -> io::Result<(u32, Vec<u8>)>`
  - `Conn::read_event(&mut self) -> io::Result<(u32, Vec<u8>)>`
  - `sway::spawn_worker(tx: calloop::channel::Sender<Update>)`
  - `sway::Commander::new() -> Commander` and `Commander::run(&self, cmd: String)`. Commands are sent over their own connection on a dedicated thread, with mpsc input; the caller never blocks.

Constants: magic `b"i3-ipc"`, little-endian u32 length then u32 type. Message types used: `RUN_COMMAND=0`, `GET_WORKSPACES=1`, `SUBSCRIBE=2`, `GET_TREE=4`. Event bit `0x8000_0000`. Subscribe payload `["workspace","window","mode"]`. Mode events carry `{"change": "<mode>"}`.

- [ ] **Step 1:** Write the failing tests:
  - `encode_roundtrip`: `encode(4, b"")` is 14 bytes, starts with `i3-ipc`, and `decode_header` gives `(0, 4)`.
  - `decode_rejects_bad_magic`: returns `None`.
  - `reconnects_after_socket_close`:
    - Create a `UnixListener` in a temp dir, and point the worker at it with an internal `spawn_worker_at(path, tx, backoff: Duration)`.
    - The fake server answers `SUBSCRIBE` with `{"success":true}`, `GET_WORKSPACES` with `[]` and `GET_TREE` with the fixture, then closes.
    - On reconnect it answers again.
    - The test asserts that two `Update::Sway` values arrive within 2 s, using a backoff of 50 ms.
- [ ] **Step 2:** Run `cargo test sway::ipc` and confirm the tests fail.
- [ ] **Step 3:** Implement. Socket path: `$SWAYSOCK`, or else `sway --get-socketpath` once at start. The worker loop:
  1. Connect a query connection and an event connection, and subscribe.
  2. Send an initial snapshot.
  3. Run `read_event`. Mode events update the mode. Workspace and window events re-query `GET_WORKSPACES` and `GET_TREE`, run Task 2 with `stable_order` against the previous snapshot, then `tx.send(Update::Sway(..))`.
  4. On any io error, sleep with backoff (start at 200 ms, double, cap at 5 s) and restart.

  The worker exits when `tx.send` fails.
- [ ] **Step 4:** Run `cargo test sway`. Also add an `#[ignore]` test `live_snapshot` that connects to the real `$SWAYSOCK` and prints the workspace count. Run it with `cargo test live_snapshot -- --ignored --nocapture` and expect a number of 1 or more.
- [ ] **Step 5:** Commit `feat: sway IPC worker with reconnect`.

### Task 4: CPU and memory

**Files:** Create `src/sys.rs`, `tests/fixtures/meminfo`.

**Interfaces:**
- Produces:
  - `sys::CpuTimes::parse(stat: &str) -> Option<CpuTimes>`, from the first `cpu ` line
  - `CpuTimes::usage_since(&self, prev: &CpuTimes) -> u8`, a 0–100 integer
  - `sys::parse_meminfo(s: &str) -> Option<Mem>`
  - `sys::spawn_worker(tx)`: every 2 s it reads both files and sends `Cpu` and `Mem` only when the values changed

- [ ] **Step 1:** Write the failing tests:
  - `cpu_usage`:
    - `prev = "cpu  100 0 100 800 0 0 0 0 0 0"`
    - `now = "cpu  150 0 150 900 0 0 0 0 0 0"`
    - The busy delta is 100 and the total delta is 200, so the result is `50`.
    - Idle counts `idle + iowait` (fields 4 and 5).
  - `cpu_zero_delta_is_zero`: identical samples give `0`, with no division by zero.
  - `meminfo_matches_memswap_sh`, with fixture `MemTotal: 32768000 kB`, `MemAvailable: 16384000 kB`, `SwapTotal: 8388608 kB`, `SwapFree: 7340032 kB`. Expected values, using GiB = kB / 1048576:
    - `used_gib` ≈ 15.625
    - `total_gib` ≈ 31.25
    - `swap_used_gib` = 1.0
  - `meminfo_missing_field_is_none`.
- [ ] **Step 2:** Run `cargo test sys` and confirm the tests fail.
- [ ] **Step 3:** Implement. The worker keeps the previous `CpuTimes`; the first sample sends nothing for CPU.
- [ ] **Step 4:** Run `cargo test sys` and expect the tests to pass.
- [ ] **Step 5:** Commit `feat: cpu and memory sampling`.

### Task 5: Network

**Files:** Create `src/net.rs`.

**Interfaces:**
- Produces:
  - `net::parse_active_wifi(nmcli_out: &str, dev: &str) -> Option<(String, u8)>`
  - `net::signal_glyph(signal: u8) -> &'static str`
  - `net::spawn_worker(tx)`: polls every 5 s and sends `Update::Net(vec![wifi, wired])` on change

Data:
- `nmcli -t -f ACTIVE,SSID,SIGNAL,DEVICE device wifi list --rescan no`, with the locale handling copied from `~/widgets/wifi-panel/src/cmd.rs` `english_messages` and the terse splitting copied from `src/terse.rs` `split`. The line `yes:<ssid>:<signal>:wlan0` is the active network.
- Carrier: `/sys/class/net/enp4s0/carrier` == `"1"`.

This replaces the spec's `/proc/net/wireless` quality. nmcli's SIGNAL is already 0–100 like yambar's quality, and it arrives in the same call as the SSID.

Glyphs: ≥75 `󰤨`, ≥50 `󰤥`, ≥25 `󰤢`, otherwise `󰤟`. Offline is `󰤮`, wired is `󰈀`.

- [ ] **Step 1:** Write the failing tests:
  - `active_line_parsed`: `"no:Other:40:wlan0\nyes:Lakeside:65:wlan0\n"` gives `Some(("Lakeside", 65))`.
  - `ssid_with_escaped_colon`: `r"yes:a\:b:70:wlan0"` gives `("a:b", 70)`.
  - `no_active_is_none`.
  - `glyph_thresholds`: `75→󰤨`, `74→󰤥`, `50→󰤥`, `25→󰤢`, `24→󰤟`.
  - `nmcli_failure_hides_wifi`: an internal `wifi_state(Result<String, String>) -> Net` maps `Err` to `Net::Hidden`, and `Ok` with no active line to `Net::WifiOffline`.
- [ ] **Step 2:** Run `cargo test net` and confirm the tests fail.
- [ ] **Step 3:** Implement. Add `// shortcut: interface names hard-coded (wlan0, enp4s0); enumerate /sys/class/net if hardware changes`.
- [ ] **Step 4:** Run `cargo test net` and expect the tests to pass.
- [ ] **Step 5:** Commit `feat: network status`.

### Task 6: Volume

**Files:** Create `src/volume.rs`.

**Interfaces:**
- Produces:
  - `volume::parse_volume(s: &str) -> Option<u32>`, which takes the first `NN%`
  - `volume::parse_mute(s: &str) -> Option<bool>`
  - `volume::is_relevant_event(line: &str) -> bool`, true for `on sink` and `on server`
  - `volume::spawn_worker(tx)`

Live formats on this machine:
- `Volume: front-left: 16381 /  25% / -36.13 dB,   front-right: …`
- `Mute: no`
- Subscribe lines look like `Event 'change' on sink #56`.

- [ ] **Step 1:** Write the failing tests:
  - `volume_first_percent`: the line above gives `25`.
  - `mute_yes_no`.
  - `relevant_events`: sink yes, `on server` yes, `on source-output` no.
  - `pactl_garbage_is_none`: `""` and `"Failed to get…"` give `None`.
- [ ] **Step 2:** Run `cargo test volume` and confirm the tests fail.
- [ ] **Step 3:** Implement the worker:
  1. Do the initial read.
  2. Spawn `pactl subscribe` with stdout piped, and read lines.
  3. On a relevant event, re-run both `get-sink-*` calls and send `Update::Volume(Some(v))` on change.
  4. If `pactl` is missing or the read fails, send `Volume(None)`, wait 5 s, and restart.
  5. Kill the child when the worker ends.
- [ ] **Step 4:** Run `cargo test volume` and expect the tests to pass.
- [ ] **Step 5:** Commit `feat: volume via pactl`.

### Task 7: Clock

**Files:** Create `src/clock.rs`.

**Interfaces:**
- Produces:
  - `clock::now_strings() -> (String, String)`: `("Mon Dec 01", "13:51")`, using `localtime_r` + `strftime` with `"%a %b %d"` and `"%H:%M"`
  - `clock::secs_to_next_minute(epoch_secs: u64) -> u64`

- [ ] **Step 1:** Write the failing tests:
  - `next_minute`: `secs_to_next_minute(120)` is `60`, `(121)` is `59`, and `(179)` is `1`.
  - `format_shape`: the date matches `^[A-Z][a-z]{2} [A-Z][a-z]{2} \d{2}$` and the time matches `^\d{2}:\d{2}$`. Check the character classes by hand; don't add a regex crate.
- [ ] **Step 2:** Run `cargo test clock` and confirm the tests fail.
- [ ] **Step 3:** Implement. The minute tick is a calloop `Timer` owned by Task 10/11; nothing here spawns threads.
- [ ] **Step 4:** Run `cargo test clock` and expect the tests to pass.
- [ ] **Step 5:** Commit `feat: clock formatting`.

### Task 8: Actions

**Files:** Create `src/actions.rs`.

**Interfaces:**
- Produces:
  - `enum Action { Sway(String), Exec(Vec<String>) }`
  - `actions::spawn_detached(argv: &[String])`: `Command` with null stdio and `process_group(0)`, child reaped on a throwaway thread
  - the constructors below, with these exact outputs:

| Constructor | Result |
|---|---|
| `apps()` | `Exec(["rofi","-show","combi"])` |
| `ws_switch(name)` | `Sway("workspace \"<name>\"")` |
| `ws_move_here(name)` | `Sway("move container to workspace \"<name>\"")` |
| `ws_prev()` / `ws_next()` | `Sway("workspace prev_on_output")` / `next_on_output` |
| `ws_new(take: bool)` | `Exec(["/home/matt/.config/sway/scripts/new-workspace.sh"(, "move")])` |
| `scratch_click(w: &ScratchWin)` | hidden: `Sway("[con_id=N] scratchpad show")`; shown: `Sway("[con_id=N] focus")` |
| `scratch_restore(w)` | hidden: `Sway("[con_id=N] scratchpad show, floating disable")`; shown: `Sway("[con_id=N] floating disable")` |
| `wifi_panel()` | `Exec(["/home/matt/.local/bin/wifi-panel-toggle"])` |
| `activity(kind: &str)` | `Exec(["/home/matt/.local/bin/activity-monitor-toggle", kind])` |
| `mute_toggle()` | `Exec(["pactl","set-sink-mute","@DEFAULT_SINK@","toggle"])` |
| `vol_step(up: bool)` | `Exec(["pactl","set-sink-volume","@DEFAULT_SINK@","+5%"/"-5%"])` |
| `calendar()` | `Exec(["/home/matt/.local/bin/fantical-toggle"])` |
| `power()` | `Exec(["/home/matt/.config/rofi/scripts/powermenu.sh"])` |

Escape `"` and `\` in workspace names.

- [ ] **Step 1:** Write the failing test `table_matches_spec`, which asserts every row above, plus `workspace_name_quotes_escaped` (`a"b` becomes `workspace "a\"b"`).
- [ ] **Step 2:** Run `cargo test actions` and confirm the tests fail.
- [ ] **Step 3:** Implement. `Action::Sway` is dispatched through `sway::Commander` (Task 3), not `swaymsg`.
- [ ] **Step 4:** Run `cargo test actions` and expect the tests to pass.
- [ ] **Step 5:** Commit `feat: bar actions`.

### Task 9: App icons

**Files:** Create `src/icons.rs`.

**Interfaces:**
- Produces:
  - `icons::find_desktop(app_id: &str, app_dirs: &[PathBuf]) -> Option<PathBuf>`
  - `icons::icon_name(desktop: &str) -> Option<String>`, from `Icon=` in `[Desktop Entry]`
  - `icons::find_icon(name: &str, roots: &[PathBuf], themes: &[&str], size: u32) -> Option<PathBuf>`
  - `icons::load(path: &Path, size: u32) -> Option<egui::ColorImage>`
  - `icons::fallback_glyph(app_id: &str) -> &'static str`
  - `icons::spawn_loader(rx: mpsc::Receiver<String>, tx: calloop::channel::Sender<(String, Option<ColorImage>)>)`

Lookup order:
- **Desktop file:** file name `<app_id>.desktop` (case-insensitive), then any file whose `StartupWMClass` equals `app_id` (case-insensitive).
- **Icon:** if `Icon=` is an absolute path, use it. Otherwise search themes `["breeze", "hicolor"]` under roots `~/.local/share/icons` and `/usr/share/icons`. Prefer `scalable/` SVGs, then the nearest size ≥ the requested size, in `apps/` dirs. Search both layouts: `<theme>/<size>/apps/` for breeze and `<theme>/<NxN>/apps/` for hicolor. Then try `/usr/share/pixmaps/<name>.{svg,png}`.
- **Fallback glyphs** (from `config/yambar/scratchpad.sh`):

| app_id contains | Glyph |
|---|---|
| firefox, librewolf, zen | `󰈹` |
| chrom | `` |
| foot, kitty, alacritty, ghostty, wezterm, terminal | `` |
| code, codium | `󰨞` |
| thunar, nautilus, nemo, dolphin, files | `󰉋` |
| anything else | `󰣆` |

Rasterise:
- **SVG:** `resvg::usvg::Tree::from_data`, then render into a `size×size` `tiny_skia::Pixmap` scaled to fit.
- **PNG:** `resvg::tiny_skia::Pixmap::decode_png`, then scale. If `decode_png` isn't available with `default-features = false`, add the `png` crate and say why in the commit.
- Convert premultiplied RGBA with `egui::ColorImage::from_rgba_premultiplied`.
- Icon size is 24 px, adjusted in Task 11.

- [ ] **Step 1:** Write the failing tests. Each builds a temp tree: `apps/firefox.desktop`, `apps/org.foo.Bar.desktop` with `StartupWMClass=bar`, and `icons/hicolor/48x48/apps/firefox.png` (a 1×1 PNG written from bytes). The tests:
  - `desktop_by_filename`
  - `desktop_by_wmclass` (`"Bar"` finds `org.foo.Bar.desktop`)
  - `icon_name_from_entry`
  - `icon_found_in_hicolor`
  - `missing_icon_none`
  - `load_png_resizes_to_24`: `load` returns `size == [24, 24]`
  - `load_svg`: a small inline SVG string written to temp gives `[24, 24]`
  - `broken_svg_is_none`
  - `fallback_table`
  - an `#[ignore]` `live_icons_resolve`: `firefox`, `signal` and `herdr-app` all resolve to existing paths on this machine
- [ ] **Step 2:** Run `cargo test icons` and confirm the tests fail.
- [ ] **Step 3:** Implement. The loader thread caches by app_id; the UI asks once per new app_id.
- [ ] **Step 4:** Run `cargo test icons`, then `cargo test live_icons_resolve -- --ignored`, and expect both to pass.
- [ ] **Step 5:** Commit `feat: app icon lookup and rasterising` (name resvg in the body).

### Task 10: Wayland layer surface + EGL + egui render loop

**Files:** Create `src/wl/mod.rs`, `src/wl/gl.rs`, `src/wl/input.rs`; modify `src/main.rs`.

**Interfaces:**
- Consumes: `theme::apply`.
- Produces:
  - `wl::run(draw: impl FnMut(&egui::Context, &mut wl::Frame) + 'static, updates: calloop::channel::Channel<Update>, on_update: impl FnMut(Update) -> bool /*changed*/) -> Result<(), String>`
  - `struct Frame { pub hover_rect: Option<(egui::Rect, i64 /*con_id*/)> }`, which the bar UI fills so the popup can be placed later
  - `input::pointer_to_egui(ev: &sctk::seat::pointer::PointerEvent) -> Vec<egui::Event>`

  Task 11 replaces the placeholder draw closure.

- [ ] **Step 1:** Write the failing tests in `input.rs`. They cover the pure mapping, built from sctk's `PointerEventKind` values:
  - `motion_maps_to_pointer_moved`
  - `button_272_is_primary`, `273_secondary`
  - `leave_is_pointer_gone`
  - `axis_value120_to_mouse_wheel_lines`: `value120 = 120` vertical becomes `MouseWheel { unit: Line, delta: (0, -1) }`, sign matching egui's convention (wheel down = negative y)
  - `continuous_axis_to_points`

  Reference: wayapp `src/egui/egui_input_handler.rs`.
- [ ] **Step 2:** Run `cargo test wl::input` and confirm the tests fail.
- [ ] **Step 3:** Implement `input.rs`, then `gl.rs`:
  - EGL display from the `wl_display` pointer (`EGL_PLATFORM_WAYLAND_KHR`).
  - Config RGBA8888 with `EGL_OPENGL_ES3_BIT`, context ES 3.0.
  - `wayland_egl::WlEglSurface` sized to the configure size; `eglSwapInterval(0)`.
  - `egui_glow::Painter::new(Arc<glow::Context>, "", None, false)`.
  - Clear to `#000000`.
- [ ] **Step 4:** Implement `wl/mod.rs`:
  - An sctk `App` with `CompositorState`, `LayerShell`, `SeatState`, `OutputState`, `ShmState`, `RegistryState`, using the delegates for each.
  - The layer surface as in Global Constraints.
  - Draw only after the first configure, on resize via `wl_egl_surface.resize`, and on `closed` (recreate).
  - The loop:
    1. `calloop::EventLoop` with `WaylandSource`.
    2. Insert the updates `Channel`. If `on_update` returns `true`, mark dirty.
    3. Add a minute `Timer` using `clock::secs_to_next_minute` that pushes `Update::Tick`.
    4. When dirty, call `ctx.run_ui(raw_input, …)` with `max_texture_side = Some(2048)`, `pixels_per_point = 1.0` and the surface's buffer scale, then `paint_and_update_textures`, then `swap_buffers`.
    5. If `FullOutput.viewport_output[ROOT].repaint_delay` is finite, arm a calloop `Timer` for it.
  - The Wayland connection erroring ends `run` with `Ok(())`.
  - Add a `shortcut:` comment for single output and integer scale.
- [ ] **Step 5:** In `main.rs`, run `wl::run` with a placeholder draw: a left label `statusbar` and a right label with the clock. Build, then do a brief live check:

  Run: `cargo build --release && (timeout 10 ./target/release/statusbar; echo rc=$?)`

  Expected: the bar shows at the top under yambar, since both reserve space. It exits at the timeout with no panic.

  Log time to first frame on stderr once.
- [ ] **Step 6: Fullscreen cover test (Review Focus 5).**
  1. Ask Matt before driving his desktop.
  2. Run the bar with a 1 s test-only `Update::Tick` override (`STATUSBAR_TICK_MS=1000`).
  3. Make a window fullscreen for 10 s, then exit fullscreen.
  4. Expected: during the 10 s, the bar's stderr keeps logging "frame N" for each tick (no hang). The clock is current after exit.

  If the log stops while the bar is covered, stop and report: the swap interval or frame callback handling is wrong. Remove the override after.
- [ ] **Step 7:** Run `cargo clippy --all-targets` and expect it clean. Commit `feat: layer-shell surface with egui_glow rendering`.

### Task 11: Bar UI + workers wiring

**Files:** Create `src/ui.rs`, `src/workers.rs`; modify `src/main.rs`.

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `ui::bar(ui: &mut egui::Ui, s: &BarState, icons: &HashMap<String, egui::TextureHandle>, frame: &mut wl::Frame) -> Vec<Action>`
  - `ui::apply(s: &mut BarState, u: Update) -> bool`, which returns `true` when visible state changed
  - `ui::format_mem(m: &Mem) -> (String, String)`: `("  15.6/31.2G", "󰓡 1.0G")`, one decimal
  - `ui::swap_color(m: &Mem) -> Color32`: WARN if `swap_used_gib > 0.0`, otherwise DIM
  - `workers::spawn_all(tx: calloop::channel::Sender<Update>)`

Layout follows the spec's item table exactly, in left-to-right order. Specifics:
- **Separator:** `│` in LINE, with the 10 px gaps.
- **Workspace chips:** ` {name} `.
  - Focused: DARK on ACCENT.
  - Urgent: DARK on URGENT.
  - Visible but unfocused: TEXT on LINE.
  - Other: DIM.
  - Mode `  {mode}` in WARN unless it's `default`.
- **Scratchpad group:** shown only when `scratch` is non-empty. A `│`, then one 24 px icon per window, or its fallback glyph until the icon loads.
  - Shown windows get an ACCENT underline, 2 px.
  - Hovering sets `frame.hover_rect`.
- **Title:** `│` then the title.
- **Right side:** right-aligned items, in order: net, CPU, mem, volume, clock, power.
- **Muted volume:** `󰝟  NN%` in DIM, with a 1 px DIM line through the vertical middle of the percentage text only.
- **Clicks:** primary maps to the left-click action and secondary to the right-click action. Scroll on a workspace chip gives `ws_prev`/`ws_next` (wheel up = prev). Scroll on the volume gives `vol_step(up)`.

- [ ] **Step 1:** Write the failing tests:
  - `apply_reports_change`: `Cpu(5)` then `Cpu(5)` gives `true`, then `false`.
  - `format_mem_one_decimal`.
  - `swap_color_rule`.
  - `clicks_map_to_actions`: a headless `egui::Context` with two passes. The first pass records each item's rect into a test hook. The second sends `PointerButton` press and release at the centre of the CPU item. The result contains `activity("cpu")`. Repeat for a secondary click on a workspace chip (`ws_move_here`) and a primary click on a hidden scratch window (`scratchpad show`).
  - `empty_scratch_draws_no_separator`: no scratch rect is recorded.
- [ ] **Step 2:** Run `cargo test ui` and confirm the tests fail.
- [ ] **Step 3:** Implement `ui.rs` and `workers.rs`. In `main.rs`:
  - Keep `BarState` and the icon texture cache.
  - Send each new `app_id` to the icon loader, and turn loaded images into textures on the UI thread with `ctx.load_texture`.
  - Dispatch `Action::Sway` through `Commander` and `Exec` through `spawn_detached`.
  - Clock strings refresh on `Tick` and at start.
- [ ] **Step 4:** Run `cargo test`, then compare visually:
  - Run: `cargo build --release && timeout 20 ./target/release/statusbar`, with yambar still running above it.
  - Expected: every item appears, and each one shows the same value as yambar's.
  - Ask Matt to compare font size and spacing against yambar, and adjust the font size until the text height matches.
- [ ] **Step 5:** Commit `feat: bar items, actions and workers`.

### Task 12: Hover preview popup with shm capture

**Files:** Create `src/wl/capture.rs`; modify `src/wl/mod.rs`, `src/ui.rs`.

**Interfaces:**
- Consumes: `Frame.hover_rect`, `ScratchWin.ft_ident`.
- Produces:
  - `capture::Capture::start(ft_ident: &str, globals…) -> Capture`
  - `Capture::poll(&mut self) -> CaptureState`, where `CaptureState` is `Pending`, `Frame(egui::ColorImage)`, `Failed` or `TimedOut`
  - `Capture::stop(self)`
  - `capture::downscale(img: &ColorImage, max_w: u32) -> ColorImage`, which halves repeatedly, then does a final box filter

Protocol chain:
1. `ext_foreign_toplevel_list_v1` handles: match `identifier` to `ft_ident`. sctk 0.21's `foreign_toplevel_list` module tracks them.
2. `ext_foreign_toplevel_image_capture_source_manager_v1.create_source(handle)`.
3. `ext_image_copy_capture_manager_v1.create_session(source, 0)`.
4. Wait for `buffer_size`, `shm_format` and `done`.
5. Allocate an shm `wl_buffer` (Argb8888/Xrgb8888) via sctk `SlotPool`.
6. `create_frame`, `attach_buffer`, `damage_buffer`, `capture`.
7. `ready` copies the frame into a `ColorImage` and downscales it to 400 px wide; then request the next frame.

Timeout: 1,000 ms with no `ready` gives `TimedOut`. Reference: wlr-capture `src/wl.rs`.

The popup:
- Hovering a scratch icon for 300 ms opens it, created with `zwlr_layer_surface_v1.get_popup` from an `xdg_popup`, positioned under the icon rect.
- Size `420×(h+28)`, with its own EGL surface sharing the context.
- Content: the thumbnail, or the 96 px icon while `Pending`/`TimedOut`, with the title below.
- Leaving the icon or the popup for 200 ms closes it and stops the capture.

- [ ] **Step 1:** Write the failing tests:
  - `downscale_width`: 5120×1440 gives 400×112 (aspect kept, rounding down).
  - `downscale_small_untouched`: 300 px wide is unchanged.
  - `timeout_reported`: `Capture` with a fake clock and no events gives `TimedOut` after 1,000 ms. Make the state machine take `now: Instant` so it's testable.
- [ ] **Step 2:** Run `cargo test capture` and confirm the tests fail.
- [ ] **Step 3:** Implement the shm path and the popup.
- [ ] **Step 4: toplevel closed mid-capture (Review Focus 2).** Handle all of these:
  - The handle's `closed` event, or the window vanishing from `scratch`, closes the popup and stops the session.
  - The session's `stopped` event reopens the session once. If it stops again, treat it as `Failed`.
  - `failed` on a frame shows the icon.

  Then do a manual check, asking Matt first:
  1. Hover a scratch icon.
  2. `kill` that app from a terminal.
  3. Expected: the popup closes within a second, with no stderr panic. Running `ls -l /proc/$(pgrep statusbar)/fd | wc -l` before and after should show the same count.
- [ ] **Step 5:** Manual check, asking Matt first:
  - Hover a hidden scratchpad window's icon.
  - Expected: the preview appears within about 300 ms. It may be stale at first, then updates live.
  - A never-drawn window shows the large icon after 1 s.
- [ ] **Step 6:** Commit `feat: scratchpad hover preview (shm capture)`.

### Task 13: dma-buf capture path

**Files:** Modify `src/wl/capture.rs`, `src/wl/gl.rs`.

**Interfaces:**
- Consumes: Task 12's `Capture`.
- Produces:
  - `capture::pick_modifier(offered: &[u64], max_w_for: impl Fn(u64) -> Option<u32>, width: u32) -> Option<u64>`
  - `CaptureState::Texture(egui::TextureId)`, used when the dma-buf path is active

Rules from the spec:
- Prefer `0x0200000000801b02`, then LINEAR (`0`).
- Never pick `0x020000000096bb02` when `width > 2560`. More generally, never pick a modifier whose maximum is below the width.
- Allocate with `EGL_MESA_image_dma_buf_export` and wrap via `zwp_linux_dmabuf_v1` `create_immed`.
- Before sampling, wait on the buffer's implicit fence with `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` + `poll`, with a timeout of 100 ms.
- Downscale on the GPU: render the egui image at its display size, with GL `LINEAR_MIPMAP_LINEAR` after `glGenerateMipmap`.
- Fall back to shm when any step fails, and log the reason once.

- [ ] **Step 1:** Write the failing tests:
  - `prefers_64kb_r_x`
  - `wide_window_skips_dcc`: offered `[0x020000000096bb02, 0]`, width 5120 gives `Some(0)`
  - `nothing_fits_is_none`
- [ ] **Step 2:** Run `cargo test capture::pick` and confirm the tests fail.
- [ ] **Step 3:** Implement the dma-buf path behind a runtime check: the extensions are present and the session offered a dma-buf device matching our render node.
- [ ] **Step 4:** Manual check, asking Matt first:
  - Hover the scratch icons of a 5120-wide window and a small one.
  - Expected: both previews show. The stderr log says `capture: dmabuf modifier 0x…801b02` (or `0x0`), not `shm fallback`.
  - Compare VRAM in `/proc/$(pgrep statusbar)/fdinfo/*` with and without the popup open. It should return to baseline after leaving.
- [ ] **Step 5:** Commit `feat: dma-buf capture with modifier selection`.

### Task 14: Install, measure, wire into the desktop

**Files:** Create `README.md` (short: what it is, build and install, the sway line). Modify `~/.dotfiles/config/sway/config` and `~/.dotfiles/docs/linux-desktop/README.md`, without committing dotfiles unless Matt asks.

- [ ] **Step 1:** Run `cargo test && cargo clippy --all-targets && cargo install --path . --root ~/.local`. Expect it green, with `~/.local/bin/statusbar` present.
- [ ] **Step 2:** Measure idle cost while yambar still runs:
  - Run `statusbar` for 60 s, untouched.
  - Record its CPU ticks from `/proc/<pid>/stat` fields 14+15, its PSS, and its VRAM/GTT. Sum VRAM and GTT per `drm-client-id` across `/proc/<pid>/fdinfo/*`.
  - Expected: CPU of 10 ticks or fewer over 60 s, and VRAM around 20 MB or less. Report the numbers in the commit body.
- [ ] **Step 3:** Ask Matt before switching. Then:
  - In the sway config, replace `exec yambar -c ~/.config/yambar/sway.yml` with `exec statusbar`, and keep the yambar files.
  - Validate with `sway -C -c ~/.dotfiles/config/sway/config`.
  - Swap the running bars in separate calls, picking the live `SWAYSOCK`:
    1. `pkill -x yambar`
    2. Wait until `pgrep -x yambar` is empty.
    3. `swaymsg exec statusbar`
    4. Confirm with `pgrep -x statusbar`.
- [ ] **Step 4:** Update the dotfiles docs:
  - Bar section: the items are now drawn by statusbar, and the scratchpad shows app icons with hover previews.
  - The files table.
  - Remove the 6-slot limit note.
- [ ] **Step 5:** Hand-off checklist for Matt. List these and don't claim them:
  - Font and spacing match yambar.
  - Every click, right-click and scroll from the spec table works.
  - Popups (fantical, wifi-panel, activity-monitor) land where they did.
  - The muted strikethrough looks right.
  - Previews look right for hidden and shown windows.
  - The bar survives `swaymsg reload`.
- [ ] **Step 6:** Commit `docs: readme and install` in the statusbar repo.
