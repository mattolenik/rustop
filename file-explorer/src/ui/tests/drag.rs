//! Drags in the window, without a compositor: a stand-in is told what the compositor would be, and what it would
//! say is fed to the window.

use super::ops::{asks, ends, select, until};
use super::*;
use crate::dnd::{Dnd, DndAction, DropId, Event as Heard, Told};
use crate::ui::drag::Target;

fn all() -> DndAction {
    DndAction::Copy | DndAction::Move | DndAction::Ask
}

/// A window with the stand-in, and `b.txt` and the folder `other` beside `a.txt` and `sub` in its home.
fn window(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    fs::write(w.home.join("b.txt"), "b").unwrap();
    fs::create_dir(w.home.join("other")).unwrap();
    w.run(Cmd::Reload);
    w.app.drags.dnd = Some(Dnd::standin(&w.app.ctx));
    w.draw(Vec::new(), NONE);
    w
}

/// What the compositor was told since this was last asked.
fn told(w: &mut Window) -> Vec<Told> {
    std::mem::take(&mut w.app.drags.dnd.as_mut().unwrap().told)
}

/// The compositor says something, and the window is drawn until the worker has said what a drop meets.
fn hears(w: &mut Window, heard: Heard) {
    w.app.drags.dnd.as_mut().unwrap().feed(heard);
    w.draw(Vec::new(), NONE);
    w.wait(|app| app.drags.settled());
    w.draw(Vec::new(), NONE);
}

/// A drag is held over `at`: the window's own, or another program's of a file that is elsewhere.
fn over(w: &mut Window, at: egui::Pos2, own: bool, actions: DndAction) {
    hears(w, Heard::Over { pos: at, own, files: true, actions });
    if !own {
        hears(w, Heard::Files(vec!["/elsewhere/x".into()]));
    }
}

/// It is let go there, and what that starts has ended.
fn let_go(w: &mut Window, id: u64, at: egui::Pos2, paths: &[PathBuf], own: bool, (ctrl, shift): (bool, bool), actions: DndAction) {
    hears(w, Heard::Dropped { id: DropId(id), pos: at, paths: paths.to_vec(), own, ctrl, shift, actions });
    ends(w);
}

/// Where the item of this name is in the list: what selects it.
fn item(w: &mut Window, name: &str) -> Rect {
    w.draw(Vec::new(), NONE);
    let row = format!("{name}, ");
    w.labels.iter().find(|(label, _)| label.starts_with(&row)).unwrap_or_else(|| panic!("no {name} in {:?}", w.labels)).1
}

/// The empty space under the items of the pane.
fn space(w: &Window, pane: usize) -> egui::Pos2 {
    w.app.panes[pane].center_bottom() - vec2(0.0, 12.0)
}

fn said(w: &Window) -> Option<&str> {
    w.app.said.as_ref().map(|(what, _)| what.as_str())
}

/// What the status row says of the drag, and what the compositor was told last.
fn held(w: &mut Window) -> (Option<String>, Option<Told>) {
    (w.app.drags.says.clone(), told(w).pop())
}

#[test]
fn a_press_that_moves_drags_the_item_or_all_that_is_selected() {
    let mut w = window("drag-start");
    let (a, b) = (item(&mut w, "a.txt").center(), item(&mut w, "b.txt").center());
    let moved = |w: &mut Window, to: egui::Pos2, modifiers| w.draw(vec![Event::PointerMoved(to)], modifiers);
    // A press that hardly moves is a click still.
    w.button(a, PointerButton::Primary, true, NONE);
    moved(&mut w, a + vec2(3.0, 0.0), NONE);
    assert_eq!((told(&mut w), w.shown()), (vec![], at("", &[])));
    // Further, it is a drag of the item, which is then selected; and one drag, however far it goes.
    moved(&mut w, a + vec2(12.0, 0.0), NONE);
    assert_eq!((told(&mut w), w.shown()), (vec![Told::Start(vec![w.home.join("a.txt")], false, false)], at("", &["a.txt"])));
    moved(&mut w, a + vec2(40.0, 30.0), NONE);
    moved(&mut w, a + vec2(80.0, 60.0), NONE);
    assert_eq!(told(&mut w), []);
    // The compositor has the pointer from then on and never says that the button is up: egui was told so, and the
    // next click is a click.
    assert!(!w.app.ctx.input(|i| i.pointer.any_down()));
    hears(&mut w, Heard::Ended);
    w.click_at(b, PointerButton::Primary, NONE);
    assert_eq!(w.shown(), at("", &["b.txt"]));

    // Pressed on one of several selected: all of them, with the keys held as it begins.
    select(&mut w, &["a.txt", "b.txt", "sub"]);
    w.button(b, PointerButton::Primary, true, CTRL);
    moved(&mut w, b + vec2(0.0, 5.0), CTRL);
    moved(&mut w, b + vec2(0.0, 10.0), CTRL);
    let dragged = vec![w.home.join("sub"), w.home.join("a.txt"), w.home.join("b.txt")];
    assert_eq!((told(&mut w), w.shown()), (vec![Told::Start(dragged, true, false)], at("", &["sub", "a.txt", "b.txt"])));
    hears(&mut w, Heard::Ended);

    // A press beside the names is the rubber band's, as ever.
    let beside = pos2(w.app.panes[0].right() - 30.0, a.y);
    w.button(beside, PointerButton::Primary, true, NONE);
    moved(&mut w, beside + vec2(0.0, 12.0), NONE);
    moved(&mut w, beside + vec2(0.0, 24.0), NONE);
    w.button(beside + vec2(0.0, 24.0), PointerButton::Primary, false, NONE);
    assert_eq!(told(&mut w), []);

    // Under a sheet nothing is dragged out.
    select(&mut w, &["a.txt"]);
    w.run(Cmd::Delete);
    w.app.run(Cmd::Drag(vec![w.home.join("a.txt")], false));
    assert_eq!(told(&mut w), []);
}

#[test]
fn where_things_can_be_dropped() {
    let mut w = window("drag-targets");
    w.app.run(Cmd::EditBookmarks(Edit::Add(w.home.join("sub/deep"))));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::OpenTab(Place::Folder(w.home.join("sub"))));
    w.run(Cmd::Tab(0));
    let (home, pane) = (w.home.clone(), w.app.tabs.pane().id());
    let sub = item(&mut w, "sub").center();
    // Nothing is a target until something is dragged over the window.
    assert_eq!(w.app.target_at(sub), None);
    over(&mut w, sub, false, all());
    let target = |w: &mut Window, at: egui::Pos2| w.app.target_at(at);

    // A folder among the items; a file is no target of its own, so there it is the folder shown, as in the empty space.
    assert_eq!(target(&mut w, sub), Some(Target::Item(pane, home.join("sub"))));
    let file = item(&mut w, "a.txt").center();
    assert_eq!(target(&mut w, file), Some(Target::Pane(home.clone())));
    let empty = space(&w, 0);
    assert_eq!(target(&mut w, empty), Some(Target::Pane(home.clone())));
    // The tabs, the way to the folder, and the sidebar: "Home" is in each.
    let homes: Vec<_> = w.labels_named("Home").iter().filter_map(|rect| w.app.target_at(rect.center())).collect();
    assert_eq!(homes, [Target::Tab(0, Some(home.clone())), Target::Crumb(home.clone()), Target::Place(home.clone())]);
    let named = |w: &mut Window, name: &str| w.find(name).and_then(|rect| w.app.target_at(rect.center()));
    assert_eq!(named(&mut w, "sub"), Some(Target::Tab(1, Some(home.join("sub")))));
    assert_eq!(named(&mut w, "deep"), Some(Target::Place(home.join("sub/deep"))), "a bookmark");
    assert_eq!(named(&mut w, "Bookmarks"), Some(Target::Bookmarks));
    assert_eq!(named(&mut w, "Trash"), Some(Target::Trash));
    assert_eq!(named(&mut w, "Recent"), None);
    assert_eq!(named(&mut w, "Back (Alt+Left)"), None);

    // What a search found, as a whole, takes nothing; a folder among the results does.
    w.run(Cmd::SearchFor { pane, from: Place::Folder(home.clone()), text: "e".into(), contents: false });
    until(&mut w, "the search ends", |app| !app.tabs.pane().searching());
    let found = item(&mut w, "deep").center();
    assert_eq!(target(&mut w, found), Some(Target::Item(pane, home.join("sub/deep"))));
    let empty = space(&w, 0);
    assert_eq!(target(&mut w, empty), None);
    w.run(Cmd::Escape);

    // Under a sheet nothing takes anything, and the compositor is told so.
    over(&mut w, sub, false, all());
    assert_eq!(told(&mut w).pop(), Some(Told::Accept(Some(DndAction::Copy))));
    select(&mut w, &["a.txt"]);
    w.run(Cmd::Delete);
    w.draw(Vec::new(), NONE);
    assert_eq!((target(&mut w, sub), told(&mut w)), (None, vec![Told::Accept(None)]));
    // Nor under Quick Look, out of which nothing is dragged either.
    asks(&mut w);
    w.press(NONE, Key::Escape);
    assert_eq!((target(&mut w, sub), told(&mut w)), (Some(Target::Item(pane, home.join("sub"))), vec![Told::Accept(Some(DndAction::Copy))]));
    w.run(Cmd::QuickLook);
    w.draw(Vec::new(), NONE);
    assert!(w.app.quick.is_some());
    w.app.run(Cmd::Drag(vec![home.join("a.txt")], false));
    assert_eq!((target(&mut w, sub), told(&mut w)), (None, vec![Told::Accept(None)]));
    // When the drag has left, the views say nothing more.
    w.press(NONE, Key::Escape);
    hears(&mut w, Heard::Left);
    assert_eq!(target(&mut w, sub), None);
}

#[test]
fn a_drop_into_a_folder_moves_copies_or_links() {
    let mut w = window("drag-drop");
    let home = w.home.clone();
    let a = vec![home.join("a.txt")];
    let (sub, own_row) = (item(&mut w, "sub").center(), item(&mut w, "a.txt").center());
    let there = |name: &str| home.join(name).symlink_metadata().is_ok();

    // Held over a folder: a move, since it is on the same file system; the status row says so, and the item is faint.
    w.app.run(Cmd::Drag(a.clone(), false));
    assert_eq!(told(&mut w), [Told::Start(a.clone(), false, false)]);
    over(&mut w, sub, true, all());
    assert_eq!(held(&mut w), (Some("Moving “a.txt” to “sub”".into()), Some(Told::Accept(Some(DndAction::Move)))));
    assert!(crate::ui::drag::dragged(&w.app.ctx).contains(&a[0]));
    // Over itself and the rest of its own folder it would go where it is: refused, and nothing is said.
    over(&mut w, own_row, true, all());
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    let empty = space(&w, 0);
    over(&mut w, empty, true, all());
    assert_eq!(held(&mut w), (None, None), "as before: said once");
    over(&mut w, sub, true, all());
    // Let go: moved by a job like any other, which Undo takes back; its source hears that it was a move.
    let_go(&mut w, 1, sub, &a, true, (false, false), all());
    assert_eq!((there("a.txt"), there("sub/a.txt")), (false, true));
    assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(1), Some(DndAction::Move))), Some("Moved a.txt")));
    assert_eq!(w.app.drags.says, None);
    hears(&mut w, Heard::Ended);
    assert!(crate::ui::drag::dragged(&w.app.ctx).is_empty());
    w.run(Cmd::Undo);
    ends(&mut w);
    assert_eq!((there("a.txt"), there("sub/a.txt")), (true, false));

    // With Ctrl held as it is let go: a copy. With Ctrl and Shift: a link.
    over(&mut w, sub, false, all());
    let_go(&mut w, 2, sub, &a, false, (true, false), all());
    assert_eq!((there("a.txt"), home.join("sub/a.txt").is_file()), (true, true));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(2), Some(DndAction::Copy))));
    over(&mut w, sub, false, all());
    let_go(&mut w, 3, sub, &[home.join("b.txt")], false, (true, true), all());
    assert_eq!((there("b.txt"), fs::read_link(home.join("sub/b.txt")).ok()), (true, Some(home.join("b.txt"))));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(3), Some(DndAction::Copy))));

    // A drag that began with Ctrl allows only copies: held and let go without a key, it is one still.
    w.app.tabs.pane_mut().select_none();
    w.draw(vec![Event::ModifiersChanged(CTRL)], CTRL);
    w.app.run(Cmd::Drag(vec![home.join("b.txt")], false));
    assert_eq!(told(&mut w), [Told::Start(vec![home.join("b.txt")], true, false)]);
    let other = item(&mut w, "other").center();
    over(&mut w, other, true, DndAction::Copy);
    assert_eq!(held(&mut w), (Some("Copying “b.txt” to “other”".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    let_go(&mut w, 4, other, &[home.join("b.txt")], true, (false, false), DndAction::Copy);
    assert_eq!((there("b.txt"), there("other/b.txt")), (true, true));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(4), Some(DndAction::Copy))));
}

#[test]
fn what_takes_no_drop_is_refused() {
    let mut w = window("drag-refused");
    let home = w.home.clone();
    let (sub, other) = (item(&mut w, "sub").center(), item(&mut w, "other").center());
    let refused = |w: &mut Window, id: u64| {
        assert_eq!((told(w).pop(), w.app.running()), (Some(Told::Finish(DropId(id), None)), 0));
    };

    // A folder into itself, or into a folder inside it.
    w.app.run(Cmd::Drag(vec![home.join("sub")], false));
    over(&mut w, sub, true, all());
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    let_go(&mut w, 1, sub, &[home.join("sub")], true, (true, false), all());
    refused(&mut w, 1);
    hears(&mut w, Heard::Ended);
    w.run(Cmd::Go(Place::Folder(home.join("sub"))));
    let deep = item(&mut w, "deep").center();
    over(&mut w, deep, false, all());
    let_go(&mut w, 2, deep, &[home.join("sub")], false, (false, false), all());
    refused(&mut w, 2);
    assert!(home.join("sub/deep").is_dir() && !home.join("sub/deep/sub").exists());
    w.run(Cmd::Back);

    // A drag without files; and one let go where nothing takes it.
    hears(&mut w, Heard::Over { pos: other, own: false, files: false, actions: all() });
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    let back = w.find("Back (Alt+Left)").unwrap().center();
    over(&mut w, back, false, all());
    let_go(&mut w, 3, back, &[home.join("a.txt")], false, (false, false), all());
    refused(&mut w, 3);

    // A folder that cannot be written to: why is said while the drag is held there, and when it is let go.
    fs::set_permissions(home.join("other"), std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    let why = "Nothing can be put into “other”: it can't be written to";
    over(&mut w, other, false, all());
    assert_eq!(held(&mut w), (Some(why.into()), Some(Told::Accept(None))));
    let_go(&mut w, 4, other, &[home.join("a.txt")], false, (false, false), all());
    refused(&mut w, 4);
    assert_eq!((said(&w), home.join("a.txt").exists()), (Some(why), true));
    fs::set_permissions(home.join("other"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

    // Under a sheet.
    over(&mut w, sub, false, all());
    select(&mut w, &["b.txt"]);
    w.run(Cmd::Delete);
    asks(&mut w);
    hears(&mut w, Heard::Dropped { id: DropId(5), pos: sub, paths: vec![home.join("a.txt")], own: false, ctrl: false, shift: false, actions: all() });
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(5), None)));
    assert!(home.join("a.txt").exists() && w.app.sheet.is_some());
}

#[test]
fn a_drop_on_the_trash_and_on_the_bookmarks() {
    let mut w = window("drag-trash");
    let home = w.home.clone();
    let trashed = |w: &Window| home.parent().unwrap().join("Trash/files").read_dir().map_or(0, Iterator::count) + usize::from(w.home.join("a.txt").exists());
    let trash = w.find("Trash").unwrap().center();
    w.app.run(Cmd::Drag(vec![home.join("a.txt")], false));
    over(&mut w, trash, true, all());
    assert_eq!(held(&mut w), (Some("Moving “a.txt” to Trash".into()), Some(Told::Accept(Some(DndAction::Move)))));
    let_go(&mut w, 1, trash, &[home.join("a.txt")], true, (false, false), all());
    assert_eq!((trashed(&w), home.join("a.txt").exists(), said(&w)), (1, false, Some("Moved a.txt to Trash")));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), Some(DndAction::Move))));
    hears(&mut w, Heard::Ended);
    // What may only be copied is not thrown away.
    over(&mut w, trash, false, DndAction::Copy);
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    // Asked first where the command is.
    w.app.settings.confirm_trash = true;
    over(&mut w, trash, false, all());
    hears(&mut w, Heard::Dropped { id: DropId(2), pos: trash, paths: vec![home.join("b.txt")], own: false, ctrl: false, shift: false, actions: all() });
    asks(&mut w);
    assert!(home.join("b.txt").exists());
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert!(!home.join("b.txt").exists());

    // There is no bookmark yet, and so no heading: it is there while something is dragged over the window. Of what
    // is dropped on it the folders are bookmarked.
    assert_eq!(w.find("Bookmarks"), None);
    over(&mut w, trash, false, all());
    let heading = w.find("Bookmarks").expect("no heading to drop on").center();
    over(&mut w, heading, false, all());
    assert_eq!(held(&mut w), (Some("Adding “x” to Bookmarks".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    hears(&mut w, Heard::Dropped { id: DropId(3), pos: heading, paths: vec![home.join("sub"), home.join("b.txt"), home.join("other")], own: false, ctrl: false, shift: false, actions: all() });
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 2);
    assert_eq!((w.bookmarks(), told(&mut w).pop()), ("~/sub\n~/other\n".into(), Some(Told::Finish(DropId(3), Some(DndAction::Copy)))));
}

#[test]
fn held_over_a_folder_or_a_tab_it_opens() {
    let mut w = window("drag-hold");
    w.run(Cmd::OpenTab(Place::Folder(w.home.join("other"))));
    w.run(Cmd::Tab(0));
    let sub = item(&mut w, "sub").center();
    let wait = |w: &mut Window, secs: f64| {
        w.time += secs;
        w.draw(Vec::new(), NONE);
        w.settle();
        w.draw(Vec::new(), NONE);
    };
    over(&mut w, sub, false, all());
    wait(&mut w, 0.2);
    assert_eq!(w.shown(), at("", &[]));
    // Moved on over the same folder, it is still held over it.
    over(&mut w, sub + vec2(2.0, 1.0), false, all());
    wait(&mut w, 0.5);
    assert_eq!(w.shown(), at("sub", &[]));
    // What is under it now is its own: `deep`, or the folder shown, and only a folder opens.
    wait(&mut w, 2.0);
    assert!(matches!(w.shown().0.as_str(), "sub" | "sub/deep"));

    // A tab that is not shown is; the one shown stays.
    let tab = w.find("other").unwrap().center();
    over(&mut w, tab, false, all());
    assert_eq!(held(&mut w), (Some("Copying “x” to “other”".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    wait(&mut w, 0.8);
    assert_eq!(w.tabs().split(' ').next_back(), Some("[other]"));
    wait(&mut w, 2.0);
    assert_eq!(w.tabs().split(' ').next_back(), Some("[other]"));
    // Somewhere else for a moment and back, the time begins anew.
    w.run(Cmd::Tab(0));
    over(&mut w, tab, false, all());
    wait(&mut w, 0.2);
    let empty = space(&w, 0);
    over(&mut w, empty, false, all());
    over(&mut w, tab, false, all());
    wait(&mut w, 0.2);
    assert_ne!(w.tabs().split(' ').next_back(), Some("[other]"));
}

#[test]
fn another_program_s_drop_is_done_by_the_same_rules_and_what_it_made_is_selected() {
    let mut w = window("drag-foreign");
    let home = w.home.clone();
    let theirs = home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    for name in ["x.txt", "y\n%-.txt"] {
        fs::write(theirs.join(name), name).unwrap();
    }
    let files = vec![theirs.join("x.txt"), theirs.join("y\n%-.txt")];
    // As it comes it is not known which files they are, nor where from, and so not whether they would be moved:
    // nothing is answered yet.
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    assert_eq!(held(&mut w), (None, None));
    // A moment later it is: a move, since they are on the same file system, and its source hears that.
    hears(&mut w, Heard::Files(files.clone()));
    assert_eq!(held(&mut w), (Some("Moving 2 items to “Home”".into()), Some(Told::Accept(Some(DndAction::Move)))));
    let_go(&mut w, 6, empty, &files, false, (false, false), all());
    assert_eq!(told(&mut w), [Told::Finish(DropId(6), Some(DndAction::Move))]);
    assert_eq!((theirs.read_dir().unwrap().count(), w.shown()), (0, at("", &["x.txt", "y\n%-.txt"])));
    // Into the folder they are in already nothing is dropped, nor a folder into itself.
    fs::create_dir(theirs.join("d")).unwrap();
    w.run(Cmd::Go(Place::Folder(theirs.clone())));
    let (d, empty) = (item(&mut w, "d").center(), space(&w, 0));
    hears(&mut w, Heard::Over { pos: d, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![theirs.join("d")]));
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    assert_eq!(held(&mut w), (None, None));
    hears(&mut w, Heard::Left);
    w.run(Cmd::Back);

    // Let go before its files were known, the worker is asked where they come from before anything is done.
    fs::write(theirs.join("w.txt"), "w").unwrap();
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    w.app.drags.dnd.as_mut().unwrap().feed(Heard::Dropped { id: DropId(7), pos: empty, paths: vec![theirs.join("w.txt")], own: false, ctrl: false, shift: false, actions: all() });
    w.draw(Vec::new(), NONE);
    assert_eq!((told(&mut w), w.app.running()), (vec![], 0), "it waits for the worker");
    w.wait(|app| app.drags.settled());
    ends(&mut w);
    assert_eq!(told(&mut w), [Told::Finish(DropId(7), Some(DndAction::Move))]);
    assert!(!theirs.join("w.txt").exists() && w.home.join("w.txt").exists());

    // From a source that allows only copies, they are copied; into the pane of a split that the drag is over.
    fs::write(theirs.join("z.txt"), "z").unwrap();
    w.run(Cmd::Split);
    w.run(Cmd::OtherPane);
    w.run(Cmd::Go(Place::Folder(home.join("sub"))));
    w.run(Cmd::OtherPane);
    w.draw(Vec::new(), NONE);
    let right = space(&w, 1);
    hears(&mut w, Heard::Over { pos: right, own: false, files: true, actions: DndAction::Copy });
    hears(&mut w, Heard::Files(vec![theirs.join("z.txt")]));
    assert_eq!(held(&mut w), (Some("Copying “z.txt” to “sub”".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    let_go(&mut w, 8, right, &[theirs.join("z.txt")], false, (false, false), DndAction::Copy);
    assert!(theirs.join("z.txt").exists() && home.join("sub/z.txt").exists());
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(8), Some(DndAction::Copy))));
    let other = w.app.tabs.other().unwrap();
    assert_eq!(other.selected_paths(), [home.join("sub/z.txt")]);
}
