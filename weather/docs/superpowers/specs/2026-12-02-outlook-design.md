# Precipitation outlook from weatherd (short design)

Date: 2026-12-02. Extends `2026-12-02-weather-design.md`.

## Intent

Matt wants weatherd to precompute "when will the rain stop" (and, when dry, when it
starts) so callers don't each do the maths; the first caller is the statusbar, which
shows it to the right of the temperature.

## Decided with Matt

- Use the forecast's single best guess: Open-Meteo `minutely_15` **weather codes**,
  not chance-of-rain thresholds.
- Text is "current status for the next n minutes": `light rain for 45 min`,
  `light rain for 3 hours`. A run is consecutive 15-min slots with the same status.
- When dry (option C): show when precipitation starts, `rain in 1 h 30 min`, and
  nothing if none comes within 12 hours.
- Shown in the statusbar right of the temperature.

## My calls (approved with the design)

- Status labels (`wmo::status_label`): 51–55 drizzle; 56–57 freezing drizzle;
  61 light rain; 63 rain; 65 heavy rain; 66–67 freezing rain; 71 light snow;
  73 snow; 75 heavy snow; 77 snow; 80–82 showers; 85–86 snow showers;
  95–99 thunderstorm; everything else dry (None).
- weatherd fetches `minutely_15=weather_code` with `forecast_minutely_15=64` (16 h)
  in the same request; `Forecast` stores `quarters: Vec<Quarter { time, code }>`
  (`#[serde(default)]`, so older caches/clients still parse).
- `get` replies gain `"outlook": {"kind": "for" | "in", "status": "light rain",
  "at": <unix seconds>}`, computed per request from the cached slots and the current
  time; absent when dry with nothing in 12 h, or when there are no slots.
  `at` = end of the current run ("for") or start of the next precipitation ("in").
- Rule: current slot = the one containing now (slot start ≤ now < start+15 min).
  Precipitating → extend while the next slots have the same label; a run reaching
  12 h past now is reported as `for` with `at = now + 12 h` and shown `12+ hours`.
  Dry → first precipitating slot starting within 12 h.
- Slot times are place-local; converted with the forecast's `utc_offset_seconds`
  (same DST shortcut as the widget).
- Bar text: `<status> for <dur>` / `<status> in <dur>`, recomputed each minute from
  `at`; `<dur>` rounded to 5 min: `45 min`, `1 hour`, `3 hours`, `1 h 30 min`,
  `12+ hours`. Nothing shown once `at` has passed (next poll refreshes it).

## Approaches

weatherd computes, the bar displays (chosen). Computing in the bar would mean
shipping the 15-min slots to it and duplicating the rule in a second repo.

## Non-goals

Widget display of the outlook, notifications, chance-of-rain thresholds.
