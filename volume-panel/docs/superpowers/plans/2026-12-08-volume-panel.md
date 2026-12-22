# Volume Panel Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A floating egui popup, opened from the statusbar's volume item, that controls outputs, per-app streams, microphones (with a live level bar) and the current media player.

**Architecture:** Standalone eframe (glow) app in `~/widgets/volume-panel`. One worker thread owns every `pactl` call: it parses `pactl -f json list …` into a `Snapshot`, refreshes on `pactl subscribe` events, and runs UI commands. Two small child-process readers feed the UI: `parec` for the mic peak and `playerctl --follow` for now-playing. The UI only sends commands and draws the latest snapshot.

**Tech Stack:** Rust 2024, eframe 0.38 (glow), serde_json, libc, resvg (app icons); `pactl`, `parec`, `playerctl` at runtime.

**Spec:** `docs/superpowers/specs/2026-12-08-volume-panel-design.md`

## Global Constraints

- App id `me.olenik.volume-panel`, window title `Volume`, binary `volume-panel`, toggle script `volume-panel-toggle`.
- `eframe = { version = "0.38", default-features = false, features = ["glow", "accesskit", "wayland", "default_fonts"] }`.
- Dependencies: `libc = "0.2"`, `serde_json = "1"`, `resvg = { version = "0.46", default-features = false }` — nothing else. (resvg: the spec asks for theme icons "the way statusbar's `icons.rs` does", which needs it; name the reason in the commit.)
- Single instance: `flock` on `$XDG_RUNTIME_DIR/volume-panel.lock`; a second launch exits 0.
- Every volume shown and set is 0–100 %. Values above 100 % from outside display as 100.
- Catppuccin Mocha via `theme.rs`, `style.visuals.text_cursor.blink = false`, `raw_input_hook` sets `max_texture_side = Some(2048)`.
- No `request_repaint_after` except the blur grace (copied from weather) and while the meter is live.
- Never block the UI thread on a subprocess; never panic on pactl/playerctl output.
- Commits: conventional subjects (`feat:`, `fix:`), ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A device unplugged mid-drag** (USB mic/CalDigit removed while its slider is held): the failed `pactl` call is ignored, the next snapshot drops the row, no panic. → test `run_ignores_failed_command` (Task 3).
2. **PipeWire restarting / `pactl` failing**: the panel shows "Audio server not reachable" instead of an empty or frozen panel, and recovers on its own within 5 s. → test `snapshot_error_on_garbage` (Task 2) + `Status::Unreachable` rendering (Task 7).
3. **A stream with no `application.name`**: labelled from `media.name`, then `application.process.binary`, then "Unknown". → test `stream_label_fallbacks` (Task 2).
4. **Slider drag flood**: dozens of volume commands per second become one `pactl` call per target per worker pass. → test `coalesce_keeps_last_volume_per_target` (Task 3).
5. **No real microphone** (all sources are monitors, or the default source is a monitor): the Microphone section and meter are hidden; no `parec` runs. → test `meter_source_skips_monitor` (Task 5).

---

### Task 1: Scaffold the window

**Files:**
- Create: `Cargo.toml`, `src/main.rs`, `src/lock.rs`, `src/theme.rs`, `src/sway_focus.rs`, `src/ui.rs`, `scripts/volume-panel-toggle`

**Interfaces:**
- Produces: `ui::App::new(cc: &eframe::CreationContext) -> App`; `theme::apply(&egui::Context)` and colour constants `BASE, SURFACE0, SURFACE1, OVERLAY0, TEXT, BLUE, GREEN, YELLOW, RED`.

- [ ] **Step 1:** `Cargo.toml` with the Global Constraints dependencies and `[profile.release] strip = true`. Copy `~/widgets/weather/src/lock.rs`, `theme.rs`, `sway_focus.rs` verbatim (keep their tests; drop unused colours later to stay warning-free).
- [ ] **Step 2:** `src/main.rs` like weather's: lock, `ViewportBuilder` title `Volume`, app id, inner size `[420.0, 640.0]`. `src/ui.rs`: `App` that draws a "Volume" heading, closes on Escape, and closes on blur exactly like weather's `ui.rs:355-366` (`click_to_focus`, `blur_since`, `closes_on_blur`).
- [ ] **Step 3:** `scripts/volume-panel-toggle` = `~/widgets/wifi-panel/scripts/wifi-panel-toggle` with `wifi-panel` → `volume-panel`.
- [ ] **Step 4:** Run `cargo test && cargo clippy --all-targets`. Expected: lock and sway_focus tests pass, no warnings.
- [ ] **Step 5:** `timeout 5 cargo run --release`; expected: window appears, exits on timeout without panic.
- [ ] **Step 6:** `git add -A && git commit -m "feat: scaffold volume panel window"`

### Task 2: Parse pactl JSON into a Snapshot

**Files:**
- Create: `src/pa.rs`, `src/testdata/{info,sinks,sources,sink-inputs,source-outputs,cards}.json`

**Interfaces:**
- Produces (all `pub`, in `src/pa.rs`):
```rust
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device { pub index: u32, pub name: String, pub label: String, pub volume: u8, pub mute: bool, pub card: Option<String> }
#[derive(Debug, Clone, PartialEq)]
pub struct Stream { pub index: u32, pub label: String, pub icon_key: String, pub volume: u8, pub mute: bool, pub sink: u32 }
#[derive(Debug, Clone, PartialEq)]
pub struct Profile { pub name: String, pub description: String }
#[derive(Debug, Clone, PartialEq)]
pub struct Card { pub name: String, pub active: String, pub profiles: Vec<Profile> }
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub default_sink: String, pub default_source: String,
    pub sinks: Vec<Device>, pub sources: Vec<Device>,   // sources exclude monitors
    pub streams: Vec<Stream>,                            // sink-inputs
    pub recordings: Vec<u32>,                            // source-output indices, minus our meter
    pub cards: Vec<Card>,                                // only output-capable profiles
}
pub const METER_APP_ID: &str = "me.olenik.volume-panel";
pub fn parse_snapshot(info: &str, sinks: &str, sources: &str, sink_inputs: &str, source_outputs: &str, cards: &str) -> Result<Snapshot, String>;
pub fn volume_percent(v: &serde_json::Value) -> u8;
pub fn friendly_name(description: &str) -> String;
```

Field sources (from real output): sink/source `card` = `properties["device.name"]` (equals the card's `name`); source is a monitor when `properties["device.class"] == "monitor"`; stream `sink` = `"sink"`; recordings exclude entries whose `properties["application.id"] == METER_APP_ID`; card profiles kept when `available && sinks > 0` (drops "off", input-only, unavailable); `active` = `active_profile`. Stream `icon_key` = `application.icon_name`, else `application.process.binary`, else `application.name`, else `""`.

- [ ] **Step 1:** Capture fixtures: `for k in sinks sources sink-inputs source-outputs cards; do pactl -f json list $k > src/testdata/$k.json; done; pactl -f json info > src/testdata/info.json`. If `sink-inputs.json` is `[]`, start any audio (`pw-play /usr/share/sounds/freedesktop/stereo/bell.oga` in a loop) and recapture so one stream exists.
- [ ] **Step 2: Write the failing tests** in `src/pa.rs`:
```rust
fn fixture() -> Snapshot { parse_snapshot(include_str!("testdata/info.json"), /* … each file … */).unwrap() }

#[test] fn devices_from_fixture() {
    let s = fixture();
    assert_eq!(s.sinks.len(), 3);
    assert!(s.sources.iter().all(|d| !d.name.ends_with(".monitor")));
    assert!(s.sinks.iter().any(|d| d.name == s.default_sink));
    assert!(s.sinks.iter().all(|d| d.card.as_deref().is_some_and(|c| c.starts_with("alsa_card."))));
}
#[test] fn profiles_are_output_only() {
    for c in fixture().cards { assert!(c.profiles.iter().all(|p| p.name != "off" && p.name.contains("output"))); }
}
#[test] fn volume_percent_rounds_and_takes_loudest_channel() {
    let v = serde_json::json!({"front-left":{"value":13108},"front-right":{"value":6554}});
    assert_eq!(volume_percent(&v), 20);
    assert_eq!(volume_percent(&serde_json::json!({"mono":{"value":98304}})), 100); // 150 % shows as 100
    assert_eq!(volume_percent(&serde_json::json!({})), 0);
}
#[test] fn friendly_names() {
    assert_eq!(friendly_name("CalDigit TS4 Audio - Rear Analog Stereo"), "CalDigit TS4 Audio - Rear");
    assert_eq!(friendly_name("Starship/Matisse HD Audio Controller Digital Stereo (IEC958)"), "Starship/Matisse HD Audio Controller · S/PDIF");
    assert_eq!(friendly_name("Navi 10 HDMI Audio Digital Stereo (HDMI) [LC49G95T]"), "Navi 10 HDMI Audio · LC49G95T");
    assert_eq!(friendly_name("Anker PowerConf C200 Analog Stereo"), "Anker PowerConf C200");
    assert_eq!(friendly_name("Something Else"), "Something Else");
}
#[test] fn stream_label_fallbacks() { /* build sink-input JSON with: application.name → that; only media.name → that; only application.process.binary → that; none → "Unknown" */ }
#[test] fn meter_stream_not_a_recording() { /* source-outputs JSON with one entry application.id=METER_APP_ID and one without → recordings == [other index] */ }
#[test] fn snapshot_error_on_garbage() { assert!(parse_snapshot("", "[]", "[]", "[]", "[]", "[]").is_err()); }
```
- [ ] **Step 3:** Run `cargo test pa::` — expected FAIL (module missing).
- [ ] **Step 4:** Implement `src/pa.rs` with `serde_json::Value` lookups (no serde derive needed). `friendly_name` rules, in order: strip suffix ` Analog Stereo`; replace ` Digital Stereo (IEC958)` with ` · S/PDIF`; replace ` Digital Stereo (HDMI) [X]` with ` · X`.
- [ ] **Step 5:** Run `cargo test pa::` — expected PASS.
- [ ] **Step 6:** Commit `feat: parse pactl snapshot`.

### Task 3: Commands and the audio worker

**Files:**
- Create: `src/worker.rs`

**Interfaces:**
- Consumes: `pa::{Snapshot, parse_snapshot}`.
- Produces:
```rust
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    SinkVolume(String, u8), SinkMute(String, bool),
    SourceVolume(String, u8), SourceMute(String, bool),
    StreamVolume(u32, u8), StreamMute(u32, bool), MoveStream(u32, String),
    DefaultSink(String),      // also moves every stream
    DefaultSource(String),    // also moves every recording
    Profile(String, String),  // card, profile
}
#[derive(Debug, Clone, PartialEq)]
pub enum Status { Loading, Ready(Snapshot), Unreachable }
pub fn argvs(cmd: &Cmd, snap: &Snapshot) -> Vec<Vec<String>>;
pub fn coalesce(cmds: Vec<Cmd>) -> Vec<Cmd>;
pub fn default_after_profile(before: &Snapshot, after: &Snapshot, card: &str) -> Option<String>;
pub fn is_relevant(event_line: &str) -> bool;
pub fn spawn(ctx: egui::Context) -> (std::sync::mpsc::Sender<Cmd>, std::sync::mpsc::Receiver<Status>);
```

- [ ] **Step 1: Write the failing tests:**
```rust
#[test] fn argv_table() {
    let s = Snapshot { streams: vec![stream(5), stream(9)], recordings: vec![3], ..Default::default() };
    assert_eq!(argvs(&Cmd::SinkVolume("A".into(), 57), &s), vec![v(&["pactl","set-sink-volume","A","57%"])]);
    assert_eq!(argvs(&Cmd::SinkMute("A".into(), true), &s), vec![v(&["pactl","set-sink-mute","A","1"])]);
    assert_eq!(argvs(&Cmd::StreamVolume(5, 40), &s), vec![v(&["pactl","set-sink-input-volume","5","40%"])]);
    assert_eq!(argvs(&Cmd::MoveStream(5, "B".into()), &s), vec![v(&["pactl","move-sink-input","5","B"])]);
    assert_eq!(argvs(&Cmd::DefaultSink("B".into()), &s), vec![
        v(&["pactl","set-default-sink","B"]), v(&["pactl","move-sink-input","5","B"]), v(&["pactl","move-sink-input","9","B"])]);
    assert_eq!(argvs(&Cmd::DefaultSource("M".into()), &s), vec![
        v(&["pactl","set-default-source","M"]), v(&["pactl","move-source-output","3","M"])]);
    assert_eq!(argvs(&Cmd::Profile("C".into(), "p".into()), &s), vec![v(&["pactl","set-card-profile","C","p"])]);
    // source volume/mute mirror the sink ones with set-source-*; stream mute uses set-sink-input-mute
}
#[test] fn coalesce_keeps_last_volume_per_target() {
    let c = coalesce(vec![Cmd::SinkVolume("A".into(),10), Cmd::StreamVolume(5,1), Cmd::SinkVolume("A".into(),30), Cmd::SinkMute("A".into(),true), Cmd::StreamVolume(5,2)]);
    assert_eq!(c, vec![Cmd::SinkVolume("A".into(),30), Cmd::StreamVolume(5,2), Cmd::SinkMute("A".into(),true)]);
}
#[test] fn profile_rename_reselects_default() {
    // before: default_sink "x.analog" on card "C"; after: sinks only "x.iec958" on card "C", default "other" → Some("x.iec958")
    // default not on C before → None; default still present after → None
}
#[test] fn relevant_events() {
    for l in ["Event 'change' on sink #68", "Event 'new' on sink-input #9", "Event 'remove' on source #3",
              "Event 'new' on source-output #4", "Event 'change' on card #53", "Event 'change' on server #-1"] { assert!(is_relevant(l)); }
    assert!(!is_relevant("Event 'new' on client #9541"));
}
#[test] fn run_ignores_failed_command() { run(&[v(&["pactl","set-sink-volume","no-such-sink","5%"])]); /* returns, no panic */ }
```
`coalesce` keeps the *last* volume command per target at the position of its *first* occurrence; every non-volume command keeps its order.
- [ ] **Step 2:** Run `cargo test worker::` — expected FAIL.
- [ ] **Step 3:** Implement. `spawn` starts: (a) a `pactl subscribe` child (`LC_MESSAGES=C`, `PR_SET_PDEATHSIG` as in `~/widgets/statusbar/src/volume.rs:66-73`) whose reader thread forwards relevant lines as `Msg::Event` into an internal channel; (b) the worker loop, which also receives `Msg::Cmd` from the returned sender. Loop: `recv`, drain `try_iter`, `coalesce` the commands, `run(argvs(...))` each (`pactl` exit status ignored), then one refresh (`pactl -f json info` + the 5 lists → `parse_snapshot`), send `Status::Ready` or `Status::Unreachable`, `ctx.request_repaint()`. After a `Profile` command, compute `default_after_profile` against the fresh snapshot and, if `Some`, run `argvs(&Cmd::DefaultSink(..))` and refresh again. If the subscribe child ends, send `Unreachable`, sleep 5 s, respawn (same as statusbar). Initial refresh happens before the first `recv` and sends `Loading` → `Ready` immediately.
- [ ] **Step 4:** `cargo test worker::` — expected PASS. Add `#[ignore] fn live_refresh()` asserting a live refresh has the default sink in `sinks`; run it with `cargo test -- --ignored live_refresh`.
- [ ] **Step 5:** Commit `feat: audio worker over pactl`.

### Task 4: App icons

**Files:**
- Create: `src/icons.rs`

**Interfaces:**
- Produces: `pub fn spawn_loader(ctx: egui::Context) -> (mpsc::Sender<String>, mpsc::Receiver<(String, Option<egui::ColorImage>)>)` (key → 24 px image) and `pub fn fallback_glyph(key: &str) -> &'static str`.

- [ ] **Step 1:** Copy `entry_value`, `icon_name`, `find_desktop`, `find_icon`, `load`, `fallback_glyph` and their tests from `~/widgets/statusbar/src/icons.rs` (drop calloop/`Update`; keep the theme/size choices and the desktop-dir search from its `spawn_loader`).
- [ ] **Step 2:** Write `spawn_loader`: one thread, one lookup per key (cache), replies then `ctx.request_repaint()`. Add a test that `fallback_glyph("firefox")` is `"\u{f0239}"` and an unknown key gets the generic glyph.
- [ ] **Step 3:** `cargo test icons::` — PASS. Commit `feat: app icon lookup` (message names the resvg reason).

### Task 5: Mic level meter

**Files:**
- Create: `src/meter.rs`

**Interfaces:**
- Consumes: `pa::{Snapshot, METER_APP_ID}`.
- Produces:
```rust
pub struct Meter { /* child, reader thread, level */ }
impl Meter { pub fn start(source: &str, ctx: egui::Context) -> Option<Meter>; pub fn source(&self) -> &str; pub fn level(&self) -> f32 /* 0..=1 */ }
impl Drop for Meter { /* kill + wait child */ }
pub fn peak(bytes: &[u8]) -> f32;          // max |sample| of f32le samples
pub fn level_fraction(peak: f32) -> f32;   // -60 dBFS → 0.0, 0 dBFS → 1.0, clamped
pub fn meter_source(s: &Snapshot) -> Option<&str>; // default source if it is in s.sources (non-monitor)
```
- [ ] **Step 1: Failing tests:** `peak` of `[0.5f32, -0.75, 0.1]` as LE bytes = 0.75; `peak(&[])` = 0.0; `level_fraction(1.0)==1.0`, `level_fraction(0.001)≈0.0` (−60 dB), `level_fraction(0.0)==0.0`, `level_fraction(0.0316)≈0.5` (±0.01); `meter_source_skips_monitor`: default source ending `.monitor` and absent from `sources` → `None`; a real one → `Some`.
- [ ] **Step 2:** Run — FAIL. **Step 3:** Implement. Child: `parec --device=<source> --raw --format=float32le --channels=1 --rate=8000 --latency-msec=40 --client-name=volume-panel --property=application.id=me.olenik.volume-panel`, stdout piped, stderr null, `PR_SET_PDEATHSIG`. Reader reads 1280-byte chunks (40 ms), stores `level_fraction(peak)` as `f32` bits in an `Arc<AtomicU32>`, calls `ctx.request_repaint()` per chunk; it exits on EOF.
- [ ] **Step 4:** Run — PASS. Commit `feat: mic level meter`.

### Task 6: Now playing

**Files:**
- Create: `src/player.rs`

**Interfaces:**
- Produces:
```rust
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying { pub playing: bool, pub artist: String, pub title: String }
pub const FORMAT: &str = "{{status}}\t{{artist}}\t{{title}}";
pub fn parse_line(line: &str) -> Option<NowPlaying>;
pub fn spawn(ctx: egui::Context) -> std::sync::Arc<std::sync::Mutex<Option<NowPlaying>>>;
pub fn control(verb: &str); // "previous" | "play-pause" | "next", detached, null stdio
```
- [ ] **Step 1: Failing tests:** `parse_line("Playing\tBoards of Canada\tRoygbiv")` → `Some{playing:true, ..}`; `"Paused\t\tSome video"` → `Some{playing:false, artist:"", title:"Some video"}`; `""` → `None` (playerctl prints an empty line when the last player goes away); `"Stopped\t\t"` → `None`.
- [ ] **Step 2:** Run — FAIL. **Step 3:** Implement: child `playerctl --follow metadata --format FORMAT` (stderr null, PDEATHSIG); each line → `parse_line` → store, `ctx.request_repaint()`. If `playerctl` is missing the value stays `None`.
- [ ] **Step 4:** Run — PASS. Commit `feat: now playing via playerctl`.

### Task 7: The panel UI

**Files:**
- Modify: `src/ui.rs`, `src/main.rs` (add `mod` lines)

**Interfaces:**
- Consumes: everything above.

Layout, top to bottom, in one `ScrollArea` (sections hidden when empty):

```
 Now playing    Boards of Canada — Roygbiv          ⏮  ⏯  ⏭
 OUTPUT         [󰕾] ━━━━━━━━━━━○──────  45%
   ● CalDigit TS4 Audio - Rear                         ⋯
   ○ Starship/Matisse HD Audio Controller · S/PDIF     ⋯
   ○ Navi 10 HDMI Audio · LC49G95T                     ⋯
 APPS           [icon] Timberborn.exe  ━━━━○── 80% [󰕾] [CalDigit ▾]
 MICROPHONE     [CalDigit TS4 Audio - Rear ▾]
                [󰍬] ━━━━━━○──────  60%
                ▮▮▮▮▮▮▯▯▯▯▯▯▯  (level)
 ─────────────────────────────────────────────────
 Open pavucontrol
```

- [ ] **Step 1:** Write pure helpers with tests in `ui.rs`: `fn section_visible(s: &Snapshot) -> [bool; 3]` (output always when any sink; apps when `streams` non-empty; mic when `meter_source` is `Some`). Test against the fixture and an empty `Snapshot`.
- [ ] **Step 2:** Implement drawing:
  - Sliders `0..=100`, send `Cmd` on every change (worker coalesces); mute buttons send the toggle; device row click sends `DefaultSink`; "⋯" opens a `ComboBox`/menu of `card.profiles` and sends `Profile`; per-app route picker lists sinks and sends `MoveStream`; mic picker sends `DefaultSource`.
  - `Status::Loading`: draw headings only. `Status::Unreachable`: one line "Audio server not reachable" in `YELLOW`.
  - Meter: after every snapshot, if `meter_source` differs from the running `Meter::source()`, drop it and `Meter::start` the new one (or none). Draw `level()` as a bar (`GREEN`, `YELLOW` above 0.8).
  - Icons: request each new `icon_key` once; show the texture or `fallback_glyph`.
  - Footer: `Open pavucontrol` → spawn detached `pavucontrol`, then `ViewportCommand::Close`.
  - Long labels truncate with `…`; hover shows the full description.
- [ ] **Step 3:** `cargo test && cargo clippy --all-targets` warning-free; `cargo build --release`.
- [ ] **Step 4:** Launch `timeout 10 target/release/volume-panel`; during it, `top -b -n1 -p $(pgrep volume-panel)` (meter running, expect a few % at most) and `pactl list short source-outputs` shows the parec stream; after exit, the parec stream is gone.
- [ ] **Step 5:** Commit `feat: volume panel UI`.

### Task 8: Install and wire into the desktop

**Files:**
- Modify: `~/widgets/statusbar/src/actions.rs:53-55` and its table test (`mute_toggle` → `volume_panel`), `~/widgets/statusbar/src/ui.rs` (volume click), `~/.dotfiles/config/sway/config` (rule near line 165), `~/.dotfiles/docs/linux-desktop/README.md` (Volume row + a "Volume panel" note with Esc/click-off behaviour)

- [ ] **Step 1:** In statusbar: `pub fn volume_panel() -> Action { exec(&["/home/matt/.local/bin/volume-panel-toggle"]) }` replacing `mute_toggle`; table test asserts that argv; volume click pushes it. `cargo test` passes. Commit in statusbar: `feat: volume click opens the volume panel`.
- [ ] **Step 2:** Install: `cargo install --path . --root ~/.local` in both repos; `install -m755 scripts/volume-panel-toggle ~/.local/bin/`.
- [ ] **Step 3:** sway rule (shortcut comment as for the others): `for_window [app_id="me.olenik.volume-panel"] floating enable, sticky enable, resize set 420 640, move position 4100 0`. Validate `sway -C -c ~/.dotfiles/config/sway/config`, then `swaymsg reload` (pick a live `SWAYSOCK`).
- [ ] **Step 4:** Restart statusbar (`pkill -x statusbar`; its sway loop restarts it in 2 s). Run the toggle twice: first opens (`swaymsg -t get_tree | jq` finds the app id), second closes. `grim` a screenshot of `3600,0 1520x700` and check the popup sits under the volume item; adjust X in the rule if not.
- [ ] **Step 5:** Update the README rows. Do **not** commit dotfiles unless Matt asks. List for Matt the click-through checks you could not do (dragging sliders, switching outputs while audio plays, profile change on the CalDigit, mic meter moving when he speaks, play/pause).
