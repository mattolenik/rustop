//! Usage counts and query history, persisted as small text files.
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};

const MAX_QUERIES: usize = 100;

#[derive(Default, Clone)]
pub struct History {
    counts: HashMap<String, u32>,
    queries: VecDeque<String>,
}

impl History {
    pub fn load(dir: &Path) -> History {
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let counts = read("history.tsv")
            .lines()
            .filter_map(|l| {
                let (n, key) = l.split_once('\t')?;
                (!key.is_empty()).then_some((key.to_string(), n.parse().ok()?))
            })
            .collect();
        let queries = read("queries.txt")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(MAX_QUERIES)
            .map(str::to_string)
            .collect();
        History { counts, queries }
    }

    pub fn count(&self, key: &str) -> u32 {
        self.counts.get(key).copied().unwrap_or(0)
    }

    pub fn bump(&mut self, key: &str) {
        let n = self.counts.entry(key.to_string()).or_insert(0);
        *n = n.saturating_add(1);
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

    /// Most recent first.
    pub fn queries(&self) -> Vec<String> {
        self.queries.iter().cloned().collect()
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut counts: Vec<_> = self.counts.iter().collect();
        counts.sort();
        let tsv: String = counts.iter().map(|(k, n)| format!("{n}\t{k}\n")).collect();
        let queries: String = self.queries.iter().map(|q| format!("{q}\n")).collect();
        write_atomic(&dir.join("history.tsv"), &tsv)?;
        write_atomic(&dir.join("queries.txt"), &queries)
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
        h.bump("app:a.desktop");
        h.bump("app:a.desktop");
        h.push_query("fire");
        h.save(&d).unwrap();
        let h = History::load(&d);
        assert_eq!(h.count("app:a.desktop"), 2);
        assert_eq!(h.queries(), ["fire"]);
    }

    #[test]
    fn malformed_skipped() {
        let d = tmp("malformed");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("history.tsv"), "3\tapp:a\nnonsense\n\tx\n").unwrap();
        let h = History::load(&d);
        assert_eq!(h.count("app:a"), 3);
        assert_eq!(h.counts.len(), 1);
        assert!(h.queries().is_empty());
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
    fn save_is_atomic() {
        let d = tmp("atomic");
        let mut h = History::default();
        h.bump("x");
        h.push_query("y");
        h.save(&d).unwrap();
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().all(|n| !n.to_string_lossy().ends_with(".tmp")));
    }
}
