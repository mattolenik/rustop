//! The operations in the window, against real folders: the commands, the sheets that ask, the strip,
//! undo and redo, and renaming in place.

use super::*;
use crate::ops::{Op, Question};
use crate::pane::Mods;
use sheets::Sheet;

const SHIFT: Modifiers = Modifiers::SHIFT;

/// The names listed in the pane with the focus.
fn listed(app: &App) -> Vec<String> {
    app.tabs.pane().entries().iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
}

/// Draws frames until `met`: each takes what the worker and the jobs have to say.
pub(super) fn until(w: &mut Window, what: &str, met: impl Fn(&App) -> bool) {
    for _ in 0..2000 {
        w.draw(Vec::new(), NONE);
        if met(&w.app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("never: {what}; {:?} {:?}", listed(&w.app), w.app.said);
}

/// A moment passes: a sheet that has just come takes no answer before that.
fn ready(w: &mut Window) {
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
}

/// Until a sheet is over the window, and takes answers.
pub(super) fn asks(w: &mut Window) {
    until(w, "a sheet comes", |app| app.sheet.is_some());
    ready(w);
}

/// Until no job runs and the folder shown has these names, in this order.
pub(super) fn lists(w: &mut Window, names: &[&str]) {
    until(w, &format!("{names:?} listed"), |app| app.running() == 0 && listed(app) == names);
    w.draw(Vec::new(), NONE);
}

/// Until every job has ended, and what they changed is listed: a frame after the listing came.
pub(super) fn ends(w: &mut Window) {
    until(w, "the jobs end", |app| app.running() == 0);
    std::thread::sleep(Duration::from_millis(50));
    w.settle();
    w.draw(Vec::new(), NONE);
}

/// Selects exactly these names in the pane with the focus.
pub(super) fn select(w: &mut Window, names: &[&str]) {
    let pane = w.app.tabs.pane_mut();
    pane.select_none();
    for name in names {
        let i = pane.entries().iter().position(|e| e.name == *name).unwrap_or_else(|| panic!("no {name}"));
        pane.click(i, Mods { ctrl: true, shift: false });
    }
}

/// A second passes without a key: until then what is typed is dropped after a name was refused, and after a field
/// went away under the keys.
pub(super) fn pause(w: &mut Window) {
    if let Some(at) = w.app.keys.clock.as_mut().and_then(|clock| clock.dropped.as_mut()) {
        *at = at.checked_sub(Duration::from_secs(1)).unwrap();
    }
    w.draw(Vec::new(), NONE);
}

/// What is typed in the field over a name, if there is one.
pub(super) fn typed(w: &Window) -> Option<&str> {
    w.app.tabs.pane().renaming.as_ref().map(|renaming| renaming.text.as_str())
}

fn in_trash(w: &Window) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(w.home.parent().unwrap().join("Trash/files")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// What the sheet over the window asks.
fn sheet(w: &Window) -> Option<String> {
    // (Over whatever sheet it lies, the question before closing is what is seen.)
    if w.app.asks_to_close() {
        let question = w.app.stop_question();
        return Some(format!("{} {}", question.title, question.detail));
    }
    match w.app.sheet.as_ref()? {
        Sheet::Confirm(confirm) => Some(format!("{} {}", confirm.title, confirm.detail).trim().into()),
        Sheet::Asked(asked) => Some(asked.title()),
        Sheet::RenameMany(many) => Some(many.summary().0),
        Sheet::Pattern(pattern) => Some(format!("Select matching {pattern}")),
        Sheet::Unlock(unlock) => Some(format!("{} is locked", unlock.volume.name)),
        Sheet::Compress(compress) => Some(format!("Compress into {}", compress.name)),
        Sheet::Properties(of) => Some(format!("{:?}", of.lines())),
        Sheet::Settings(_) => Some("Settings".into()),
    }
}

#[test]
fn a_new_folder_is_made_selected_and_put_into_rename() {
    let mut w = Window::new("new-folder", &[]);
    w.press(CTRL_SHIFT, Key::N);
    lists(&mut w, &["New folder", "sub", "a.txt"]);
    until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
    assert_eq!((w.shown(), typed(&w), said(&w)), (at("", &["New folder"]), Some("New folder"), "Made “New folder”"));
    // All of a folder's name is selected: what is typed takes its place.
    w.type_text("docs.d");
    w.press(NONE, Key::Enter);
    lists(&mut w, &["docs.d", "sub", "a.txt"]);
    assert_eq!((w.shown(), typed(&w), said(&w)), (at("", &["docs.d"]), None, "Renamed “New folder” to “docs.d”"));
    // The next one has the next free name, by what is listed; Escape leaves it its name.
    fs::create_dir(w.home.join("New folder")).unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 4);
    w.run(Cmd::NewFolder);
    until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
    assert_eq!(typed(&w), Some("New folder 2"));
    w.press(NONE, Key::Escape);
    assert_eq!((typed(&w), w.home.join("New folder 2").is_dir(), w.shown().1), (None, true, vec!["New folder 2".to_string()]));
    fs::remove_dir(w.home.join("New folder")).unwrap();

    // Undo, one at a time and the last first: the folder to the Trash, never deleted; the name back; the first folder.
    w.press(CTRL, Key::Z);
    until(&mut w, "the folder is trashed", |app| app.running() == 0 && !app.roots.home.join("New folder 2").exists());
    assert_eq!((in_trash(&w), said(&w)), (vec!["New folder 2".to_string()], "Undone: moved “New folder 2” to Trash"));
    w.press(CTRL, Key::Z);
    until(&mut w, "the name is back", |app| app.running() == 0 && !app.roots.home.join("docs.d").exists());
    assert_eq!((w.home.join("New folder").is_dir(), said(&w)), (true, "Undone: renamed “docs.d” to “New folder”"));
    // Done again: the name, and the folder out of the Trash.
    w.press(CTRL_SHIFT, Key::Z);
    until(&mut w, "renamed again", |app| app.running() == 0 && app.roots.home.join("docs.d").is_dir());
    w.press(CTRL, Key::Y);
    until(&mut w, "the folder is back", |app| app.running() == 0 && app.roots.home.join("New folder 2").is_dir());
    assert_eq!((in_trash(&w), said(&w)), (vec![], "Redone: restored “New folder 2”"));
    w.press(CTRL, Key::Y);
    assert_eq!(said(&w), "Nothing to redo");
    // A new operation, and what was undone can no longer be done again.
    w.press(CTRL, Key::Z);
    until(&mut w, "the folder is trashed again", |app| app.running() == 0 && !app.roots.home.join("New folder 2").exists());
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (2, 1));
    w.run(Cmd::NewFile(None));
    until(&mut w, "a file is made", |app| app.running() == 0 && app.roots.home.join("New file").is_file());
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (3, 0));
}

#[test]
fn a_name_is_changed_in_place() {
    let mut w = Window::new("rename", &[]);
    for name in ["b.tar.gz", "c.txt"] {
        fs::write(w.home.join(name), name).unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 4);
    w.draw(Vec::new(), NONE);
    // Of several, none: that is a sheet's.
    select(&mut w, &["a.txt", "c.txt"]);
    w.press(NONE, Key::F2);
    assert_eq!((typed(&w), sheet(&w).as_deref()), (None, Some("0 of 2 get another name")));
    ready(&mut w);
    w.press(NONE, Key::Escape);

    // The name up to its extension is selected, so typing leaves the extension.
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    assert_eq!(typed(&w), Some("a.txt"));
    w.type_text("one");
    assert_eq!(typed(&w), Some("one.txt"));
    // The keys are the field's: no letter finds a name, Delete trashes nothing, and Escape leaves the name as it was.
    w.press(NONE, Key::Home);
    w.press(NONE, Key::Delete);
    assert_eq!((typed(&w), w.shown()), (Some("ne.txt"), at("", &["a.txt"])));
    w.press(NONE, Key::Escape);
    assert_eq!((typed(&w), w.home.join("a.txt").is_file(), w.shown()), (None, true, at("", &["a.txt"])));

    // A name that cannot be, and one that is taken: said under the field, which stays with what was typed.
    w.press(NONE, Key::F2);
    for (text, error) in [("x/y", "A name can't have a “/” in it"), ("c", "“c.txt” is taken")] {
        w.type_text(text);
        w.press(NONE, Key::Enter);
        let renaming = w.app.tabs.pane().renaming.clone().unwrap();
        assert_eq!((renaming.text, renaming.error.as_deref()), (format!("{text}.txt"), Some(error)));
        assert_eq!((listed(&w.app), w.app.running()), (vec!["sub", "a.txt", "b.tar.gz", "c.txt"].into_iter().map(String::from).collect::<Vec<_>>(), 0));
        // It still has the keyboard, and typing takes the error away: once a second has passed, since what is typed
        // on at once was typed before the refusal could be seen, and is dropped.
        w.type_text("q");
        assert_eq!(typed(&w), Some(format!("{text}.txt").as_str()));
        pause(&mut w);
        w.press(CTRL, Key::A);
        w.type_text("a");
        let renaming = w.app.tabs.pane().renaming.clone().unwrap();
        assert_eq!((renaming.text.as_str(), renaming.error), ("a", None));
        w.press(NONE, Key::Backspace);
        w.type_text("a.txt");
        w.press(NONE, Key::Home);
        w.draw(vec![Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: SHIFT }], SHIFT);
        w.draw(Vec::new(), NONE);
    }
    // An empty one, too.
    w.press(CTRL, Key::A);
    w.press(NONE, Key::Backspace);
    w.press(NONE, Key::Enter);
    assert_eq!((typed(&w), w.app.tabs.pane().renaming.as_ref().unwrap().error.as_deref()), (Some(""), Some("A name can't be empty")));

    // Enter renames, and the item is selected under its new name; `.tar.gz` is one extension.
    pause(&mut w);
    w.type_text("one.txt");
    w.press(NONE, Key::Enter);
    lists(&mut w, &["sub", "b.tar.gz", "c.txt", "one.txt"]);
    assert_eq!((typed(&w), w.shown()), (None, at("", &["one.txt"])));
    select(&mut w, &["b.tar.gz"]);
    w.press(NONE, Key::F2);
    w.type_text("two");
    // Tab renames and goes on to the next item, as they were in order then; Shift+Tab to the one before.
    w.press(NONE, Key::Tab);
    until(&mut w, "the next one is in rename", |app| app.running() == 0 && app.tabs.pane().renaming.as_ref().is_some_and(|r| r.path.ends_with("c.txt")));
    assert!(w.home.join("two.tar.gz").is_file());
    w.draw(Vec::new(), NONE);
    w.type_text("three");
    w.press(SHIFT, Key::Tab);
    until(&mut w, "the one before is in rename", |app| app.running() == 0 && renames(app, "sub"));
    assert_eq!((w.home.join("three.txt").is_file(), w.shown().1), (true, vec!["sub".to_string()]));
    // Left as it is, nothing is renamed, and Tab still goes on; after the last there is no next.
    lists(&mut w, &["sub", "one.txt", "three.txt", "two.tar.gz"]);
    for next in ["one.txt", "three.txt", "two.tar.gz"] {
        w.press(NONE, Key::Tab);
        assert!(w.app.running() == 0 && renames(&w.app, next), "{next}: {:?}", typed(&w));
        w.draw(Vec::new(), NONE); // the frame that a new field asks for
    }
    w.press(NONE, Key::Tab);
    assert_eq!((typed(&w), w.app.undo.len(), w.shown().1), (None, 3, vec!["two.tar.gz".to_string()]));

    // A click elsewhere renames. (F2 asks for a name also straight after Tab on the last item.)
    select(&mut w, &["one.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("clicked");
    let elsewhere = w.app.panes[0].center() + vec2(0.0, 150.0);
    w.click_at(elsewhere, PointerButton::Primary, NONE);
    until(&mut w, "renamed by the click", |app| app.running() == 0 && app.roots.home.join("clicked.txt").is_file());
    assert_eq!(typed(&w), None);

    // A click in the other pane renames too, and that pane has the focus then.
    w.run(Cmd::Split);
    select(&mut w, &["clicked.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("left");
    let other = w.app.panes[1].center() + vec2(0.0, 150.0);
    w.click_at(other, PointerButton::Primary, NONE);
    until(&mut w, "renamed by the click in the other pane", |app| app.running() == 0 && app.roots.home.join("left.txt").is_file());
    assert_eq!((w.app.tabs.shown().focused, w.app.tabs.shown().panes[0].renaming.is_none()), (1, true));
    w.run(Cmd::Split);
    until(&mut w, "one pane again", |app| app.tabs.pane().entries().iter().any(|e| e.name == "left.txt"));

    // A name that is no text is shown by a likeness: left as that, it keeps its bytes; and it can be given another.
    use std::os::unix::ffi::OsStrExt;
    let odd = w.home.join(std::ffi::OsStr::from_bytes(b"\xff-odd\n%.txt"));
    fs::write(&odd, "odd").unwrap();
    until(&mut w, "the odd one is listed", |app| app.tabs.pane().entries().len() == 5);
    let i = w.app.tabs.pane().entries().iter().position(|e| e.path == odd).unwrap();
    w.app.tabs.pane_mut().click(i, Mods::default());
    w.press(NONE, Key::F2);
    w.press(NONE, Key::Enter);
    assert_eq!((typed(&w), w.app.running(), odd.is_file()), (None, 0, true));
    w.press(NONE, Key::F2);
    w.type_text("-even");
    w.press(NONE, Key::Enter);
    until(&mut w, "the odd one is renamed", |app| app.running() == 0 && app.roots.home.join("-even.txt").is_file());
    assert_eq!((odd.exists(), fs::read_to_string(w.home.join("-even.txt")).unwrap()), (false, "odd".to_string()));
}

/// Whether this item's name is being changed.
fn renames(app: &App, name: &str) -> bool {
    app.tabs.pane().renaming.as_ref().is_some_and(|renaming| renaming.path.ends_with(name))
}

#[test]
fn duplicates_links_the_trash_and_deleting() {
    let mut w = Window::new("beside", &["sub"]);
    fs::write(w.home.join("sub/f.txt"), "f").unwrap();
    select(&mut w, &["f.txt"]);
    w.press(CTRL_SHIFT, Key::D);
    lists(&mut w, &["deep", "f copy.txt", "f.txt"]);
    assert_eq!((w.shown(), said(&w)), (at("sub", &["f copy.txt"]), "Copied “f.txt” as “f copy.txt”"));
    // The status row ends in "Undo" while it says so, which takes the copy back; what it says then has none.
    w.click("Undo", PointerButton::Primary, NONE);
    lists(&mut w, &["deep", "f.txt"]);
    assert_eq!((in_trash(&w), said(&w)), (vec!["f copy.txt".to_string()], "Undone: moved “f copy.txt” to Trash"));
    assert_eq!(w.find("Undo"), None);
    w.press(CTRL_SHIFT, Key::Z);
    lists(&mut w, &["deep", "f copy.txt", "f.txt"]);
    select(&mut w, &["deep", "f.txt"]);
    w.run(Cmd::MakeLink);
    lists(&mut w, &["deep", "deep link", "f copy.txt", "f link.txt", "f.txt"]);
    assert_eq!((w.shown(), said(&w)), (at("sub", &["deep link", "f link.txt"]), "Linked 2 items"));
    assert_eq!(fs::read_link(w.home.join("sub/f link.txt")).unwrap(), w.home.join("sub/f.txt"));

    // Delete: to the Trash, with nothing asked. Undo brings both back, selected; Redo trashes them again.
    w.press(NONE, Key::Delete);
    lists(&mut w, &["deep", "f copy.txt", "f.txt"]);
    assert_eq!((in_trash(&w), said(&w), sheet(&w)), (vec!["deep link".to_string(), "f link.txt".into()], "Moved 2 items to Trash", None));
    w.press(CTRL, Key::Z);
    lists(&mut w, &["deep", "deep link", "f copy.txt", "f link.txt", "f.txt"]);
    assert_eq!((w.shown(), in_trash(&w)), (at("sub", &["deep link", "f link.txt"]), vec![]));
    w.press(CTRL_SHIFT, Key::Z);
    lists(&mut w, &["deep", "f copy.txt", "f.txt"]);
    assert_eq!(in_trash(&w).len(), 2);

    // With the setting it is asked first: Escape gives it up, Enter goes on.
    w.app.settings.confirm_trash = true;
    select(&mut w, &["f copy.txt"]);
    w.press(NONE, Key::Delete);
    assert_eq!(sheet(&w).as_deref(), Some("Move “f copy.txt” to Trash?"));
    // In its first moment a sheet takes no answer: not an Enter or a click that was on its way to what was there before.
    w.press(NONE, Key::Enter);
    assert_eq!((sheet(&w).is_some(), w.app.running()), (true, 0));
    // Nor a press made in that moment, though it is let go after it: the second click of a slow double click.
    let yes = w.find("Move to Trash").unwrap().center();
    w.button(yes, PointerButton::Primary, true, NONE);
    w.time += 0.5;
    w.button(yes, PointerButton::Primary, false, NONE);
    w.draw(Vec::new(), NONE);
    assert_eq!((sheet(&w).is_some(), w.app.running()), (true, 0));
    // A press after it is the sheet's again.
    w.click("Cancel", PointerButton::Primary, NONE);
    assert_eq!(sheet(&w), None);
    w.press(NONE, Key::Delete);
    ready(&mut w);
    w.press(NONE, Key::Escape);
    assert_eq!((sheet(&w), w.app.running(), w.shown()), (None, 0, at("sub", &["f copy.txt"])));
    w.press(NONE, Key::Delete);
    ready(&mut w);
    w.press(NONE, Key::Enter);
    lists(&mut w, &["deep", "f.txt"]);

    // Shift+Delete is for good, always asked first, with the count; and it is not undone.
    select(&mut w, &["deep", "f.txt"]);
    w.press(SHIFT, Key::Delete);
    ready(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("Delete 2 items for good? This cannot be undone."));
    w.click("Cancel", PointerButton::Primary, NONE);
    assert_eq!((sheet(&w), listed(&w.app).len()), (None, 2));
    // Enter gives it up: what cannot be taken back is never the outlined button.
    w.press(SHIFT, Key::Delete);
    ready(&mut w);
    w.press(NONE, Key::Enter);
    assert_eq!((sheet(&w), w.app.running(), w.home.join("sub/deep").is_dir(), w.home.join("sub/f.txt").is_file()), (None, 0, true, true));
    let undo = w.app.undo.len();
    w.press(SHIFT, Key::Delete);
    ready(&mut w);
    w.click("Delete", PointerButton::Primary, NONE);
    lists(&mut w, &[]);
    assert_eq!((in_trash(&w).len(), w.app.undo.len(), said(&w)), (3, undo, "Deleted 2 items"));
    assert!(!w.home.join("sub/deep").exists() && !w.home.join("sub/f.txt").exists());
    // Without a selection neither key does anything.
    w.press(SHIFT, Key::Delete);
    w.press(NONE, Key::Delete);
    assert_eq!((sheet(&w), w.app.running()), (None, 0));
}

#[test]
fn under_a_sheet_nothing_takes_a_key_or_a_click() {
    let mut w = Window::new("inert", &["sub"]);
    select(&mut w, &["f.txt"]);
    // The filter's field has the keyboard when the sheet comes.
    w.press(CTRL, Key::I);
    w.type_text("f");
    w.press(SHIFT, Key::Delete); // the field's own key
    assert_eq!(sheet(&w), None);
    w.app.run(Cmd::Delete);
    ready(&mut w);
    assert!(sheet(&w).is_some());
    w.type_text("x");
    w.press(NONE, Key::Backspace); // Back, or a letter less
    w.press(NONE, Key::ArrowDown);
    w.press(CTRL, Key::A);
    w.press(NONE, Key::F2);
    assert_eq!((w.app.tabs.pane().filter(), w.shown(), typed(&w)), ("f", at("sub", &["f.txt"]), None));
    // A click on the view, and one on the toolbar's Up.
    let (view, up) = (w.app.panes[0].center() + vec2(0.0, 100.0), pos2(92.0, 22.0));
    w.click_at(view, PointerButton::Primary, NONE);
    w.click_at(view, PointerButton::Secondary, NONE);
    w.click_at(up, PointerButton::Primary, NONE);
    assert_eq!((w.shown(), w.menu_open(), sheet(&w).is_some()), (at("sub", &["f.txt"]), false, true));
    // Tab goes through the sheet's buttons only, from the left, and Enter presses the one it reached.
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Enter);
    assert_eq!((sheet(&w), w.home.join("sub/f.txt").is_file(), w.app.running()), (None, true, 0), "the first one is Cancel");

    // A file where a folder is, or the other way round: Replace cannot be, and is not offered.
    fs::write(w.home.join("deep"), "a file of that name").unwrap();
    w.app.start(Op::Copy(vec![(w.home.join("deep"), w.home.join("sub/deep"))]));
    asks(&mut w);
    assert!(w.find("Keep both").is_some() && w.find("Skip").is_some() && w.find("Replace").is_none() && w.find("Merge").is_none(), "{:?}", w.labels);
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert!(w.home.join("sub/deep").is_dir());
}

#[test]
fn the_first_button_that_tab_reaches_gives_the_question_up() {
    let mut w = Window::new("tab-first", &["sub"]);
    fs::write(w.home.join("f.txt"), "newer").unwrap();
    let file = w.home.join("sub/f.txt");
    // Delete for good: Tab, then Space.
    select(&mut w, &["f.txt"]);
    w.app.run(Cmd::Delete);
    ready(&mut w);
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Space);
    assert_eq!((sheet(&w), file.is_file(), w.app.running()), (None, true, 0));
    // (Of two, so that there is a rest to answer for.)
    fs::write(w.home.join("g.txt"), "").unwrap();
    w.app.start(Op::Copy(vec![(w.home.join("f.txt"), file.clone()), (w.home.join("g.txt"), w.home.join("sub/g.txt"))]));
    asks(&mut w);
    // The question before the window closes, over the job's own: Tab, then Space.
    w.app.stop_first();
    ready(&mut w);
    assert!(w.find("Stop them and close").is_some());
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Space);
    assert_eq!((sheet(&w).as_deref(), w.app.closing, w.app.running()), (Some("“f.txt” is already in “sub”"), false, 1));
    ready(&mut w);
    // A name that is taken: the box comes first, which Space ticks; then Cancel, and Replace last. Shift+Tab goes back.
    let for_all = |w: &Window| matches!(&w.app.sheet, Some(Sheet::Asked(asked)) if asked.for_all);
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Space);
    assert!(for_all(&w) && sheet(&w).is_some());
    for _ in 0..4 {
        w.press(NONE, Key::Tab);
    }
    for _ in 0..3 {
        w.press(SHIFT, Key::Tab);
    }
    w.press(NONE, Key::Space);
    ends(&mut w);
    assert_eq!((sheet(&w), fs::read_to_string(&file).unwrap(), said(&w)), (None, String::new(), "Copying 2 items was cancelled"));
    // Of one thing there is no rest: Cancel is the first, and the fourth is Replace.
    w.app.start(Op::Copy(vec![(w.home.join("f.txt"), file.clone())]));
    asks(&mut w);
    assert_eq!(w.find("For all the rest"), None);
    for _ in 0..4 {
        w.press(NONE, Key::Tab);
    }
    w.press(NONE, Key::Space);
    ends(&mut w);
    assert_eq!(fs::read_to_string(&file).unwrap(), "newer");
}

#[test]
fn a_sheet_that_the_question_before_closing_came_over_is_there_again() {
    let mut w = Window::new("kept-under", &[]);
    fs::write(w.home.join("sub/a.txt"), "old").unwrap();
    w.app.run(Cmd::SelectMatching);
    asks(&mut w);
    w.type_text("*.tx");
    assert_eq!(sheet(&w).as_deref(), Some("Select matching *.tx"));
    // A job runs (it asks, and waits behind the sheet), and the window is asked to close; "Keep working".
    let conflict = Some("“a.txt” is already in “sub”".to_string());
    let copy = |w: &mut Window| w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    copy(&mut w);
    w.app.stop_first();
    ready(&mut w);
    assert!(w.find("Keep working").is_some() && w.find("1 operation is still running").is_some(), "{:?}", w.labels);
    w.press(NONE, Key::Enter);
    assert_eq!(sheet(&w).as_deref(), Some("Select matching *.tx"));
    ready(&mut w);
    w.type_text("t");
    w.press(NONE, Key::Enter);
    asks(&mut w);
    assert_eq!((sheet(&w), w.shown().1), (conflict.clone(), vec!["a.txt".to_string()]));
    // Asked twice, it is one question, and what is under it is still the one.
    w.app.stop_first();
    w.app.stop_first();
    ready(&mut w);
    w.press(NONE, Key::Escape);
    assert_eq!(sheet(&w), conflict);
    // With nothing running any more there is nothing to ask: the question goes, and so does the sheet of a job that ended.
    w.app.stop_first();
    ready(&mut w);
    w.app.jobs[0].job.cancel();
    until(&mut w, "the job has ended", |app| app.running() == 0);
    w.draw(Vec::new(), NONE);
    assert_eq!((sheet(&w), w.app.asks_to_close(), w.app.closing, w.find("Keep working")), (None, false, false, None));
    // And over a sheet that is nothing of the job's, that sheet is there again.
    w.app.run(Cmd::SelectMatching);
    asks(&mut w);
    w.type_text("f");
    copy(&mut w);
    w.app.stop_first();
    ready(&mut w);
    assert!(w.find("Keep working").is_some());
    w.app.jobs.iter().for_each(|row| row.job.cancel());
    until(&mut w, "the job has ended", |app| app.running() == 0);
    w.draw(Vec::new(), NONE);
    assert_eq!((sheet(&w).as_deref(), w.app.asks_to_close(), w.find("Keep working")), (Some("Select matching f"), false, None));
}

#[test]
fn one_undo_at_a_time() {
    let mut w = Window::new("undo-twice", &[]);
    w.app.start(Op::NewFolder(w.home.join("made")));
    ends(&mut w);
    w.app.start(Op::Move(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    ends(&mut w);
    assert_eq!(w.app.undo.len(), 2);
    // The last one's undo finds its name taken, and asks; a second undo meanwhile begins nothing.
    fs::write(w.home.join("a.txt"), "another").unwrap();
    w.app.undo();
    asks(&mut w);
    w.app.undo();
    assert_eq!((w.app.jobs.len(), w.app.undo.len(), said(&w), w.home.join("made").is_dir()), (1, 1, "Still busy with the last one", true));
    w.press(NONE, Key::Escape);
    ends(&mut w);
}

#[test]
fn what_the_worker_answers_for_a_sheet_under_the_question_before_closing_reaches_it() {
    let mut w = Window::new("kept-answer", &[]);
    select(&mut w, &["a.txt", "sub"]);
    w.press(NONE, Key::F2);
    asks(&mut w);
    w.type_text("a.");
    w.press(NONE, Key::Tab);
    w.type_text("b.");
    assert!(w.find("a.txt → b.txt").is_some(), "{:?}", w.labels);
    // Rename; and in the same moment, before the worker has looked at the folder, the window is asked to close.
    let enter = [true, false].map(|pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: NONE });
    w.draw(enter.to_vec(), NONE);
    assert!(matches!(&w.app.sheet, Some(Sheet::RenameMany(_))) && w.home.join("a.txt").is_file());
    w.app.stop_first();
    // The answer is the sheet's all the same: the names are looked at, and the file renamed.
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("b.txt").is_file());
    // And with that done nothing runs, so nothing is asked any more.
    w.draw(Vec::new(), NONE);
    assert_eq!((sheet(&w), w.app.asks_to_close(), w.app.closing), (None, false, false));
}

/// A window with two panes: Home, with the focus, and `sub` beside it; `a.txt` is in both.
fn two_panes(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    fs::write(w.home.join("a.txt"), "the new one").unwrap();
    fs::write(w.home.join("sub/a.txt"), "old").unwrap();
    w.run(Cmd::Split);
    w.run(Cmd::OtherPane);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.run(Cmd::OtherPane);
    assert_eq!(w.tabs(), "[Home+sub]");
    w
}

#[test]
fn a_name_that_is_taken_is_asked_about() {
    let mut w = two_panes("conflict");
    let there = |w: &Window| fs::read_to_string(w.home.join("sub/a.txt")).unwrap();
    let asks = |w: &mut Window| {
        until(w, "the job asks", |app| matches!(&app.sheet, Some(Sheet::Asked(asked)) if asked.sides.is_some()));
        ready(w);
    };
    select(&mut w, &["a.txt"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“a.txt” is already in “sub”"));
    assert_eq!(w.find("For all the rest"), None, "one file has no rest");
    for label in ["Cancel", "Keep both", "Skip", "Replace"] {
        assert!(w.find(label).is_some(), "{label}: {:?}", w.labels);
    }
    assert_eq!(w.find("Merge"), None);
    // Both were looked at: the one coming first.
    let Some(Sheet::Asked(asked)) = &w.app.sheet else { panic!() };
    assert_eq!(asked.sides.map(|sides| sides.map(|side| side.map(|side| (side.folder, side.size)))), Some([Some((false, 11)), Some((false, 3))]));
    // Enter is Skip: nothing is replaced, and nothing is said of nothing.
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((there(&w).as_str(), sheet(&w), said(&w), w.app.undo.len()), ("old", None, "", 0));

    // Keep both: under a name of its own, selected in the pane that shows its folder.
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    w.click("Keep both", PointerButton::Primary, NONE);
    ends(&mut w);
    let other = |w: &Window| w.app.tabs.other().unwrap().selected_paths();
    assert_eq!((there(&w).as_str(), fs::read_to_string(w.home.join("sub/a 2.txt")).unwrap().as_str(), other(&w)), ("old", "the new one", vec![w.home.join("sub/a 2.txt")]));
    assert_eq!(said(&w), "Copied “a.txt” as “a 2.txt”");

    // Replace: the status row says how many Undo will not bring back, and Undo has nothing of it.
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    w.click("Replace", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((there(&w).as_str(), said(&w), w.app.undo.len()), ("the new one", "Copied “a.txt” · 1 replaced, which Undo does not bring back", 1));

    // Escape is Cancel, which is the job's.
    fs::write(w.home.join("b.txt"), "b").unwrap();
    until(&mut w, "b.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["a.txt", "b.txt"]);
    w.run(Cmd::MoveToOther);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((said(&w), w.home.join("a.txt").is_file(), w.home.join("b.txt").is_file()), ("Moving 2 items was cancelled", true, true));

    // For all the rest: asked once for two; a move takes the originals away.
    fs::write(w.home.join("sub/b.txt"), "old b").unwrap();
    select(&mut w, &["a.txt", "b.txt"]);
    w.run(Cmd::MoveToOther);
    asks(&mut w);
    w.click("For all the rest", PointerButton::Primary, NONE);
    w.click("Replace", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((sheet(&w), fs::read_to_string(w.home.join("sub/b.txt")).unwrap().as_str(), w.home.join("a.txt").exists(), w.home.join("b.txt").exists()), (None, "b", false, false));
    assert_eq!(said(&w), "Moved 2 items · 2 replaced, which Undo does not bring back");

    // Two folders of one name merge, and the sheet says so.
    fs::create_dir_all(w.home.join("deep")).unwrap();
    fs::write(w.home.join("deep/new"), "").unwrap();
    until(&mut w, "deep is listed", |app| app.tabs.pane().entries().len() == 2);
    select(&mut w, &["deep"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    assert!(w.find("Merge").is_some() && w.find("Replace").is_none());
    w.click("Merge", PointerButton::Primary, NONE);
    ends(&mut w);
    assert!(w.home.join("sub/deep/new").is_file() && w.home.join("sub/deep/listed").is_file());
    // Undo takes back what the merge put there, and only that.
    w.press(CTRL, Key::Z);
    until(&mut w, "the merge is undone", |app| app.running() == 0 && !app.roots.home.join("sub/deep/new").exists());
    assert!(w.home.join("sub/deep/listed").is_file());
}

#[test]
fn what_fails_is_asked_about_and_what_is_left_out_stays_in_the_strip() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = two_panes("failed");
    // A folder nothing can be put into.
    fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(0o555)).unwrap();
    fs::write(w.home.join("c.txt"), "").unwrap();
    until(&mut w, "c.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["c.txt"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("Copying “c.txt” stopped at “c.txt”"));
    assert!(w.find("Retry").is_some() && w.find("Replace").is_none(), "{:?}", w.labels);
    // Enter tries again, which fails again; with the folder put right it goes through.
    w.press(NONE, Key::Enter);
    asks(&mut w);
    fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(0o755)).unwrap();
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((w.home.join("sub/c.txt").is_file(), w.app.jobs.len(), said(&w)), (true, 0, "Copied “c.txt”"));

    // Skipped, it is left out: the job's row stays to say so until it is dismissed.
    fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(0o555)).unwrap();
    fs::write(w.home.join("d.txt"), "").unwrap();
    until(&mut w, "d.txt is listed", |app| app.tabs.pane().entries().len() == 4);
    select(&mut w, &["d.txt"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    w.click("Skip", PointerButton::Primary, NONE);
    ends(&mut w);
    fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!((w.app.jobs.len(), w.app.running(), said(&w)), (1, 0, "Nothing was copied: 1 left out"));
    let strip = jobs::height(&w.app.jobs, 1000.0);
    assert!(strip > 0.0 && w.find("Pause").is_none());
    w.click("Dismiss", PointerButton::Primary, NONE);
    assert_eq!((w.app.jobs.len(), jobs::height(&w.app.jobs, 1000.0)), (0, 0.0));

    // What is skipped without a question is listed the same way: a pipe is not copied.
    let pipe = w.home.join("pipe");
    crate::tests::fifo(&pipe);
    until(&mut w, "the pipe is listed", |app| app.tabs.pane().entries().len() == 5);
    select(&mut w, &["pipe", "c.txt"]);
    w.run(Cmd::Duplicate);
    ends(&mut w);
    assert_eq!((w.app.jobs.len(), said(&w), w.home.join("c copy.txt").is_file()), (1, "Copied 2 items · 1 left out", true));
    // A refusal says why nothing was done at all.
    select(&mut w, &["sub"]);
    w.app.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
    w.app.start(Op::Copy(vec![(w.home.join("sub"), w.home.join("sub/deep/sub"))]));
    ends(&mut w);
    assert_eq!((w.app.jobs.len(), said(&w)), (2, "“sub” can't be copied into itself"));
}

#[test]
fn the_strip_pauses_resumes_and_cancels() {
    let mut w = Window::new("strip", &[]);
    let tree = w.home.join("many");
    fs::create_dir(&tree).unwrap();
    for i in 0..300 {
        fs::write(tree.join(format!("{i}")), "x").unwrap();
    }
    until(&mut w, "the tree is listed", |app| app.tabs.pane().entries().len() == 3);
    let copied = |w: &Window, to: &str| fs::read_dir(w.home.join(to)).map_or(0, |all| all.count());
    // Paused as it begins, so it is surely still at it.
    let begin = |w: &mut Window, to: &str| {
        w.app.start(Op::Copy(vec![(tree.clone(), w.home.join(to))]));
        w.app.jobs.last().unwrap().job.set_paused(true);
        w.draw(Vec::new(), NONE);
    };
    begin(&mut w, "one");
    assert!(w.find("Resume").is_some() && w.find("Cancel").is_some() && w.find("Pause").is_none(), "{:?}", w.labels);
    let before = copied(&w, "one");
    std::thread::sleep(Duration::from_millis(50));
    assert!(before < 300 && copied(&w, "one") == before, "paused, it stands still");
    w.click("Resume", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((copied(&w, "one"), w.app.jobs.len(), said(&w)), (300, 0, "Copied “many” as “one”"));

    begin(&mut w, "two");
    w.click("Cancel", PointerButton::Primary, NONE);
    ends(&mut w);
    assert!(copied(&w, "two") < 300);
    assert_eq!((w.app.jobs.len(), said(&w)), (0, "Copying “many” was cancelled"));
    // What it had made is undone like anything else.
    w.press(CTRL, Key::Z);
    until(&mut w, "the half copy is trashed", |app| app.running() == 0 && !app.roots.home.join("two").exists());
}

#[test]
fn an_undo_never_deletes_and_what_has_no_trash_is_asked_about() {
    // The test's Trash is in the temp folder: what is on another file system cannot go there.
    let Some(shm) = crate::tests::elsewhere() else { return };
    let far = Dir(shm.join(format!("file-explorer-ui-far-{}", std::process::id())));
    let _ = fs::remove_dir_all(&far.0);
    fs::create_dir_all(&far.0).unwrap();
    fs::write(far.0.join("a.txt"), "a").unwrap();
    let mut w = Window::new("no-trash", &[far.0.to_str().unwrap()]);
    select(&mut w, &["a.txt"]);
    w.run(Cmd::Duplicate);
    lists(&mut w, &["a copy.txt", "a.txt"]);
    // Undo would trash the copy, and cannot: it is not deleted and nothing is asked; the reason is said.
    w.press(CTRL, Key::Z);
    ends(&mut w);
    assert_eq!((sheet(&w), far.0.join("a copy.txt").is_file()), (None, true));
    assert_eq!(said(&w), "Undo could not move “a copy.txt” to Trash: its file system has no Trash");
    assert_eq!((w.app.jobs.len(), w.app.undo.len(), w.app.redo.len()), (1, 0, 0), "and it stays in the strip");
    w.click("Dismiss", PointerButton::Primary, NONE);

    // The user's own Delete key is asked about: Enter skips, and only "Delete for good" deletes.
    select(&mut w, &["a copy.txt"]);
    w.press(NONE, Key::Delete);
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“a copy.txt” can't be moved to the Trash"));
    assert!(w.find("Delete for good").is_some());
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert!(far.0.join("a copy.txt").is_file());
    // Neither answer moved it to a Trash, and the status row says so.
    assert_eq!(said(&w), "Nothing was moved to Trash: 1 left out");
    w.click("Dismiss", PointerButton::Primary, NONE);
    select(&mut w, &["a copy.txt"]);
    w.press(NONE, Key::Delete);
    asks(&mut w);
    w.click("Delete for good", PointerButton::Primary, NONE);
    lists(&mut w, &["a.txt"]);
    assert_eq!((w.app.jobs.len(), w.app.undo.len()), (0, 0));
    assert_eq!(said(&w), "Nothing was moved to Trash · 1 deleted for good");
}

/// A frame in which the window is asked to close, as sway does.
fn close(w: &mut Window) {
    w.time += 0.05;
    let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, w.size)), time: Some(w.time), ..Default::default() };
    input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let (ctx, app) = (w.app.ctx.clone(), &mut w.app);
    let mut out = ctx.run_ui(input, |ui| app.frame(ui));
    out.textures_delta.clear();
    w.asked = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
}

#[test]
fn closing_while_jobs_run_asks_first() {
    let mut w = two_panes("closing");
    // A job that waits to be answered runs for as long as it takes.
    select(&mut w, &["a.txt"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    close(&mut w);
    let stop = "1 operation is still running Stopped, each leaves what it has done so far.";
    assert_eq!((sheet(&w).as_deref(), &w.asked[..]), (Some(stop), &[ViewportCommand::CancelClose][..]));
    // Enter keeps working: the job still asks, and still runs.
    ready(&mut w);
    w.press(NONE, Key::Enter);
    assert_eq!((sheet(&w).as_deref(), w.app.running(), w.app.closing), (Some("“a.txt” is already in “sub”"), 1, false));
    // Ctrl+Q and the last tab's Ctrl+W ask the same; under the job's sheet the keys do nothing, so by the command.
    w.app.run(Cmd::CloseTab);
    ready(&mut w);
    assert_eq!((sheet(&w).as_deref(), w.asked.contains(&ViewportCommand::Close)), (Some(stop), false));
    assert!(w.find("Keep working").is_some());
    // Stopped, the job ends having replaced nothing, and only then the window closes.
    w.click("Stop them and close", PointerButton::Primary, NONE);
    // No job begins while the window waits for the others to stop.
    assert_eq!(w.app.start(Op::NewFolder(w.home.join("too late"))), 0);
    let mut closed = w.asked.contains(&ViewportCommand::Close);
    for _ in 0..1000 {
        if closed {
            break;
        }
        assert!(w.app.closing);
        std::thread::sleep(Duration::from_millis(5));
        w.draw(Vec::new(), NONE);
        closed = w.asked.contains(&ViewportCommand::Close);
    }
    assert!(closed, "it closes once the jobs have ended");
    assert_eq!((w.app.running(), fs::read_to_string(w.home.join("sub/a.txt")).unwrap().as_str(), w.home.join("too late").exists()), (0, "old", false));

    // With nothing running it closes at once, and is not asked twice.
    let mut w = Window::new("closing-idle", &[]);
    close(&mut w);
    assert_eq!((sheet(&w), w.asked.contains(&ViewportCommand::CancelClose)), (None, false));
}

#[test]
fn new_files_are_empty_or_a_template_s_copy() {
    let mut w = Window::new("templates", &[]);
    let templates = w.home.join("Forms");
    fs::create_dir_all(&templates).unwrap();
    fs::write(templates.join("Letter.txt"), "Dear").unwrap();
    fs::create_dir_all(w.home.parent().unwrap().join("config")).unwrap();
    fs::write(w.home.parent().unwrap().join("config/user-dirs.dirs"), "XDG_TEMPLATES_DIR=\"$HOME/Forms\"\n").unwrap();
    until(&mut w, "Forms is listed", |app| app.tabs.pane().entries().len() == 3);
    // They are read as a menu opens.
    assert!(w.app.templates.is_empty());
    w.press(SHIFT, Key::F10);
    until(&mut w, "the templates are read", |app| !app.templates.is_empty());
    assert!(w.find("New folder").is_some() && w.find("New file").is_some());
    let menu::MenuItem::Sub(_, files) = menu::context(&w.app, false).into_iter().find(|item| matches!(item, menu::MenuItem::Sub(label, _) if label == "New file")).unwrap() else { panic!("no New file") };
    let labels: Vec<&str> = files.iter().map(|item| if let menu::MenuItem::Cmd { label, .. } = item { label.as_str() } else { "" }).collect();
    assert_eq!(labels, ["Empty file", "Letter.txt"]);
    w.press(NONE, Key::Escape);

    for (name, text) in [("Letter.txt", "Dear"), ("Letter 2.txt", "Dear")] {
        w.run(Cmd::NewFile(Some(templates.join("Letter.txt"))));
        until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
        assert_eq!((typed(&w), fs::read_to_string(w.home.join(name)).unwrap().as_str()), (Some(name), text));
        w.press(NONE, Key::Escape);
    }
    w.run(Cmd::NewFile(None));
    until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
    assert_eq!((typed(&w), fs::read(w.home.join("New file")).unwrap().len()), (Some("New file"), 0));
    // Where there is no folder nothing is made.
    w.run(Cmd::Go(Place::Recent));
    w.app.run(Cmd::NewFolder);
    w.app.run(Cmd::NewFile(None));
    assert_eq!(w.app.jobs.len(), 0);
}

#[test]
fn an_answer_for_all_the_rest_is_for_the_rest_of_its_own_kind() {
    let mut w = two_panes("kinds");
    // `deep` and `deep/inner` are in both, and so are `deep/listed` and `a.txt`.
    fs::create_dir_all(w.home.join("deep/inner")).unwrap();
    fs::create_dir_all(w.home.join("sub/deep/inner")).unwrap();
    fs::write(w.home.join("deep/listed"), "new").unwrap();
    let old = |w: &Window| (fs::read_to_string(w.home.join("sub/deep/listed")).unwrap(), fs::read_to_string(w.home.join("sub/a.txt")).unwrap());
    let pairs = |w: &Window, names: &[&str]| crate::ops::into(&names.iter().map(|name| w.home.join(name)).collect::<Vec<_>>(), &w.home.join("sub"));

    // "Merge, for all the rest" merges the folder in it without a question, and replaces no file: that is asked.
    w.app.start(Op::Copy(pairs(&w, &["deep"])));
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“deep” is already in “sub”"));
    w.click("For all the rest", PointerButton::Primary, NONE);
    w.click("Merge", PointerButton::Primary, NONE);
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“listed” is already in “deep”"));
    assert!(w.find("Replace").is_some() && w.find("Merge").is_none());
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((old(&w), sheet(&w), said(&w)), ((String::new(), "old".into()), None, "Copied “deep”"));

    // "Replace, for all the rest" of a file replaces the files, and merges no folder: that is asked.
    w.app.start(Op::Copy(pairs(&w, &["a.txt", "deep"])));
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“a.txt” is already in “sub”"));
    w.click("For all the rest", PointerButton::Primary, NONE);
    w.click("Replace", PointerButton::Primary, NONE);
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“deep” is already in “sub”"));
    assert!(w.find("Merge").is_some());
    // Skipped, nothing in it is touched; merged, the file in it is one of "all the rest" of the files.
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((old(&w), said(&w)), ((String::new(), "the new one".into()), "Copied 2 items · 1 replaced, which Undo does not bring back"));
}

#[test]
fn a_sheet_has_none_of_the_keyboard_of_the_one_before() {
    let mut w = two_panes("carried");
    fs::write(w.home.join("b.txt"), "the new b").unwrap();
    fs::write(w.home.join("sub/b.txt"), "old b").unwrap();
    until(&mut w, "b.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["a.txt", "b.txt"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    // Tab to Replace: after the box, the buttons from the left, of which it is the last.
    for _ in 0..5 {
        w.press(NONE, Key::Tab);
    }
    // Enter, and held down.
    let enter = |pressed| vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: NONE }];
    w.draw(enter(true), NONE);
    until(&mut w, "the next one is asked about", |app| matches!(&app.sheet, Some(Sheet::Asked(asked)) if asked.title().contains("b.txt")));
    assert_eq!(w.app.ctx.memory(|m| m.focused()), None);
    ready(&mut w);
    // The key that is still held down answers nothing here.
    for _ in 0..3 {
        w.draw(enter(true), NONE);
    }
    assert_eq!(sheet(&w).as_deref(), Some("“b.txt” is already in “sub”"));
    w.draw(enter(false), NONE);
    // Pressed anew, Enter is the outlined button's again, which is Skip.
    w.press(NONE, Key::Enter);
    ends(&mut w);
    let there = |name: &str| fs::read_to_string(w.home.join("sub").join(name)).unwrap();
    assert_eq!((there("a.txt").as_str(), there("b.txt").as_str()), ("the new one", "old b"));

    // A job cancelled after it replaced something says both.
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    w.click("Replace", PointerButton::Primary, NONE);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!(said(&w), "Copying 2 items was cancelled · 1 replaced, which Undo does not bring back");
}

#[test]
fn a_sheet_over_a_name_being_typed_leaves_it_as_it_is() {
    let mut w = two_panes("covered");
    fs::write(w.home.join("b.txt"), "b").unwrap();
    fs::write(w.home.join("c.txt"), "c").unwrap();
    until(&mut w, "b.txt is listed", |app| app.tabs.pane().entries().len() == 4);
    select(&mut w, &["b.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("hal");
    // A job in the background asks: its question waits for the name, whose keys would answer it.
    w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    until(&mut w, "the job asks", |app| app.jobs.iter().any(|row| row.asks().is_some()));
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    assert_eq!((sheet(&w), typed(&w), w.home.join("b.txt").is_file(), w.app.running()), (None, Some("hal.txt"), true, 1));
    // Nor does it come while the next name is on its way: Tab gives this one, and Space is typed into that.
    w.type_text("f");
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Space);
    until(&mut w, "the next name has its field", |app| app.roots.home.join("half.txt").is_file() && app.tabs.pane().renaming.as_ref().is_some_and(|name| name.job.is_none()));
    assert_eq!((sheet(&w), w.app.running(), fs::read_to_string(w.home.join("sub/a.txt")).unwrap().as_str()), (None, 1, "old"));
    // The job that gives the name finds it taken after all, and asks: that is shown at once, though the other job
    // asked first. That one waits for this name, which waits for this answer.
    let gives = w.app.start(Op::Move(vec![(w.home.join("c.txt"), w.home.join("half.txt"))]));
    w.app.tabs.pane_mut().renaming.as_mut().unwrap().job = Some(gives);
    asks(&mut w);
    assert_eq!(sheet(&w).as_deref(), Some("“half.txt” is already in “home”"));
    w.press(NONE, Key::Escape);
    until(&mut w, "the name's job ends", |app| app.running() == 1);
    // The name left, the first one is asked about; Enter is Skip.
    w.press(NONE, Key::Escape);
    asks(&mut w);
    assert_eq!((sheet(&w).as_deref(), typed(&w)), (Some("“a.txt” is already in “sub”"), None));
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((sheet(&w), fs::read_to_string(w.home.join("sub/a.txt")).unwrap().as_str()), (None, "old"));

    // One with an error, too: it asks for nothing while the sheet is there.
    select(&mut w, &["half.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("a");
    w.press(NONE, Key::Enter);
    assert_eq!(w.app.tabs.pane().renaming.as_ref().and_then(|renaming| renaming.error.as_deref()), Some("“a.txt” is taken"));
    w.app.run(Cmd::Delete);
    ready(&mut w);
    let field = w.app.ctx.memory(|m| m.focused());
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
        assert_eq!((w.app.ctx.memory(|m| m.focused()), typed(&w)), (field, Some("a.txt")));
    }
    assert_eq!(field, None, "nothing under the sheet has the keyboard");
    w.press(NONE, Key::Escape);
    w.draw(Vec::new(), NONE);
    w.draw(Vec::new(), NONE);
    // (A second after the refusal, what is typed is the field's.)
    pause(&mut w);
    w.type_text("b");
    assert_eq!(typed(&w), Some("ab.txt"));
}

#[test]
fn an_undo_that_is_given_up_is_still_to_be_undone() {
    let mut w = two_panes("undo-kept");
    fs::write(w.home.join("c.txt"), "c").unwrap();
    until(&mut w, "c.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["c.txt"]);
    w.run(Cmd::MoveToOther);
    ends(&mut w);
    assert_eq!((w.home.join("sub/c.txt").is_file(), w.app.undo.len()), (true, 1));
    // Something else is in its old place by the time it is undone: asked about, and given up.
    fs::write(w.home.join("c.txt"), "another").unwrap();
    w.press(CTRL, Key::Z);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), w.app.redo.len(), said(&w)), (1, 0, "Undo: Moving “c.txt” was cancelled"));
    // With the place free it goes back, and can be done again.
    fs::remove_file(w.home.join("c.txt")).unwrap();
    w.press(CTRL, Key::Z);
    until(&mut w, "it is back", |app| app.running() == 0 && app.roots.home.join("c.txt").is_file());
    assert_eq!((w.app.undo.len(), w.app.redo.len(), w.home.join("sub/c.txt").exists()), (0, 1, false));

    // A redo given up is still to be done again.
    fs::write(w.home.join("sub/c.txt"), "another").unwrap();
    w.press(CTRL, Key::Y);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (0, 1));
    w.press(CTRL, Key::Y);
    asks(&mut w);
    // A new operation while it still runs: nothing is to be done again after that, whatever the redo comes to.
    w.app.start(Op::NewFolder(w.home.join("meanwhile")));
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), w.app.redo.len(), w.home.join("meanwhile").is_dir()), (1, 0, true));
}

#[test]
fn an_undo_of_which_everything_was_skipped_makes_way_and_one_that_is_cancelled_stays() {
    // SAFETY: only reads the process's own id.
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes everywhere
    }
    use std::os::unix::fs::PermissionsExt;
    let mut w = two_panes("undo-skipped");
    fs::write(w.home.join("c.txt"), "c").unwrap();
    until(&mut w, "c.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["c.txt"]);
    w.run(Cmd::MoveToOther);
    ends(&mut w);
    w.app.start(Op::NewFolder(w.home.join("sub/made")));
    ends(&mut w);
    // It can't be taken out of the folder it is in now: asked about, and cancelled.
    let sub = w.home.join("sub");
    let may = |mode| fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).unwrap();
    may(0o555);
    w.press(CTRL, Key::Z);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (2, 0));
    // Skipped, it is given up, and the one before it is the next.
    w.press(CTRL, Key::Z);
    asks(&mut w);
    w.click("Skip", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), w.app.redo.len(), said(&w)), (1, 0, "Undo could not move “made” to Trash: permission denied"));
    may(0o755);
    w.press(CTRL, Key::Z);
    until(&mut w, "the move is undone", |app| app.running() == 0 && app.roots.home.join("c.txt").is_file());
}

#[test]
fn an_undo_given_up_goes_back_under_what_was_done_since() {
    let mut w = two_panes("undo-order");
    fs::write(w.home.join("c.txt"), "c").unwrap();
    until(&mut w, "c.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["c.txt"]);
    w.run(Cmd::MoveToOther);
    ends(&mut w);
    fs::write(w.home.join("c.txt"), "another").unwrap();
    // The undo waits to be answered; a folder is made meanwhile, and then the undo is given up.
    w.press(CTRL, Key::Z);
    asks(&mut w);
    w.app.start(Op::NewFolder(w.home.join("meanwhile")));
    until(&mut w, "the folder is made", |app| app.running() == 1 && app.undo.len() == 1);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (2, 0));
    // The next undo is of the folder, which came last; then the move's.
    w.press(CTRL, Key::Z);
    until(&mut w, "the folder is trashed", |app| app.running() == 0 && !app.roots.home.join("meanwhile").exists());
    assert_eq!((w.app.undo.len(), w.home.join("sub/c.txt").is_file(), sheet(&w)), (1, true, None));
    fs::remove_file(w.home.join("c.txt")).unwrap();
    w.press(CTRL, Key::Z);
    until(&mut w, "the move is undone", |app| app.running() == 0 && app.roots.home.join("c.txt").is_file());
    assert_eq!((w.app.undo.len(), w.home.join("sub/c.txt").exists()), (0, false));
}

#[test]
fn a_new_operation_while_an_undo_runs_leaves_nothing_to_redo() {
    let mut w = two_panes("outdated");
    fs::write(w.home.join("c.txt"), "c").unwrap();
    until(&mut w, "c.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["c.txt"]);
    w.run(Cmd::MoveToOther);
    ends(&mut w);
    fs::write(w.home.join("c.txt"), "another").unwrap();
    // The undo waits to be answered while a folder is made.
    w.press(CTRL, Key::Z);
    asks(&mut w);
    w.app.start(Op::NewFolder(w.home.join("meanwhile")));
    w.click("Keep both", PointerButton::Primary, NONE);
    until(&mut w, "it is back under another name", |app| app.running() == 0 && app.roots.home.join("c 2.txt").is_file());
    // The folder can be undone; the move, which was undone before it was made, is not done again.
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (1, 0));
    w.press(CTRL, Key::Y);
    assert_eq!((said(&w), w.home.join("c 2.txt").is_file()), ("Nothing to redo", true));
}

#[test]
fn closing_over_a_name_being_typed_leaves_it_as_it_is() {
    for by_key in [false, true] {
        let mut w = Window::new(if by_key { "covered-quit" } else { "covered-close" }, &[]);
        let tree = w.home.join("many");
        fs::create_dir(&tree).unwrap();
        for i in 0..300 {
            fs::write(tree.join(format!("{i}")), "x").unwrap();
        }
        until(&mut w, "the tree is listed", |app| app.tabs.pane().entries().len() == 3);
        // A job that runs: paused as it begins.
        w.app.start(Op::Copy(vec![(tree.clone(), w.home.join("copy"))]));
        w.app.jobs.last().unwrap().job.set_paused(true);
        select(&mut w, &["a.txt"]);
        w.press(NONE, Key::F2);
        w.type_text("hal");
        // The sheet comes before the panes are drawn: from a key, or from sway.
        if by_key {
            w.press(CTRL, Key::Q);
        } else {
            close(&mut w);
        }
        for _ in 0..3 {
            w.draw(Vec::new(), NONE);
        }
        assert!(sheet(&w).is_some_and(|title| title.starts_with("1 operation is still running")), "{by_key}");
        assert_eq!((typed(&w), w.home.join("a.txt").is_file(), w.home.join("hal.txt").exists(), w.app.running()), (Some("hal.txt"), true, false, 1), "{by_key}");
        // Kept working, the field has the keyboard again.
        ready(&mut w);
        w.press(NONE, Key::Enter);
        w.draw(Vec::new(), NONE);
        w.type_text("f");
        assert_eq!((typed(&w), sheet(&w)), (Some("half.txt"), None), "{by_key}");
    }
}

#[test]
fn the_box_for_all_the_rest_takes_no_click_in_a_sheet_s_first_moment() {
    let mut w = two_panes("early-box");
    let to = w.home.join("sub");
    w.app.start(Op::Copy(crate::ops::into(&[w.home.join("a.txt"), w.home.join("sub/f.txt")], &to)));
    until(&mut w, "a sheet comes", |app| app.sheet.is_some());
    let ticked = |w: &Window| matches!(&w.app.sheet, Some(Sheet::Asked(asked)) if asked.for_all);
    // The click meant for the sheet before it. (`click` lets time pass only after it.)
    let at = w.find("For all the rest").unwrap().center();
    w.click_at(at, PointerButton::Primary, NONE);
    assert!(sheet(&w).is_some() && !ticked(&w));
    ready(&mut w);
    w.click_at(at, PointerButton::Primary, NONE);
    assert!(ticked(&w));
    w.press(NONE, Key::Escape);
    ends(&mut w);
}

#[test]
fn an_undo_given_up_keeps_its_place_when_the_oldest_are_dropped() {
    let mut w = two_panes("undo-full");
    fs::write(w.home.join("c.txt"), "c").unwrap();
    until(&mut w, "c.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["c.txt"]);
    w.run(Cmd::MoveToOther);
    ends(&mut w);
    // As many as are kept, the move the last of them.
    let older: Vec<Op> = (0..49).map(|i| Op::NewFolder(w.home.join(format!("older {i}")))).collect();
    w.app.undo.splice(0..0, older);
    fs::write(w.home.join("c.txt"), "another").unwrap();
    w.press(CTRL, Key::Z);
    asks(&mut w);
    for name in ["one", "two"] {
        w.app.start(Op::NewFolder(w.home.join(name)));
        until(&mut w, "the folder is made", |app| app.running() == 1);
    }
    w.press(NONE, Key::Escape);
    ends(&mut w);
    let is = |i: usize, name: &str| match &w.app.undo[i] {
        Op::Trash(paths) => paths[0].ends_with(name),
        Op::Move(_) => name == "the move",
        _ => false,
    };
    assert_eq!(w.app.undo.len(), 50);
    assert!(is(47, "the move") && is(48, "one") && is(49, "two"), "{:?}", &w.app.undo[46..]);
}

#[test]
fn a_name_being_typed_waits_while_its_row_is_out_of_view() {
    let mut w = Window::new("out-of-view", &[]);
    for i in 0..60 {
        fs::write(w.home.join(format!("m{i:02}.txt")), "").unwrap();
    }
    until(&mut w, "they are listed", |app| app.tabs.pane().entries().len() == 62);
    select(&mut w, &["m08.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    assert_eq!(typed(&w), Some("half.txt"));
    let untouched = |w: &Window| w.app.running() == 0 && w.app.undo.is_empty() && w.home.join("m08.txt").is_file();
    let row = |w: &mut Window, name: &str| w.find(name).is_some() || w.labels.iter().any(|(label, _)| label.starts_with(&format!("{name}, ")));
    // The window gets too low for it, and high again: the field is there, with the keyboard.
    w.size.y = 200.0;
    assert!(!row(&mut w, "m08.txt"));
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    assert!(untouched(&w) && typed(&w) == Some("half.txt"));
    w.size.y = 500.0;
    assert!(row(&mut w, "m08.txt"));
    w.draw(Vec::new(), NONE);
    w.type_text("-way");
    assert_eq!(typed(&w), Some("half-way.txt"));
    // Entries that come above it push it out. Enter gives no name to what is not seen, and Delete trashes nothing:
    // a key only brings the field back.
    for i in 0..40 {
        fs::write(w.home.join(format!("b{i:02}.txt")), "").unwrap();
    }
    until(&mut w, "they are listed too", |app| app.tabs.pane().entries().len() == 102);
    assert!(!row(&mut w, "m08.txt"));
    for key in [Key::Enter, Key::Delete, Key::Tab] {
        w.app.tabs.pane_mut().scroll = Scroll::Top;
        w.draw(Vec::new(), NONE);
        w.draw(Vec::new(), NONE);
        assert!(!row(&mut w, "m08.txt"), "{key:?}");
        w.press(NONE, key);
        for _ in 0..3 {
            w.draw(Vec::new(), NONE);
        }
        assert!(untouched(&w) && in_trash(&w).is_empty() && row(&mut w, "m08.txt"), "{key:?}");
    }
    // Seen again, Enter renames.
    let name = typed(&w).unwrap().to_owned();
    assert!(name.starts_with("half-way"), "{name}");
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join(&name).is_file());
    // One that goes away while it is out of view is not named any more.
    select(&mut w, &["m09.txt"]);
    w.press(NONE, Key::F2);
    w.app.tabs.pane_mut().scroll = Scroll::Top;
    w.draw(Vec::new(), NONE);
    fs::remove_file(w.home.join("m09.txt")).unwrap();
    until(&mut w, "its field is gone", |app| app.tabs.pane().renaming.is_none());
}

#[test]
fn a_sheet_over_a_bookmark_s_name_writes_nothing() {
    let mut w = Window::new("covered-mark", &["sub"]);
    w.press(CTRL, Key::D);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    select(&mut w, &["f.txt"]);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    w.type_text("Half");
    w.app.run(Cmd::Delete);
    ready(&mut w);
    let typed = |w: &Window| w.app.sidebar.renaming.is_some();
    assert!(typed(&w) && sheet(&w).is_some());
    w.press(NONE, Key::Escape);
    assert!(typed(&w) && sheet(&w).is_none());
    assert_eq!(w.bookmarks(), "~/sub\n");
    // It has the keyboard again, and what was typed.
    w.type_text(" way");
    w.press(NONE, Key::Enter);
    w.wait(|app| app.sidebar.listed.bookmarks[0].name == "Half way");
}

#[test]
fn a_name_that_comes_back_into_view_takes_the_keyboard_from_nothing() {
    let mut w = Window::new("back-in-view", &[]);
    for i in 10..70 {
        fs::write(w.home.join(format!("m{i}.txt")), "").unwrap();
    }
    until(&mut w, "they are listed", |app| app.tabs.pane().entries().len() == 62);
    select(&mut w, &["m40.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE); // brought into view
    w.type_text("half");
    w.app.tabs.pane_mut().scroll = Scroll::Top;
    w.draw(Vec::new(), NONE);
    w.draw(Vec::new(), NONE);
    // The filter is typed into; its shorter list has the row in view again.
    w.press(CTRL, Key::I);
    for text in ["m", "4", "0"] {
        w.type_text(text);
    }
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("m40", Some("half.txt")));
    w.press(NONE, Key::Enter);
    assert!(w.home.join("m40.txt").is_file() && w.app.running() == 0);
    // Now nothing has the keyboard, and the field has it again.
    w.draw(Vec::new(), NONE);
    w.draw(Vec::new(), NONE);
    w.type_text("-way");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("m40", Some("half-way.txt")));
    w.press(NONE, Key::Escape);

    // The keyboard is another field's: a click in the name gives it back.
    w.press(NONE, Key::Escape); // the filter
    select(&mut w, &["m40.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE); // brought into view
    w.type_text("half");
    w.app.tabs.pane_mut().scroll = Scroll::Top;
    w.draw(Vec::new(), NONE);
    w.press(CTRL, Key::I);
    w.type_text("m40");
    w.draw(Vec::new(), NONE);
    let row = w.labels.iter().find(|(label, _)| label.starts_with("m40.txt, ")).unwrap().1;
    w.click_at(row.left_center() + vec2(60.0, 0.0), PointerButton::Primary, NONE);
    w.press(NONE, Key::End);
    w.type_text("!");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("m40", Some("half.txt!")));
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::Escape);

    // Nor does it take the keys while the other pane has the focus.
    w.run(Cmd::Split);
    select(&mut w, &["m40.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE); // brought into view
    w.type_text("half");
    w.app.tabs.pane_mut().scroll = Scroll::Top;
    w.draw(Vec::new(), NONE);
    w.draw(Vec::new(), NONE);
    w.run(Cmd::OtherPane);
    w.app.tabs.shown_mut().panes[0].scroll = Scroll::Focus;
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    w.type_text("m2");
    assert_eq!((w.app.tabs.shown().focused, w.app.tabs.shown().panes[0].renaming.as_ref().unwrap().text.as_str(), w.shown().1), (1, "half.txt", vec!["m20.txt".to_string()]));
    assert!(w.app.running() == 0 && w.home.join("m40.txt").is_file());
}

/// The names in the fields of the two panes.
fn both_typed(w: &Window) -> [Option<&str>; 2] {
    [0, 1].map(|i| w.app.tabs.shown().panes[i].renaming.as_ref().map(|renaming| renaming.text.as_str()))
}

#[test]
fn a_second_name_is_refused_across_panes_and_tabs_and_the_first_is_shown() {
    let mut w = Window::new("one-name", &[]);
    for i in 10..70 {
        fs::write(w.home.join(format!("m{i}.txt")), "").unwrap();
    }
    until(&mut w, "they are listed", |app| app.tabs.pane().entries().len() == 62);
    w.press(CTRL, Key::D); // Home, for the bookmark asked for below
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::Split);
    select(&mut w, &["m40.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE); // brought into view
    w.type_text("half");
    let in_view = |w: &mut Window| {
        w.draw(Vec::new(), NONE);
        w.labels.iter().any(|(label, _)| label.starts_with("m40.txt, "))
    };
    let untouched = |w: &Window| w.home.join("m40.txt").is_file() && w.app.running() == 0 && w.app.undo.is_empty();

    // In the other pane: F2, then a bookmark's name. Neither is begun; the first is in view and has the keyboard.
    for mark in [false, true] {
        w.app.tabs.pane_mut().scroll = Scroll::Top;
        w.draw(Vec::new(), NONE);
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::F6);
        w.app.said = None;
        if mark {
            w.run(Cmd::RenameBookmark(w.home.clone()));
        } else {
            select(&mut w, &["m20.txt"]);
            w.press(NONE, Key::F2);
        }
        for _ in 0..4 {
            w.draw(Vec::new(), NONE); // it scrolls into view
        }
        assert_eq!((both_typed(&w), w.app.tabs.shown().focused, said(&w), w.app.sidebar.renaming.is_some()), ([Some("half.txt"), None], 0, TYPED, false), "{mark}");
        assert!(in_view(&mut w), "{mark}");
        assert!(untouched(&w), "{mark}");
        w.type_text("-");
        assert_eq!(typed(&w), Some("half-.txt"), "{mark}");
        w.press(NONE, Key::Backspace);
    }

    // In another tab: its own tab is shown again.
    w.press(CTRL, Key::T);
    assert_eq!(w.app.tabs.active(), 1);
    select(&mut w, &["m20.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.app.tabs.active(), w.app.tabs.shown().focused, both_typed(&w), said(&w)), (0, 0, [Some("half.txt"), None], TYPED));
    assert!(w.app.tabs.tab(1).pane().renaming.is_none() && in_view(&mut w) && untouched(&w));
    // And Enter gives the name, as the status row says.
    w.type_text("-");
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("half-.txt").is_file());
    assert_eq!(w.app.undo.len(), 1);
}

#[test]
fn a_name_that_failed_or_is_taken_takes_the_keyboard_from_nothing() {
    let mut w = Window::new("failed-late", &["sub"]);
    // A job is at it (none that really is: its end is to come at a chosen moment), and the filter is typed into.
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    let job = u64::MAX;
    w.app.tabs.pane_mut().renaming.as_mut().unwrap().job = Some(job);
    w.run(Cmd::Filter);
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    w.type_text("f");
    let done = crate::ops::Done { refused: Some("No".into()), ..Default::default() };
    assert!(w.app.rename_ended(job, &done));
    w.type_text(".");
    w.type_text("t");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("f.t", Some("half.txt")));
    // Asked for by its key while the job is at the name, the filter waits for it. Refused, what was typed for a name is
    // dropped; but a name has no use for Ctrl+I, which is done then, and has what is behind it.
    let mut w = Window::new("failed-late-keys", &["sub"]);
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    w.app.tabs.pane_mut().renaming.as_mut().unwrap().job = Some(job);
    w.press(CTRL, Key::I);
    w.type_text("f");
    assert!(w.app.rename_ended(job, &done));
    w.type_text(".");
    assert_eq!((w.app.tabs.pane().filtering, w.app.tabs.pane().filter(), typed(&w), said(&w)), (true, "f.", Some("half.txt"), ""));

    // A name that is taken, and then the filter.
    let mut w = Window::new("taken-left", &["sub"]);
    fs::write(w.home.join("sub/x.txt"), "").unwrap();
    until(&mut w, "x.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["x.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("f");
    w.press(NONE, Key::Enter);
    pause(&mut w); // (what is typed at once after a name was refused is dropped)
    w.press(CTRL, Key::I);
    w.type_text("x");
    // The refused name is left with its field: the item shows the name it has, and that is said.
    assert_eq!((w.app.tabs.pane().filter(), typed(&w), said(&w), w.app.running()), ("x", None, "“x.txt” was not renamed: “f.txt” is taken", 0));

    // One that was not given yet waits while the filter is typed in.
    w.press(NONE, Key::Escape);
    select(&mut w, &["x.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("f");
    w.press(CTRL, Key::I);
    w.type_text("x");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w), w.app.running()), ("x", Some("f.txt"), 0));

    // F2 on it takes the keyboard for its field, whoever has it, and what was typed stays; and so does New folder.
    w.press(NONE, Key::F2);
    w.type_text("new");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("x", Some("fnew.txt")));
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::Escape);
    w.press(CTRL, Key::I);
    w.press(CTRL_SHIFT, Key::N);
    until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
    w.draw(Vec::new(), NONE);
    w.type_text("made");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("", Some("made")));
}

pub(super) const TYPED: &str = "A name is being typed. Press Enter to give the name, or Escape to leave it";

#[test]
fn clicks_into_a_waiting_name_s_pane_do_not_give_the_name() {
    let mut w = Window::new("waiting-click", &[]);
    w.run(Cmd::Split);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    // As when its row was out of view while the focus went to the other pane.
    w.app.tabs.pane_mut().renaming.as_mut().unwrap().covered = true;
    w.press(NONE, Key::F6);
    let field = w.app.ctx.read_response(rename::id(w.app.tabs.shown().panes[0].id())).unwrap().rect;
    // A double click, and then one more.
    let beside = w.app.panes[0].center() + vec2(0.0, 150.0);
    for _ in 0..3 {
        w.button(beside, PointerButton::Primary, true, NONE);
        w.button(beside, PointerButton::Primary, false, NONE);
        w.draw(Vec::new(), NONE);
    }
    w.time += 1.0;
    ends(&mut w);
    assert_eq!((w.app.tabs.shown().focused, both_typed(&w)[0], w.home.join("a.txt").is_file()), (0, Some("half.txt"), true));
    // A click in it gives it the keyboard, and then a click elsewhere the item its name.
    w.click_at(field.left_center() + vec2(60.0, 0.0), PointerButton::Primary, NONE);
    w.press(NONE, Key::End);
    w.type_text("!");
    assert_eq!(both_typed(&w)[0], Some("half.txt!"));
    w.click_at(beside, PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("half.txt!").is_file());
}

#[test]
fn what_takes_the_keyboard_from_a_name_does_not_give_it() {
    let mut w = Window::new("taken-away", &[]);
    fs::write(w.home.join("b.txt"), "").unwrap();
    until(&mut w, "b.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    w.run(Cmd::Split);
    let untouched = |w: &mut Window, what: &str| {
        ends(w);
        w.draw(Vec::new(), NONE);
        assert_eq!((both_typed(w)[0], w.home.join("a.txt").is_file(), w.app.undo.len()), (Some("half.txt"), true, 0), "{what}");
    };
    let begin = |w: &mut Window| {
        // (Taken away by the test's own hand, as nothing does it: a field that goes from under the keys leaves them
        // nobody's for a second.)
        w.app.tabs.shown_mut().panes[0].renaming = None;
        w.draw(Vec::new(), NONE);
        pause(w);
        if w.app.tabs.shown().focused == 1 {
            w.run(Cmd::OtherPane);
        }
        select(w, &["a.txt"]);
        w.press(NONE, Key::F2);
        w.type_text("half");
    };
    // New folder makes none, and says why; the field goes on.
    begin(&mut w);
    w.press(CTRL_SHIFT, Key::N);
    assert_eq!(said(&w), TYPED);
    untouched(&mut w, "Ctrl+Shift+N");
    assert!(!w.home.join("New folder").exists());
    w.type_text("-");
    assert_eq!(typed(&w), Some("half-.txt"));
    w.press(NONE, Key::Backspace);
    // Nor New file from the menu, nor F2 on another item.
    w.run(Cmd::NewFile(None));
    select(&mut w, &["b.txt"]);
    w.press(NONE, Key::F2);
    assert_eq!(said(&w), TYPED);
    untouched(&mut w, "F2 on another");

    for (what, mods, key) in [("F6", NONE, Key::F6), ("Ctrl+L", CTRL, Key::L), ("Ctrl+I", CTRL, Key::I)] {
        begin(&mut w);
        w.press(mods, key);
        untouched(&mut w, what);
        // It waits for a click in it: what is typed is not its, and Escape is not either.
        w.type_text("b");
        w.press(NONE, Key::Escape);
        untouched(&mut w, what);
        w.press(NONE, Key::Escape);
    }
    // Another window gets the keyboard.
    begin(&mut w);
    w.draw(vec![Event::WindowFocused(false)], NONE);
    w.draw(vec![Event::WindowFocused(true)], NONE);
    untouched(&mut w, "another window");

    // With nothing typed the field is simply another's.
    begin(&mut w);
    w.press(NONE, Key::Escape);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    select(&mut w, &["b.txt"]);
    w.press(NONE, Key::F2);
    assert_eq!(typed(&w), Some("b.txt"));
    w.press(CTRL_SHIFT, Key::N);
    until(&mut w, "the folder is in rename", |app| renames(app, "New folder"));
    assert_eq!(w.app.undo.len(), 1);
    // Another folder: the name is given up.
    w.type_text("half");
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.run(Cmd::Back);
    assert!(w.app.tabs.pane().renaming.is_none() && w.home.join("New folder").is_dir());
}

#[test]
fn a_command_does_not_write_a_half_typed_bookmark_s_name() {
    let mut w = Window::new("mark-command", &["sub"]);
    w.press(CTRL, Key::D);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    w.type_text("half");
    w.press(CTRL_SHIFT, Key::N);
    ends(&mut w);
    assert_eq!((w.bookmarks().as_str(), w.app.sidebar.renaming.is_some()), ("~/sub\n", true));
}

#[test]
fn a_command_refused_for_a_waiting_name_gives_its_field_the_keyboard() {
    for (tag, how) in [("in-view", 0), ("scrolled", 1), ("filtered", 2)] {
        let mut w = Window::new(&format!("refused-{tag}"), &[]);
        for i in 10..70 {
            fs::write(w.home.join(format!("m{i}.txt")), "").unwrap();
        }
        until(&mut w, "they are listed", |app| app.tabs.pane().entries().len() == 62);
        w.run(Cmd::Split);
        select(&mut w, &["m12.txt"]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text("half");
        w.press(NONE, Key::F6);
        w.press(NONE, Key::F6);
        // It waits: Enter is not its own.
        assert!(w.app.ctx.memory(|m| m.focused()).is_none(), "{tag}");
        select(&mut w, &["m60.txt"]);
        match how {
            1 => w.app.tabs.pane_mut().scroll = Scroll::Focus,
            2 => {
                w.press(CTRL, Key::I);
                w.type_text("m6");
            }
            _ => {}
        }
        w.draw(Vec::new(), NONE);
        w.draw(Vec::new(), NONE);
        // Refused, and what the status row says is true at once.
        if how == 1 {
            w.press(NONE, Key::F2); // on m60.txt
        } else {
            w.press(CTRL_SHIFT, Key::N);
        }
        assert_eq!((said(&w), typed(&w)), (TYPED, Some("half.txt")), "{tag}");
        w.draw(Vec::new(), NONE);
        assert!(w.labels.iter().any(|(label, _)| label.starts_with("m12.txt, ")), "{tag}: in view");
        w.type_text("-");
        w.press(NONE, Key::Enter);
        until(&mut w, "it has the old name's text", |app| app.running() == 0 && app.roots.home.join("half-.txt").is_file());
        ends(&mut w);
        assert_eq!((w.app.undo.len(), w.home.join("New folder").exists()), (1, false), "{tag}");
    }
}

/// What is typed for the bookmark's name.
fn mark_typed(w: &Window) -> Option<&str> {
    w.app.sidebar.renaming.as_ref().map(|name| name.text.as_str())
}

#[test]
fn an_item_s_name_is_not_begun_while_a_bookmark_s_is_typed_and_a_sheet_gives_the_keyboard_back_only_to_the_field_that_had_it() {
    let mut w = Window::new("mark-and-item", &[]);
    select(&mut w, &["sub"]);
    w.press(CTRL, Key::D);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    w.type_text("mark");
    // F2 on an item: refused, and the bookmark's field has the keyboard.
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    assert_eq!((typed(&w), said(&w), mark_typed(&w)), (None, TYPED, Some("mark")));
    w.type_text("Z");
    assert_eq!(mark_typed(&w), Some("markZ"));
    // A sheet over it, which is given up: the field had the keyboard, and has it again.
    let sheet_comes_and_goes = |w: &mut Window| {
        w.app.run(Cmd::Delete);
        ready(w);
        assert!(sheet(w).is_some());
        w.press(NONE, Key::Escape);
        w.draw(Vec::new(), NONE);
        assert!(sheet(w).is_none());
    };
    sheet_comes_and_goes(&mut w);
    w.type_text("!");
    assert_eq!(mark_typed(&w), Some("markZ!"));
    // It waits, the filter having been typed into and closed: after a sheet it waits still, and no letter is its own.
    w.press(CTRL, Key::I);
    w.press(NONE, Key::Escape);
    assert!(w.app.ctx.memory(|m| m.focused()).is_none());
    sheet_comes_and_goes(&mut w);
    assert!(w.app.ctx.memory(|m| m.focused()).is_none());
    w.type_text("x");
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((mark_typed(&w), w.bookmarks().as_str(), w.home.join("a.txt").is_file(), w.app.undo.len()), (Some("markZ!"), "~/sub\n", true, 0));
    // A click in it, and Enter writes it.
    let field = w.app.ctx.read_response(sidebar::field_id()).unwrap().rect;
    w.click_at(field.right_center() - vec2(10.0, 0.0), PointerButton::Primary, NONE);
    w.press(NONE, Key::Enter);
    w.wait(|app| app.sidebar.listed.bookmarks[0].name == "markZ!");
}

#[test]
fn a_held_enter_that_answered_a_sheet_gives_no_name() {
    let mut w = Window::new("held-enter", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    w.app.run(Cmd::Delete);
    ready(&mut w);
    assert!(sheet(&w).is_some());
    // Enter goes down, which answers the sheet (No: it deletes for good), and stays down.
    let enter = |repeat: bool| Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat, modifiers: NONE };
    w.draw(vec![enter(false)], NONE);
    for _ in 0..4 {
        w.draw(vec![enter(true)], NONE);
        w.draw(Vec::new(), NONE);
    }
    ends(&mut w);
    assert_eq!((sheet(&w), typed(&w), w.home.join("a.txt").is_file(), w.app.undo.len()), (None, Some("half.txt"), true, 0));
    w.draw(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: NONE }], NONE);
    // The field has the keyboard, and Enter pressed anew gives the name.
    w.type_text("Z");
    assert_eq!(typed(&w), Some("halfZ.txt"));
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("halfZ.txt").is_file());
}

/// Down in the open menu until this entry has the keyboard, which Enter then chooses.
pub(super) fn down_to(w: &mut Window, entry: &str) {
    let at = w.find(entry).unwrap_or_else(|| panic!("no {entry} in the menu: {:?}", w.labels));
    for _ in 0..30 {
        w.press(NONE, Key::ArrowDown);
        let focused = w.app.ctx.memory(|m| m.focused()).and_then(|id| w.app.ctx.read_response(id));
        if focused.is_some_and(|focused| at.contains(focused.rect.center())) {
            return;
        }
    }
    panic!("Down does not reach {entry}");
}

#[test]
fn an_open_menu_has_the_keys_and_none_of_them_gives_the_name() {
    let mut w = Window::new("menu-keys", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    w.press(SHIFT, Key::F10);
    assert!(w.menu_open());
    let untouched = |w: &mut Window, what: &str| {
        ends(w);
        assert_eq!((w.home.join("a.txt").is_file(), w.app.undo.len(), w.tabs().as_str()), (true, 0, "[Home]"), "{what}");
    };
    // Ctrl+Tab is no Tab, and the letters are not the field's.
    w.press(CTRL, Key::Tab);
    w.type_text("q");
    untouched(&mut w, "Ctrl+Tab");
    assert_eq!((w.menu_open(), typed(&w)), (true, Some("half.txt")));
    // Escape closes it and nothing else; the field has the keyboard again.
    w.press(NONE, Key::Escape);
    assert_eq!((w.menu_open(), typed(&w)), (false, Some("half.txt")));
    w.type_text("Z");
    assert_eq!(typed(&w), Some("halfZ.txt"));
    // The arrows and Enter are the menu's: they choose in it (Rename, which is under way), and give no name.
    w.press(SHIFT, Key::F10);
    down_to(&mut w, "Rename");
    w.press(NONE, Key::Enter);
    untouched(&mut w, "Down, Enter");
    assert_eq!((w.menu_open(), typed(&w)), (false, Some("halfZ.txt")));
    w.type_text("!");
    assert_eq!(typed(&w), Some("halfZ!.txt"));
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("halfZ!.txt").is_file());
}

#[test]
fn the_click_that_brings_the_window_back_gives_no_name() {
    let mut w = Window::new("window-back", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    let field = w.app.ctx.read_response(rename::id(w.app.tabs.pane().id())).unwrap().rect;
    let beside = w.app.panes[0].center() + vec2(0.0, 150.0);
    let press = |pressed: bool| Event::PointerButton { pos: beside, button: PointerButton::Primary, pressed, modifiers: NONE };
    let untouched = |w: &mut Window, what: &str| {
        ends(w);
        assert_eq!((typed(w), w.home.join("a.txt").is_file(), w.app.undo.len()), (Some("half.txt"), true, 0), "{what}");
    };
    // A press while another window has the keyboard.
    w.draw(vec![Event::WindowFocused(false)], NONE);
    w.draw(vec![Event::PointerMoved(beside), press(true)], NONE);
    w.draw(vec![press(false)], NONE);
    untouched(&mut w, "without the keyboard");
    // The press that brings it back comes in one frame with it.
    w.time += 1.0;
    w.draw(vec![Event::WindowFocused(true), Event::PointerMoved(beside), press(true)], NONE);
    w.draw(vec![press(false)], NONE);
    untouched(&mut w, "as the keyboard comes back");
    // A click in the field, and one elsewhere then gives the name as ever.
    w.time += 1.0;
    w.click_at(field.left_center() + vec2(60.0, 0.0), PointerButton::Primary, NONE);
    w.press(NONE, Key::End);
    w.type_text("!");
    assert_eq!(typed(&w), Some("half.txt!"));
    w.click_at(beside, PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("half.txt!").is_file());
}

#[test]
fn escape_elsewhere_leaves_a_waiting_bookmark_s_name() {
    let mut w = Window::new("mark-escape", &["sub"]);
    w.press(CTRL, Key::D);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    w.type_text("mark");
    // The filter is typed into: Escape is the filter's, and then the selection's.
    w.press(CTRL, Key::I);
    w.type_text("f");
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.tabs.pane().filtering, mark_typed(&w), w.shown().1), (false, Some("mark"), vec!["f.txt".to_string()]));
    w.press(NONE, Key::Escape);
    assert_eq!((mark_typed(&w), w.shown().1), (Some("mark"), Vec::new()));
    // In its own field, Escape gives the name up.
    let field = w.app.ctx.read_response(sidebar::field_id()).unwrap().rect;
    w.click_at(field.right_center() - vec2(10.0, 0.0), PointerButton::Primary, NONE);
    w.press(NONE, Key::Escape);
    assert_eq!((mark_typed(&w), w.bookmarks().as_str()), (None, "~/sub\n"));
}

#[test]
fn f2_on_the_item_whose_name_waits_keeps_what_was_typed() {
    let mut w = Window::new("f2-again", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    // It waits: the filter was typed into, and closed.
    w.press(CTRL, Key::I);
    w.press(NONE, Key::Escape);
    assert!(w.app.ctx.memory(|m| m.focused()).is_none());
    w.app.said = None;
    w.press(NONE, Key::F2);
    assert_eq!((typed(&w), said(&w)), (Some("half.txt"), ""));
    w.type_text("Z");
    assert_eq!(typed(&w), Some("halfZ.txt"));
    // And while it has the keyboard, too.
    w.press(NONE, Key::F2);
    w.type_text("!");
    assert_eq!(typed(&w), Some("halfZ!.txt"));
}

#[test]
fn a_bookmark_s_name_out_of_view_waits_as_an_item_s_does() {
    let mut w = Window::new("mark-out-of-view", &[]);
    for i in 0..12 {
        let folder = w.home.join(format!("d{i:02}"));
        fs::create_dir(&folder).unwrap();
        w.app.run(Cmd::EditBookmarks(Edit::Add(folder)));
    }
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 12);
    w.draw(Vec::new(), NONE);
    let last = w.home.join("d11");
    let seen = |w: &mut Window| {
        w.draw(Vec::new(), NONE);
        w.app.ctx.read_response(sidebar::field_id()).is_some_and(|field| field.rect.bottom() <= w.size.y && field.rect.top() >= 0.0)
    };
    // Begun in a window too low for its row, it is brought into view.
    w.size.y = 360.0;
    assert!(w.find("d11").unwrap().top() > w.size.y);
    w.run(Cmd::RenameBookmark(last.clone()));
    for _ in 0..6 {
        w.draw(Vec::new(), NONE); // it scrolls into view
    }
    assert!(seen(&mut w));
    w.type_text("half");
    assert_eq!(mark_typed(&w), Some("half"));
    // Scrolled away, Enter writes nothing and brings it back; seen again, Enter writes it.
    let over = pos2(28.0, 200.0); // the sidebar
    w.draw(vec![Event::PointerMoved(over), Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 300.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: NONE }], NONE);
    for _ in 0..20 {
        w.draw(Vec::new(), NONE); // until the wheel has come to rest
    }
    assert!(!seen(&mut w));
    w.press(NONE, Key::Enter);
    for _ in 0..6 {
        w.draw(Vec::new(), NONE);
    }
    assert!(seen(&mut w));
    assert_eq!((mark_typed(&w), w.app.sidebar.listed.bookmarks[11].name.as_str()), (Some("half"), "d11"));
    w.type_text("-way");
    w.press(NONE, Key::Enter);
    w.wait(|app| app.sidebar.listed.bookmarks[11].name == "half-way");
}

#[test]
fn a_new_name_s_field_has_nothing_of_the_one_before_to_undo() {
    let mut w = Window::new("name-undo", &[]);
    fs::write(w.home.join("b.txt"), "").unwrap();
    until(&mut w, "b.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("first");
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("first.txt").is_file());
    // The next name is typed in a field that egui knows by the same id: what it kept of the first, to undo, is not this one's.
    select(&mut w, &["b.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.press(CTRL, Key::Z);
    assert_eq!((typed(&w), w.app.undo.len()), (Some("b.txt"), 1));
    // Its own is.
    w.type_text("second");
    assert_eq!(typed(&w), Some("second.txt"));
    w.time += 2.0;
    w.draw(Vec::new(), NONE);
    w.press(CTRL, Key::Z);
    assert_eq!(typed(&w), Some("b.txt"));
}

#[test]
fn a_job_s_end_selects_nothing_where_the_user_has_chosen_since() {
    let mut w = Window::new("chosen-since", &[]);
    for name in ["mine.txt", "other.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    lists(&mut w, &["sub", "a.txt", "mine.txt", "other.txt"]);
    let all = ["sub", "a.txt", "mine.txt", "other.txt", "other copy.txt"];
    select(&mut w, &["other.txt"]);
    w.app.run(Cmd::Duplicate);
    select(&mut w, &["mine.txt"]); // while it runs
    until(&mut w, "it has ended", |app| app.running() == 0 && listed(app).len() == all.len());
    assert_eq!(w.shown(), at("", &["mine.txt"]));
    w.press(NONE, Key::Delete);
    ends(&mut w);
    assert!(!w.home.join("mine.txt").exists() && w.names().len() == 4);
    // With nothing chosen since, what it made is what the next key is for.
    select(&mut w, &["a.txt"]);
    w.app.run(Cmd::Duplicate);
    until(&mut w, "it is selected", |app| app.running() == 0 && app.tabs.pane().selected_paths() == [app.roots.home.join("a copy.txt")]);
}

#[test]
fn a_key_pressed_as_the_question_before_closing_goes_by_itself_does_nothing() {
    let mut w = Window::new("stop-stray", &[]);
    fs::write(w.home.join("sub/a.txt"), "old").unwrap();
    let copy = |w: &mut Window| w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    // As a sheet of its own (the job's question waits behind it), and over the job's question, which goes with it.
    for over in [false, true] {
        select(&mut w, &["sub"]);
        copy(&mut w);
        if over {
            asks(&mut w);
        }
        w.app.stop_first();
        ready(&mut w);
        assert!(w.find("Keep working").is_some(), "{over}: {:?}", w.labels);
        // The job ends, and the question with it; the Enter that was meant for "Keep working" comes just then.
        w.app.jobs.iter().for_each(|row| row.job.cancel());
        until(&mut w, "the job has ended", |app| app.running() == 0);
        assert_eq!((sheet(&w), w.find("Keep working")), (None, None), "{over}");
        w.press(NONE, Key::Enter);
        assert_eq!(w.shown(), at("", &["sub"]), "{over}");
        // A moment later it is meant for what is selected.
        w.time += 1.0;
        w.press(NONE, Key::Enter);
        assert_eq!(w.shown(), at("sub", &[]), "{over}");
        w.press(Modifiers::ALT, Key::ArrowUp);
        assert_eq!(w.shown().0, "", "{over}");
    }
}

/// Which buttons of the sheet are outlined as the one that Enter presses, and which are written in the colour of an error.
fn marked(w: &mut Window, labels: &[&str]) -> (Vec<String>, Vec<String>) {
    (0..10).for_each(|_| w.draw(Vec::new(), NONE)); // until the sheet has come with all of its colour
    let t = rustop_common::cur();
    let at: Vec<(String, Rect)> = labels.iter().map(|label| (label.to_string(), *w.labels_named(label).iter().max_by_key(|rect| rect.top() as i32).unwrap())).collect();
    let outlined = |rect: &Rect| w.shapes.iter().any(|shape| matches!(shape, egui::Shape::Rect(r) if r.stroke.color == t.accent && r.stroke.width > 0.0 && r.rect.center().distance(rect.center()) < 1.0 && (r.rect.width() - rect.width()).abs() < 4.0));
    // On whatever fill a button has here: the harness draws with egui's own fills, whatever scheme is in use outside it.
    let widgets = w.app.ctx.global_style().visuals.widgets.clone();
    let fills = [t.surface, t.raised, t.bg, widgets.inactive.weak_bg_fill, widgets.hovered.weak_bg_fill, widgets.active.weak_bg_fill, widgets.open.weak_bg_fill, widgets.noninteractive.weak_bg_fill];
    let red = |rect: &Rect| w.shapes.iter().any(|shape| matches!(shape, egui::Shape::Text(text) if rect.contains(text.visual_bounding_rect().center()) && text.galley.job.sections.iter().any(|part| fills.iter().any(|fill| part.format.color == t.on(*fill, t.error)))));
    let names = |is: &dyn Fn(&Rect) -> bool| at.iter().filter(|(_, rect)| is(rect)).map(|(label, _)| label.clone()).collect();
    (names(&outlined), names(&red))
}

#[test]
fn the_button_that_enter_presses_is_the_one_outlined_and_the_one_that_destroys_is_marked() {
    let mut w = Window::new("outlined", &["sub"]);
    let one = |name: &str| vec![name.to_string()];
    select(&mut w, &["f.txt"]);
    w.app.run(Cmd::Delete);
    ready(&mut w);
    assert_eq!(marked(&mut w, &["Cancel", "Delete"]), (one("Cancel"), one("Delete")));
    for on in ["Cancel", "Delete", "Cancel"] {
        w.press(NONE, Key::Tab);
        assert_eq!(marked(&mut w, &["Cancel", "Delete"]), (one(on), one("Delete")));
    }
    w.press(NONE, Key::Escape);
    // A question that destroys nothing has nothing in red.
    w.app.run(Cmd::SelectMatching);
    ready(&mut w);
    assert!(marked(&mut w, &["Cancel", "Select"]).1.is_empty());
}

#[test]
fn where_a_retry_cannot_help_skip_is_what_enter_presses() {
    let mut w = Window::new("no-retry", &[]);
    std::os::unix::fs::symlink("../a.txt", w.home.join("sub/a.txt")).unwrap();
    w.app.start(Op::Copy(vec![(w.home.join("sub/a.txt"), w.home.join("a.txt"))]));
    until(&mut w, "both are looked at", |app| matches!(&app.sheet, Some(Sheet::Asked(asked)) if asked.sides.is_some()));
    ready(&mut w);
    assert!(w.find("Link").is_some(), "what comes is a link: {:?}", w.labels);
    w.click("Replace", PointerButton::Primary, NONE);
    until(&mut w, "it can't be", |app| matches!(&app.sheet, Some(Sheet::Asked(asked)) if matches!(asked.question, Question::Failed { .. })));
    ready(&mut w);
    assert!(w.find("“a.txt” is a link to what it would replace").is_some() && w.find("For all the rest").is_none(), "{:?}", w.labels);
    assert_eq!(marked(&mut w, &["Cancel", "Skip", "Retry"]).0, ["Skip"]);
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert!(!w.home.join("a.txt").is_symlink() && w.app.sheet.is_none());
    // Where it can, Retry is, as ever.
    use std::os::unix::fs::PermissionsExt;
    let may = |w: &Window, mode| fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(mode)).unwrap();
    may(&w, 0o555);
    w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/b.txt"))]));
    asks(&mut w);
    assert_eq!(marked(&mut w, &["Cancel", "Skip", "Retry"]).0, ["Retry"]);
    may(&w, 0o755);
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert!(w.home.join("sub/b.txt").is_file());
}
