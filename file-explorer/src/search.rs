//! Walking a folder for names, and for text in files too if that is asked. It runs on threads of its own.
//! Both look at the same files, whatever a `.gitignore` says. Text in a binary file is not found: `rg`
//! gives up on a file as it meets a NUL in it.

use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::entry::{self, Entry};
use crate::order;

const MAX: usize = if cfg!(test) { 50 } else { 10_000 };
const BATCH: usize = 200;
/// What was found is handed over this often, if there is anything and no batch got full before.
const EVERY: Duration = Duration::from_millis(100);
/// So many threads walk at once, of all the searches of a window: on a mount that hangs one never ends, though its
/// search was stopped long ago.
pub const AT_ONCE: usize = 16;

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    /// `rg`, while it runs.
    child: Mutex<Option<Child>>,
    /// What could not be read, by either of the two that look.
    unread: Mutex<Unread>,
}

/// The folders that could not be read, each once though both the names and `rg` meet it; and so many files.
#[derive(Clone, Debug, Default, PartialEq)]
struct Unread {
    folders: HashSet<PathBuf>,
    files: usize,
}

impl Unread {
    /// Takes note of a line that `rg` says of something under `root`; false if it is about something else.
    fn heard(&mut self, line: &str, root: &str) -> bool {
        let Some((path, why)) = line.strip_prefix("rg: ").filter(|rest| rest.starts_with(root)).and_then(|rest| rest.rsplit_once(": ")) else { return false };
        if !why.contains("(os error ") {
            return false;
        }
        // (One that has gone since it was found is not missed.)
        if !why.contains("(os error 2)") {
            // (A name that is no text is another in what `rg` says: a folder, which is what mostly cannot be read.)
            if fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
                self.files += 1;
            } else {
                self.folders.insert(path.into());
            }
        }
        true
    }

    fn said(&self) -> Option<String> {
        let count = |n: usize, what: &str| (n > 0).then(|| format!("{} {what}{}", crate::names::count(n as u64), if n == 1 { "" } else { "s" }));
        let what: Vec<String> = [count(self.folders.len(), "folder"), count(self.files, "file")].into_iter().flatten().collect();
        (!what.is_empty()).then(|| format!("{} could not be read", what.join(" and ")))
    }
}

/// How a search ended: with what there is to say of what it found, if anything, or why it could not be made at all.
pub type Ended = Result<Option<String>, String>;

impl Shared {
    fn child(&self) -> MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unread(&self) -> MutexGuard<'_, Unread> {
        self.unread.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn end(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(child) = &mut *self.child() {
            let _ = child.kill();
        }
    }
}

/// A running search. Dropped, it stops.
pub struct Search(Arc<Shared>);

impl Drop for Search {
    /// Nothing more is handed over, and `done` is called.
    fn drop(&mut self) {
        self.0.end();
    }
}

/// Looks under `root` for names that pass `text` as the filter does and, with `contents`, for files with `text` in
/// them too; what is both comes once. Links are never followed; hidden names are passed over unless `hidden`. `done`
/// comes once, last: with why either of the two failed, or else with whether there is more and what could not be read.
/// `walking` counts the threads that walk, of all searches: while there are `AT_ONCE` the search is not made, and `done`
/// says so.
pub fn start(root: PathBuf, text: String, contents: bool, hidden: bool, walking: &Arc<AtomicUsize>, found: impl Fn(Vec<Entry>) + Send + 'static, done: impl Fn(Ended) + Send + 'static) -> Search {
    let shared = Arc::new(Shared::default());
    if walking.load(Ordering::Relaxed) >= AT_ONCE {
        shared.end();
        done(Err("Too many searches have not ended: what they look through does not answer".into()));
        return Search(shared);
    }
    let (send, entries) = sync_channel(BATCH);
    for contents in std::iter::once(false).chain(contents.then_some(true)) {
        let (root, text, looking, send, walking) = (root.clone(), text.clone(), shared.clone(), send.clone(), walking.clone());
        walking.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            let looked = if contents { in_files(&root, rg(&root, &text, hidden), &looking, &send) } else { in_names(&root, &text, hidden, &looking, &send) };
            walking.fetch_sub(1, Ordering::Relaxed);
            if let Err(why) = looked {
                let _ = send.send(Err(why));
            }
        });
    }
    drop(send); // the last of the two to end ends it
    let search = Search(shared.clone());
    std::thread::spawn(move || {
        let (mut batch, mut seen, mut due) = (Vec::new(), HashSet::new(), Instant::now() + EVERY);
        let mut failed = None;
        let more = loop {
            match entries.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(Ok(entry)) if seen.contains(&entry.path) => {}
                Ok(Ok(_)) if seen.len() == MAX => break Some(format!("more than {} were found, and only the first are shown", crate::names::count(MAX as u64))),
                Ok(Ok(entry)) => {
                    seen.insert(entry.path.clone());
                    batch.push(entry);
                }
                // The other may still find something.
                Ok(Err(why)) => failed = failed.or(Some(why)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break None,
            }
            if shared.stopped() {
                break None;
            }
            if batch.len() == BATCH || Instant::now() >= due {
                if !batch.is_empty() {
                    found(std::mem::take(&mut batch));
                }
                due = Instant::now() + EVERY;
            }
        };
        if shared.stopped() {
            return done(Ok(None));
        }
        if !batch.is_empty() {
            found(batch);
        }
        shared.end();
        done(failed.map_or_else(|| {
            let unread = shared.unread().said();
            let said: Vec<String> = more.into_iter().chain(unread).collect();
            Ok((!said.is_empty()).then(|| said.join(" · ")))
        }, Err));
    });
    search
}

type Found = SyncSender<Result<Entry, String>>;

/// Hands over what is at the path, if it is still there. False when nobody wants more.
fn hand_over(path: &Path, found: &Found) -> bool {
    entry::read(path).map_or(true, |entry| found.send(Ok(entry)).is_ok())
}

/// The nearest first: every name of a folder before those in the folders in it.
fn in_names(root: &Path, text: &str, hidden: bool, shared: &Shared, found: &Found) -> Result<(), String> {
    let mut items = fs::read_dir(root).map_err(|e| e.to_string())?;
    let mut folders = VecDeque::new();
    loop {
        for item in items.flatten() {
            if shared.stopped() {
                return Ok(());
            }
            let name = item.file_name();
            if !hidden && name.as_bytes().starts_with(b".") {
                continue;
            }
            if order::passes(text, &name) && !hand_over(&item.path(), found) {
                return Ok(());
            }
            // Of a link it is the link's own type.
            if item.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push_back(item.path());
            }
        }
        items = loop {
            let Some(next) = folders.pop_front() else { return Ok(()) };
            match fs::read_dir(&next) {
                Ok(items) => break items,
                // (One that has gone since it was found is not missed.)
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                // One that cannot be read is passed over, and counted.
                Err(_) => {
                    shared.unread().folders.insert(next);
                }
            }
        };
    }
}

/// Prints each file with a match as its path, a NUL, `1` and a newline. The count is for the newline, at which `rg`
/// hands over what it has: with `-l --null` it would keep names back until it has 1 KB of them.
fn rg(root: &Path, text: &str, hidden: bool) -> Command {
    let mut rg = read_from("rg");
    rg.args(["-c", "-m1", "--null", "--line-buffered", "--no-ignore", "-F", "-i"]).args(hidden.then_some("--hidden")).args(["--", text]).arg(root);
    // The user's own defaults could change what is printed.
    rg.env_remove("RIPGREP_CONFIG_PATH");
    rg
}

/// A command that `in_files` reads. The system kills it when the thread that started it is gone, which waits for it:
/// when this program is killed no search is left running.
fn read_from(program: &str) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // SAFETY: it may be called between fork and exec.
    unsafe { command.pre_exec(|| if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    command
}

fn in_files(root: &Path, mut rg: Command, shared: &Shared, found: &Found) -> Result<(), String> {
    fs::read_dir(root).map_err(|e| e.to_string())?;
    let (paths, errors) = {
        let mut held = shared.child();
        if shared.stopped() {
            return Ok(());
        }
        let started = rg.spawn();
        let child = held.insert(started.map_err(|e| if e.kind() == ErrorKind::NotFound { "rg is not installed".into() } else { format!("rg: {e}") })?);
        (child.stdout.take(), child.stderr.take())
    };
    // The first line that is not about something it could not read says why it failed. All are read, or `rg` would wait
    // for it to be done.
    let under = root.to_string_lossy().into_owned();
    let why = std::thread::spawn(move || {
        let (mut unread, mut why) = (Unread::default(), None);
        for line in BufReader::new(errors?).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line).trim().to_owned();
            if !unread.heard(&line, &under) && !line.is_empty() {
                why.get_or_insert(line);
            }
        }
        Some((unread, why))
    });
    let (mut any, mut whole) = (false, false);
    let mut out = paths.map(BufReader::new);
    while let Some(out) = &mut out {
        let (mut path, mut count) = (Vec::new(), Vec::new());
        // Up to the NUL first: a name can have a newline.
        let read = out.read_until(0, &mut path).and_then(|_| out.read_until(b'\n', &mut count));
        if read.is_err() || path.pop() != Some(0) {
            whole = true;
            break;
        }
        if shared.stopped() || !hand_over(&PathBuf::from(OsString::from_vec(path)), found) {
            break;
        }
        any = true;
    }
    let child = shared.child().take();
    let Some(mut child) = child else { return Ok(()) };
    if !whole {
        let _ = child.kill(); // nobody wants more
    }
    let failed = child.wait().is_ok_and(|status| status.code() == Some(2));
    let Some((unread, why)) = why.join().ok().flatten().filter(|_| !shared.stopped()) else { return Ok(()) };
    let nothing = unread == Unread::default();
    {
        let mut all = shared.unread();
        all.folders.extend(unread.folders);
        all.files += unread.files;
    }
    // It ends so too where one folder of many cannot be read, which is no failure.
    match why {
        Some(why) if failed && !any && nothing => Err(why),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Dir;
    use std::ffi::OsStr;
    use std::os::unix::fs::symlink;
    use std::sync::mpsc::{Receiver, channel};

    /// A folder of this module's tests.
    fn dir(tag: &str) -> Dir {
        Dir::new(&format!("search-{tag}"))
    }

    /// A batch, or what `done` said.
    type Heard = Result<Vec<Entry>, Ended>;

    fn begin(root: &Path, text: &str, contents: bool, hidden: bool) -> (Search, Receiver<Heard>) {
        let (found, heard) = channel();
        let done = found.clone();
        let found = move |batch| drop(found.send(Ok(batch)));
        (start(root.into(), text.into(), contents, hidden, &Arc::default(), found, move |say| drop(done.send(Err(say)))), heard)
    }

    /// Everything until it is done, and what it said then.
    fn end(heard: &Receiver<Heard>) -> (Vec<Entry>, Ended) {
        let mut all = Vec::new();
        loop {
            match heard.recv_timeout(Duration::from_secs(20)).expect("the search did not end") {
                Ok(batch) => {
                    assert!(!batch.is_empty() && batch.len() <= BATCH);
                    all.extend(batch);
                }
                Err(say) => return (all, say),
            }
        }
    }

    /// The paths found, from `root`, in order.
    fn paths(root: &Path, text: &str, contents: bool, hidden: bool) -> Vec<PathBuf> {
        let (_search, heard) = begin(root, text, contents, hidden);
        let (all, say) = end(&heard);
        assert_eq!(say, Ok(None));
        let mut paths: Vec<_> = all.iter().map(|e| e.path.strip_prefix(root).unwrap().to_owned()).collect();
        paths.sort();
        paths
    }

    fn is(found: Vec<PathBuf>, expected: &[&str]) {
        assert_eq!(found, expected.iter().map(PathBuf::from).collect::<Vec<_>>());
    }

    fn no_rg() -> bool {
        let missing = Command::new("rg").arg("--version").output().is_err();
        if missing {
            eprintln!("skipped: rg is not installed");
        }
        missing
    }

    #[test]
    fn finds_names_under_the_root() {
        let t = dir("names");
        for name in ["Report.txt", "sub/deep/my report", "reports/other", "sub/no"] {
            t.file(name, "");
        }
        is(paths(&t.0, "report", false, false), &["Report.txt", "reports", "sub/deep/my report"]);
        is(paths(&t.0, "*.TXT", false, false), &["Report.txt"]);
        is(paths(&t.0, "nothing", false, false), &[]);
        let odd = OsStr::from_bytes(b"-\xff\n%report");
        t.file(Path::new("odd").join(odd), "");
        assert_eq!(paths(&t.0, "%rep", false, false), [Path::new("odd").join(odd)]);
        let (_search, heard) = begin(&t.0.join("gone"), "a", false, false);
        assert!(end(&heard).1.unwrap_err().contains("No such file"));
    }

    #[test]
    fn does_not_follow_links_or_loops() {
        let t = dir("links");
        t.file("a/x", "text");
        symlink(&t.0, t.0.join("a/x-root")).unwrap();
        symlink("x-loop", t.0.join("x-loop")).unwrap();
        is(paths(&t.0, "x", false, false), &["a/x", "a/x-root", "x-loop"]);
        if !no_rg() {
            is(paths(&t.0, "text", true, false), &["a/x"]);
        }
    }

    #[test]
    fn skips_hidden_folders_unless_asked() {
        let t = dir("hidden");
        for name in [".config/x", "a/.x", "a/x"] {
            t.file(name, "text");
        }
        for (text, contents) in [("x", false), ("text", true)] {
            if contents && no_rg() {
                return;
            }
            is(paths(&t.0, text, contents, false), &["a/x"]);
            is(paths(&t.0, text, contents, true), &[".config/x", "a/.x", "a/x"]);
        }
    }

    #[test]
    fn finds_text_in_files() {
        if no_rg() {
            return;
        }
        let t = dir("contents");
        t.file("a", "one\nThe Needle.*\n");
        t.file("needle.*", "nothing");
        let odd = OsStr::from_bytes(b"-\xff\n%");
        t.file(odd, "needle.*");
        // As it is written, not as a pattern; in a name it is one, and that file is found by its name alone.
        assert_eq!(paths(&t.0, "needle.*", true, false), [Path::new(odd), Path::new("a"), Path::new("needle.*")]);
        is(paths(&t.0, "--files", true, false), &[]);
    }

    #[test]
    fn names_and_contents_each_once() {
        if no_rg() {
            return;
        }
        let t = dir("both");
        t.file("plan.txt", "nothing");
        t.file("sub/notes", "the plan");
        t.file("sub/plan of it", "a plan");
        t.file("other", "nothing");
        is(paths(&t.0, "plan", true, false), &["plan.txt", "sub/notes", "sub/plan of it"]);
        is(paths(&t.0, "plan", false, false), &["plan.txt", "sub/plan of it"]);
        // What `rg` can't look for is said beside what the names gave.
        t.file("a\nb", "");
        let (_search, heard) = begin(&t.0, "a\nb", true, false);
        let (all, say) = end(&heard);
        assert!(all.len() == 1 && say.as_ref().is_err_and(|say| say.contains("not allowed")), "{say:?}");
        // A folder that is not there fails both, and is said once.
        let (_search, heard) = begin(&t.0.join("gone"), "plan", true, false);
        assert!(end(&heard).1.unwrap_err().contains("No such file"));
    }

    #[test]
    fn an_ignore_file_hides_nothing() {
        let t = dir("ignore");
        fs::create_dir_all(t.0.join(".git")).unwrap();
        for name in [".gitignore", ".ignore", ".rgignore"] {
            t.file(name, "*.log\nbuild/\n");
        }
        t.file("x.log", "text");
        t.file("build/x", "text");
        is(paths(&t.0, "x", false, false), &["build/x", "x.log"]);
        if !no_rg() {
            is(paths(&t.0, "text", true, false), &["build/x", "x.log"]);
        }
    }

    #[test]
    fn a_find_comes_while_rg_still_looks() {
        if no_rg() {
            return;
        }
        let t = dir("stream");
        let (tree, slow) = (t.0.join("tree"), t.0.join("slow"));
        let file = t.file("tree/a", "text");
        let c = std::ffi::CString::new(slow.as_os_str().as_bytes()).unwrap();
        // SAFETY: a C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        // A pipe that nobody writes to: this `rg` cannot end.
        let mut rg = rg(&tree, "text", false);
        rg.arg(&slow);
        let shared = Arc::new(Shared::default());
        let (send, entries) = sync_channel(BATCH);
        let looking = shared.clone();
        let looked = std::thread::spawn(move || in_files(&tree, rg, &looking, &send));
        let first = entries.recv_timeout(Duration::from_secs(20));
        assert!(!looked.is_finished());
        shared.end();
        assert_eq!(looked.join().unwrap(), Ok(()));
        assert_eq!(first.expect("it was kept back").unwrap().path, file);
    }

    #[test]
    fn stops() {
        let t = dir("stop-walk");
        for i in 0..200 {
            t.file(format!("{}/x{i}", i % 10), "");
        }
        let search = Search(Arc::default());
        let (send, entries) = sync_channel(1);
        let (root, looking) = (t.0.clone(), search.0.clone());
        let looked = std::thread::spawn(move || in_names(&root, "x", false, &looking, &send));
        // It is among them, and gets no further than the full channel lets it.
        entries.recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
        drop(search);
        // One was in the channel, and one waited to get in.
        let more = entries.iter().count();
        assert!(more <= 2, "{more} more came");
        assert_eq!(looked.join().unwrap(), Ok(()));
    }

    #[test]
    fn why_rg_failed_is_said_when_nothing_was_found() {
        if no_rg() {
            return;
        }
        let t = dir("rg-fails");
        t.file("a", "text");
        let said = |text: &str| {
            let (_search, heard) = begin(&t.0, text, true, false);
            let (all, say) = end(&heard);
            (all.len(), say)
        };
        let (found, say) = said("a\nb");
        assert!(found == 0 && say.as_ref().is_err_and(|say| say.contains("not allowed")), "{say:?}");
        assert_eq!(said("nothing"), (0, Ok(None)));
        // SAFETY: only reads the process's own id.
        if unsafe { libc::geteuid() } == 0 {
            return; // root reads everything
        }
        let closed = t.file("closed/b", "text").parent().unwrap().to_owned();
        let mode = |mode| fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
        mode(0);
        let results = (said("text"), said("nothing"));
        mode(0o700);
        let unread = || Ok(Some("1 folder could not be read".to_string()));
        assert_eq!(results, ((1, unread()), (0, unread())), "it is still a search that has ended");
    }

    #[test]
    fn what_rg_could_not_read_is_counted_and_is_no_failure() {
        let t = dir("rg-standin");
        t.file("closed/x", "");
        t.file("secret", "");
        let ends = |says: &str| {
            let mut rg = read_from("sh");
            rg.args(["-c", "printf '%s' \"$1\" >&2; exit 2", "rg", says]);
            let (shared, (send, _entries)) = (Shared::default(), sync_channel(BATCH));
            let ended = in_files(&t.0, rg, &shared, &send);
            (ended, shared.unread.lock().unwrap().said())
        };
        let denied = |name: &str| format!("rg: {}: Permission denied (os error 13)\n", t.0.join(name).display());
        assert_eq!(ends(&denied("closed")), (Ok(()), Some("1 folder could not be read".into())));
        assert_eq!(ends(&[denied("closed"), denied("secret"), denied("other: one")].concat()), (Ok(()), Some("2 folders and 1 file could not be read".into())));
        // Gone meanwhile.
        let gone = format!("rg: {0}: IO error for operation on {0}: No such file or directory (os error 2)\n", t.0.join("gone").display());
        assert_eq!(ends(&[denied("closed"), gone].concat()).1.unwrap(), "1 folder could not be read");
        // It could not run at all.
        assert_eq!(ends("rg: the literal \"\\n\" is not allowed\n\nConsider\n"), (Err("rg: the literal \"\\n\" is not allowed".into()), None));
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_counted_by_a_search_for_names_too() {
        use std::os::unix::fs::PermissionsExt;
        let t = dir("closed");
        t.file("closed/report", "text");
        t.file("open/other", "text");
        let mode = |mode| fs::set_permissions(t.0.join("closed"), fs::Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        let found = |text: &str, contents: bool| {
            let (_search, heard) = begin(&t.0, text, contents, false);
            let (all, say) = end(&heard);
            (all.len(), say)
        };
        let names = found("report", false);
        // With the contents looked through too, `rg` meets the same folder: it is one.
        let both = if no_rg() { None } else { Some(found("text", true)) };
        mode(0o755);
        assert_eq!(names, (0, Ok(Some("1 folder could not be read".into()))));
        assert!(both.clone().is_none_or(|both| both == (1, Ok(Some("1 folder could not be read".into())))), "{both:?}");
        // One that has gone since it was found is not missed.
        assert_eq!(found("report", false), (1, Ok(None)));
    }

    #[test]
    fn a_search_is_refused_while_too_many_have_not_ended() {
        let t = dir("too-many");
        t.file("report", "");
        // As where folders on a mount that hangs were searched: their threads never end.
        let walking = Arc::new(AtomicUsize::new(AT_ONCE));
        let heard = |walking: &Arc<AtomicUsize>| {
            let (found, heard) = channel();
            let done = found.clone();
            let _search = start(t.0.clone(), "report".into(), false, false, walking, move |batch: Vec<Entry>| drop(found.send(Ok(batch))), move |say| drop(done.send(Err(say))));
            end(&heard)
        };
        let (found, say) = heard(&walking);
        assert_eq!((found.len(), say), (0, Err("Too many searches have not ended: what they look through does not answer".into())));
        assert_eq!(walking.load(Ordering::Relaxed), AT_ONCE, "none was begun");
        // With room for one more it is made, and is counted only while it walks.
        walking.fetch_sub(1, Ordering::Relaxed);
        let (found, say) = heard(&walking);
        assert_eq!((found.len(), say), (1, Ok(None)));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(walking.load(Ordering::Relaxed), AT_ONCE - 1);
    }

    #[test]
    fn what_is_read_from_does_not_outlive_the_thread_that_started_it() {
        use std::os::unix::process::ExitStatusExt;
        // The thread ends with it still running, as when the program is killed.
        let mut left = std::thread::spawn(|| read_from("sleep").arg("600").spawn().unwrap()).join().unwrap();
        let begun = Instant::now();
        let ended = loop {
            match left.try_wait().unwrap() {
                None if begun.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(10)),
                ended => break ended,
            }
        };
        let _ = left.kill();
        assert_eq!(ended.and_then(|status| status.signal()), Some(libc::SIGKILL));
    }

    #[test]
    fn a_stopped_search_says_done() {
        let t = dir("stop");
        for folder in 0..200 {
            for file in 0..50 {
                t.file(format!("{folder}/{file}"), "");
            }
        }
        // One result while the walk goes on: the last batch is not waited for.
        t.file("first", "");
        let (search, heard) = begin(&t.0, "first", false, false);
        drop(search);
        let begun = Instant::now();
        let said = loop {
            match heard.recv_timeout(Duration::from_secs(1)).expect("done, at once") {
                Ok(_) => {} // it was under way
                Err(say) => break say,
            }
        };
        assert!(said == Ok(None) && begun.elapsed() < Duration::from_secs(1));
        // Both ends are gone: nothing can come any more.
        assert!(heard.recv_timeout(Duration::from_secs(5)).is_err_and(|e| e == RecvTimeoutError::Disconnected));
    }

    #[test]
    fn stopping_ends_rg() {
        // It stands in for `rg` with a lot to read.
        let mut slow = Command::new("sleep").arg("1000").stdout(Stdio::piped()).spawn().unwrap();
        let shared = Arc::new(Shared::default());
        let mut out = slow.stdout.take().unwrap();
        *shared.child() = Some(slow);
        drop(Search(shared.clone()));
        assert_eq!(std::io::Read::read(&mut out, &mut [0]).unwrap(), 0);
        let ended = shared.child().take().unwrap().wait().unwrap();
        assert!(!ended.success());
    }

    #[test]
    fn caps_at_ten_thousand() {
        let t = dir("cap");
        for i in 0..MAX {
            t.file(format!("x{i}"), "");
        }
        // As many as are shown is not too many.
        assert_eq!(paths(&t.0, "x", false, false).len(), MAX);
        t.file("x-more", "");
        let (_search, heard) = begin(&t.0, "x", false, false);
        let (all, say) = end(&heard);
        assert_eq!(all.len(), MAX);
        assert!(say.unwrap().unwrap().starts_with("more than 50 were"));
    }
}
