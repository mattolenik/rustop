//! The Trash as a place, in a window with a Trash of its own.

use super::ops::{asks, ends, lists, select, until};
use super::*;
use crate::trash::Item;
use crate::ops::{Answer, Op, Question};
use crate::pane::View;
use sheets::Sheet;

const SHIFT: Modifiers = Modifiers::SHIFT;

fn question(w: &Window) -> String {
    match &w.app.sheet {
        Some(Sheet::Confirm(confirm)) => confirm.title.clone(),
        Some(Sheet::Asked(asked)) => asked.title(),
        _ => String::new(),
    }
}

pub(super) fn trash_folder(w: &Window) -> PathBuf {
    w.home.parent().unwrap().join("Trash")
}

/// How many names the Trash's `files` and `info` have.
pub(super) fn held(w: &Window) -> (usize, usize) {
    let count = |sub: &str| fs::read_dir(trash_folder(w).join(sub)).into_iter().flatten().count();
    (count("files"), count("info"))
}

/// Trashes these as another program would, each so many seconds after the one before, and shows the Trash.
pub(super) fn trashed(tag: &str, paths: &[&str]) -> Window {
    let mut w = Window::new(tag, &[]);
    let roots = trash::Roots::of(&w.app.roots);
    assert_eq!(roots.home, trash_folder(&w));
    for (i, path) in paths.iter().enumerate() {
        let at = std::time::SystemTime::now() - Duration::from_secs(100 - i as u64);
        trash::put(&w.home.join(path), &roots, at).unwrap();
    }
    w.run(Cmd::Go(Place::Trash));
    w
}

fn labels(items: &[menu::MenuItem]) -> Vec<String> {
    let label = |item: &menu::MenuItem| match item {
        menu::MenuItem::Cmd { label, enabled, .. } => format!("{label}{}", if *enabled { "" } else { " (off)" }),
        menu::MenuItem::App { name, .. } => name.clone(),
        menu::MenuItem::Separator => "-".into(),
        menu::MenuItem::Sub(label, _) => format!("{label} ▸"),
    };
    items.iter().map(label).collect()
}

#[test]
fn what_was_deleted_last_is_first_and_goes_back_to_where_it_was() {
    let mut w = trashed("trash-view", &["a.txt", "sub/deep", "sub/f.txt"]);
    // The folders' own order and view are left alone.
    assert_eq!((w.names(), w.app.tabs.pane().view), (vec!["f.txt".into(), "deep".into(), "a.txt".into()], View::List));
    let from = w.home.join("sub").display().to_string();
    assert!(w.find("From").is_some() && w.find("Deleted").is_some());
    assert!(w.labels.iter().any(|(label, _)| label.starts_with(&format!("f.txt, {from}, "))), "{:?}", w.labels);

    // The button is the selection's: with none it does nothing.
    w.click("Restore", PointerButton::Primary, NONE);
    assert_eq!(w.app.jobs.len(), 0);
    select(&mut w, &["f.txt", "deep"]);
    w.click("Restore", PointerButton::Primary, NONE);
    lists(&mut w, &["a.txt"]);
    assert_eq!((said(&w), w.app.offers_undo, held(&w)), ("Restored 2 items", true, (1, 1)));
    assert!(w.home.join("sub/f.txt").is_file() && w.home.join("sub/deep").is_dir());
    // Undone, they are in the Trash again, and it shows them.
    w.press(CTRL, Key::Z);
    until(&mut w, "both are back in the Trash", |app| app.running() == 0 && app.tabs.pane().entries().len() == 3);
    assert!(!w.home.join("sub/f.txt").exists());

    // Undo of a trash, from the folder it came from.
    w.run(Cmd::Home);
    w.run(Cmd::NewFile(None));
    lists(&mut w, &["sub", "New file"]);
    w.press(NONE, Key::Escape);
    select(&mut w, &["New file"]);
    w.press(NONE, Key::Delete);
    lists(&mut w, &["sub"]);
    w.press(CTRL, Key::Z);
    lists(&mut w, &["sub", "New file"]);
}

#[test]
fn what_is_at_the_old_place_by_now_is_asked_about() {
    let mut w = trashed("trash-conflict", &["a.txt"]);
    fs::write(w.home.join("a.txt"), "new").unwrap();
    for (button, left, texts) in [("Skip", 1, vec!["new"]), ("Keep both", 0, vec!["new", ""])] {
        select(&mut w, &["a.txt"]);
        w.run(Cmd::Restore);
        asks(&mut w);
        assert_eq!(question(&w), "“a.txt” is already in “home”");
        w.click(button, PointerButton::Primary, NONE);
        ends(&mut w);
        assert_eq!((w.names().len(), held(&w)), (left, (left, left)), "{button}");
        let there: Vec<String> = ["a.txt", "a 2.txt"].iter().filter_map(|name| fs::read_to_string(w.home.join(name)).ok()).collect();
        assert_eq!(there, texts, "{button}");
    }
}

#[test]
fn deleting_there_is_for_good_and_asked_first() {
    let mut w = trashed("trash-delete", &["a.txt", "sub"]);
    fs::write(w.home.join("a.txt"), "another").unwrap();
    trash::put(&w.home.join("a.txt"), &trash::Roots::of(&w.app.roots), std::time::SystemTime::now()).unwrap();
    // Told by the watcher: nothing was asked for.
    until(&mut w, "it is listed", |app| app.tabs.pane().entries().len() == 3);
    assert_eq!(w.names(), ["a.txt", "sub", "a.txt"]);
    // By the name it had, not the one it has in the Trash; and Enter gives it up.
    w.app.tabs.pane_mut().click(0, Default::default());
    for (mods, key) in [(NONE, Key::Delete), (SHIFT, Key::Delete)] {
        w.press(mods, key);
        asks(&mut w);
        assert_eq!(question(&w), "Delete “a.txt” for good?");
        w.press(NONE, Key::Enter);
        assert_eq!((w.app.jobs.len(), held(&w)), (0, (3, 3)));
    }
    w.press(NONE, Key::Delete);
    asks(&mut w);
    w.click("Delete", PointerButton::Primary, NONE);
    lists(&mut w, &["sub", "a.txt"]);
    // The record went with it, and there is no undo.
    assert_eq!((held(&w), said(&w), w.app.undo.len()), ((2, 2), "Deleted “a.txt”", 0));
    assert_eq!(fs::read_to_string(trash_folder(&w).join("files/a.txt")).unwrap(), "", "the other of that name stays");
}

#[test]
fn emptying_says_how_many_and_takes_what_is_not_listed_too() {
    let mut w = trashed("trash-empty", &["a.txt", "sub/f.txt"]);
    let trash = trash_folder(&w);
    fs::write(trash.join("files/stray"), "").unwrap();
    fs::write(trash.join("info/alone.trashinfo"), "").unwrap();
    until(&mut w, "it is counted", |app| app.trash_count == 4);
    assert_eq!(w.names().len(), 2);
    assert!(w.find("2 more items can't be restored: Empty Trash deletes them too").is_some());
    w.click("Empty Trash", PointerButton::Primary, NONE);
    asks(&mut w);
    assert_eq!(question(&w), "Delete 4 items in the Trash for good?");
    // What comes while it is asked is not among them.
    trash::put(&w.home.join("sub"), &trash::Roots::of(&w.app.roots), std::time::SystemTime::now()).unwrap();
    // The button of the strip under the sheet has the same name.
    let yes = *w.labels_named("Empty Trash").iter().max_by_key(|rect| rect.top() as i32).unwrap();
    w.click_at(yes.center(), PointerButton::Primary, NONE);
    lists(&mut w, &["sub"]);
    assert_eq!((held(&w), said(&w)), ((1, 1), "Emptied Trash"));
    // Without the question, if that is how it is set; from any place, as a command.
    w.app.settings.confirm_empty = false;
    w.run(Cmd::Home);
    w.run(Cmd::EmptyTrash);
    until(&mut w, "it is empty", |app| app.trash_count == 0 && app.running() == 0);
    assert_eq!((held(&w), w.app.sheet.is_none()), ((0, 0), true));
    w.run(Cmd::EmptyTrash);
    until(&mut w, "it says so", |app| app.said.as_ref().is_some_and(|(what, _)| what == "The Trash is empty"));
    w.run(Cmd::Go(Place::Trash));
    assert_eq!((w.names(), w.app.tabs.pane().error()), (vec![], None));
}

#[test]
fn what_is_in_the_trash_is_not_changed() {
    let mut w = trashed("trash-read-only", &["a.txt", "sub"]);
    let sort = ["Select all", "Select matching…", "-", "Sort by ▸", "Group by ▸"];
    assert_eq!(labels(&menu::context(&w.app, false)), [&["Empty Trash", "-"][..], &sort].concat());
    let main = |w: &Window| labels(&menu::main(&w.app)).contains(&"New folder".to_string());
    assert!(!main(&w));
    select(&mut w, &["a.txt"]);
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Quick Look", "-", "Copy", "Copy path", "-", "Copy to…", "-", "Restore", "Delete…", "-", "Properties"]);
    w.press(NONE, Key::Enter);
    assert_eq!(said(&w), "Restore it to open it");
    let refused = [Cmd::NewFolder, Cmd::NewFile(None), Cmd::NewFolderWithSelection, Cmd::Rename, Cmd::Duplicate, Cmd::MakeLink, Cmd::MoveToOther, Cmd::Cut, Cmd::Paste, Cmd::Compress, Cmd::ExtractHere];
    let refuses = |w: &mut Window, cmds: &[Cmd]| {
        for cmd in cmds {
            w.app.said = None;
            w.run(cmd.clone());
            assert_eq!((said(w), w.app.jobs.len(), w.app.sheet.is_none(), ops::typed(w)), ("What is in the Trash can't be changed: restore it first", 0, true, None), "{cmd:?}");
        }
    };
    refuses(&mut w, &refused);

    // A trashed folder is opened, by its real path, and only looked at: there nothing is deleted either.
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Enter);
    assert_eq!((w.names(), w.app.tabs.pane().place()), (vec!["deep".into(), "f.txt".into()], &Place::Folder(trash_folder(&w).join("files/sub"))));
    assert!(!main(&w) && w.find("Restore").is_none());
    let mark = "Add to bookmarks (off)".to_string();
    assert!(labels(&menu::main(&w.app)).contains(&mark));
    select(&mut w, &["deep"]);
    assert!(labels(&menu::main(&w.app)).contains(&mark));
    w.run(Cmd::Bookmark);
    assert_eq!((said(&w), w.bookmarks()), ("What is in the Trash can't be a bookmark", String::new()));
    assert_eq!(labels(&menu::context(&w.app, false)), [&sort[..], &["-", "Properties"]].concat());
    select(&mut w, &["f.txt"]);
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open with ▸", "Quick Look", "-", "Copy", "Copy path", "-", "Copy to…", "E-mail…", "-", "Properties"]);
    refuses(&mut w, &refused);
    refuses(&mut w, &[Cmd::Trash, Cmd::Delete]);
    assert!(w.app.jobs.is_empty() && trash_folder(&w).join("files/sub/f.txt").is_file());
    // Deleted by another program, it leads to the Trash, not to the folder that keeps what is in it.
    fs::remove_dir_all(trash_folder(&w).join("files/sub")).unwrap();
    until(&mut w, "the Trash is shown", |app| *app.tabs.pane().place() == Place::Trash && !app.tabs.pane().loading());
}

#[test]
fn what_a_search_finds_in_the_trash_is_not_changed_either() {
    let mut w = Window::new("trash-found", &[]);
    // A Trash in the folder searched, as the home folder has it.
    let folder = w.home.join("sub/Trash");
    w.app.trash_home = folder.clone();
    let roots = trash::Roots { home: folder.clone(), ..trash::Roots::of(&w.app.roots) };
    trash::put(&w.home.join("a.txt"), &roots, std::time::SystemTime::now()).unwrap();
    fs::write(w.home.join("sub/other.txt"), "").unwrap();
    super::merged::look_for(&mut w, "txt");
    select(&mut w, &["a.txt", "other.txt"]);
    for cmd in [Cmd::Delete, Cmd::Trash, Cmd::Rename, Cmd::Cut, Cmd::MoveToOther] {
        w.app.said = None;
        w.run(cmd.clone());
        assert_eq!((said(&w), w.app.jobs.len(), w.app.sheet.is_none()), ("What is in the Trash can't be changed: restore it first", 0, true), "{cmd:?}");
    }
    let menu = labels(&menu::context(&w.app, true));
    assert!(menu.contains(&"Copy".to_string()) && !menu.iter().any(|label| ["Cut", "Rename", "Rename…", "Delete…", "Move to Trash"].contains(&label.as_str())), "{menu:?}");
    // What is beside it is as anywhere.
    select(&mut w, &["other.txt"]);
    w.run(Cmd::Delete);
    asks(&mut w);
    assert_eq!(question(&w), "Delete “other.txt” for good?");
}

#[test]
fn a_copy_out_of_the_trash_has_the_name_it_had() {
    let mut w = trashed("trash-copy", &["a.txt"]);
    fs::write(w.home.join("a.txt"), "second").unwrap();
    trash::put(&w.home.join("a.txt"), &trash::Roots::of(&w.app.roots), std::time::SystemTime::now()).unwrap();
    until(&mut w, "both are listed", |app| app.tabs.pane().entries().len() == 2);
    w.run(Cmd::Split);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.run(Cmd::OtherPane);
    w.app.tabs.pane_mut().click(0, Default::default());
    assert!(labels(&menu::context(&w.app, true)).contains(&"Copy to the other pane".to_string()));
    w.run(Cmd::CopyToOther);
    ends(&mut w);
    assert_eq!((fs::read_to_string(w.home.join("sub/a.txt")).unwrap(), held(&w)), ("second".into(), (2, 2)));
    // Into a trashed folder nothing is copied.
    fs::create_dir(trash_folder(&w).join("files/stray")).unwrap();
    w.run(Cmd::Go(Place::Folder(w.home.clone())));
    w.run(Cmd::OtherPane);
    w.run(Cmd::Go(Place::Folder(trash_folder(&w).join("files/stray"))));
    w.run(Cmd::OtherPane);
    select(&mut w, &["sub"]);
    assert!(!labels(&menu::context(&w.app, true)).iter().any(|label| label.contains("other pane") && label != "Open in the other pane"));
    w.run(Cmd::CopyToOther);
    assert_eq!(w.app.jobs.len(), 0);
    // By the clipboard, as anywhere.
    w.run(Cmd::Go(Place::Trash));
    w.app.tabs.pane_mut().click(0, Default::default());
    w.press(CTRL, Key::C);
    w.wait(|app| app.pasteable);
}

#[test]
fn the_sidebar_knows_whether_there_is_anything_in_it() {
    let mut w = Window::new("trash-icon", &[]);
    assert_eq!(w.app.trash_count, 0);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Delete);
    until(&mut w, "its own is known", |app| app.running() == 0 && app.trash_count == 1);
    w.settle();
    // By another program, both ways.
    let roots = trash::Roots::of(&w.app.roots);
    let item = trash::put(&w.home.join("sub"), &roots, std::time::SystemTime::now()).unwrap();
    until(&mut w, "it is told of one more", |app| app.trash_count == 2);
    trash::remove(&item, &mut |_| true).unwrap();
    trash::remove(&trash::list(&roots)[0], &mut |_| true).unwrap();
    until(&mut w, "it is told that it is empty", |app| app.trash_count == 0);
}

#[test]
fn keys_typed_for_a_name_do_not_empty_the_trash() {
    let mut w = trashed("trash-typed", &["a.txt"]);
    fs::write(w.home.join("b.txt"), "").unwrap();
    w.run(Cmd::Home);
    super::ops::select(&mut w, &["sub"]);
    // Empty Trash; the worker looks through every trash first, and meanwhile a name is begun.
    w.app.run(Cmd::EmptyTrash);
    w.press(NONE, Key::F2);
    std::thread::sleep(Duration::from_millis(200));
    w.settle();
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
    // Tab is "the next name", and Space is typed into that: neither is for a question that came by itself.
    w.press(NONE, Key::Tab);
    w.type_text(" ");
    w.press(NONE, Key::Space);
    assert_eq!((question(&w), held(&w), w.app.running()), (String::new(), (1, 1), 0));
    assert!(w.app.tabs.pane().renaming.is_some());
    // The name given up, the question comes; and while keys are still pressed it takes none of them for an answer.
    w.press(NONE, Key::Escape);
    until(&mut w, "it is asked", |app| app.sheet.is_some());
    for _ in 0..12 {
        w.press(NONE, Key::Tab);
        w.press(NONE, Key::Space);
        w.press(NONE, Key::Enter);
    }
    assert_eq!((question(&w), held(&w)), ("Delete 1 item in the Trash for good?".into(), (1, 1)));
    // Left alone for a moment, it takes its keys: the first that Tab reaches is the one that gives it up.
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Space);
    assert_eq!((question(&w), held(&w), w.app.running()), (String::new(), (1, 1), 0));
}

#[test]
fn a_question_to_empty_the_trash_takes_no_other_s_place_and_enter_gives_it_up() {
    let mut w = trashed("trash-late", &["a.txt"]);
    // Another question is open when the worker has looked through the Trash: it stays, and that is said.
    w.app.tabs.pane_mut().click(0, Default::default());
    w.app.run(Cmd::EmptyTrash);
    w.app.run(Cmd::Delete);
    until(&mut w, "it is said", |app| app.said.as_ref().is_some_and(|(what, _)| what.starts_with("The Trash was not emptied")));
    assert_eq!(question(&w), "Delete “a.txt” for good?");
    asks(&mut w);
    w.press(NONE, Key::Escape);
    assert_eq!(question(&w), "");
    // Asked, Enter is not a yes.
    w.run(Cmd::EmptyTrash);
    asks(&mut w);
    assert_eq!(question(&w), "Delete 1 item in the Trash for good?");
    w.press(NONE, Key::Enter);
    assert_eq!((question(&w), held(&w), w.app.running()), (String::new(), (1, 1), 0));
}

/// A folder of five files in the Trash, and one on another file system that has a file of the third's name already: what
/// takes the folder there asks about it, and runs for as long as it is not answered.
fn taken_far(tag: &str) -> Option<(Window, Item, Dir)> {
    let shm = crate::tests::elsewhere()?;
    let far = Dir(shm.join(format!("file-explorer-ui-{tag}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&far.0);
    fs::create_dir_all(far.0.join("big")).unwrap();
    fs::write(far.0.join("big/3"), "in the way").unwrap();
    let mut w = Window::new(tag, &[]);
    fs::create_dir(w.home.join("big")).unwrap();
    for name in ["1", "2", "3", "4", "5"] {
        fs::write(w.home.join("big").join(name), name).unwrap();
    }
    let item = trash::put(&w.home.join("big"), &trash::Roots::of(&w.app.roots), std::time::SystemTime::now()).unwrap();
    w.run(Cmd::Go(Place::Trash));
    let to = Item { original: far.0.join("big"), ..item };
    Some((w, to, far))
}

/// The first question is whether to merge the two folders; then it stands at the third file.
fn to_the_third(w: &mut Window) {
    until(w, "the job asks", |app| app.jobs.iter().any(|row| row.asks().is_some()));
    w.app.jobs.iter().filter(|row| row.asks().is_some()).for_each(|row| row.job.answer(Answer::Replace, true));
    until(w, "it asks about the file", |app| app.jobs.iter().any(|row| matches!(row.asks(), Some(Question::Conflict { merge: false, .. }))));
}

#[test]
fn nothing_is_deleted_from_the_trash_while_a_job_takes_things_out_of_it() {
    for (tag, op, wait) in [
        ("trash-restoring", Op::Restore as fn(_) -> Op, "Wait until “Restoring “big”” has finished"),
        ("trash-copying", Op::CopyOut, "Wait until “Copying “big”” has finished"),
        // Copy and Paste, and what is copied out of a trashed folder that is looked into.
        ("trash-pasting", |items: Vec<Item>| Op::Copy(items.into_iter().map(|item| (item.file, item.original)).collect()), "Wait until “Copying “big”” has finished"),
    ] {
        let Some((mut w, to, far)) = taken_far(tag) else { return };
        // Asked about before the job began: answered with yes, it is not done.
        let item = Item { original: w.home.join("big"), ..to.clone() };
        for delete in [Op::DeleteTrashed(vec![item.clone()]), Op::EmptyTrash(vec![item])] {
            w.app.open(Sheet::Confirm(sheets::Confirm { title: "Sure?".into(), detail: "", no: "Cancel", yes: "Yes", enter_is_yes: false, then: sheets::Then::Start(delete) }));
            asks(&mut w);
            if w.app.running() == 0 {
                w.app.start(op(vec![to.clone()]));
            }
            w.click("Yes", PointerButton::Primary, NONE);
            assert_eq!((said(&w), w.app.running(), held(&w)), (wait, 1, (1, 1)), "{tag}");
            w.app.sheet = None;
        }
        to_the_third(&mut w);
        w.app.sheet = None;
        // The commands do not even ask, and the one that is set not to ask does nothing.
        w.app.jobs[0].job.set_paused(true);
        w.app.tabs.pane_mut().click(0, Default::default());
        for (cmd, confirm) in [(Cmd::Delete, true), (Cmd::EmptyTrash, true), (Cmd::EmptyTrash, false)] {
            (w.app.said, w.app.settings.confirm_empty) = (None, confirm);
            w.app.run(cmd);
            until(&mut w, "it is refused", |app| app.said.is_some());
            assert_eq!((said(&w), w.app.running()), (wait, 1), "{tag}");
            assert!(!matches!(w.app.sheet, Some(Sheet::Confirm(_))), "{tag}");
        }
        w.app.jobs[0].job.set_paused(false);
        w.app.jobs[0].job.answer(Answer::Replace, true);
        ends(&mut w);
        let there: Vec<String> = ["1", "2", "3", "4", "5"].iter().map(|name| fs::read_to_string(far.0.join("big").join(name)).unwrap_or_default()).collect();
        assert_eq!(there, ["1", "2", "3", "4", "5"], "{tag}");
        // And then it is emptied as ever.
        w.app.settings.confirm_empty = false;
        w.run(Cmd::EmptyTrash);
        until(&mut w, "it is empty", |app| app.trash_count == 0 && app.running() == 0);
        assert_eq!(held(&w), (0, 0), "{tag}");
    }
}

#[test]
fn nothing_is_taken_out_of_the_trash_while_a_job_deletes_there() {
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        return; // root can delete what the job is to ask about
    }
    let mut w = trashed("trash-deleting", &["sub"]);
    // What undoes a move to the Trash is a restore.
    w.run(Cmd::Home);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Delete);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), held(&w)), (1, (2, 2)));
    w.run(Cmd::Go(Place::Trash));
    let items = trash::list(&trash::Roots::of(&w.app.roots));
    let files = trash_folder(&w).join("files");
    for (delete, wait) in [(Op::EmptyTrash as fn(_) -> Op, "Wait until “Emptying Trash” has finished"), (Op::DeleteTrashed, "Wait until “Deleting 2 items” has finished")] {
        fs::set_permissions(&files, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
        w.app.start(delete(items.clone()));
        until(&mut w, "the job asks", |app| app.jobs[0].asks().is_some());
        w.app.jobs[0].job.set_paused(true);
        for op in [Op::Restore(items.clone()), Op::CopyOut(items.clone())] {
            w.app.said = None;
            assert_eq!((w.app.start(op), said(&w)), (0, wait));
        }
        // Nor does a second job delete there, and that is said before it is asked about.
        w.app.tabs.pane_mut().click(0, Default::default());
        for cmd in [Cmd::Delete, Cmd::EmptyTrash] {
            w.app.said = None;
            w.app.run(cmd);
            until(&mut w, "it is refused", |app| app.said.is_some());
            assert_eq!((said(&w), w.app.running(), matches!(w.app.sheet, Some(Sheet::Confirm(_)))), ("Wait until what is being deleted has gone", 1, false));
        }
        // An undo that is refused is still to be undone.
        w.app.said = None;
        w.app.undo();
        assert_eq!((said(&w), w.app.undo.len(), w.app.running()), ("Wait until what is being deleted in the Trash is gone", 1, 1));
        fs::set_permissions(&files, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        w.app.jobs[0].job.cancel();
        ends(&mut w);
    }
    w.app.undo();
    ends(&mut w);
    assert!(w.home.join("a.txt").is_file());
}

#[test]
fn nothing_is_deleted_that_a_job_still_copies_or_moves() {
    let Some((mut w, _, far)) = taken_far("delete-moving") else { return };
    w.run(Cmd::Home);
    fs::create_dir(w.home.join("big")).unwrap();
    for name in ["1", "3", "5"] {
        fs::write(w.home.join("big").join(name), name).unwrap();
    }
    let big = w.home.join("big");
    w.app.start(Op::Move(vec![(big.clone(), far.0.join("big"))]));
    to_the_third(&mut w);
    w.app.jobs[0].job.set_paused(true);
    w.app.sheet = None;
    // It, what is in it, and what it is in.
    for path in [big.clone(), big.join("5"), w.home.clone()] {
        for delete in [Op::Delete as fn(_) -> Op, Op::Trash] {
            w.app.said = None;
            assert_eq!((w.app.start(delete(vec![path.clone()])), said(&w)), (0, "Wait until “Moving “big”” has finished"), "{path:?}");
        }
    }
    // Anything else goes, and a name in it is changed as ever.
    assert_ne!(w.app.start(Op::Delete(vec![w.home.join("a.txt")])), 0);
    w.app.jobs[0].job.set_paused(false);
    w.app.jobs[0].job.answer(Answer::Replace, true);
    ends(&mut w);
    assert_eq!((fs::read_to_string(far.0.join("big/5")).unwrap(), big.exists(), w.home.join("a.txt").exists()), ("5".into(), false, false));
}
