# Precipitation graph with a scrub line (short design)

Date: 2026-12-02. Extends `2026-12-02-weather-design.md` (widget section).

## Intent

Replace the hour-by-hour list with a graph of chance of rain over the day, and let
Matt drag a vertical line across it to see the chance, temperature and conditions at
any time.

## Decided with Matt

- The graph replaces `hour_list` in both the today view and the day view.
- X = time of day, Y = chance of rain (0–100 %), drawn as a curve.
- A vertical line can be dragged left/right. While dragging, the **top block follows
  the line** (option B): the big icon, condition text and temperature change to that
  time, and the chance of rain shows under them (`15:30 · 67 % chance`). The icon
  follows the conditions (cloudy hours show cloudy).

## My calls (Matt did not object)

- Between hours, chance and temperature are linearly interpolated from the two
  nearest hours; icon/condition switch at the half-hour (nearest hour).
- Rain amount (inches) is dropped from this view.
- Today's graph shows the whole day 00–23; hours before now are dimmed and a thin
  tick marks now. The line rests at now (today) or noon (other days).
- Clicking anywhere on the graph moves the line there. Releasing the drag (or Escape
  while dragging) returns the line and the top block to rest.
- Escape order: cancel drag → existing order (picker, back to today, close).

## Approaches

1. **Hand-drawn with egui's painter (chosen).** One curve, axes, a line; matches how
   the widget already draws bars and tiles; no dependency.
2. `egui_plot`: a crate for one curve; its look and interactions fight the bar style.
3. Open-Meteo `minutely_15` data: real sub-hour values, but changes weatherd, the
   protocol and cache for little visible gain at 640 px. Not now.

## Design

- Graph: full column width, ~260 px tall, between the top block and the tiles.
  Gridlines at 0/50/100 %, x labels every 3 h (`00 03 … 21`). Smooth curve through
  the 24 hourly points (e.g. Catmull-Rom sampled, clamped to 0–100) in BLUE with a
  faint BLUE fill to the baseline; past hours dimmed on today; now-tick in OVERLAY0.
  Fewer than 24 hours (data gap): draw what exists, never panic; no hours: show
  "no hourly data".
- Pure functions in `src/view.rs`, unit-tested:
  - `hour_frac_at_x(x, left, width) -> f32` and `x_at_hour_frac(h, left, width) -> f32`
    (0.0–23.0, clamped).
  - `sample(hours: &[&Hour], h: f32) -> Option<Sample { time: "HH:MM", temp: f32,
    precip_prob: f32, code: u8, is_day: bool }>` — linear for temp/chance,
    nearest hour for code/is_day; `time` rounded to the minute.
- `src/ui.rs`: `precip_graph(...)` replaces `hour_list`; returns the scrub sample
  while dragging; `today_view`/`day_view` draw the top block from the sample when
  present. App state gains `scrub: Option<f32>` (hour fraction), cleared on release,
  on Escape, and when the selected day changes.
- No changes to weatherd, the protocol or the statusbar.

## Non-goals

Rain amount on the graph, deltas, 15-minute data, temperature curve.
