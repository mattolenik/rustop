//! New names for several at once, selecting by a pattern, and a new folder with what is selected.

use super::merged::{look_for, paths};
use super::ops::{asks, ends, lists, select, typed, until, TYPED};
use super::*;
use sheets::Sheet;

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

fn window(tag: &str, names: &[&str]) -> Window {
    let w = Window::new(tag, &["sub"]);
    fs::remove_dir_all(w.home.join("sub/deep")).unwrap();
    fs::remove_file(w.home.join("sub/f.txt")).unwrap();
    for name in names {
        fs::write(w.home.join("sub").join(name), name).unwrap();
    }
    let mut w = w;
    w.run(Cmd::Reload);
    lists(&mut w, names);
    w
}

fn said(w: &Window) -> &str {
    w.app.said.as_ref().map_or("", |(what, _)| what.as_str())
}

/// What the sheet says under its list, and whether that is what is wrong; None if the sheet is not there.
fn summary(w: &mut Window) -> Option<(String, bool)> {
    w.draw(Vec::new(), NONE);
    if let Some(Sheet::RenameMany(many)) = &w.app.sheet { Some(many.summary()) } else { None }
}

fn clash(text: &str) -> Option<(String, bool)> {
    Some((text.into(), true))
}

fn fine(text: &str) -> Option<(String, bool)> {
    Some((text.into(), false))
}

/// What each file in `sub` has in it, which is the name it began with.
fn contents(w: &Window, names: &[&str]) -> Vec<String> {
    names.iter().map(|name| fs::read_to_string(w.home.join("sub").join(name)).unwrap()).collect()
}

/// F2, and the rule that numbers them from `start` on, with no name before the number.
fn number(w: &mut Window, start: u64) {
    w.press(NONE, Key::F2);
    asks(w);
    w.click("Number", PointerButton::Primary, NONE);
    let Some(Sheet::RenameMany(many)) = &mut w.app.sheet else { panic!("no sheet") };
    many.rules[2] = crate::rename::Rule::Number { name: String::new(), start, digits: 1 };
    w.draw(Vec::new(), NONE);
}

#[test]
fn several_are_renamed_by_each_rule_and_each_is_one_undo() {
    let mut w = window("many", &["IMG 1.jpg", "IMG 2.jpg", "img 3.png", "other.txt"]);
    select(&mut w, &["IMG 1.jpg", "IMG 2.jpg", "img 3.png"]);
    w.press(NONE, Key::F2);
    // In its first moment Enter is not its own; and with no other names there is nothing to do.
    w.press(NONE, Key::Enter);
    asks(&mut w);
    w.press(NONE, Key::Enter);
    assert_eq!((summary(&mut w), w.app.running()), (fine("0 of 3 get another name"), 0));
    w.type_text("IMG");
    w.press(NONE, Key::Tab);
    w.type_text("Trip");
    assert!(w.find("IMG 1.jpg → Trip 1.jpg").is_some(), "{:?}", w.labels);
    w.press(NONE, Key::Enter);
    lists(&mut w, &["other.txt", "Trip 1.jpg", "Trip 2.jpg", "Trip 3.png"]);
    assert_eq!((w.app.sheet.is_none(), said(&w)), (true, "Renamed 3 items"));
    assert_eq!(w.shown().1, ["Trip 1.jpg", "Trip 2.jpg", "Trip 3.png"]);
    w.press(CTRL, Key::Z);
    lists(&mut w, &["IMG 1.jpg", "IMG 2.jpg", "img 3.png", "other.txt"]);
    assert_eq!((said(&w), w.app.undo.len()), ("Undo: Renamed 3 items", 0));
    w.press(CTRL, Key::Y);
    lists(&mut w, &["other.txt", "Trip 1.jpg", "Trip 2.jpg", "Trip 3.png"]);

    // A clash is said, and neither Enter nor the button does anything while it stands.
    w.press(NONE, Key::F2);
    asks(&mut w);
    w.click("Number", PointerButton::Primary, NONE);
    w.type_text("a/b");
    assert_eq!(summary(&mut w), clash("3 of 3 can't be renamed so: a name can't have a “/” in it"));
    w.press(NONE, Key::Enter);
    w.click("Rename", PointerButton::Primary, NONE);
    assert_eq!((w.app.sheet.is_some(), w.app.running()), (true, 0));
    w.press(CTRL, Key::A);
    w.type_text("Day");
    w.press(NONE, Key::Enter);
    lists(&mut w, &["Day 1.jpg", "Day 2.jpg", "Day 3.png", "other.txt"]);
    // What was typed for one rule is there again when it is come back to.
    w.press(NONE, Key::F2);
    asks(&mut w);
    w.click("Add text", PointerButton::Primary, NONE);
    w.type_text("-x");
    w.click("Number", PointerButton::Primary, NONE);
    w.click("Add text", PointerButton::Primary, NONE);
    assert!(w.find("Day 3.png → Day 3-x.png").is_some());
    w.click("Before the name", PointerButton::Primary, NONE);
    assert!(w.find("Day 3.png → -xDay 3.png").is_some());
    // Escape leaves them all.
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.sheet.is_none(), w.app.running(), w.app.undo.len()), (true, 0, 2));
}

#[test]
fn a_shift_and_a_clash_with_a_bystander() {
    let mut w = window("many-shift", &["1.txt", "2.txt", "3.txt", "5.txt"]);
    select(&mut w, &["1.txt", "2.txt", "3.txt"]);
    number(&mut w, 3);
    assert_eq!(summary(&mut w), clash("1 of 3 can't be renamed so: something else has this name"));
    assert!(w.find("3.txt → 5.txt · Something else has this name").is_some());
    // It goes away, and with that the clash.
    fs::remove_file(w.home.join("sub/5.txt")).unwrap();
    until(&mut w, "no clash", |app| matches!(&app.sheet, Some(Sheet::RenameMany(many)) if !many.summary().1));
    w.press(NONE, Key::Escape);
    // Each takes the name of the next.
    number(&mut w, 2);
    w.press(NONE, Key::Enter);
    lists(&mut w, &["2.txt", "3.txt", "4.txt"]);
    assert_eq!((contents(&w, &["2.txt", "3.txt", "4.txt"]), w.shown().1.len(), w.app.undo.len()), (vec!["1.txt".into(), "2.txt".into(), "3.txt".into()], 3, 1));
    w.press(CTRL, Key::Z);
    lists(&mut w, &["1.txt", "2.txt", "3.txt"]);
    assert_eq!((contents(&w, &["1.txt", "2.txt", "3.txt"]), w.shown().1.len()), (vec!["1.txt".into(), "2.txt".into(), "3.txt".into()], 3));
}

#[test]
fn among_the_results_the_disk_is_asked_before_anything_is_renamed() {
    let mut w = window("many-results", &["1.txt", "2.txt", "3.txt"]);
    look_for(&mut w, "?.txt");
    until(&mut w, "found", |app| !app.tabs.pane().loading() && app.tabs.pane().entries().len() == 3);
    let sorted = |app: &App| {
        let mut paths = paths(app);
        paths.sort();
        paths
    };
    let known = sorted(&w.app).len();
    let chosen = |w: &Window| w.app.tabs.pane().selected().len();
    select(&mut w, &["1.txt", "2.txt"]);
    w.press(NONE, Key::F2);
    asks(&mut w);
    w.click("Add text", PointerButton::Primary, NONE);
    // In the way, and no pane knows.
    fs::write(w.home.join("sub/1-new.txt"), "theirs").unwrap();
    w.type_text("-new");
    assert_eq!(summary(&mut w), fine("2 of 2 get another name"));
    w.press(NONE, Key::Enter);
    until(&mut w, "the worker finds it", |app| matches!(&app.sheet, Some(Sheet::RenameMany(many)) if many.summary().1));
    assert_eq!((summary(&mut w), w.app.running()), (clash("1 of 2 can't be renamed so: something else has this name"), 0));
    assert_eq!(contents(&w, &["1.txt", "2.txt", "1-new.txt"]), ["1.txt", "2.txt", "theirs"]);
    w.press(NONE, Key::Escape);

    // Each takes the next one's name: all are listed after it, and selected.
    select(&mut w, &["1.txt", "2.txt", "3.txt"]);
    number(&mut w, 2);
    // One is gone by then: it is left out, and they are shown again before anything is done.
    fs::rename(w.home.join("sub/3.txt"), w.home.join("sub/away")).unwrap();
    w.press(NONE, Key::Enter);
    until(&mut w, "it is left out", |app| matches!(&app.sheet, Some(Sheet::RenameMany(many)) if many.summary().0.contains("gone")));
    assert_eq!(summary(&mut w), fine("2 of 2 get another name · 1 item is gone and was left out"));
    fs::rename(w.home.join("sub/away"), w.home.join("sub/3.txt")).unwrap();
    w.press(NONE, Key::Escape);
    number(&mut w, 2);
    w.press(NONE, Key::Enter);
    until(&mut w, "renamed", |app| app.running() == 0 && app.roots.home.join("sub/4.txt").is_file());
    let now = ["sub/2.txt", "sub/3.txt", "sub/4.txt"];
    until(&mut w, "the results follow", |app| now.iter().all(|path| sorted(app).contains(&path.to_string())));
    assert_eq!((sorted(&w.app).len(), chosen(&w), paths(&w.app).contains(&"sub/1.txt".to_string())), (known, 3, false));
    w.press(CTRL, Key::Z);
    until(&mut w, "the results follow back", |app| app.running() == 0 && paths(app).contains(&"sub/1.txt".to_string()));
    assert_eq!((sorted(&w.app).len(), chosen(&w), paths(&w.app).contains(&"sub/4.txt".to_string())), (known, 3, false));
}

#[test]
fn a_rename_that_stops_says_where_and_undoes_what_it_did() {
    let mut w = window("many-stops", &["a", "b", "c"]);
    let at = |name: &str| w.home.join("sub").join(name);
    let pairs = vec![(at("a"), at("x")), (at("b"), at("c"))];
    w.app.start(Op::Rename(pairs));
    lists(&mut w, &["b", "c", "x"]);
    // No question, a row that stays, and Undo for the one that was renamed.
    assert_eq!((w.app.sheet.is_none(), said(&w), w.app.offers_undo, w.app.jobs.len()), (true, "Renaming stopped at “b”: “c” is taken. 1 of 2 were renamed", true, 1));
    w.press(CTRL, Key::Z);
    lists(&mut w, &["a", "b", "c"]);
    assert_eq!(contents(&w, &["a", "b", "c"]), ["a", "b", "c"]);
}

#[test]
fn an_undo_that_stops_part_way_is_gone_on_with() {
    let mut w = window("many-undo-rest", &["a", "b", "c"]);
    let at = |name: &str| w.home.join("sub").join(name);
    let blocker = at("b");
    w.app.start(Op::Rename(vec![(at("a"), at("x")), (at("b"), at("y")), (at("c"), at("z"))]));
    lists(&mut w, &["x", "y", "z"]);
    // The last is put back first; then b is taken.
    fs::write(&blocker, "new").unwrap();
    w.press(CTRL, Key::Z);
    lists(&mut w, &["b", "c", "x", "y"]);
    assert_eq!(said(&w), "Undo: Renaming stopped at “y”: “b” is taken. 1 of 3 were put back, 2 left to undo");
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (1, 1));
    fs::remove_file(&blocker).unwrap();
    w.press(CTRL, Key::Z);
    lists(&mut w, &["a", "b", "c"]);
    assert_eq!((contents(&w, &["a", "b", "c"]), w.app.undo.len(), w.app.redo.len()), (vec!["a".to_string(), "b".into(), "c".into()], 0, 2));
    // Done again in two, in the order that needs; and a redo that stops keeps its rest as well.
    w.press(CTRL, Key::Y);
    lists(&mut w, &["c", "x", "y"]);
    fs::write(w.home.join("sub/z"), "new").unwrap();
    w.press(CTRL, Key::Y);
    until(&mut w, "the redo ends", |app| app.running() == 0);
    assert_eq!((w.app.undo.len(), w.app.redo.len()), (1, 1));
}

/// A ring of very many, cancelled by `cancel` while it goes through its temporary name; the files are as they were then.
fn cancelled_ring(tag: &str, cancel: fn(&mut App)) -> Window {
    const N: usize = 2000;
    let mut w = window(tag, &[]);
    let at = |i: usize| w.home.join("sub").join(format!("{i:04}"));
    (0..N).for_each(|i| fs::write(at(i), i.to_string()).unwrap());
    let ring = crate::rename::order((0..N).map(|i| (at(i), at((i + 1) % N))).collect());
    assert_eq!(ring.len(), N + 1);
    let back: Vec<_> = ring.iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect();
    let mut caught = false;
    // The job may be done before it is caught: then it is taken back whole, and tried again.
    for _ in 0..20 {
        w.app.start(Op::Rename(ring.clone()));
        while w.app.jobs.last().is_some_and(|row| row.job.progress().files < 2) {
            std::hint::spin_loop();
        }
        cancel(&mut w.app);
        until(&mut w, "it ends", |app| app.running() == 0);
        caught = !went_round(&w, N);
        if caught {
            break;
        }
        w.app.closing = false;
        w.app.start(Op::Rename(back.clone()));
        until(&mut w, "it is taken back", |app| app.running() == 0);
    }
    assert!(caught, "never caught in the ring");
    w
}

/// Whether the ring went all the way; it never ends with a name that is not one of the files'.
fn went_round(w: &Window, n: usize) -> bool {
    let sub = w.home.join("sub");
    let names: Vec<String> = fs::read_dir(&sub).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|name| name != ".dot").collect();
    assert!(names.len() == n && names.iter().all(|name| name.len() == 4), "a temporary name is left");
    let moved = names.iter().filter(|name| fs::read_to_string(sub.join(name)).unwrap().parse::<usize>().unwrap() != name.parse::<usize>().unwrap()).count();
    assert!(moved == 0 || moved == n, "{moved} have another's name");
    moved > 0
}

#[test]
fn a_ring_that_is_cancelled_or_closed_over_leaves_no_temporary_name() {
    let w = cancelled_ring("many-cancel", |app| app.jobs.last().unwrap().job.cancel());
    assert_eq!((said(&w), w.app.undo.len()), ("Renaming 2000 items was cancelled. 0 of 2000 were renamed", 0));
    // "Stop them and close": the window goes, with nothing left behind.
    let w = cancelled_ring("many-close", App::stop_and_close);
    assert!(w.app.closing && w.asked.contains(&ViewportCommand::Close));
}

/// A ring that is ended by `end` while it goes through its temporary name, with a file put in the way of taking it back.
fn stranded(tag: &str, end: fn(&mut App)) -> Window {
    const N: usize = 2000;
    let mut w = window(tag, &[]);
    let sub = w.home.join("sub");
    let at = |i: usize| sub.join(format!("{i:04}"));
    (0..N).for_each(|i| fs::write(at(i), i.to_string()).unwrap());
    let ring = crate::rename::order((0..N).map(|i| (at(i), at((i + 1) % N))).collect());
    let back: Vec<_> = ring.iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect();
    // The job may be done before it is held: then it is taken back whole, and tried again.
    for _ in 0..20 {
        w.app.start(Op::Rename(ring.clone()));
        while w.app.jobs.last().is_some_and(|row| row.job.progress().files < 2) {
            std::hint::spin_loop();
        }
        w.app.jobs.last().unwrap().job.set_paused(true);
        std::thread::sleep(Duration::from_millis(50)); // the one it was at is done
        if ring[0].1.exists() {
            // Held, there is one name that nothing has: what had it last cannot go back there now.
            let free = (0..N).map(&at).find(|path| !path.exists()).unwrap();
            fs::write(free, "in the way").unwrap();
            end(&mut w.app);
            until(&mut w, "it ends", |app| app.running() == 0);
            let (was, now) = (jobs::shown(&ring[0].0), jobs::shown(&ring[0].1));
            let told = format!("“{was}” is now called “{now}”. Renaming 2000 items was cancelled. ");
            assert!(said(&w).starts_with(&told), "{}", said(&w));
            assert!(ring[0].1.exists());
            return w;
        }
        w.app.jobs.last().unwrap().job.set_paused(false);
        until(&mut w, "it is done", |app| app.running() == 0);
        w.app.start(Op::Rename(back.clone()));
        until(&mut w, "it is taken back", |app| app.running() == 0);
    }
    panic!("never caught in the ring");
}

#[test]
fn a_file_left_under_a_temporary_name_is_said_and_keeps_the_window() {
    let mut w = stranded("many-stranded", |app| app.jobs.last().unwrap().job.cancel());
    // Its row says so until it is dismissed.
    assert_eq!(w.app.jobs.len(), 1);
    w.click("Dismiss", PointerButton::Primary, NONE);
    assert_eq!(w.app.jobs.len(), 0);
    // A window that was to close stays, to say it.
    let w = stranded("many-stranded-close", App::stop_and_close);
    assert_eq!((w.app.closing, w.app.jobs.len(), w.asked.contains(&ViewportCommand::Close)), (false, 1, false));
}

#[test]
fn while_a_name_is_typed_no_sheet_for_several_comes() {
    let mut w = window("many-waits", &["a", "b", "c"]);
    select(&mut w, &["a"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    select(&mut w, &["b", "c"]);
    for cmd in [Cmd::Rename, Cmd::NewFolderWithSelection] {
        w.run(cmd);
        assert_eq!((w.app.sheet.is_none(), said(&w), typed(&w), w.app.running()), (true, TYPED, Some("half"), 0));
        select(&mut w, &["b", "c"]);
    }
}

#[test]
fn a_pattern_selects_and_says_how_many() {
    let mut w = window("pattern", &["a.jpg", "b.JPG", "c.png"]);
    w.run(Cmd::SelectMatching);
    asks(&mut w);
    // An empty one is no answer.
    w.press(NONE, Key::Enter);
    assert!(w.app.sheet.is_some());
    // The field has the clipboard's keys, as every other.
    super::clip::text_elsewhere(&mut w, "*.jpg");
    w.press(CTRL, Key::V);
    until(&mut w, "pasted", |app| matches!(&app.sheet, Some(Sheet::Pattern(pattern)) if pattern == "*.jpg"));
    w.press(CTRL, Key::A);
    let copy = |key| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }];
    w.draw(copy(Key::C), CTRL);
    assert_eq!(w.copied.as_deref(), Some("*.jpg"));
    w.press(NONE, Key::Enter);
    assert_eq!((w.app.sheet.is_none(), w.shown().1, said(&w)), (true, vec!["a.jpg".to_string(), "b.JPG".into()], "2 items selected"));
    w.run(Cmd::SelectMatching);
    asks(&mut w);
    w.type_text("*.gif");
    w.press(NONE, Key::Enter);
    assert_eq!((w.shown().1.len(), said(&w)), (0, "No name matches “*.gif”"));
}

#[test]
fn a_new_folder_with_the_selection_is_undone_in_two() {
    let mut w = window("folder-with", &["a", "b", "c"]);
    select(&mut w, &["a", "b"]);
    w.run(Cmd::NewFolderWithSelection);
    until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
    ends(&mut w);
    let folder = w.home.join("sub/New folder");
    assert_eq!((typed(&w), w.names(), folder.join("a").is_file(), folder.join("b").is_file()), (Some("New folder"), vec!["New folder".to_string(), "c".into()], true, true));
    w.press(NONE, Key::Escape);
    w.press(CTRL, Key::Z);
    lists(&mut w, &["New folder", "a", "b", "c"]);
    w.press(CTRL, Key::Z);
    lists(&mut w, &["a", "b", "c"]);
    assert_eq!((contents(&w, &["a", "b"]), w.app.undo.len()), (vec!["a".to_string(), "b".into()], 0));
    // With nothing selected none is made.
    select(&mut w, &[]);
    w.run(Cmd::NewFolderWithSelection);
    assert_eq!((w.app.running(), w.app.jobs.len()), (0, 0));
}
