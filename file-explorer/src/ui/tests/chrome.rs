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

#[test]
fn a_tab_has_a_menu_that_closes_it_or_the_others_or_makes_another_of_it() {
    let mut w = Window::new("tab-menu", &[]);
    w.run(Cmd::OpenTab(Place::Folder(w.home.join("sub"))));
    w.run(Cmd::OpenTab(Place::Folder(w.home.join("sub/deep"))));
    assert_eq!(w.tabs(), "Home sub [deep]");
    // The commands: another tab of one is after it and shown; the others closed, it is the one shown.
    w.run(Cmd::DuplicateTab(1));
    assert_eq!(w.tabs(), "Home sub [sub] deep");
    w.run(Cmd::DuplicateTab(9)); // there is none
    w.run(Cmd::CloseOtherTabs(3));
    assert_eq!(w.tabs(), "[deep]");
    // Each that was closed can be opened again, the last closed first.
    w.run(Cmd::ReopenTab);
    assert_eq!(w.tabs(), "deep [Home]");
    w.run(Cmd::CloseOtherTabs(1));
    assert_eq!(w.tabs(), "[Home]");
    (0..3).for_each(|_| w.run(Cmd::ReopenTab));
    assert_eq!(w.tabs(), "Home deep sub [sub]");

    // The menu, by the other button on a tab that is not the one shown: it names that tab in what it sends.
    let tab = w.labels_named("sub")[0].center();
    w.click_at(tab, PointerButton::Secondary, NONE);
    assert!(w.menu_open() && ["Close", "Close others", "Duplicate"].iter().all(|entry| w.labels.iter().any(|(label, _)| label == entry)), "{:?}", w.labels);
    w.click("Duplicate", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "Home deep sub [sub] sub");
    let other = w.find("deep").unwrap().center();
    w.click_at(other, PointerButton::Secondary, NONE);
    w.click("Close", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "Home sub [sub] sub");
    let first = w.find("Home").unwrap().center();
    w.click_at(first, PointerButton::Secondary, NONE);
    w.click("Close others", PointerButton::Primary, NONE);
    assert_eq!((w.tabs().as_str(), w.find("New tab (Ctrl+T)")), ("[Home]", None));
}

#[test]
fn a_tab_says_where_it_is_from_home_on() {
    assert_eq!(list::folder_text("/h/Downloads".as_ref(), "/h".as_ref()), "~/Downloads");
}

#[test]
fn the_toolbar_has_a_button_for_a_new_folder_where_one_can_be_made() {
    use std::os::unix::fs::PermissionsExt;
    const TIP: &str = "New folder (Ctrl+Shift+N)";
    let mut w = Window::new("new-folder-button", &[]);
    let made = |w: &Window| w.home.join("New folder").exists() || w.home.join("sub/New folder").exists() || w.app.running() > 0;
    // Not where nothing is made: Recent, the Trash, what a search found; nor in a folder that can't be written to.
    let sub = w.home.join("sub");
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
    for place in [Place::Recent, Place::Trash, Place::Search { root: w.home.clone(), text: "a".into(), contents: false }, Place::Folder(sub.clone())] {
        w.run(Cmd::Go(place.clone()));
        // (Asked about as it is drawn, and again after each listing of it.)
        super::ops::until(&mut w, "it is known whether it can be written to", |app| app.tabs.pane().place().folder().is_none() || app.makes_in.as_ref().is_some_and(|(_, known)| known.is_some()));
        w.click(TIP, PointerButton::Primary, NONE);
        // (Tried, it would be asked about: the folder can't be written to.)
        (0..20).for_each(|_| {
            std::thread::sleep(Duration::from_millis(5));
            w.draw(Vec::new(), NONE);
        });
        assert!(!made(&w) && w.app.sheet.is_none() && w.app.jobs.is_empty() && w.app.tabs.pane().renaming.is_none(), "{place:?}");
    }
    // Made writable, it is asked about again when it is listed anew.
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    w.run(Cmd::Reload);
    super::ops::until(&mut w, "it can be written to", |app| app.makes_in.as_ref().is_some_and(|(_, known)| *known == Some(true)));
    w.click(TIP, PointerButton::Primary, NONE);
    super::ops::until(&mut w, "the folder is made", |app| app.roots.home.join("sub/New folder").is_dir());
    // A narrow window has it in its menu only.
    w.size.x = 690.0;
    assert_eq!(w.find(TIP), None);
    w.size.x = 700.0;
    assert!(w.find(TIP).is_some());
}
