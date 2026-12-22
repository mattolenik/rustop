# Place search with Nominatim Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the exact `City, State, Country` lookup with a Nominatim search that returns a list of places; weatherd keys, stores and watches the picked place (OSM id + coordinates).

**Architecture:** A pure `nominatim` module turns Nominatim's JSON into `Place`s. weatherd gains a `search` request behind a 1 s gate and a memo, watches a `Place` directly (text still works for scripts: top result), and stores the watched `Place` as one JSON line. The widget's picker searches on Enter and shows a pickable list.

**Tech Stack:** Rust 2024, serde/serde_json, reqwest blocking, eframe/egui 0.38.

**Spec:** [docs/superpowers/specs/2026-12-02-nominatim-design.md](../specs/2026-12-02-nominatim-design.md)

## Global Constraints

- Nominatim URL `https://nominatim.openstreetmap.org/search`; query `q`, `format=jsonv2`, `addressdetails=1`, `featureType=city`, `accept-language=en`, `limit=5`. (`featureType=city` keeps towns: `sequim wa` → Sequim, `relation/237795`, tested 2026-12-02, so no post-filter.)
- User-Agent `weatherd/<CARGO_PKG_VERSION> (desktop weather daemon)`. No email or contact details anywhere.
- Search timeout 10 s. Searches at least 1 s apart (`Timing::search_gap`, default 1 s). Never call Nominatim from restore or background sync.
- `Place { osm: String /* "relation/237385" */, name, admin1, country_code, lat, lon }`; `Place::label()` = `"Seattle, Washington, US"`, or `"Singapore, SG"` when `admin1` is empty.
- Location file `~/.local/state/weather/location`: one Place JSON line, written temp-then-rename. A file that doesn't parse as a Place is **deleted** at startup (no migration).
- Wire: `{"search":"seattle wa"}` → `{"ok":true,"places":[…]}`; `{"watch": <Place object or text>}`; `get`/`refresh` take text or `"watched"`.
- No-match error text: `No places match "<text>"` (same in daemon and widget).
- Widget footer: `· Weather data by Open-Meteo.com · © OpenStreetMap contributors`.
- Statusbar is unchanged (it reads only `watched` replies' forecast/outlook).

## Review Focus

1. Old plain-text location file on first start of the new weatherd → file deleted, no crash, widget opens the picker ("no place set"). Test: `old_text_file_deleted` (Task 2).
2. Nominatim down or slow while a place is watched → `get watched` still answers at once; search shows the error inline. Test: `get_not_blocked_by_search` (Task 2).
3. Two results with the same label (e.g. several `Springfield, Pennsylvania, US`) → rows told apart by county, else coordinates. Test: `rows_hint_collisions` (Task 1).
4. A result missing `city/town/…` or `state` (e.g. Singapore) → name falls back to `name`, admin1 empty, label `Singapore, SG`. Test: `parse_falls_back` (Task 1).
5. Escape while a list is shown → back to the text, not closing the picker; Escape while a search is in flight keeps the text. Test: `escape_steps_back_from_list` (Task 3).

---

### Task 1: `Place.osm`, `Place::label`, the `nominatim` parser, row labels

**Files:**
- Modify: `src/forecast.rs` (Place), `src/lib.rs` (add `pub mod nominatim;`), `src/view.rs` (test fixture `id: 1` → `osm`, add `place_rows`), `src/openmeteo.rs` (only what stops compiling), `src/daemon.rs` (only `.id` → `.osm` keying), `tests/daemon.rs` (only what stops compiling)
- Create: `src/nominatim.rs`, `tests/fixtures/nominatim_seattle.json`

**Interfaces:**
- Produces:
  - `Place { pub osm: String, pub name, pub admin1, pub country_code, pub lat: f64, pub lon: f64, #[serde(default, skip_serializing_if = "String::is_empty")] pub county: String }` — `county` is only for list hints (my call: the hint needs it and it costs nothing in the file).
  - `impl Place { pub fn label(&self) -> String }`
  - `nominatim::URL: &str`, `nominatim::query(q: &str) -> Vec<(&'static str, String)>`, `nominatim::parse(json: &str) -> Result<Vec<Place>, String>`
  - `view::place_rows(places: &[Place]) -> Vec<String>`

- [ ] **Step 1: Fixture.** `cp /tmp/claude-1000/-home-matt-widgets-weather/76cfdd33-854f-4528-a0f5-686d0f52c717/scratchpad/nom_seattle.json tests/fixtures/nominatim_seattle.json`; if missing: `curl -s -A "weatherd/0.1.0 (desktop weather daemon)" "https://nominatim.openstreetmap.org/search?q=seattle%20wa&format=jsonv2&addressdetails=1&featureType=city&accept-language=en&limit=5" > tests/fixtures/nominatim_seattle.json` (one result, `relation/237385`).

- [ ] **Step 2: Failing tests** in `src/nominatim.rs`, `src/forecast.rs`, `src/view.rs`:

```rust
// nominatim.rs
#[test] fn parses_seattle() {
    let p = parse(include_str!("../tests/fixtures/nominatim_seattle.json")).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].osm, "relation/237385");
    assert_eq!(p[0].label(), "Seattle, Washington, US");
    assert_eq!(p[0].county, "King County");
    assert!((p[0].lat - 47.6038).abs() < 1e-3 && (p[0].lon + 122.3301).abs() < 1e-3);
}
#[test] fn parse_falls_back() {
    // no city/town/…: use "name"; no state/province/region: admin1 empty
    let p = parse(r#"[{"osm_type":"relation","osm_id":536780,"lat":"1.29","lon":"103.85","name":"Singapore","address":{"country_code":"sg"}}]"#).unwrap();
    assert_eq!(p[0].label(), "Singapore, SG");
    let p = parse(r#"[{"osm_type":"node","osm_id":1,"lat":"0","lon":"0","name":"X","address":{"town":"Sequim","province":"P","country_code":"us"}}]"#).unwrap();
    assert_eq!(p[0].label(), "Sequim, P, US");
}
#[test] fn parse_drops_repeated_osm() { /* two entries with osm_id 7 then one with 8 → osm ["node/7","node/8"], first kept */ }
#[test] fn parse_empty_and_junk() {
    assert_eq!(parse("[]").unwrap(), vec![]);
    assert!(parse("<html>").is_err());
    assert!(parse(r#"{"error":"x"}"#).is_err());
}
#[test] fn query_fields() {
    let q = query("seattle wa");
    for (k, v) in [("q","seattle wa"),("format","jsonv2"),("addressdetails","1"),("featureType","city"),("accept-language","en"),("limit","5")] {
        assert!(q.contains(&(k, v.to_string())), "{k}");
    }
}
// forecast.rs
#[test] fn place_json_round_trip_without_county() {
    // serialize a Place with county "" → no "county" key; deserialize a line without it → county ""
}
// view.rs
#[test] fn rows_hint_collisions() {
    // places: Springfield/Pennsylvania/US county "Delaware County";
    //         Springfield/Pennsylvania/US county "" lat 40.1 lon -75.2;
    //         Springfield/Illinois/US
    assert_eq!(place_rows(&ps), vec![
        "Springfield, Pennsylvania, US · Delaware County",
        "Springfield, Pennsylvania, US · 40.10, -75.20",
        "Springfield, Illinois, US",
    ]);
}
```

- [ ] **Step 3: Run** `cargo test nominatim place_json rows_hint` — Expected: compile errors / FAIL (module and functions missing).

- [ ] **Step 4: Implement.**
  - `Place`: `id: u64` → `osm: String`, add `county`. `label()` joins non-empty `name, admin1, country_code` with `", "` (move the logic of `ui::place_text` here; Task 3 deletes `place_text`).
  - `nominatim::parse`: name = first non-empty of `address.{city,town,village,hamlet,municipality}`, else top-level `name`; admin1 = `address.{state,province,region}` else `""`; `country_code` uppercased; `county` = `address.county` or `""`; `lat`/`lon` are strings in jsonv2 → `f64` (unparseable → skip that result); `osm = format!("{osm_type}/{osm_id}")`; same `osm` twice → keep first. Errors are `Err(String)` with the serde message.
  - `place_rows`: label, plus `" · " + hint` when another place in the slice has the same label; hint = county if non-empty, else `format!("{:.2}, {:.2}", lat, lon)`.
  - Keep the build green with the smallest edits: `daemon.rs` cache keys become `String` (`place.osm.clone()`, compare `w.osm == place.osm`); `openmeteo::parse_geocode` sets `osm: format!("geonames/{}", p.id)` (deleted in Task 2); fix test fixtures that construct `Place`.

- [ ] **Step 5: Run** `cargo test && cargo clippy --all-targets` — Expected: all pass, no warnings.

- [ ] **Step 6: Commit** `feat: Place keyed by OSM id, Nominatim parser and list rows`.

---

### Task 2: weatherd: `search`, Place watch, JSON location file, gate and memo

**Files:**
- Modify: `src/proto.rs`, `src/daemon.rs`, `src/bin/weatherd.rs`, `src/openmeteo.rs`, `src/lib.rs`, `tests/daemon.rs`
- Delete: `src/place.rs`, `tests/fixtures/geocode_portland.json`, `tests/fixtures/geocode_springfield.json`

**Interfaces:**
- Consumes: Task 1's `Place`, `Place::label`, `nominatim::{URL, query, parse}`.
- Produces:
  - `proto::Target` — `#[serde(untagged)] enum Target { Place(Place), Text(String) }` (Place first).
  - `proto::Request { Watch(Target), Get(String), Refresh(String), Search(String) }` (lowercase tags as now).
  - `Response.places: Option<Vec<Place>>` (`skip_serializing_if = "Option::is_none"`), `Response::places(Vec<Place>) -> Response`.
  - `Fetcher::search(&self, q: &str) -> Result<Vec<Place>, String>` replaces `geocode`.
  - `Timing { sync, retry, search_gap: Duration }`, default `search_gap` 1 s.

- [ ] **Step 1: Failing tests.**
  - `proto.rs`: `request_wire_format` gains `{"search":"seattle wa"}` ↔ `Request::Search`, `{"watch":"seattle wa"}` → `Watch(Target::Text(..))`, and a Place object under `"watch"` → `Watch(Target::Place(..))`; `places_wire_format`: `Response::places(vec![])` → `{"ok":true,"places":[]}`.
  - `tests/daemon.rs`: replace `geocode`/`Candidate` in `Fake` with `search(q)`: counts in `searches`; `fail` → `Err("fake search failure")` (forecast keeps its own failure via a separate `fail_forecast: AtomicBool`); `q` normalising to `"nowhere"` → `Ok(vec![])`; else `[oregon(), maine()]` with osm `relation/1`, `relation/2`, name `Portland`, cc `US`. Move `gate`/`gated` to the first `forecast` call. `setup_in` callers use `fast()` = `Timing { search_gap: Duration::ZERO, ..Default::default() }` unless the test sets its own. Keep and adapt every existing test; the changed or new ones:

```rust
#[test] fn search_returns_places()          // Search("portland") → places == [oregon, maine]
#[test] fn search_memoized_including_empty() // "Portland ", "portland" → searches == 1; "nowhere" twice → 1 more
#[test] fn search_errors_not_memoized()      // fail → err; clear fail → same text searches again (searches == 2)
#[test] fn watch_place_skips_search()        // Watch(Target::Place(maine())) ok, searches == 0
#[test] fn watch_text_takes_top_result()     // Watch(Text("portland")).place == oregon
#[test] fn unknown_place_errors()            // Watch(Text("nowhere")).error == Some("No places match \"nowhere\"")
#[test] fn new_watch_evicts_and_persists()   // file == serde_json::to_string(&maine()) + "\n"
#[test] fn restore_from_state_file()         // file = maine JSON line → watched Maine, searches == 0
#[test] fn old_text_file_deleted()           // file "Portland, Oregon, US\n" → start(); poll file gone; get watched error == "no place set"; searches == 0
#[test] fn restore_retries_after_failure()   // fail_forecast; error "fake forecast failure"; clear → ok
#[test] fn gate_spaces_searches()            // search_gap 200 ms; Search("a"), Search("b") → elapsed >= 200 ms
#[test] fn get_not_blocked_by_search()       // search_gap 2 s; Search("a") then Search("b") on a thread (sleeps in gate);
                                             // with a watched place, get watched answers within 500 ms
#[test] fn client_watch_beats_slow_restore() // see below
```

  `client_watch_beats_slow_restore`: `fetch` is one-at-a-time, so the client's watch must hit the cache while the restore's fetch is blocked. Warm it with `d.handle(Request::Get("portland maine".into()))` (the fake returns `[maine(), oregon()]` for a query containing `"maine"`; `get` doesn't persist or watch). Then set `fake.gate`, write the Oregon JSON file, `start()`, poll `gated`, assert `get watched` error == `restoring "Portland, Oregon, US"`, `Watch(Target::Place(maine()))` succeeds (cached, no fetch), release the gate, poll `forecasts == 2`, sleep 100 ms, assert watched is Maine and the file holds Maine's JSON line.

- [ ] **Step 2: Run** `cargo test` — Expected: compile errors in `proto`/`tests/daemon.rs`.

- [ ] **Step 3: Implement.**
  - `proto.rs`: types above; `request_at` timeouts unchanged (search uses 45 s).
  - `daemon.rs`:
    - `State.memo: HashMap<String, Vec<Place>>`, `pending_restore: Option<Place>`; field `search_gate: Mutex<Option<Instant>>` on `Daemon` (not the state lock).
    - `fn search(&self, text) -> Result<Vec<Place>, String>`: memo hit → clone; else lock the gate, sleep until `last + search_gap`, call `fetcher.search`, set `last = Instant::now()` (also after an error), release; memoize `Ok` only. Normalise: trim, lowercase, collapse runs of whitespace.
    - `fn top(&self, text) -> Result<Place, String>`: first of `search`, else `No places match "{text}"`.
    - `target(text)`: `"watched"` as now (RESTORING message uses `place.label()`), else `top`.
    - `handle`: `Search(t)` → `Response::places`; `Watch(Target::Place(p))` → `watch(p, false)`; `Watch(Target::Text(t))` → `top(t.trim())` then `watch`.
    - `watch(place: Place, restore: bool)`: as now but keyed by `osm`; restore yields when `watched.is_some()` or `pending_restore`'s osm differs. `persist(&Place)` writes `serde_json::to_string(place)? + "\n"`, temp-then-rename.
    - `start()`: read file; `serde_json::from_str::<Place>(trim)` ok → `pending_restore`; otherwise (bad JSON or empty) `remove_file` and log `weatherd: dropped old location file`; missing file → nothing.
  - `weatherd.rs`: `HttpFetcher::search` = `get(nominatim::URL, &nominatim::query(q), SEARCH_TIMEOUT /* 10 s */)` then `nominatim::parse`; client UA `concat!("weatherd/", env!("CARGO_PKG_VERSION"), " (desktop weather daemon)")`; update the `TIMEOUT` comment (search + forecast + AQI fit in 45 s). Replace the ignored live test with `live_seattle`: `search("seattle wa")[0]` has osm `relation/237385` and label `Seattle, Washington, US`; `search("sequim wa")[0].name == "Sequim"`; forecast of the Seattle place has 192 hourly, 8 daily.
  - Delete `src/place.rs`, `pub mod place;`, `openmeteo::{GEOCODE_URL, geocode_query, parse_geocode, RawPlace…}` and their tests, the geocode fixtures.

- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets` — Expected: all pass, no warnings. Then `cargo test --bin weatherd -- --ignored live_seattle` — Expected: PASS (network; the 1 s gate isn't in `HttpFetcher`, so the test sleeps 1 s between its two searches).

- [ ] **Step 5: Commit** `feat(weatherd): Nominatim search, watch by place, JSON location file`.

---

### Task 3: Widget picker: search on Enter, pick from a list

**Files:**
- Modify: `src/ui.rs`

**Interfaces:**
- Consumes: `Request::{Search, Watch(Target::Place)}`, `Response.places`, `Place::label`, `view::place_rows`.
- Produces (ui-internal): `Req::{Get, Refresh, Search(String), Watch(Place)}`, `Reply::Found(Result<Vec<Place>, String>)`, `Picker { text, busy, error, matches: Option<Vec<Place>>, sel: usize }`, `fn found(p: &mut Picker, r: Result<Vec<Place>, String>) -> Option<Place>`, `fn list_key(p: &mut Picker, key: Key) -> Option<Place>`, `EscapeAction::BackToText`.

- [ ] **Step 1: Failing tests** (in `ui.rs` tests):

```rust
#[test] fn coalesce_latest_search_and_watch()  // [Search("a"), Watch(x), Search("b"), Refresh] → search Some("b"), watch Some(x), refresh true
#[test] fn found_one_watches_it()              // Ok([oregon]) → Some(oregon), p.busy stays true
#[test] fn found_many_lists_them()             // Ok([a,b]) → None, matches Some([a,b]), sel 0, busy false
#[test] fn found_none_says_so()                // text "nowhere", Ok([]) → None, error Some("No places match \"nowhere\""), text kept
#[test] fn found_error_shows_it()              // Err("x") → error Some("x"), busy false
#[test] fn list_keys_move_and_pick()           // Down, Down (clamps at last), Up → sel 1; Enter → Some(matches[1]), busy true
#[test] fn escape_steps_back_from_list()       // matches Some → BackToText (matches None, text kept) → ClearPicker → ClosePicker
// keep escape_order and escape_keeps_text_while_looking_up passing
```

- [ ] **Step 2: Run** `cargo test --bin weather` — Expected: compile errors / FAIL.

- [ ] **Step 3: Implement.**
  - Worker: coalesced batch runs the latest `Search` (→ `Reply::Found(answer(request(&Request::Search(t)), |r| r.places))`), then the latest `Watch(place)` (→ `Request::Watch(Target::Place(place))`, `Reply::Watched`), then refresh/get as now.
  - `tick`: `Found(r)` → `found(picker, r)`; `Some(place)` → send `Req::Watch(place)`. Refocus the text on error.
  - `place_line`: Enter in the text field sends `Req::Search(text)` (`busy`, shows `Searching…`). With `matches`, show the query as a dim label and one clickable row per `place_rows` entry, the `sel` row highlighted (SURFACE0 fill or similar); click → `busy`, send `Req::Watch`. Busy after a pick shows `Setting place…`.
  - `handle_keys`: when `matches` is shown, consume ArrowUp/ArrowDown/Enter for `list_key` before the day-stepping keys.
  - `escape`: busy → keep (as now); `matches` → `BackToText` (clear `matches`, refocus text); then clear text; then close.
  - Hint text `Search for a place (e.g. seattle wa)`; delete `place_text` and `HINT`'s old value; use `Place::label()`.
  - Footer: append `· © OpenStreetMap contributors` after the Open-Meteo credit, same size and colour.

- [ ] **Step 4: Run** `cargo test && cargo clippy --all-targets && cargo build --release` — Expected: all pass, no warnings.

- [ ] **Step 5: Commit** `feat(widget): place search list with Nominatim results`.

---

### Task 4: Visual check on the agent-desktop MCP (controller, no commit)

Never Matt's live desktop. Launch the release `weatherd` and `weather` through the scratchpad `launch.sh` with the private `XDG_RUNTIME_DIR=/run/user/1000/wtm`, `XDG_STATE_HOME=/run/user/1000/wtm/state`, `WAYLAND_DISPLAY=/run/user/1000/wayland-2`. Seed `state/weather/location` with the old text `Seattle, Washington, US` first.

- [ ] Start: the file is gone and the picker opens.
- [ ] `springfield` + Enter → list of several; Down/Down/Enter picks the third; the forecast shows it; the file holds its JSON line.
- [ ] `seattle wa` + Enter → watched straight away (one match).
- [ ] `zzzzqq` + Enter → `No places match "zzzzqq"` inline, text kept.
- [ ] Escape from a list → text; again → cleared; again → picker closed.
- [ ] Footer shows `© OpenStreetMap contributors`.
- [ ] Stop the test processes.
