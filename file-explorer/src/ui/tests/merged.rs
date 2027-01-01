//! What the operations and the clipboard do in the columns, under Quick Look, and in a search's results: the two
//! lines of work as one program.

use super::clip::{known, text_elsewhere};
use super::ops::{TYPED, asks, down_to, ends, select, typed, until};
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
    // (The sidebar is read as the window opens: that reading has been, before the file it reads is another.)
    w.wait(|app| !app.sidebar.listed.places.is_empty());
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
            menu::MenuItem::App { name, .. } => name.clone(),
            menu::MenuItem::Separator => "-".into(),
            menu::MenuItem::Sub(label, _) => format!("{label} ▸"),
        };
        items.iter().map(label).collect()
    };
    let mut w = Window::new("merged-menus", &[]);
    let pane = w.app.tabs.pane();
    w.run(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: "txt".into(), contents: false });
    // Among what a search found nothing is made: there is no folder to make it in. What is found can be renamed, cut and trashed.
    assert_eq!(labels(&menu::context(&w.app, false)), ["Select all", "Select matching…", "-", "Sort by ▸", "Group by ▸"]);
    select(&mut w, &["a.txt"]);
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open with ▸", "Open containing folder", "Quick Look", "-", "Cut", "Copy", "Copy path", "-", "Copy to…", "Move to…", "E-mail…", "-", "Rename", "Compress…", "-", "Move to Trash", "Delete…", "-", "Properties"]);
    let main = labels(&menu::main(&w.app));
    assert!(!main.contains(&"New folder".to_string()) && main.contains(&"Add to bookmarks (off)".to_string()) && !main.windows(2).any(|pair| pair[0] == "-" && pair[1] == "-"), "{main:?}");
    // The keys make nothing there either.
    w.press(CTRL_SHIFT, Key::N);
    w.press(CTRL_SHIFT, Key::D);
    assert_eq!((w.app.running(), w.app.jobs.len()), (0, 0));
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

pub(super) fn look_for(w: &mut Window, text: &str) {
    let pane = w.app.tabs.pane();
    w.run(Cmd::SearchFor { pane: pane.id(), from: pane.place().clone(), text: text.into(), contents: false });
}

/// The paths listed in the pane with the focus, from home on.
pub(super) fn paths(app: &App) -> Vec<String> {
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
    assert_eq!((w.shown().0.as_str(), said(&w), w.home.join("sub/f.txt").is_file()), ("", "“f.txt” was not renamed: “g.txt” is taken", true));
    // The columns: a press on a file of another column, with which the name's column goes.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.press(CTRL, Key::Num3);
    rename(&mut w);
    w.click("a.txt", PointerButton::Primary, NONE);
    columns(&mut w);
    assert_eq!((shown_columns(&mut w).as_str(), said(&w)), ("[Home:a.txt]", "“f.txt” was not renamed: “g.txt” is taken"));
    // Given up with Escape, nothing is said.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    rename(&mut w);
    w.press(NONE, Key::Enter);
    w.app.said = None;
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.tabs.pane().renaming.is_none(), said(&w)), (true, ""));
}

/// What is typed for a name in a column of the pane with the focus, and whether that is the column with the focus.
fn column_name(w: &Window) -> Option<(String, bool)> {
    let pane = w.app.tabs.pane();
    pane.all().find_map(|part| Some((part.renaming.as_ref()?.text.clone(), part.id() == pane.id())))
}

/// The field of the name being typed in the pane with the focus takes the keyboard by a click in it.
fn click_in_the_name(w: &mut Window) {
    let part = w.app.tabs.pane().all().find(|part| part.renaming.is_some()).expect("no name is typed");
    let field = w.app.ctx.read_response(rename::id(part.id())).expect("its field is not drawn").rect;
    w.click_at(field.left_center() + vec2(12.0, 0.0), PointerButton::Primary, NONE);
    columns(w);
    w.press(NONE, Key::End);
}

/// The keyboard goes from a name's field, and to nothing: the name waits.
fn leave_waiting(w: &mut Window) {
    w.press(CTRL, Key::L);
    w.press(NONE, Key::Escape);
    assert!(w.app.ctx.memory(|m| m.focused()).is_none());
}

/// A window that shows `sub` in columns: `deep`, `f.txt`, `g.txt` and `h.txt` in the one with the focus, and beside
/// it Home's, with `sub`, `a.txt` and `c.txt`.
fn in_columns(tag: &str) -> Window {
    let mut w = Window::new(tag, &["sub"]);
    for name in ["c.txt", "sub/g.txt", "sub/h.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 4);
    w.press(CTRL, Key::Num3);
    columns(&mut w);
    w
}

/// F2 on an item of the pane with the focus, and this typed in its field.
fn type_name(w: &mut Window, item: &str, text: &str) {
    columns(w);
    select(w, &[item]);
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.type_text(text);
}

/// Until the name of this item is the one in a field, and no job runs.
fn in_rename(w: &mut Window, name: &str) {
    until(w, &format!("{name} is in rename"), |app| app.running() == 0 && app.tabs.pane().renaming.as_ref().is_some_and(|next| next.path.ends_with(name)));
    columns(w);
}

/// The row of `sub` in Home's column: a click on it gives that column the focus, and leaves `sub`'s beside it.
fn click_the_folder(w: &mut Window) {
    let row = w.labels.iter().rfind(|(label, _)| label == "sub").unwrap().1.center(); // not the crumb
    w.click_at(row, PointerButton::Primary, NONE);
    columns(w);
}

#[test]
fn a_name_in_a_column_is_given_by_its_keys() {
    let mut w = in_columns("merged-column-keys");
    // Tab gives the name and goes on to the next, whose field has the keyboard; Enter gives that one.
    type_name(&mut w, "f.txt", "f1");
    w.press(NONE, Key::Tab);
    in_rename(&mut w, "g.txt");
    w.type_text("g1");
    w.press(NONE, Key::Enter);
    renamed_to(&mut w, "sub/g1.txt");
    assert!(w.home.join("sub/f1.txt").is_file() && column_name(&w).is_none());
    // Escape gives it up, in the field that has the keyboard.
    type_name(&mut w, "h.txt", "gone");
    w.app.said = None;
    w.press(NONE, Key::Escape);
    assert_eq!((column_name(&w), said(&w), w.app.undo.len()), (None, "", 2));
    // A command that gives another column the focus leaves the field waiting, as any command does.
    type_name(&mut w, "h.txt", "up");
    w.press(Modifiers::ALT, Key::ArrowUp);
    columns(&mut w);
    w.type_text("x");
    ends(&mut w);
    assert_eq!((shown_columns(&mut w).as_str(), column_name(&w), w.home.join("sub/h.txt").is_file(), w.app.undo.len()), ("[Home:sub] sub:", Some(("up.txt".into(), false)), true, 2));
}

#[test]
fn a_name_that_waits_in_a_column_is_given_by_no_press_and_lets_no_other_begin() {
    let mut w = in_columns("merged-column-waits");
    // The keyboard went elsewhere, and the field waits: a press in another column gives nothing. That column has the
    // focus then, and the name is in one beside it.
    type_name(&mut w, "h.txt", "half");
    leave_waiting(&mut w);
    click_the_folder(&mut w);
    ends(&mut w);
    assert_eq!((shown_columns(&mut w).as_str(), column_name(&w), w.home.join("sub/h.txt").is_file(), w.app.undo.len()), ("[Home:sub] sub:", Some(("half.txt".into(), false)), true, 0));
    // One name at a time: another is asked for, in the column with the focus (the folder's own), and none is begun.
    // The column of the one that waits has the focus again, and its field the keyboard.
    w.press(NONE, Key::F2);
    assert_eq!((shown_columns(&mut w).as_str(), said(&w), column_name(&w)), ("Home:sub [sub:h.txt]", TYPED, Some(("half.txt".into(), true))));
    w.type_text("-");
    assert_eq!(column_name(&w).unwrap().0, "half-.txt");
    w.press(CTRL_SHIFT, Key::N);
    ends(&mut w);
    assert!(!w.home.join("sub/New folder").exists() && !w.home.join("New folder").exists());
}

#[test]
fn a_click_in_a_name_that_waits_beside_the_focused_column_gives_its_column_the_focus() {
    let mut w = in_columns("merged-column-beside");
    type_name(&mut w, "h.txt", "half");
    leave_waiting(&mut w);
    click_the_folder(&mut w);
    assert_eq!(column_name(&w), Some(("half.txt".into(), false)));
    // The field has the keyboard by the click, and its column the focus.
    click_in_the_name(&mut w);
    w.type_text("!");
    assert_eq!((shown_columns(&mut w).as_str(), column_name(&w)), ("Home:sub [sub:]", Some(("half.txt!".into(), true))));
    // Shift+Tab gives the name and goes on from there, to a field that has the keyboard too.
    w.press(Modifiers::SHIFT, Key::Tab);
    in_rename(&mut w, "g.txt");
    assert!(w.home.join("sub/half.txt!").is_file());
    w.type_text("z");
    assert_eq!(column_name(&w), Some(("z.txt".into(), true)));
}

#[test]
fn a_name_whose_column_goes_is_given_up_and_said_if_it_was_another() {
    let mut w = in_columns("merged-column-goes");
    // Another folder is selected, and the column of a name that waits goes: that is going to another folder. The name
    // is given up, and the status row says so, since it was another than the item has.
    type_name(&mut w, "g.txt", "half");
    leave_waiting(&mut w);
    w.app.said = None;
    w.click("c.txt", PointerButton::Primary, NONE);
    assert_eq!((shown_columns(&mut w).as_str(), column_name(&w), said(&w), w.home.join("sub/g.txt").is_file()), ("[Home:c.txt]", None, "“g.txt” was not renamed", true));
    // Left as it was, there is nothing to say.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    type_name(&mut w, "g.txt", "");
    leave_waiting(&mut w);
    w.app.said = None;
    w.click("c.txt", PointerButton::Primary, NONE);
    assert_eq!((shown_columns(&mut w).as_str(), column_name(&w), said(&w)), ("[Home:c.txt]", None, ""));
    // Left as it was and waiting in a column beside, it is simply another's: there is one field in the window.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    type_name(&mut w, "g.txt", "");
    leave_waiting(&mut w);
    click_the_folder(&mut w);
    assert_eq!(column_name(&w), Some(("g.txt".into(), false)));
    select(&mut w, &["sub"]);
    w.press(NONE, Key::F2);
    columns(&mut w);
    assert_eq!((column_name(&w), w.app.tabs.pane().all().filter(|part| part.renaming.is_some()).count()), (Some(("sub".into(), true)), 1));
}

#[test]
fn a_press_on_what_is_hidden_of_a_field_is_a_press_outside_it() {
    // A split tab, columns in the pane with the focus: they are wider than it.
    let mut w = Window::new("merged-hidden-field", &["sub"]);
    w.size = vec2(1000.0, 500.0);
    w.run(Cmd::Split);
    w.press(CTRL, Key::Num3);
    type_name(&mut w, "f.txt", "half");
    // Turned with the wheel, the field's end is cut off at the pane's edge, and would lie under the other pane.
    let over = w.app.panes[0].center();
    w.draw(vec![Event::PointerMoved(over), Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(300.0, 0.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: NONE }], NONE);
    columns(&mut w);
    let field = w.app.ctx.read_response(rename::id(w.app.tabs.pane().id())).unwrap();
    let at = pos2(w.app.panes[1].left() + 4.0, field.rect.center().y);
    assert!(field.rect.contains(at) && !field.interact_rect.contains(at) && w.app.tabs.shown().focused == 0, "{:?} seen as {:?}, the other pane from {}", field.rect, field.interact_rect, w.app.panes[1].left());
    // A press there is one in the other pane: the name is given, and that pane has the focus.
    w.click_at(at, PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("sub/half.txt").is_file());
    assert_eq!((w.app.tabs.shown().focused, w.app.tabs.shown().panes[0].all().all(|part| part.renaming.is_none())), (1, true));
}

#[test]
fn a_side_button_gives_the_name_before_it_goes_back() {
    let mut w = Window::new("merged-side-button", &[]);
    fs::write(w.home.join("sub/g.txt"), "").unwrap();
    let sub = Place::Folder(w.home.join("sub"));
    w.run(Cmd::Go(sub.clone()));
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    // It is a press outside the field: the name is given, and then the folder is left.
    type_name(&mut w, "f.txt", "half");
    let beside = w.app.panes[0].center() + vec2(0.0, 150.0);
    w.click_at(beside, PointerButton::Extra1, NONE);
    renamed_to(&mut w, "sub/half.txt");
    assert_eq!(w.shown().0, "");
    // One that is taken is not given: the folder is left all the same, and the status row says why.
    w.click_at(beside, PointerButton::Extra2, NONE);
    assert_eq!(w.shown().0, "sub");
    type_name(&mut w, "half.txt", "g");
    w.click_at(beside, PointerButton::Extra1, NONE);
    ends(&mut w);
    assert_eq!((w.shown().0.as_str(), said(&w), w.home.join("sub/half.txt").is_file(), w.app.undo.len()), ("", "“half.txt” was not renamed: “g.txt” is taken", true, 1));
}

/// A window that shows what a search for "rep" found: the folder `rep`, and `rep1.txt` and `rep2.txt` in it.
fn results_in_a_folder(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    fs::create_dir(w.home.join("rep")).unwrap();
    for name in ["rep/rep1.txt", "rep/rep2.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    look_for(&mut w, "rep");
    assert_eq!(paths(&w.app), ["rep", "rep/rep1.txt", "rep/rep2.txt"]);
    w
}

#[test]
fn tab_goes_on_to_a_result_in_the_folder_that_was_just_renamed() {
    let mut w = results_in_a_folder("merged-results-tab");
    pick(&mut w, "rep");
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.type_text("new");
    w.press(NONE, Key::Tab);
    // The next result is in the folder, and listed under the folder's new name once the worker has said so: the
    // field is still its, with the keyboard.
    until(&mut w, "what is in it is listed under its new name", |app| app.running() == 0 && paths(app) == ["new", "new/rep1.txt", "new/rep2.txt"]);
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    assert_eq!(w.app.tabs.pane().renaming.as_ref().map(|name| name.path.clone()), Some(w.home.join("new/rep1.txt")));
    w.type_text("one");
    assert_eq!(typed(&w), Some("one.txt"));
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("new/one.txt").is_file());
}

#[test]
fn a_name_that_waits_among_the_results_follows_its_item_when_the_folder_is_moved_back() {
    let mut w = results_in_a_folder("merged-results-undo");
    pick(&mut w, "rep");
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.type_text("new");
    w.press(NONE, Key::Enter);
    until(&mut w, "what is in it is listed under its new name", |app| app.running() == 0 && paths(app) == ["new", "new/rep1.txt", "new/rep2.txt"]);
    // Half a name for a file in it, and then the folder's own is undone.
    type_name(&mut w, "rep1.txt", "half");
    leave_waiting(&mut w);
    w.press(CTRL, Key::Z);
    until(&mut w, "the folder has its name again", |app| app.running() == 0 && paths(app) == ["rep", "rep/rep1.txt", "rep/rep2.txt"]);
    w.draw(Vec::new(), NONE);
    let name = w.app.tabs.pane().renaming.clone().expect("the name is gone");
    assert_eq!((name.path, name.text.as_str(), said(&w)), (w.home.join("rep/rep1.txt"), "half.txt", "Undone: renamed “new” to “rep”"));
    // It is given where the file is now.
    click_in_the_name(&mut w);
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("rep/half.txt").is_file());
}

/// A window on home, with `b.txt` too, and half a name typed for it that waits.
fn half_a_name(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    fs::write(w.home.join("b.txt"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    type_name(&mut w, "b.txt", "half");
    leave_waiting(&mut w);
    w
}

#[test]
fn a_typed_path_that_is_gone_to_says_what_was_not_renamed() {
    let mut w = half_a_name("merged-leaves-path");
    // The folder is left when the worker has found the path.
    w.press(CTRL, Key::L);
    w.type_text("sub");
    w.press(NONE, Key::Enter);
    until(&mut w, "the path is gone to", |app| app.location.is_none() && !app.tabs.pane().loading());
    assert_eq!((w.shown().0.as_str(), typed(&w), said(&w), w.home.join("b.txt").is_file()), ("sub", None, "“b.txt” was not renamed", true));
}

#[test]
fn a_folder_that_goes_away_says_so_and_what_was_not_renamed_in_it() {
    let mut w = Window::new("merged-leaves-gone", &["sub"]);
    type_name(&mut w, "f.txt", "half");
    leave_waiting(&mut w);
    fs::remove_dir_all(w.home.join("sub")).unwrap();
    until(&mut w, "the pane has left it", |app| app.tabs.pane().place().folder() == Some(&app.roots.home) && !app.tabs.pane().loading());
    assert_eq!((typed(&w), said(&w)), (None, "“sub” is gone · “f.txt” was not renamed"));
}

#[test]
fn enter_in_quick_look_on_a_folder_says_what_was_not_renamed() {
    let mut w = half_a_name("merged-leaves-look");
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_some());
    w.press(NONE, Key::Enter);
    w.settle();
    assert_eq!((w.shown().0.as_str(), w.app.quick.is_some(), typed(&w), said(&w)), ("sub", false, None, "“b.txt” was not renamed"));
}

#[test]
fn a_search_that_is_begun_or_left_says_what_was_not_renamed() {
    // What was typed to be searched for is searched for as the other pane gets the focus, by a press in it.
    let mut w = half_a_name("merged-leaves-search");
    w.run(Cmd::Split);
    w.press(CTRL, Key::F);
    w.draw(vec![Event::Text("txt".into())], NONE);
    let other = w.app.panes[1].center() + vec2(0.0, 150.0);
    w.click_at(other, PointerButton::Primary, NONE);
    let left = &w.app.tabs.shown().panes[0];
    assert_eq!((w.app.tabs.shown().focused, matches!(left.place(), Place::Search { .. }), left.renaming.is_none(), said(&w)), (1, true, true, "“b.txt” was not renamed"));
    // Escape that leaves a search: the name is not in the field that has the keyboard, and is not given up knowingly.
    let mut w = Window::new("merged-leaves-search-escape", &[]);
    look_for(&mut w, "txt");
    pick(&mut w, "a.txt");
    w.press(NONE, Key::F2);
    w.draw(Vec::new(), NONE);
    w.type_text("half");
    leave_waiting(&mut w);
    w.press(NONE, Key::Escape);
    assert_eq!((w.shown().0.as_str(), typed(&w), said(&w)), ("", None, "“a.txt” was not renamed"));
}

#[test]
fn a_tab_closed_behind_the_one_shown_says_what_was_not_renamed_in_it() {
    let mut w = Window::new("merged-tab-closed", &[]);
    type_name(&mut w, "a.txt", "half");
    // Another tab is shown: the name waits in its own, and nothing is said.
    w.press(CTRL, Key::T);
    assert_eq!((w.app.tabs.active(), said(&w), w.app.tabs.tab(0).pane().renaming.is_some()), (1, "", true));
    // Its tab is closed, by the button on it.
    let close = w.labels_named("Close Home")[0].center();
    w.click_at(close, PointerButton::Primary, NONE);
    assert_eq!((w.app.tabs.len(), said(&w), w.home.join("a.txt").is_file()), (1, "“a.txt” was not renamed", true));
}

#[test]
fn a_click_on_a_place_or_a_tab_gives_the_name_first_and_says_why_one_was_refused() {
    let mut w = Window::new("merged-leads", &["sub"]);
    fs::write(w.home.join("sub/g.txt"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    w.press(CTRL, Key::T);
    w.run(Cmd::Tab(0));
    let rename = |w: &mut Window, from: &str, to: &str| {
        w.app.tabs.pane_mut().renaming = None;
        select(w, &[from]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text(to);
    };
    // A crumb, a place in the sidebar, and another tab: where each is, and whether the click on it led there.
    type Way = (&'static str, fn(&mut Window) -> egui::Pos2, fn(&Window) -> bool);
    let ways: [Way; 3] = [
        ("a crumb", |w| w.labels_named("Home")[0].center(), |w| w.shown().0.is_empty()),
        ("a place", |w| w.labels_named("Home")[1].center(), |w| w.shown().0.is_empty()),
        ("a tab", |w| w.labels_named("sub")[1].center(), |w| w.app.tabs.active() == 1),
    ];
    let mut name = "f".to_string();
    for (n, (way, at, led)) in ways.into_iter().enumerate() {
        let back = |w: &mut Window| {
            w.run(Cmd::Tab(0));
            w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
            w.app.said = None;
        };
        // The name is given, and then the click leads there.
        rename(&mut w, &format!("{name}.txt"), &format!("q{n}"));
        let to = at(&mut w);
        w.click_at(to, PointerButton::Primary, NONE);
        name = format!("q{n}");
        renamed_to(&mut w, &format!("sub/{name}.txt"));
        assert!(led(&w), "{way}");
        back(&mut w);
        // One that is taken is not given: the click leads there all the same, and the status row says why.
        rename(&mut w, &format!("{name}.txt"), "g");
        let to = at(&mut w);
        w.click_at(to, PointerButton::Primary, NONE);
        ends(&mut w);
        assert_eq!((led(&w), said(&w), w.home.join(format!("sub/{name}.txt")).is_file(), w.app.undo.len()), (true, format!("“{name}.txt” was not renamed: “g.txt” is taken").as_str(), true, n + 1), "{way}");
        back(&mut w);
    }
    // A press and its release in one frame: the name is given before the place is left.
    rename(&mut w, &format!("{name}.txt"), "last");
    let crumb = w.labels_named("Home")[0].center();
    w.draw(vec![Event::PointerMoved(crumb)], NONE);
    w.draw([true, false].map(|pressed| Event::PointerButton { pos: crumb, button: PointerButton::Primary, pressed, modifiers: NONE }).to_vec(), NONE);
    w.settle();
    renamed_to(&mut w, "sub/last.txt");
    assert_eq!((w.shown().0.as_str(), w.app.undo.len()), ("", 4));
}

#[test]
fn a_name_waits_under_quick_look_as_under_a_sheet() {
    let mut w = Window::new("merged-look-name", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    // From the menu: in the field Space is a letter.
    w.press(Modifiers::SHIFT, Key::F10);
    down_to(&mut w, "Quick Look");
    w.press(NONE, Key::Enter);
    assert!(w.app.quick.is_some());
    // The keys and the presses are Quick Look's, and none of them the name's.
    w.type_text("z");
    w.press(NONE, Key::Tab);
    w.click_at(w.size.to_pos2() - vec2(300.0, 200.0), PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((w.app.quick.is_some(), typed(&w), w.home.join("a.txt").is_file(), w.app.undo.len()), (true, Some("half.txt"), true, 0));
    // Escape closes it and gives nothing up; the field has the keyboard again, as it had it before.
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.quick.is_some(), typed(&w)), (false, Some("half.txt")));
    w.type_text("!");
    assert_eq!(typed(&w), Some("half!.txt"));

    // A name that waited before waits after it: it takes the keyboard from nothing that the user gave it to.
    leave_waiting(&mut w);
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_some());
    w.press(NONE, Key::Escape);
    w.type_text("x");
    assert_eq!((w.app.quick.is_some(), typed(&w), w.app.ctx.memory(|m| m.focused())), (false, Some("half!.txt"), None));
    click_in_the_name(&mut w);
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("half!.txt").is_file());
}

#[test]
fn the_search_field_and_a_filter_take_a_name_s_keyboard_only_as_the_user_says() {
    let mut w = Window::new("merged-fields-name", &[]);
    for name in ["b.txt", "c.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 4);
    let rename = |w: &mut Window, from: &str, to: &str| {
        select(w, &[from]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text(to);
    };
    // A click in the search field is a press outside the name's: the name is given, and what is typed then is searched for.
    rename(&mut w, "a.txt", "q");
    let search = w.labels_named("")[0];
    w.click_at(search.center(), PointerButton::Primary, NONE);
    renamed_to(&mut w, "q.txt");
    w.type_text("zz");
    assert!(w.app.tabs.pane().renaming.is_none() && w.find("zz").is_some(), "{:?}", w.labels);
    w.press(NONE, Key::Escape);
    assert!(w.app.ctx.memory(|m| m.focused()).is_none() && w.find("zz").is_none());

    // Ctrl+F: the search field has the keyboard, the name waits and is not given; Escape is the search field's.
    rename(&mut w, "b.txt", "half");
    w.press(CTRL, Key::F);
    w.type_text("-");
    w.press(NONE, Key::Escape);
    ends(&mut w);
    assert_eq!((typed(&w), w.home.join("b.txt").is_file(), w.app.undo.len(), w.shown().0.as_str()), (Some("half.txt"), true, 1, ""));
    // What is searched for then is another place: the name is given up, and the status row says so.
    w.press(CTRL, Key::F);
    w.type_text("txt");
    w.time += 0.25;
    w.draw(Vec::new(), NONE);
    w.settle();
    w.draw(Vec::new(), NONE);
    assert!(matches!(w.app.tabs.pane().place(), Place::Search { .. }));
    assert_eq!((typed(&w), said(&w), w.home.join("b.txt").is_file(), w.app.undo.len()), (None, "“b.txt” was not renamed", true, 1));

    // Among what was found the name's field has the keyboard, not the search field over it.
    rename(&mut w, "b.txt", "found");
    assert_eq!(typed(&w), Some("found.txt"));
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("found.txt").is_file());
    assert!(matches!(w.app.tabs.pane().place(), Place::Search { text, .. } if text == "txt"));
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::Escape);
    assert_eq!(w.shown().0, "");

    // A filter's field, in the columns: its key leaves the name waiting, and a click in it gives the name first.
    w.press(CTRL, Key::Num3);
    columns(&mut w);
    w.press(CTRL, Key::I);
    rename(&mut w, "c.txt", "half");
    w.press(CTRL, Key::I);
    w.type_text("c");
    ends(&mut w);
    assert_eq!((w.app.tabs.pane().filter(), typed(&w), w.home.join("c.txt").is_file()), ("c", Some("half.txt"), true));
    click_in_the_name(&mut w);
    w.type_text("!");
    assert_eq!((w.app.tabs.pane().filter(), typed(&w)), ("c", Some("half.txt!")));
    let filter = w.app.ctx.read_response(filter_id(w.app.tabs.pane().id())).unwrap().rect;
    w.click_at(filter.center(), PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("half.txt!").is_file());
    w.type_text("x");
    assert!(w.app.tabs.pane().filter().ends_with('x') && w.app.tabs.pane().renaming.is_none());
}

/// Selects the one result or recent file at this path, from home on.
fn pick(w: &mut Window, path: &str) {
    let path = w.home.join(path);
    let pane = w.app.tabs.pane_mut();
    let i = pane.entries().iter().position(|e| e.path == path).unwrap_or_else(|| panic!("no {path:?}"));
    pane.click(i, Default::default());
}

fn error(w: &Window) -> Option<&str> {
    w.app.tabs.pane().renaming.as_ref()?.error.as_deref()
}

#[test]
fn a_name_among_the_results_follows_the_rule_and_is_taken_by_its_whole_path() {
    let mut w = Window::new("merged-results-name", &[]);
    for name in ["sub/deep/a.txt", "sub/g.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    look_for(&mut w, "txt");
    assert_eq!(paths(&w.app), ["a.txt", "sub/deep/a.txt", "sub/f.txt", "sub/g.txt"]);
    let rename = |w: &mut Window, path: &str, to: &str| {
        pick(w, path);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text(to);
    };
    // The name of a result in another folder is not taken: Enter gives it, and the result is listed by it.
    rename(&mut w, "sub/f.txt", "a");
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed, and listed so", |app| app.running() == 0 && paths(app).contains(&"sub/a.txt".to_string()));
    assert!(w.home.join("sub/a.txt").is_file() && w.home.join("a.txt").is_file());
    // That of one in its own folder is, and as it may be gone by now the job looks, and asks. Skipped, the field is
    // there again, says so, and has the keyboard.
    rename(&mut w, "sub/g.txt", "a");
    w.press(NONE, Key::Enter);
    asks(&mut w);
    w.click("Skip", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((typed(&w), error(&w).is_some(), w.home.join("sub/g.txt").is_file()), (Some("a.txt"), true, true));
    // Shift+Tab gives another name and goes on to the result before, whose field has the keyboard. (A second after
    // the refusal: what is typed takes the place of the name, which is marked.)
    super::ops::pause(&mut w);
    w.type_text("b");
    w.press(Modifiers::SHIFT, Key::Tab);
    until(&mut w, "the one before is in rename", |app| app.running() == 0 && app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("sub/a.txt")));
    assert!(w.home.join("sub/b.txt").is_file());
    w.draw(Vec::new(), NONE);
    w.type_text("z");
    assert_eq!(typed(&w), Some("z.txt"));
    // A press beside it gives it. The search is the same all along: its field took nothing that was typed.
    let beside = w.app.panes[0].center() + vec2(0.0, 150.0);
    w.click_at(beside, PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("sub/z.txt").is_file());
    assert!(matches!(w.app.tabs.pane().place(), Place::Search { text, .. } if text == "txt") && w.app.undo.len() == 3);
}

#[test]
fn a_name_in_recent_follows_the_rule_and_is_taken_by_its_whole_path() {
    let mut w = Window::new("merged-recent-name", &[]);
    fs::write(w.home.join("f.txt"), "").unwrap();
    let mark = |name| format!("<bookmark href='file://{}/{name}' modified='2026-01-01T00:00:00Z'/>", w.home.display());
    fs::write(w.home.join("xbel"), ["sub/f.txt", "a.txt", "f.txt"].map(mark).concat()).unwrap();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), super::search::recent);
    w.run(Cmd::Go(Place::Recent));
    assert_eq!(w.names().len(), 3);
    let rename = |w: &mut Window, path: &str, to: &str| {
        pick(w, path);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text(to);
    };
    // The name of a file from the same folder is taken, if that is still there: the job looks, and asks.
    rename(&mut w, "a.txt", "f");
    w.press(NONE, Key::Enter);
    asks(&mut w);
    w.click("Skip", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!((typed(&w), error(&w).is_some(), w.home.join("a.txt").is_file()), (Some("f.txt"), true, true));
    w.press(NONE, Key::Escape);
    assert_eq!(typed(&w), None);
    // That of one from another folder is not: a press beside the field gives it.
    rename(&mut w, "sub/f.txt", "a");
    let beside = w.app.panes[0].center() + vec2(0.0, 150.0);
    w.click_at(beside, PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("sub/a.txt").is_file());
    assert!(*w.app.tabs.pane().place() == Place::Recent && w.home.join("a.txt").is_file() && w.app.undo.len() == 1);
}

#[test]
fn what_was_in_a_folder_does_not_come_back_with_another_of_its_name() {
    let mut w = Window::new("ghosts", &[]);
    fs::create_dir(w.home.join("x")).unwrap();
    fs::write(w.home.join("x/old-x"), "").unwrap();
    fs::create_dir(w.home.join("sub/x")).unwrap(); // empty
    look_for(&mut w, "x");
    let there = |app: &App, path: &str| paths(app).iter().any(|listed| listed == path);
    assert!(there(&w.app, "x/old-x"));
    let x = w.home.join("x");
    w.app.start(Op::Trash(vec![x.clone()]));
    until(&mut w, "it is gone", |app| app.running() == 0 && !there(app, "x") && !there(app, "x/old-x"));
    w.app.start(Op::Move(vec![(w.home.join("sub/x"), x)]));
    until(&mut w, "the other is there", |app| app.running() == 0 && there(app, "x"));
    until(&mut w, "what was in the old one is not", |app| !there(app, "x/old-x"));
}

#[test]
fn a_file_that_another_program_removes_says_what_was_not_renamed() {
    let mut w = Window::new("removed-name", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    fs::remove_file(w.home.join("a.txt")).unwrap();
    until(&mut w, "it is gone", |app| app.tabs.pane().entries().len() == 1);
    assert_eq!((said(&w), w.app.tabs.pane().renaming.is_none()), ("“a.txt” was not renamed", true));
}

#[test]
fn a_name_that_waits_in_the_columns_does_not_have_all_that_is_listed_looked_through_each_frame() {
    let mut w = in_columns("columns-cost");
    type_name(&mut w, "f.txt", "half");
    w.draw(Vec::new(), NONE);
    // The least of three frames. A listing that comes in one of them is looked through once, for a name that goes with
    // it (`App::receive`), and that is not the frame's: the watcher's can come late, of what `in_columns` wrote.
    let looked = |w: &mut Window| {
        let before = pane::LOOKED_AT.get();
        w.draw(Vec::new(), NONE);
        pane::LOOKED_AT.get() - before
    };
    let least = (0..3).map(|_| looked(&mut w)).min();
    assert_eq!((least, column_name(&w).map(|(name, _)| name)), (Some(0), Some("half.txt".into())));
}

#[test]
fn a_result_can_have_the_name_of_one_that_is_gone() {
    let mut w = Window::new("gone-taken", &["sub"]);
    fs::write(w.home.join("sub/g.txt"), "").unwrap();
    look_for(&mut w, "txt");
    assert_eq!(paths(&w.app), ["sub/f.txt", "sub/g.txt"]);
    fs::remove_file(w.home.join("sub/f.txt")).unwrap(); // which nothing tells the search
    select(&mut w, &["g.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("f");
    w.press(NONE, Key::Enter);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("sub/f.txt").is_file());
    assert_eq!(error(&w), None);
}
