//! What the operations and the clipboard do in the columns, under Quick Look, and in a search's results: the two
//! lines of work as one program.

use super::clip::{known, text_elsewhere};
use super::ops::{asks, ends, select, until};
use super::*;
use crate::ops::Op;

/// The names listed in the pane with the focus.
fn names(app: &App) -> Vec<String> {
    app.tabs.pane().entries().iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
}

/// Where the text field with the keyboard is.
fn field(w: &Window) -> Option<Rect> {
    let id = w.app.ctx.memory(|m| m.focused()).filter(|_| w.app.ctx.text_edit_focused())?;
    w.app.ctx.read_response(id).map(|field| field.rect)
}

fn renamed_to(w: &mut Window, path: &str) {
    until(w, &format!("{path} has its name"), |app| app.running() == 0 && app.roots.home.join(path).is_file());
    columns(w);
}

#[test]
fn a_name_is_changed_in_place_in_each_view() {
    let mut w = Window::new("merged-rename", &[]);
    for name in ["b.txt", "c.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 4);
    for (view, from, to) in [(View::List, "a", "a1"), (View::Icons, "a1", "a2"), (View::Columns, "a2", "a3")] {
        w.run(Cmd::SetView(view));
        columns(&mut w);
        select(&mut w, &[&format!("{from}.txt")]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        // The field is where the name is: in its pane, and in a column no wider than that.
        let at = field(&w).unwrap_or_else(|| panic!("no field in {view:?}"));
        assert!(w.app.panes[0].contains_rect(at) && (view != View::Columns || at.width() < 220.0), "{view:?}: {at:?}");
        w.type_text(to);
        // Tab gives the name, and goes on to the next.
        w.press(NONE, Key::Tab);
        until(&mut w, "the next one is in rename", |app| app.running() == 0 && app.tabs.pane().renaming.as_ref().is_some_and(|renaming| renaming.path.ends_with("b.txt")));
        assert!(w.home.join(format!("{to}.txt")).is_file(), "{view:?}");
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Escape);
        assert!(w.app.tabs.pane().renaming.is_none() && w.home.join("b.txt").is_file());
    }
}

#[test]
fn a_press_in_another_column_gives_the_name() {
    let mut w = Window::new("merged-columns-rename", &["sub"]);
    fs::write(w.home.join("c.txt"), "").unwrap();
    w.press(CTRL, Key::Num3);
    let nowhere = |w: &Window| w.app.tabs.shown().panes.iter().flat_map(Pane::all).all(|pane| pane.renaming.is_none());
    let rename = |w: &mut Window, from: &str, to: &str| {
        columns(w);
        select(w, &[from]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text(to);
    };
    // On a file there: the column of the name goes, and the name is given all the same.
    rename(&mut w, "f.txt", "g");
    w.click("c.txt", PointerButton::Primary, NONE);
    renamed_to(&mut w, "sub/g.txt");
    assert!(nowhere(&w) && w.app.jobs.is_empty());
    assert_eq!(shown_columns(&mut w), "[Home:c.txt]");
    // On the folder itself: its column stays, and its field goes when the name is given.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    rename(&mut w, "g.txt", "h");
    let row = w.labels.iter().rfind(|(label, _)| label == "sub").unwrap().1.center(); // not the crumb
    w.click_at(row, PointerButton::Primary, NONE);
    renamed_to(&mut w, "sub/h.txt");
    assert!(nowhere(&w) && w.app.jobs.is_empty());
    assert_eq!(shown_columns(&mut w), "[Home:sub] sub:");
    // And a click that leads elsewhere, on a crumb: the name is given before the place is left.
    w.press(NONE, Key::ArrowRight);
    rename(&mut w, "h.txt", "i");
    w.click("Home", PointerButton::Primary, NONE);
    renamed_to(&mut w, "sub/i.txt");
    assert!(nowhere(&w) && w.app.jobs.is_empty());
}

#[test]
fn a_sheet_lies_over_quick_look_and_has_the_keys() {
    let mut w = Window::new("merged-look", &[]);
    fs::write(w.home.join("sub/a.txt"), "in the way").unwrap();
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_some());
    // What a job makes meanwhile is not selected under it: it goes on showing what was looked at.
    w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("b.txt"))]));
    ends(&mut w);
    assert_eq!((w.app.quick.is_some(), names(&w.app), w.shown()), (true, vec!["sub".to_string(), "a.txt".into(), "b.txt".into()], at("", &["a.txt"])));
    // A copy that finds something in its way asks while it is open.
    w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    asks(&mut w);
    assert!(w.app.quick.is_some() && w.find("Skip").is_some() && w.find("Close").is_some(), "{:?}", w.labels);
    // The keys are the sheet's: under it nothing goes to the neighbour, and Escape gives up the job, not Quick Look.
    w.press(NONE, Key::ArrowLeft);
    w.press(NONE, Key::Space);
    assert_eq!((w.app.quick.is_some(), w.app.sheet.is_some(), w.shown()), (true, true, at("", &["a.txt"])));
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((w.app.quick.is_some(), w.app.sheet.is_none(), fs::read_to_string(w.home.join("sub/a.txt")).unwrap().as_str()), (true, true, "in the way"));
    // And the window asked to close while a job runs: that question too.
    let tree = w.home.join("many");
    fs::create_dir(&tree).unwrap();
    (0..50).for_each(|i| fs::write(tree.join(format!("{i}")), "x").unwrap());
    w.app.start(Op::Copy(vec![(tree, w.home.join("copy"))]));
    w.app.jobs.last().unwrap().job.set_paused(true);
    w.press(CTRL, Key::Q);
    asks(&mut w);
    assert!(w.app.quick.is_some() && w.find("Keep working").is_some(), "{:?}", w.labels);
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.quick.is_some(), w.app.sheet.is_none(), w.app.running()), (true, true, 1));
    // Without a sheet the keys are Quick Look's again.
    w.press(NONE, Key::Escape);
    assert!(w.app.quick.is_none());
    w.app.jobs.last().unwrap().job.cancel();
    ends(&mut w);
}

#[test]
fn the_status_row_has_undo_and_the_free_space() {
    let mut w = Window::new("merged-status", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Delete);
    ends(&mut w);
    w.wait(|app| app.devices.asking.is_empty());
    let undo = w.find("Undo").unwrap_or_else(|| panic!("no Undo in {:?}", w.labels));
    assert!(w.app.devices.text(w.app.tabs.pane()).is_some_and(|text| text.ends_with(" free")));
    // The link is in the row's left, which the free space leaves.
    assert!(undo.right() < w.size.x / 2.0, "{undo:?}");
    w.click("Undo", PointerButton::Primary, NONE);
    until(&mut w, "it is back", |app| app.running() == 0 && app.roots.home.join("a.txt").is_file());
}

#[test]
fn a_job_s_end_has_the_sidebar_read_again() {
    let mut w = Window::new("merged-sidebar", &[]);
    // Nothing tells of this file changing, as nothing tells of a volume getting fuller.
    let file = w.home.parent().unwrap().join("config/gtk-3.0/bookmarks");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, format!("file://{}/sub\n", w.home.display())).unwrap();
    w.draw(Vec::new(), NONE);
    assert!(w.app.sidebar.listed.bookmarks.is_empty());
    w.app.start(Op::NewFolder(w.home.join("made")));
    ends(&mut w);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
}

#[test]
fn what_a_job_makes_in_a_column_s_folder_is_selected_there() {
    let mut w = Window::new("merged-columns", &[]);
    w.press(CTRL, Key::Num3);
    select(&mut w, &["sub"]);
    assert_eq!(shown_columns(&mut w), "[Home:sub] sub:");
    w.app.start(Op::Copy(crate::ops::into(&[w.home.join("a.txt")], &w.home.join("sub"))));
    ends(&mut w);
    columns(&mut w);
    let sub = Place::Folder(w.home.join("sub"));
    assert!(w.app.tabs.pane().all().find(|pane| *pane.place() == sub).unwrap().lists(&w.home.join("sub/a.txt")));
    // Beside the column with the focus nothing is selected: it has the focus there, for when that column is gone into.
    assert_eq!(shown_columns(&mut w), "[Home:sub] sub:");
    w.press(NONE, Key::ArrowRight);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:a.txt]");
}

#[test]
fn a_search_s_results_follow_what_the_jobs_do() {
    let mut w = Window::new("merged-search", &[]);
    fs::write(w.home.join("sub/deep/z.txt"), "").unwrap();
    let pane = w.app.tabs.pane();
    w.run(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: "txt".into(), contents: false });
    assert_eq!(names(&w.app), ["a.txt", "f.txt", "z.txt"]);
    let selected = |w: &Window| w.app.tabs.pane().selected_paths();
    // To the Trash: it is no longer among them. Undo: it is again, where it was.
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::Delete);
    until(&mut w, "it is no longer listed", |app| app.running() == 0 && names(app) == ["a.txt", "z.txt"]);
    assert!(selected(&w).is_empty());
    w.press(CTRL, Key::Z);
    until(&mut w, "it is listed again", |app| app.running() == 0 && names(app) == ["a.txt", "f.txt", "z.txt"]);
    // A new name is where the old one stood, and still selected.
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.type_text("named");
    w.press(NONE, Key::Enter);
    until(&mut w, "it is listed by its new name", |app| app.running() == 0 && names(app) == ["a.txt", "named.txt", "z.txt"]);
    assert_eq!(selected(&w), [w.home.join("sub/named.txt")]);
    // The search itself is as it was: nothing began it again.
    assert!(!w.app.tabs.pane().loading());
    // Deleted for good.
    select(&mut w, &["a.txt", "z.txt"]);
    w.app.start(Op::Delete(selected(&w)));
    until(&mut w, "they are no longer listed", |app| app.running() == 0 && names(app) == ["named.txt"]);
}

#[test]
fn the_search_field_and_a_column_s_filter_have_the_clipboard_keys() {
    let mut w = Window::new("merged-clip", &[]);
    let key = |key| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }, Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: CTRL }];
    let pause = |w: &mut Window| {
        w.time += 0.25;
        w.draw(Vec::new(), NONE);
        w.settle();
        w.draw(Vec::new(), NONE);
    };
    let search = |w: &Window, text: &str| Place::Search { root: w.home.clone(), text: text.into(), contents: false };
    w.press(CTRL, Key::F);
    w.type_text("txt");
    pause(&mut w);
    assert_eq!((w.app.tabs.pane().place(), names(&w.app)), (&search(&w, "txt"), vec!["a.txt".to_string(), "f.txt".into()]));
    // Copy and Cut are of the field's text, with a file selected under it: that is not touched.
    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::A);
    w.draw(key(Key::C), CTRL);
    assert_eq!(w.copied.as_deref(), Some("txt"));
    w.draw(key(Key::X), CTRL);
    assert_eq!(w.copied.as_deref(), Some("txt"));
    pause(&mut w);
    assert_eq!(w.shown(), at("", &[]), "emptied, the search is left");
    known(&mut w);
    assert!(!w.app.pasteable && crate::ui::clip::cut(&w.app.ctx).is_empty());
    // Paste comes from the worker, a frame after its answer.
    text_elsewhere(&mut w, "f.t");
    w.draw(key(Key::V), CTRL);
    w.wait(|app| app.field_paste.as_ref().is_some_and(|paste| paste.text.is_some()));
    assert_eq!(w.shown().0, "", "not yet");
    w.draw(Vec::new(), NONE);
    pause(&mut w);
    assert_eq!((w.app.tabs.pane().place(), names(&w.app)), (&search(&w, "f.t"), vec!["f.txt".to_string()]));
    assert_eq!((w.app.running(), w.app.undo.len(), w.home.join("a.txt").is_file()), (0, 0, true));

    // The filter over the columns.
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::Escape);
    w.press(CTRL, Key::Num3);
    columns(&mut w);
    text_elsewhere(&mut w, "a.t");
    w.press(CTRL, Key::I);
    w.press(CTRL, Key::V);
    until(&mut w, "in the filter", |app| app.tabs.pane().filter() == "a.t");
    assert_eq!(names(&w.app), ["a.txt"]);
}

#[test]
fn what_makes_or_changes_things_is_not_offered_where_it_cannot_be() {
    let labels = |items: &[menu::MenuItem]| -> Vec<String> {
        let label = |item: &menu::MenuItem| match item {
            menu::MenuItem::Cmd { label, enabled, .. } => format!("{label}{}", if *enabled { "" } else { " (off)" }),
            menu::MenuItem::Separator => "-".into(),
            menu::MenuItem::Sub(label, _) => format!("{label} ▸"),
        };
        items.iter().map(label).collect()
    };
    let mut w = Window::new("merged-menus", &[]);
    let pane = w.app.tabs.pane();
    w.run(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: "txt".into(), contents: false });
    // Among what a search found nothing is made: there is no folder to make it in. What is found can be renamed, cut and trashed.
    assert_eq!(labels(&menu::context(&w.app, false)), ["Select all", "-", "Sort by ▸", "Group by ▸"]);
    select(&mut w, &["a.txt"]);
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open (off)", "Open in new tab (off)", "Open containing folder", "Quick Look", "-", "Cut", "Copy", "Paste (off)", "Copy path", "-", "Rename", "-", "Move to Trash", "Delete…"]);
    let main = labels(&menu::main(&w.app));
    assert!(!main.contains(&"New folder".to_string()) && main.contains(&"Add to bookmarks (off)".to_string()) && !main.windows(2).any(|pair| pair[0] == "-" && pair[1] == "-"), "{main:?}");
    // The keys make nothing there either.
    w.press(CTRL_SHIFT, Key::N);
    w.press(CTRL_SHIFT, Key::D);
    assert_eq!((w.app.running(), w.app.jobs.len()), (0, 0));
    // In the Trash nothing is changed from here.
    w.app.run(Cmd::Go(Place::Trash));
    assert_eq!(labels(&menu::context(&w.app, false)), ["Select all", "-", "Sort by ▸", "Group by ▸"]);
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open (off)", "Open in new tab (off)", "Quick Look"]);
}

#[test]
fn a_click_that_leads_elsewhere_gives_the_name_first() {
    let mut w = Window::new("merged-leaves", &["sub"]);
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.type_text("q");
    w.click("Home", PointerButton::Primary, NONE);
    renamed_to(&mut w, "sub/q.txt");
    assert_eq!(w.shown().0, "");
}

fn look_for(w: &mut Window, text: &str) {
    let pane = w.app.tabs.pane();
    w.run(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: text.into(), contents: false });
}

/// The paths listed in the pane with the focus, from home on.
fn paths(app: &App) -> Vec<String> {
    app.tabs.pane().entries().iter().map(|e| e.path.strip_prefix(&app.roots.home).unwrap().display().to_string()).collect()
}

#[test]
fn what_was_moved_beside_another_is_the_one_selected_among_the_results() {
    let mut w = Window::new("merged-keep-both", &[]);
    for file in ["one/qq.txt", "two/qq.txt"] {
        fs::create_dir_all(w.home.join(file).parent().unwrap()).unwrap();
        fs::write(w.home.join(file), file).unwrap();
    }
    look_for(&mut w, "qq");
    assert_eq!(paths(&w.app), ["one/qq.txt", "two/qq.txt"]);
    w.app.tabs.pane_mut().click(0, Default::default());
    w.app.start(Op::Move(vec![(w.home.join("one/qq.txt"), w.home.join("two/qq.txt"))]));
    asks(&mut w);
    w.click("Keep both", PointerButton::Primary, NONE);
    until(&mut w, "it is listed where it is", |app| app.running() == 0 && paths(app) == ["two/qq 2.txt", "two/qq.txt"]);
    assert_eq!(w.app.tabs.pane().selected_paths(), [w.home.join("two/qq 2.txt")]);
    // So Delete is of the file that was moved, not of the one that was in its way.
    w.press(NONE, Key::Delete);
    until(&mut w, "it is trashed", |app| app.running() == 0 && paths(app) == ["two/qq.txt"]);
    assert_eq!((fs::read_to_string(w.home.join("two/qq.txt")).unwrap().as_str(), w.home.join("two/qq 2.txt").exists()), ("two/qq.txt", false));
}

#[test]
fn what_is_in_a_folder_follows_it_among_the_results() {
    let mut w = Window::new("merged-folders", &[]);
    fs::write(w.home.join("sub/subtle.txt"), "").unwrap();
    look_for(&mut w, "sub");
    assert_eq!(paths(&w.app), ["sub", "sub/subtle.txt"]);
    // The folder to the Trash: what was found in it is gone with it. Undo: both are back.
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Delete);
    until(&mut w, "neither is listed", |app| app.running() == 0 && paths(app).is_empty());
    w.press(CTRL, Key::Z);
    until(&mut w, "both are listed again", |app| app.running() == 0 && paths(app) == ["sub", "sub/subtle.txt"]);
    // The folder by another name: what is in it is listed there, and a command on it finds it.
    w.app.start(Op::Move(vec![(w.home.join("sub"), w.home.join("top"))]));
    until(&mut w, "both have the new path", |app| app.running() == 0 && paths(app) == ["top", "top/subtle.txt"]);
    select(&mut w, &["subtle.txt"]);
    w.press(NONE, Key::Delete);
    until(&mut w, "it is trashed", |app| app.running() == 0 && paths(app) == ["top"]);
    assert!(!w.home.join("top/subtle.txt").exists());
}

#[test]
fn a_key_that_answers_a_sheet_over_quick_look_does_nothing_else() {
    let mut w = Window::new("merged-look-keys", &[]);
    fs::write(w.home.join("sub/a.txt"), "in the way").unwrap();
    // Tab, until the button so called has the keyboard.
    let tab_to = |w: &mut Window, label: &str| {
        let button = w.find(label).unwrap();
        for _ in 0..8 {
            w.press(NONE, Key::Tab);
            let focused = w.app.ctx.memory(|m| m.focused()).and_then(|id| w.app.ctx.read_response(id));
            if focused.is_some_and(|focused| button.contains(focused.rect.center())) {
                return;
            }
        }
        panic!("Tab never reaches {label}");
    };
    // Space would close Quick Look, and Enter would close it and go into the folder looked at.
    for key in [Key::Space, Key::Enter] {
        select(&mut w, &["sub"]);
        w.press(NONE, Key::Space);
        assert!(w.app.quick.is_some());
        w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
        asks(&mut w);
        tab_to(&mut w, "Skip");
        w.press(NONE, key);
        ends(&mut w);
        assert_eq!((w.app.sheet.is_none(), w.app.quick.is_some(), w.shown()), (true, true, at("", &["sub"])), "{key:?}");
        w.press(NONE, Key::Escape);
        assert!(w.app.quick.is_none());
    }
}

#[test]
fn a_name_that_is_refused_and_goes_with_its_place_is_said_why() {
    let said = |w: &Window| w.app.said.as_ref().map(|(what, _)| what.clone());
    let mut w = Window::new("merged-refused", &["sub"]);
    fs::write(w.home.join("sub/g.txt"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    let rename = |w: &mut Window| {
        columns(w);
        select(w, &["f.txt"]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text("g");
    };
    // The list: a click on a place leads away, and the name that is taken was not given.
    rename(&mut w);
    w.click("Home", PointerButton::Primary, NONE);
    assert_eq!((w.shown().0.as_str(), said(&w).as_deref(), w.home.join("sub/f.txt").is_file()), ("", Some("f.txt was not renamed: “g.txt” is taken"), true));
    // The columns: a press on a file of another column, with which the name's column goes.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.press(CTRL, Key::Num3);
    rename(&mut w);
    w.click("a.txt", PointerButton::Primary, NONE);
    columns(&mut w);
    assert_eq!((shown_columns(&mut w).as_str(), said(&w).as_deref()), ("[Home:a.txt]", Some("f.txt was not renamed: “g.txt” is taken")));
    // Given up with Escape, nothing is said.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    rename(&mut w);
    w.press(NONE, Key::Enter);
    w.app.said = None;
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.tabs.pane().renaming.is_none(), said(&w)), (true, None));
}
