use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{CString, OsStr};
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use Answer::{Cancel, Delete, KeepBoth, Replace, Retry, Skip};

/// What is said of a link that would take the place of what it needs.
const WOULD_LOSE: [&str; 4] = ["is a link to what it would replace", "leads into what it would replace", "leads through what it would replace", "would lead to, or through, what it replaces"];

/// A folder of the test's own, with a home trash in it, removed on drop. Never the real Trash or home.
struct Dir(PathBuf, Env);

impl Dir {
    fn new(tag: &str) -> Dir {
        Dir::under(&std::env::temp_dir(), tag)
    }

    fn under(base: &Path, tag: &str) -> Dir {
        let name = format!("file-explorer-ops-{tag}-");
        // What a run that was killed left, which nothing in it could clear: of this test, and of a process that is gone.
        for left in fs::read_dir(base).into_iter().flatten().flatten() {
            let process = left.file_name().to_str().and_then(|left| left.strip_prefix(&name)?.parse::<u32>().ok());
            if process.is_some_and(|id| !Path::new("/proc").join(id.to_string()).exists()) {
                drop(Dir(left.path(), Env { trash: trash::Roots { home: left.path(), mountinfo: String::new() } }));
            }
        }
        let dir = base.join(format!("{name}{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dir = fs::canonicalize(dir).unwrap();
        let roots = trash::Roots { home: dir.join("Trash"), mountinfo: String::new() };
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
    Question::Conflict { from: from.into(), to: to.into(), merge, mixed: false }
}

/// A folder on another file system than the temp folder's, or None, having said so.
fn elsewhere(tag: &str) -> Option<Dir> {
    Some(Dir::under(crate::tests::elsewhere()?, tag))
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
    crate::tests::fifo(&pipe);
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
fn for_all_the_rest_is_for_the_rest_of_its_own_kind() {
    let t = Dir::new("kinds");
    let (from, to) = (t.folder("src/d"), t.folder("dst/d"));
    for file in ["d/x", "d/e/y", "a"] {
        t.file(format!("src/{file}"), "new");
        t.file(format!("dst/{file}"), "old");
    }
    let old = |t: &Dir| ["d/x", "d/e/y", "a"].map(|file| text(&t.path("dst").join(file)) == "old");
    // "Merge, for all the rest" merges the folder in it too, and replaces no file: the first of those is asked about.
    let (done, asked) = t.asked(Op::Copy(vec![(from.clone(), to.clone())]), &[(Replace, true), (Skip, true)]);
    assert!(matches!(&asked[..], [Question::Conflict { merge: true, .. }, Question::Conflict { merge: false, .. }]), "{asked:?}");
    assert_eq!((asked[0].clone(), old(&t), done.replaced), (conflict(&from, &to, true), [true; 3], 0));
    // "Replace, for all the rest" of a file merges no folder: that is asked about, and skipped here with what is in it.
    let pairs = vec![(t.path("src/a"), t.path("dst/a")), (from.clone(), to.clone())];
    let (done, asked) = t.asked(Op::Copy(pairs.clone()), &[(Replace, true), (Skip, false)]);
    assert_eq!(asked, [conflict(&pairs[0].0, &pairs[0].1, false), conflict(&from, &to, true)]);
    assert_eq!((old(&t), done.replaced), ([true, true, false], 1));
    // Merged by an answer of its own, the files in it are the files' answer's.
    let (done, asked) = t.asked(Op::Copy(pairs), &[(Replace, true), (Replace, false), (Replace, false)]);
    assert!(matches!(&asked[..], [_, Question::Conflict { merge: true, .. }, Question::Conflict { merge: true, .. }]), "{asked:?}");
    assert_eq!((old(&t), done.replaced), ([false; 3], 3));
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
fn a_link_moved_into_the_folder_it_leads_to_by_way_of_itself_comes_back() {
    let t = Dir::new("link-into-itself");
    let target = t.folder("target");
    let link = t.path("b");
    symlink(&target, &link).unwrap();
    symlink("b", t.path("also")).unwrap();
    for way in [link.clone(), t.path("also")] {
        let done = t.run(Op::Move(vec![(link.clone(), way.join("b"))]));
        assert_eq!((done.made, there(&link), fs::read_link(target.join("b")).unwrap()), (vec![target.join("b")], false, target.clone()));
        let back = t.run(done.inverse.unwrap());
        assert_eq!((back.made, fs::read_link(&link).unwrap(), names(&target).len()), (vec![link.clone()], target.clone(), 0));
    }
}

#[test]
fn a_folder_that_an_undo_makes_anew_is_as_closed_as_it_was() {
    let t = Dir::new("merge-modes");
    let (from, to) = (t.folder("src/keys"), t.folder("dst/keys"));
    t.file("src/keys/id", "secret");
    t.file("src/keys/sub/deep/more", "secret");
    t.folder("dst/keys/sub/deep");
    for (folder, mode) in [("", 0o700), ("sub", 0o750), ("sub/deep", 0o1711)] {
        chmod(&from.join(folder), mode);
    }
    let before = tree(&from);
    let (done, _) = t.asked(Op::Move(vec![(from.clone(), to.clone())]), &[(Replace, true)]);
    assert!(!there(&from));
    t.run(done.inverse.unwrap());
    assert_eq!(tree(&from), before);
    // Of a folder that is gone otherwise nobody knows who could look into it: only the user can, then.
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![from.join("sub/deep/more")])).inverse else { panic!() };
    fs::remove_dir_all(&from).unwrap();
    t.run(Op::Restore(items));
    assert_eq!(["", "sub", "sub/deep"].map(|folder| from.join(folder).metadata().unwrap().mode() & 0o7777), [0o700; 3]);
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
        assert_eq!(asked, [Question::Conflict { from: from.clone(), to: to.clone(), merge: false, mixed: true }]);
        assert_eq!((done.skipped.len(), done.replaced, done.made.len()), (1, 0, 0));
    }
    // A link to a folder can take a file's place: that is one rename.
    let (_, asked) = t.asked(Op::Link(vec![(folder.clone(), file.clone())]), &[(Skip, false)]);
    assert_eq!(asked, [conflict(&folder, &file, false)]);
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
    let Question::Failed { path, error, .. } = &asked[1] else { panic!("{asked:?}") };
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
    let done = run(Op::EmptyTrash(trash::everything(&t.1.trash)), &t.1, &script);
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
    let done = t.run(Op::EmptyTrash(trash::everything(&t.1.trash)));
    assert_eq!((trash::list(&t.1.trash), names(&t.1.trash.home.join("files")), names(&t.1.trash.home.join("info"))), (vec![], vec![], vec![]));
    assert!(done.inverse.is_none() && done.skipped.is_empty() && there(&kept));
}

#[test]
fn what_is_deleted_in_the_trash_leaves_no_record() {
    let t = Dir::new("delete-trashed");
    t.file("tree/f", "f");
    let kept = t.file("kept", "kept");
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![t.path("tree"), kept.clone()])).inverse else { panic!() };
    // What came since it was asked is not deleted with the rest.
    let empty = Op::EmptyTrash(items[..1].to_vec());
    let done = t.run(Op::DeleteTrashed(items[..1].to_vec()));
    assert_eq!((trash::list(&t.1.trash), names(&t.1.trash.home.join("info"))), (items[1..].to_vec(), vec!["kept.trashinfo".to_string()]));
    assert_eq!((done.inverse, text(&t.1.trash.home.join("directorysizes"))), (None, String::new()));
    t.run(empty);
    assert_eq!(trash::list(&t.1.trash), items[1..]);
}

#[test]
fn nothing_is_restored_or_deleted_by_way_of_a_link_in_the_trash() {
    let t = Dir::new("trash-link");
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![t.file("a", "a")])).inverse else { panic!() };
    let files = t.1.trash.home.join("files");
    fs::rename(&files, t.path("real")).unwrap();
    symlink(t.path("real"), &files).unwrap();
    let (done, asked) = t.asked(Op::Restore(items.clone()), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("is left alone")), "{asked:?}");
    assert_eq!((done.made, done.inverse, done.skipped.len(), &done.skipped[0].0), (vec![], None, 1, &items[0].file));
    for op in [Op::DeleteTrashed(items.clone()), Op::EmptyTrash(items.clone())] {
        let (done, asked) = t.asked(op, &[(Skip, false)]);
        assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("is left alone")), "{asked:?}");
        assert_eq!(done.skipped.len(), 1);
    }
    assert_eq!((text(&t.path("real/a")), there(&items[0].info)), ("a".into(), true));
}

/// Answers the first question with Keep both, having swapped the Trash's `files` for a link to `real/`, and the others with Skip.
struct Swap<'a>(&'a Dir, RefCell<Vec<Question>>);

impl Control for Swap<'_> {
    fn progress(&self, p: &Progress) {
        assert!(!p.current.starts_with("/proc"), "{p:?}");
    }

    fn ask(&self, q: Question) -> (Answer, bool) {
        let first = self.1.borrow().is_empty();
        self.1.borrow_mut().push(q);
        if first {
            let files = self.0.1.trash.home.join("files");
            fs::rename(&files, self.0.path("aside")).unwrap();
            symlink(self.0.path("real"), &files).unwrap();
        }
        (if first { KeepBoth } else { Skip }, false)
    }

    fn wait_if_paused(&self) -> bool {
        true
    }
}

#[test]
fn each_restored_item_s_trash_is_looked_at_when_it_is_its_turn() {
    let t = Dir::new("restore-turn");
    let paths = ["a", "b"].map(|name| t.file(name, "thrown away"));
    let Some(Op::Restore(items)) = t.run(Op::Trash(paths.to_vec())).inverse else { panic!() };
    t.file("a", "new");
    for name in ["a", "b"] {
        t.file(Path::new("real").join(name), "kept");
    }
    // The question about the first stands open while its trash is swapped.
    let swap = Swap(&t, RefCell::default());
    let done = run(Op::Restore(items.clone()), &t.1, &swap);
    let asked = swap.1.into_inner();
    assert!(matches!(&asked[..], [Question::Conflict { from, .. }, Question::Failed { path, error, .. }] if *from == items[0].file && *path == items[1].file && error.contains("is left alone")), "{asked:?}");
    // The one that was looked at came from there; the other is not taken from where the link leads.
    assert_eq!((text(&t.path("a 2")), done.made, there(&paths[1])), ("thrown away".into(), vec![t.path("a 2")], false));
    assert_eq!((names(&t.path("real")), names(&t.path("aside"))), (vec!["a".to_string(), "b".into()], vec!["b".to_string()]));
}

#[test]
fn what_cannot_be_deleted_in_the_trash_is_asked_about_one_by_one() {
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        return; // root can delete it
    }
    let t = Dir::new("trash-fails");
    let files = ["a", "b", "c"].map(|name| t.file(name, ""));
    let Some(Op::Restore(items)) = t.run(Op::Trash(files.to_vec())).inverse else { panic!() };
    // The Trash's own folder is not one of what was thrown away: it stays as it is.
    let held = t.1.trash.home.join("files");
    chmod(&held, 0o555);
    let (done, asked) = t.asked(Op::EmptyTrash(items), &[(Skip, false), (Skip, true)]);
    chmod(&held, 0o755);
    assert!(matches!(&asked[..], [Question::Failed { path: a, .. }, Question::Failed { path: b, .. }] if *a == files[0] && *b == files[1]), "{asked:?}");
    assert_eq!((done.skipped.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>(), trash::list(&t.1.trash).len()), (files.to_vec(), 3));
}

#[test]
fn a_folder_with_a_mount_in_it_is_a_failure_and_not_offered_to_delete() {
    let mut t = Dir::new("busy");
    let tree = t.folder("tree");
    t.1.trash.mountinfo = format!("2 1 0:2 / {}/in rw - ext4 /dev/y rw\n", tree.display());
    let (done, asked) = t.asked(Op::Trash(vec![tree.clone()]), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("mounted")), "{asked:?}");
    assert_eq!((there(&tree), done.skipped.len(), done.inverse), (true, 1, None));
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
    // Neither went to a Trash: one was left where it is, the other is gone for good, and the job says which.
    assert_eq!((done.did, done.deleted), (1, 1));
    // One that does: it is counted, and is none of those deleted for good.
    let here = t.file("here", "h");
    let (done, _) = t.asked(Op::Trash(vec![here, far.file("c", "c")]), &[(Skip, false)]);
    assert_eq!((done.did, done.deleted, done.skipped.len()), (1, 0, 1));
}

#[test]
fn a_deletion_in_place_of_the_trash_that_is_cancelled_half_way_is_said() {
    let Some(far) = elsewhere("half-gone") else { return };
    let t = Dir::new("half-gone");
    for name in ["a", "b", "c"] {
        far.file(Path::new("big").join(name), "");
    }
    let big = far.path("big");
    // Waits: one for the folder, three to look through it, and then one before each that is deleted.
    for (waits, left, said) in [(3, 3, vec![]), (4, 3, vec![]), (5, 2, vec![(big.clone(), trash::IN_PART.to_string())])] {
        let script = Script { answers: RefCell::new([(Delete, false)].into()), waits: Cell::new(Some(waits)), ..Script::default() };
        let done = run(Op::Trash(vec![big.clone()]), &t.1, &script);
        assert_eq!((done.cancelled, done.deleted, names(&big).len(), done.skipped), (true, 0, left, said), "{waits}");
    }
}

#[test]
fn what_was_done_is_counted() {
    let t = Dir::new("counted");
    let (a, b) = (t.file("d/a", "a"), t.file("b", "b"));
    // A deletion that fails for one of two, and is skipped.
    chmod(&t.path("d"), 0o555);
    let (done, _) = t.asked(Op::Delete(vec![a.clone(), b.clone()]), &[(Skip, false)]);
    assert_eq!((done.did, done.skipped.len(), there(&a), there(&b)), (1, 1, true, false));
    // Permissions: a link has none, and what is gone is skipped.
    symlink("d", t.path("link")).unwrap();
    let (done, _) = t.asked(Op::Chmod(vec![(t.path("link"), 0o777, 0o700), (t.path("gone"), 0o777, 0o700), (t.path("d"), 0o777, 0o755)]), &[(Skip, false)]);
    assert_eq!((done.did, done.skipped.len()), (1, 2));
    // What is deleted in the Trash, and what is no longer there to delete.
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![t.file("c", "c"), t.file("e", "e")])).inverse else { panic!() };
    fs::remove_file(&items[0].info).unwrap();
    let done = t.run(Op::DeleteTrashed(items));
    assert_eq!((done.did, done.skipped.len()), (1, 1));
    // A name with a line break in it is said on one line.
    assert_eq!(Op::Trash(vec!["/a/two\nlines".into()]).title(), "Moving “two lines” to Trash");
    assert_eq!((Op::Trash(vec![]).undone(), Op::Copy(vec![]).undone(), Op::EmptyTrash(vec![]).undone()), ("Nothing was moved to Trash".into(), "Nothing was copied".into(), "The Trash was not emptied".into()));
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
    let [Question::Failed { path, error, .. }] = &asked[..] else { panic!("{asked:?}") };
    // (Asked about the place that is full, by the folder's name.)
    assert!(path == &full.join("four") && error == "“full” can't be written to: no space left on device", "{path:?}: {error}");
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
    // Not compressed: an archive without it would not be the folder.
    let (done, asked) = t.asked(compress(&[t.path("tree")], &t.path("tree.zip")), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("mounted")), "{asked:?}");
    assert!(done.made.is_empty() && !there(&t.path("tree.zip")));
    // On the same file system it goes along with its folder, as the system has it.
    t.run(Op::Move(vec![(t.path("tree"), t.path("renamed"))]));
    assert_eq!(text(&t.path("renamed/sub/point/far")), "far");
    unmount(&t.path("renamed/sub/point"));
    unmount(&other);
}

#[test]
fn a_rename_of_several_stops_at_the_first_failure() {
    let t = Dir::new("rename-stops");
    let files = || {
        for name in ["a", "b", "c", "x"] {
            t.file(name, name);
        }
    };
    let pair = |from: &str, to: &str| (t.path(from), t.path(to));
    // `d` came to be there meanwhile. Nothing is asked (`run` fails the test if it is), and b never meets c, which is still there.
    files();
    t.file("d", "not theirs");
    let done = t.run(Op::Rename(vec![pair("x", "y"), pair("c", "d"), pair("b", "c"), pair("a", "b")]));
    assert_eq!(done.refused.as_deref(), Some("Renaming stopped at “c”: “d” is taken"));
    assert_eq!((done.made, done.cancelled, done.skipped.len(), done.replaced), (vec![t.path("y")], false, 0, 0));
    assert_eq!(["a", "b", "c", "d", "y"].map(|name| text(&t.path(name))), ["a", "b", "c", "not theirs", "x"]);
    // What was renamed so far is one undo, which stops like it.
    assert_eq!(done.inverse, Some(Op::Rename(vec![pair("y", "x")])));
    t.file("x", "new");
    let undone = t.run(done.inverse.unwrap());
    assert_eq!((undone.refused.as_deref(), undone.inverse), (Some("Renaming stopped at “y”: “x” is taken"), None));
    assert_eq!([text(&t.path("x")), text(&t.path("y"))], ["new", "x"]);

    // One that is gone, first of all: nothing is done.
    files();
    let done = t.run(Op::Rename(vec![pair("gone", "z"), pair("a", "gone")]));
    assert!(done.refused.is_some_and(|why| why.starts_with("Renaming stopped at “gone”: ")) && done.inverse.is_none() && there(&t.path("a")));

    // A ring goes through a name that is nobody's at the end; and back.
    fs::remove_file(t.path("d")).unwrap();
    let mut done = t.run(Op::Rename(crate::rename::order(vec![pair("a", "b"), pair("b", "a"), pair("c", "d")])));
    done.made.sort();
    assert_eq!((done.made, done.refused), (["a", "b", "d"].map(|name| t.path(name)).to_vec(), None));
    assert_eq!(["a", "b", "d"].map(|name| text(&t.path(name))), ["b", "a", "c"]);
    let back = done.inverse.unwrap();
    assert_eq!(back.past(), "Renamed 3 items");
    t.run(back);
    assert_eq!(["a", "b", "c"].map(|name| text(&t.path(name))), ["a", "b", "c"]);
    assert_eq!(names(&t.0), ["a", "b", "c", "x", "y"]);
}

#[test]
fn a_ring_that_is_not_finished_is_taken_back() {
    let t = Dir::new("rename-ring");
    let pair = |from: &str, to: &str| (t.path(from), t.path(to));
    // One that is no part of the ring, then a to b, b to c, c to a: by way of "a 2", then c, b, and "a 2" last.
    let forward = crate::rename::order(vec![pair("x", "y"), pair("a", "b"), pair("b", "c"), pair("c", "a")]);
    assert_eq!(forward[1..], [pair("a", "a 2"), pair("c", "a"), pair("b", "c"), pair("a 2", "b")]);
    let files = |all: [(&str, &str); 4]| {
        fs::read_dir(&t.0).unwrap().for_each(|e| drop(fs::remove_file(e.unwrap().path())));
        all.iter().for_each(|(name, text)| drop(t.file(name, text)));
    };
    let before = [("a", "a"), ("b", "b"), ("c", "c"), ("x", "x")];
    let after = [("a", "c"), ("b", "a"), ("c", "b"), ("y", "x")];
    let is = |all: [(&str, &str); 4]| {
        assert_eq!(names(&t.0), all.map(|(name, _)| name));
        all.iter().for_each(|(name, is)| assert_eq!(text(&t.path(name)), *is, "{name}"));
    };
    files(before);
    let undo = t.run(Op::Rename(forward.clone())).inverse.unwrap();
    is(after);
    let Op::Rename(backward) = undo else { panic!("{undo:?}") };

    // Cancelled after so many steps, forward and as the undo, where the ring comes first: only what is whole stays.
    for steps in 0..=5 {
        for (pairs, start, whole) in [(&forward, before, steps == 5), (&backward, after, steps == 5)] {
            files(start);
            let script = Script { waits: Cell::new(Some(steps)), ..Script::default() };
            let done = run(Op::Rename(pairs.clone()), &t.1, &script);
            // Steps that are kept: the ring is of four, the other of one.
            let kept = if whole { 5 } else if start == before { steps.min(1) } else { steps / 4 * 4 };
            assert!(!there(&t.path("a 2")), "{steps}");
            assert_eq!(done.inverse, (kept > 0).then(|| Op::Rename(pairs[..kept].iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect())), "{steps}");
            let items = [0, 1, 3, 3, 3, 4][kept];
            assert_eq!(done.stopped, (!whole).then(|| Stopped { done: items, of: 4, rest: Op::Rename(pairs[kept..].to_vec()), stranded: None }), "{steps}");
            // The rest can be done yet.
            if let Some(stopped) = done.stopped {
                t.run(stopped.rest);
            }
            is(if start == before { after } else { before });
        }
    }

    // It fails at its second step: c is gone. (In the undo: what is at b.)
    let gone: fn(&Progress) -> bool = |p| {
        if p.files == 2 {
            let _ = fs::remove_file(p.current.with_file_name("c"));
        }
        false
    };
    files(before);
    let done = run(Op::Rename(forward.clone()), &t.1, &Script { stop: Some(gone), ..Script::default() });
    assert!(done.refused.unwrap().starts_with("Renaming stopped at “c”: "));
    assert_eq!((names(&t.0), text(&t.path("a")), done.made), (vec!["a".to_string(), "b".into(), "y".into()], "a".into(), vec![t.path("y")]));
    assert_eq!(done.stopped.map(|stopped| (stopped.done, stopped.of, stopped.stranded)), Some((1, 4, None)));
    let gone: fn(&Progress) -> bool = |p| {
        if p.files == 1 {
            let _ = fs::remove_file(p.current.with_file_name("c"));
        }
        false
    };
    files(after);
    let done = run(Op::Rename(backward.clone()), &t.1, &Script { stop: Some(gone), ..Script::default() });
    assert_eq!((done.stopped.map(|stopped| (stopped.done, stopped.stranded)), done.inverse), (Some((0, None)), None));
    assert_eq!((names(&t.0), text(&t.path("b"))), (vec!["a".to_string(), "b".into(), "y".into()], "a".into()));

    // At its last: another took the name, which is also the first that a step back needs. What stays behind is said, by the name it had.
    for (pairs, start, taken, was) in [(&forward, before, "b", "a"), (&backward, after, "a", "b")] {
        files(start);
        let last = if start == before { 4 } else { 3 };
        let take: [fn(&Progress) -> bool; 2] = [
            |p| {
                if p.files == 4 {
                    let _ = fs::write(p.current.with_file_name("b"), "new");
                }
                false
            },
            |p| {
                if p.files == 3 {
                    let _ = fs::write(p.current.with_file_name("a"), "new");
                }
                false
            },
        ];
        let done = run(Op::Rename(pairs.clone()), &t.1, &Script { stop: Some(take[4 - last]), ..Script::default() });
        assert_eq!(done.refused, Some(format!("Renaming stopped at “{was}”: “{taken}” is taken")));
        let stopped = done.stopped.unwrap();
        let now = pairs[last - 3].1.clone();
        assert_eq!((stopped.stranded, stopped.of), (Some((t.path(was), now.clone())), 4));
        assert_eq!((text(&now), text(&t.path(taken))), ("a".into(), "new".into()));
        // With that out of the way it can be undone, and gone on with.
        fs::remove_file(t.path(taken)).unwrap();
        t.run(done.inverse.unwrap());
        is(start);
    }

    // The name on one line; and one that only changes its capitals, where both are one file's (as on FAT; here by a hard link).
    t.file("two\nlines", "");
    let done = t.run(Op::Rename(vec![pair("two\nlines", "a")]));
    assert_eq!(done.refused.as_deref(), Some("Renaming stopped at “two lines”: “a” is taken"));
    fs::hard_link(t.path("a"), t.path("A")).unwrap();
    assert!(t.run(Op::Rename(vec![pair("a", "A")])).refused.unwrap().contains("“A” is this same file here"));
}

#[test]
fn a_ring_is_told_from_one_before_it_with_the_same_temporary_name() {
    let t = Dir::new("two-rings");
    let pair = |from: &str, to: &str| (t.path(from), t.path(to));
    let make = || ["a", "b", "c", "d"].map(|name| t.file(name, name));
    let texts = |names: [&str; 4]| names.map(|name| text(&t.path(name)));
    make();
    t.file("taken", "taken");
    // Long names shorten to one and the same: the second ring's is free again once the first is round.
    let done = t.run(Op::Rename(vec![pair("a", "tmp"), pair("b", "a"), pair("tmp", "b"), pair("c", "tmp"), pair("d", "c"), pair("tmp", "taken")]));
    assert_eq!(done.refused.as_deref(), Some("Renaming stopped at “c”: “taken” is taken"));
    assert_eq!((texts(["a", "b", "c", "d"]), there(&t.path("tmp"))), (["b", "a", "c", "d"].map(String::from), false), "the first ring stays");
}

#[test]
fn titles() {
    let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    assert_eq!(Op::Copy(into(&paths(&["/a/x.txt", "/a/y", "/a/z"]), "/b".as_ref())).title(), "Copying 3 items");
    assert_eq!(Op::Move(into(&paths(&["/a/x.txt"]), "/b".as_ref())).title(), "Moving “x.txt”");
    assert_eq!(Op::Move(vec![("/a/x.txt".into(), "/a/y.txt".into())]).title(), "Renaming “x.txt”");
    assert_eq!(Op::Trash(paths(&["/a/x.txt"])).title(), "Moving “x.txt” to Trash");
    assert_eq!(Op::Delete(paths(&["/a/x", "/a/y"])).title(), "Deleting 2 items");
    assert_eq!(Op::NewFolder("/a/New folder".into()).title(), "Making “New folder”");
    assert_eq!(Op::Compress { sources: paths(&["/a/x", "/a/y"]), archive: "/a/z.zip".into() }.title(), "Compressing 2 items");
    assert_eq!(Op::Extract { archive: "/a/z.zip".into(), into: "/a".into(), own_folder: true }.title(), "Extracting “z.zip”");
    assert_eq!(Op::Chmod(vec![("/a/x".into(), 0o777, 0o644)]).title(), "Changing the permissions of “x”");
    // And what is said of each once it is done.
    assert_eq!(Op::Move(vec![("/a/x".into(), "/a/y".into())]).past(), "Renamed “x” to “y”");
    assert_eq!(Op::Trash(paths(&["/a/x", "/a/y"])).past(), "Moved 2 items to Trash");
    // An item that goes through a temporary name is one.
    let ring = Op::Rename([("/a/x", "/a/x 2"), ("/a/y", "/a/x"), ("/a/x 2", "/a/y")].map(|(from, to)| (from.into(), to.into())).to_vec());
    assert_eq!((ring.title(), ring.past()), ("Renaming 2 items".into(), "Renamed 2 items".into()));
    assert_eq!(Op::EmptyTrash(vec![]).past(), "Emptied Trash");
    // By the name it had: in the Trash it can have another.
    let item = trash::Item { info: "/t/info/a 2.trashinfo".into(), file: "/t/files/a 2".into(), original: "/x/a".into(), deleted: None, record: None };
    assert_eq!(Op::DeleteTrashed(vec![item]).title(), "Deleting “a”");
    assert_eq!(into(&paths(&["/a/x", "/"]), "/b".as_ref()), [("/a/x".into(), "/b/x".into())]);
}

/// Waits until `met`, woken by the job.
fn until(woken: &Receiver<()>, mut met: impl FnMut() -> bool) {
    // Looked at now and then as well: of two things said within a quarter of a second the window is woken for the first.
    let begun = std::time::Instant::now();
    while !met() {
        assert!(begun.elapsed() < Duration::from_secs(20), "the job did not get there");
        let _ = woken.recv_timeout(Duration::from_millis(20));
    }
}

fn started(t: &Dir, op: Op) -> (Job, Receiver<()>) {
    let (wake, woken) = channel();
    let env = Env { trash: trash::Roots { home: t.1.trash.home.clone(), mountinfo: String::new() } };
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
    assert_eq!(job.title, "Copying “a”");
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
    let (one, two) = (started(&t, Op::EmptyTrash(vec![])).0, started(&t, Op::EmptyTrash(vec![])).0);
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

/// Whether `bsdtar` is not here, having said so.
fn no_bsdtar() -> bool {
    let missing = std::process::Command::new("bsdtar").arg("--version").output().is_err();
    if missing {
        eprintln!("skipped: bsdtar is not installed");
    }
    missing
}

fn compress(sources: &[PathBuf], archive: &Path) -> Op {
    Op::Compress { sources: sources.into(), archive: archive.into() }
}

fn extract(archive: &Path, into: &Path, own_folder: bool) -> Op {
    Op::Extract { archive: archive.into(), into: into.into(), own_folder }
}

/// Makes an archive with `bsdtar` itself.
fn bsdtar(dir: &Path, args: &[&str]) {
    assert!(std::process::Command::new("bsdtar").current_dir(dir).args(args).status().unwrap().success());
}

#[test]
fn compress_then_extract_round_trips() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("archive");
    let src = t.folder("src");
    t.folder("src/d/empty");
    chmod(&t.file("src/d/run", "alpha"), 0o750);
    symlink("run", src.join("d/link")).unwrap();
    symlink("gone", src.join("d/broken")).unwrap();
    for name in [&b"-C"[..], b"@at", b"\xff\n%", "é".as_bytes(), &[b'x'; 255]] {
        t.file(Path::new("src").join(OsStr::from_bytes(name)), "odd");
    }
    // Whole seconds, which are all that a zip holds.
    let old = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for path in tree(&src).keys().map(|path| src.join(path)).filter(|path| !path.is_symlink()) {
        fs::File::open(path).unwrap().set_modified(old).unwrap();
    }
    let sources: Vec<PathBuf> = fs::read_dir(&src).unwrap().map(|e| e.unwrap().path()).collect();
    for ext in ["zip", "tar.gz", "tar.zst"] {
        let archive = t.path(format!("all.{ext}"));
        let script = Script::default();
        let done = run(compress(&sources, &archive), &t.1, &script);
        assert_eq!((done.made, done.inverse, done.skipped), (vec![archive.clone()], Some(Op::Trash(vec![archive.clone()])), vec![]), "{ext}");
        let out = t.folder(format!("out {ext}"));
        let done = t.run(extract(&archive, &out, true));
        assert_eq!((done.made, done.inverse, done.skipped), (vec![out.join("all")], None, vec![]), "{ext}");
        // The folder all came from is not in the archive.
        let without_top = |dir: &Path| tree(dir).into_iter().skip(1).collect::<Vec<_>>();
        assert_eq!(without_top(&out.join("all")), without_top(&src), "{ext}");
        assert_eq!(names(&out), ["all"]);
    }
    assert!(names(&t.0).iter().all(|name| !name.ends_with(".part")));
    // A 7z holds its names as UTF-16, so not the one that is no text.
    let archive = t.path("d.7z");
    assert_eq!(t.run(compress(&[src.join("d"), src.join("é")], &archive)).skipped, []);
    t.run(extract(&archive, &t.folder("out 7z"), true));
    assert_eq!((text(&t.path("out 7z/d/d/run")), text(&t.path("out 7z/d/é"))), ("alpha".into(), "odd".into()));
}

#[test]
fn an_archive_is_what_its_name_says() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("formats");
    let a = t.file("a", "alpha");
    let starts: [(&str, usize, &[u8]); 11] = [
        ("u.zip", 0, b"PK\x03\x04"),
        ("u 2.ZIP", 0, b"PK\x03\x04"),
        ("u.7Z", 0, b"7z\xbc\xaf"),
        ("u.tar", 257, b"ustar"),
        ("u.tar.gz", 0, b"\x1f\x8b"),
        ("u 2.TAR.GZ", 0, b"\x1f\x8b"),
        ("u.Tgz", 0, b"\x1f\x8b"),
        ("u.tar.zst", 0, b"\x28\xb5\x2f\xfd"),
        ("u.tar.XZ", 0, b"\xfd7zXZ"),
        ("u.tar.bz2", 0, b"BZh"),
        ("u 2.tar.ZST", 0, b"\x28\xb5\x2f\xfd"),
    ];
    for (name, at, start) in starts {
        let archive = t.path(name);
        assert_eq!(t.run(compress(std::slice::from_ref(&a), &archive)).made, std::slice::from_ref(&archive));
        assert!(fs::read(&archive).unwrap()[at..].starts_with(start), "{name}");
    }
    let before = names(&t.0);
    for name in ["u.txt", "u", "u.gz", ".zip"] {
        let done = t.run(compress(std::slice::from_ref(&a), &t.path(name)));
        assert!(done.made.is_empty() && done.refused.is_some_and(|why| why.contains(".tar.zst")), "{name}");
    }
    assert_eq!(names(&t.0), before);
}

#[test]
fn compress_takes_no_name_and_leaves_nothing_out_unsaid() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("compress");
    let (a, b, zip) = (t.file("src/a", "a"), t.file("other/b", "b"), t.file("src/x.zip", "old"));
    let done = t.run(compress(&[a.clone(), b], &zip));
    assert!(done.refused.is_some());
    // Its name was taken meanwhile.
    let (done, asked) = t.asked(compress(std::slice::from_ref(&a), &zip), &[(KeepBoth, false)]);
    assert!(matches!(&asked[..], [Question::Conflict { to, .. }] if to == &zip));
    assert_eq!((text(&zip), done.made), ("old".into(), vec![t.path("src/x 2.zip")]));
    // One of them cannot be read: not an archive without it.
    let gone = t.path("src/gone");
    let (done, asked) = t.asked(compress(&[a.clone(), gone], &t.path("src/y.zip")), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("gone")), "{asked:?}");
    assert_eq!((done.made.len(), done.inverse, done.skipped.len()), (0, None, 1));
    // What a format has no room for is named.
    crate::tests::fifo(&t.path("src/pipe"));
    let done = t.run(compress(&[a, t.path("src/pipe")], &t.path("src/z.zip")));
    assert!(done.made.len() == 1 && matches!(&done.skipped[..], [(_, why)] if why.contains("pipe")), "{done:?}");
    assert_eq!(names(&t.path("src")), ["a", "pipe", "x 2.zip", "x.zip", "z.zip"]);
}

#[test]
fn extract_makes_its_own_folder_unless_one_top_item() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("extract");
    t.file("src/top/a", "new");
    t.file("src/b", "b");
    chmod(&t.path("src/top"), 0o555);
    let src = t.path("src");
    bsdtar(&src, &["-a", "-cf", "../one.tar.gz", "top"]);
    bsdtar(&src, &["-a", "-cf", "../two.zip", "top", "b"]);
    bsdtar(&src, &["-cf", "../dot.tar", "."]);
    let out = t.folder("out");
    // One: it needs no folder, also when nothing may be put into it. What is there stays.
    for name in ["top", "top 2"] {
        assert_eq!(t.run(extract(&t.path("one.tar.gz"), &out, true)).made, [out.join(name)]);
        assert_eq!(text(&out.join(name).join("a")), "new");
    }
    for name in ["two", "two 2"] {
        assert_eq!(t.run(extract(&t.path("two.zip"), &out, true)).made, [out.join(name)]);
        assert_eq!(names(&out.join(name)), ["b", "top"]);
    }
    assert_eq!(t.run(extract(&t.path("dot.tar"), &out, true)).made, [out.join("dot")]);
    assert_eq!(names(&out), ["dot", "top", "top 2", "two", "two 2"]);

    // Straight into the folder: what is in the way is asked about, and what is skipped is not left elsewhere.
    let flat = t.folder("flat");
    t.file("flat/top/a", "old");
    let (done, asked) = t.asked(extract(&t.path("two.zip"), &flat, false), &[(Replace, false), (Skip, false)]);
    assert_eq!((asked.len(), done.made), (2, vec![flat.join("b"), flat.join("top")]));
    assert_eq!((text(&flat.join("top/a")), names(&flat)), ("old".into(), vec!["b".to_string(), "top".into()]));
}

#[test]
fn an_extract_never_leaves_its_destination() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("escape");
    let (evil, outside) = (t.file("src/evil", "evil"), t.folder("outside"));
    let src = t.path("src");
    let out = t.folder("a/b/out");
    // By `..`: refused, and nothing of such an archive is kept.
    bsdtar(&src, &["-P", "-cf", "../up.tar", "-s", "|^evil$|../../evil|", "evil"]);
    // By a link that comes first in it.
    symlink(&outside, src.join("s")).unwrap();
    t.file("src2/s/evil", "evil");
    bsdtar(&src, &["-cf", "../link.tar", "s", "-C", "../src2", "s/evil"]);
    for archive in ["up.tar", "link.tar"] {
        let (done, asked) = t.asked(extract(&t.path(archive), &out, true), &[(Skip, false)]);
        assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("'..'") || error.contains("symlink")), "{asked:?}");
        assert_eq!((done.made.len(), done.skipped.len()), (0, 1));
    }
    // An absolute name goes below the folder.
    bsdtar(&src, &["-P", "-cf", "../root.tar", evil.to_str().unwrap()]);
    fs::remove_file(&evil).unwrap();
    assert_eq!(t.run(extract(&t.path("root.tar"), &out, true)).made.len(), 1);
    assert!(!there(&evil) && there(&out.join(evil.strip_prefix("/").unwrap())));
    assert_eq!((names(&t.path("a")), names(&t.path("a/b")), names(&outside), names(&out).len()), (vec!["b".to_string()], vec!["out".to_string()], vec![], 1));
}

#[test]
fn what_cannot_be_extracted_leaves_nothing() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("broken");
    let noise: String = (0..200_000_u32).map(|i| char::from(b' ' + (i.wrapping_mul(2_654_435_761) >> 25) as u8 % 90)).collect();
    t.file("src/top/noise", &noise);
    chmod(&t.path("src/top"), 0o555);
    bsdtar(&t.path("src"), &["-a", "-cf", "../whole.tar.gz", "top"]);
    let whole = fs::read(t.path("whole.tar.gz")).unwrap();
    fs::write(t.path("cut.tar.gz"), &whole[..whole.len() / 2]).unwrap();
    let text = t.file("text.zip", "no archive");
    let out = t.folder("out");
    for (archive, why) in [(t.path("cut.tar.gz"), "runcated"), (text, "Unrecognized archive format")] {
        let (done, asked) = t.asked(extract(&archive, &out, true), &[(Retry, false), (Skip, false)]);
        assert!(asked.len() == 2 && matches!(&asked[0], Question::Failed { path, error, .. } if path == &archive && error.contains(why)), "{asked:?}");
        assert_eq!((done.made.len(), done.skipped.len(), names(&out)), (0, 1, vec![]));
    }
    // One with a password says so instead of asking for it.
    let zip = std::process::Command::new("bsdtar").current_dir(t.path("src")).args(["--format", "zip", "--options", "zip:encryption=zipcrypt", "--passphrase", "x", "-cf", "../locked.zip", "top"]).status();
    assert!(zip.unwrap().success());
    let (_, asked) = t.asked(extract(&t.path("locked.zip"), &out, true), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { error, .. }] if error.contains("password")), "{asked:?}");
    assert_eq!(names(&out), [""; 0]);
}

/// The processes that have this text in an argument.
fn pids(text: &Path) -> Vec<i32> {
    let has = |args: Vec<u8>| args.split(|&b| b == 0).any(|arg| arg.starts_with(text.as_os_str().as_bytes()));
    let with_it = |p: &fs::DirEntry| fs::read(p.path().join("cmdline")).is_ok_and(has);
    fs::read_dir("/proc").unwrap().flatten().filter(with_it).filter_map(|p| p.file_name().to_str()?.parse().ok()).collect()
}

/// How many they are.
fn processes(text: &Path) -> usize {
    pids(text).len()
}

#[test]
fn a_cancelled_extract_kills_the_child_and_says_so() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("extract-cancel");
    // A pipe nobody writes to: an archive that never ends.
    let archive = t.path("slow.tar");
    crate::tests::fifo(&archive);
    let out = t.folder("out");
    for paused in [false, true] {
        let (mut job, woken) = started(&t, extract(&archive, &out, true));
        let begun = std::time::Instant::now();
        while processes(&archive) == 0 {
            assert!(begun.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        job.set_paused(paused);
        std::thread::sleep(Duration::from_millis(60));
        assert!(job.take_done().is_none());
        job.cancel();
        let mut done = None;
        until(&woken, || {
            done = job.take_done();
            done.is_some()
        });
        let done = done.unwrap();
        assert!(done.cancelled && done.made.is_empty() && done.skipped.is_empty() && done.inverse.is_none());
        assert_eq!((processes(&archive), names(&out)), (0, vec![]));
    }
}

#[test]
fn chmod_and_its_inverse() {
    const ALL: u32 = 0o7777;
    let t = Dir::new("chmod");
    let (dir, file) = (t.folder("d"), t.file("d/a", "a"));
    chmod(&dir, 0o755);
    chmod(&file, 0o640);
    symlink("a", dir.join("link")).unwrap();
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o7777;
    // The folder last: nothing in it can be reached after.
    let done = t.run(Op::Chmod(vec![(file.clone(), ALL, 0o4000), (dir.clone(), ALL, 0)]));
    assert_eq!(mode(&dir), 0);
    assert_eq!(done.inverse, Some(Op::Chmod(vec![(dir.clone(), ALL, 0o755), (file.clone(), ALL, 0o640)])));
    let done = t.run(done.inverse.unwrap());
    assert_eq!((mode(&dir), mode(&file), done.inverse), (0o755, 0o640, Some(Op::Chmod(vec![(file.clone(), ALL, 0o4000), (dir.clone(), ALL, 0)]))));
    // Not what a link leads to, nor by a slash after it.
    for link in ["link", "to-d", "to-d/"] {
        let _ = symlink("d", t.path("to-d"));
        let link = if link == "link" { dir.join(link) } else { t.path(link) };
        let done = t.run(Op::Chmod(vec![(link, ALL, 0o777)]));
        assert_eq!((done.skipped.len(), done.inverse), (1, None));
    }
    assert_eq!((mode(&dir), mode(&file)), (0o755, 0o640));
    // One that is gone is asked about, and the rest go on.
    let (done, asked) = t.asked(Op::Chmod(vec![(t.path("gone"), ALL, 0o600), (file.clone(), ALL, 0o600)]), &[(Skip, false)]);
    assert_eq!((asked.len(), mode(&file), done.inverse), (1, 0o600, Some(Op::Chmod(vec![(file, ALL, 0o640)]))));
}

#[test]
fn chmod_changes_only_the_bits_it_is_for() {
    let t = Dir::new("chmod-bits");
    let (one, two) = (t.file("one", ""), t.file("two", ""));
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o7777;
    chmod(&one, 0o4755);
    chmod(&two, 0o600);
    let op = Op::Chmod([&one, &two].map(|path| (path.clone(), 0o022, 0o020)).into());
    // Changed since: what the operation is not for stays so, setuid among it.
    chmod(&one, 0o644);
    chmod(&two, 0o4711);
    let done = t.run(op);
    assert_eq!((mode(&one), mode(&two)), (0o664, 0o4731));
    assert_eq!(done.inverse, Some(Op::Chmod(vec![(two.clone(), 0o022, 0o000), (one.clone(), 0o022, 0o000)])));
    // And so does what is changed before it is undone.
    chmod(&one, 0o2775);
    let done = t.run(done.inverse.unwrap());
    assert_eq!((mode(&one), mode(&two)), (0o2755, 0o4711));
    t.run(done.inverse.unwrap());
    assert_eq!((mode(&one), mode(&two)), (0o2775, 0o4731));
}

#[test]
fn what_a_job_put_there_itself_it_does_not_replace() {
    // Two of one name from two folders, as a search lists them, onto an old one.
    let t = Dir::new("own");
    let (one, two, old) = (t.file("one/a.txt", "ONE"), t.file("two/a.txt", "TWO"), t.file("dest/a.txt", "OLD"));
    let (dest, second) = (t.path("dest"), t.path("dest/a 2.txt"));
    // "Replace, for all the rest" was said of the old file, not of the one that then took its place.
    let (done, asked) = t.asked(Op::Move(into(&[one.clone(), two.clone()], &dest)), &[(Replace, true)]);
    assert_eq!(asked, [conflict(&one, &old, false)]);
    assert_eq!((text(&old), text(&second), done.replaced, done.kept), ("ONE".into(), "TWO".into(), 1, 1));
    // Undone, what took nobody's place goes back to where it was; the one that replaced is not in it.
    assert_eq!((&done.made, &done.inverse), (&vec![old.clone(), second.clone()], &Some(Op::Move(vec![(second.clone(), two.clone())]))));
    t.run(done.inverse.unwrap());
    assert_eq!((text(&two), text(&old), there(&one), there(&second)), ("TWO".into(), "ONE".into(), false, false));

    // With nothing there before, nothing is asked, and each goes back to its own place.
    let one = t.file("one/a.txt", "ONE");
    let dest = t.folder("empty");
    let done = t.run(Op::Move(into(&[one.clone(), two.clone()], &dest)));
    assert_eq!((text(&dest.join("a.txt")), text(&dest.join("a 2.txt")), done.replaced, done.kept, done.skipped.len()), ("ONE".into(), "TWO".into(), 0, 1, 0));
    t.run(done.inverse.unwrap());
    assert_eq!((text(&one), text(&two), names(&dest).len()), ("ONE".into(), "TWO".into(), 0));
    // Copied and linked the same.
    for (op, name) in [(Op::Copy as fn(_) -> _, "copies"), (Op::Link, "links")] {
        let dest = t.folder(name);
        let done = t.run(op(into(&[one.clone(), two.clone()], &dest)));
        assert_eq!((text(&dest.join("a.txt")), text(&dest.join("a 2.txt")), done.kept), ("ONE".into(), "TWO".into(), 1), "{name}");
        assert_eq!(done.inverse, Some(Op::Trash(vec![dest.join("a.txt"), dest.join("a 2.txt")])), "{name}");
    }
}

#[test]
fn what_a_job_put_there_itself_it_does_not_merge_into() {
    let t = Dir::new("own-merge");
    let folders = [t.folder("one/d"), t.folder("two/d")];
    t.file("one/d/x", "ONE");
    t.file("two/d/x", "TWO");
    // A folder that it made is not the second one's to go into.
    let dest = t.folder("dest");
    let done = t.run(Op::Copy(into(&folders, &dest)));
    assert_eq!((text(&dest.join("d/x")), text(&dest.join("d 2/x")), names(&dest.join("d")), done.kept), ("ONE".into(), "TWO".into(), vec!["x".to_string()], 1));
    // One that was there is, if the user says so: then what the first put into it is not the second's to replace.
    t.file("old/d/x", "OLD");
    let (done, asked) = t.asked(Op::Copy(into(&folders, &t.path("old"))), &[(Replace, true), (Replace, true)]);
    assert_eq!(asked, [conflict(&folders[0], &t.path("old/d"), true), conflict(&folders[0].join("x"), &t.path("old/d/x"), false)]);
    assert_eq!((text(&t.path("old/d/x")), text(&t.path("old/d/x 2")), done.replaced, done.kept), ("ONE".into(), "TWO".into(), 1, 1));
    assert_eq!(done.inverse, Some(Op::Trash(vec![t.path("old/d/x 2")])));
}

#[test]
fn two_trashed_versions_of_one_file_are_both_restored() {
    let t = Dir::new("own-restore");
    for version in ["first", "second"] {
        t.run(Op::Trash(vec![t.file("w/a.txt", version)]));
    }
    let mut items = trash::list(&t.1.trash);
    items.sort_by(|a, b| a.file.cmp(&b.file));
    let done = t.run(Op::Restore(items));
    assert_eq!((text(&t.path("w/a 2.txt")), text(&t.path("w/a.txt")), done.kept, done.replaced), ("first".into(), "second".into(), 1, 0));
    assert_eq!((trash::list(&t.1.trash), done.inverse), (vec![], Some(Op::Trash(vec![t.path("w/a.txt"), t.path("w/a 2.txt")]))));
}

#[test]
fn a_folder_this_job_made_is_not_gone_into_as_something_to_copy() {
    // The folder that `a` was copied to turns up in `z`, which is still to be copied. (No mount is needed to see the rule.)
    let t = Dir::new("own-made");
    t.file("src/a/f", "f");
    t.folder("src/z");
    t.folder("dst");
    let swap: fn(&Progress) -> bool = |p| {
        // `f` and `a` are done, `z` is next.
        if p.current.ends_with("src/a/f") && p.files == 2 {
            let top = p.current.ancestors().nth(3).unwrap();
            let _ = fs::rename(top.join("dst/src/a"), top.join("src/z/a"));
        }
        false
    };
    let done = run(Op::Copy(vec![(t.path("src"), t.path("dst/src"))]), &t.1, &Script { stop: Some(swap), ..Script::default() });
    assert_eq!(done.skipped, [(t.path("src/z/a"), "it is a folder that this operation made itself, by another path".to_string())]);
    assert_eq!((names(&t.path("dst/src")), names(&t.path("dst/src/z")).len()), (vec!["z".to_string()], 0));
}

#[test]
fn a_folder_copied_into_itself_by_way_of_a_mount_comes_to_an_end() {
    use trash::tests::{bind, namespace, unmount};
    if !namespace("ops::tests::a_folder_copied_into_itself_by_way_of_a_mount_comes_to_an_end") {
        return;
    }
    for moved in [false, true] {
        let t = Dir::new("own-bind");
        t.file("A/f", "f");
        // `b` is `A/sub` once more: `b/A` is in `A`, which no path says.
        bind(&t.folder("A/sub"), &t.folder("b"));
        let pairs = vec![(t.path("A"), t.path("b/A"))];
        let done = t.run(if moved { Op::Move(pairs) } else { Op::Copy(pairs) });
        // It has what the folder had; itself, met again in `sub`, it leaves out, and says so.
        assert_eq!((names(&t.path("A/sub/A")), names(&t.path("A/sub/A/sub")).len(), text(&t.path("A/sub/A/f"))), (vec!["f".to_string(), "sub".into()], 0, "f".into()), "{moved}");
        assert_eq!(done.skipped.iter().map(|(path, _)| path).collect::<Vec<_>>(), [&t.path("A/sub/A")], "{moved}");
        // Moved, the folder stays with what could not go: the place it went to.
        assert_eq!((there(&t.path("A/f")), names(&t.path("A/sub"))), (!moved, vec!["A".to_string()]), "{moved}");
        unmount(&t.path("b"));
    }
}

/// As FAT and exFAT have their names: a tmpfs mounted in the test's folder, a folder in it, and whether that folder
/// takes a name in any capitals. None, having said so: nothing can be mounted so. Only in `namespace`.
fn folding(t: &Dir) -> Option<(PathBuf, PathBuf, bool)> {
    let point = t.folder("point");
    let at = CString::new(point.as_os_str().as_bytes()).unwrap();
    // SAFETY: C strings that outlive the call.
    if unsafe { libc::mount(c"tmpfs".as_ptr(), at.as_ptr(), c"tmpfs".as_ptr(), 0, c"casefold".as_ptr().cast()) } != 0 {
        eprintln!("skipped: no tmpfs that folds capitals here");
        return None;
    }
    let folded = point.join("folded");
    fs::create_dir(&folded).unwrap();
    const FS_CASEFOLD_FL: libc::c_long = 0x4000_0000;
    // SAFETY: an open folder, and the flags the call reads.
    unsafe { libc::ioctl(std::os::fd::AsRawFd::as_raw_fd(&fs::File::open(&folded).unwrap()), libc::FS_IOC_SETFLAGS, &FS_CASEFOLD_FL) };
    fs::write(folded.join("Probe"), "").unwrap();
    let folds = there(&folded.join("probe"));
    fs::remove_file(folded.join("Probe")).unwrap();
    Some((point, folded, folds))
}

#[test]
fn two_names_that_differ_in_their_capitals_are_both_kept_where_they_are_one_name() {
    use trash::tests::{namespace, unmount};
    if !namespace("ops::tests::two_names_that_differ_in_their_capitals_are_both_kept_where_they_are_one_name") {
        return;
    }
    let t = Dir::new("own-capitals");
    let (upper, lower) = (t.file("src/README", "UPPER"), t.file("src/readme", "lower"));
    let Some((point, folded, folds)) = folding(&t) else { return };
    if folds {
        // Nothing is asked: the second finds the first in its way, which this same job put there.
        let done = t.run(Op::Move(into(&[upper.clone(), lower.clone()], &folded)));
        assert_eq!((names(&folded), text(&folded.join("README")), text(&folded.join("readme 2")), done.kept), (vec!["README".to_string(), "readme 2".into()], "UPPER".into(), "lower".into(), 1));
        t.run(done.inverse.unwrap());
        assert_eq!((text(&upper), text(&lower), names(&folded).len()), ("UPPER".into(), "lower".into(), 0));
    } else {
        eprintln!("skipped: no folder that folds capitals here");
    }
    // Where they are two names, they are two files and nothing gets another name.
    let done = t.run(Op::Copy(into(&[upper, lower], &t.folder("plain"))));
    assert_eq!((names(&t.path("plain")), done.kept), (vec!["README".to_string(), "readme".into()], 0));
    unmount(&point);
}

#[test]
fn an_undo_takes_nobody_else_s_file_of_the_same_name_out_of_the_trash() {
    let t = Dir::new("record-undo");
    let mine = t.file("x/notes.txt", "MINE");
    let undo = t.run(Op::Trash(vec![mine.clone()])).inverse.unwrap();
    t.run(Op::EmptyTrash(trash::everything(&t.1.trash)));
    // Another program throws one of the same name away, which gets the same name in the Trash.
    let theirs = trash::put(&t.file("y/notes.txt", "OTHER"), &t.1.trash, SystemTime::now()).unwrap();
    let done = t.run(undo);
    assert_eq!(done.skipped, [(mine.clone(), trash::GONE.to_string())]);
    assert_eq!((there(&mine), text(&theirs.file), trash::list(&t.1.trash), done.made.len(), done.inverse), (false, "OTHER".into(), vec![theirs], 0, None));
}

#[test]
fn what_is_done_to_a_trashed_item_is_done_to_the_one_that_was_looked_at() {
    let t = Dir::new("record-delete");
    let mine = t.file("x/notes.txt", "MINE");
    t.run(Op::Trash(vec![mine.clone()]));
    // "Delete “notes.txt” for good?" stands open with this one.
    let listed = trash::list(&t.1.trash);
    // Meanwhile it is restored, and another of its name is thrown away.
    t.run(Op::Restore(listed.clone()));
    let theirs = trash::put(&t.file("y/notes.txt", "OTHER"), &t.1.trash, SystemTime::now()).unwrap();
    assert_eq!(theirs.file, listed[0].file);
    let kept = |t: &Dir| (trash::list(&t.1.trash), text(&theirs.file), text(&mine)) == (vec![theirs.clone()], "OTHER".into(), "MINE".into());
    let done = t.run(Op::DeleteTrashed(listed.clone()));
    assert!(kept(&t));
    assert_eq!(done.skipped, [(mine.clone(), trash::GONE.to_string())]);
    // Emptying leaves what came since, as it says it does; and what is restored is not the other one, nor is it asked about.
    let done = t.run(Op::EmptyTrash(listed.clone()));
    assert!(kept(&t) && done.skipped.is_empty());
    let done = t.run(Op::Restore(listed));
    assert!(kept(&t) && done.made.is_empty());
    assert_eq!(done.skipped, [(mine.clone(), trash::GONE.to_string())]);
}

#[test]
fn a_file_saved_again_while_it_is_moved_to_another_file_system_stays() {
    let Some(far) = elsewhere("saved") else { return };
    let t = Dir::new("saved");
    // As an editor saves: a new file under the old name; or more written to the one there. Once a piece of it is copied.
    let saves: [fn(&Progress) -> bool; 2] = [
        |p| {
            if p.bytes > 0 {
                fs::write(p.current.with_file_name("new"), "saved work").unwrap();
                fs::rename(p.current.with_file_name("new"), &p.current).unwrap();
            }
            false
        },
        |p| {
            if p.bytes > 0 {
                fs::write(&p.current, "saved work").unwrap();
            }
            false
        },
    ];
    for (n, save) in saves.into_iter().enumerate() {
        let (doc, to) = (t.file("doc.txt", "before"), far.path(format!("doc {n}.txt")));
        let done = run(Op::Move(vec![(doc.clone(), to.clone())]), &t.1, &Script { stop: Some(save), ..Script::default() });
        // (Written on while it was read, the copy is neither the one nor the other.)
        assert_eq!((text(&doc), n == 1 || text(&to) == "before"), ("saved work".into(), true), "{n}");
        assert!(matches!(&done.skipped[..], [(path, why)] if *path == doc && why.starts_with("it changed while it was copied")), "{n}: {:?}", done.skipped);
    }
}

/// So many folders `d`, one in the other, in `top`: made by a loop and by way of the open folder, since no path is that long.
fn nest(top: &Path, depth: usize) {
    let mut dir = fs::File::open(top).unwrap();
    for _ in 0..depth {
        let next = format!("/proc/self/fd/{}/d", dir.as_raw_fd());
        fs::create_dir(&next).unwrap();
        dir = fs::File::open(&next).unwrap();
    }
}

/// Takes what is left of such folders away when it goes, by a loop as well: the standard library's way calls itself
/// for each folder in a folder, as does `Dir`'s, which comes after this.
struct Nest(PathBuf);

impl Drop for Nest {
    fn drop(&mut self) {
        let Ok(mut dir) = fs::File::open(&self.0) else { return };
        let mut depth = 0;
        while let Ok(next) = fs::File::open(format!("/proc/self/fd/{}/d", dir.as_raw_fd())) {
            (dir, depth) = (next, depth + 1);
        }
        for _ in 0..depth {
            let up = fs::File::open(format!("/proc/self/fd/{}/..", dir.as_raw_fd())).unwrap();
            fs::remove_dir(format!("/proc/self/fd/{}/d", up.as_raw_fd())).unwrap();
            dir = up;
        }
    }
}

/// Runs it as the window does, on a job's own thread, and answers whatever it asks with Skip.
fn job(t: &Dir, op: Op) -> Done {
    let (mut job, woken) = started(t, op);
    let mut done = None;
    until(&woken, || {
        if job.question().is_some() {
            job.answer(Skip, true);
        }
        done = job.take_done();
        done.is_some()
    });
    done.unwrap()
}

/// Whether so many files may be open at once, having asked for it.
fn may_open(files: u64) -> bool {
    let mut open = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the first call fills in what it is given, and the second reads it.
    unsafe {
        libc::getrlimit(libc::RLIMIT_NOFILE, &mut open);
        open.rlim_cur = open.rlim_cur.max(files.min(open.rlim_max));
        libc::setrlimit(libc::RLIMIT_NOFILE, &open) == 0 && open.rlim_cur >= files
    }
}

#[test]
fn folders_five_thousand_deep_end_no_program() {
    let t = Dir::new("deep");
    let (src, copy) = (Nest(t.folder("s")), Nest(t.path("c")));
    nest(&src.0, 5000);
    let said = |done: &Done| done.skipped.iter().map(|(_, why)| why.clone()).collect::<Vec<_>>();
    // A copy goes by paths, of which the system takes 4096 bytes: so far it gets, and says where it stopped.
    let copied = job(&t, Op::Copy(vec![(src.0.clone(), copy.0.clone())]));
    assert!(matches!(&said(&copied)[..], [why] if why.contains("File name too long")), "{:?}", said(&copied));
    assert_eq!((copied.made, there(&copy.0.join("d/d/d"))), (vec![copy.0.clone()], true));
    // Deleting goes by way of the open folders, one for each on the way down: all of it goes, if so many may be open.
    let room = may_open(6000);
    let deleted = job(&t, Op::Delete(vec![src.0.clone()]));
    if !room {
        eprintln!("so many folders can't be open at once here: only that it ended is checked");
        return;
    }
    assert_eq!((said(&deleted), there(&src.0)), (vec![], false));
    // Deeper than that goes at all, it says so, and nothing of it is gone.
    if may_open(21_000) {
        nest(&t.folder("s"), 20_010);
        let deleted = job(&t, Op::Delete(vec![src.0.clone()]));
        assert!(matches!(&said(&deleted)[..], [why] if why.starts_with("more than 20000 folders")), "{:?}", said(&deleted));
        assert!(there(&src.0.join("d/d/d")));
    }
}

#[test]
fn a_move_to_another_file_system_is_cancelled_while_its_folder_is_looked_through() {
    let Some(far) = elsewhere("walk-cancel") else { return };
    let t = Dir::new("walk-cancel");
    for name in ["a", "b", "c"] {
        t.file(Path::new("d").join(name), name);
    }
    // One wait for the folder itself: cancelled at the first thing in it that is looked at, nothing of it is made.
    let script = Script { waits: Cell::new(Some(1)), ..Script::default() };
    let done = run(Op::Move(vec![(t.path("d"), far.path("d"))]), &t.1, &script);
    assert_eq!((done.cancelled, there(&far.path("d")), names(&t.path("d")).len(), done.skipped.len()), (true, false, 3, 0));
    assert!(script.last.borrow().current.starts_with(t.path("d")) && script.last.borrow().current != t.path("d"), "{:?}", script.last.borrow().current);
}

#[test]
fn a_folder_that_cannot_be_read_does_not_keep_the_rest_from_moving_to_another_file_system() {
    let Some(far) = elsewhere("walk-closed") else { return };
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root reads everything");
        return;
    }
    let t = Dir::new("walk-closed");
    t.file("d/ok", "ok");
    t.file("d/shut/x", "x");
    chmod(&t.path("d/shut"), 0);
    let (done, asked) = t.asked(Op::Move(vec![(t.path("d"), far.path("d"))]), &[(Skip, false)]);
    // Asked about the folder that is closed, by its own name; the rest has gone, and it stays where it was.
    assert!(matches!(&asked[..], [Question::Failed { path, error, .. }] if *path == t.path("d/shut") && error.contains("denied")), "{asked:?}");
    assert_eq!((text(&far.path("d/ok")), names(&t.path("d")), done.skipped.len()), ("ok".into(), vec!["shut".to_string()], 1));
}

#[test]
fn a_copy_of_somebody_else_s_file_runs_as_nobody_else() {
    let own = trash::own_uid();
    // The copy is the user's own, whoever the original belongs to: as that one's program it would run with their rights.
    assert_eq!([copy::mode(0o104755, own + 1, own), copy::mode(0o102750, own + 1, own), copy::mode(0o041777, own + 1, own)], [0o755, 0o750, 0o1777]);
    assert_eq!(copy::mode(0o106755, own, own), 0o6755);
    // The user's own keeps what it had.
    let t = Dir::new("setgid");
    let from = t.file("a", "");
    chmod(&from, 0o2750);
    t.run(Op::Copy(vec![(from, t.path("b"))]));
    assert_eq!(fs::metadata(t.path("b")).unwrap().mode() & 0o7777, 0o2750);
}

#[test]
fn a_move_into_a_folder_that_is_yet_to_be_made_counts_one_thing() {
    let t = Dir::new("count-rename");
    for name in ["a", "b", "c"] {
        t.file(Path::new("d").join(name), name);
    }
    // One rename, whatever is in the folder: nothing in it is counted, which a Cancel would have to wait for.
    let script = Script::default();
    let done = run(Op::Move(vec![(t.path("d"), t.path("new/deeper/d"))]), &t.1, &script);
    assert_eq!((done.made, script.last.borrow().files_total, script.last.borrow().bytes_total), (vec![t.path("new/deeper/d")], Some(1), Some(0)));
}

/// Remembers where the job said it was when it asked.
#[derive(Default)]
struct Where(RefCell<PathBuf>, RefCell<Vec<(PathBuf, Question)>>);

impl Control for Where {
    fn progress(&self, p: &Progress) {
        *self.0.borrow_mut() = p.current.clone();
    }

    fn ask(&self, q: Question) -> (Answer, bool) {
        self.1.borrow_mut().push((self.0.borrow().clone(), q));
        (Skip, false)
    }

    fn wait_if_paused(&self) -> bool {
        true
    }
}

#[test]
fn where_a_job_is_is_said_before_anything_is_done_there() {
    let t = Dir::new("where");
    let sources = [t.file("src/a", "a"), t.file("src/b", "b")];
    t.file("dst/b", "old");
    // (What a job that fails on an error of the program's own is said to have stopped at.)
    let at = Where::default();
    run(Op::Copy(into(&sources, &t.path("dst"))), &t.1, &at);
    assert_eq!(at.1.into_inner(), [(sources[1].clone(), conflict(&sources[1], &t.path("dst/b"), false))]);
}

#[test]
fn what_lies_in_something_that_goes_too_goes_with_it() {
    // As a search lists them: a folder, and something in it.
    for (n, op) in [Op::Trash as fn(Vec<PathBuf>) -> Op, Op::Delete, |paths| Op::Move(into(&paths, &paths[0].with_file_name("to")))].into_iter().enumerate() {
        let t = Dir::new(&format!("nested-{n}"));
        let (x, inner, other) = (t.folder("from/x"), t.file("from/x/deep/old", "old"), t.file("from/y", "y"));
        t.folder("from/to");
        let done = t.run(op(vec![x.clone(), inner.clone(), other.clone(), x.join("deep")]));
        assert!(done.skipped.is_empty() && !there(&x) && !there(&other), "{n}: {done:?}");
        // Undone, all of it is back where it was.
        if let Some(back) = done.inverse {
            t.run(back);
            assert_eq!((text(&inner), text(&other)), ("old".into(), "y".into()), "{n}");
        }
    }
}

#[test]
fn a_child_does_not_outlive_the_thread_that_runs_it() {
    // Stopped, as it is while the job is asked whether to go on, and then left by its thread: as when the program is killed.
    let mark = format!("600.{}", std::process::id());
    let argv = ["sleep".into(), mark.clone().into()];
    let left = std::thread::spawn(move || child::run(&argv, child::TEXT, &mut |_| panic!("the thread ends here"))).join();
    assert!(left.is_err());
    let begun = std::time::Instant::now();
    while processes(mark.as_ref()) > 0 && begun.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let stays = pids(mark.as_ref());
    // SAFETY: only sends a signal, to the test's own child.
    stays.iter().for_each(|&pid| _ = unsafe { libc::kill(pid, libc::SIGKILL) });
    assert!(stays.is_empty(), "{stays:?}");
}

#[test]
fn what_a_job_has_before_it_is_counted_to_the_largest_number_and_no_further() {
    let t = Dir::new("huge");
    let src = t.folder("src");
    // Three files that take no room and are nearly 8 EiB each, where the file system has files that large.
    if !(0..3).all(|n| fs::File::create(src.join(n.to_string())).and_then(|file| file.set_len((1 << 63) - (1 << 20))).is_ok()) {
        eprintln!("skipped: no files of 8 EiB here");
        return;
    }
    assert_eq!(copy::count(&[(src, true)], &std::sync::atomic::AtomicBool::new(false)), Some((4, u64::MAX)));
}

#[test]
fn what_lies_in_something_that_stays_where_it_is_still_goes() {
    // `A` and `A/x` are cut and pasted where `A` is: the folder goes nowhere, and takes nothing along.
    let t = Dir::new("nested-stays");
    let (a, x) = (t.folder("p/A"), t.file("p/A/x", "x"));
    let done = t.run(Op::Move(into(&[a.clone(), x.clone()], &t.path("p"))));
    assert_eq!((text(&t.path("p/x")), there(&x), there(&a), done.made), ("x".into(), false, true, vec![t.path("p/x")]));
}

#[test]
fn what_a_job_put_there_is_its_own_whatever_file_is_there_by_now() {
    // The first is at its place, and another program saves over it (a new file under the name) before the second comes.
    let t = Dir::new("own-saved");
    let (one, two, old) = (t.file("one/a.txt", "ONE"), t.file("two/a.txt", "TWO"), t.file("dest/a.txt", "OLD"));
    let save: fn(&Progress) -> bool = |p| {
        if p.files == 1 && p.current.ends_with("one/a.txt") {
            let dest = p.current.ancestors().nth(2).unwrap().join("dest");
            fs::write(dest.join("new"), "SAVED").unwrap();
            fs::rename(dest.join("new"), dest.join("a.txt")).unwrap();
        }
        false
    };
    let script = Script { answers: RefCell::new([(Replace, true)].into()), stop: Some(save), ..Script::default() };
    let done = run(Op::Move(into(&[one, two], &t.path("dest"))), &t.1, &script);
    // "Replace, for all the rest" was about the old file: what was saved since is not the second one's to replace.
    assert_eq!((text(&old), text(&t.path("dest/a 2.txt")), done.replaced, done.kept), ("SAVED".into(), "TWO".into(), 1, 1));
}

#[test]
fn a_trashed_item_is_known_again_when_its_record_is_another_file_with_the_same_text() {
    // As after a stick is taken out and put back, where FAT numbers its files anew: the record says the same, and was
    // written at the same time.
    let t = Dir::new("record-inode");
    let mine = t.file("x/notes.txt", "MINE");
    let renumber = |info: &Path| {
        let (was, written) = (fs::metadata(info).unwrap().ino(), fs::metadata(info).unwrap().modified().unwrap());
        fs::copy(info, t.path("aside")).unwrap();
        fs::remove_file(info).unwrap();
        fs::rename(t.path("aside"), info).unwrap();
        fs::File::options().write(true).open(info).unwrap().set_modified(written).unwrap();
        assert_ne!(fs::metadata(info).unwrap().ino(), was);
    };
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![mine.clone()])).inverse else { panic!() };
    renumber(&items[0].info);
    let done = t.run(Op::Restore(items));
    assert_eq!((text(&mine), done.skipped.len(), trash::list(&t.1.trash).len()), ("MINE".into(), 0, 0));
    // Nor does Empty Trash pass it over, and say that it is done.
    t.run(Op::Trash(vec![mine]));
    let listed = trash::everything(&t.1.trash);
    renumber(&listed[0].info);
    t.run(Op::EmptyTrash(listed));
    assert_eq!((trash::everything(&t.1.trash).len(), names(&t.1.trash.home.join("files")).len()), (0, 0));
}

/// Answers every question with one answer, having done something before the first: what another program does meanwhile.
struct Meanwhile<F: Fn()>(F, Answer, RefCell<Vec<Question>>);

impl<F: Fn()> Control for Meanwhile<F> {
    fn progress(&self, _: &Progress) {}

    fn ask(&self, q: Question) -> (Answer, bool) {
        if self.2.borrow().is_empty() {
            (self.0)();
        }
        self.2.borrow_mut().push(q);
        (self.1, false)
    }

    fn wait_if_paused(&self) -> bool {
        true
    }
}

#[test]
fn what_cannot_be_written_to_is_asked_about_by_its_own_name() {
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root writes everywhere");
        return;
    }
    let t = Dir::new("failed-there");
    let (a, sub, link, backup) = (t.file("a.txt", "a"), t.folder("sub"), t.path("link"), t.folder("backup"));
    symlink("a.txt", &link).unwrap();
    chmod(&backup, 0o555);
    // A file, a folder and a link, copied, and a file moved within one file system: the question is about the place, with
    // the folder's name in a sentence of its own, and what is left out is the thing.
    let why = "“backup” can't be written to: permission denied";
    for (op, from) in [(Op::Copy(into(std::slice::from_ref(&a), &backup)), &a), (Op::Copy(into(std::slice::from_ref(&sub), &backup)), &sub), (Op::Copy(into(std::slice::from_ref(&link), &backup)), &link), (Op::Move(into(std::slice::from_ref(&a), &backup)), &a)] {
        let (done, asked) = t.asked(op, &[(Skip, false)]);
        let to = backup.join(from.file_name().unwrap());
        assert!(matches!(&asked[..], [Question::Failed { path, error, .. }] if *path == to && error == why), "{from:?}: {asked:?}");
        assert_eq!((done.skipped, there(from)), (vec![(from.clone(), why.to_string())], true), "{from:?}");
    }
    // What cannot be read is still asked about itself, as the system says it.
    chmod(&backup, 0o755);
    chmod(&a, 0);
    let (_, asked) = t.asked(Op::Copy(into(std::slice::from_ref(&a), &backup)), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { path, error, .. }] if *path == a && error == "Permission denied (os error 13)"), "{asked:?}");
    // A move out of a folder that nothing can be taken from: that is not the place it goes to.
    chmod(&a, 0o644);
    let held = t.file("held/b", "b");
    chmod(&t.path("held"), 0o555);
    let (_, asked) = t.asked(Op::Move(into(std::slice::from_ref(&held), &backup)), &[(Skip, false)]);
    assert!(matches!(&asked[..], [Question::Failed { path, error, .. }] if *path == held && error == "Permission denied (os error 13)"), "{asked:?}");
    // And a disk that is full is the place's, though the system says it of the file.
    let full = fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
    let failed = copy::fill(&fs::File::open(&a).unwrap(), &full, 1, &mut |_| true).unwrap_err();
    assert!(copy::is_there(&failed) && failed.kind() == std::io::ErrorKind::StorageFull, "{failed:?}");
    // A name that is taken is not: that is asked about as ever.
    assert!(!copy::is_there(&copy::link("x".as_ref(), &a, false).unwrap_err()));
}

/// Does something once, at the so-manieth wait at which the job says it is at a thing called `a`; answers Replace.
struct AtA<F: Fn()>(F, Cell<usize>, RefCell<Progress>);

impl<F: Fn()> Control for AtA<F> {
    fn progress(&self, p: &Progress) {
        *self.2.borrow_mut() = p.clone();
    }

    fn ask(&self, _: Question) -> (Answer, bool) {
        (Replace, false)
    }

    fn wait_if_paused(&self) -> bool {
        if self.2.borrow().current.file_name() == Some("a".as_ref()) {
            if self.1.get() == 1 {
                (self.0)();
            }
            self.1.set(self.1.get().saturating_sub(1));
        }
        true
    }
}

#[test]
fn a_trashed_folder_that_becomes_another_while_it_is_looked_through_or_emptied_is_not_taken_for_it() {
    // Restored to another file system, a folder is looked through, copied thing by thing and then removed: each can wait.
    // At the look through it, at the first thing in it once its copy is begun, and the same where it is merged into one.
    for (tag, wait, merged) in [("looked", 1, false), ("begun", 2, false), ("merged", 1, true)] {
        let Some(far) = elsewhere(&format!("record-folder-{tag}")) else { return };
        let t = Dir::new(&format!("record-folder-{tag}"));
        t.file("x/tree/a", "MINE");
        let Some(Op::Restore(mut items)) = t.run(Op::Trash(vec![t.path("x/tree")])).inverse else { panic!() };
        items[0].original = if merged { far.folder("was/tree") } else { far.path("was/tree") };
        // Meanwhile another program restores the folder elsewhere and throws an empty one of its name away.
        let theirs = RefCell::new(None);
        let swap = || {
            fs::rename(&items[0].file, t.path("elsewhere")).unwrap();
            fs::remove_file(&items[0].info).unwrap();
            *theirs.borrow_mut() = Some(trash::put(&t.folder("y/tree"), &t.1.trash, SystemTime::now()).unwrap());
        };
        let done = run(Op::Restore(items.clone()), &t.1, &AtA(swap, Cell::new(wait), RefCell::default()));
        let theirs = theirs.borrow_mut().take().unwrap_or_else(|| panic!("{tag}: it never waited there"));
        // The other's folder is in the Trash as it was, with its record, and nothing of the user's is lost.
        assert_eq!((&theirs.file, there(&theirs.file), trash::list(&t.1.trash)), (&items[0].file, true, vec![theirs.clone()]), "{tag}");
        assert_eq!(text(&t.path("elsewhere/a")), "MINE", "{tag}");
        // (Merged, the wait is in the copy of `a`, which is then whole in both places: that its original is gone is said.)
        assert!(done.skipped.iter().any(|(_, why)| merged || why == trash::GONE), "{tag}: {:?}", done.skipped);
        // Found out at the look through it, nothing was made where it would have gone.
        if tag == "looked" {
            assert_eq!((there(&far.path("was")), done.made.len(), done.skipped.len()), (false, 0, 1));
        }
    }
}

#[test]
fn a_trashed_item_that_becomes_another_while_a_question_stands_open_is_not_taken_for_it() {
    for answer in [KeepBoth, Replace] {
        let t = Dir::new(&format!("record-asked-{answer:?}"));
        let mine = t.file("x/notes.txt", "OLD MINE");
        let Some(Op::Restore(items)) = t.run(Op::Trash(vec![mine.clone()])).inverse else { panic!() };
        t.file("x/notes.txt", "NEW MINE");
        // "The name is taken" stands open; another program restores the item elsewhere and throws another of its name away.
        let theirs = RefCell::new(None);
        let swap = || {
            fs::rename(&items[0].file, t.path("elsewhere")).unwrap();
            fs::remove_file(&items[0].info).unwrap();
            *theirs.borrow_mut() = Some(trash::put(&t.file("y/notes.txt", "OTHER"), &t.1.trash, SystemTime::now()).unwrap());
        };
        let asks = Meanwhile(swap, answer, RefCell::default());
        let done = run(Op::Restore(items.clone()), &t.1, &asks);
        let theirs = theirs.borrow_mut().take().unwrap();
        assert_eq!((asks.2.borrow().len(), &theirs.file), (1, &items[0].file), "{answer:?}");
        // Neither beside the user's new file nor over it; the other's is in the Trash as it was, with its record; and it is said.
        assert_eq!((text(&mine), there(&t.path("x/notes 2.txt")), done.made.len(), done.replaced), ("NEW MINE".into(), false, 0, 0), "{answer:?}");
        assert_eq!((text(&theirs.file), trash::list(&t.1.trash)), ("OTHER".into(), vec![theirs.clone()]), "{answer:?}");
        assert!(matches!(&done.skipped[..], [(_, why)] if why == trash::GONE), "{answer:?}: {:?}", done.skipped);
    }
}

/// Replace answered for the name that is taken, then Skip for what is said of it: what is asked, and what is left out.
fn replaced_with(t: &Dir, op: Op) -> (Done, Vec<Question>) {
    t.asked(op, &[(Replace, false), (Skip, false)])
}

#[test]
fn nothing_is_replaced_by_what_is_or_leads_to_itself() {
    let t = Dir::new("leads-to-itself");
    let report = t.file("docs/report", "the report");
    // A link with the whole path, one with a path from where it is, one that gets there by way of those two, one that
    // is only called so in its own folder (a rename), and another name of the file itself.
    symlink(&report, t.folder("whole").join("report")).unwrap();
    symlink("../docs/report", t.folder("beside").join("report")).unwrap();
    symlink("../beside/report", t.folder("deep").join("report")).unwrap();
    symlink("report", t.path("docs/alias")).unwrap();
    fs::hard_link(&report, t.folder("twin").join("report")).unwrap();
    let before = tree(&t.0);
    for from in ["whole/report", "beside/report", "deep/report", "docs/alias", "twin/report"] {
        for (op, name) in [(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move"), (Op::Link, "link")] {
            let from = t.path(from);
            let (done, asked) = replaced_with(&t, op(vec![(from.clone(), report.clone())]));
            assert!(matches!(&asked[..], [Question::Conflict { .. }, Question::Failed { error, .. }] if (error.contains("this file itself") || WOULD_LOSE.iter().any(|why| error.contains(why)))), "{name} {from:?}: {asked:?}");
            assert_eq!((tree(&t.0), done.replaced, done.made.len(), done.inverse, done.skipped.len()), (before.clone(), 0, 0, None, 1), "{name} {from:?}");
        }
    }
    // A link that would lead to the file only from the file's own place: it leads nowhere where it is.
    symlink("report", t.folder("loop").join("report")).unwrap();
    let before = tree(&t.0);
    for op in [Op::Copy, Op::Move] {
        let (done, _) = replaced_with(&t, op(vec![(t.path("loop/report"), report.clone())]));
        assert_eq!((tree(&t.0), done.replaced), (before.clone(), 0));
    }
    // A link to something else replaces it, as asked.
    let other = t.file("docs/other", "other");
    symlink(&other, t.folder("else").join("report")).unwrap();
    let (done, _) = t.asked(Op::Copy(vec![(t.path("else/report"), report.clone())]), &[(Replace, false)]);
    assert_eq!((fs::read_link(&report).unwrap(), done.replaced), (other, 1));
}

#[test]
fn a_folder_of_links_merged_into_the_folder_they_lead_to_takes_nothing_away() {
    // A dotfiles layout: each thing in the one folder is a link to the thing of its name in the other.
    let t = Dir::new("links-merged");
    let (real, links) = (t.folder("home/cfg"), t.folder("dotfiles/cfg"));
    for name in ["a", "b", "c"] {
        t.file(format!("home/cfg/{name}"), name);
        symlink(real.join(name), links.join(name)).unwrap();
    }
    let before = tree(&t.0);
    for op in [Op::Copy, Op::Move] {
        // Merge, then "Replace, for all the rest", then "Skip, for all the rest" of what is said of each.
        let (done, asked) = t.asked(op(vec![(links.clone(), real.clone())]), &[(Replace, false), (Replace, true), (Skip, true)]);
        assert_eq!((tree(&t.0), done.replaced, done.skipped.len(), asked.len()), (before.clone(), 0, 3, 3));
    }
}

#[test]
fn a_restored_or_extracted_link_does_not_replace_what_it_would_lead_to() {
    let t = Dir::new("leads-restored");
    // A link to its own name, thrown away; a file has its name by now.
    let at = t.folder("sub").join("a");
    symlink("a", &at).unwrap();
    let Some(Op::Restore(items)) = t.run(Op::Trash(vec![at.clone()])).inverse else { panic!() };
    t.file("sub/a", "mine");
    let (done, _) = replaced_with(&t, Op::Restore(items.clone()));
    assert_eq!((text(&at), done.replaced, trash::list(&t.1.trash)), ("mine".into(), 0, items));
    // The same out of an archive.
    if no_bsdtar() {
        return;
    }
    symlink("a", t.folder("packed").join("a")).unwrap();
    bsdtar(&t.path("packed"), &["-cf", "../links.tar", "a"]);
    let (done, _) = replaced_with(&t, extract(&t.path("links.tar"), &t.path("sub"), false));
    assert_eq!((text(&at), done.replaced, names(&t.path("sub"))), ("mine".into(), 0, vec!["a".to_string()]));
}

#[test]
fn a_job_never_replaces_one_of_its_own_sources() {
    // Two of one name among what a search found, one of them in the folder they are pasted into.
    for (op, name) in [(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move"), (Op::Link, "link")] {
        for first in [0, 1] {
            let t = Dir::new(&format!("sources-{name}-{first}"));
            let (one, here) = (t.file("one/a.txt", "ONE"), t.file("dest/a.txt", "HERE"));
            let mut sources = [one.clone(), here.clone()];
            sources.rotate_left(first);
            // Nothing is asked: the one in the way is the user's own, chosen with the other, and both are kept.
            let done = t.run(op(into(&sources, &t.path("dest"))));
            let second = t.path("dest/a 2.txt");
            let of = |path: &Path| fs::read_to_string(path).unwrap();
            assert_eq!((of(&here), of(&second), done.replaced, done.kept), ("HERE".into(), "ONE".into(), 0, 1), "{name} {first}");
            assert_eq!(there(&one), name != "move", "{name} {first}");
        }
    }
    // One that a later pair is yet to take away, and one that is there by another path.
    let t = Dir::new("sources-later");
    let (a, b) = (t.file("a", "A"), t.file("b", "B"));
    let done = t.run(Op::Move(vec![(a.clone(), b.clone()), (b.clone(), t.path("c"))]));
    assert_eq!((text(&t.path("b 2")), text(&t.path("c")), there(&a), there(&b), done.replaced, done.kept), ("A".into(), "B".into(), false, false, 0, 1));
    let (one, here) = (t.file("one/a.txt", "ONE"), t.file("dest/a.txt", "HERE"));
    symlink("dest", t.path("way")).unwrap();
    let done = t.run(Op::Copy(into(&[one, t.path("way/a.txt")], &t.path("dest"))));
    assert_eq!((text(&here), text(&t.path("dest/a 2.txt")), done.replaced, done.kept), ("HERE".into(), "ONE".into(), 0, 1));
}

#[test]
fn an_archive_does_not_replace_what_it_is_made_of_or_from() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("sources-archive");
    // An archive that is to get the name of something that goes into it.
    let (a, zip) = (t.file("in/a", "a"), t.file("in/old.zip", "not an archive"));
    let done = t.run(compress(&[a, zip.clone()], &zip));
    assert_eq!((text(&zip), done.made, done.replaced, done.kept), ("not an archive".into(), vec![t.path("in/old 2.zip")], 0, 1));
    // One that has something of its own name in it, unpacked where it lies.
    t.file("pack/a.tar", "inner");
    let (out, tar) = (t.folder("out"), t.path("out/a.tar"));
    bsdtar(&t.path("pack"), &["-cf", "../out/a.tar", "a.tar"]);
    let packed = fs::read(&tar).unwrap();
    let done = t.run(extract(&tar, &out, false));
    assert_eq!((fs::read(&tar).unwrap() == packed, text(&out.join("a 2.tar")), done.replaced, done.kept), (true, "inner".into(), 0, 1));
}

/// Answers a taken name with "Replace, for all the rest", each time having done what comes next on its list: what
/// another program does while the question stands open.
struct Saves<'a>(RefCell<VecDeque<Box<dyn Fn() + 'a>>>, RefCell<Vec<Question>>);

impl Control for Saves<'_> {
    fn progress(&self, _: &Progress) {}

    fn ask(&self, q: Question) -> (Answer, bool) {
        if let Some(act) = self.0.borrow_mut().pop_front() {
            act();
        }
        self.1.borrow_mut().push(q);
        (Replace, true)
    }

    fn wait_if_paused(&self) -> bool {
        true
    }
}

#[test]
fn what_was_saved_while_the_question_stood_open_is_asked_about_again() {
    for (op, name) in [(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move")] {
        let t = Dir::new(&format!("saved-meanwhile-{name}"));
        let (from, to, later) = (t.file("src/a.txt", "MINE"), t.file("dst/a.txt", "OLD"), t.file("dst/b.txt", "OLD B"));
        t.file("src/b.txt", "MINE B");
        // As an editor saves: a new file under the old name. Then once more, written in place.
        let by_rename = || {
            fs::write(t.path("dst/.a.txt.tmp"), "SAVED").unwrap();
            fs::rename(t.path("dst/.a.txt.tmp"), &to).unwrap();
        };
        let in_place = || fs::write(&to, "SAVED AGAIN, AND LONGER").unwrap();
        let asks = Saves(RefCell::new(VecDeque::from([Box::new(by_rename) as Box<dyn Fn()>, Box::new(in_place), Box::new(|| {})])), RefCell::default());
        let done = run(op(into(&[from.clone(), t.path("src/b.txt")], &t.path("dst"))), &t.1, &asks);
        // Asked three times about the one, each time of what is there by then; "for all the rest" is for the rest, which
        // is not asked about.
        assert_eq!(*asks.1.borrow(), vec![conflict(&from, &to, false); 3], "{name}");
        assert_eq!((text(&to), text(&later), done.replaced), ("MINE".into(), "MINE B".into(), 2), "{name}");
    }
    // Gone while it was asked about, there is nothing to replace, and nothing more to ask.
    let t = Dir::new("saved-meanwhile-gone");
    let (from, to) = (t.file("src/a.txt", "MINE"), t.file("dst/a.txt", "OLD"));
    let asks = Saves(RefCell::new(VecDeque::from([Box::new(|| fs::remove_file(&to).unwrap()) as Box<dyn Fn()>])), RefCell::default());
    let done = run(Op::Copy(vec![(from, to.clone())]), &t.1, &asks);
    assert_eq!((asks.1.borrow().len(), text(&to), done.replaced, done.inverse), (1, "MINE".into(), 0, Some(Op::Trash(vec![to.clone()]))));
}

#[test]
fn rights_are_given_from_the_outermost_in_and_taken_from_the_deepest_out() {
    const ALL: u32 = 0o7777;
    let t = Dir::new("chmod-order");
    let (dir, sub, file) = (t.folder("d"), t.folder("d/sub"), t.file("d/sub/a", "a"));
    for path in [&dir, &sub, &file] {
        chmod(path, 0o755);
    }
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & ALL;
    // Execute taken from a folder and from what is in it, the folder named first: each loses it, and nothing fails.
    let done = t.run(Op::Chmod([&dir, &sub, &file].map(|path| (path.clone(), 0o111, 0)).to_vec()));
    assert_eq!((mode(&dir), done.did, done.skipped.len()), (0o644, 3, 0));
    // Given back, with the folder named last.
    let done = t.run(done.inverse.unwrap());
    assert_eq!(([&dir, &sub, &file].map(|path| mode(path)), done.did, done.skipped.len()), ([0o755; 3], 3, 0));
    // A whole mode, which gives and takes, for a folder that is shut and what is in it, in either order.
    for first in [0, 1, 2] {
        chmod(&dir, 0);
        let mut changes = vec![(dir.clone(), ALL, 0o500), (sub.clone(), ALL, 0o700), (file.clone(), ALL, 0o600)];
        changes.rotate_left(first);
        let done = t.run(Op::Chmod(changes));
        assert_eq!((mode(&dir), done.did, done.skipped.len()), (0o500, 3, 0), "{first}");
        assert_eq!((mode(&sub), mode(&file)), (0o700, 0o600), "{first}");
        // And back to what each was, the folder shut again.
        let back = t.run(done.inverse.unwrap());
        chmod(&dir, 0o755);
        assert_eq!(([&sub, &file].map(|path| mode(path)), back.skipped.len()), ([0o755; 2], 0), "{first}");
    }
    // One that cannot be changed is asked about once, though it is come to twice.
    let (done, asked) = t.asked(Op::Chmod(vec![(t.path("gone"), ALL, 0o640), (file.clone(), ALL, 0o640)]), &[(Skip, false)]);
    assert_eq!((asked.len(), done.did, done.skipped.len(), mode(&file)), (1, 1, 1, 0o640));
}

#[test]
fn what_is_restored_into_a_folder_that_is_restored_too_is_asked_nothing() {
    let t = Dir::new("restore-order");
    let (x, y) = (t.file("p/x", "x"), t.file("p/y", "y"));
    // Thrown away out of a folder, and then the folder.
    let Some(Op::Restore(first)) = t.run(Op::Trash(vec![x.clone()])).inverse else { panic!() };
    let Some(Op::Restore(then)) = t.run(Op::Trash(vec![t.path("p")])).inverse else { panic!() };
    // Restored together, the deeper one named first: the folder goes back first, and the file into it.
    let done = t.run(Op::Restore([first, then].concat()));
    assert_eq!((text(&x), text(&y), trash::list(&t.1.trash), done.skipped.len()), ("x".into(), "y".into(), vec![], 0));
    assert_eq!(done.inverse, Some(Op::Trash(vec![t.path("p"), x.clone()])));
    // A folder that a job made for something to go into is merged into, unasked, by what has its name.
    let a = t.file("from/a", "a");
    t.file("other/q/b", "b");
    let done = t.run(Op::Move(vec![(a, t.path("new/q/a")), (t.path("other/q"), t.path("new/q"))]));
    assert_eq!((names(&t.path("new/q")), there(&t.path("other/q")), done.skipped.len()), (vec!["a".to_string(), "b".into()], false, 0));
}

#[test]
fn what_is_skipped_in_a_merged_move_stays_where_it_was() {
    // Within one file system, and to another.
    for far in [false, true] {
        let t = Dir::new(&format!("merge-skip-{far}"));
        let Some(other) = (if far { elsewhere("merge-skip") } else { Some(Dir::new("merge-skip-to")) }) else { return };
        let (from, to) = (t.folder("src/d"), other.folder("d"));
        for (name, mine, theirs) in [("deep/z", "my z", Some("their z")), ("x", "my x", Some("their x")), ("y", "my y", None)] {
            t.file(Path::new("src/d").join(name), mine);
            theirs.map(|theirs| other.file(Path::new("d").join(name), theirs));
        }
        // Merge, merge, and Skip for each file whose name is taken.
        let (done, asked) = t.asked(Op::Move(vec![(from.clone(), to.clone())]), &[(Replace, true), (Skip, true)]);
        assert_eq!((asked.len(), done.replaced, done.skipped.len()), (2, 0, 0), "{far}");
        // What was skipped is where it was, in the folders it was in; the rest went.
        assert_eq!((text(&from.join("deep/z")), text(&from.join("x")), there(&from.join("y"))), ("my z".into(), "my x".into(), false), "{far}");
        assert_eq!(["deep/z", "x", "y"].map(|name| text(&to.join(name))), ["their z", "their x", "my y"], "{far}");
    }
}

#[test]
fn a_rename_of_several_never_copies() {
    let Some(far) = elsewhere("rename-far") else { return };
    let t = Dir::new("rename-far");
    let (a, b) = (t.file("a", "a"), t.file("b", "b"));
    // A new name on another file system: that would be a copy, which asks about what is in a folder. It ends there.
    let done = t.run(Op::Rename(vec![(a.clone(), t.path("a 2")), (b.clone(), far.path("b"))]));
    assert!(done.refused.as_ref().is_some_and(|why| why.starts_with("Renaming stopped at “b”")), "{:?}", done.refused);
    assert_eq!((text(&t.path("a 2")), text(&b), names(&far.0), done.stopped.map(|stopped| (stopped.done, stopped.of))), ("a".into(), "b".into(), vec![], Some((1, 2))));
}

#[test]
fn another_name_of_what_a_job_brings_or_has_put_there_is_its_own_too() {
    // By what it is, not only by its path: the thing in the way is the second source under another name.
    let t = Dir::new("own-by-inode");
    let (one, two) = (t.file("one/a.txt", "ONE"), t.file("two/b.txt", "TWO"));
    fs::hard_link(&two, t.folder("dest").join("a.txt")).unwrap();
    let done = t.run(Op::Copy(vec![(one, t.path("dest/a.txt")), (two.clone(), t.path("dest/b.txt"))]));
    assert_eq!((text(&t.path("dest/a.txt")), text(&t.path("dest/a 2.txt")), text(&two), done.kept, done.replaced), ("TWO".into(), "ONE".into(), "TWO".into(), 1, 0));
}

#[test]
fn a_link_does_not_replace_a_link_that_it_leads_through() {
    // Three in a row: the one on the desk leads to the one in `docs`, which leads to the file.
    let t = Dir::new("leads-through");
    symlink(t.file("store/real", "real"), t.folder("docs").join("report")).unwrap();
    symlink(t.path("docs/report"), t.folder("desk").join("report")).unwrap();
    symlink("../desk/report", t.folder("far").join("report")).unwrap();
    let before = tree(&t.0);
    for from in ["desk/report", "far/report"] {
        for (op, name) in [(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move"), (Op::Link, "link")] {
            let (done, asked) = replaced_with(&t, op(vec![(t.path(from), t.path("docs/report"))]));
            assert!(matches!(&asked[..], [Question::Conflict { .. }, Question::Failed { error, .. }] if (error.contains("this file itself") || WOULD_LOSE.iter().any(|why| error.contains(why)))), "{name} {from}: {asked:?}");
            assert_eq!((tree(&t.0), done.replaced, done.made.len()), (before.clone(), 0, 0), "{name} {from}");
        }
    }
    // A folder of links to links, merged into the folder of those, with "Replace, for all the rest".
    for name in ["a", "b"] {
        symlink(t.file(format!("kept/{name}"), name), t.folder("home/cfg").join(name)).unwrap();
        symlink(t.path("home/cfg").join(name), t.folder("dotfiles/cfg").join(name)).unwrap();
    }
    let before = tree(&t.0);
    for op in [Op::Copy, Op::Move] {
        let (done, _) = t.asked(op(vec![(t.path("dotfiles/cfg"), t.path("home/cfg"))]), &[(Replace, false), (Replace, true), (Skip, true)]);
        assert_eq!((tree(&t.0), done.replaced, done.skipped.len()), (before.clone(), 0, 2));
    }
}

#[test]
fn a_name_is_changed_in_its_capitals_alone_where_both_are_one_name() {
    use trash::tests::{namespace, unmount};
    if !namespace("ops::tests::a_name_is_changed_in_its_capitals_alone_where_both_are_one_name") {
        return;
    }
    let t = Dir::new("capitals-alone");
    let Some((point, folded, folds)) = folding(&t) else { return };
    if folds {
        fs::write(folded.join("foo.txt"), "foo").unwrap();
        // One name: the file finds itself in the way, which is nothing to ask about, and no second name.
        let done = t.run(Op::Move(vec![(folded.join("foo.txt"), folded.join("Foo.txt"))]));
        assert_eq!((names(&folded), text(&folded.join("Foo.txt")), done.kept, done.replaced), (vec!["Foo.txt".to_string()], "foo".into(), 0, 0));
        assert_eq!(done.inverse, Some(Op::Move(vec![(folded.join("Foo.txt"), folded.join("foo.txt"))])));
        t.run(done.inverse.unwrap());
        assert_eq!(names(&folded), ["foo.txt"]);
        // As one of several, too; and a folder.
        fs::create_dir(folded.join("dir")).unwrap();
        let done = t.run(Op::Rename(vec![(folded.join("foo.txt"), folded.join("FOO.txt")), (folded.join("dir"), folded.join("Dir"))]));
        assert_eq!((names(&folded), done.refused, done.stopped), (vec!["Dir".to_string(), "FOO.txt".into()], None, None));
        // Another file in its way is another matter, in whatever capitals: asked about as ever.
        let other = t.file("other.txt", "other");
        let (done, asked) = t.asked(Op::Move(vec![(other.clone(), folded.join("foo.TXT"))]), &[(Skip, false)]);
        assert_eq!((asked.len(), done.kept, text(&folded.join("FOO.txt")), there(&other)), (1, 0, "foo".into(), true));
    } else {
        eprintln!("skipped: no folder that folds capitals here");
    }
    unmount(&point);
}

#[test]
fn a_name_that_another_file_has_in_other_capitals_is_asked_about() {
    // Where capitals make another name: the thing's own place, in small letters, is not what is in its way.
    let t = Dir::new("capitals-other");
    let (mine, other) = (t.file("Notes.txt", "mine"), t.file("notes.txt", "other"));
    for op in [Op::Move, Op::Copy] {
        let (done, asked) = t.asked(op(vec![(mine.clone(), other.clone())]), &[(Skip, false)]);
        assert_eq!((asked, done.kept, names(&t.0)), (vec![conflict(&mine, &other, false)], 0, vec!["Notes.txt".to_string(), "notes.txt".into()]));
    }
    // Two names of one file where they are two names: nothing is renamed, and that is said.
    fs::hard_link(&mine, t.path("NOTES.txt")).unwrap();
    let (done, asked) = replaced_with(&t, Op::Move(vec![(mine.clone(), t.path("NOTES.txt"))]));
    assert_eq!((asked.len(), done.made.len(), there(&mine), there(&t.path("NOTES.txt"))), (2, 0, true, true));
}

/// Answers from a list, each answer having done its own act first: what another program does while that question stands open.
struct Then<'a>(RefCell<VecDeque<(Answer, Act<'a>)>>, RefCell<Vec<Question>>);
type Act<'a> = Box<dyn Fn() + 'a>;

impl Control for Then<'_> {
    fn progress(&self, _: &Progress) {}

    fn ask(&self, q: Question) -> (Answer, bool) {
        let (answer, act) = self.0.borrow_mut().pop_front().unwrap_or_else(|| panic!("nobody expected {q:?}"));
        act();
        self.1.borrow_mut().push(q);
        (answer, false)
    }

    fn wait_if_paused(&self) -> bool {
        true
    }
}

#[test]
fn what_was_saved_while_a_failure_was_asked_about_is_not_replaced_by_the_retry() {
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        return eprintln!("skipped: root reads everything");
    }
    let t = Dir::new("saved-retry");
    let (from, to) = (t.file("src/a.txt", "MINE"), t.file("dst/a.txt", "OLD"));
    chmod(&from, 0);
    // Replace; it can't be read; while that is asked about it becomes readable, and the file in the way is saved anew.
    let mends = || {
        chmod(&from, 0o644);
        fs::write(t.path("dst/.a.txt.tmp"), "SAVED").unwrap();
        fs::rename(t.path("dst/.a.txt.tmp"), &to).unwrap();
    };
    let answers: [(Answer, Box<dyn Fn()>); 3] = [(Replace, Box::new(|| {})), (Retry, Box::new(mends)), (Skip, Box::new(|| {}))];
    let asks = Then(RefCell::new(VecDeque::from(answers)), RefCell::default());
    let done = run(Op::Copy(vec![(from.clone(), to.clone())]), &t.1, &asks);
    // Tried again, it is asked about again, with what is there now.
    assert!(matches!(&asks.1.borrow()[..], [Question::Conflict { .. }, Question::Failed { .. }, Question::Conflict { .. }]), "{:?}", asks.1.borrow());
    assert_eq!((text(&to), done.replaced), ("SAVED".into(), 0));
    // Nothing saved meanwhile, the retry replaces without another word.
    chmod(&from, 0);
    let answers: [(Answer, Box<dyn Fn()>); 2] = [(Replace, Box::new(|| {})), (Retry, Box::new(|| chmod(&from, 0o644)))];
    let asks = Then(RefCell::new(VecDeque::from(answers)), RefCell::default());
    let done = run(Op::Copy(vec![(from.clone(), to.clone())]), &t.1, &asks);
    assert_eq!((text(&to), done.replaced, asks.1.borrow().len()), ("MINE".into(), 1, 2));
}

#[test]
fn what_is_left_out_of_a_change_of_permissions_is_looked_up_not_looked_for() {
    // Twenty thousand links, each left out at its first step and come to again at its second.
    let t = Dir::new("chmod-many");
    let links = t.folder("links");
    let changes: Vec<_> = (0..20_000).map(|n| (links.join(n.to_string()), 0o777, 0o640)).collect();
    changes.iter().for_each(|(link, ..)| symlink("nowhere", link).unwrap());
    let begun = std::time::Instant::now();
    let done = t.run(Op::Chmod(changes));
    assert_eq!((done.skipped.len(), done.did), (20_000, 0));
    // (A tenth of a second as it is; half a minute and more when each step went through all that was left out.)
    assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
}

#[test]
fn a_link_does_not_replace_what_the_system_reads_it_through() {
    let t = Dir::new("leads-resolved");
    let before = |t: &Dir| tree(&t.0);
    // A link whose text ends in a slash, as a shell completes it, to a link to a folder.
    t.file("store/real/inside", "inside");
    symlink(t.path("store/real"), t.folder("docs").join("report")).unwrap();
    symlink(format!("{}/", t.path("docs/report").display()), t.folder("desk").join("report")).unwrap();
    // A link that passes through the link in the way as a folder on its path.
    t.file("releases/42/bin/run", "run");
    symlink(t.path("releases/42"), t.folder("app").join("current")).unwrap();
    symlink(t.path("app/current/bin"), t.path("desk/current")).unwrap();
    let was = before(&t);
    for (from, to) in [("desk/report", "docs/report"), ("desk/current", "app/current")] {
        for (op, name) in [(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move"), (Op::Link, "link")] {
            let (done, asked) = replaced_with(&t, op(vec![(t.path(from), t.path(to))]));
            assert!(matches!(&asked[..], [Question::Conflict { .. }, Question::Failed { error, .. }] if WOULD_LOSE.iter().any(|why| error.contains(why))), "{name} {from}: {asked:?}");
            assert_eq!((before(&t), done.replaced, done.made.len()), (was.clone(), 0, 0), "{name} {from}");
        }
    }
    // A link into a real folder is not put in that folder's place: a folder is replaced by nothing.
    symlink(t.path("releases/42/bin"), t.path("desk/42")).unwrap();
    let was = before(&t);
    let (done, _) = t.asked(Op::Copy(vec![(t.path("desk/42"), t.path("releases/42"))]), &[(Replace, false)]);
    assert_eq!((before(&t), done.replaced, done.skipped.len()), (was, 0, 1));
    // A link that leads nowhere, and two that lead to each other, depend on nothing: copied over a file as asked.
    symlink("nowhere", t.path("desk/dangling")).unwrap();
    symlink("two", t.path("desk/one")).unwrap();
    symlink("one", t.path("desk/two")).unwrap();
    for (link, text) in [("dangling", "nowhere"), ("one", "two")] {
        let over = t.file(format!("files/{link}"), "a file");
        let (done, _) = t.asked(Op::Copy(vec![(t.path("desk").join(link), over.clone())]), &[(Replace, false)]);
        assert_eq!((fs::read_link(&over).unwrap(), done.replaced), (PathBuf::from(text), 1), "{link}");
    }
    // And a file over a link that leads to it is only the link gone.
    let file = t.file("files/plain", "plain");
    symlink(&file, t.path("desk/plain")).unwrap();
    let (done, _) = t.asked(Op::Copy(vec![(file.clone(), t.path("desk/plain"))]), &[(Replace, false)]);
    assert_eq!((text(&t.path("desk/plain")), t.path("desk/plain").symlink_metadata().unwrap().is_file(), text(&file), done.replaced), ("plain".into(), true, "plain".into(), 1));
}

#[test]
fn a_thing_left_under_the_name_between_its_two_is_said_where_it_is() {
    let t = Dir::new("respell-left");
    let (from, to) = (t.file("foo.txt", "foo"), t.path("Foo.txt"));
    // Its new spelling goes by way of a name beside it. That works; the new name and the taking back do not.
    let tries = Cell::new(0);
    let fails_after = |works: usize| {
        tries.set(0);
        move |a: &Path, b: &Path| {
            tries.set(tries.get() + 1);
            if tries.get() <= works { fs::rename(a, b) } else { Err(std::io::ErrorKind::PermissionDenied.into()) }
        }
    };
    let failed = run::respell_by(&from, &to, &fails_after(1)).unwrap_err();
    let left = names(&t.0).into_iter().find(|name| name != "Trash").unwrap();
    // A name of its own kind, which is no unfinished copy to throw away: it is the thing itself, and the error says where.
    assert!(left.starts_with(".Foo.txt.") && left.ends_with(".renaming"), "{left}");
    assert!(failed.to_string().contains(&t.path(&left).display().to_string()), "{failed}");
    assert_eq!((text(&t.path(&left)), failed.kind()), ("foo".into(), std::io::ErrorKind::Unsupported));
    // Only the new name failing, it has its old one again, and that failure is what is said.
    fs::rename(t.path(&left), &from).unwrap();
    let tries_then = Cell::new(0);
    let second_fails = |a: &Path, b: &Path| {
        tries_then.set(tries_then.get() + 1);
        if tries_then.get() == 2 { Err(std::io::ErrorKind::PermissionDenied.into()) } else { fs::rename(a, b) }
    };
    let failed = run::respell_by(&from, &to, &second_fails).unwrap_err();
    assert_eq!((failed.kind(), text(&from), names(&t.0).iter().filter(|name| *name != "Trash").count()), (std::io::ErrorKind::PermissionDenied, "foo".into(), 1));
}

#[test]
fn a_link_does_not_replace_what_its_way_passes() {
    let t = Dir::new("leads-past");
    // The folder that the way passes through holds a link that leads out of it.
    t.file("shared/bin/run", "run");
    symlink(t.path("shared/bin"), t.folder("releases/42").join("bin")).unwrap();
    symlink(t.path("releases/42"), t.folder("app").join("current")).unwrap();
    symlink(t.path("app/current/bin"), t.folder("desk").join("current")).unwrap();
    // The same by a text that is read so only at the new place.
    symlink("current/bin", t.folder("beside").join("current")).unwrap();
    // Out of it again by `..`.
    t.folder("releases/43");
    symlink(t.path("app/current/../43"), t.folder("next").join("current")).unwrap();
    // The link in the way leads nowhere: a drive that is not mounted.
    symlink("/nonexistent/usb/report", t.folder("docs").join("report")).unwrap();
    symlink(t.path("docs/report"), t.path("desk/report")).unwrap();
    // And a file in the way, which the text names as if it were a folder.
    t.file("docs/notes", "notes");
    symlink(t.path("docs/notes/old"), t.path("desk/notes")).unwrap();
    let was = tree(&t.0);
    for (from, to) in [("desk/current", "app/current"), ("beside/current", "app/current"), ("next/current", "app/current"), ("desk/report", "docs/report"), ("desk/notes", "docs/notes")] {
        for (op, name) in [(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move"), (Op::Link, "link")] {
            // (A link made to the one that is read so only at the new place is a link to what leads nowhere where it is.)
            if (from, name) == ("beside/current", "link") {
                continue;
            }
            let (done, asked) = replaced_with(&t, op(vec![(t.path(from), t.path(to))]));
            assert!(matches!(&asked[..], [Question::Conflict { .. }, Question::Failed { error, .. }] if WOULD_LOSE.iter().any(|why| error.contains(why))), "{name} {from}: {asked:?}");
            assert_eq!((tree(&t.0), done.replaced, done.made.len(), done.skipped.len()), (was.clone(), 0, 0, 1), "{name} {from}");
        }
    }
    // In a folder merged into the one that the link in the way is in, with "Replace, for all the rest".
    symlink(t.path("app/current/bin"), t.folder("stage/app").join("current")).unwrap();
    let was = tree(&t.0);
    for op in [Op::Copy, Op::Move] {
        let (done, _) = t.asked(op(vec![(t.path("stage/app"), t.path("app"))]), &[(Replace, false), (Replace, true), (Skip, true)]);
        assert_eq!((tree(&t.0), done.replaced, done.skipped.len()), (was.clone(), 0, 1));
    }
    // A link whose way passes other links, and not the one in the way, replaces that as asked.
    symlink(t.path("releases/43"), t.path("app/previous")).unwrap();
    let (done, _) = t.asked(Op::Copy(vec![(t.path("desk/current"), t.path("app/previous"))]), &[(Replace, false)]);
    assert_eq!((fs::read_link(t.path("app/previous")).unwrap(), done.replaced), (t.path("app/current/bin"), 1));
}

/// Numbers that are the same every time, from a seed (splitmix64).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }
}

/// What is at each path under `root`, no link followed: which thing it is, and that it is a folder, a link's text or a file's bytes.
fn state(root: &Path) -> BTreeMap<PathBuf, (u64, String)> {
    let (mut all, mut todo) = (BTreeMap::new(), vec![root.to_owned()]);
    while let Some(path) = todo.pop() {
        let meta = path.symlink_metadata().unwrap();
        let what = if meta.is_dir() {
            todo.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            "folder".into()
        } else if meta.is_symlink() {
            format!("link to {}", fs::read_link(&path).unwrap().display())
        } else {
            format!("file {}", text(&path))
        };
        all.insert(path, (meta.ino(), what));
    }
    all.remove(root);
    all
}

/// Everything under `root` by its path, and what is in the folders that its links lead to by way of the link: all that can be named.
fn nameable(root: &Path) -> Vec<PathBuf> {
    let (mut all, mut todo) = (Vec::new(), vec![(root.to_owned(), true)]);
    while let Some((folder, real)) = todo.pop() {
        for name in copy::names_in(&folder).unwrap() {
            let path = folder.join(name);
            let link = path.is_symlink();
            if real && path.is_dir() && (!link || fs::canonicalize(&path).is_ok_and(|real| real.starts_with(root))) {
                todo.push((path.clone(), !link));
            }
            all.push(path);
        }
    }
    all.sort();
    all
}

/// `to` as it is written from `folder`, both being whole paths.
fn written_from(folder: &Path, to: &Path) -> PathBuf {
    let shared = folder.components().zip(to.components()).take_while(|(a, b)| a == b).count();
    let up = folder.components().skip(shared).map(|_| std::path::Component::ParentDir);
    let text: PathBuf = up.chain(to.components().skip(shared)).collect();
    if text.as_os_str().is_empty() { ".".into() } else { text }
}

fn loops(path: &Path) -> bool {
    fs::metadata(path).is_err_and(|e| e.raw_os_error() == Some(libc::ELOOP))
}

/// Whether the way the system takes from this link comes by the link itself: it is a loop, and none with the link out of its place.
fn leads_through_itself(link: &Path) -> bool {
    let aside = link.with_file_name(".aside");
    let through = loops(link) && {
        fs::rename(link, &aside).unwrap();
        !loops(&aside)
    };
    let _ = fs::rename(&aside, link);
    through
}

/// One case of the test below: a small forest made from the seed, one thing of it put over another. How many things
/// were replaced, or what is wrong afterwards.
fn replaced_at_random(t: &Dir, seed: u64) -> Result<usize, String> {
    let mut rng = Rng(seed);
    // A few folders down in folders of its own: a text that leads up and out of the forest (`../../f`, read from another
    // folder than it was written for) finds nothing there, whatever lies about in the temporary folder of this machine.
    let case = t.folder(seed.to_string());
    let root = t.folder(case.join("in/in/in/forest"));
    for name in ["a", "b"] {
        t.folder(root.join(name));
    }
    // Each file has its own bytes: where they are afterwards says what became of it.
    for name in ["f", "a/f", "a/g", "b/f", "a/c/g"] {
        if rng.one_in(2) {
            t.file(root.join(name), name);
        }
    }
    let mut folders = vec![root.clone()];
    folders.extend(["a", "b", "a/c"].map(|name| root.join(name)).into_iter().filter(|folder| folder.is_dir()));
    const NAMES: [&str; 5] = ["l", "m", "n", "f", "g"];
    for _ in 0..4 + rng.below(4) {
        let place = rng.of(&folders).join(rng.of(&NAMES));
        if there(&place) {
            continue;
        }
        // Mostly to something there is, by any path to it; else to nothing, or to a name beside it that a later link can have.
        let (all, mut near) = (nameable(&root), Vec::new());
        near.extend(all.iter().filter(|path| path.is_symlink() || path.parent().is_some_and(Path::is_symlink)).cloned());
        let mut to = if rng.one_in(5) { PathBuf::from(rng.of(&["nowhere", "/nonexistent/usb/report", "l", "m", "n"])) } else if near.is_empty() || rng.one_in(2) { rng.of(&all).clone() } else { rng.of(&near).clone() };
        // Into it, and out of it again by `..`.
        if rng.one_in(4) {
            to.push(rng.of(&NAMES));
        }
        if rng.one_in(5) {
            to.push("..");
            to.push(rng.of(&["a", "b", "l", "m", "n"]));
        }
        // Written whole, from where the link is, or from another folder: that one reads otherwise where it is.
        let mut text = match rng.below(6) {
            _ if to.is_relative() => to,
            0..3 => to,
            3..5 => written_from(place.parent().unwrap(), &to),
            _ => written_from(rng.of(&folders), &to),
        };
        if rng.one_in(6) {
            text.as_mut_os_string().push("/");
        }
        symlink(text, place).unwrap();
    }

    let all = nameable(&root);
    let links: Vec<PathBuf> = all.iter().filter(|path| path.is_symlink()).cloned().collect();
    let from = if links.is_empty() || rng.one_in(6) { rng.of(&all).clone() } else { rng.of(&links).clone() };
    // Where a thing really is, which is in the forest.
    let real = |path: &Path| Some(fs::canonicalize(path.parent()?).ok().filter(|folder| folder.starts_with(&root))?.join(path.file_name()?));
    // In the way is, two times in three, something that the source's own text names on its way: any two things
    // mostly have nothing to do with each other.
    let way = fs::read_link(&from).map(|text| from.parent().unwrap().join(text)).unwrap_or_default();
    let named: Vec<PathBuf> = way.ancestors().filter(|path| path.symlink_metadata().is_ok_and(|at| !at.is_dir()) && real(path).is_some()).map(Path::to_owned).collect();
    let to = if named.is_empty() || rng.one_in(3) { rng.of(&all).clone() } else { rng.of(&named).clone() };
    let (op, how) = *rng.of(&[(Op::Copy as fn(_) -> _, "copy"), (Op::Move, "move"), (Op::Link, "link")]);

    let (real_from, real_to) = (real(&from).unwrap(), real(&to).unwrap());
    let before = state(&root);
    let led: BTreeMap<&PathBuf, Option<PathBuf>> = before.keys().map(|path| (path, fs::canonicalize(path).ok())).collect();
    // "Replace, for all the rest" to every name that is taken; to what is then said of one, it is as good as Skip.
    let asks = Saves(RefCell::default(), RefCell::default());
    let done = run(op(vec![(from.clone(), to.clone())]), &t.1, &asks);
    let after = state(&root);

    let mut wrong = Vec::new();
    let said = |path: &Path| path.strip_prefix(&root).unwrap().display().to_string();
    let changed: Vec<&PathBuf> = before.iter().filter(|(path, was)| after.get(*path).is_some_and(|now| now != *was)).map(|(path, _)| path).collect();
    let now: Vec<&String> = after.values().map(|(_, what)| what).collect();
    for (path, (_, what)) in &before {
        let (file, replaced) = (what.starts_with("file "), changed.contains(&path));
        // 1. No file has lost its bytes but one that was in the way and replaced, and that not by what led to it.
        if file && !replaced && !now.contains(&what) {
            wrong.push(format!("the bytes of {} are gone", said(path)));
        }
        if file && replaced && path.strip_prefix(&real_to).is_ok_and(|inner| led.get(&real_from.join(inner)) == Some(&Some(path.clone()))) {
            wrong.push(format!("the file {} was replaced by what led to it", said(path)));
        }
        // 3. Nothing else is other than it was: only what was in the way, as many as the job says it replaced, and
        // of a move what was moved is gone from where it was.
        if replaced && !path.starts_with(&real_to) {
            wrong.push(format!("{} is another thing now, and was not in the way", said(path)));
        }
        if !after.contains_key(path) && !(how == "move" && path.starts_with(&real_from)) {
            wrong.push(format!("{} is gone", said(path)));
        }
    }
    if changed.len() != done.replaced {
        wrong.push(format!("{} replaced, it says; {} are other things now", done.replaced, changed.len()));
    }
    // 2. What was put in something's place does not lead to itself.
    for path in &changed {
        if after[*path].1.starts_with("link ") && leads_through_itself(path) {
            wrong.push(format!("{} now leads to itself", said(path)));
        }
    }
    let _ = fs::remove_dir_all(&case);
    if wrong.is_empty() {
        return Ok(done.replaced);
    }
    let forest: Vec<String> = before.iter().map(|(path, (_, what))| format!("    {}: {what}", said(path))).collect();
    Err(format!("seed {seed}: {how} {} over {}: {}\n{}", said(&from), said(&to), wrong.join("; "), forest.join("\n")))
}

#[test]
fn whatever_replaces_whatever_nothing_is_lost_and_nothing_leads_to_itself() {
    const CASES: u64 = 3000;
    let t = &Dir::new("replace-any");
    // On every processor: each case has a folder of its own, and is the same case whoever runs it.
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut tried: Vec<(u64, Result<usize, String>)> = std::thread::scope(|scope| {
        let tried: Vec<_> = (0..workers).map(|first| scope.spawn(move || (first as u64..CASES).step_by(workers).map(|seed| (seed, replaced_at_random(t, seed))).collect::<Vec<_>>())).collect();
        tried.into_iter().flat_map(|tried| tried.join().unwrap()).collect()
    });
    tried.sort();
    let failed: Vec<&str> = tried.iter().filter_map(|(_, case)| case.as_ref().err().map(|wrong| &**wrong)).collect();
    assert!(failed.is_empty(), "{} of {CASES} cases, the first of them:\n{}", failed.len(), failed[..failed.len().min(10)].join("\n"));
    // And it is no test of a job that does nothing: of the cases many replaced, and many did not.
    let replaced = tried.iter().filter(|(_, case)| *case != Ok(0)).count() as u64;
    assert!((CASES / 5..CASES * 4 / 5).contains(&replaced), "{replaced} of {CASES} replaced something");
}

#[test]
fn another_window_s_job_empties_no_trash_that_something_is_taken_out_of() {
    let Some(far) = elsewhere("taken") else { return };
    let t = Dir::new("taken");
    for (take, kept) in [(Op::Restore as fn(_) -> Op, 0), (Op::CopyOut, 1), (|items: Vec<trash::Item>| Op::Copy(items.into_iter().map(|item| (item.file, item.original)).collect()), 1)] {
        for name in ["1", "2", "3"] {
            t.file(Path::new("big").join(name), name);
        }
        far.file("big/1", "in the way");
        t.run(Op::Trash(vec![t.path("big")]));
        let items = trash::everything(&t.1.trash);
        let to = trash::Item { original: far.path("big"), ..items[0].clone() };
        for delete in [Op::EmptyTrash as fn(_) -> Op, Op::DeleteTrashed] {
            // (The second time a restore has nothing left to take.)
            if !there(&items[0].file) {
                continue;
            }
            let other = RefCell::new(None);
            let meanwhile = Meanwhile(|| *other.borrow_mut() = Some(t.run(delete(items.clone()))), Replace, RefCell::default());
            let done = run(take(vec![to.clone()]), &t.1, &meanwhile);
            let other = other.into_inner().unwrap();
            assert_eq!((done.skipped, other.refused.as_deref(), other.did), (vec![], Some("The Trash is in use by another window of Files: try again when it has finished"), 0));
            assert_eq!((names(&far.path("big")), trash::list(&t.1.trash).len()), (vec!["1".to_string(), "2".into(), "3".into()], kept));
        }
        // And the other way round: a deletion that stands at a question.
        t.run(Op::EmptyTrash(trash::everything(&t.1.trash)));
        t.run(Op::Trash(vec![t.file("one", ""), t.file("two", "")]));
        let busy = trash::busy(&t.1.trash.home, &[&t.1.trash.home.join("files/one")], true).unwrap();
        let taken = t.run(take(trash::list(&t.1.trash)));
        assert_eq!((taken.refused.as_deref(), trash::list(&t.1.trash).len()), (Some("The Trash is in use by another window of Files: try again when it has finished"), 2));
        drop(busy);
        t.run(Op::EmptyTrash(trash::everything(&t.1.trash)));
    }
}

#[test]
fn two_jobs_that_take_one_thing_leave_every_file_somewhere() {
    let Some(far) = elsewhere("pairs") else { return };
    let t = Dir::new("pairs");
    let all = ["1", "2", "3", "4", "5"];
    // What the other job does, at the third file of the first, which goes to the other drive.
    for (n, other) in ["restore", "copy out", "move", "trash"].into_iter().enumerate() {
        for first in [How::Takes, How::Copies] {
            let tag = format!("{n}{}", first as u8);
            all.iter().for_each(|name| drop(t.file(Path::new(&tag).join(name), name)));
            let (from, to) = (t.path(&tag), far.path(&tag));
            far.file(to.join("3"), "in the way");
            let trashed = n < 2;
            let item = trashed.then(|| match t.run(Op::Trash(vec![from.clone()])).inverse {
                Some(Op::Restore(items)) => items[0].clone(),
                other => panic!("{other:?}"),
            });
            let at = |to: &Path| vec![trash::Item { original: to.into(), ..item.clone().unwrap() }];
            let op = match (first, trashed) {
                (How::Takes, true) => Op::Restore(at(&to)),
                (How::Copies, true) => Op::CopyOut(at(&to)),
                (How::Takes, false) => Op::Move(vec![(from.clone(), to.clone())]),
                (How::Copies, false) => Op::Copy(vec![(from.clone(), to.clone())]),
            };
            let second = t.path(format!("second{tag}"));
            let meanwhile = || drop(t.run(match other {
                "restore" => Op::Restore(at(&second)),
                "copy out" => Op::CopyOut(at(&second)),
                "move" => Op::Move(vec![(from.clone(), second.clone())]),
                _ => Op::Trash(vec![from.clone()]),
            }));
            // The first question is about the two folders; the next is asked at the file.
            let asked = Cell::new(0);
            let control = Each(|q| {
                asked.set(asked.get() + 1);
                if asked.get() == 2 {
                    meanwhile();
                }
                if matches!(q, Question::Failed { .. }) { Skip } else { Replace }
            });
            run(op, &t.1, &control);
            let kept: Vec<String> = [&t.0, &far.0].iter().flat_map(|dir| tree(dir)).filter(|(path, _)| path.to_string_lossy().contains(&tag)).map(|(_, text)| text).collect();
            for name in all {
                assert!(kept.iter().any(|text| text.ends_with(&format!("{name:?}"))), "{other}, {tag}: {name} is nowhere");
            }
        }
    }
}

#[derive(Clone, Copy)]
enum How {
    Takes,
    Copies,
}

/// Answers each question with what this says to it.
struct Each<F: Fn(&Question) -> Answer>(F);

impl<F: Fn(&Question) -> Answer> Control for Each<F> {
    fn progress(&self, _: &Progress) {}

    fn ask(&self, q: Question) -> (Answer, bool) {
        ((self.0)(&q), false)
    }

    fn wait_if_paused(&self) -> bool {
        true
    }
}

#[test]
fn a_closed_folder_in_an_archive_is_merged_into_the_one_there() {
    if no_bsdtar() {
        return;
    }
    let t = Dir::new("extract-closed");
    t.file("src/top/closed/f", "f");
    chmod(&t.path("src/top/closed"), 0o555);
    bsdtar(&t.path("src"), &["-cf", "../a.tar", "top"]);
    t.folder("into/top/closed");
    let (done, _) = t.asked(extract(&t.path("a.tar"), &t.path("into"), false), &[(Replace, true)]);
    assert_eq!((done.skipped, text(&t.path("into/top/closed/f"))), (vec![], "f".into()));
    assert_eq!((t.path("into/top/closed").metadata().unwrap().mode() & 0o777, names(&t.path("into"))), (0o755, vec!["top".to_string()]));
}
