# Weather: weatherd, the weather widget, and a statusbar item

Date: 2026-12-02

## Intent

Glance at the weather from the bar, and open a pull-out for the detail: what it is
now, whether it will rain in the coming hours, and what the week looks like. The
GUI must never wait on the network, so a small background service, **weatherd**,
does all fetching and keeps a cache that the bar and the widget read instantly.

## Goals

- Bar item: condition icon + current temperature for the watched place, e.g. `󰖐 41°`.
- Widget (tiled pull-out like activity-monitor, 640 px at the right edge):
  - today, most of the widget: icon, temperature, condition, today's high/low,
    precipitation now; then one row per hour for the rest of today with icon,
    temperature, precipitation chance (bar + %) and amount;
  - below: 7 day tiles (today + 6), each icon, high/low, precipitation chance;
  - clicking a tile shows that day in the top area (all 24 hours, plus its
    high/low and total precipitation); clicking today's tile returns to today;
  - the place is chosen in the widget by typing `City, State/Province, Country`.
- weatherd: user systemd service; resolves places, syncs one watched place every
  15 min, answers clients from cache.

## Non-goals

- Geolocation (IP, GeoClue) and ZIP codes. Dropped by Matt.
- More than one watched place. Hardcoded 15 min interval. Metric units.
- Alerts, radar, wind/humidity/UV detail.
- Any weatherd config file.

## Anti-goals

- A GUI frame that blocks on network or on weatherd.
- The bar crashing, stalling or growing new dependencies because of weather.
- weatherd writing into `~/.config` (parts of it are symlinks into `~/.dotfiles`).

## Constraints

- Style of Matt's widgets (`~/.claude/skills/sway-widget`): Rust 2024, eframe with
  the `glow` backend, Catppuccin Mocha, MesloLGM Nerd Font, single instance via
  `flock`, app id `me.olenik.weather`, idle ~0 % CPU, Escape goes back one level,
  don't close on focus loss, recompute "now"/"today" per frame.
- Minimal dependencies: `serde` (derive) + `serde_json` for the Open-Meteo JSON and
  the socket protocol; `libc` for `flock`. HTTP via `reqwest` (decided by Matt):
  `default-features = false, features = ["blocking", "rustls-tls"]`, used by weatherd only.
- Data: Open-Meteo, no API key, CC-BY 4.0: the widget shows
  "Weather data by Open-Meteo.com". ~100 calls/day, far below its 10k/day limit.
- 24-hour times, en_US, week starts Sunday.

## Approaches considered

1. **Bar fetches weather itself.** Two fetchers, duplicated place and HTTP code,
   network code inside the bar. Rejected.
2. **`weather --fetch` writes a cache file the bar runs every 15 min.** Simple,
   but the bar owns the schedule and the widget still has to fetch. Was the first pick.
3. **weatherd, a background service that owns fetching and caching (chosen by
   Matt).** One fetcher, one cache, one place lookup; any future program can ask it.
   - Supervisor: sway `exec` was considered (no restart without a shell loop, not
     killed on logout since weatherd has no Wayland connection, no logs). Matt
     chose a **user systemd service**. Lingering is on for `matt`, so it runs from
     boot to shutdown, not login to logout; accepted, it costs nothing.
   - Place file owner: the bar (re-sends `watch` on change) vs weatherd. Matt chose
     **weatherd owns `~/.local/state/weather/location`**.
   - Cache key: raw coordinates (needs rounding, near-duplicates) vs the GeoNames id
     every Open-Meteo geocoding result carries. Chosen: **GeoNames id**.

## weatherd

### Process

- Binary `weatherd` in this repo, shares the forecast types with the widget.
- Unit `weatherd.service`, kept in `~/.dotfiles/config/systemd/user/` (new folder)
  and symlinked as a single file into `~/.config/systemd/user/`, the way rcm links
  `~/.config/sway/config`. `~/.config/systemd/user/` itself stays a real directory.
  ```ini
  [Unit]
  Description=Weather cache for the statusbar and weather widget

  [Service]
  ExecStart=%h/.local/bin/weatherd
  Restart=on-failure
  RestartSec=5

  [Install]
  WantedBy=default.target
  ```
  Logs go to the journal (`journalctl --user -u weatherd`) via stderr.
- Socket `$XDG_RUNTIME_DIR/weatherd.sock`; a stale socket file is removed at start.
  Single instance via `flock` on `$XDG_RUNTIME_DIR/weatherd.lock`.
- State file `$XDG_STATE_HOME/weather/location` (default `~/.local/state/...`), one
  line: the place text as the client sent it. Written to a temp name then renamed.
  Read at start: if present, weatherd resolves it and resumes syncing. Linger is on,
  so this can run at boot before the network is up: a failed lookup is treated like
  a failed fetch (retry after 1 min; `get` answers with the error meanwhile).

### Protocol

One JSON object per line in, one JSON object per line out, then the server closes
the connection. Clients connect per request.

```
→ {"watch":"Portland, Oregon, US"}
← {"ok":true,"place":{"id":5746545,"name":"Portland","admin1":"Oregon","country_code":"US","lat":45.52,"lon":-122.68}}

→ {"get":"watched"}               (or {"get":"Portland, Oregon, US"})
← {"ok":true,"watched":true,"forecast":{...}}

→ {"refresh":"watched"}           (or a place text)
← {"ok":true}                     sent after the fetch finished

← {"ok":false,"error":"no place matches \"Portlnd, Oregon, US\""}   any failure
```

- `watch`: resolve the place, fetch its forecast if not cached, persist the place,
  make it the watched place (evicting the previous one), reply. Replies only after
  the first forecast is cached, so the following `get` is instant. Same place as
  now: no lookup, no fetch.
- `get`: return the cached forecast. Only when nothing is cached for that place
  does it fetch first. `"watched"` means the watched place; with none set the reply
  is `{"ok":false,"error":"no place set"}`. `watched` in the reply says whether the
  place returned is the one being synced.
- `refresh`: fetch now, reply when done. Clients follow it with a `get`.
- A `get`/`refresh` for a place other than the watched one is resolved and fetched
  but doesn't change what is watched.
- Unknown request, bad JSON, line over 4 KiB: `ok:false` with an error.

### Place resolution

- Text is split on commas: `City, State/Province, Country`. State may be omitted
  (`City, Country`). Comparison is case-insensitive and trims spaces.
- `GET https://geocoding-api.open-meteo.com/v1/search?name=<City>&count=20&format=json`
  (city URL-encoded). Keep results whose `admin1` equals the state (full name, e.g.
  `Oregon`) and whose `country_code` or `country` equals the country. Results are
  ranked by population; take the first match.
- No match: error listing up to 5 candidates as `name, admin1, country_code`.
- Memo: normalised text → place, in memory, for the life of the process.
- States match by full name only (decided by Matt): `OR` is not accepted.

### Forecast fetch

```
https://api.open-meteo.com/v1/forecast?latitude=..&longitude=..
 &current=temperature_2m,precipitation,weather_code,is_day
 &hourly=temperature_2m,precipitation_probability,precipitation,weather_code,is_day
 &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,precipitation_sum
 &temperature_unit=fahrenheit&precipitation_unit=inch&timezone=auto&forecast_days=7
```

- One `reqwest::blocking::Client` with a 20 s timeout; a non-2xx status, request
  error or unparsable JSON is
  an error for that request and leaves the old cache in place.
- Converted to weatherd's own `Forecast` (clients never see Open-Meteo's shape):
  place, `fetched` (unix seconds), `utc_offset_seconds`, `current` {time, temp,
  precip, code, is_day}, `hourly` [{time, temp, precip_prob, precip, code, is_day}],
  `daily` [{date, code, hi, lo, precip_prob, precip_sum}]. Times stay as the local
  ISO strings Open-Meteo returns (`2026-12-02T14:00`, `2026-12-02`).
- Cache: GeoNames id → Forecast, in memory. Holds the watched place plus at most a
  few others (builder's call; evict oldest).

### Sync

- A sync thread fetches the watched place every 15 min. A new `watch` resets the
  timer. On failure it retries after 1 min, then keeps the 15 min cadence.
- Fetches for the same place are serialised so a `refresh` racing the timer makes
  one request, not two.

### Shutdown

SIGTERM from systemd: exit. Remove the socket file on the way out if cheap; the
next start removes a stale one anyway.

## Shared code

`src/lib.rs` (or modules shared by both binaries): `Forecast` types, the protocol
request/response types, a blocking client `fn request(req) -> Result<Response>`
(connect, write line, read line; read timeout 5 s for `get`, 45 s for `watch` and
`refresh`, which may make two 20 s HTTP requests), and the WMO-code → (text, day icon,
night icon) table. The statusbar doesn't link this crate (separate repo, egui 0.38
vs eframe): it talks to the socket itself with `serde_json::Value`, which it already
depends on, and carries its own short icon table. Duplicated, small, on purpose.

## Widget

Binary `weather`, app id `me.olenik.weather`, title "Weather".

### Layout (640 px column, top to bottom)

```
┌ Weather ─────────────────────────────────┐
│  Portland, Oregon, US                    │  ← click to edit
│                                          │
│  󰖐  41°   Overcast                       │  ← large
│      H 48°  L 32°   Precip 0.00 in now   │
│                                          │
│  Rest of today                           │
│  23:00  󰖐  40°  ▏          5 %  0.00 in  │
│  00:00  󰖗  39°  ▎██       30 %  0.02 in  │
│  …                                       │
│                                          │
│ [Tue][Wed][Thu][Fri][Sat][Sun][Mon]      │  ← icon, hi/lo, precip %
│ updated 23:15 · Weather data by Open-Meteo.com
└──────────────────────────────────────────┘
```

- Today view: current block (icon, temp, condition text, today's hi/lo, current
  precipitation), then hours from the current local hour to 23:00. If that's
  fewer than a few rows (late evening), builder's call whether to continue into
  tomorrow morning; default: today only.
- Day view (another tile selected): the top block shows the day's name/date, icon,
  condition, hi/lo, chance and total precipitation; then all 24 hours.
- The hour list scrolls if it doesn't fit; the day tiles and footer stay visible.
- The selected tile is highlighted. Day names come from the forecast's dates.
- "Now" and "today" are the place's local time: system UTC + `utc_offset_seconds`,
  computed per frame. (shortcut: a DST change inside the 7 days shifts by an hour
  until the next fetch.) If the cached forecast is from yesterday, tiles start at
  today's date.
- Footer: `updated HH:MM` from `fetched` (`updated Mon 23:15` when it wasn't today;
  muted colour past 1 h, as in the bar), and the Open-Meteo credit.

### Place picker

- Click the place name (or press `/`): it becomes a text field with the current text.
- Enter sends `watch` on the worker thread; the field shows "looking up…". On
  success the field closes and the widget re-reads `get watched`. On failure the
  error shows under the field and the typed text stays.
- Escape in the field: clear it if it has text, else close the field.
- No place set yet (first run): the widget opens with the field open and a hint.

### Data and refresh

- One worker thread does all socket requests (requests in / replies out over
  `mpsc`, coalesced; `ctx.request_repaint()` on reply), like fantical's `spawn_worker`.
- On open: `get watched`. While open: again every 60 s (`request_repaint_after`), and
  when the window regains focus (rate-limited, 30 s). `r`: `refresh watched` then
  `get watched`.
- weatherd not running / socket error: show "weatherd isn't running" with the
  error text instead of data; keep retrying on the 60 s tick.

### Keys

- Escape: picker open → close it (per above); another day selected → back to
  today; otherwise close the window.
- `r` refresh, `/` edit place, Left/Right move the selected day.

### sway

- `for_window [app_id="me.olenik.weather"] resize set width 640 px`
- `scripts/weather-toggle`: copy of `activity-monitor-toggle` (focused → kill,
  open → focus, else focus the last column and launch), no argument.

## Statusbar item (in `~/widgets/statusbar`)

- New worker `src/weather.rs` on the existing update channel: every 60 s (and at
  start) connect to `$XDG_RUNTIME_DIR/weatherd.sock`, send `{"get":"watched"}`,
  read with a 2 s timeout, send `Update::Weather(Option<Weather>)` where
  `Weather { temp_f: i32, code: u8, is_day: bool, fetched: u64 }`.
- Rendering: `<icon> <temp>°`; `󰖐 --` when weatherd is missing or no place is set.
- Stale data (decided by Matt): forecast older than 1 h → item drawn in a muted
  colour; older than 6 h → `󰖐 --`. Age = now − `fetched`, recomputed every tick.
  The thresholds are a pure function with tests. Position: builder's call, next to the clock is natural.
- Click: `actions::weather()` → `/home/matt/.local/bin/weather-toggle`.
- The worker must never block the render loop; errors are swallowed to the
  `None` state. Existing statusbar tests get a case for the click action.

## Icons (Nerd Font, `nf-md-weather-*`)

WMO code groups → icon (night variant where it differs):

| WMO codes | Text | Day | Night |
|---|---|---|---|
| 0 | Clear | 󰖙 sunny | 󰖔 night |
| 1, 2 | Mainly clear / Partly cloudy | 󰖕 partly-cloudy | 󰼱 night-partly-cloudy |
| 3 | Overcast | 󰖐 cloudy | 󰖐 |
| 45, 48 | Fog | 󰖑 fog | 󰖑 |
| 51–57 | Drizzle | 󰖗 rainy | 󰖗 |
| 61–67, 80–82 | Rain / showers | 󰖖 pouring (heavy), 󰖗 otherwise | same |
| 71–77, 85, 86 | Snow | 󰖘 snowy | 󰖘 |
| 95–99 | Thunderstorm | 󰖓 lightning-rainy | 󰖓 |

The builder checks each glyph renders in MesloLGM Nerd Font and swaps any missing one.

## Testing

- Pure, unit-tested: place text parsing and geocoding result matching (fixtures
  from real responses: Portland, Springfield), Open-Meteo JSON → `Forecast`
  (fixture), protocol request/response parsing including errors, WMO table,
  "rest of today" hour selection and local now/today from offset, day tile list.
- weatherd: an integration test that starts the server on a temp socket with a
  fake fetcher (no network) and checks watch/get/refresh/eviction/persistence.
- An `#[ignore]` test that calls the real Open-Meteo once, run by hand.
- The usual: `cargo clippy --all-targets` clean, launch briefly, idle CPU check.

## Install

- `cargo install --path . --root ~/.local` installs `weather` and `weatherd`.
- `install -m755 scripts/weather-toggle ~/.local/bin/`.
- Unit into dotfiles, `systemctl --user daemon-reload && systemctl --user enable --now weatherd`.
- sway rule into dotfiles; update `docs/linux-desktop/README.md` per `AGENTS.md`.
- Rebuild and reinstall the statusbar.

## Left to the builder

Cache size for non-watched places; whether late-evening
"rest of today" spills into tomorrow; bar item position; exact styling and sizes
within the theme.
