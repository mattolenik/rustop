# Details, AQI, next 2 hours, rain warning, night shading, yesterday (short design)

Date: 2026-12-02. Extends `2026-12-02-weather-design.md`, `2026-12-02-day-list-design.md`
and `2026-12-02-outlook-design.md`.

## Intent

Matt asked for the "cheap" ideas from a survey of weather apps (Apple Weather, Carrot,
Mercury, wttrbar): the ones whose data is one Open-Meteo forecast parameter away.
The widget should answer more of "what's it like out" at a glance, and weatherd
should warn before rain without anyone looking.

## Decided with Matt

- All five: next-2-hours rain strip, rain-start notification, details row,
  night shading on the graph, comparison with yesterday.
- Air quality (AQI), added after the first draft.
- Notification rule **A**: once per spell of precipitation, when it's due within
  30 minutes ("Light rain in 20 min"). Nothing when it stops; no quiet hours.
- Visual testing on the agent-desktop MCP desktop, never Matt's live session.

## My calls (Matt can correct)

- **Data:** one forecast request, as now, with more fields; `wind_speed_unit=mph`,
  `past_days=1`. New fields are `#[serde(default)]` so caches and older daemons
  still parse.
  - current: `apparent_temperature, relative_humidity_2m, wind_speed_10m,
    wind_gusts_10m, uv_index`
  - hourly: the same five
  - daily: `sunrise, sunset, wind_speed_10m_max, wind_gusts_10m_max, uv_index_max`
  - minutely_15: add `precipitation` beside `weather_code`
- **Details row** (a new fixed row under the precipitation row, dim text):
  - today at rest: current values: `Feels 31° · Wind 12 mph, gusts 25 · Humidity 89% · UV 1`
  - scrubbing: the same fields for the scrubbed time (linear like temperature;
    the top block already says "at HH:MM")
  - other days: daily maxima: `Wind to 15 mph, gusts 30 · UV 3`
  - a second fixed row: `Sunrise 07:41 · Sunset 16:18 · AQI 42 Good` (all days).
- **AQI:** US AQI from Open-Meteo's air-quality API
  (`air-quality-api.open-meteo.com/v1/air-quality`, `current=us_aqi`,
  `hourly=us_aqi`, `timezone=auto`, `forecast_days=5`). weatherd fetches it in the
  same sync right after the forecast; a failed or malformed AQI reply leaves the
  forecast intact with no AQI (and keeps the last good AQI for the same place).
  Stored on `Forecast` as `#[serde(default)] aqi: Option<u16>` (current) and
  `aqi_hourly: Vec<(String, u16)>`-shaped data. Shown on the sunrise row:
  - today at rest: current; scrubbing: the hour nearest the line;
    other days: that day's hourly maximum (`AQI to 63 Moderate`); no data (days 6–7,
    or a failed fetch) → the AQI part is left off.
  - label and colour by US category: 0–50 Good (GREEN), 51–100 Moderate (YELLOW),
    101–150 Unhealthy for sensitive groups (PEACH), 151–200 Unhealthy (RED),
    201–300 Very unhealthy (MAUVE), 301+ Hazardous (MAROON).
- **Yesterday:** today only, appended dimly to the H/L row:
  `H 47°  L 38°  · 3° warmer than yesterday` (compares highs; rounded difference
  0 → `same as yesterday`; missing data → nothing). Other days' H/L row unchanged.
  `past_days=1` makes yesterday's day and hours exist; `tiles`/`hours_for` already
  filter by date, so the list and graphs don't change.
- **Next 2 hours strip:** today only, between the top block and the graph, ~36 px:
  eight 15-minute bars of precipitation amount (height ∝ amount, capped at
  0.1 in per 15 min), BLUE, with `now`, `+1h`, `+2h` under it and the label
  `Next 2 hours`. Dry for all eight → one dim line `No precipitation in the next 2 hours`
  in the same height. Other days skip it (the 7-day list just sits higher).
- **Night shading:** on every day's graph, the spans before sunrise and after sunset
  get a translucent CRUST overlay under the curve; drawn before the past-dimming
  so both read. Missing sunrise/sunset → no shading.
- **Rain warning:** in weatherd's sync thread after each successful sync (every 15
  min, so warnings land 15–30 min ahead). Uses `outlook::compute`: if it says
  `In` with `at - now <= 30 min` and no warning is armed-off, run
  `notify-send -a Weather "<Status> in <N> min"` (status capitalised, N rounded to 5,
  min 5) and mark warned. Warned clears when the outlook is `For` (it started) or
  `None`; a spell moved later than 30 min keeps the flag, so it isn't repeated.
  `notify-send` failing is logged and ignored. Notification text is pure and tested;
  the warned-state rule is a pure function and tested.

## Approaches

1. **One forecast request with more fields, plus the air-quality request for AQI (chosen):** no new service, no new
   dependency; the cache, protocol and refresh stay as they are.
2. UV from the air-quality API too: the forecast API already gives it, and keeping
   it there means an AQI outage costs only the AQI.
3. Notifications from the statusbar instead of weatherd: they'd stop whenever the
   bar isn't running, and the bar polls only every 60 s anyway.

## Non-goals

Alerts, pollen (Europe only), AQI in the statusbar, temperature curve, radar, several places, quiet hours, a "rain stops"
notification, settings.

## Left to the builder

Exact spacing, colours within the Catppuccin palette, and how the strip's bars are
drawn, as long as rows stay in a fixed order (no flicker while scrubbing).
