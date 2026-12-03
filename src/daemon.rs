use crate::forecast::{Forecast, Place};
use crate::proto::{Request, Response, Target, WATCHED};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_CACHED: usize = 5;
const MAX_LINE: usize = 4096;

pub trait Fetcher: Send + Sync {
    fn search(&self, q: &str) -> Result<Vec<Place>, String>;
    fn forecast(&self, p: &Place) -> Result<Forecast, String>;
    /// Show a desktop notification.
    fn notify(&self, _text: &str) {}
}

pub struct Timing {
    pub sync: Duration,
    pub retry: Duration,
    /// Least time between place searches (Nominatim allows 1 request/s).
    pub search_gap: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            sync: Duration::from_secs(900),
            retry: Duration::from_secs(60),
            search_gap: Duration::from_secs(1),
        }
    }
}

#[derive(Default)]
struct State {
    /// Search results by normalized text; errors are not kept.
    memo: HashMap<String, Vec<Place>>,
    /// Forecast plus when it landed in the cache, for fetch dedupe.
    cache: HashMap<String, (Forecast, Instant)>,
    watched: Option<Place>,
    pending_restore: Option<Place>,
    last_restore_error: Option<String>,
    due: Option<Instant>,
    /// A rain warning was sent for the current spell.
    warned: bool,
}

pub struct Daemon {
    fetcher: Arc<dyn Fetcher>,
    state_file: PathBuf,
    timing: Timing,
    state: Mutex<State>,
    wake: Condvar,
    fetching: Mutex<()>,
    /// When the last search went out; not the state lock, so a waiting search never blocks `get`.
    search_gate: Mutex<Option<Instant>>,
}

impl Daemon {
    pub fn new(fetcher: Arc<dyn Fetcher>, state_file: PathBuf, timing: Timing) -> Arc<Daemon> {
        Arc::new(Daemon {
            fetcher,
            state_file,
            timing,
            state: Mutex::default(),
            wake: Condvar::new(),
            fetching: Mutex::new(()),
            search_gate: Mutex::new(None),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn handle(&self, req: Request) -> Response {
        let r = match req {
            Request::Watch(Target::Place(p)) => self.watch(p, false).map(Response::place),
            Request::Watch(Target::Text(t)) => self
                .top(t.trim())
                .and_then(|p| self.watch(p, false))
                .map(Response::place),
            Request::Search(t) => self.search(t.trim()).map(Response::places),
            Request::Get(t) => self.get(t.trim()),
            Request::Refresh(t) => self
                .target(t.trim())
                .and_then(|p| self.fetch(&p))
                .map(|_| Response::ok()),
        };
        r.unwrap_or_else(Response::err)
    }

    fn search(&self, text: &str) -> Result<Vec<Place>, String> {
        let key = normalize(text);
        if key.is_empty() {
            return Ok(vec![]);
        }
        if let Some(found) = self.lock().memo.get(&key) {
            return Ok(found.clone());
        }
        let found = {
            let mut last = self.search_gate.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(wait) =
                last.map(|t| (t + self.timing.search_gap).saturating_duration_since(Instant::now()))
            {
                std::thread::sleep(wait);
            }
            let r = self.fetcher.search(text);
            *last = Some(Instant::now());
            r
        }?;
        self.lock().memo.insert(key, found.clone());
        Ok(found)
    }

    fn top(&self, text: &str) -> Result<Place, String> {
        self.search(text)?
            .into_iter()
            .next()
            .ok_or_else(|| format!("No places match \"{text}\""))
    }

    /// `"watched"` or a place text.
    fn target(&self, text: &str) -> Result<Place, String> {
        if text != WATCHED {
            return self.top(text);
        }
        let s = self.lock();
        s.watched
            .clone()
            .ok_or_else(|| match (&s.last_restore_error, &s.pending_restore) {
                (Some(e), _) => e.clone(),
                (None, Some(p)) => format!("{} \"{}\"", crate::proto::RESTORING, p.label()),
                (None, None) => crate::proto::NO_PLACE.into(),
            })
    }

    fn fetch(&self, place: &Place) -> Result<Forecast, String> {
        let asked = Instant::now();
        let _one_at_a_time = self.fetching.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((f, at)) = self.lock().cache.get(&place.osm)
            && *at > asked
        {
            return Ok(f.clone());
        }
        let mut f = self.fetcher.forecast(place)?;
        let mut s = self.lock();
        if f.aqi.is_none()
            && f.aqi_hourly.is_empty()
            && let Some((old, _)) = s.cache.get(&place.osm)
        {
            f.aqi_hourly = old.aqi_hourly.clone(); // `aqi` (now) stays None: it would be stale
        }
        s.cache
            .insert(place.osm.clone(), (f.clone(), Instant::now()));
        while s.cache.len() > MAX_CACHED {
            let keep = s.watched.as_ref().map(|p| p.osm.clone());
            let Some(oldest) = s
                .cache
                .iter()
                .filter(|(id, _)| Some(*id) != keep.as_ref())
                .min_by_key(|(_, (f, _))| f.fetched)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            s.cache.remove(&oldest);
        }
        Ok(f)
    }

    fn cached_or_fetch(&self, place: &Place) -> Result<Forecast, String> {
        let cached = self.lock().cache.get(&place.osm).map(|(f, _)| f.clone());
        cached.map_or_else(|| self.fetch(place), Ok)
    }

    fn get(&self, text: &str) -> Result<Response, String> {
        let place = self.target(text)?;
        let f = self.cached_or_fetch(&place)?;
        let watched = self
            .lock()
            .watched
            .as_ref()
            .is_some_and(|w| w.osm == place.osm);
        let outlook =
            crate::outlook::compute(&f.quarters, f.utc_offset_seconds, crate::clock::unix_now());
        Ok(Response {
            outlook,
            ..Response::forecast(f, watched)
        })
    }

    /// `restore`: the sync thread's startup restore, which yields to any client watch.
    fn watch(&self, place: Place, restore: bool) -> Result<Place, String> {
        if self
            .lock()
            .watched
            .as_ref()
            .is_some_and(|w| w.osm == place.osm)
        {
            return Ok(place);
        }
        self.cached_or_fetch(&place)?;
        // Decide, persist and set under one guard so file and `watched` agree.
        let mut s = self.lock();
        if restore {
            if s.watched.is_some() || s.pending_restore.as_ref().map(|p| &p.osm) != Some(&place.osm)
            {
                return Ok(place);
            }
        } else {
            self.persist(&place)
                .map_err(|e| format!("write {}: {e}", self.state_file.display()))?;
        }
        s.watched = Some(place.clone());
        s.warned = false;
        s.pending_restore = None;
        s.last_restore_error = None;
        s.due = Some(Instant::now() + self.timing.sync);
        self.wake.notify_all();
        Ok(place)
    }

    fn persist(&self, place: &Place) -> std::io::Result<()> {
        let dir = self
            .state_file
            .parent()
            .unwrap_or(std::path::Path::new("."));
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join("location.tmp");
        std::fs::write(&tmp, serde_json::to_string(place)? + "\n")?;
        std::fs::rename(tmp, &self.state_file)
    }

    pub fn start(self: &Arc<Self>) {
        if let Ok(text) = std::fs::read_to_string(&self.state_file) {
            match serde_json::from_str::<Place>(text.trim()) {
                Ok(place) => {
                    let mut s = self.lock();
                    s.pending_restore = Some(place);
                    s.due = Some(Instant::now());
                }
                Err(_) => {
                    // An empty file or the old "City, State, Country" text: no migration.
                    eprintln!("weatherd: dropped old location file");
                    if let Err(e) = std::fs::remove_file(&self.state_file) {
                        eprintln!("weatherd: remove {}: {e}", self.state_file.display());
                    }
                }
            }
        }
        let d = self.clone();
        std::thread::spawn(move || d.sync_loop());
    }

    fn sync_loop(&self) {
        let mut s = self.lock();
        loop {
            let now = Instant::now();
            let due = match s.due {
                Some(d) if d <= now => d,
                Some(d) => {
                    s = self
                        .wake
                        .wait_timeout(s, d - now)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                    continue;
                }
                None => {
                    s = self.wake.wait(s).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
            };
            if s.watched.is_none()
                && let Some(place) = s.pending_restore.clone()
            {
                drop(s);
                let r = self.watch(place.clone(), true);
                s = self.lock();
                if let Err(e) = r {
                    if s.watched.is_some()
                        || s.pending_restore.as_ref().map(|p| &p.osm) != Some(&place.osm)
                    {
                        continue; // a client watch replaced the restore meanwhile
                    }
                    eprintln!("restore {:?}: {e}", place.label());
                    s.last_restore_error = Some(e);
                    s.due = Some(Instant::now() + self.timing.retry);
                }
                continue;
            }
            let Some(place) = s.watched.clone() else {
                s.due = None;
                continue;
            };
            drop(s);
            let r = self.fetch(&place);
            s = self.lock();
            if s.due != Some(due) {
                if let Err(e) = r {
                    eprintln!("sync {}: {e}", place.name);
                }
                continue; // a new watch reset the timer meanwhile
            }
            let mut text = None;
            s.due = Some(match r {
                Ok(f) => {
                    let now = crate::clock::unix_now();
                    let o = crate::outlook::compute(&f.quarters, f.utc_offset_seconds, now);
                    (text, s.warned) = crate::outlook::next_warned(o.as_ref(), now, s.warned);
                    due + self.timing.sync
                }
                Err(e) => {
                    eprintln!("sync {}: {e}", place.name);
                    due + self.timing.retry
                }
            });
            if let Some(text) = text {
                drop(s);
                self.fetcher.notify(&text);
                s = self.lock();
            }
        }
    }

    pub fn serve(self: &Arc<Self>, listener: UnixListener) {
        for conn in listener.incoming() {
            match conn {
                Ok(stream) => {
                    let d = self.clone();
                    std::thread::spawn(move || d.answer(stream));
                }
                Err(e) => eprintln!("accept: {e}"),
            }
        }
    }

    fn answer(&self, stream: UnixStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let read = BufReader::new(&stream)
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line);
        let resp = match read {
            Err(e) => Response::err(format!("bad request: {e}")),
            Ok(_) if line.trim_end_matches('\n').len() > MAX_LINE => {
                Response::err("request too long")
            }
            Ok(_) => match serde_json::from_str::<Request>(&line) {
                Ok(req) => self.handle(req),
                Err(e) => Response::err(format!("bad request: {e}")),
            },
        };
        let mut out = serde_json::to_string(&resp).unwrap_or_default();
        out.push('\n');
        let _ = (&stream).write_all(out.as_bytes());
    }
}

/// Trim, lowercase and collapse whitespace runs, so spellings share a memo entry.
fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
