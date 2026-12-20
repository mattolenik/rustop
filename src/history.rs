//! Usage (frecency), adaptive history (typed text → what was picked), query history and
//! recently opened apps, persisted as small text files. Times are unix seconds.
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};

const MAX_QUERIES: usize = 100;
const MAX_RECENTS: usize = 100;
const DAY: f64 = 86_400.0;
/// Frecency halves in this many days (Firefox's).
const HALF_LIFE_DAYS: f64 = 30.0;
/// Usage decayed below this no longer moves a ranking.
const MIN_SCORE: f64 = 0.01;
/// Adaptive history: each pick is `use * 0.9 + 1`, use decays by this a day, an entry counts
/// once it reaches `ADAPT_MIN` (two picks), and is forgotten after `ADAPT_DAYS` unused.
const ADAPT_DECAY: f64 = 0.975;
const ADAPT_MIN: f64 = 1.5;
const ADAPT_DAYS: u64 = 90;
const MAX_ADAPT: usize = 1000;

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Use {
    score: f64,
    last: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Adapt {
    /// What was typed, lowercased.
    input: String,
    key: String,
    uses: f64,
    last: u64,
}

fn days(from: u64, to: u64) -> f64 {
    to.saturating_sub(from) as f64 / DAY
}

impl Adapt {
    fn uses_at(&self, now: u64) -> f64 {
        self.uses * ADAPT_DECAY.powf(days(self.last, now))
    }
}

#[derive(Default, Clone)]
pub struct History {
    counts: HashMap<String, Use>,
    adapt: Vec<Adapt>,
    queries: VecDeque<String>,
    /// App ids, most recently opened first.
    recents: VecDeque<String>,
}

impl History {
    pub fn load(dir: &Path) -> History {
        History::load_at(dir, now_secs())
    }

    /// `history.tsv` is `score\tlast\tkey` (or the older `count\tkey`, kept as of `now`).
    pub fn load_at(dir: &Path, now: u64) -> History {
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let counts = read("history.tsv")
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(3, '\t').collect();
                let (score, last, key) = match f[..] {
                    [s, last, key] if last.parse::<u64>().is_ok() => (s, last.parse().ok()?, key),
                    [n, key] => (n, now, key),
                    _ => return None,
                };
                let u = Use { score: score.parse().ok()?, last };
                (!key.is_empty() && u.score * 0.5f64.powf(days(last, now) / HALF_LIFE_DAYS) >= MIN_SCORE).then_some((key.to_string(), u))
            })
            .collect();
        let adapt = read("adaptive.tsv")
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(4, '\t').collect();
                let [uses, last, input, key] = f[..] else { return None };
                let a = Adapt { input: input.into(), key: key.into(), uses: uses.parse().ok()?, last: last.parse().ok()? };
                (now.saturating_sub(a.last) <= ADAPT_DAYS * 86_400 && !a.key.is_empty()).then_some(a)
            })
            .collect();
        let queries = read("queries.txt")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(MAX_QUERIES)
            .map(str::to_string)
            .collect();
        let recents = read("recents.txt").lines().filter(|l| !l.is_empty()).take(MAX_RECENTS).map(str::to_string).collect();
        History { counts, adapt, queries, recents }
    }

    /// Uses of `key`, each worth half as much every 30 days.
    pub fn frecency(&self, key: &str, now: u64) -> f64 {
        self.counts.get(key).map_or(0.0, |u| u.score * 0.5f64.powf(days(u.last, now) / HALF_LIFE_DAYS))
    }

    pub fn bump(&mut self, key: &str, now: u64) {
        let score = self.frecency(key, now) + 1.0;
        self.counts.insert(key.to_string(), Use { score, last: now });
    }

    /// `typed` led to `key` being picked.
    pub fn adapt(&mut self, typed: &str, key: &str, now: u64) {
        let input = typed.trim().to_lowercase();
        if input.is_empty() || input.contains(['\t', '\n', '\r']) || key.contains(['\t', '\n', '\r']) {
            return;
        }
        match self.adapt.iter_mut().find(|a| a.input == input && a.key == key) {
            Some(a) => (a.uses, a.last) = (a.uses_at(now) * 0.9 + 1.0, now),
            None => self.adapt.push(Adapt { input, key: key.into(), uses: 1.0, last: now }),
        }
        if self.adapt.len() > MAX_ADAPT {
            self.adapt.sort_by(|a, b| b.uses_at(now).total_cmp(&a.uses_at(now)));
            self.adapt.truncate(MAX_ADAPT);
        }
    }

    /// Keys picked (at least twice, recently) after typing something that starts with `typed`.
    pub fn adaptive(&self, typed: &str, now: u64) -> HashMap<String, f64> {
        let typed = typed.trim().to_lowercase();
        let mut out = HashMap::new();
        if typed.is_empty() {
            return out;
        }
        for a in self.adapt.iter().filter(|a| a.input.starts_with(&typed)) {
            let u = a.uses_at(now);
            if u >= ADAPT_MIN {
                *out.entry(a.key.clone()).or_insert(0.0) += u;
            }
        }
        out
    }

    #[cfg(test)]
    fn adapt_len(&self) -> usize {
        self.adapt.len()
    }

    #[cfg(test)]
    fn adapt_has(&self, key: &str) -> bool {
        self.adapt.iter().any(|a| a.key == key)
    }

    /// Empty queries and ones containing a newline (which would corrupt the file) are ignored.
    pub fn push_query(&mut self, q: &str) {
        let q = q.trim();
        if q.is_empty() || q.contains(['\n', '\r']) {
            return;
        }
        self.queries.retain(|x| x != q);
        self.queries.push_front(q.to_string());
        self.queries.truncate(MAX_QUERIES);
    }

    /// An app was opened from the launcher.
    pub fn push_recent(&mut self, app_id: &str) {
        if app_id.contains(['\n', '\r']) {
            return;
        }
        self.recents.retain(|x| x != app_id);
        self.recents.push_front(app_id.to_string());
        self.recents.truncate(MAX_RECENTS);
    }

    /// App ids, most recent first.
    pub fn recents(&self) -> impl Iterator<Item = &str> {
        self.recents.iter().map(String::as_str)
    }

    /// Most recent first.
    pub fn queries(&self) -> Vec<String> {
        self.queries.iter().cloned().collect()
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut counts: Vec<_> = self.counts.iter().collect();
        counts.sort_by(|a, b| a.0.cmp(b.0));
        let tsv: String = counts.iter().map(|(k, u)| format!("{}\t{}\t{k}\n", u.score, u.last)).collect();
        let adapt: String = self.adapt.iter().map(|a| format!("{}\t{}\t{}\t{}\n", a.uses, a.last, a.input, a.key)).collect();
        write_atomic(&dir.join("adaptive.tsv"), &adapt)?;
        let queries: String = self.queries.iter().map(|q| format!("{q}\n")).collect();
        write_atomic(&dir.join("history.tsv"), &tsv)?;
        let recents: String = self.recents.iter().map(|a| format!("{a}\n")).collect();
        write_atomic(&dir.join("queries.txt"), &queries)?;
        write_atomic(&dir.join("recents.txt"), &recents)
    }
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// `$XDG_STATE_HOME/woodhouse`, else `~/.local/state/woodhouse`, else under the temp dir.
pub fn state_dir() -> PathBuf {
    let var = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_STATE_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".local/state")))
        .unwrap_or_else(std::env::temp_dir)
        .join("woodhouse")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("woodhouse-hist-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn roundtrip() {
        let d = tmp("roundtrip");
        let mut h = History::default();
        h.bump("app:a.desktop", T);
        h.bump("app:a.desktop", T);
        h.adapt("Fi", "app:a.desktop", T);
        h.adapt("fi", "app:a.desktop", T);
        h.push_query("fire");
        h.push_recent("a.desktop");
        h.push_recent("b.desktop");
        h.push_recent("a.desktop");
        h.save(&d).unwrap();
        let h = History::load_at(&d, T);
        assert!((h.frecency("app:a.desktop", T) - 2.0).abs() < 1e-6);
        assert!((h.adaptive("f", T)["app:a.desktop"] - 1.9).abs() < 1e-6);
        assert_eq!(h.queries(), ["fire"]);
        assert_eq!(h.recents().collect::<Vec<_>>(), ["a.desktop", "b.desktop"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn malformed_skipped() {
        let d = tmp("malformed");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("history.tsv"), "3\tapp:a\nnonsense\n\tx\n").unwrap();
        let h = History::load_at(&d, T);
        assert_eq!(h.frecency("app:a", T), 3.0, "the old two-column file keeps its counts");
        assert_eq!(h.counts.len(), 1);
        assert!(h.queries().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    const T: u64 = 1_800_000_000;
    const DAY: u64 = 86_400;

    #[test]
    fn frecency_halves_in_30_days() {
        let mut h = History::default();
        h.bump("k", T);
        h.bump("k", T);
        assert!((h.frecency("k", T + 30 * DAY) - 1.0).abs() < 1e-6);
        h.bump("k", T + 30 * DAY);
        assert!((h.frecency("k", T + 30 * DAY) - 2.0).abs() < 1e-6, "decayed, then one more");
        assert_eq!(h.frecency("none", T), 0.0);
    }

    #[test]
    fn adaptive_needs_two_picks_and_a_prefix() {
        let mut h = History::default();
        h.adapt("fil", "app:files", T);
        assert!(h.adaptive("fi", T).is_empty(), "one pick is not a habit");
        h.adapt("fil", "app:files", T);
        assert!(h.adaptive("fi", T).contains_key("app:files"), "typing a prefix of what was typed");
        assert!(h.adaptive("fix", T).is_empty());
        assert!(h.adaptive("", T).is_empty());
        assert!(h.adaptive("fi", T + 30 * DAY).is_empty(), "0.975 a day: 1.9 falls under 1.5 within a month");
    }

    #[test]
    fn adaptive_forgets_after_90_days_and_is_capped() {
        let d = tmp("adapt");
        let mut h = History::default();
        h.adapt("a", "app:old", T);
        for i in 0..1100 {
            h.adapt(&format!("q{i}"), "app:x", T + 91 * DAY);
        }
        assert!(h.adapt_len() <= 1000);
        h.save(&d).unwrap();
        let h = History::load_at(&d, T + 91 * DAY);
        assert!(h.adapt_len() <= 1000 && !h.adapt_has("app:old"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn queries_dedupe_cap() {
        let mut h = History::default();
        for i in 0..105 {
            h.push_query(&format!("q{i}"));
        }
        h.push_query("  q50 ");
        h.push_query("   ");
        assert_eq!(h.queries().len(), 100);
        assert_eq!(h.queries()[0], "q50");
    }

    #[test]
    fn decayed_usage_is_dropped_on_load() {
        let (d, d2) = (tmp("decay"), tmp("decay2"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("history.tsv"), format!("1\t{}\tapp:old\n2\t{T}\tapp:x\n", T - 400 * DAY)).unwrap();
        History::load_at(&d, T).save(&d2).unwrap();
        let saved = std::fs::read_to_string(d2.join("history.tsv")).unwrap();
        assert!(saved.contains("app:x") && !saved.contains("app:old"), "{saved}");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&d2);
    }

    #[test]
    fn save_is_atomic() {
        let d = tmp("atomic");
        let mut h = History::default();
        h.bump("x", T);
        h.push_query("y");
        h.save(&d).unwrap();
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.iter().all(|n| !n.to_string_lossy().ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
