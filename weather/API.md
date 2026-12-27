# weatherd API

`weatherd` is a per-user daemon that fetches forecasts from [Open-Meteo](https://open-meteo.com/),
looks up place names with OpenStreetMap's Nominatim, and keeps the results in memory. Other
processes reach it in three ways:

| Channel | Direction | Use it for |
|---|---|---|
| [Unix socket](#socket) | request and reply | Forecasts, place search, choosing the watched place |
| [State file](#state-file) | read only | The watched place's name and coordinates, without the daemon |
| [Desktop notification](#rain-notification) | daemon to user | Nothing to call: a rain warning the daemon sends itself |

The daemon takes no arguments and has no config file. It reads `XDG_RUNTIME_DIR`,
`XDG_STATE_HOME` and `HOME`, and logs to stderr (`journalctl --user -u weatherd`).

## Socket

### Transport

- **Address:** a Unix stream socket at `$XDG_RUNTIME_DIR/weatherd.sock`, or `/tmp/weatherd.sock`
  when `XDG_RUNTIME_DIR` is unset, empty or not an absolute path.
- **Framing:** send one JSON object followed by `\n`. The daemon answers with one JSON object
  followed by `\n` and closes the connection. Closing your write side in place of the `\n` also
  works.
- **One request per connection.** Anything after the first line is ignored.
- **Request size:** at most 4096 bytes, not counting the `\n`.
- **Daemon timeouts:** 5 s to receive the request line, 5 s per write of the reply.
- **Access control:** file permissions only. There is no authentication and no version field.
- **Not running:** the connect fails (no socket file, or connection refused).

A `get` reply with a forecast is about 40 KB on one line.

### Quick start

```sh
printf '{"get":"watched"}\n' \
  | socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/weatherd.sock" \
  | jq .forecast.current
```

`socat` stops waiting 0.5 s after stdin ends. That is enough for a cached `get`; for requests
that go to the network add `-t 45`.

```python
import json, os, socket

def weatherd(request, timeout=45):
    path = os.path.join(os.environ.get("XDG_RUNTIME_DIR") or "/tmp", "weatherd.sock")
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(timeout)
        s.connect(path)
        s.sendall((json.dumps(request) + "\n").encode())
        return json.loads(s.makefile().readline())

print(weatherd({"get": "watched"})["forecast"]["current"]["temp"])
```

Rust code in this crate calls `weather::proto::request(&Request::Get("watched".into()))`, which
returns a `Response` ([src/proto.rs](src/proto.rs)).

### Requests

A request is an object with exactly one key, the command name. A second key, an unknown
command or a wrong value type is a `bad request` error.

| Request | Does | Successful reply |
|---|---|---|
| `{"get": <target>}` | Returns the forecast for a place | `ok`, `watched`, `forecast`, sometimes `outlook` |
| `{"refresh": <target>}` | Fetches the forecast again now | `ok` only |
| `{"search": "<text>"}` | Lists places matching the text | `ok`, `places` |
| `{"watch": "<text>"}` or `{"watch": <Place>}` | Makes a place the watched one | `ok`, `place` |

`<target>` is a string: either the literal `"watched"`, meaning the watched place, or place
text such as `"seattle wa"`. Place text is searched and the first result is used. Leading and
trailing whitespace is ignored in all text.

#### get

```json
{"get":"watched"}
{"get":"portland maine"}
```

- Answers from the cache when the place is cached, without touching the network. Otherwise it
  fetches first.
- Never changes the watched place. `watched` in the reply says whether the place you got is
  the watched one.
- `outlook` is worked out at reply time from the cached forecast and the daemon's clock, and
  is left out when no precipitation is in view. See [Outlook](#outlook).
- A cached forecast for a place that is not watched is never refreshed in the background. It
  stays as fetched until a `refresh`, or until it is evicted.

```json
{"ok":true,"watched":true,"forecast":{...},"outlook":{"kind":"in","status":"light rain","at":1797940800}}
```

#### refresh

```json
{"refresh":"watched"}
```

Fetches from Open-Meteo and replaces the cached forecast. The reply is only `{"ok":true}`;
send a `get` afterwards to read the new data. On failure the old forecast stays in the cache.

Two refreshes of the same place that overlap share one fetch.

#### search

```json
{"search":"seattle wa"}
```

```json
{"ok":true,"places":[{"osm":"relation/237385","name":"Seattle","admin1":"Washington","country_code":"US","lat":47.6038321,"lon":-122.330062,"county":"King County"}]}
```

- Returns up to 5 [Place](#place) objects, best match first. Only cities, towns and villages
  are searched, and names come back in English.
- No match is `{"ok":true,"places":[]}`, not an error. Blank text gives the same without a
  network call.
- Results are kept for the life of the daemon, keyed by the text lowercased with runs of
  whitespace collapsed. Failed searches are not kept.
- The daemon sends at most one search per second to Nominatim. Further searches wait in line,
  so a search can take several seconds when others are queued.

#### watch

```json
{"watch":"seattle wa"}
{"watch":{"osm":"relation/237385","name":"Seattle","admin1":"Washington","country_code":"US","lat":47.6038321,"lon":-122.330062}}
```

```json
{"ok":true,"place":{"osm":"relation/237385","name":"Seattle","admin1":"Washington","country_code":"US","lat":47.6038321,"lon":-122.330062}}
```

The watched place is the one the daemon refreshes every 15 minutes, warns about rain for, and
restores after a restart. There is exactly one, or none before the first `watch`.

- **With text:** the daemon searches and watches the first result. No result is the error
  `No places match "<text>"`.
- **With a Place:** the daemon uses the object as given and does not search. Pass an entry
  from a `search` reply to watch a result other than the first.
- **Order of work:** the forecast is fetched if not cached, then the [state file](#state-file)
  is written, then the place becomes watched. If either step fails the reply is an error and
  the watched place is unchanged.
- **Already watched:** a place with the same `osm` as the watched one is echoed back and
  nothing else happens.

The daemon does not check a Place object against OpenStreetMap. `osm` is the identity and
cache key, and `lat`/`lon` are what the forecast is fetched for, so a made-up Place with its
own `osm` string watches arbitrary coordinates.

### Reply

Every reply is one object. `ok` is always present. The other keys are left out, not set to
null, when they do not apply.

| Key | Type | Present |
|---|---|---|
| `ok` | bool | Always |
| `error` | string | When `ok` is false |
| `forecast` | [Forecast](#forecast) | `get` |
| `watched` | bool | `get`: the forecast's place is the watched place |
| `outlook` | [Outlook](#outlook) | `get`, when precipitation is in view |
| `places` | array of [Place](#place) | `search` |
| `place` | [Place](#place) | `watch` |

Ignore keys you do not know: fields have been added over time and may be again.

### Errors

A failed request is `{"ok":false,"error":"<message>"}`. Two messages are stable and meant to
be matched; treat the rest as text to show.

| `error` | Meaning |
|---|---|
| `no place set` | `"watched"` was asked for and nothing is watched |
| `restoring "<label>"` (match the prefix `restoring`) | The daemon just started and is still fetching the saved place. Try again shortly |
| `No places match "<text>"` | Place text had no search result |
| `bad request: <detail>` | The line was not a valid request, or none arrived within 5 s |
| `request too long` | The line was over 4096 bytes |
| `write <path>: <detail>` | `watch` could not save the state file |
| anything else | A network, HTTP or parse failure from Open-Meteo or Nominatim, passed through |

When the saved place cannot be fetched at startup, `"watched"` requests return that fetch
error in place of `restoring ...`, and the daemon retries every 60 s.

### Timing

How long a reply takes depends on what the daemon has to fetch.

| Request | Upper bound |
|---|---|
| `{"get":"watched"}` once the place is cached | Immediate; it never waits on a search or fetch in progress |
| `search`, when the text was not searched before | 10 s, plus the queue for the one-per-second limit |
| `refresh`, or `get` of a place not cached | 25 s for the fetch, plus a search for new place text, plus the queue |

Forecast fetches run one at a time across the whole daemon, so a fetch queues behind any
other in progress. The widget's own client waits 5 s for `get` and 45 s for everything else.
The status bar polls `{"get":"watched"}` once a minute with a 2 s timeout.

## Data types

### Units and conventions

- **Units:** °F, mph, inches. They are fixed.
- **Local times:** strings such as `"2026-12-22T02:15"`, in the place's own time zone with no
  zone marker. Unix time is the local time minus `utc_offset_seconds`.
- **Unix times:** integer seconds (`fetched`, `outlook.at`).
- **Missing numbers:** a value Open-Meteo did not send becomes `0`, and a missing `is_day`
  becomes `false`. The fields are never null, so a real zero and a gap look the same. The one
  exception is `aqi`, which is null when unknown.
- **`code`:** a [WMO weather code](#weather-codes).

### Place

```json
{"osm":"relation/237385","name":"Seattle","admin1":"Washington","country_code":"US","lat":47.6038321,"lon":-122.330062,"county":"King County"}
```

| Field | Type | Meaning |
|---|---|---|
| `osm` | string | OpenStreetMap type and id, `"<type>/<id>"`. The place's identity and cache key |
| `name` | string | City, town or village name |
| `admin1` | string | State, province or region; may be `""` |
| `country_code` | string | Two-letter country code in upper case; may be `""` |
| `lat`, `lon` | number | Decimal degrees |
| `county` | string | Optional, and omitted when empty. Only useful for telling same-named places apart |

In a request, every field but `county` is required. The display label used in messages is
`name`, `admin1` and `country_code` joined with `", "`, skipping empty ones.

### Forecast

| Field | Type | Meaning |
|---|---|---|
| `place` | [Place](#place) | The place this forecast is for |
| `fetched` | integer | Unix time the forecast was fetched |
| `utc_offset_seconds` | integer | The place's offset from UTC, for example `-28800` |
| `current` | [Current](#current) | Conditions now |
| `hourly` | array of [Hour](#hour) | Normally 192 entries: yesterday 00:00 through 23:00 six days ahead |
| `daily` | array of [Day](#day) | Normally 8 entries: `[0]` is yesterday, `[1]` is today |
| `quarters` | array of [Quarter](#quarter) | Up to 64 quarter-hour slots (16 hours), starting with the current one |
| `aqi` | integer or null | US air quality index now |
| `aqi_hourly` | array of `{time, aqi}` | Hourly US AQI (`us_aqi`) for 5 days from today 00:00; hours with no value are left out |

"Yesterday" and "today" are the place's local dates at fetch time. Array lengths follow what
Open-Meteo returned, so read `.length` and do not assume the usual counts.

Air quality comes from a second request. If it fails, the forecast is still returned with
`aqi` null, and `aqi_hourly` keeps the values from the previous fetch (or is empty when there
was none).

### Current

```json
{"time":"2026-12-22T02:15","temp":32.5,"precip":0.0,"code":0,"is_day":false,"feels":26.4,"humidity":92,"wind":4.7,"gusts":8.3,"uv":0.0}
```

| Field | Type | Meaning | Open-Meteo variable |
|---|---|---|---|
| `time` | local time | The time step the values are for | `time` |
| `temp` | number | Air temperature, °F | `temperature_2m` |
| `feels` | number | Apparent temperature, °F | `apparent_temperature` |
| `precip` | number | Precipitation, inches | `precipitation` |
| `code` | integer | Weather code | `weather_code` |
| `is_day` | bool | True when Open-Meteo sends `1` (daylight). As of `time`, not of the reply | `is_day` |
| `humidity` | integer | Relative humidity, percent | `relative_humidity_2m` |
| `wind` | number | Wind speed, mph | `wind_speed_10m` |
| `gusts` | number | Wind gusts, mph | `wind_gusts_10m` |
| `uv` | number | UV index | `uv_index` |

Values are passed through from Open-Meteo's forecast API. Its documentation says what each
variable measures, including the period a `precipitation` figure covers.

### Hour

Same fields as [Current](#current), from Open-Meteo's hourly series, plus:

| Field | Type | Meaning | Open-Meteo variable |
|---|---|---|---|
| `precip_prob` | integer | Chance of precipitation, percent | `precipitation_probability` |

### Day

```json
{"date":"2026-12-21","code":51,"hi":39.5,"lo":32.1,"precip_prob":23,"precip_sum":0.004,"sunrise":"2026-12-21T07:54","sunset":"2026-12-21T16:20","wind_max":10.4,"gust_max":28.0,"uv_max":1.55}
```

| Field | Type | Meaning | Open-Meteo variable |
|---|---|---|---|
| `date` | string | Local date, `YYYY-MM-DD` | `time` |
| `code` | integer | The day's weather code | `weather_code` |
| `hi` | number | High temperature, °F | `temperature_2m_max` |
| `lo` | number | Low temperature, °F | `temperature_2m_min` |
| `precip_prob` | integer | Highest chance of precipitation, percent | `precipitation_probability_max` |
| `precip_sum` | number | Total precipitation, inches | `precipitation_sum` |
| `sunrise`, `sunset` | local time | `""` when unknown | `sunrise`, `sunset` |
| `wind_max` | number | Highest wind speed, mph | `wind_speed_10m_max` |
| `gust_max` | number | Highest gust, mph | `wind_gusts_10m_max` |
| `uv_max` | number | Highest UV index | `uv_index_max` |

### Quarter

```json
{"time":"2026-12-22T02:15","code":0,"precip":0.0}
```

| Field | Type | Meaning |
|---|---|---|
| `time` | local time | The 15-minute time step |
| `code` | integer | Weather code for the slot |
| `precip` | number | Precipitation for the slot, inches |

These are Open-Meteo's `minutely_15` series (`weather_code`, `precipitation`). Slots it sent
without a code are left out, so the list can have gaps. The [outlook](#outlook) treats `time`
as the start of a slot that lasts 15 minutes.

### Outlook

```json
{"kind":"in","status":"light rain","at":1797940800}
```

A one-line answer to "is it precipitating, or about to?", derived from `quarters`.

| Field | Type | Meaning |
|---|---|---|
| `kind` | `"for"` or `"in"` | `"for"`: precipitating now. `"in"`: dry now, precipitation coming |
| `status` | string | What kind, from the list below |
| `at` | integer | Unix time. For `"for"`, when the current status ends. For `"in"`, when it starts |

- **`"for"`** is chosen when the current slot has a precipitating code. `at` is the end of the
  run of back-to-back slots with the same `status`, capped at 12 hours from now. A change
  from `light rain` to `rain` ends the run, so `at` is not always when it turns dry.
- **`"in"`** is chosen otherwise, for the first slot with a precipitating code that starts
  within 12 hours.
- **Omitted** when neither applies, or when the cached quarters are all in the past.

`status` is one of: `drizzle`, `freezing drizzle`, `light rain`, `rain`, `heavy rain`,
`freezing rain`, `light snow`, `snow`, `heavy snow`, `showers`, `snow showers`,
`thunderstorm`.

### Weather codes

`code` is the WMO code Open-Meteo reports. The daemon passes it through unchanged; this is how
the widget and the outlook read it ([src/wmo.rs](src/wmo.rs)).

| Code | Widget description | Outlook `status` |
|---|---|---|
| 0 | Clear | none |
| 1 | Mainly clear | none |
| 2 | Partly cloudy | none |
| 3 | Overcast | none |
| 45, 48 | Fog | none |
| 51, 53, 55 | Drizzle | `drizzle` |
| 56, 57 | Drizzle | `freezing drizzle` |
| 61 | Rain | `light rain` |
| 63 | Rain | `rain` |
| 65 | Heavy rain | `heavy rain` |
| 66 | Freezing rain | `freezing rain` |
| 67 | Heavy rain | `freezing rain` |
| 71 | Snow | `light snow` |
| 73, 77 | Snow | `snow` |
| 75 | Snow | `heavy snow` |
| 80, 81 | Rain | `showers` |
| 82 | Heavy rain | `showers` |
| 85, 86 | Snow | `snow showers` |
| 95 to 99 | Thunderstorm | `thunderstorm` |
| other | Unknown | none |

## State file

- **Path:** `$XDG_STATE_HOME/weather/location`, or `~/.local/state/weather/location` when
  `XDG_STATE_HOME` is unset, empty or not an absolute path.
- **Content:** the watched [Place](#place) as one line of JSON.
- **Written:** when a `watch` request changes the watched place, by writing a temporary file
  and renaming it, so a reader never sees half a file.
- **Absent:** until the first `watch`.

Read it when you only need the place, for example its coordinates, and do not want to depend
on the daemon running. brightness-panel does this to give sunsetr a location.

Treat it as read only. The daemon reads it once, at startup, so an edit has no effect until a
restart; use `watch` to change the place. A file the daemon cannot parse at startup is
deleted.

## Rain notification

After each 15-minute refresh of the watched place, the daemon looks at the
[outlook](#outlook). When it is `"in"` and starts within 30 minutes, the daemon runs:

```sh
notify-send -a Weather "Light rain in 20 min"
```

- **Text:** the status with a capital first letter, then the minutes rounded to 5, never less
  than 5.
- **Once per spell:** no second notification until the precipitation has started, or has
  moved more than 2 hours away, or has left the outlook.
- **Reset:** watching a different place clears the "already warned" mark.

To react to these, match notifications whose application name is `Weather`. Only the watched
place is checked, and only at the refresh, so a warning can arrive up to 15 minutes after the
forecast first shows rain.

## Daemon behaviour

| Behaviour | Value |
|---|---|
| Refresh of the watched place | Every 15 minutes; 60 s after a failed fetch |
| Forecast cache | In memory, 5 places. The watched place is never evicted; the oldest fetch goes first |
| Search results | In memory, kept until the daemon stops |
| Startup | Reads the state file and fetches that place; `"watched"` requests fail with `restoring ...` until it lands |
| Single instance | A lock on `$XDG_RUNTIME_DIR/weatherd.lock`. A second `weatherd` exits with status 0 |
| Restart | The cache is lost and rebuilt; the watched place is restored from the state file |

Start it with the user unit in [systemd/weatherd.service](systemd/weatherd.service):

```sh
install -Dm644 systemd/weatherd.service ~/.config/systemd/user/weatherd.service
systemctl --user enable --now weatherd
```
