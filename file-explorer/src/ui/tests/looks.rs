//! What the visual review asked for, where it is more than paint.

use super::ops::{lists, until};
use super::*;

const SHIFT: Modifiers = Modifiers::SHIFT;

/// The item of this name in the list: its icon and name.
fn item(w: &mut Window, name: &str) -> Rect {
    w.draw(Vec::new(), NONE);
    let row = format!("{name}, ");
    w.labels.iter().find(|(label, _)| label.starts_with(&row)).unwrap_or_else(|| panic!("no {name} in {:?}", w.labels)).1
}

/// In its row, under the header of this column.
fn cell(w: &mut Window, name: &str, column: &str) -> egui::Pos2 {
    let (row, column) = (item(w, name), w.find(column).unwrap());
    pos2(column.center().x, row.center().y)
}

fn selected(w: &Window) -> Vec<String> {
    w.shown().1
}

#[test]
fn a_row_of_the_list_is_one_thing_to_click() {
    let mut w = Window::new("looks-row", &[]);
    for name in ["b.txt", "c.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    lists(&mut w, &["sub", "a.txt", "b.txt", "c.txt"]);
    // A click under Size, Modified or Kind selects the row, with Ctrl and Shift as on the name.
    let at = cell(&mut w, "a.txt", "Size");
    w.click_at(at, PointerButton::Primary, NONE);
    assert_eq!(selected(&w), ["a.txt"]);
    let at = cell(&mut w, "c.txt", "Kind");
    w.click_at(at, PointerButton::Primary, SHIFT);
    assert_eq!(selected(&w), ["a.txt", "b.txt", "c.txt"]);
    let at = cell(&mut w, "b.txt", "Modified");
    w.click_at(at, PointerButton::Primary, CTRL);
    assert_eq!(selected(&w), ["a.txt", "c.txt"]);

    // A press there that moves is a rubber band, which the press alone is not; from the name it would drag the file.
    let (from, to) = (cell(&mut w, "b.txt", "Modified"), cell(&mut w, "c.txt", "Modified"));
    w.button(from, PointerButton::Primary, true, NONE);
    assert_eq!(selected(&w), ["a.txt", "c.txt"]);
    for step in [0.5, 1.0] {
        w.draw(vec![Event::PointerMoved(from + (to - from) * step)], NONE);
    }
    w.button(to, PointerButton::Primary, false, NONE);
    assert_eq!((selected(&w), w.app.drags.busy()), (vec!["b.txt".into(), "c.txt".into()], false));
    w.time += 1.0;

    // The other button: the item's menu beside the name as on it, and the row selected (`tests/rows.rs` has the rest).
    let at = cell(&mut w, "a.txt", "Size");
    w.click_at(at, PointerButton::Secondary, NONE);
    assert!(selected(&w) == ["a.txt"] && w.menu_open() && w.find("New folder").is_none() && w.find("Rename").is_some());
    w.press(NONE, Key::Escape);
    let at = item(&mut w, "a.txt").center();
    w.click_at(at, PointerButton::Secondary, NONE);
    assert!(selected(&w) == ["a.txt"] && w.find("Rename").is_some());
    w.press(NONE, Key::Escape);

    // Two clicks anywhere in a row open it.
    let at = cell(&mut w, "sub", "Modified");
    for pressed in [true, false, true, false] {
        w.button(at, PointerButton::Primary, pressed, NONE);
    }
    until(&mut w, "the folder is shown", |app| app.tabs.pane().place().folder().is_some_and(|folder| folder.ends_with("sub")));
}

#[test]
fn ctrl_l_selects_the_path_which_is_typed_over() {
    let mut w = Window::new("looks-path", &["sub"]);
    let typed = |w: &Window| w.app.location.as_ref().map(|path| path.text.clone());
    w.press(CTRL, Key::L);
    assert_eq!(typed(&w).as_deref(), Some("~/sub/"), "with ~ for Home");
    w.type_text("~/s");
    assert_eq!(typed(&w).as_deref(), Some("~/s"), "only what was typed");
    w.type_text("ub/deep");
    w.press(NONE, Key::Enter);
    until(&mut w, "the path is gone to", |app| app.location.is_none());
    assert_eq!(w.shown(), at("sub/deep", &[]));
    // An arrow first, and what is typed goes on from the folder; in Home the path is `~/`.
    w.run(Cmd::Home);
    w.press(CTRL, Key::L);
    assert_eq!(typed(&w).as_deref(), Some("~/"));
    w.press(NONE, Key::ArrowRight);
    w.type_text("sub");
    assert_eq!(typed(&w).as_deref(), Some("~/sub"));
    // A path that is begun by typing it is not selected: the next letter follows the first.
    w.press(NONE, Key::Escape);
    w.type_text("/");
    w.type_text("tmp");
    assert_eq!(typed(&w).as_deref(), Some("/tmp"));
}

/// Whether anything drawn in the last frame says exactly this.
fn says(w: &Window, text: &str) -> bool {
    w.labels.iter().any(|(label, _)| label == text)
}

#[test]
fn what_went_wrong_is_said_by_name_and_without_the_system_s_number() {
    use super::ops::{asks, ends, select};
    use std::os::unix::fs::PermissionsExt;
    let mut w = Window::new("looks-errors", &[]);
    w.run(Cmd::Split);
    // A folder that may not be read: its name, and the reason as the sentence goes on with it.
    let deep = w.home.join("sub/deep");
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o000)).unwrap();
    w.run(Cmd::Go(Place::Folder(deep.clone())));
    w.wait(|app| app.tabs.pane().error().is_some());
    w.draw(Vec::new(), NONE);
    assert!(says(&w, "“deep” can't be read: permission denied"), "{:?}", w.labels);
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();

    // A job that stops at a folder it can't write to: that folder's name and what the system said, and the path from Home on. Left out, the thing is listed by its name.
    w.run(Cmd::Go(Place::Folder(w.home.clone())));
    w.run(Cmd::OtherPane);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.run(Cmd::OtherPane);
    fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(0o555)).unwrap();
    select(&mut w, &["a.txt"]);
    w.run(Cmd::CopyToOther);
    asks(&mut w);
    w.draw(Vec::new(), NONE);
    // (From Home on, which is the computer's own here: `list::folder_text` has a test of its own.)
    assert!(says(&w, "Copying “a.txt” stopped at “a.txt”") && says(&w, "“sub” can't be written to: permission denied") && !w.labels.iter().any(|(label, _)| label.contains("os error")), "{:?}", w.labels);
    w.click("Skip", PointerButton::Primary, NONE);
    ends(&mut w);
    fs::set_permissions(w.home.join("sub"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(said(&w), "Nothing was copied: 1 left out");
    assert_eq!(jobs::left_out("/a/sub\ndir".as_ref(), "Permission denied (os error 13)"), "“sub dir”: permission denied");
    // Whatever is said in the status row has no number in it either.
    w.app.say("“x” can't be opened: No such file or directory (os error 2)".into());
    assert_eq!(said(&w), "“x” can't be opened: No such file or directory");
}

#[test]
fn the_folders_heading_and_a_search_s_name() {
    let mut w = Window::new("looks-words", &[]);
    for by in [GroupBy::Kind, GroupBy::Size] {
        w.run(Cmd::GroupBy(by));
        assert_eq!(w.app.tabs.pane().rows()[0], crate::pane::Row::Header("Folders".into()), "{by:?}");
    }
    let pane = w.app.tabs.pane();
    w.run(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: "zzz".into(), contents: false });
    assert_eq!(title(w.app.tabs.pane().place(), &w.home), "“zzz” in Home");
}

#[test]
fn many_tabs_keep_a_width_and_the_one_shown_is_in_view() {
    let mut w = Window::new("looks-tabs", &[]);
    w.size = vec2(700.0, 500.0);
    for _ in 0..11 {
        w.run(Cmd::NewTab);
    }
    let tabs = |w: &mut Window| w.labels_named("Home").into_iter().filter(|rect| rect.top() < 36.0 && rect.height() > 20.0).collect::<Vec<_>>();
    w.draw(Vec::new(), NONE); // the strip is scrolled as it is drawn
    let new_tab = w.find("New tab (Ctrl+T)").unwrap();
    // Twelve do not fit: each is as wide as eight letters of its name need, and the strip is scrolled to the last, which
    // is shown.
    let all = tabs(&mut w);
    assert!(all.len() >= 5 && all.iter().all(|tab| tab.width() >= 108.0), "{all:?}");
    let last = all.iter().map(|tab| tab.right()).fold(f32::MIN, f32::max);
    assert!(last <= new_tab.left() && last > new_tab.left() - 20.0, "{all:?} {new_tab:?}");
    // The first, shown again, is all in view again.
    w.run(Cmd::Tab(0));
    for _ in 0..3 {
        w.draw(Vec::new(), NONE); // (each frame asks for the next until it is there)
    }
    let first = tabs(&mut w).into_iter().map(|tab| tab.left()).fold(f32::MAX, f32::min);
    assert!((0.0..20.0).contains(&first), "{first}");
}

#[test]
fn the_places_have_menus() {
    let mut w = Window::new("looks-places", &["sub"]);
    // In the sidebar: the toolbar's crumbs have the same names.
    let place = |w: &mut Window, name: &str| w.labels_named(name).into_iter().find(|rect| rect.left() < 20.0).unwrap().center();
    let home = place(&mut w, "Home");
    w.click_at(home, PointerButton::Secondary, NONE);
    assert!(w.menu_open() && w.find("Open in new window").is_some());
    w.click("Open in new tab", PointerButton::Primary, NONE);
    assert_eq!((w.tabs(), w.menu_open()), ("sub [Home]".into(), false));
    // The Trash's: it is emptied from there, once there is something in it.
    let trash = place(&mut w, "Trash");
    w.click_at(trash, PointerButton::Secondary, NONE);
    assert!(w.find("Open in new tab").is_some() && w.find("Open in new window").is_none() && w.find("Empty Trash…").is_some());
    w.click("Empty Trash…", PointerButton::Primary, NONE);
    assert!(w.app.sheet.is_none() && w.app.running() == 0, "greyed out: nothing is asked or done");
    w.press(NONE, Key::Escape);
    let recent = place(&mut w, "Recent");
    w.click_at(recent, PointerButton::Secondary, NONE);
    w.click("Open in new tab", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "sub Home [Recent]");
}

#[test]
fn quick_look_says_the_pixels_of_a_picture_that_has_them() {
    use crate::look::Look;
    let mut w = Window::new("look-svg", &["sub"]);
    // An SVG has none of its own, under a name in whatever capitals.
    for name in ["LOGO.SVG", "logo.svg"] {
        fs::write(w.home.join("sub").join(name), r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="red"/></svg>"#).unwrap();
    }
    crate::thumbs::write(&w.home.join("sub/p.png"), &egui::ColorImage::filled([300, 200], egui::Color32::RED), &crate::thumbs::Meta { uri: String::new(), mtime: 0, size: None }).unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 5);
    for (name, pixels) in [("LOGO.SVG", None), ("logo.svg", None), ("p.png", Some("300 × 200 pixels"))] {
        let row = w.names().iter().position(|listed| listed == name).unwrap();
        w.app.tabs.pane_mut().click(row, Default::default());
        w.press(NONE, Key::Space);
        until(&mut w, "a picture is shown", |app| app.quick.as_ref().and_then(|quick| quick.look()).is_some_and(|look| matches!(look, Look::Picture(..))));
        w.draw(Vec::new(), NONE);
        let said = w.labels.iter().find_map(|(text, _)| text.split(" · ").find(|part| part.ends_with("pixels")));
        assert_eq!(said, pixels, "{name}: {:?}", w.labels);
        w.press(NONE, Key::Escape);
    }
}
