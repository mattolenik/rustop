//! File browsing (`~/…`, `/…`) and plocate search (`'…`): what to ask, and ranking the answers.
//! The disk and plocate are only touched by `spawn`'s worker thread.
use crate::daemon::Msg;
use rustop_common::matcher;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Most `'` results listed.
const MAX_FOUND: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub dir: bool,
    /// Matched positions in the file name.
    pub hl: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    /// List `dir`, keeping names that match the segment.
    Browse(PathBuf, String),
    /// plocate for these words (basenames).
    Find(String),
}

/// What a query asks of the file worker: `~`, `~/…` or `/…` browse; `'words` finds.
pub fn request(q: &str, home: &Path) -> Option<Req> {
    if let Some(rest) = q.strip_prefix('\'') {
        let words = rest.split_whitespace().collect::<Vec<_>>().join(" ");
        return (!words.is_empty()).then_some(Req::Find(words));
    }
    let path = match q.strip_prefix('~') {
        Some("") => home.to_path_buf().join(""),
        Some(r) if r.starts_with('/') => home.join(&r[1..]),
        Some(_) => return None,
        None if q.starts_with('/') => PathBuf::from(q),
        None => return None,
    };
    if q.ends_with('/') || q == "~" {
        return Some(Req::Browse(path.components().collect(), String::new()));
    }
    // Split on the text, not the Path: `Path::file_name` drops a trailing `.`.
    let (head, seg) = q.rsplit_once('/')?;
    let Some(Req::Browse(dir, _)) = request(&format!("{head}/"), home) else { return None };
    Some(Req::Browse(dir, seg.to_string()))
}

/// `dir`'s entries matching `seg`: hidden ones only when `seg` starts with a dot; with no
/// segment, directories then files by name, else best match first (directories on ties).
pub fn browse(entries: Vec<(String, bool)>, dir: &Path, seg: &str) -> Vec<Hit> {
    let mut hits: Vec<(i32, Hit)> = entries
        .into_iter()
        .filter(|(n, _)| !n.starts_with('.') || seg.starts_with('.'))
        .filter_map(|(n, is_dir)| {
            let (score, hl) = if seg.is_empty() { (0, Vec::new()) } else { matcher::score(seg, &n).map(|m| (m.score, m.positions))? };
            Some((score, Hit { path: dir.join(&n), dir: is_dir, hl }))
        })
        .collect();
    hits.sort_by(|(a, x), (b, y)| b.cmp(a).then(y.dir.cmp(&x.dir)).then_with(|| name_key(&x.path).cmp(&name_key(&y.path))));
    hits.into_iter().map(|(_, h)| h).collect()
}

fn name_key(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// plocate's lines ranked: paths under a hidden directory dropped unless `q` has a dot; home
/// first, then shorter paths; `MAX_FOUND` at most.
pub fn rank_found(lines: &[String], home: &Path, q: &str) -> Vec<PathBuf> {
    let hidden_ok = q.contains('.');
    let mut found: Vec<&String> = lines
        .iter()
        .filter(|l| hidden_ok || !Path::new(l).components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')))
        .collect();
    found.sort_by_key(|l| (!Path::new(l).starts_with(home), l.len()));
    found.into_iter().take(MAX_FOUND).map(PathBuf::from).collect()
}

/// `p` with the home directory written as `~`.
pub fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(r) if r.as_os_str().is_empty() => "~".into(),
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => p.display().to_string(),
    }
}

/// A request from the daemon: its sequence number, the query, what to do.
pub type Request = (u64, String, Req);

/// The file worker: answers the newest request (older queued ones are skipped) with `Msg::Files`.
pub fn spawn(tx: Sender<Msg>, home: PathBuf) -> mpsc::Sender<Request> {
    let (req_tx, rx) = mpsc::channel::<Request>();
    std::thread::spawn(move || {
        while let Ok(mut r) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                r = newer;
            }
            let (seq, query, req) = r;
            let hits = match req {
                Req::Browse(dir, seg) => browse(read_dir(&dir), &dir, &seg),
                Req::Find(words) => find(&words, &home),
            };
            if tx.send(Msg::Files { seq, query, hits }).is_err() {
                return;
            }
        }
    });
    req_tx
}

/// Names and is-directory of `dir`'s entries (symlinks followed); unreadable or non-UTF-8 ones skipped.
fn read_dir(dir: &Path) -> Vec<(String, bool)> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path().is_dir())))
        .collect()
}

/// fd's and plocate's lines as one list: trailing slashes dropped, duplicates removed, and only
/// paths whose file name holds every word (any case).
pub fn merge_found(fd: Vec<String>, locate: Vec<String>, words: &str) -> Vec<String> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = std::collections::HashSet::new();
    fd.into_iter()
        .chain(locate)
        .map(|l| if l.len() > 1 { l.trim_end_matches('/').to_string() } else { l })
        .filter(|l| {
            let name = Path::new(l).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            words.iter().all(|w| name.contains(w.as_str()))
        })
        .filter(|l| seen.insert(l.clone()))
        .collect()
}

fn lines_of(cmd: &mut std::process::Command) -> Vec<String> {
    match cmd.stderr(std::process::Stdio::null()).output() {
        Ok(o) => String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect(),
        Err(e) => {
            eprintln!("woodhouse: {:?}: {e}", cmd.get_program());
            Vec::new()
        }
    }
}

/// Home through `fd` (plocate's database may skip it: a btrfs subvolume counts as a bind
/// mount), the rest of the system through plocate.
fn find(words: &str, home: &Path) -> Vec<Hit> {
    let longest = words.split_whitespace().max_by_key(|w| w.len()).unwrap_or("");
    let mut fd = std::process::Command::new("fd");
    fd.args(["-i", "-F", "--absolute-path", "--max-results", "2000"]);
    if words.contains('.') {
        fd.arg("-H");
    }
    fd.arg("--").arg(longest).arg(home);
    let mut locate = std::process::Command::new("plocate");
    locate.args(["-i", "-b", "-l", "2000", "--"]).args(words.split_whitespace());
    let lines = merge_found(lines_of(&mut fd), lines_of(&mut locate), words);
    let first = words.split_whitespace().next().unwrap_or("");
    rank_found(&lines, home, words)
        .into_iter()
        .map(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let hl = matcher::score(first, &name).map(|m| m.positions).unwrap_or_default();
            Hit { dir: path.is_dir(), path, hl }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn home() -> PathBuf {
        PathBuf::from("/home/u")
    }

    #[test]
    fn request_parses() {
        let b = |d: &str, s: &str| Some(Req::Browse(PathBuf::from(d), s.to_string()));
        assert_eq!(request("~", &home()), b("/home/u", ""));
        assert_eq!(request("~/Doc", &home()), b("/home/u", "Doc"));
        assert_eq!(request("~/a/", &home()), b("/home/u/a", ""));
        assert_eq!(request("/usr/sh", &home()), b("/usr", "sh"));
        assert_eq!(request("/", &home()), b("/", ""));
        assert_eq!(request("~/.", &home()), b("/home/u", "."));
        assert_eq!(request("/etc/.", &home()), b("/etc", "."));
        assert_eq!(request("~/", &home()), b("/home/u", ""));
        assert_eq!(request("/sh", &home()), b("/", "sh"));
        assert_eq!(request("'notes  plan", &home()), Some(Req::Find("notes plan".into())));
        assert_eq!(request("'", &home()), None);
        assert_eq!(request("~user", &home()), None, "not someone else's home");
        assert_eq!(request("x", &home()), None);
    }

    fn entries(v: &[(&str, bool)]) -> Vec<(String, bool)> {
        v.iter().map(|(n, d)| (n.to_string(), *d)).collect()
    }

    fn names(h: &[Hit]) -> Vec<String> {
        h.iter().map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn browse_hides_dotfiles_unless_asked() {
        let e = entries(&[(".config", true), ("Docs", true), (".bashrc", false)]);
        assert_eq!(names(&browse(e.clone(), Path::new("/h"), "")), ["Docs"]);
        assert_eq!(names(&browse(e, Path::new("/h"), ".c"))[0], ".config", "best match first");
    }

    #[test]
    fn browse_dirs_first_then_by_name() {
        let e = entries(&[("b.txt", false), ("zeta", true), ("Alpha", true), ("a.txt", false)]);
        let h = browse(e, Path::new("/h"), "");
        assert_eq!(names(&h), ["Alpha", "zeta", "a.txt", "b.txt"]);
        assert_eq!(h[0].path, PathBuf::from("/h/Alpha"));
        assert!(h[0].dir && !h[2].dir);
    }

    #[test]
    fn browse_filters_by_the_segment() {
        let e = entries(&[("widgets", true), ("Downloads", true), ("wild.txt", false)]);
        let h = browse(e, Path::new("/h"), "wid");
        assert_eq!(names(&h), ["widgets", "wild.txt"], "fuzzy, best first; Downloads does not match");
        assert_eq!(h[0].hl, [0, 1, 2]);
    }

    #[test]
    fn rank_found_home_first_and_hidden_dropped() {
        let lines: Vec<String> = ["/usr/share/doc/notes.txt", "/home/u/projects/long/path/notes.md", "/home/u/notes", "/home/u/.cache/notes.db"]
            .iter().map(|s| s.to_string()).collect();
        assert_eq!(rank_found(&lines, &home(), "notes"), [
            PathBuf::from("/home/u/notes"),
            PathBuf::from("/home/u/projects/long/path/notes.md"),
            PathBuf::from("/usr/share/doc/notes.txt"),
        ]);
        assert!(rank_found(&lines, &home(), "notes.db").contains(&PathBuf::from("/home/u/.cache/notes.db")), "a dot in the query keeps hidden ones");
    }

    #[test]
    fn rank_found_caps_at_fifty() {
        let lines: Vec<String> = (0..200).map(|i| format!("/home/u/f{i}")).collect();
        assert_eq!(rank_found(&lines, &home(), "f").len(), 50);
    }

    #[test]
    fn merge_found_dedupes_and_needs_every_word_in_the_name() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let got = merge_found(l(&["/home/u/Plan Notes.md", "/home/u/dir/"]), l(&["/home/u/Plan Notes.md", "/usr/notes", "/opt/plan/x"]), "notes plan");
        assert_eq!(got, ["/home/u/Plan Notes.md"]);
        assert_eq!(merge_found(l(&["/home/u/dir/"]), vec![], "dir"), ["/home/u/dir"], "fd's trailing slash dropped");
    }

    #[test]
    fn tilde_shortens_home() {
        assert_eq!(tilde(Path::new("/home/u/a/b"), &home()), "~/a/b");
        assert_eq!(tilde(Path::new("/home/u"), &home()), "~");
        assert_eq!(tilde(Path::new("/home/user2/x"), &home()), "/home/user2/x");
    }
}
