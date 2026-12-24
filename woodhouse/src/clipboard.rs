//! Clipboard contents and the clipboard history: what was copied, newest first, pins kept.
//! Small texts live in memory; big texts and images are read from disk when used.
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

#[derive(Clone, Debug, PartialEq)]
pub enum ClipData {
    Text(String),
    Png(Arc<[u8]>),
}

/// Offers bigger than these are not recorded.
pub const MAX_TEXT: usize = 1 << 20;
pub const MAX_PNG: usize = 16 << 20;
/// Texts up to this size are kept in memory.
const INLINE: usize = 64 << 10;
/// Characters of a text kept for listing and search.
const PREVIEW: usize = 200;
const DAY_MS: u64 = 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// 0: record nothing.
    pub max_items: usize,
    pub days: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text,
    Png { w: u32, h: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// When it was first copied, in unix ms; unique, and part of its file's name for good.
    pub id: u64,
    /// When it was last copied (unix ms; its file's mtime): the list's order.
    pub at: u64,
    pub kind: Kind,
    /// A text's start with whitespace collapsed; empty for images.
    pub preview: String,
    /// The whole text when it is small; else it is read from disk.
    pub body: Option<Arc<str>>,
    hash: u64,
    pub pinned: bool,
}

impl Entry {
    fn file(&self) -> String {
        let ext = if self.kind == Kind::Text { "txt" } else { "png" };
        format!("{}-{:016x}.{ext}", self.id, self.hash)
    }
}

/// A change for the writer thread to make in the clipboard directory.
#[derive(Debug, PartialEq)]
pub enum FsOp {
    Write(String, Arc<[u8]>),
    Remove(String),
    /// Set the file's mtime to this unix ms (a re-copy).
    Touch(String, u64),
}

pub struct Store {
    /// Newest first.
    entries: Vec<Entry>,
    limits: Limits,
    dir: Option<PathBuf>,
    /// Holding `dir`'s lock: only one daemon records into a directory.
    recording: bool,
    _lock: Option<File>,
}

/// Width and height from a PNG's IHDR chunk.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let n = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap_or_default());
    Some((n(16), n(20)))
}

fn preview(t: &str) -> String {
    let mut out = String::new();
    for w in t.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.chars().count() >= PREVIEW {
            break;
        }
    }
    out.chars().take(PREVIEW).collect()
}

/// FNV-1a: stable across Rust versions (it is in every entry's file name).
fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3))
}

impl Store {
    /// In memory only (no directory): tests, and when the state dir is unusable.
    pub fn empty(limits: Limits) -> Store {
        Store { entries: Vec::new(), limits, dir: None, recording: true, _lock: None }
    }

    /// Reads `dir` (made 0700); unpinned entries past `days` or `max_items` are deleted. Without `dir`'s lock (another
    /// daemon records there) it lists and copies but records nothing.
    pub fn load(dir: &Path, limits: Limits, now_ms: u64) -> Store {
        let mut s = Store::empty(limits);
        if let Err(e) = secure_dir(dir) {
            eprintln!("woodhouse: clipboard history off: {}: {e}", dir.display());
            s.recording = false;
            return s;
        }
        s.dir = Some(dir.to_path_buf());
        match rustop_common::lock::acquire(&dir.join("lock")) {
            Ok(Some(f)) => s._lock = Some(f),
            Ok(None) => {
                eprintln!("woodhouse: another woodhouse records the clipboard into {}; not recording", dir.display());
                s.recording = false;
            }
            Err(e) => {
                eprintln!("woodhouse: clipboard lock: {e}; not recording");
                s.recording = false;
            }
        }
        let pins: HashSet<u64> = fs::read_to_string(dir.join("pins")).unwrap_or_default().lines().filter_map(|l| l.parse().ok()).collect();
        for f in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && name.ends_with(".tmp") {
                if s.recording {
                    let _ = fs::remove_file(f.path()); // a write cut short
                }
                continue;
            }
            let Some((stem, ext)) = name.rsplit_once('.') else { continue };
            let Some((Ok(id), Ok(hash))) = stem.split_once('-').map(|(i, h)| (i.parse::<u64>(), u64::from_str_radix(h, 16))) else { continue };
            let pinned = pins.contains(&id);
            let at = f.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(id, |d| d.as_millis() as u64).min(now_ms); // a future mtime must not outrank everything
            let entry = match ext {
                "txt" => read_text_entry(&f.path(), id, at, hash, pinned),
                "png" => read_head(&f.path(), 24).ok().and_then(|b| png_size(&b)).map(|(w, h)| Entry {
                    id, at, kind: Kind::Png { w, h }, preview: String::new(), body: None, hash, pinned,
                }),
                _ => None,
            };
            s.entries.extend(entry);
        }
        s.entries.sort_by_key(|e| std::cmp::Reverse(e.at));
        let ops = s.prune(now_ms);
        if s.recording {
            let _ = write_ops(dir, ops);
        }
        s
    }

    /// Records new selections (has the directory's lock and a non-zero `max_items`).
    pub fn recording(&self) -> bool {
        self.recording && self.limits.max_items > 0
    }

    /// Pinned ones first, each part newest first.
    pub fn ordered(&self) -> Vec<&Entry> {
        let (mut pinned, rest): (Vec<&Entry>, Vec<&Entry>) = self.entries.iter().partition(|e| e.pinned);
        pinned.extend(rest);
        pinned
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// The file holding `e`'s data, when it is not in memory.
    pub fn body_path(&self, e: &Entry) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(e.file()))
    }

    /// `e`'s data, from memory or disk (copies serve the file themselves; tests read it here).
    #[cfg(test)]
    pub fn read_body(&self, e: &Entry) -> io::Result<ClipData> {
        if let Some(b) = &e.body {
            return Ok(ClipData::Text(b.to_string()));
        }
        let path = self.body_path(e).ok_or_else(|| io::Error::other("not stored"))?;
        let b = fs::read(path)?;
        Ok(match e.kind {
            Kind::Text => ClipData::Text(String::from_utf8_lossy(&b).into_owned()),
            Kind::Png { .. } => ClipData::Png(Arc::from(b)),
        })
    }

    /// A copy seen on the clipboard: newest first; a repeat moves up and keeps its pin.
    pub fn record(&mut self, d: ClipData, now_ms: u64) -> Vec<FsOp> {
        if !self.recording || self.limits.max_items == 0 {
            return Vec::new();
        }
        let (bytes, kind, preview_text, body): (Arc<[u8]>, Kind, String, Option<Arc<str>>) = match &d {
            ClipData::Text(t) if t.trim().is_empty() || t.len() > MAX_TEXT => return Vec::new(),
            ClipData::Text(t) => (Arc::from(t.as_bytes()), Kind::Text, preview(t), (t.len() <= INLINE).then(|| Arc::from(t.as_str()))),
            ClipData::Png(b) if b.len() > MAX_PNG => return Vec::new(),
            ClipData::Png(b) => match png_size(b) {
                Some((w, h)) => (b.clone(), Kind::Png { w, h }, String::new(), None),
                None => return Vec::new(),
            },
        };
        let hash = hash(&bytes);
        let at = now_ms.max(self.entries.iter().map(|e| e.at + 1).max().unwrap_or(0));
        // A repeat keeps its entry and file (a paste may be reading it right now) and moves up.
        let mut ops = match self.entries.iter().position(|e| e.hash == hash && e.kind == kind) {
            Some(i) => {
                let mut e = self.entries.remove(i);
                e.at = at;
                let op = FsOp::Touch(e.file(), at);
                self.entries.insert(0, e);
                vec![op]
            }
            None => {
                let id = at.max(self.entries.iter().map(|e| e.id + 1).max().unwrap_or(0));
                let e = Entry { id, at, kind, preview: preview_text, body, hash, pinned: false };
                let op = FsOp::Write(e.file(), bytes);
                self.entries.insert(0, e);
                vec![op]
            }
        };
        ops.extend(self.prune(now_ms));
        ops
    }

    pub fn toggle_pin(&mut self, id: u64) -> Vec<FsOp> {
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) if self.recording => {
                e.pinned = !e.pinned;
                vec![self.pins_op()]
            }
            _ => Vec::new(),
        }
    }

    pub fn remove(&mut self, id: u64) -> Vec<FsOp> {
        match self.entries.iter().position(|e| e.id == id) {
            Some(i) if self.recording => {
                let e = self.entries.remove(i);
                let mut ops = vec![FsOp::Remove(e.file())];
                if e.pinned {
                    ops.push(self.pins_op());
                }
                ops
            }
            _ => Vec::new(),
        }
    }

    fn pins_op(&self) -> FsOp {
        let ids: String = self.entries.iter().filter(|e| e.pinned).map(|e| format!("{}\n", e.id)).collect();
        FsOp::Write("pins".into(), Arc::from(ids.into_bytes()))
    }

    /// Unpinned entries past `days` or beyond `max_items` (pins count toward it, never dropped).
    fn prune(&mut self, now_ms: u64) -> Vec<FsOp> {
        let room = self.limits.max_items.saturating_sub(self.entries.iter().filter(|e| e.pinned).count());
        let mut kept = 0;
        let mut ops = Vec::new();
        self.entries.retain(|e| {
            let keep = e.pinned || (kept < room && now_ms.saturating_sub(e.at) <= self.limits.days.saturating_mul(DAY_MS));
            if !e.pinned && keep {
                kept += 1;
            }
            if !keep {
                ops.push(FsOp::Remove(e.file()));
            }
            keep
        });
        ops
    }
}

/// How long ago `id_ms` was, for a row's tag: `now`, `5m`, `3h`, `2d`.
pub fn age(id_ms: u64, now_ms: u64) -> String {
    let min = now_ms.saturating_sub(id_ms) / 60_000;
    match min {
        0 => "now".into(),
        1..60 => format!("{min}m"),
        60..1440 => format!("{}h", min / 60),
        _ => format!("{}d", min / 1440),
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn read_head(path: &Path, n: u64) -> io::Result<Vec<u8>> {
    let mut b = Vec::new();
    File::open(path)?.take(n).read_to_end(&mut b)?;
    Ok(b)
}

fn read_text_entry(path: &Path, id: u64, at: u64, hash: u64, pinned: bool) -> Option<Entry> {
    let len = fs::metadata(path).ok()?.len() as usize;
    let head = read_head(path, (INLINE as u64).max(4096)).ok()?;
    let text = String::from_utf8_lossy(&head);
    let body = (len <= INLINE).then(|| Arc::from(text.as_ref()));
    Some(Entry { id, at, kind: Kind::Text, preview: preview(&text), body, hash, pinned })
}

/// Makes `dir` (0700), or tightens an existing one to 0700.
fn secure_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// Applies `ops` in `dir`: files are written 0600 to a temp name, then renamed. Every op is
/// tried (a failed one must not keep later removals from happening); the first error is returned.
pub fn write_ops(dir: &Path, ops: Vec<FsOp>) -> io::Result<()> {
    secure_dir(dir)?;
    let mut first = Ok(());
    for op in ops {
        if let Err(e) = apply_op(dir, op)
            && first.is_ok()
        {
            first = Err(e);
        }
    }
    first
}

fn apply_op(dir: &Path, op: FsOp) -> io::Result<()> {
    let at = |ms: u64| std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms);
    match op {
        FsOp::Write(name, bytes) => {
            let tmp = dir.join(format!(".{name}.tmp"));
            let written = (|| {
                let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
                f.write_all(&bytes)?;
                // The name starts with the entry's id, its first `at`: the mtime says the same.
                if let Some(ms) = name.split('-').next().and_then(|i| i.parse::<u64>().ok()) {
                    f.set_modified(at(ms))?;
                }
                fs::rename(&tmp, dir.join(&name))
            })();
            if written.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            written
        }
        FsOp::Touch(name, ms) => File::options().write(true).open(dir.join(name))?.set_modified(at(ms)),
        FsOp::Remove(name) => match fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// The one thread that writes the clipboard directory.
pub fn spawn_writer(dir: PathBuf) -> mpsc::Sender<Vec<FsOp>> {
    let (tx, rx) = mpsc::channel::<Vec<FsOp>>();
    std::thread::spawn(move || {
        for ops in rx {
            if let Err(e) = write_ops(&dir, ops) {
                eprintln!("woodhouse: clipboard history: {e}");
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    const DAY: u64 = 86_400_000;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("woodhouse-clip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn store(max_items: usize) -> Store {
        Store::empty(Limits { max_items, days: 30 })
    }

    fn text(s: &str) -> ClipData {
        ClipData::Text(s.into())
    }

    /// A PNG header (signature + IHDR) for a `w`x`h` image, padded to `len` bytes.
    fn png(w: u32, h: u32, len: usize) -> ClipData {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.resize(len.max(b.len()), 7);
        ClipData::Png(Arc::from(b))
    }

    fn previews(s: &Store) -> Vec<&str> {
        s.ordered().iter().map(|e| e.preview.as_str()).collect()
    }

    fn apply(dir: &Path, ops: Vec<FsOp>) {
        write_ops(dir, ops).unwrap();
    }

    #[test]
    fn record_dedupes_to_top_keeping_the_pin() {
        let mut s = store(10);
        s.record(text("a"), 1);
        s.record(text("b"), 2);
        let a = s.ordered()[1].id;
        s.toggle_pin(a);
        s.record(text("c"), 3);
        let ops = s.record(text("a"), 4);
        assert_eq!(previews(&s), ["a", "c", "b"]);
        let e = s.ordered()[0];
        assert!(e.pinned && e.id == a && e.at == 4, "re-copied: same entry and file, moved up, still pinned");
        assert!(ops.iter().all(|o| matches!(o, FsOp::Touch(..) | FsOp::Write(..))) && !ops.iter().any(|o| matches!(o, FsOp::Remove(_))),
            "a copy being served from its file must keep that file: {ops:?}");
    }

    #[test]
    fn prune_by_count_keeps_pins() {
        let mut s = store(2);
        s.record(text("p"), 1);
        let p = s.ordered()[0].id;
        s.toggle_pin(p);
        for (i, t) in ["a", "b", "c"].iter().enumerate() {
            s.record(text(t), 2 + i as u64);
        }
        assert_eq!(previews(&s), ["p", "c"], "two in all, the pin kept");
    }

    #[test]
    fn prune_by_age() {
        let mut s = store(10);
        s.record(text("old"), 1);
        s.record(text("new"), 31 * DAY);
        assert_eq!(previews(&s), ["new"]);
    }

    #[test]
    fn whitespace_only_and_oversize_are_ignored() {
        let mut s = store(10);
        assert!(s.record(text(" \n\t"), 1).is_empty());
        assert!(s.record(text(&"x".repeat(MAX_TEXT + 1)), 2).is_empty());
        assert!(s.record(png(1, 1, MAX_PNG + 1), 3).is_empty());
        assert!(s.ordered().is_empty());
    }

    #[test]
    fn zero_max_items_records_nothing() {
        let mut s = store(0);
        assert!(s.record(text("a"), 1).is_empty());
        assert!(s.ordered().is_empty());
    }

    #[test]
    fn large_bodies_stay_on_disk() {
        let mut s = store(10);
        s.record(text(&"y".repeat(INLINE + 1)), 1);
        s.record(png(640, 480, 100), 2);
        let o = s.ordered();
        assert_eq!((o[0].kind.clone(), o[0].body.is_none()), (Kind::Png { w: 640, h: 480 }, true));
        assert_eq!((o[1].kind.clone(), o[1].body.is_none(), o[1].preview.chars().count()), (Kind::Text, true, PREVIEW));
        s.record(text("small"), 3);
        assert_eq!(s.ordered()[0].body.as_deref(), Some("small"));
    }

    #[test]
    fn preview_collapses_whitespace() {
        let mut s = store(10);
        s.record(text("  a\n\n  b\tc  "), 1);
        assert_eq!(previews(&s), ["a b c"]);
    }

    #[test]
    fn age_tags() {
        let min = 60_000;
        assert_eq!(age(100, 100 + 30_000), "now");
        assert_eq!(age(0, 5 * min), "5m");
        assert_eq!(age(0, 3 * 60 * min), "3h");
        assert_eq!(age(0, 2 * DAY), "2d");
        assert_eq!(age(10, 0), "now", "a clock that went back");
    }

    #[test]
    fn png_size_reads_ihdr() {
        let ClipData::Png(b) = png(3, 4, 0) else { unreachable!() };
        assert_eq!(png_size(&b), Some((3, 4)));
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn roundtrip_through_files() {
        let d = tmp("roundtrip");
        let mut s = store(10);
        apply(&d, s.record(text("one"), 1));
        apply(&d, s.record(png(2, 2, 50), 2));
        apply(&d, s.record(text("two"), 3));
        let one = s.ordered()[2].id;
        apply(&d, s.toggle_pin(one));
        let two = s.ordered()[1].id;
        apply(&d, s.remove(two));
        apply(&d, s.record(png(2, 2, 50), 5)); // re-copied: moves up, kept across a reload
        let back = Store::load(&d, Limits { max_items: 10, days: 30 }, 6);
        assert_eq!(previews(&back), previews(&s));
        assert_eq!(back.ordered().iter().map(|e| (e.id, e.at)).collect::<Vec<_>>(), s.ordered().iter().map(|e| (e.id, e.at)).collect::<Vec<_>>());
        assert!(back.ordered()[0].pinned);
        assert_eq!(back.read_body(back.ordered()[1]).unwrap(), png(2, 2, 50));
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&d), 0o700);
        for f in std::fs::read_dir(&d).unwrap().flatten().filter(|f| f.file_name() != "lock") {
            assert_eq!(mode(&f.path()), 0o600, "{:?}", f.file_name());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn failed_write_leaves_no_temp_and_load_cleans_old_ones() {
        let d = tmp("tmpfiles");
        write_ops(&d, vec![]).unwrap();
        std::fs::write(d.join(".7-00.txt.tmp"), "half").unwrap();
        // A directory where the file should go: the rename fails after the temp is written.
        std::fs::create_dir(d.join("8-00.txt")).unwrap();
        assert!(write_ops(&d, vec![FsOp::Write("8-00.txt".into(), Arc::from(&b"x"[..]))]).is_err());
        assert!(!d.join(".8-00.txt.tmp").exists(), "a failed write cleans up");
        Store::load(&d, Limits { max_items: 9, days: 9 }, 1);
        assert!(!d.join(".7-00.txt.tmp").exists(), "load removes leftovers");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_failed_op_does_not_stop_the_rest() {
        let d = tmp("batch");
        write_ops(&d, vec![FsOp::Write("1-00.txt".into(), Arc::from(&b"x"[..]))]).unwrap();
        let r = write_ops(&d, vec![FsOp::Touch("gone.txt".into(), 5), FsOp::Remove("1-00.txt".into())]);
        assert!(r.is_err());
        assert!(!d.join("1-00.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn huge_days_do_not_overflow() {
        let mut s = Store::empty(Limits { max_items: 9, days: u64::MAX });
        s.record(text("a"), 1);
        s.record(text("b"), u64::MAX / 2);
        assert_eq!(s.ordered().len(), 2);
    }

    #[test]
    fn content_hash_is_stable() {
        assert_eq!(hash(b""), 0xcbf2_9ce4_8422_2325, "FNV-1a offset basis");
        assert_eq!(hash(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn a_second_store_on_the_dir_does_not_record() {
        let d = tmp("lock");
        let mut a = Store::load(&d, Limits { max_items: 10, days: 30 }, 1);
        let mut b = Store::load(&d, Limits { max_items: 10, days: 30 }, 1);
        assert!(!a.record(text("a"), 2).is_empty());
        assert!(b.record(text("b"), 2).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn load_applies_count_limit_and_keeps_pins() {
        let d = tmp("count");
        let mut s = Store::load(&d, Limits { max_items: 200, days: 30 }, 1);
        apply(&d, s.record(text("a"), 2));
        apply(&d, s.record(text("b"), 3));
        apply(&d, s.record(text("pinned"), 4));
        let p = s.ordered()[0].id;
        apply(&d, s.toggle_pin(p));
        drop(s); // releases the dir's lock
        let back = Store::load(&d, Limits { max_items: 0, days: 30 }, 10);
        assert_eq!(previews(&back), ["pinned"]);
        let files = std::fs::read_dir(&d).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(".txt")).count();
        assert_eq!(files, 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn load_without_lock_deletes_nothing() {
        let d = tmp("nolock");
        let mut a = Store::load(&d, Limits { max_items: 10, days: 30 }, 1);
        apply(&d, a.record(text("a"), 2));
        apply(&d, a.record(text("b"), 3));
        let _b = Store::load(&d, Limits { max_items: 0, days: 30 }, 10);
        let files = std::fs::read_dir(&d).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(".txt")).count();
        assert_eq!(files, 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn future_mtime_is_clamped() {
        let d = tmp("future");
        let mut s = Store::load(&d, Limits { max_items: 10, days: 30 }, 1);
        apply(&d, s.record(text("a"), 2));
        drop(s);
        let now = 1_000_000_000_000;
        let f = std::fs::read_dir(&d).unwrap().flatten().find(|f| f.file_name().to_string_lossy().ends_with(".txt")).unwrap();
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_millis(now + DAY);
        std::fs::File::options().write(true).open(f.path()).unwrap().set_modified(t).unwrap();
        let back = Store::load(&d, Limits { max_items: 10, days: 30 }, now);
        assert_eq!(back.ordered()[0].at, now);
        let _ = std::fs::remove_dir_all(&d);
    }
}
