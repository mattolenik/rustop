//! What a job's end, a listing or an answer changes under what is open or held: a menu, a press.

use super::ops::{ends, lists, select, until};
use super::*;
use crate::ops::Op;

/// Home with `sub/`, `a.txt`, `b.txt` and `c.txt`.
fn window(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    for name in ["b.txt", "c.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    lists(&mut w, &["sub", "a.txt", "b.txt", "c.txt"]);
    w
}

/// Where the row of this name is, on the name and beside it.
fn row(w: &mut Window, name: &str) -> (egui::Pos2, egui::Pos2) {
    w.draw(Vec::new(), NONE);
    let rect = w.labels.iter().find(|(label, _)| label.starts_with(name)).unwrap_or_else(|| panic!("no {name} in {:?}", w.labels)).1;
    (pos2(rect.left() + 40.0, rect.center().y), pos2(w.size.x - 40.0, rect.center().y))
}

#[test]
fn a_menu_acts_on_what_it_was_opened_for_though_a_job_ends_under_it() {
    let mut w = window("menu-job");
    fs::create_dir(w.home.join("sub/many")).unwrap();
    for n in 0..300 {
        fs::write(w.home.join(format!("sub/many/{n}")), "").unwrap();
    }
    select(&mut w, &["b.txt"]);
    w.draw(Vec::new(), NONE);
    // A copy into the folder shown, begun after `b.txt` was selected, and the menu of `b.txt` while it runs.
    w.app.start(Op::Copy(vec![(w.home.join("sub/many"), w.home.join("many"))]));
    w.app.jobs.last_mut().unwrap().job.set_paused(true);
    let at = row(&mut w, "b.txt").0;
    w.click_at(at, PointerButton::Secondary, NONE);
    assert_eq!((w.menu_open(), w.app.running()), (true, 1));
    w.app.jobs.last_mut().unwrap().job.set_paused(false);
    until(&mut w, "the copy has ended", |app| app.running() == 0 && app.tabs.pane().entries().len() == 5);
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!((w.menu_open(), w.shown()), (true, at_home(&["b.txt"])));
    w.click("Move to Trash", PointerButton::Primary, NONE);
    ends(&mut w);
    assert!(w.home.join("many").is_dir() && !w.home.join("b.txt").exists());
}

fn at_home(selected: &[&str]) -> (String, Vec<String>) {
    at("", selected)
}

#[test]
fn a_menu_closes_once_what_it_was_opened_for_is_no_longer_that() {
    // Its item goes: it does not become the folder's menu, nor one of nothing.
    let mut w = window("menu-gone");
    let at = row(&mut w, "b.txt").0;
    w.click_at(at, PointerButton::Secondary, NONE);
    assert!(w.menu_open() && w.find("Move to Trash").is_some());
    fs::remove_file(w.home.join("b.txt")).unwrap();
    until(&mut w, "it is listed no more", |app| app.tabs.pane().entries().len() == 3);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.menu_open(), w.find("Move to Trash"), w.find("New folder")), (false, None, None));
    // Something else is selected by whatever it is: a job that began after the menu opened, a request from outside.
    let at = row(&mut w, "c.txt").0;
    w.click_at(at, PointerButton::Secondary, NONE);
    assert!(w.menu_open());
    let other = [w.home.join("a.txt")];
    w.app.tabs.pane_mut().select_paths(&other);
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!((w.menu_open(), w.shown()), (false, at_home(&["a.txt"])));
    // The folder's menu, and the pane shows another folder.
    w.app.tabs.pane_mut().select_none();
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Menu);
    assert!(w.menu_open() && w.find("New folder").is_some());
    let sub = Place::Folder(w.home.join("sub"));
    w.app.tabs.pane_mut().go(sub);
    w.app.list_focused();
    w.settle();
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!((w.menu_open(), w.find("New folder")), (false, None));
    // One that only goes on being listed stays: another file comes into the folder.
    let at = row(&mut w, "f.txt").0;
    w.click_at(at, PointerButton::Secondary, NONE);
    fs::write(w.home.join("sub/new.txt"), "").unwrap();
    until(&mut w, "it is listed", |app| app.tabs.pane().entries().len() == 3);
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    assert!(w.menu_open() && w.find("Move to Trash").is_some());
}

#[test]
fn one_click_opens_the_row_that_was_pressed_or_nothing() {
    let mut w = window("press-relisted");
    w.app.settings.single_click = true;
    let beside = row(&mut w, "a.txt").1;
    w.button(beside, PointerButton::Primary, true, NONE);
    // A folder is listed above it before the button is let go: `sub` is where `a.txt` was.
    fs::create_dir(w.home.join("aaa")).unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 5);
    w.draw(Vec::new(), NONE);
    assert_eq!(row(&mut w, "sub").1, beside);
    w.button(beside, PointerButton::Primary, false, NONE);
    w.settle();
    w.draw(Vec::new(), NONE);
    assert_eq!(w.shown(), at_home(&[]), "`sub` is neither opened nor selected");
    // Let go over the row that was pressed, it is opened as ever.
    w.time += 1.0;
    let beside = row(&mut w, "sub").1;
    w.click_at(beside, PointerButton::Primary, NONE);
    assert_eq!(w.shown().0, "sub");
}

#[test]
fn the_name_s_column_grows_with_a_name_that_got_longer() {
    let mut w = window("longer-name");
    // (A listing takes a moment here: the frame after it is asked for comes before its answer, as it mostly does.)
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), |req, roots| {
        if matches!(req, Req::List(..)) {
            std::thread::sleep(Duration::from_millis(100));
        }
        worker::answer(req, roots)
    });
    w.size = vec2(2000.0, 500.0);
    w.run(Cmd::Reload);
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    let size = |w: &mut Window| w.find("Size").unwrap().left();
    let before = size(&mut w);
    let long = format!("{}.txt", "a much longer name ".repeat(8));
    fs::rename(w.home.join("a.txt"), w.home.join(&long)).unwrap();
    w.app.run(Cmd::Reload);
    w.draw(Vec::new(), NONE);
    assert!(w.app.tabs.pane().entries().iter().all(|e| e.name != *long), "drawn before the answer");
    let name = std::ffi::OsString::from(&long);
    until(&mut w, "it is listed", move |app| app.tabs.pane().entries().iter().any(|e| e.name == name));
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    assert!(size(&mut w) > before + 100.0, "{} after {before}", size(&mut w));
}
