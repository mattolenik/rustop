use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use weather::clock;
use weather::daemon::{Daemon, Fetcher, Timing};
use weather::forecast::{AqiHour, Current, Forecast, Place, Quarter};
use weather::outlook::Kind;
use weather::proto::{Request, Response, Target, request_at};

#[derive(Default)]
struct Fake {
    searches: AtomicUsize,
    forecasts: AtomicUsize,
    /// Searches fail.
    fail: AtomicBool,
    fail_forecast: AtomicBool,
    /// The first forecast call takes this and blocks until it receives.
    gate: Mutex<Option<Receiver<()>>>,
    gated: AtomicBool,
    /// AQI every forecast carries.
    aqi: Mutex<Option<u16>>,
    /// First quarter is dry, so rain starts within 15 minutes.
    dry_first: AtomicBool,
    notified: Mutex<Vec<String>>,
}

fn place(id: u64, admin1: &str) -> Place {
    Place {
        osm: format!("relation/{id}"),
        county: String::new(),
        name: "Portland".into(),
        admin1: admin1.into(),
        country_code: "US".into(),
        lat: 0.0,
        lon: 0.0,
    }
}

fn oregon() -> Place {
    place(1, "Oregon")
}

fn maine() -> Place {
    place(2, "Maine")
}

impl Fetcher for Fake {
    fn search(&self, q: &str) -> Result<Vec<Place>, String> {
        self.searches.fetch_add(1, SeqCst);
        if self.fail.load(SeqCst) {
            return Err("fake search failure".into());
        }
        let q = q
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        Ok(if q == "nowhere" {
            vec![]
        } else if q.contains("maine") {
            vec![maine(), oregon()]
        } else {
            vec![oregon(), maine()]
        })
    }
    fn forecast(&self, p: &Place) -> Result<Forecast, String> {
        if self.fail_forecast.load(SeqCst) {
            return Err("fake forecast failure".into());
        }
        let gate = self.gate.lock().unwrap().take();
        if let Some(rx) = gate {
            self.gated.store(true, SeqCst);
            rx.recv().unwrap();
        }
        let n = self.forecasts.fetch_add(1, SeqCst) + 1;
        let aqi = *self.aqi.lock().unwrap();
        Ok(Forecast {
            place: p.clone(),
            fetched: n as i64,
            utc_offset_seconds: 0,
            current: Current {
                time: "2026-12-02T14:00".into(),
                temp: 41.0,
                precip: 0.0,
                code: 3,
                is_day: true,
                ..Default::default()
            },
            hourly: vec![],
            daily: vec![],
            aqi,
            aqi_hourly: aqi
                .map(|aqi| {
                    vec![AqiHour {
                        time: "2026-12-02T14:00".into(),
                        aqi,
                    }]
                })
                .unwrap_or_default(),
            quarters: (0..4)
                .map(|i| {
                    let t = (clock::unix_now() / 900 + i) * 900;
                    let (y, m, d) = clock::civil_from_days(t.div_euclid(86400));
                    let s = t.rem_euclid(86400);
                    Quarter {
                        time: format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}", s / 3600, s % 3600 / 60),
                        code: if i == 0 && self.dry_first.load(SeqCst) {
                            3
                        } else {
                            61
                        },
                        ..Default::default()
                    }
                })
                .collect(),
        })
    }
    fn notify(&self, text: &str) {
        self.notified.lock().unwrap().push(text.into());
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("weatherd-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn setup_in(name: &str, timing: Timing, fake: Fake) -> (Arc<Daemon>, Arc<Fake>, PathBuf) {
    let dir = temp_dir(name);
    let fake = Arc::new(fake);
    let d = Daemon::new(fake.clone(), dir.join("state/location"), timing);
    (d, fake, dir)
}

fn get_watched(d: &Daemon) -> Response {
    d.handle(Request::Get("watched".into()))
}

fn poll(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn fast() -> Timing {
    Timing {
        search_gap: Duration::ZERO,
        ..Default::default()
    }
}

fn watch(p: Place) -> Request {
    Request::Watch(Target::Place(p))
}

fn text(t: &str) -> Request {
    Request::Watch(Target::Text(t.into()))
}

fn json_line(p: &Place) -> String {
    serde_json::to_string(p).unwrap() + "\n"
}

#[test]
fn watch_then_get_is_cached() {
    let (d, fake, _dir) = setup_in("cached", fast(), Fake::default());
    assert_eq!(d.handle(text("portland")).place.unwrap().osm, "relation/1");
    let r = get_watched(&d);
    assert_eq!((r.ok, r.watched), (true, Some(true)));
    get_watched(&d);
    assert_eq!(fake.forecasts.load(SeqCst), 1);
    assert_eq!(fake.searches.load(SeqCst), 1);
}

#[test]
fn spellings_share_cache() {
    let (d, fake, _dir) = setup_in("spellings", fast(), Fake::default());
    assert!(d.handle(text("portland")).ok);
    let r = d.handle(Request::Get("  PORTLAND ".into()));
    assert_eq!((r.ok, r.watched), (true, Some(true)));
    assert_eq!(fake.forecasts.load(SeqCst), 1);
    assert_eq!(fake.searches.load(SeqCst), 1);
}

#[test]
fn refresh_fetches_again() {
    let (d, fake, _dir) = setup_in("refresh", fast(), Fake::default());
    assert!(d.handle(watch(oregon())).ok);
    assert!(d.handle(Request::Refresh("watched".into())).ok);
    assert_eq!(fake.forecasts.load(SeqCst), 2);
    assert_eq!(get_watched(&d).forecast.unwrap().fetched, 2);
}

#[test]
fn aqi_kept_when_refresh_lacks_it() {
    let (d, fake, _dir) = setup_in("aqi", fast(), Fake::default());
    *fake.aqi.lock().unwrap() = Some(42);
    assert!(d.handle(watch(oregon())).ok);
    *fake.aqi.lock().unwrap() = None;
    assert!(d.handle(Request::Refresh("watched".into())).ok);
    let kept = get_watched(&d).forecast.unwrap();
    assert_eq!((kept.aqi, kept.aqi_hourly.len()), (None, 1));
    assert_eq!(
        d.handle(Request::Get("portland maine".into()))
            .forecast
            .unwrap()
            .aqi,
        None
    );
}

#[test]
fn search_returns_places() {
    let (d, _fake, _dir) = setup_in("search", fast(), Fake::default());
    let r = d.handle(Request::Search("portland".into()));
    assert_eq!(r.places, Some(vec![oregon(), maine()]));
}

#[test]
fn search_memoized_including_empty() {
    let (d, fake, _dir) = setup_in("memo", fast(), Fake::default());
    assert!(d.handle(Request::Search("Portland ".into())).ok);
    assert!(d.handle(Request::Search("portland".into())).ok);
    assert_eq!(fake.searches.load(SeqCst), 1);
    for _ in 0..2 {
        assert_eq!(
            d.handle(Request::Search("nowhere".into())).places,
            Some(vec![])
        );
    }
    assert_eq!(fake.searches.load(SeqCst), 2);
}

#[test]
fn search_errors_not_memoized() {
    let fake = Fake {
        fail: AtomicBool::new(true),
        ..Default::default()
    };
    let (d, fake, _dir) = setup_in("searcherr", fast(), fake);
    let r = d.handle(Request::Search("portland".into()));
    assert_eq!(r.error.as_deref(), Some("fake search failure"));
    fake.fail.store(false, SeqCst);
    assert!(d.handle(Request::Search("portland".into())).ok);
    assert_eq!(fake.searches.load(SeqCst), 2);
}

#[test]
fn blank_search_skips_fetcher() {
    let (d, fake, _dir) = setup_in("blanksearch", fast(), Fake::default());
    let r = d.handle(Request::Search("  ".into()));
    assert!(r.ok);
    assert!(r.places.unwrap_or_default().is_empty());
    assert_eq!(fake.searches.load(SeqCst), 0);
}

#[test]
fn watch_place_skips_search() {
    let (d, fake, _dir) = setup_in("watchplace", fast(), Fake::default());
    assert_eq!(d.handle(watch(maine())).place, Some(maine()));
    assert_eq!(fake.searches.load(SeqCst), 0);
}

#[test]
fn watch_text_takes_top_result() {
    let (d, _fake, _dir) = setup_in("watchtext", fast(), Fake::default());
    assert_eq!(d.handle(text("portland")).place, Some(oregon()));
}

#[test]
fn new_watch_evicts_and_persists() {
    let (d, _fake, dir) = setup_in("persist", fast(), Fake::default());
    assert!(d.handle(watch(oregon())).ok);
    assert!(d.handle(watch(maine())).ok);
    let r = get_watched(&d);
    assert_eq!(r.forecast.unwrap().place.admin1, "Maine");
    assert_eq!(
        std::fs::read_to_string(dir.join("state/location")).unwrap(),
        json_line(&maine())
    );
}

#[test]
fn get_other_place_does_not_change_watch() {
    let (d, _fake, _dir) = setup_in("other", fast(), Fake::default());
    assert!(d.handle(watch(oregon())).ok);
    let r = d.handle(Request::Get("portland maine".into()));
    assert_eq!((r.ok, r.watched), (true, Some(false)));
    assert_eq!(get_watched(&d).forecast.unwrap().place.admin1, "Oregon");
}

#[test]
fn no_place_set() {
    let (d, _fake, _dir) = setup_in("noplace", fast(), Fake::default());
    assert_eq!(get_watched(&d).error.as_deref(), Some("no place set"));
}

#[test]
fn unknown_place_errors() {
    let (d, _fake, _dir) = setup_in("unknown", fast(), Fake::default());
    assert_eq!(
        d.handle(text("nowhere")).error.as_deref(),
        Some("No places match \"nowhere\"")
    );
}

#[test]
fn restore_from_state_file() {
    let (d, fake, dir) = setup_in("restore", fast(), Fake::default());
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/location"), json_line(&maine())).unwrap();
    d.start();
    assert!(poll(|| get_watched(&d).ok));
    assert_eq!(get_watched(&d).forecast.unwrap().place.admin1, "Maine");
    assert_eq!(fake.searches.load(SeqCst), 0);
}

#[test]
fn old_text_file_deleted() {
    let (d, fake, dir) = setup_in("oldfile", fast(), Fake::default());
    let file = dir.join("state/location");
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(&file, "Portland, Oregon, US\n").unwrap();
    d.start();
    assert!(poll(|| !file.exists()));
    assert_eq!(get_watched(&d).error.as_deref(), Some("no place set"));
    assert_eq!(fake.searches.load(SeqCst), 0);
}

#[test]
fn restore_retries_after_failure() {
    let timing = Timing {
        retry: Duration::from_millis(100),
        ..fast()
    };
    let (d, fake, dir) = setup_in(
        "retry",
        timing,
        Fake {
            fail_forecast: AtomicBool::new(true),
            ..Default::default()
        },
    );
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/location"), json_line(&oregon())).unwrap();
    d.start();
    assert!(poll(
        || get_watched(&d).error.as_deref() == Some("fake forecast failure")
    ));
    fake.fail_forecast.store(false, SeqCst);
    assert!(poll(|| get_watched(&d).ok));
}

#[test]
fn gate_spaces_searches() {
    let timing = Timing {
        search_gap: Duration::from_millis(200),
        ..Default::default()
    };
    let (d, _fake, _dir) = setup_in("gate", timing, Fake::default());
    let t = Instant::now();
    assert!(d.handle(Request::Search("a".into())).ok);
    assert!(d.handle(Request::Search("b".into())).ok);
    assert!(t.elapsed() >= Duration::from_millis(200));
}

#[test]
fn get_not_blocked_by_search() {
    let timing = Timing {
        search_gap: Duration::from_secs(2),
        ..Default::default()
    };
    let (d, _fake, _dir) = setup_in("gateget", timing, Fake::default());
    assert!(d.handle(watch(oregon())).ok);
    assert!(d.handle(Request::Search("a".into())).ok);
    let d2 = d.clone();
    std::thread::spawn(move || d2.handle(Request::Search("b".into())));
    std::thread::sleep(Duration::from_millis(50)); // let it sleep in the gate
    let t = Instant::now();
    assert!(get_watched(&d).ok);
    assert!(t.elapsed() < Duration::from_millis(500));
}

#[test]
fn background_sync() {
    let timing = Timing {
        sync: Duration::from_millis(150),
        retry: Duration::from_millis(150),
        ..fast()
    };
    let (d, fake, _dir) = setup_in("sync", timing, Fake::default());
    d.start();
    assert!(d.handle(watch(oregon())).ok);
    assert!(poll(|| fake.forecasts.load(SeqCst) >= 3));
}

#[test]
fn sync_notifies_once() {
    let timing = Timing {
        sync: Duration::from_millis(150),
        retry: Duration::from_millis(150),
        ..fast()
    };
    let fake = Fake {
        dry_first: AtomicBool::new(true),
        ..Default::default()
    };
    let (d, fake, _dir) = setup_in("notify", timing, fake);
    d.start();
    assert!(d.handle(watch(oregon())).ok);
    assert!(poll(|| fake.forecasts.load(SeqCst) >= 3));
    let n = fake.notified.lock().unwrap();
    assert_eq!(n.len(), 1, "{n:?}");
    let mins: i64 = n[0]
        .strip_prefix("Light rain in ")
        .and_then(|r| r.strip_suffix(" min"))
        .and_then(|m| m.parse().ok())
        .unwrap_or_else(|| panic!("bad text {:?}", n[0]));
    assert!((5..=30).contains(&mins) && mins % 5 == 0, "{}", n[0]);
}

#[test]
fn client_watch_beats_slow_restore() {
    let (d, fake, dir) = setup_in("race", fast(), Fake::default());
    // Warm Maine's forecast: `fetch` is one-at-a-time, so the client's watch must hit the cache.
    assert!(d.handle(Request::Get("portland maine".into())).ok);
    let (tx, rx) = channel();
    *fake.gate.lock().unwrap() = Some(rx);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/location"), json_line(&oregon())).unwrap();
    d.start();
    assert!(poll(|| fake.gated.load(SeqCst)));
    assert_eq!(
        get_watched(&d).error,
        Some("restoring \"Portland, Oregon, US\"".into())
    );
    assert!(d.handle(watch(maine())).ok);
    tx.send(()).unwrap();
    // The restore fetches Oregon once released; then give it time to (wrongly) take over.
    assert!(poll(|| fake.forecasts.load(SeqCst) == 2));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(get_watched(&d).forecast.unwrap().place.admin1, "Maine");
    assert_eq!(
        std::fs::read_to_string(dir.join("state/location")).unwrap(),
        json_line(&maine())
    );
}

fn raw(sock: &PathBuf, line: &[u8]) -> Response {
    let mut s = UnixStream::connect(sock).unwrap();
    s.write_all(line).unwrap();
    let mut reply = String::new();
    BufReader::new(&s).read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap()
}

#[test]
fn bad_requests_get_errors() {
    let (d, _fake, dir) = setup_in("bad", fast(), Fake::default());
    let sock = dir.join("weatherd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let server = d.clone();
    std::thread::spawn(move || server.serve(listener));
    let r = raw(&sock, b"nonsense\n");
    assert!(!r.ok && r.error.unwrap().starts_with("bad request: "));
    let mut long = vec![b'a'; 5000];
    long.push(b'\n');
    assert_eq!(raw(&sock, &long).error.as_deref(), Some("request too long"));
    assert!(d.handle(watch(oregon())).ok);
    let r = request_at(&sock, &Request::Get("watched".into())).unwrap();
    assert_eq!((r.ok, r.watched), (true, Some(true)));
}

#[test]
fn get_includes_outlook() {
    let (d, _fake, _dir) = setup_in("outlook", fast(), Fake::default());
    assert!(d.handle(watch(oregon())).ok);
    let o = get_watched(&d).outlook.unwrap();
    assert_eq!((o.kind, o.status.as_str()), (Kind::For, "light rain"));
}
