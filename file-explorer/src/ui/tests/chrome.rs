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

    // What is typed in the path field of the tab shown stays while others are closed, and goes with that tab.
    (0..3).for_each(|_| w.run(Cmd::DuplicateTab(0)));
    for (close, stays) in [(Cmd::CloseTabAt(0), true), (Cmd::CloseOtherTabs(0), true), (Cmd::CloseTabAt(0), false)] {
        if w.app.tabs.len() == 1 {
            w.run(Cmd::NewTab);
            w.run(Cmd::Tab(0));
        }
        let close = if let Cmd::CloseOtherTabs(_) = close { Cmd::CloseOtherTabs(w.app.tabs.active()) } else { close };
        w.run(Cmd::EditLocation);
        w.app.location.as_mut().unwrap().text = "/half/typed".into();
        w.run(close.clone());
        assert_eq!(w.app.location.as_ref().map(|path| path.text.as_str()), stays.then_some("/half/typed"), "{close:?}");
    }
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
    // Listed again, as at every change in it, the button does not come to life for the moment until it is asked anew.
    w.run(Cmd::Reload);
    assert!(!w.app.can_make());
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

/// What a menu has: the labels of its entries, a line between its parts.
fn entries(items: &[menu::MenuItem]) -> Vec<String> {
    let label = |item: &menu::MenuItem| match item {
        menu::MenuItem::Cmd { label, .. } | menu::MenuItem::Sub(label, _) => label.clone(),
        menu::MenuItem::App { name, .. } => name.clone(),
        menu::MenuItem::Separator => "-".into(),
    };
    items.iter().map(label).collect()
}

#[test]
fn what_a_menu_has_goes_by_what_it_is_of() {
    use super::ops::{lists, select};
    let mut w = Window::new("menus-2", &[]);
    fs::write(w.home.join("packed.zip"), "").unwrap();
    lists(&mut w, &["sub", "a.txt", "packed.zip"]);
    // An archive is unpacked right after it is opened: not at the end of what changes it.
    select(&mut w, &["packed.zip"]);
    assert_eq!(entries(&menu::context(&w.app, true))[..5], ["Open", "Open with", "Extract here", "Extract to…", "Quick Look"]);
    // Paste is of a folder: a file's menu has none, a folder's says where it goes, and the folder's own has it.
    let pastes = |w: &Window, on_item| entries(&menu::context(&w.app, on_item)).into_iter().filter(|label| label.starts_with("Paste")).collect::<Vec<_>>();
    select(&mut w, &["a.txt"]);
    assert_eq!(pastes(&w, true), [""; 0]);
    assert!(!entries(&menu::context(&w.app, true)).contains(&"Extract here".to_string()));
    select(&mut w, &["sub"]);
    assert_eq!(pastes(&w, true), ["Paste into folder"]);
    select(&mut w, &["sub", "a.txt"]);
    assert_eq!(pastes(&w, true), [""; 0], "of several it would go into none of them");
    select(&mut w, &[]);
    assert_eq!(pastes(&w, false), ["Paste"]);
    // New file is an entry while there is only the empty one to make, and a menu once there are templates.
    assert!(matches!(menu::context(&w.app, false).get(1), Some(menu::MenuItem::Cmd { label, cmd: Cmd::NewFile(None), .. }) if label == "New file"));
    w.app.templates = vec![w.home.join("Templates/Letter.txt")];
    assert!(matches!(menu::context(&w.app, false).get(1), Some(menu::MenuItem::Sub(label, files)) if label == "New file" && entries(files) == ["Empty file", "Letter.txt"]));
    // Sort by says which way the key goes that it goes by; chosen again, the other way.
    let orders = |w: &Window| menu::main(&w.app).iter().find_map(|item| if let menu::MenuItem::Sub(label, items) = item { (label == "Sort by").then(|| entries(items)) } else { None }).unwrap();
    assert_eq!(orders(&w), ["Name ↑", "Size", "Modified", "Kind"]);
    w.run(Cmd::SortBy(SortKey::Name));
    assert_eq!(orders(&w), ["Name ↓", "Size", "Modified", "Kind"]);
    w.run(Cmd::SortBy(SortKey::Modified));
    assert_eq!(orders(&w), ["Name", "Size", "Modified ↑", "Kind"]);
}

#[test]
fn a_bookmark_opens_in_a_window_of_its_own_too() {
    let mut w = Window::new("bookmark-window", &[]);
    w.app.run(Cmd::EditBookmarks(Edit::Add(w.home.join("sub"))));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    // (Under the row of the list that is called so too.)
    let bookmark = w.labels_named("sub").into_iter().find(|rect| rect.left() < 100.0).unwrap().center();
    w.click_at(bookmark, PointerButton::Secondary, NONE);
    for entry in ["Open in new tab", "Open in new window", "Rename", "Remove"] {
        assert!(w.labels.iter().any(|(label, _)| label == entry), "no {entry} in {:?}", w.labels);
    }
}

/// Until what Tab found for `~/su` is shown under the path field.
fn found(w: &mut Window) {
    for _ in 0..1000 {
        w.draw(Vec::new(), NONE);
        if ["sub/", "sub2/", "summary.txt"].iter().all(|name| w.labels.iter().any(|(label, _)| label == name)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("nothing was found: {:?}", w.labels);
}

#[test]
fn the_arrows_go_through_what_tab_found_for_a_path_and_enter_takes_it() {
    let mut w = Window::new("path-arrows", &[]);
    fs::create_dir(w.home.join("sub2")).unwrap();
    fs::write(w.home.join("summary.txt"), "").unwrap();
    super::ops::lists(&mut w, &["sub", "sub2", "a.txt", "summary.txt"]);
    let text = |w: &Window| w.app.location.as_ref().map(|path| path.text.clone()).unwrap_or_default();
    w.press(CTRL, Key::L);
    w.type_text("~/su");
    // Before Tab has found anything the arrows are the field's, as ever.
    w.press(NONE, Key::ArrowDown);
    assert_eq!(text(&w), "~/su");
    w.press(NONE, Key::Tab);
    found(&mut w);
    // Down and Up go through them, round and round; each is in the field as it is come to.
    let mut seen = Vec::new();
    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::ArrowUp, Key::ArrowUp] {
        w.press(NONE, key);
        seen.push(text(&w));
    }
    assert_eq!(seen, ["~/sub/", "~/sub2/", "~/sub/", "~/summary.txt", "~/sub2/"]);
    assert_eq!(w.shown(), at("", &[]), "the view got none of them");
    // Several at once are as many steps.
    let down = Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat: false, modifiers: NONE };
    w.draw(vec![down.clone(), down], NONE);
    w.draw(Vec::new(), NONE);
    assert_eq!(text(&w), "~/sub/");
    // Enter takes the one they are on.
    w.press(NONE, Key::ArrowUp);
    assert_eq!(text(&w), "~/summary.txt");
    w.press(NONE, Key::Enter);
    w.wait(|app| app.location.is_none());
    w.settle();
    assert_eq!(w.shown(), at("", &["summary.txt"]));
    // Typing takes them away, and the arrows are the field's again.
    w.press(CTRL, Key::L);
    w.type_text("~/su");
    w.press(NONE, Key::Tab);
    found(&mut w);
    w.type_text("m");
    w.press(NONE, Key::ArrowDown);
    assert_eq!(text(&w), "~/sum");
}

#[test]
fn a_path_that_leads_nowhere_says_so_as_every_error_does() {
    let mut w = Window::new("path-error", &[]);
    w.press(CTRL, Key::L);
    w.type_text("~/nope");
    w.press(NONE, Key::Enter);
    w.wait(|app| app.location.as_ref().is_some_and(|path| path.error.is_some()));
    assert_eq!(w.app.location.as_ref().unwrap().error.as_deref(), Some("“~/nope” can't be opened: no such file or directory"));
}

#[test]
fn an_arrow_in_the_path_field_takes_the_error_of_the_text_before_away() {
    let mut w = Window::new("path-arrow-error", &[]);
    fs::create_dir(w.home.join("sub2")).unwrap();
    w.press(CTRL, Key::L);
    w.app.location.as_mut().unwrap().text = format!("{}/su", w.home.display());
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Tab);
    super::ops::until(&mut w, "both are found", |app| app.location.as_ref().is_some_and(|path| path.text.ends_with("/sub")));
    w.app.location.as_mut().unwrap().error = Some("there is no such folder".into());
    w.press(NONE, Key::ArrowDown);
    let path = w.app.location.as_ref().unwrap();
    assert!(path.text.ends_with("/sub/") && path.error.is_none(), "{} {:?}", path.text, path.error);
}
