//! Searching, Recent and the groups in the window.

use super::*;
use crate::apps;
use crate::order::{GroupBy, SortKey};

fn search(w: &Window, text: &str) -> Place {
    Place::Search { root: w.home.clone(), text: text.into(), contents: false }
}

fn place(w: &Window) -> &Place {
    w.app.tabs.pane().place()
}

fn number(w: &Window) -> Option<u64> {
    w.app.tabs.pane().search.as_ref().map(|(number, _)| *number)
}

fn status(w: &Window) -> String {
    status::text(w.app.tabs.pane())
}

/// As if it were typed in the pane with the focus.
fn look_for(w: &mut Window, text: &str) {
    let pane = w.app.tabs.pane();
    let cmd = Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: text.into(), contents: false };
    w.run(cmd);
}

/// As long as nothing is to be typed for a search to begin (the field goes by the frames' time), and until it has ended.
fn pause(w: &mut Window) {
    w.time += 0.25;
    w.draw(Vec::new(), NONE);
    w.settle();
    w.draw(Vec::new(), NONE);
}

#[test]
fn a_search_from_the_field() {
    let mut w = Window::new("search", &["--select", "sub"]);
    w.press(CTRL, Key::F);
    w.type_text("lis");
    assert_eq!(place(&w).folder(), Some(&*w.home), "not while it is typed");
    pause(&mut w);
    // `listed` is hidden by a `.hidden` file.
    assert_eq!((place(&w), w.names(), status(&w)), (&search(&w, "lis"), vec![], "0 items".into()));
    // Typed on, it is another search in its place, and no step of the history.
    for _ in 0..3 {
        w.press(NONE, Key::Backspace);
    }
    assert_eq!(w.shown(), at("", &["sub"]), "emptied");
    w.type_text("f");
    w.press(NONE, Key::Enter); // at once
    assert_eq!((place(&w), w.names()), (&search(&w, "f"), vec!["f.txt".to_string()]));
    w.press(CTRL, Key::F);
    w.type_text("tx"); // in place of what was there
    pause(&mut w);
    assert_eq!((place(&w), w.names(), w.app.tabs.pane().history().0.len()), (&search(&w, "tx"), vec!["a.txt".into(), "f.txt".into()], 1));
    // Where each is, is in its row: from the folder searched on.
    for label in ["a.txt, home, ", "f.txt, sub, "] {
        assert!(w.labels.iter().any(|(name, _)| name.starts_with(label)), "{label} {:?}", w.labels);
    }
    // Escape leaves it from the field as from the list, with what was selected before.
    w.press(NONE, Key::Escape);
    assert_eq!((w.shown(), number(&w), w.app.ctx.text_edit_focused()), (at("", &["sub"]), None, false));
    w.run(Cmd::Forward);
    assert_eq!(w.names(), ["a.txt", "f.txt"]);
    w.run(Cmd::Up);
    assert_eq!(w.shown().0, "");
    // From Recent, which has no folder, Home is searched, and Escape goes back there.
    w.run(Cmd::Go(Place::Trash));
    look_for(&mut w, "tx");
    assert_eq!(place(&w), &search(&w, "tx"));
    w.run(Cmd::Escape);
    assert_eq!(place(&w), &Place::Trash);
    // In a tab of its own it has no history.
    w.run(Cmd::OpenTab(search(&w, "tx")));
    w.run(Cmd::Escape);
    assert_eq!(w.shown(), at("", &[]));
    // One that fails says why.
    w.run(Cmd::OpenTab(Place::Search { root: w.home.join("gone"), text: "x".into(), contents: false }));
    assert!(w.app.tabs.pane().error().unwrap().contains("No such file"));
}

#[test]
fn what_comes_from_a_search_that_was_left_is_dropped() {
    let mut w = Window::new("late", &[]);
    let late = |w: &mut Window, number: u64| {
        let new = vec![Entry::bare(w.home.join("late"), Kind::File)];
        w.app.searches.send(number, new);
        w.app.receive();
    };
    look_for(&mut w, "f.txt");
    let first = number(&w).unwrap();
    late(&mut w, first);
    assert_eq!(w.names(), ["f.txt", "late"], "its own");
    look_for(&mut w, "a.txt");
    late(&mut w, first);
    assert_eq!(w.names(), ["a.txt"]);
    let second = number(&w).unwrap();
    // The same one again is another search.
    w.run(Cmd::Reload);
    late(&mut w, second);
    assert_eq!(w.names(), ["a.txt"]);
    let third = number(&w).unwrap();
    w.run(Cmd::Escape);
    late(&mut w, third);
    assert_eq!(w.names(), ["sub", "a.txt"]);
}

#[test]
fn when_a_search_is_begun_again() {
    let mut w = Window::new("search-again", &["sub"]);
    look_for(&mut w, "ot");
    assert_eq!(w.names(), Vec::<String>::new());
    let first = number(&w);
    w.run(Cmd::ToggleHidden);
    assert_eq!(w.names(), [".dot"]);
    assert_ne!(number(&w), first);
    // Not for another tab, nor for what is read in the pane beside it.
    let second = number(&w);
    w.run(Cmd::NewTab);
    w.run(Cmd::PreviousTab);
    w.run(Cmd::Split);
    w.run(Cmd::Split);
    assert_eq!((number(&w), w.names()), (second, vec![".dot".into()]));
    // Coming back to it does, also in one step from itself to itself.
    w.run(Cmd::Up);
    look_for(&mut w, "ot");
    w.run(Cmd::Jump(-2));
    assert_eq!(w.names(), [".dot"]);
}

#[test]
fn the_field_folds_in_a_narrow_window() {
    let mut w = Window::new("folded", &[]);
    const ICON: &str = "Search (Ctrl+F)";
    assert_eq!(w.find(ICON), None);
    w.size.x = 560.0;
    w.click(ICON, PointerButton::Primary, NONE);
    assert_eq!((w.find(ICON), w.app.ctx.text_edit_focused()), (None, true));
    // Emptied to type another text, it stays.
    w.type_text("t");
    pause(&mut w);
    w.press(NONE, Key::Backspace);
    assert_eq!((w.find(ICON), w.app.ctx.text_edit_focused()), (None, true));
    w.type_text("tx");
    w.press(NONE, Key::Enter);
    assert!(w.find(ICON).is_some());
    assert_eq!(place(&w), &search(&w, "tx"));
}

#[test]
fn a_search_in_files() {
    if !apps::installed("rg") {
        eprintln!("skipped: rg is not installed");
        return;
    }
    let mut w = Window::new("contents", &[]);
    fs::write(w.home.join("sub/f.txt"), "some a.txt here").unwrap();
    fs::write(w.home.join("a.txt"), "a.txt itself").unwrap();
    while !crate::ui::search::contents_offered() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(w.find("Contents"), None);
    w.press(CTRL, Key::F);
    w.type_text("a.t");
    pause(&mut w);
    assert_eq!(w.names(), ["a.txt"]);
    w.click("Contents", PointerButton::Primary, NONE);
    assert_eq!((w.names(), w.app.ctx.text_edit_focused()), (vec!["a.txt".to_string(), "f.txt".into()], true), "each once, and the field has the keyboard again");
    w.type_text("xt"); // it holds for what is typed on
    pause(&mut w);
    assert!(matches!(place(&w), Place::Search { contents: true, text, .. } if text == "a.txt"), "{:?}", place(&w));
    w.press(NONE, Key::Escape);
    w.run(Cmd::Search);
    assert!(w.find("Contents").is_some());
    w.type_text("a.t");
    pause(&mut w);
    assert_eq!(w.names(), ["a.txt"], "a new search is for names");
}

/// A worker's answers, with the list of what was used read from `xbel` in the window's home, not from the user's own.
pub(super) fn recent(req: Req, roots: &Roots) -> Vec<Reply> {
    match req {
        Req::List(_, Place::Recent, _) => vec![Reply::Listed(Place::Recent, crate::recent::list(&roots.home.join("xbel")), None)],
        req => worker::answer(req, roots),
    }
}

#[test]
fn places_that_are_no_folder_have_a_view_and_an_order_of_their_own() {
    let mut w = Window::new("recent", &["sub"]);
    let mark = |(name, day)| format!("<bookmark href='file://{}/{name}' modified='2026-01-0{day}T00:00:00Z'/>", w.home.display());
    fs::write(w.home.join("xbel"), [("sub/f.txt", 1), ("gone", 2), ("a.txt", 3)].map(mark).concat()).unwrap();
    // The older file is the one used last.
    let old = fs::File::options().write(true).open(w.home.join("a.txt")).unwrap();
    old.set_modified(std::time::SystemTime::now() - Duration::from_secs(90_000)).unwrap();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), recent);
    let look = |w: &Window| (w.app.tabs.pane().view, w.app.tabs.pane().sort().key);
    w.press(CTRL, Key::Num3);
    w.run(Cmd::Go(Place::Recent));
    assert_eq!((w.names(), look(&w)), (vec!["a.txt".into(), "f.txt".into()], (View::List, SortKey::Deleted)));
    assert!(w.find("Used").is_some() && w.find("Deleted").is_none());
    w.press(CTRL, Key::Num3);
    assert_eq!(look(&w).0, View::List, "columns are of folders");
    // What is chosen there is for as long as it is shown.
    w.run(Cmd::SortBy(SortKey::Name));
    w.run(Cmd::SortBy(SortKey::Name));
    w.run(Cmd::SetView(View::Icons));
    assert_eq!(w.names(), ["f.txt", "a.txt"]);
    w.run(Cmd::Reload);
    assert_eq!(look(&w), (View::Icons, SortKey::Name));
    // To the folder of what is selected there.
    let items = |w: &Window, on_item| menu::context(&w.app, on_item).iter().any(|item| matches!(item, menu::MenuItem::Cmd { cmd: Cmd::OpenContaining, enabled: true, .. }));
    assert!(!items(&w, true), "nothing is selected");
    w.app.tabs.pane_mut().click(0, Default::default());
    assert!(items(&w, true) && !items(&w, false));
    w.run(Cmd::OpenContaining);
    assert_eq!((w.shown(), look(&w)), (at("sub", &["f.txt"]), (View::Columns, SortKey::Name)));
    assert!(!items(&w, true));
    w.run(Cmd::OpenTab(Place::Recent));
    assert_eq!(look(&w), (View::List, SortKey::Deleted));
}

#[test]
fn groups_have_their_kinds_described() {
    let mut w = Window::new("groups", &["sub"]);
    list::toggle(&mut w.app.state.columns, "Kind"); // which would ask by itself
    let text = mime::of(&Entry::bare("/x.txt".into(), Kind::File));
    w.app.described.remove(&text);
    w.app.run(Cmd::GroupBy(GroupBy::Kind));
    assert!(w.app.described.contains(&text));
    // Of what a search finds too, once it has ended.
    w.app.described.remove(&text);
    look_for(&mut w, "f.txt");
    assert!(w.app.described.contains(&text));
}

#[test]
fn a_column_unread_as_another_pane_opens_a_folder_is_read() {
    // As in `a_column_left_before_it_was_read_is_read`.
    fn held(req: Req, roots: &Roots) -> Vec<Reply> {
        if let Req::List(_, Place::Folder(dir), _) = &req
            && dir.ends_with("other")
        {
            while dir.join("../../busy/closed").exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        worker::answer(req, roots)
    }
    let mut w = Window::new("other-unread", &[]);
    let (busy, other) = (w.home.join("busy"), Place::Folder(w.home.join("sub/other")));
    fs::create_dir(&busy).unwrap();
    fs::create_dir(other.folder().unwrap()).unwrap();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), held);
    w.press(NONE, Key::F5);
    w.press(NONE, Key::F3);
    w.press(NONE, Key::F6);
    w.press(CTRL, Key::Num3);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
    columns(&mut w);
    fs::write(busy.join("closed"), "").unwrap();
    w.app.run(Cmd::Go(other.clone()));
    w.draw(Vec::new(), NONE);
    w.app.run(Cmd::OtherPane);
    let sub = w.app.tabs.pane().entries().iter().position(|e| e.name == "sub").unwrap();
    w.app.tabs.pane_mut().click(sub, Default::default());
    w.app.run(Cmd::OpenInOther);
    assert!(w.app.tabs.shown_mut().panes[1].column(&other).unwrap().loading());
    fs::remove_file(busy.join("closed")).unwrap();
    w.wait(|app| app.tabs.shown().panes[1].all().all(|pane| !pane.loading()));
}

#[test]
fn groups_in_the_icon_view() {
    let mut w = Window::new("grid-groups", &["sub"]);
    for i in 0..60 {
        fs::write(w.home.join(format!("sub/file {i}")), "x").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 62);
    w.press(NONE, Key::F9);
    w.press(CTRL, Key::Num1);
    w.press(NONE, Key::End);
    w.app.run(Cmd::GroupBy(GroupBy::Size));
    w.app.run(Cmd::Escape);
    // From the first heading on, and so still in a window of another width.
    let top = w.find("deep").unwrap().top();
    assert!(top > w.app.panes[0].top() + 20.0, "under its heading");
    for width in [520.0, 900.0] {
        w.size.x = width;
        w.draw(Vec::new(), NONE);
        assert_eq!(w.find("deep").unwrap().top(), top, "{width}");
    }
    // Each heading begins a line, which Down goes to.
    let tops = ["deep", "f.txt", "file 0"].map(|name| w.find(name).unwrap().top());
    assert!(tops.is_sorted_by(|a, b| a < b), "{tops:?}");
    let folder = place(&w).clone();
    w.run(Cmd::Go(folder)); // nothing has the focus
    for name in ["deep", "f.txt", "file 0"] {
        w.press(NONE, Key::ArrowDown);
        assert_eq!(w.shown(), at("sub", &[name]));
    }
    w.press(NONE, Key::ArrowUp);
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
}

#[test]
fn what_is_typed_is_searched_for_where_it_was_typed() {
    let mut w = Window::new("typed-where", &["sub"]);
    let sub = Place::Folder(w.home.join("sub"));
    let in_sub = |text: &str| Place::Search { root: sub.folder().unwrap().into(), text: text.into(), contents: false };
    w.run(Cmd::OpenTab(Place::Folder(w.home.clone())));
    w.run(Cmd::PreviousTab);
    // Another tab, before the search has begun: not that one's folder is searched.
    w.press(CTRL, Key::F);
    w.type_text("f");
    w.click("Home", PointerButton::Primary, NONE); // the tab's name comes first
    assert_eq!((w.app.tabs.active(), place(&w).folder()), (1, Some(&*w.home)));
    pause(&mut w);
    assert_eq!(place(&w).folder(), Some(&*w.home));
    w.run(Cmd::PreviousTab);
    assert_eq!((place(&w), w.names()), (&in_sub("f"), vec!["f.txt".to_string()]));
    // Up at once: what was typed was for the folder left.
    w.run(Cmd::Escape);
    w.press(CTRL, Key::F);
    w.type_text("f");
    w.click("Up (Alt+Up)", PointerButton::Primary, NONE);
    pause(&mut w);
    assert_eq!(w.shown(), at("", &["sub"]));
    // The other pane: the search begins in the one it was typed for.
    w.run(Cmd::Back);
    w.run(Cmd::Split);
    w.press(CTRL, Key::F);
    w.type_text("f");
    let other = w.app.panes[1].center();
    w.click_at(other, PointerButton::Primary, NONE);
    let places: Vec<&Place> = w.app.tabs.shown().panes.iter().map(Pane::place).collect();
    assert_eq!((w.app.tabs.shown().focused, places), (1, vec![&in_sub("f"), &sub]));
    assert_eq!(w.app.tabs.shown().panes[0].entries().len(), 1);
}

#[test]
fn folders_found_again_are_counted_again() {
    let mut w = Window::new("counted-again", &[]);
    look_for(&mut w, "sub");
    for _ in 0..2 {
        w.draw(Vec::new(), NONE);
        w.wait(|app| app.tabs.pane().items(&app.roots.home.join("sub")).is_some());
        w.run(Cmd::Reload);
    }
}

#[test]
fn recent_begins_with_the_last_used_and_can_be_had_so_again() {
    let mut w = Window::new("recent-order", &[]);
    let used = |name: &str, kind, day: u64| Entry { deleted: Some(std::time::UNIX_EPOCH + Duration::from_secs(day * 86_400)), ..Entry::bare(w.home.join(name), kind) };
    let files = vec![used("sub", Kind::Folder, 1), used("a.txt", Kind::File, 3), used("b.txt", Kind::File, 2)];
    // By name, from there back by the menu's own item, which only these places have.
    let own = |w: &Window, label: &str| match menu::main(&w.app).iter().find(|item| matches!(item, menu::MenuItem::Sub(label, _) if label == "Sort by")) {
        Some(menu::MenuItem::Sub(_, items)) => items.iter().find_map(|item| match item {
            // (The one that it goes by says which way, after its name.)
            menu::MenuItem::Cmd { label: found, cmd, .. } if found.split(' ').next() == Some(label) => Some(cmd.clone()),
            _ => None,
        }),
        _ => panic!("not the orders"),
    };
    assert_eq!((own(&w, "Used"), own(&w, "Deleted")), (None, None));
    w.run(Cmd::Go(Place::Recent));
    w.app.listed(&Place::Recent, Ok(files), None);
    assert_eq!(w.names(), ["a.txt", "b.txt", "sub"], "a folder is in its place among the files");
    w.app.run(Cmd::SetView(View::Icons));
    w.app.run(Cmd::SortBy(SortKey::Name));
    assert_eq!(w.names(), ["a.txt", "b.txt", "sub"]);
    w.app.run(Cmd::SortBy(SortKey::Name));
    assert_eq!(w.names(), ["sub", "b.txt", "a.txt"]);
    let used = own(&w, "Used").unwrap();
    w.app.run(used);
    assert_eq!(w.names(), ["a.txt", "b.txt", "sub"]);
    w.run(Cmd::Go(Place::Trash));
    assert_eq!((own(&w, "Used"), own(&w, "Deleted").is_some()), (None, true));
    // The folders' own order is as it was.
    w.run(Cmd::Home);
    assert_eq!(w.names(), ["sub", "a.txt"]);
}
