//! The toolbar, the tabs, the path field and the menus: what the second look at the window added to them.

use super::*;

#[test]
fn the_filter_s_field_says_what_it_is_and_has_a_button_that_takes_it_away() {
    let mut w = Window::new("filter-close", &["sub"]);
    w.press(CTRL, Key::I);
    w.type_text("f");
    assert_eq!((w.names(), status::text(w.app.tabs.pane())), (vec!["f.txt".to_string()], "1 of 2 items".to_string()));
    // (Hidden files are none of those that the filter leaves out.)
    w.click("Close the filter", PointerButton::Primary, NONE);
    let pane = w.app.tabs.pane();
    assert_eq!((w.names(), pane.filtering, pane.filter(), status::text(pane)), (vec!["deep".to_string(), "f.txt".into()], false, "", "2 items".to_string()));
    assert_eq!(w.find("Close the filter"), None);
}
