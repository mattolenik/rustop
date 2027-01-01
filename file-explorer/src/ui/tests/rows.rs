//! A row of the list is one thing: for every button of the pointer and for what is dropped on it. The folder's own
//! menu is under the rows, on the crumb of the place shown, and in ⋯.

use super::ops::{lists, select};
use super::*;
use crate::dnd::{Dnd, DndAction, Event as Heard};
use crate::ui::drag::Target;

/// Home with `sub/`, `a.txt` and `b.txt`.
fn window(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    fs::write(w.home.join("b.txt"), "").unwrap();
    lists(&mut w, &["sub", "a.txt", "b.txt"]);
    w
}

/// The item of this name as it is drawn: the icon and the name, as high as its row or tile.
fn item(w: &mut Window, name: &str) -> Rect {
    w.draw(Vec::new(), NONE);
    w.labels.iter().rfind(|(label, _)| label == name || label.starts_with(&format!("{name}, "))).unwrap_or_else(|| panic!("no {name} in {:?}", w.labels)).1
}

/// In the row of this name, far right of the name.
fn beside(w: &mut Window, name: &str) -> egui::Pos2 {
    pos2(w.app.panes[0].right() - 40.0, item(w, name).center().y)
}

/// The other button there: whether a menu came, whether it is the items', and what is selected. The menu is closed again.
fn menu_at(w: &mut Window, at: egui::Pos2) -> (bool, bool, Vec<String>) {
    w.click_at(at, PointerButton::Secondary, NONE);
    let seen = (w.menu_open(), w.find("Move to Trash").is_some(), w.shown().1);
    w.press(NONE, Key::Escape);
    assert!(!w.menu_open());
    seen
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn the_other_button_anywhere_in_a_row_has_the_item_s_menu() {
    let mut w = window("row-menu");
    // Beside the name: the row is selected, and the menu is its own.
    let at = beside(&mut w, "a.txt");
    assert_eq!(menu_at(&mut w, at), (true, true, names(&["a.txt"])));
    // Another row: that one alone. One of several selected: all of them.
    let at = beside(&mut w, "b.txt");
    assert_eq!(menu_at(&mut w, at), (true, true, names(&["b.txt"])));
    select(&mut w, &["sub", "b.txt"]);
    assert_eq!(menu_at(&mut w, at), (true, true, names(&["sub", "b.txt"])));
    // The middle button beside a folder's name opens it in a tab; beside a file's it does nothing.
    w.click_at(at, PointerButton::Middle, NONE);
    assert_eq!(w.app.tabs.len(), 1);
    let at = beside(&mut w, "sub");
    w.click_at(at, PointerButton::Middle, NONE);
    assert_eq!((w.app.tabs.len(), w.app.tabs.pane().place().clone()), (2, Place::Folder(w.home.join("sub"))));
}

#[test]
fn the_folder_s_own_menu_is_under_the_rows_and_on_its_crumb() {
    let mut w = window("folder-menu");
    select(&mut w, &["a.txt"]);
    // Under the last row.
    let last = item(&mut w, "b.txt");
    assert_eq!(menu_at(&mut w, pos2(last.center().x, last.bottom() + last.height() / 2.0)), (true, false, names(&[])));
    // On the crumb of the folder shown (the first thing called so from the top: the sidebar's is under it): what was
    // selected no longer is, as on the empty space, and the menu is of the folder.
    select(&mut w, &["a.txt"]);
    w.click("Home", PointerButton::Secondary, NONE);
    assert!(w.menu_open() && w.find("New folder").is_some() && w.find("Move to Trash").is_none() && w.shown().1.is_empty(), "{:?}", w.shown());
    w.click("Properties", PointerButton::Primary, NONE);
    assert!(matches!(w.app.sheet, Some(sheets::Sheet::Properties(_))), "the folder's");
    w.press(NONE, Key::Escape);
    // Not on a crumb of a folder above it: that one is not shown.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.click("Home", PointerButton::Secondary, NONE);
    assert!(!w.menu_open());
    w.click("sub", PointerButton::Secondary, NONE);
    assert!(w.menu_open() && w.find("New folder").is_some());
    w.press(NONE, Key::Escape);
    // A place that is no folder has its one crumb, and what its own menu has.
    w.run(Cmd::Go(Place::Recent));
    w.click("Recent", PointerButton::Secondary, NONE);
    assert!(w.menu_open() && w.find("Select all").is_some() && w.find("New folder").is_none());
}

#[test]
fn a_list_that_scrolls_ends_with_a_row_of_empty_space() {
    let mut w = Window::new("row-spare", &["sub"]);
    for i in 0..60 {
        fs::write(w.home.join(format!("sub/file {i:02}")), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 62);
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::End);
    w.draw(Vec::new(), NONE);
    // Scrolled as far as it goes, with the wheel too.
    let middle = w.app.panes[0].center();
    w.draw(vec![Event::PointerMoved(middle), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -50.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: NONE }], NONE);
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    let last = item(&mut w, "file 59");
    let room = w.app.panes[0].bottom() - last.bottom();
    assert!(room >= last.height() - 0.5 && room < 2.0 * last.height(), "{room} under a row of {}", last.height());
    assert_eq!(menu_at(&mut w, pos2(last.center().x, last.bottom() + last.height() / 2.0)), (true, false, names(&[])));
}

#[test]
fn all_of_a_folder_s_row_takes_what_is_dropped() {
    let mut w = window("row-drop");
    w.app.drags.dnd = Some(Dnd::standin(&w.app.ctx));
    w.draw(Vec::new(), NONE);
    let (home, pane) = (w.home.clone(), w.app.tabs.pane().id());
    let (folder, file) = (beside(&mut w, "sub"), beside(&mut w, "a.txt"));
    w.app.drags.dnd.as_mut().unwrap().feed(Heard::Over { pos: folder, own: false, files: true, actions: DndAction::Copy | DndAction::Move });
    w.draw(Vec::new(), NONE);
    w.app.drags.dnd.as_mut().unwrap().feed(Heard::Files(vec!["/elsewhere/x".into()]));
    w.draw(Vec::new(), NONE);
    w.wait(|app| app.drags.settled());
    w.draw(Vec::new(), NONE);
    // Beside the folder's name it is the folder; beside a file's it is the folder shown, as under the rows.
    assert_eq!(w.app.target_at(folder), Some(Target::Item(pane, home.join("sub"))));
    assert_eq!(w.app.drags.says.as_deref(), Some("Copying “x” to “sub”"));
    assert_eq!(w.app.target_at(file), Some(Target::Pane(home.clone())));
}

#[test]
fn the_icons_and_the_columns_are_as_they_were() {
    let mut w = window("row-other-views");
    // Icons: the other button on the icon or the name is the item's, in the space right of the tiles the folder's.
    w.press(CTRL, Key::Num1);
    let tile = item(&mut w, "a.txt");
    assert_eq!(menu_at(&mut w, tile.center()), (true, true, names(&["a.txt"])));
    let right = w.app.panes[0].right() - 40.0;
    assert_eq!(menu_at(&mut w, pos2(right, tile.center().y)), (true, false, names(&[])));
    // Columns: a file is its icon and name, and beside them is the column's own space.
    w.press(CTRL, Key::Num3);
    super::columns(&mut w);
    let file = item(&mut w, "a.txt");
    assert_eq!(menu_at(&mut w, file.center()), (true, true, names(&["a.txt"])));
    assert_eq!(menu_at(&mut w, pos2(file.right() + 30.0, file.center().y)), (true, false, names(&[])));
    let place = w.app.tabs.pane().place().clone();
    w.click_at(pos2(file.right() + 30.0, file.center().y), PointerButton::Primary, NONE);
    assert_eq!((w.shown().1, w.app.tabs.pane().place().clone()), (names(&[]), place), "a click there selects nothing");
}

#[test]
fn what_a_view_says_is_in_its_middle_and_the_list_keeps_its_headers() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = Window::new("view-says", &[]);
    let empty = w.home.join("empty");
    fs::create_dir(&empty).unwrap();
    w.run(Cmd::Go(Place::Folder(empty.clone())));
    // Where it is said, from the middle of the pane; and whether the list's headers are there.
    let said = |w: &mut Window, text: &str| {
        let at = w.find(text).unwrap_or_else(|| panic!("no {text} in {:?}", w.labels)).center() - w.app.panes[0].center();
        (at.x.abs() < 1.0 && at.y.abs() < 40.0, w.find("Name").is_some())
    };
    assert_eq!(said(&mut w, "Empty folder"), (true, true));
    fs::set_permissions(&empty, fs::Permissions::from_mode(0o000)).unwrap();
    w.run(Cmd::Reload);
    w.wait(|app| app.tabs.pane().error().is_some());
    assert_eq!(said(&mut w, "“empty” can't be read: permission denied"), (true, true), "as what is empty, and not in a corner");
    w.press(CTRL, Key::Num1);
    assert_eq!(said(&mut w, "“empty” can't be read: permission denied"), (true, false));
    fs::set_permissions(&empty, fs::Permissions::from_mode(0o755)).unwrap();
    // A search that has found nothing yet says that it is looking, in the same place.
    let pane = w.app.tabs.pane_mut();
    pane.set_view(View::List);
    pane.go(Place::Search { root: empty, text: "x".into(), contents: true });
    assert_eq!(said(&mut w, "Searching…"), (true, true));
}

#[test]
fn the_wheel_beside_an_open_menu_scrolls_nothing_behind_it() {
    let mut w = Window::new("menu-wheel", &["sub"]);
    for i in 0..60 {
        fs::write(w.home.join(format!("sub/file {i:02}")), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 62);
    let top = |w: &mut Window| item(w, "file 05").top();
    let was = top(&mut w);
    let at = beside(&mut w, "file 03");
    let wheel = |w: &mut Window, at: egui::Pos2| {
        w.draw(vec![Event::PointerMoved(at), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -3.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: NONE }], NONE);
        (0..10).for_each(|_| w.draw(Vec::new(), NONE));
    };
    w.click_at(at, PointerButton::Secondary, NONE);
    assert!(w.menu_open());
    // Far from the menu, over the list.
    wheel(&mut w, at + vec2(-400.0, 250.0));
    assert_eq!((top(&mut w), w.menu_open()), (was, true));
    // With the menu gone it scrolls as ever.
    w.press(NONE, Key::Escape);
    wheel(&mut w, at + vec2(-400.0, 250.0));
    assert!(top(&mut w) < was - 20.0, "{} from {was}", top(&mut w));
}

#[test]
fn the_icons_end_short_of_the_scroll_handle_when_there_is_one() {
    let mut w = Window::new("grid-handle", &[]);
    let folder = w.home.join("many");
    fs::create_dir(&folder).unwrap();
    (0..6).for_each(|i| fs::write(folder.join(format!("t{i:03}")), "").unwrap());
    w.run(Cmd::Go(Place::Folder(folder.clone())));
    w.press(CTRL, Key::Num1);
    // How much more room is right of the first line's last tile than left of its first.
    let more_at_the_right = |w: &mut Window| {
        (0..12).for_each(|_| w.draw(Vec::new(), NONE));
        let tiles: Vec<Rect> = w.labels.iter().filter(|(label, _)| label.len() == 4 && label.starts_with('t')).map(|(_, rect)| *rect).collect();
        let top = tiles.iter().map(|tile| tile.top()).fold(f32::INFINITY, f32::min);
        let line: Vec<f32> = tiles.iter().filter(|tile| tile.top() < top + 1.0).map(|tile| tile.center().x).collect();
        let (first, last) = (line.iter().copied().fold(f32::INFINITY, f32::min), line.iter().copied().fold(0.0, f32::max));
        assert!(line.len() > 2, "{line:?}");
        (w.app.panes[0].right() - last) - (first - w.app.panes[0].left())
    };
    // All in view: the tiles are spread over all of the width.
    let more = more_at_the_right(&mut w);
    assert!(more.abs() < 0.5, "{more}");
    // More than are in view: the handle has its room beside the last tile, as beside a row of the list.
    (6..300).for_each(|i| fs::write(folder.join(format!("t{i:03}")), "").unwrap());
    w.wait(|app| app.tabs.pane().entries().len() == 300);
    let more = more_at_the_right(&mut w);
    assert!((more - crate::ui::menu::GUTTER).abs() < 0.5, "{more}");
}

#[test]
fn a_rubber_band_that_was_cut_off_is_over() {
    for way in ["a new tab", "another view", "another launch"] {
        let mut w = Window::new("band-cut", &[]);
        for n in 10..70 {
            fs::write(w.home.join(format!("b{n}.txt")), "").unwrap();
        }
        super::ops::until(&mut w, "all are listed", |app| app.tabs.pane().entries().len() == 62);
        let (to, asked) = std::sync::mpsc::channel();
        w.app.session.asked = asked;
        let (first, last) = (beside(&mut w, "a.txt"), beside(&mut w, "b13.txt"));
        w.button(first, PointerButton::Primary, true, NONE);
        w.draw(vec![Event::PointerMoved(last)], NONE);
        w.draw(vec![Event::PointerMoved(last)], NONE);
        assert_eq!(w.shown().1, ["a.txt", "b10.txt", "b11.txt", "b12.txt", "b13.txt"], "{way}");
        match way {
            "a new tab" => w.run(Cmd::NewTab),
            "another view" => w.run(Cmd::SetView(crate::pane::View::Icons)),
            _ => {
                to.send(crate::ipc::Request::Open(vec![w.home.join("sub")])).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                w.settle();
                w.draw(Vec::new(), NONE);
                assert_eq!(w.app.tabs.len(), 1, "what another launch asks for waits while a button is down");
            }
        }
        w.draw(Vec::new(), NONE);
        w.button(last, PointerButton::Primary, false, NONE);
        match way {
            "a new tab" => w.run(Cmd::CloseTab),
            "another view" => w.run(Cmd::SetView(crate::pane::View::List)),
            _ => {
                super::ops::until(&mut w, "it is shown once the button is up", |app| app.tabs.len() == 2);
                w.settle();
                w.run(Cmd::CloseTab);
            }
        }
        w.time += 1.0;
        assert_eq!(w.shown().1.len(), 5, "{way}");
        // The next band is another one: what the first had is no longer in view.
        let middle = w.app.panes[0].center();
        w.draw(vec![Event::PointerMoved(middle), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -200.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: NONE }], NONE);
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        let last = beside(&mut w, "b68.txt");
        let first = beside(&mut w, "b69.txt") + vec2(0.0, 25.0); // under the rows, where a press alone chooses nothing
        w.button(first, PointerButton::Primary, true, NONE);
        w.draw(vec![Event::PointerMoved(last)], NONE);
        w.draw(vec![Event::PointerMoved(last)], NONE);
        w.button(last, PointerButton::Primary, false, NONE);
        assert_eq!(w.shown().1, ["b68.txt", "b69.txt"], "{way}");
    }
}

#[test]
fn a_pointer_that_rests_lights_nothing_once_the_keys_are_used() {
    for view in [crate::pane::View::List, crate::pane::View::Icons, crate::pane::View::Columns] {
        let mut w = window(&format!("rests-{view:?}"));
        w.run(Cmd::SetView(view));
        let at = item(&mut w, "b.txt").center();
        let lit = |w: &Window| {
            let t = rustop_common::cur();
            w.shapes.iter().any(|shape| matches!(shape, egui::Shape::Rect(r) if r.fill == t.surface && r.rect.contains(at) && r.rect.height() < 200.0))
        };
        let moved = |w: &mut Window, by: f32| (0..2).for_each(|_| w.draw(vec![Event::PointerMoved(at + vec2(by, 0.0))], NONE));
        moved(&mut w, 0.0);
        assert!(lit(&w), "{view:?}");
        w.press(NONE, Key::Home);
        assert_eq!((lit(&w), w.shown().1), (false, names(&["sub"])), "{view:?}");
        w.draw(Vec::new(), NONE);
        assert!(!lit(&w), "{view:?}: it rests still");
        w.draw(vec![Event::PointerMoved(at + vec2(2.0, 0.0))], NONE);
        w.draw(Vec::new(), NONE);
        assert!(lit(&w), "{view:?}: it moved");
        // By a command too.
        w.press(CTRL, Key::A);
        w.press(NONE, Key::Escape);
        assert!(!lit(&w), "{view:?}");
    }
}

#[test]
fn the_columns_are_where_they_are_whether_the_folder_scrolls_or_not() {
    let mut w = window("columns-stay");
    let at = |w: &mut Window| ["Size", "Modified", "Kind"].map(|title| w.find(title).unwrap().left());
    let short = at(&mut w);
    for n in 0..60 {
        fs::write(w.home.join(format!("c{n}")), "").unwrap();
    }
    super::ops::until(&mut w, "all are listed", |app| app.tabs.pane().entries().len() == 63);
    w.draw(Vec::new(), NONE);
    assert_eq!(at(&mut w), short);
}

#[test]
fn a_button_whose_release_is_never_told_holds_up_no_other_launch() {
    let mut w = window("pointer-gone");
    let (to, asked) = std::sync::mpsc::channel();
    w.app.session.asked = asked;
    let at = beside(&mut w, "a.txt");
    w.button(at, PointerButton::Primary, true, NONE);
    to.send(crate::ipc::Request::Open(vec![w.home.join("sub")])).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    w.settle();
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.tabs.len(), 1);
    w.draw(vec![Event::PointerGone], NONE);
    super::ops::until(&mut w, "it is shown", |app| app.tabs.len() == 2);
}
