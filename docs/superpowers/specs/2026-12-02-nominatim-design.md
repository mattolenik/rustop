# Place search with Nominatim (design)

Date: 2026-12-02. Replaces the place-resolution parts of `2026-12-02-weather-design.md`
(the "City, State, Country" exact-match rule and Open-Meteo geocoding). Everything
else in weatherd, the widget and the statusbar stays.

## Intent

Typing a place should work the way people type it: `seattle wa`, `springfield`,
`london uk`. Today weatherd only accepts `City, Full State Name, Country` and fails on
anything looser. Matt wants a forgiving search that turns loose text into a clear,
unambiguous place, and that place is what weatherd remembers and syncs in the
background.

## Decided with Matt

- Place search uses **Nominatim** (OpenStreetMap). The place name built from
  Nominatim's result (`Seattle, Washington, US`) is what weatherd keys on, remembers
  and watches in the background.
- The **OpenStreetMap id** (e.g. `relation/237385`) is stored with the name to tell
  apart places whose names come out the same (several `Springfield, Pennsylvania, US`).
- Open-Meteo gets **only coordinates** (forecast and AQI already work that way).
- The place picker shows a **list of matches to pick from**.

## Findings that shape it (tested 2026-12-02)

- `nominatim.openstreetmap.org/search?q=…&format=jsonv2&addressdetails=1&featureType=city&accept-language=en`:
  `seattle wa` → Seattle, Washington, US (`relation/237385`); `springfield` → Illinois,
  Massachusetts, Missouri, Ohio; `london uk` → Greater London and City of London.
- Usage policy (OSMF): at most 1 request/s for the whole app; no search-as-you-type;
  a User-Agent that identifies the application; "© OpenStreetMap contributors"
  attribution.
- Open-Meteo geocoding needs a comma (`Seattle, WA`) and its names don't match OSM's,
  so it is dropped rather than kept as a fallback.

## Design

### Data

- `Place` changes from `{ id: u64 /* GeoNames */, name, admin1, country_code, lat, lon }`
  to `{ osm: String /* "relation/237385" */, name, admin1, country_code, lat, lon }`
  (`admin1` may be empty for places without a state, e.g. Singapore).
  `Place::label()` = `"Seattle, Washington, US"` (or `"Singapore, SG"` with no state).
- The forecast cache and memo key on `osm`.
- `~/.local/state/weather/location` becomes one JSON line
  `{"osm":"relation/237385","name":"Seattle","admin1":"Washington","country_code":"US","lat":47.6038,"lon":-122.3301}`,
  written temp-then-rename as now. Restore and background sync never call Nominatim.
  An old plain-text file is searched once at startup (top result), then rewritten as
  JSON; if that search fails, the existing restore error path shows it.

### Nominatim

- Query: `q`, `format=jsonv2`, `addressdetails=1`, `limit=5`, `accept-language=en`,
  and a settlement filter (`featureType=city`, or `settlement` if that keeps towns and
  villages — the builder checks with a small town such as `Sequim wa`).
- Name from `address`: first of `city, town, village, hamlet, municipality`, else the
  result's `name`; `admin1` from `state` (else `province`, `region`, else empty);
  `country_code` uppercased. `osm` = `"{osm_type}/{osm_id}"`.
- Results that build the same label **and** the same `osm` are dropped as duplicates.
  Results with the same label but different `osm` stay, and the list shows them with a
  hint so they can be told apart (the county from `address.county`, else coordinates).
- User-Agent: `weatherd/<version> (desktop weather daemon)`. No contact details.
- weatherd spaces Nominatim requests at least 1 s apart (one shared gate) and memoizes
  search results by normalised query text for the life of the process.
- Timeout 10 s.

### Protocol (weatherd socket)

- New `{"search": "seattle wa"}` → `{"ok":true,"places":[Place, …]}` (up to 5, in
  Nominatim's order). No match → `{"ok":true,"places":[]}`. Nominatim down → error.
- `{"watch": …}` accepts a **Place object** (from `search`) and watches it directly,
  without another lookup. It still accepts **text** for scripts: text is searched and
  the top result watched.
- `{"get": …}` / `{"refresh": …}` keep `"watched"`; text means "top search result",
  as for watch.
- Responses carry `Place` with `osm` instead of `id`; the statusbar only reads
  `"watched"` replies' `current`, `fetched` and `outlook`, so it needs no change.

### Widget

- Place picker: typing does nothing until **Enter** (policy: no search-as-you-type).
  Enter sends `search`; the picker shows "Searching…", then the matches as rows
  (label, plus the hint when labels collide). Click a row, or Up/Down + Enter, to
  watch it. Exactly one match is watched straight away. No matches: inline
  `No places match "…"`; the text stays for editing.
- Escape: match list → back to editing the text → clear text → close picker (one
  level per press, as now).
- Footer adds `© OpenStreetMap contributors` beside the Open-Meteo credit.

### Removed

`place::{parse, choose, PlaceQuery, Candidate}`, `openmeteo::{GEOCODE_URL,
geocode_query, parse_geocode}`, `Fetcher::geocode` (replaced by `Fetcher::search`),
and their fixtures.

## Approaches

1. **Nominatim for search, coordinates for Open-Meteo (chosen by Matt).** Handles loose
   text; stable OSM ids; one request per search; restart needs no lookup.
2. Open-Meteo geocoding plus a local "insert a comma" rewrite: no new service, but
   `london uk` and similar still fail and there's no typo tolerance.
3. Photon (OSM, komoot): allows type-ahead, but the public server is best-effort and
   has had outages.

## Non-goals

Search-as-you-type, typo-correction beyond what Nominatim does, several watched places,
reverse geocoding, geolocation, an email in the User-Agent.

## Anti-goals

- Hitting Nominatim in the background (sync, restart) or more than once a second.
- Losing the remembered place because Nominatim is unreachable.

## Settled after the builder check (my calls)

- **Protocol shape:** `Request::Watch` carries `Target`, an untagged serde enum of
  `Place` or `String`; `get`/`refresh` keep `String`. New `Request::Search(String)`.
  The widget's worker gains `Req::Search(text)` / `Reply::Found(Result<Vec<Place>, String>)`
  and sends `Watch(Target::Place)` when a row is picked; search requests coalesce like
  watch (latest text wins).
- **Restore:** `pending_restore` becomes `Saved::{Place(Place), Text(String)}`.
  `Place` is watched with no Nominatim call. `Text` (an old plain-text file, or any
  line that isn't a valid Place JSON) is searched through the same gate, top result
  watched, file rewritten as JSON; a failed or empty search sets `last_restore_error`
  and retries on the existing retry interval, and **never rewrites or deletes the
  file**. A client watch during that still wins, as now.
- **No lookup on Place:** `watch(Place)` never touches Nominatim, so it works while
  Nominatim is down.
- **Gate and memo live in `Daemon`:** one blocking mutex holding the last request
  `Instant`; the caller sleeps until 1 s (`Timing::search_gap`, 0 in tests) has passed.
  Socket requests run on their own threads and the gate isn't the state lock, so a slow
  search never holds up `get watched`. The memo stores the **list** by normalised text
  (trim, lowercase, collapse spaces); empty lists are memoized, errors are not.
- **Fetcher seam:** `Fetcher::search(&self, q: &str) -> Result<Vec<Place>, String>`
  replaces `geocode`; the real one builds Places from Nominatim (label rules above),
  the daemon tests' fake returns canned lists.
- **Collisions:** "same label" is checked within one result list (≤5). Hint: `address.county`,
  else `lat, lon` to 2 decimals (`47.60, -122.33`). Same `osm` twice → keep the first.
- **Keys:** cache, memo of watched and equality use `osm: String`; the stored
  coordinates are what Open-Meteo gets, even if a later search returns a slightly
  different centre for the same id.
- **Settlement filter fallback:** if neither `featureType=city` nor `settlement` keeps
  `Sequim wa`, drop the filter and keep results whose `addresstype` is one of
  `city, town, village, hamlet, municipality`.

## Left to the builder

Exact list styling; which settlement filter keeps small towns; the hint wording; how
the widget lays out the "Searching…" state.
