# Precipitation Graph Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the widget's hour-by-hour list with a chance-of-rain graph and a draggable line that makes the top block show the scrubbed time's icon, condition, temperature and chance.

**Architecture:** Pure sampling and coordinate maths in `src/view.rs` (tested); drawing and drag handling in `src/ui.rs`, replacing `hour_list`. Only the `weather` widget changes.

**Tech Stack:** Rust 2024, eframe/egui 0.38 painter API. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-02-precip-graph-design.md` (extends `docs/superpowers/specs/2026-12-02-weather-design.md`).

## Global Constraints

- No new dependencies. Catppuccin colours from `src/theme.rs` only (BLUE curve/fill, OVERLAY0 axes/now-tick, SURFACE0 gridlines).
- Graph ~260 px tall, full column width; y 0–100 %, gridlines at 0/50/100; x 00–23, labels every 3 h.
- Interpolation: chance and temperature linear between the two nearest hours; code/is_day from the nearest hour (switch at the half-hour).
- Top-block readout while dragging: `HH:MM · NN % chance` under icon/temp/condition.
- Never panic on short/empty `hours`; no hours → text `no hourly data`.
- Idle stays idle: no `request_repaint` outside the existing 60 s tick (egui repaints on pointer input by itself).
- `cargo clippy --all-targets` clean; `cargo fmt`.

## Review Focus

1. **Escape pressed mid-drag**: drag cancels, top block returns to rest, and the still-held pointer doesn't restart the scrub until it's released. Pinned in Task 2 (`escape_cancels_scrub_first`, `blocked_until_release`).
2. **Day with fewer than 24 hours / a gap** (first or last forecast day): sample clamps to existing hours, curve draws what exists. Pinned in Task 1 (`sample_partial_day`, `sample_empty_is_none`).
3. **Dragging past either edge**: hour fraction clamps to 0.0..=23.0. Pinned in Task 1 (`x_maps_clamp`).
4. **Selecting another day mid-scrub**: scrub clears. Pinned in Task 2 (`select_day_clears_scrub`).
5. **Today after midnight with a cached forecast from yesterday**: graph shows today's hours from the cache, past dimming uses place-local now. Covered by reusing `view::hours_for` + `clock::local_now` (no new logic).

---

### Task 1: Sampling and coordinates (`src/view.rs`)

**Files:** Modify `src/view.rs` (add functions + tests).

**Interfaces:**
- Consumes: `forecast::Hour { time: String /* YYYY-MM-DDTHH:MM */, temp: f32, precip_prob: u8, code: u8, is_day: bool, .. }`.
- Produces:
  - `pub fn hour_frac_at_x(x: f32, left: f32, width: f32) -> f32` — `(x-left)/width*23`, clamped to `0.0..=23.0`; width ≤ 0 → 0.0.
  - `pub fn x_at_hour_frac(h: f32, left: f32, width: f32) -> f32` — inverse, h clamped.
  - `#[derive(Debug, Clone, PartialEq)] pub struct Sample { pub time: String /* "HH:MM" */, pub temp: f32, pub precip_prob: f32, pub code: u8, pub is_day: bool }`
  - `pub fn sample(hours: &[&Hour], h: f32) -> Option<Sample>` — uses each hour's own clock hour (`time[11..13]`, via `.get`, malformed skipped). Finds the hours bracketing `h` and interpolates; outside the covered range clamps to the first/last hour; code/is_day from the nearest hour (ties at .5 go to the later hour); `time` = `h` as `HH:MM` rounded to the minute (`23:00` max). Empty/all-malformed → `None`.

- [ ] **Step 1: Failing tests**

```rust
#[test] fn x_maps_clamp() {
    assert_eq!(hour_frac_at_x(100.0, 100.0, 460.0), 0.0);
    assert_eq!(hour_frac_at_x(560.0, 100.0, 460.0), 23.0);
    assert_eq!(hour_frac_at_x(-5.0, 100.0, 460.0), 0.0);
    assert_eq!(hour_frac_at_x(999.0, 100.0, 460.0), 23.0);
    assert!((x_at_hour_frac(11.5, 100.0, 460.0) - 330.0).abs() < 1e-3);
}
#[test] fn sample_interpolates() {
    // hours 14:00 (temp 40, 20 %, code 3) and 15:00 (temp 50, 60 %, code 61)
    let s = sample(&hs, 14.25).unwrap();
    assert_eq!(s.time, "14:15"); assert!((s.temp - 42.5).abs() < 1e-3); assert!((s.precip_prob - 30.0).abs() < 1e-3);
    assert_eq!(s.code, 3);                       // nearest is 14:00
    assert_eq!(sample(&hs, 14.5).unwrap().code, 61); // half-hour goes to the later hour
}
#[test] fn sample_partial_day() { /* hours only 10:00..=12:00; sample(&hs, 2.0) == 10:00's values with time "02:00"; sample(&hs, 20.0) == 12:00's values */ }
#[test] fn sample_empty_is_none() { assert_eq!(sample(&[], 5.0), None); }
```
(Build `Hour`s with a small helper; `fc()` in the existing tests shows the shape.)
- [ ] **Step 2: Run** `cargo test --lib view` — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat: sample hourly forecast at any time of day`.

### Task 2: Graph and scrub line (`src/ui.rs`)

**Files:** Modify `src/ui.rs` (replace `hour_list`; change `today_view`, `day_view`, `App`, `escape`, tile selection, key handling).

**Interfaces:**
- Consumes: Task 1's `hour_frac_at_x`, `x_at_hour_frac`, `sample`, `Sample`; existing `view::hours_for`, `clock::LocalNow`, `describe`, `big_icon`, `text`, `theme::*`.
- Produces (private):
  - `App` gains `scrub: Option<f32>` (hour fraction) and `scrub_blocked: bool`.
  - `fn precip_graph(ui: &mut egui::Ui, date: &str, hours: &[&Hour], now_frac: Option<f32>, scrub: &mut Option<f32>, blocked: &mut bool)` — allocates the full-width ~260 px rect with `Sense::click_and_drag()`; on press/drag (and not `*blocked`) sets `*scrub = Some(hour_frac_at_x(pointer.x, ..))`; on drag stop / click release sets `*scrub = None` and `*blocked = false`. Draws gridlines, axis labels, curve + fill, past dimming and the now-tick when `now_frac` is Some, and the vertical line at `scrub` or else at the resting position (`now_frac`, or 12.0 for other days).
  - `today_view(ui, f, now, scrub, blocked)` / `day_view(ui, f, date, scrub, blocked)`: compute `hours = view::hours_for(f, date, None)` (whole day; today no longer starts at now), then `let s = scrub.and_then(|h| view::sample(&hours, h));` *before* drawing the top block; if `Some(s)`, the top block shows `describe(s.code, s.is_day)` icon/condition, `view::temp(s.temp)` and the line `"{s.time} · {round(s.precip_prob)} % chance"`; else today's/day's existing block. Then `precip_graph(...)`. The "Rest of today" heading is removed.
  - `EscapeAction::CancelScrub`, checked first in `escape()`: if `app.scrub.take().is_some()` set `app.scrub_blocked = true` and return it.
  - Selecting a tile or Left/Right clears `scrub` and `scrub_blocked`.
- Curve: Catmull-Rom through the hourly points (x from `x_at_hour_frac`, y from chance), ~8 samples per segment, y clamped to the plot rect; fill as a polygon to the baseline with BLUE at low alpha (e.g. `gamma_multiply(0.25)`); past part on today overpainted with a translucent BASE/MANTLE rect up to `now_frac`. One point only → a dot; none → `no hourly data` centred.

- [ ] **Step 1: Failing tests** (existing `app()` test helper)

```rust
#[test] fn escape_cancels_scrub_first() {
    let mut a = app(); a.selected = Some("2026-12-03".into()); a.scrub = Some(14.0);
    assert_eq!(escape(&mut a), EscapeAction::CancelScrub);
    assert_eq!((a.scrub, a.scrub_blocked), (None, true));
    assert_eq!(escape(&mut a), EscapeAction::Today);
}
#[test] fn blocked_until_release() { /* pure helper `fn next_scrub(pressed_frac: Option<f32>, released: bool, scrub: &mut Option<f32>, blocked: &mut bool)` used by precip_graph: pressed while blocked leaves scrub None; released clears blocked; pressed after that sets scrub */ }
#[test] fn select_day_clears_scrub() { /* a.scrub = Some(3.0); a.select_day(Some("2026-12-04".into())) → scrub None, blocked false */ }
```
(Factor the input rule into `next_scrub` and day selection into `App::select_day(&mut self, date: Option<String>)` so they're testable; `precip_graph` and the tile/arrow handlers call them.)
- [ ] **Step 2: Run** `cargo test --bin weather` — FAIL. **Step 3: Implement.** **Step 4: Run** `cargo test && cargo clippy --all-targets` — PASS, clean.
- [ ] **Step 5: Headless check** (controller may do this): `scripts/test-desktop start`, open the widget from the bar, set `Portland, Oregon, US`, screenshot the graph; `XDG_RUNTIME_DIR=/run/user/1000/wtd ~/agent-desktop/bin/agent-desktop drag <x1> <y> <x2> <y>` across the graph and screenshot mid-drag if the tool allows (else use `move` with the button held via `actions`), confirming the top block changes; `scripts/test-desktop stop`.
- [ ] **Step 6: Commit** `feat: chance-of-rain graph with a scrub line`.
