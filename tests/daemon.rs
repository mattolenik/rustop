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
use weather::place::Candidate;
use weather::proto::{Request, Response, request_at};

#[derive(Default)]
struct Fake {
    geocodes: AtomicUsize,
    forecasts: AtomicUsize,
    fail: AtomicBool,
    /// The first geocode call takes this and blocks until it receives.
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
        osm: format!("geonames/{id}"),
        county: String::new(),
        name: "Portland".into(),
        admin1: admin1.into(),
        country_code: "US".into(),
        lat: 0.0,
        lon: 0.0,
    }
}

impl Fetcher for Fake {
    fn geocode(&self, _city: &str) -> Result<Vec<Candidate>, String> {
        if self.fail.load(SeqCst) {
            return Err("fake geocode failure".into());
        }
        let gate = self.gate.lock().unwrap().take();
        if let Some(rx) = gate {
            self.gated.store(true, SeqCst);
            rx.recv().unwrap();
        }
        self.geocodes.fetch_add(1, SeqCst);
        Ok(vec![
            Candidate {
                place: place(5746545, "Oregon"),
                country: "United States".into(),
            },
            Candidate {
                place: place(4975802, "Maine"),
                country: "United States".into(),
            },
        ])
    }
    fn forecast(&self, p: &Place) -> Result<Forecast, String> {
        if self.fail.load(SeqCst) {
            return Err("fake forecast failure".into());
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

const OREGON: &str = "Portland, Oregon, US";
const MAINE: &str = "Portland, Maine, US";

#[test]
fn watch_then_get_is_cached() {
    let (d, fake, _dir) = setup_in("cached", Timing::default(), Fake::default());
    assert_eq!(
        d.handle(Request::Watch(OREGON.into())).place.unwrap().osm,
        "geonames/5746545"
    );
    let r = get_watched(&d);
    assert_eq!((r.ok, r.watched), (true, Some(true)));
    get_watched(&d);
    assert_eq!(fake.forecasts.load(SeqCst), 1);
    assert_eq!(fake.geocodes.load(SeqCst), 1);
}

#[test]
fn spellings_share_cache() {
    let (d, fake, _dir) = setup_in("spellings", Timing::default(), Fake::default());
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    let r = d.handle(Request::Get("portland , OREGON, us".into()));
    assert_eq!((r.ok, r.watched), (true, Some(true)));
    assert_eq!(fake.forecasts.load(SeqCst), 1);
}

#[test]
fn refresh_fetches_again() {
    let (d, fake, _dir) = setup_in("refresh", Timing::default(), Fake::default());
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    assert!(d.handle(Request::Refresh("watched".into())).ok);
    assert_eq!(fake.forecasts.load(SeqCst), 2);
    assert_eq!(get_watched(&d).forecast.unwrap().fetched, 2);
}

#[test]
fn aqi_kept_when_refresh_lacks_it() {
    let (d, fake, _dir) = setup_in("aqi", Timing::default(), Fake::default());
    *fake.aqi.lock().unwrap() = Some(42);
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    *fake.aqi.lock().unwrap() = None;
    assert!(d.handle(Request::Refresh("watched".into())).ok);
    let kept = get_watched(&d).forecast.unwrap();
    assert_eq!((kept.aqi, kept.aqi_hourly.len()), (None, 1));
    assert_eq!(
        d.handle(Request::Get(MAINE.into())).forecast.unwrap().aqi,
        None
    );
}

#[test]
fn new_watch_evicts_and_persists() {
    let (d, _fake, dir) = setup_in("persist", Timing::default(), Fake::default());
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    assert!(d.handle(Request::Watch(MAINE.into())).ok);
    let r = get_watched(&d);
    assert_eq!(r.forecast.unwrap().place.admin1, "Maine");
    assert_eq!(
        std::fs::read_to_string(dir.join("state/location"))
            .unwrap()
            .trim(),
        MAINE
    );
}

#[test]
fn get_other_place_does_not_change_watch() {
    let (d, _fake, _dir) = setup_in("other", Timing::default(), Fake::default());
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    let r = d.handle(Request::Get(MAINE.into()));
    assert_eq!((r.ok, r.watched), (true, Some(false)));
    assert_eq!(get_watched(&d).forecast.unwrap().place.admin1, "Oregon");
}

#[test]
fn no_place_set() {
    let (d, _fake, _dir) = setup_in("noplace", Timing::default(), Fake::default());
    assert_eq!(get_watched(&d).error.as_deref(), Some("no place set"));
}

#[test]
fn unknown_place_errors() {
    let (d, _fake, _dir) = setup_in("unknown", Timing::default(), Fake::default());
    assert!(!d.handle(Request::Watch("Portland, Narnia, US".into())).ok);
}

#[test]
fn restore_from_state_file() {
    let (d, _fake, dir) = setup_in("restore", Timing::default(), Fake::default());
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/location"), format!("{MAINE}\n")).unwrap();
    d.start();
    assert!(poll(|| get_watched(&d).ok));
    assert_eq!(get_watched(&d).forecast.unwrap().place.admin1, "Maine");
}

#[test]
fn restore_retries_after_failure() {
    let timing = Timing {
        sync: Duration::from_secs(900),
        retry: Duration::from_millis(100),
    };
    let (d, fake, dir) = setup_in(
        "retry",
        timing,
        Fake {
            fail: AtomicBool::new(true),
            ..Default::default()
        },
    );
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/location"), format!("{OREGON}\n")).unwrap();
    d.start();
    assert!(poll(
        || get_watched(&d).error.as_deref() == Some("fake geocode failure")
    ));
    fake.fail.store(false, SeqCst);
    assert!(poll(|| get_watched(&d).ok));
}

#[test]
fn background_sync() {
    let timing = Timing {
        sync: Duration::from_millis(150),
        retry: Duration::from_millis(150),
    };
    let (d, fake, _dir) = setup_in("sync", timing, Fake::default());
    d.start();
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    assert!(poll(|| fake.forecasts.load(SeqCst) >= 3));
}

#[test]
fn sync_notifies_once() {
    let timing = Timing {
        sync: Duration::from_millis(150),
        retry: Duration::from_millis(150),
    };
    let fake = Fake {
        dry_first: AtomicBool::new(true),
        ..Default::default()
    };
    let (d, fake, _dir) = setup_in("notify", timing, fake);
    d.start();
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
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
    let (tx, rx) = channel();
    let fake = Fake {
        gate: Mutex::new(Some(rx)),
        ..Default::default()
    };
    let (d, fake, dir) = setup_in("race", Timing::default(), fake);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/location"), format!("{OREGON}\n")).unwrap();
    d.start();
    assert!(poll(|| fake.gated.load(SeqCst)));
    assert_eq!(
        get_watched(&d).error,
        Some(format!("restoring \"{OREGON}\""))
    );
    assert!(d.handle(Request::Watch(MAINE.into())).ok);
    tx.send(()).unwrap();
    // The restore fetches Oregon once released; then give it time to (wrongly) take over.
    assert!(poll(|| fake.forecasts.load(SeqCst) == 2));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(get_watched(&d).forecast.unwrap().place.admin1, "Maine");
    assert_eq!(
        std::fs::read_to_string(dir.join("state/location")).unwrap(),
        format!("{MAINE}\n")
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
    let (d, _fake, dir) = setup_in("bad", Timing::default(), Fake::default());
    let sock = dir.join("weatherd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let server = d.clone();
    std::thread::spawn(move || server.serve(listener));
    let r = raw(&sock, b"nonsense\n");
    assert!(!r.ok && r.error.unwrap().starts_with("bad request: "));
    let mut long = vec![b'a'; 5000];
    long.push(b'\n');
    assert_eq!(raw(&sock, &long).error.as_deref(), Some("request too long"));
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    let r = request_at(&sock, &Request::Get("watched".into())).unwrap();
    assert_eq!((r.ok, r.watched), (true, Some(true)));
}

#[test]
fn get_includes_outlook() {
    let (d, _fake, _dir) = setup_in("outlook", Timing::default(), Fake::default());
    assert!(d.handle(Request::Watch(OREGON.into())).ok);
    let o = get_watched(&d).outlook.unwrap();
    assert_eq!((o.kind, o.status.as_str()), (Kind::For, "light rain"));
}
