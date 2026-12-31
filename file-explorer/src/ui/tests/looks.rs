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

    // The other button: the folder's menu beside the name, and nothing selected; the item's on the name.
    let at = cell(&mut w, "a.txt", "Size");
    w.click_at(at, PointerButton::Secondary, NONE);
    assert!(selected(&w).is_empty() && w.menu_open() && w.find("New folder").is_some() && w.find("Rename").is_none());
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
