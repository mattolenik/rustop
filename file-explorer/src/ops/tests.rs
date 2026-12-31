use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{CString, OsStr};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, UNIX_EPOCH};

use Answer::{Cancel, Delete, KeepBoth, Replace, Retry, Skip};

/// A folder of the test's own, with a home trash in it, removed on drop. Never the real Trash or home.
struct Dir(PathBuf, Env);

impl Dir {
    fn new(tag: &str) -> Dir {
        Dir::under(&std::env::temp_dir(), tag)
    }

    fn under(base: &Path, tag: &str) -> Dir {
        let dir = base.join(format!("file-explorer-ops-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dir = fs::canonicalize(dir).unwrap();
        // SAFETY: only reads the process's own id.
        let roots = trash::Roots { home: dir.join("Trash"), mountinfo: String::new(), uid: unsafe { libc::geteuid() } };
        Dir(dir, Env { trash: roots })
    }

    fn path(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }

    fn folder(&self, name: impl AsRef<Path>) -> PathBuf {
        fs::create_dir_all(self.path(&name)).unwrap();
        self.path(name)
    }

    /// A file, in folders made for it.
    fn file(&self, name: impl AsRef<Path>, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// Runs it with nobody to answer: a question fails the test.
    fn run(&self, op: Op) -> Done {
        run(op, &self.1, &Script::default())
    }

    /// Runs it with these answers, and says what was asked.
    fn asked(&self, op: Op, answers: &[(Answer, bool)]) -> (Done, Vec<Question>) {
        let script = Script { answers: RefCell::new(answers.iter().copied().collect()), ..Script::default() };
        let done = run(op, &self.1, &script);
        assert_eq!(script.answers.borrow().len(), 0, "answers nobody asked for");
        (done, script.asked.into_inner())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        // A test can leave a folder that nothing may be written to.
        let _ = std::process::Command::new("chmod").args(["-R", "u+rwx", "--"]).arg(&self.0).output();
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Answers from a list, remembers what was asked and the last progress, and cancels when `stop` says so.
#[derive(Default)]
struct Script {
    answers: RefCell<VecDeque<(Answer, bool)>>,
    asked: RefCell<Vec<Question>>,
    last: RefCell<Progress>,
    stop: Option<fn(&Progress) -> bool>,
    /// How many more times it may go on before it is cancelled, if that is counted.
    waits: Cell<Option<usize>>,
}

impl Control for Script {
    fn progress(&self, p: &Progress) {
        *self.last.borrow_mut() = p.clone();
    }

    fn ask(&self, q: Question) -> (Answer, bool) {
        let answer = self.answers.borrow_mut().pop_front().unwrap_or_else(|| panic!("nobody expected {q:?}"));
        self.asked.borrow_mut().push(q);
        answer
    }

    fn wait_if_paused(&self) -> bool {
        let left = self.waits.get();
        self.waits.set(left.map(|left| left.saturating_sub(1)));
        left != Some(0) && !self.stop.is_some_and(|stop| stop(&self.last.borrow()))
    }
}

/// Everything under `dir` by its path from there: what it is, its mode, and a file's time and bytes or where a link leads.
fn tree(dir: &Path) -> BTreeMap<PathBuf, String> {
    let (mut all, mut todo) = (BTreeMap::new(), vec![dir.to_owned()]);
    while let Some(path) = todo.pop() {
        let meta = path.symlink_metadata().unwrap();
        let mode = meta.mode() & 0o7777;
        let text = if meta.is_dir() {
            todo.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            format!("folder {mode:o}")
        } else if meta.is_symlink() {
            format!("link to {:?}", fs::read_link(&path).unwrap())
        } else {
            format!("file {mode:o} {}.{} {:?}", meta.mtime(), meta.mtime_nsec(), String::from_utf8_lossy(&fs::read(&path).unwrap()))
        };
        all.insert(path.strip_prefix(dir).unwrap().to_owned(), text);
    }
    all
}

/// The names in a folder, hidden ones too, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn conflict(from: &Path, to: &Path, merge: bool) -> Question {
    Question::Conflict { from: from.into(), to: to.into(), merge }
}

/// A folder on another file system than the temp folder's, or None, having said so.
fn elsewhere(tag: &str) -> Option<Dir> {
    let shm = Path::new("/dev/shm");
    let dev = |path: &Path| fs::metadata(path).map(|m| m.dev()).ok();
    if dev(shm).is_none() || dev(shm) == dev(&std::env::temp_dir()) {
        eprintln!("skipped: /dev/shm is not another file system than the temp folder");
        return None;
    }
    Some(Dir::under(shm, tag))
}

/// A file of 64 MiB that takes no room.
fn big(path: &Path) {
    fs::File::create(path).unwrap().set_len(64 << 20).unwrap();
}

#[test]
fn copies_a_tree() {
    let t = Dir::new("tree");
    let src = t.folder("src");
    t.folder("src/empty");
    let a = t.file("src/a.txt", "alpha");
    let b = t.file("src/sub/b", "beta");
    symlink("a.txt", src.join("link")).unwrap();
    symlink("gone", src.join("broken")).unwrap();
    symlink("sub", src.join("to-folder")).unwrap();
    let old = UNIX_EPOCH + Duration::new(1_000_000_000, 123_000_000);
    for path in [&a, &b, &src.join("sub")] {
        fs::File::open(path).unwrap().set_modified(old).unwrap();
    }
    chmod(&b, 0o640);
    chmod(&a, 0o444);
    chmod(&src.join("sub"), 0o750);
    chmod(&src.join("empty"), 0o555);
    let before = tree(&src);

    let done = t.run(Op::Copy(into(std::slice::from_ref(&src), &t.folder("dst"))));
    let copy = t.path("dst/src");
    assert_eq!((tree(&copy), tree(&src)), (before.clone(), before));
    assert_eq!(fs::metadata(copy.join("sub")).unwrap().modified().unwrap(), old);
    assert_eq!(names(&t.path("dst")), ["src"]);
    assert_eq!((done.made, done.inverse), (vec![copy.clone()], Some(Op::Trash(vec![copy]))));
    assert!(done.skipped.is_empty() && !done.cancelled && done.refused.is_none() && done.replaced == 0);

    // A path with a slash at the end is the link still, not the folder it leads to; so is one with a dot.
    for (n, from) in ["to-folder/", "to-folder/."].iter().enumerate() {
        let to = t.folder(format!("links {n}")).join("to-folder");
        let done = t.run(Op::Copy(vec![(src.join(from), to.clone())]));
        assert_eq!((fs::read_link(&to).unwrap(), done.made), (PathBuf::from("sub"), vec![to]), "{from}");
    }
}

#[test]
fn a_fifo_is_skipped_and_named() {
    let t = Dir::new("fifo");
    t.file("src/a", "a");
    let pipe = t.path("src/pipe");
    let c = CString::new(pipe.as_os_str().as_bytes()).unwrap();
    // SAFETY: a C string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let done = t.run(Op::Copy(vec![(t.path("src"), t.path("dst"))]));
    assert_eq!(done.skipped, [(pipe, "a pipe is not copied".to_string())]);
    assert_eq!(names(&t.path("dst")), ["a"]);
    // One by itself too.
    let done = t.run(Op::Copy(vec![(t.path("src/pipe"), t.path("pipe"))]));
    assert_eq!((done.skipped.len(), done.made.len(), there(&t.path("pipe"))), (1, 0, false));
}

#[test]
fn conflict_replace_skip_keep_both() {
    for (answer, at_name, beside, replaced) in [(Replace, "new", None, 1), (Skip, "old", None, 0), (KeepBoth, "old", Some("new"), 0)] {
        let t = Dir::new(&format!("conflict-{answer:?}"));
        let (from, to) = (t.file("src/a.txt", "new"), t.file("dst/a.txt", "old"));
        let (done, asked) = t.asked(Op::Copy(vec![(from.clone(), to.clone())]), &[(answer, false)]);
        assert_eq!(asked, [conflict(&from, &to, false)]);
        let both = t.path("dst/a 2.txt");
        assert_eq!((text(&to), there(&both).then(|| text(&both)).as_deref(), text(&from)), (at_name.into(), beside, "new".into()), "{answer:?}");
        assert_eq!(done.replaced, replaced);
        assert_eq!(names(&t.path("dst")).len(), 1 + beside.iter().len());
        let made = match answer {
            Skip => vec![],
            KeepBoth => vec![both],
            _ => vec![to],
        };
        assert_eq!(done.made, made);
    }
}

#[test]
fn for_all_the_rest_is_asked_once() {
    let t = Dir::new("all");
    for name in ["a", "b", "c"] {
        t.file(format!("src/{name}"), "new");
        t.file(format!("dst/{name}"), "old");
    }
    let sources = ["a", "b", "c"].map(|name| t.path("src").join(name));
    let (done, asked) = t.asked(Op::Copy(into(&sources, &t.path("dst"))), &[(Skip, true)]);
    assert_eq!(asked.len(), 1);
    assert!(["a", "b", "c"].iter().all(|name| text(&t.path("dst").join(name)) == "old"));
    assert!(done.made.is_empty() && done.inverse.is_none() && done.skipped.is_empty());
    // And one answer alone is for that one.
    let (_, asked) = t.asked(Op::Copy(into(&sources, &t.path("dst"))), &[(Skip, false), (Replace, true)]);
    assert_eq!(asked.len(), 2);
    assert_eq!(["a", "b", "c"].map(|name| text(&t.path("dst").join(name))), ["old", "new", "new"]);
}

#[test]
fn folders_merge_and_ask_inside() {
    let t = Dir::new("merge");
    let (from, to) = (t.folder("src/d"), t.folder("dst/d"));
    t.file("src/d/x", "new");
    t.file("src/d/y", "only");
    t.file("dst/d/x", "old");
    t.file("dst/d/z", "kept");
    let (done, asked) = t.asked(Op::Copy(vec![(from.clone(), to.clone())]), &[(Replace, false), (Replace, false)]);
    assert_eq!(asked, [conflict(&from, &to, true), conflict(&from.join("x"), &to.join("x"), false)]);
    assert_eq!(["x", "y", "z"].map(|name| text(&to.join(name))), ["new", "only", "kept"]);
    assert_eq!((done.replaced, done.made, done.inverse), (1, vec![to.clone()], Some(Op::Trash(vec![to.join("y")]))));
    assert_eq!(names(&from), ["x", "y"]);
}

#[test]
fn a_merged_move_goes_back() {
    let t = Dir::new("merge-move");
    let (from, to) = (t.folder("src/d"), t.folder("dst/d"));
    t.file("src/d/x", "x");
    t.file("src/d/sub/y", "y");
    t.file("dst/d/z", "z");
    let before = tree(&t.path("src"));
    let (done, asked) = t.asked(Op::Move(vec![(from.clone(), to.clone())]), &[(Replace, false)]);
    assert_eq!(asked, [conflict(&from, &to, true)]);
    assert_eq!((names(&to), there(&from)), (vec!["sub".to_string(), "x".into(), "z".into()], false));
    // Undone in one step, with no question: the folder it came from, gone once it was empty, is made again.
    let back = t.run(done.inverse.unwrap());
    assert!(back.skipped.is_empty() && back.refused.is_none(), "{back:?}");
    assert_eq!((tree(&t.path("src")), names(&to)), (before, vec!["z".to_string()]));
}

#[test]
fn a_move_and_a_restore_make_the_folder_they_go_to() {
    let t = Dir::new("parents");
    let a = t.file("a", "a");
    let done = t.run(Op::Move(vec![(a.clone(), t.path("new/deeper/a"))]));
    assert_eq!((text(&t.path("new/deeper/a")), done.skipped.len()), ("a".into(), 0));
    // Undone, the folders made for it stay, empty.
    t.run(done.inverse.unwrap());
    assert_eq!((text(&a), names(&t.path("new/deeper")).len()), ("a".into(), 0));
    // A file where a folder would be is asked about, and nothing is made.
    let block = t.file("block", "");
    let (done, asked) = t.asked(Op::Move(vec![(a.clone(), block.join("in/a"))]), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { .. }]), "{asked:?}");
    assert_eq!((text(&a), text(&block), done.made.len()), ("a".into(), String::new(), 0));
    // Where a trashed thing was, the folder may be gone.
    let sub = t.file("sub/deeper/b", "b");
    let Some(restore) = t.run(Op::Trash(vec![t.path("sub")])).inverse else { panic!() };
    let Some(Op::Restore(mut items)) = t.run(Op::Trash(vec![a.clone()])).inverse else { panic!() };
    items[0].original = t.path("was/here/a");
    t.run(Op::Restore(items));
    t.run(restore);
    assert_eq!((text(&t.path("was/here/a")), text(&sub)), ("a".into(), "b".into()));
}

#[test]
fn a_file_and_a_folder_do_not_replace_each_other() {
    let t = Dir::new("mixed");
    let (file, folder) = (t.file("src/a", "file"), t.folder("dst/a"));
    t.file("dst/a/kept", "kept");
    for (from, to) in [(&file, &folder), (&folder, &file)] {
        let (done, asked) = t.asked(Op::Copy(vec![(from.clone(), to.clone())]), &[(Replace, false)]);
        assert_eq!(asked, [conflict(from, to, false)]);
        assert_eq!((done.skipped.len(), done.replaced, done.made.len()), (1, 0, 0));
    }
    assert_eq!((text(&file), text(&folder.join("kept"))), ("file".into(), "kept".into()));
}

#[test]
fn a_copy_onto_itself_is_a_copy_name() {
    let t = Dir::new("duplicate");
    let a = t.file("a.txt", "a");
    let folder = t.folder("d.x");
    for (path, first, second) in [(&a, "a copy.txt", "a copy 2.txt"), (&folder, "d.x copy", "d.x copy 2")] {
        for name in [first, second] {
            let done = t.run(Op::Copy(vec![(path.clone(), path.clone())]));
            assert_eq!((done.made, done.inverse), (vec![t.path(name)], Some(Op::Trash(vec![t.path(name)]))));
        }
    }
    assert_eq!(names(&t.0), ["a copy 2.txt", "a copy.txt", "a.txt", "d.x", "d.x copy", "d.x copy 2"]);
    assert_eq!(text(&t.path("a copy 2.txt")), "a");
}

#[test]
fn a_link_onto_itself_is_a_link_name() {
    let t = Dir::new("link");
    let (a, folder) = (t.file("a.txt", "a"), t.folder("d.x"));
    // Never the thing itself replaced by a link to itself, whatever was answered before.
    let done = t.run(Op::Link(vec![(a.clone(), a.clone()), (folder.clone(), folder.clone()), (a.clone(), t.path("./a.txt"))]));
    assert_eq!(done.made, ["a link.txt", "d.x link", "a link 2.txt"].map(|name| t.path(name)));
    assert_eq!((text(&a), fs::read_link(t.path("a link.txt")).unwrap(), fs::read_link(t.path("d.x link")).unwrap()), ("a".into(), a.clone(), folder));
    // A link over something else is asked about.
    let other = t.file("other", "other");
    let (done, asked) = t.asked(Op::Link(vec![(a.clone(), other.clone())]), &[(Replace, false)]);
    assert_eq!((asked, fs::read_link(&other).unwrap(), done.replaced, done.inverse), (vec![conflict(&a, &other, false)], a, 1, None));
}

#[test]
fn into_itself_is_refused() {
    let t = Dir::new("itself");
    let a = t.folder("t/a");
    t.file("t/a/b/f", "f");
    t.file("t/other", "other");
    symlink("a", t.path("t/l")).unwrap();
    let other = (t.path("t/other"), t.path("t/a/other"));
    // `k/..` is the folder `a`, though its text says `t`.
    symlink("a/b", t.path("t/k")).unwrap();
    let before = tree(&t.0);
    for to in ["t/a/b/a", "t/a/a", "t/l/b/a", "t/a/b/../b/a", "t/a/new/deeper/a", "t/k/../inside"] {
        for op in [Op::Copy, Op::Move] {
            // Nothing of it is done: not the pair that could be, either.
            let done = t.run(op(vec![other.clone(), (a.clone(), t.path(to))]));
            assert!(done.refused.as_ref().is_some_and(|why| why.contains("into itself")), "{to}: {done:?}");
            assert!(done.made.is_empty() && done.inverse.is_none());
            assert_eq!(tree(&t.0), before, "{to}");
        }
    }
    // A link to a folder is only a link.
    let done = t.run(Op::Copy(vec![(t.path("t/l"), t.path("t/a/b/l"))]));
    assert_eq!((done.refused, fs::read_link(t.path("t/a/b/l")).unwrap()), (None, PathBuf::from("a")));
}

#[test]
fn a_move_is_a_rename() {
    let t = Dir::new("rename");
    let (from, to) = (t.file("a", "a"), t.folder("dst").join("b"));
    let inode = fs::metadata(&from).unwrap().ino();
    let done = t.run(Op::Move(vec![(from.clone(), to.clone())]));
    assert_eq!((fs::metadata(&to).unwrap().ino(), there(&from)), (inode, false));
    assert_eq!((done.made, done.inverse), (vec![to.clone()], Some(Op::Move(vec![(to.clone(), from.clone())]))));
    // Onto itself: nothing to do, and nothing to undo.
    let done = t.run(Op::Move(vec![(to.clone(), to.clone()), (to.clone(), t.path("dst/../dst/b"))]));
    assert!(done.made.is_empty() && done.inverse.is_none() && done.refused.is_none());
    assert_eq!(fs::metadata(&to).unwrap().ino(), inode);
    // Another name of the same file is not written over: the system would leave both and say it moved.
    fs::hard_link(&to, t.path("twin")).unwrap();
    let (done, asked) = t.asked(Op::Move(vec![(to.clone(), t.path("twin"))]), &[(Replace, false), (Skip, false)]);
    assert_eq!((asked.len(), done.skipped.len(), done.made.len(), there(&to)), (2, 1, 0, true));
    fs::remove_file(t.path("twin")).unwrap();
    // Something in the way is asked about, and a move over it is a rename too.
    let other = t.file("other", "other");
    let (done, asked) = t.asked(Op::Move(vec![(to.clone(), other.clone())]), &[(Replace, false)]);
    assert_eq!(asked, [conflict(&to, &other, false)]);
    assert_eq!((fs::metadata(&other).unwrap().ino(), there(&to), done.replaced, done.inverse), (inode, false, 1, None));
}

#[test]
fn a_move_across_file_systems_copies_then_removes() {
    let Some(far) = elsewhere("move") else { return };
    let t = Dir::new("move");
    let src = t.folder("src");
    t.file("src/a", "a");
    t.file("src/sub/b", "b");
    t.folder("src/empty");
    symlink("a", src.join("link")).unwrap();
    chmod(&src.join("sub/b"), 0o600);
    let before = tree(&src);
    let to = far.path("moved");
    let done = t.run(Op::Move(vec![(src.clone(), to.clone())]));
    assert_eq!((tree(&to), there(&src)), (before.clone(), false));
    assert_eq!((&done.made, &done.inverse), (&vec![to.clone()], &Some(Op::Move(vec![(to.clone(), src.clone())]))));
    assert!(done.skipped.is_empty());
    // One file, over another.
    let (one, onto) = (t.file("one", "new"), far.file("one", "old"));
    let (done, _) = t.asked(Op::Move(into(std::slice::from_ref(&one), &far.0)), &[(Replace, false)]);
    assert_eq!((text(&onto), there(&one), done.replaced, names(&far.0)), ("new".into(), false, 1, vec!["moved".to_string(), "one".into()]));
    // And back.
    t.run(Op::Move(vec![(to.clone(), src.clone())]));
    assert_eq!((tree(&src), there(&to)), (before.clone(), false));
    // A link with a slash at its end: the link moves, and what it leads to is not emptied.
    symlink(&src, t.path("l")).unwrap();
    let done = t.run(Op::Move(vec![(t.path("l/"), far.path("l"))]));
    assert_eq!((tree(&src), fs::read_link(far.path("l")).unwrap(), there(&t.path("l"))), (before.clone(), src.clone(), false));
    assert!(done.skipped.is_empty());
    // The same slash on what is deleted, trashed and linked to.
    symlink(&src, t.path("l")).unwrap();
    t.run(Op::Link(vec![(t.path("l/"), t.path("to-l/"))]));
    assert_eq!(fs::read_link(t.path("to-l")).unwrap(), t.path("l"));
    t.run(Op::Trash(vec![t.path("to-l/")]));
    t.run(Op::Delete(vec![t.path("l/")]));
    assert_eq!((names(&t.0), tree(&src)), (vec!["Trash".to_string(), "src".into()], before));
}

#[test]
fn cancel_mid_file_leaves_no_part_and_no_final() {
    let t = Dir::new("cancel");
    let (from, dst) = (t.path("big"), t.folder("dst"));
    big(&from);
    // After the first piece.
    let script = Script { stop: Some(|p| p.bytes > 0), ..Script::default() };
    let done = run(Op::Copy(into(std::slice::from_ref(&from), &dst)), &t.1, &script);
    assert!(done.cancelled && done.made.is_empty() && done.inverse.is_none() && done.skipped.is_empty());
    assert_eq!((names(&dst), fs::metadata(&from).unwrap().len()), (vec![], 64 << 20));
    // One piece of 8 MiB, or the whole file where the file system shares its blocks.
    assert!(script.last.borrow().bytes >= 8 << 20);
}

#[test]
fn a_cancelled_copy_keeps_what_was_finished_and_can_be_undone() {
    let t = Dir::new("cancel-tree");
    t.file("src/a", "a");
    big(&t.folder("src").join("big"));
    t.file("src/c", "c");
    let script = Script { stop: Some(|p| p.current.ends_with("big") && p.bytes > 1), ..Script::default() };
    let done = run(Op::Copy(vec![(t.path("src"), t.path("dst"))]), &t.1, &script);
    assert!(done.cancelled);
    assert_eq!((names(&t.path("dst")), done.inverse), (vec!["a".to_string()], Some(Op::Trash(vec![t.path("dst")]))));
}

#[test]
fn a_move_cancelled_across_file_systems_keeps_every_source_not_whole() {
    let Some(far) = elsewhere("cancel-move") else { return };
    let t = Dir::new("cancel-move");
    let src = t.folder("src");
    t.file("src/a", "a");
    big(&src.join("big"));
    t.file("src/c", "c");
    let to = far.path("src");
    let script = Script { stop: Some(|p| p.current.ends_with("big") && p.bytes > 1), ..Script::default() };
    let done = run(Op::Move(vec![(src.clone(), to.clone())]), &t.1, &script);
    assert!(done.cancelled);
    // What was whole is there and nowhere else; the rest is where it was, whole.
    assert_eq!((names(&to), names(&src)), (vec!["a".to_string()], vec!["big".to_string(), "c".into()]));
    assert_eq!((text(&to.join("a")), fs::metadata(src.join("big")).unwrap().len(), text(&src.join("c"))), ("a".into(), 64 << 20, "c".into()));
    // Undone, the two halves are one again: a merge, which is asked about.
    let (_, asked) = t.asked(done.inverse.unwrap(), &[(Replace, false)]);
    assert_eq!(asked, [conflict(&to, &src, true)]);
    assert_eq!((names(&src), there(&to)), (vec!["a".to_string(), "big".into(), "c".into()], false));
}

#[test]
fn an_unreadable_file_is_asked_about_and_skipped() {
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root reads everything");
        return;
    }
    let t = Dir::new("unreadable");
    t.file("src/ok", "ok");
    let secret = t.file("src/secret", "secret");
    chmod(&secret, 0o000);
    let (done, asked) = t.asked(Op::Copy(vec![(t.path("src"), t.path("dst"))]), &[(Retry, false), (Skip, false)]);
    let Question::Failed { path, error } = &asked[1] else { panic!("{asked:?}") };
    assert_eq!((asked.len(), &asked[0], path), (2, &asked[1], &secret));
    assert!(error.contains("denied"), "{error}");
    assert_eq!(done.skipped, [(secret, error.clone())]);
    assert_eq!((names(&t.path("dst")), done.made, done.cancelled), (vec!["ok".to_string()], vec![t.path("dst")], false));

    // A folder that cannot be read is asked about before anything of it is made; Cancel ends the job.
    chmod(&t.path("src"), 0o000);
    let (done, asked) = t.asked(Op::Copy(vec![(t.path("src"), t.path("dst 2"))]), &[(Cancel, false)]);
    assert_eq!((asked.len(), done.cancelled, there(&t.path("dst 2"))), (1, true, false));
}

#[test]
fn the_inverse_of_each() {
    let t = Dir::new("inverse");
    let work = t.folder("work");
    t.file("work/a/f", "f");
    t.file("work/a/sub/g", "g");
    t.folder("work/b");
    let (a, b) = (work.join("a"), work.join("b"));
    let ops = [
        Op::Copy(into(std::slice::from_ref(&a), &b)),
        Op::Copy(vec![(a.clone(), a.clone())]),
        Op::Move(into(std::slice::from_ref(&a), &b)),
        Op::Move(vec![(a.join("f"), a.join("renamed"))]),
        // Names shifted along: undone in the other order, or the first would find its place taken.
        Op::Move(vec![(b.clone(), work.join("c")), (a.clone(), b.clone())]),
        Op::Link(vec![(a.join("f"), work.join("f link"))]),
        Op::NewFolder(work.join("New folder")),
        Op::NewFile { path: work.join("new.txt"), template: None },
        Op::NewFile { path: work.join("new.txt"), template: Some(a.join("f")) },
        Op::Trash(vec![a.clone(), b.clone()]),
    ];
    let before = tree(&work);
    for op in ops {
        let done = t.run(op.clone());
        assert!(done.refused.is_none() && done.skipped.is_empty(), "{op:?}: {done:?}");
        assert_ne!(tree(&work), before, "{op:?}");
        let back = t.run(done.inverse.unwrap());
        assert!(back.refused.is_none() && back.skipped.is_empty(), "{op:?}: {back:?}");
        assert_eq!(tree(&work), before, "{op:?}");
        // And what undoes the undoing does it again.
        assert!(back.inverse.is_some(), "{op:?}");
    }
    assert!(matches!(t.run(Op::Trash(vec![a])).inverse, Some(Op::Restore(items)) if items.len() == 1));
}

#[test]
fn inverse_leaves_out_what_was_replaced_or_skipped() {
    let t = Dir::new("left-out");
    for name in ["a", "b", "c"] {
        t.file(format!("src/{name}"), "new");
    }
    t.file("dst/a", "old");
    t.file("dst/b", "old");
    let sources = ["a", "b", "c"].map(|name| t.path("src").join(name));
    let (done, _) = t.asked(Op::Copy(into(&sources, &t.path("dst"))), &[(Replace, false), (Skip, false)]);
    assert_eq!((done.inverse, done.replaced), (Some(Op::Trash(vec![t.path("dst/c")])), 1));
    assert_eq!(done.made, [t.path("dst/a"), t.path("dst/c")]);
    assert_eq!(["a", "b", "c"].map(|name| text(&t.path("dst").join(name))), ["new", "old", "new"]);
}

#[test]
fn delete_does_not_follow_links() {
    let t = Dir::new("delete");
    let kept = t.file("outside/kept", "kept");
    t.file("tree/sub/f", "f");
    symlink(t.path("outside"), t.path("tree/sub/link")).unwrap();
    symlink("outside", t.path("link")).unwrap();
    symlink("link", t.path("loop")).unwrap();
    symlink("gone", t.path("broken")).unwrap();
    let done = t.run(Op::Delete(["tree", "link", "broken", "loop"].map(|name| t.path(name)).to_vec()));
    assert_eq!((names(&t.0), text(&kept)), (vec!["outside".to_string()], "kept".into()));
    assert!(done.inverse.is_none() && done.skipped.is_empty());
    // What is not there is asked about.
    let (done, asked) = t.asked(Op::Delete(vec![t.path("missing")]), &[(Skip, false)]);
    assert_eq!((asked.len(), done.skipped.len()), (1, 1));
}

#[test]
fn a_delete_is_cancelled_inside_a_folder() {
    let t = Dir::new("delete-cancel");
    for name in ["a", "b", "c"] {
        t.file(Path::new("big").join(name), "");
    }
    // Looked through, nothing is gone yet: one wait for the folder, three for what is in it.
    let script = Script { waits: Cell::new(Some(3)), ..Script::default() };
    let done = run(Op::Delete(vec![t.path("big"), t.path("outside")]), &t.1, &script);
    assert_eq!((done.cancelled, names(&t.path("big")).len()), (true, 3));
    // Cancelled while deleting: what is gone is gone, the rest stays.
    let script = Script { waits: Cell::new(Some(5)), ..Script::default() };
    let done = run(Op::Delete(vec![t.path("big")]), &t.1, &script);
    assert_eq!((done.cancelled, names(&t.path("big")).len(), done.skipped.len()), (true, 2, 0));
    assert!(script.last.borrow().current.starts_with(t.path("big")) && script.last.borrow().current != t.path("big"));
    // The same in the Trash.
    t.run(Op::Trash(vec![t.path("big")]));
    let script = Script { waits: Cell::new(Some(4)), ..Script::default() };
    let done = run(Op::EmptyTrash, &t.1, &script);
    assert_eq!((done.cancelled, trash::list(&t.1.trash).len(), names(&t.1.trash.home.join("files/big")).len()), (true, 1, 1));
}

#[test]
fn odd_names_copy() {
    let t = Dir::new("odd");
    let (long, letters) = ("x".repeat(255), "é".repeat(127));
    let odd: Vec<&OsStr> = [&b"\xff\n%-x"[..], b"-rf", b"%41", long.as_bytes(), letters.as_bytes()].map(OsStr::from_bytes).to_vec();
    let sources: Vec<PathBuf> = odd.iter().map(|name| t.file(Path::new("src").join(name), "odd")).collect();
    let held = |dir: &str| {
        let mut held: Vec<_> = fs::read_dir(t.path(dir)).unwrap().map(|e| e.unwrap().file_name()).collect();
        held.sort();
        held
    };
    let mut sorted = odd.clone();
    sorted.sort();

    let done = t.run(Op::Copy(into(&sources, &t.folder("dst"))));
    assert_eq!((held("dst"), done.skipped.len(), done.made.len()), (sorted.iter().map(|n| n.to_os_string()).collect(), 0, 5));
    assert!(done.made.iter().all(|path| text(path) == "odd"));
    // Duplicated: a name of 255 bytes is cut to make room.
    let twice = t.run(Op::Copy(done.made.iter().map(|path| (path.clone(), path.clone())).collect()));
    assert_eq!((held("dst").len(), twice.made.len()), (10, 5));
    assert!(twice.made.iter().all(|path| path.file_name().unwrap().len() <= 255 && text(path) == "odd"));
    t.run(twice.inverse.unwrap());
    // Moved, trashed, and both undone.
    let moved = t.run(Op::Move(into(&done.made, &t.folder("moved"))));
    assert_eq!((held("moved"), held("dst").len()), (held("src"), 0));
    let trashed = t.run(Op::Trash(moved.made.clone()));
    assert_eq!(held("moved").len(), 0);
    t.run(trashed.inverse.unwrap());
    t.run(moved.inverse.unwrap());
    assert_eq!((held("dst"), held("moved").len()), (held("src"), 0));
    // And linked.
    let links = t.run(Op::Link(into(&sources, &t.folder("links"))));
    assert_eq!(links.made.iter().map(|link| fs::read_link(link).unwrap()).collect::<Vec<_>>(), sources);
}

#[test]
fn new_file_from_a_template() {
    let t = Dir::new("template");
    let template = t.file("Templates/letter.txt", "Dear");
    chmod(&template, 0o640);
    fs::File::open(&template).unwrap().set_modified(UNIX_EPOCH).unwrap();
    let path = t.path("new.txt");
    let done = t.run(Op::NewFile { path: path.clone(), template: Some(template.clone()) });
    assert_eq!((text(&path), fs::metadata(&path).unwrap().mode() & 0o777, done.made), ("Dear".into(), 0o640, vec![path.clone()]));
    // It is new, not as old as the template.
    assert_ne!(fs::metadata(&path).unwrap().modified().unwrap(), UNIX_EPOCH);
    // What is there is never written over.
    fs::write(&path, "mine").unwrap();
    for template in [Some(template), None] {
        let done = t.run(Op::NewFile { path: path.clone(), template });
        assert!(done.refused.is_some() && done.made.is_empty() && done.inverse.is_none());
    }
    assert!(t.run(Op::NewFolder(path.clone())).refused.is_some());
    assert_eq!((text(&path), names(&t.0)), ("mine".into(), vec!["Templates".to_string(), "new.txt".into()]));
    // An empty one, and a template that is a link.
    symlink("Templates/letter.txt", t.path("link")).unwrap();
    t.run(Op::NewFile { path: t.path("empty"), template: None });
    t.run(Op::NewFile { path: t.path("linked"), template: Some(t.path("link")) });
    assert_eq!((text(&t.path("empty")), text(&t.path("linked"))), (String::new(), "Dear".into()));
}

#[test]
fn empty_trash() {
    let t = Dir::new("empty");
    t.file("tree/sub/f", "f");
    let kept = t.file("kept", "kept");
    symlink(&kept, t.path("link")).unwrap();
    t.run(Op::Trash(vec![t.path("tree"), t.path("link")]));
    assert_eq!(trash::list(&t.1.trash).len(), 2);
    let done = t.run(Op::EmptyTrash);
    assert_eq!((trash::list(&t.1.trash), names(&t.1.trash.home.join("files")), names(&t.1.trash.home.join("info"))), (vec![], vec![], vec![]));
    assert!(done.inverse.is_none() && done.skipped.is_empty() && there(&kept));
}

#[test]
fn restore_asks_about_what_is_there() {
    let t = Dir::new("restore");
    let path = t.file("sub/a.txt", "old");
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![path.clone()])).inverse else { panic!() };
    t.file("sub/a.txt", "new");
    let (done, asked) = t.asked(Op::Restore(items.clone()), &[(Skip, false)]);
    assert_eq!(asked, [conflict(&items[0].file, &path, false)]);
    assert_eq!((trash::list(&t.1.trash), done.inverse, text(&path)), (items.clone(), None, "new".into()));
    let (done, _) = t.asked(Op::Restore(items.clone()), &[(KeepBoth, false)]);
    let both = t.path("sub/a 2.txt");
    assert_eq!((trash::list(&t.1.trash), text(&both), text(&path)), (vec![], "old".into(), "new".into()));
    assert_eq!((done.made, done.inverse), (vec![both.clone()], Some(Op::Trash(vec![both]))));
    // Replace, and what was in the way is gone for good: not in what undoes it.
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![path.clone()])).inverse else { panic!() };
    t.file("sub/a.txt", "newer");
    let (done, _) = t.asked(Op::Restore(items), &[(Replace, false)]);
    assert_eq!((text(&path), done.replaced, done.inverse, trash::list(&t.1.trash)), ("new".into(), 1, None, vec![]));
    assert_eq!(names(&t.1.trash.home.join("info")).len(), 0);
}

#[test]
fn restore_to_another_file_system_copies_then_removes() {
    let Some(far) = elsewhere("restore") else { return };
    let t = Dir::new("restore-far");
    // As if it had been trashed from there: another program's copy into the home trash.
    t.file("tree/sub/f", "f");
    let before = tree(&t.path("tree"));
    let Some(Op::Restore(mut items)) = t.run(Op::Trash(vec![t.path("tree")])).inverse else { panic!() };
    items[0].original = far.path("was/here/tree");
    let done = t.run(Op::Restore(items.clone()));
    assert_eq!((tree(&items[0].original), trash::list(&t.1.trash), done.skipped.len()), (before, vec![], 0));
    assert_eq!(names(&t.1.trash.home.join("info")).len(), 0);
    assert_eq!(done.inverse, Some(Op::Trash(vec![items[0].original.clone()])));
}

#[test]
fn what_has_no_trash_is_asked_about() {
    let Some(far) = elsewhere("no-trash") else { return };
    let t = Dir::new("no-trash");
    let (a, b) = (far.file("a", "a"), far.file("b", "b"));
    let no_trash = |path: &Path| Question::NoTrash { path: path.into() };
    let (done, asked) = t.asked(Op::Trash(vec![a.clone(), b.clone()]), &[(Skip, false), (Delete, false)]);
    assert_eq!(asked, [no_trash(&a), no_trash(&b)]);
    assert_eq!((there(&a), there(&b), done.skipped.len(), done.inverse), (true, false, 1, None));
    assert!(done.skipped[0].1.contains("no Trash"), "{:?}", done.skipped);
}

#[test]
fn a_file_that_fails_halfway_leaves_no_part() {
    let t = Dir::new("halfway");
    // The one file anybody may open and nobody can read from its start.
    let (done, asked) = t.asked(Op::Copy(vec![("/proc/self/mem".into(), t.path("mem"))]), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { .. }]), "{asked:?}");
    assert_eq!((names(&t.0), done.skipped.len()), (vec![], 1));
}

/// Real mounts, in a mount namespace of the test's own.
#[test]
fn real_mounts() {
    use trash::tests::{bind, mount, namespace, unmount};
    if !namespace("ops::tests::real_mounts") {
        return;
    }
    let t = Dir::new("namespace");

    // A full disk: no half file, no temporary one.
    let full = t.folder("full");
    mount(&full, "size=1m");
    let four = t.file("four", &"x".repeat(4 << 20));
    let (done, asked) = t.asked(Op::Copy(into(std::slice::from_ref(&four), &full)), &[(Skip, false)]);
    let [Question::Failed { path, error }] = &asked[..] else { panic!("{asked:?}") };
    assert!(path == &four && error.contains("No space"), "{error}");
    assert_eq!((names(&full), done.skipped.len(), done.made.len()), (vec![], 1, 0));
    // And a move there leaves the file where it was.
    let (done, _) = t.asked(Op::Move(into(std::slice::from_ref(&four), &full)), &[(Skip, false)]);
    assert_eq!((names(&full), fs::metadata(&four).unwrap().len(), done.inverse), (vec![], 4 << 20, None));
    unmount(&full);

    // One folder at two places: a file moved over itself is not copied and then removed.
    let (real, alias) = (t.folder("real"), t.folder("alias"));
    let same = t.file("real/same", "same");
    t.folder("real/empty");
    bind(&real, &alias);
    let one = vec![(same.clone(), alias.join("same"))];
    for op in [Op::Move(one.clone()), Op::Move(vec![(real.clone(), alias.clone())]), Op::Link(one.clone()), Op::Copy(one)] {
        let (done, asked) = t.asked(op.clone(), &[(Replace, true), (Skip, false)]);
        assert!(matches!(&asked[..], [Question::Conflict { .. }, Question::Failed { .. }]), "{op:?}: {asked:?}");
        assert_eq!((text(&same), done.skipped.len(), done.replaced), ("same".into(), 1, 0), "{op:?}");
        // The folder merged with itself keeps its empty folders.
        assert_eq!(names(&real), ["empty", "same"], "{op:?}");
    }
    // Into itself by the other path is refused like any other.
    for to in [alias.join("inner"), alias.join("empty/inner")] {
        let done = t.run(Op::Copy(vec![(real.clone(), to)]));
        assert!(done.refused.is_some() && names(&real) == ["empty", "same"], "{done:?}");
    }
    unmount(&alias);

    // A folder with a folder of the same file system mounted in it: deleting it would empty the other.
    let (near, bound) = (t.file("near/kept", "kept"), t.folder("holder/bound"));
    bind(&t.path("near"), &bound);
    let (done, asked) = t.asked(Op::Delete(vec![t.path("holder")]), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("mounted")), "{asked:?}");
    assert_eq!((text(&near), done.skipped.len()), ("kept".into(), 1));
    unmount(&bound);
    t.run(Op::Delete(vec![t.path("holder")]));
    assert_eq!((text(&near), there(&t.path("holder"))), ("kept".into(), false));

    // A folder with a file system mounted in it.
    let point = t.folder("tree/sub/point");
    t.file("tree/own", "own");
    mount(&point, "size=1m");
    fs::write(point.join("far"), "far").unwrap();
    let other = t.folder("other");
    mount(&other, "size=1m");
    // Copied without what is mounted there, and that is said.
    let done = t.run(Op::Copy(vec![(t.path("tree"), t.path("copy"))]));
    assert_eq!((names(&t.path("copy")), names(&t.path("copy/sub")), done.skipped.len()), (vec!["own".to_string(), "sub".into()], vec![], 1));
    assert!(done.skipped[0].0 == point && done.skipped[0].1.contains("mounted"), "{:?}", done.skipped);
    // Not moved to another file system, where the folder would be taken apart; not deleted.
    for op in [Op::Move(into(&[t.path("tree")], &other)), Op::Delete(vec![t.path("tree")]), Op::Delete(vec![point.clone()])] {
        let (done, asked) = t.asked(op.clone(), &[(Skip, false)]);
        let [Question::Failed { error, .. }] = &asked[..] else { panic!("{op:?}: {asked:?}") };
        assert!(error.contains("mounted"), "{error}");
        assert_eq!((names(&other), text(&point.join("far")), text(&t.path("tree/own")), done.skipped.len()), (vec![], "far".into(), "own".into(), 1), "{op:?}");
    }
    // On the same file system it goes along with its folder, as the system has it.
    t.run(Op::Move(vec![(t.path("tree"), t.path("renamed"))]));
    assert_eq!(text(&t.path("renamed/sub/point/far")), "far");
    unmount(&t.path("renamed/sub/point"));
    unmount(&other);
}

#[test]
fn titles() {
    let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    assert_eq!(Op::Copy(into(&paths(&["/a/x.txt", "/a/y", "/a/z"]), "/b".as_ref())).title(), "Copying 3 items");
    assert_eq!(Op::Move(into(&paths(&["/a/x.txt"]), "/b".as_ref())).title(), "Moving x.txt");
    assert_eq!(Op::Move(vec![("/a/x.txt".into(), "/a/y.txt".into())]).title(), "Renaming x.txt");
    assert_eq!(Op::Trash(paths(&["/a/x.txt"])).title(), "Moving x.txt to Trash");
    assert_eq!(Op::Delete(paths(&["/a/x", "/a/y"])).title(), "Deleting 2 items");
    assert_eq!(Op::NewFolder("/a/New folder".into()).title(), "Making New folder");
    assert_eq!(into(&paths(&["/a/x", "/"]), "/b".as_ref()), [("/a/x".into(), "/b/x".into())]);
}

/// Waits until `met`, woken by the job.
fn until(woken: &Receiver<()>, mut met: impl FnMut() -> bool) {
    while !met() {
        woken.recv_timeout(Duration::from_secs(20)).expect("the job did not get there");
    }
}

fn started(t: &Dir, op: Op) -> (Job, Receiver<()>) {
    let (wake, woken) = channel();
    let env = Env { trash: trash::Roots { home: t.1.trash.home.clone(), mountinfo: String::new(), uid: t.1.trash.uid } };
    let wake = move || {
        let _ = wake.send(());
    };
    (start(op, env, wake), woken)
}

#[test]
fn pause_holds_and_resumes() {
    let t = Dir::new("pause");
    let (from, to) = (t.file("src/a", "new"), t.file("dst/a", "old"));
    let (mut job, woken) = started(&t, Op::Copy(vec![(from.clone(), to.clone())]));
    assert_eq!(job.title, "Copying a");
    // It waits for an answer: paused before it gets one, so it stops at the next piece for sure.
    until(&woken, || job.question().is_some());
    assert_eq!(job.question(), Some(conflict(&from, &to, false)));
    job.set_paused(true);
    job.answer(Replace, false);
    until(&woken, || job.progress().bytes == 3);
    std::thread::sleep(Duration::from_millis(100));
    assert!(job.paused() && job.question().is_none() && job.take_done().is_none());
    assert_eq!(text(&to), "old");
    job.set_paused(false);
    let mut done = None;
    until(&woken, || {
        done = job.take_done();
        done.is_some()
    });
    assert_eq!((text(&to), done.unwrap().replaced, job.take_done().is_none(), names(&t.path("dst"))), ("new".into(), 1, true, vec!["a".to_string()]));
}

#[test]
fn a_job_cancelled_while_it_asks_or_is_paused_ends() {
    let t = Dir::new("job-cancel");
    let (from, to) = (t.file("src/a", "new"), t.file("dst/a", "old"));
    for paused in [false, true] {
        let (mut job, woken) = started(&t, Op::Copy(vec![(from.clone(), to.clone())]));
        until(&woken, || job.question().is_some());
        if paused {
            job.set_paused(true);
            job.answer(Replace, false);
            until(&woken, || job.progress().bytes == 3);
        }
        job.cancel();
        let mut done = None;
        until(&woken, || {
            done = job.take_done();
            done.is_some()
        });
        assert!(done.unwrap().cancelled);
        assert_eq!((text(&to), names(&t.path("dst"))), ("old".into(), vec!["a".to_string()]));
    }
    // Two jobs are told apart.
    let (one, two) = (started(&t, Op::EmptyTrash).0, started(&t, Op::EmptyTrash).0);
    assert_ne!(one.id, two.id);
}

#[test]
fn progress_totals_arrive() {
    let t = Dir::new("totals");
    t.file("src/a", "alpha");
    t.file("src/sub/b", "beta");
    t.file("src/sub/empty", "");
    let script = Script::default();
    run(Op::Copy(vec![(t.path("src"), t.path("dst"))]), &t.1, &script);
    let last = script.last.into_inner();
    // Two folders and three files.
    assert_eq!((last.files, last.files_total, last.bytes, last.bytes_total), (5, Some(5), 9, Some(9)));
    // What needs no count has its total from the start.
    let script = Script::default();
    run(Op::Delete(vec![t.path("src"), t.path("dst")]), &t.1, &script);
    let last = script.last.into_inner();
    assert_eq!((last.files, last.files_total), (2, Some(2)));
}
