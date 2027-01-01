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

/// What the compositor says a moment after a drag was let go: its files, and the keys if this window has the keyboard.
fn dropped(id: u64, at: egui::Pos2, paths: &[PathBuf], keys: Option<(bool, bool)>, actions: DndAction) -> Heard {
    Heard::Dropped { id: DropId(id), pos: at, paths: paths.to_vec(), keys, actions }
}

/// It is let go there with these keys held, and what that starts has ended.
fn let_go(w: &mut Window, id: u64, at: egui::Pos2, paths: &[PathBuf], own: bool, keys: (bool, bool), actions: DndAction) {
    hears(w, Heard::LetGo { id: DropId(id), pos: at, own, agreed: DndAction::Ask });
    hears(w, dropped(id, at, paths, Some(keys), actions));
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
    assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(1), Some(DndAction::Move))), "Moved “a.txt”"));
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

    // A folder that cannot be written to: why is said while the drag is held there. (The compositor lets nothing be
    // dropped that was refused; if it did, nothing would be made of it.)
    fs::set_permissions(home.join("other"), std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    let why = "Nothing can be put into “other”: it can't be written to";
    over(&mut w, other, false, all());
    assert_eq!(held(&mut w), (Some(why.into()), Some(Told::Accept(None))));
    let_go(&mut w, 4, other, &[home.join("a.txt")], false, (false, false), all());
    refused(&mut w, 4);
    assert!(home.join("a.txt").exists());
    fs::set_permissions(home.join("other"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

    // Under a sheet.
    over(&mut w, sub, false, all());
    select(&mut w, &["b.txt"]);
    w.run(Cmd::Delete);
    asks(&mut w);
    hears(&mut w, Heard::LetGo { id: DropId(5), pos: sub, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(5, sub, &[home.join("a.txt")], Some((false, false)), all()));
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
    assert_eq!((trashed(&w), home.join("a.txt").exists(), said(&w)), (1, false, "Moved “a.txt” to Trash"));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), Some(DndAction::Move))));
    hears(&mut w, Heard::Ended);
    // What may only be copied is not thrown away.
    over(&mut w, trash, false, DndAction::Copy);
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    // Asked first where the command is.
    w.app.settings.confirm_trash = true;
    over(&mut w, trash, false, all());
    hears(&mut w, Heard::LetGo { id: DropId(2), pos: trash, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(2, trash, &[home.join("b.txt")], Some((false, false)), all()));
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
    hears(&mut w, Heard::LetGo { id: DropId(3), pos: heading, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(3, heading, &[home.join("sub"), home.join("b.txt"), home.join("other")], Some((false, false)), all()));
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
    // What is under it now is a file of that folder: only a folder opens.
    wait(&mut w, 2.0);
    assert_eq!(w.shown(), at("sub", &[]), "a file is under it there");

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

    // Taken over the folder's empty space, then moved on to a folder in it and let go there at once, before the
    // worker has said what it meets in that one: it is asked before anything is done, and it goes into that folder.
    fs::write(theirs.join("w.txt"), "w").unwrap();
    let (empty, sub) = (space(&w, 0), item(&mut w, "sub").center());
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![theirs.join("w.txt")]));
    assert_eq!(held(&mut w).1, Some(Told::Accept(Some(DndAction::Move))));
    for heard in [Heard::Over { pos: sub, own: false, files: true, actions: all() }, Heard::LetGo { id: DropId(7), pos: sub, own: false, agreed: DndAction::Ask }, dropped(7, sub, &[theirs.join("w.txt")], Some((false, false)), all())] {
        w.app.drags.dnd.as_mut().unwrap().feed(heard);
    }
    w.draw(Vec::new(), NONE);
    assert_eq!((told(&mut w), w.app.running()), (vec![], 0), "it waits for the worker");
    w.wait(|app| app.drags.settled());
    ends(&mut w);
    assert_eq!(told(&mut w), [Told::Finish(DropId(7), Some(DndAction::Move))]);
    assert!(!theirs.join("w.txt").exists() && w.home.join("sub/w.txt").exists());
    // Let go before anything was agreed on with its source, it is nothing: its files were not even known.
    fs::write(theirs.join("v.txt"), "v").unwrap();
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    hears(&mut w, Heard::LetGo { id: DropId(9), pos: empty, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(9, empty, &[theirs.join("v.txt")], Some((false, false)), all()));
    assert_eq!((told(&mut w), theirs.join("v.txt").exists()), (vec![Told::Finish(DropId(9), None)], true));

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

#[test]
fn a_drop_goes_where_it_was_let_go_whatever_is_there_a_moment_later() {
    let mut w = window("drag-let-go");
    let home = w.home.clone();
    let theirs = home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    let sub = item(&mut w, "sub").center();
    // Held over a folder, and let go before it has opened: its files and the keys come a moment later.
    hears(&mut w, Heard::Over { pos: sub, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    assert_eq!(held(&mut w).0.as_deref(), Some("Moving “x.txt” to “sub”"));
    hears(&mut w, Heard::LetGo { id: DropId(1), pos: sub, own: false, agreed: DndAction::Ask });
    assert_eq!((w.app.drags.says.clone(), w.app.target_at(sub)), (None, None), "it is no longer held there");
    // Meanwhile nothing opens for having been held, however long that takes.
    w.time += 0.8;
    w.draw(Vec::new(), NONE);
    w.settle();
    assert_eq!(w.shown(), at("", &[]));
    // And should the window show something else at that place by then, it still goes where it was let go.
    w.run(Cmd::Go(Place::Folder(home.join("sub"))));
    let there_now = item(&mut w, "deep").center();
    assert!((there_now - sub).length() < 30.0, "`deep` is about where `sub` was");
    hears(&mut w, dropped(1, sub, &[theirs.join("x.txt")], Some((false, false)), all()));
    ends(&mut w);
    assert!(home.join("sub/x.txt").exists() && !home.join("sub/deep/x.txt").exists() && !theirs.join("x.txt").exists());
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), Some(DndAction::Move))));
}

#[test]
fn nothing_opens_for_being_dragged_and_held_over_itself() {
    let mut w = window("drag-hold-own");
    let home = w.home.clone();
    let hold = |w: &mut Window| {
        for _ in 0..3 {
            w.time += 0.4;
            w.draw(Vec::new(), NONE);
            w.settle();
        }
        w.draw(Vec::new(), NONE);
    };
    // A drag begins on the item's own name: resting there, the folder is not gone into with itself in hand.
    let sub = item(&mut w, "sub").center();
    w.app.run(Cmd::Drag(vec![home.join("sub")], false));
    over(&mut w, sub, true, all());
    assert_eq!(w.app.target_at(sub), Some(Target::Dragged));
    hold(&mut w);
    assert_eq!((w.shown(), held(&mut w).1), (at("", &[]), Some(Told::Accept(None))));
    hears(&mut w, Heard::Ended);
    hears(&mut w, Heard::Left);

    // Nor is a folder inside the one dragged, which another pane shows.
    w.run(Cmd::Split);
    w.run(Cmd::OtherPane);
    w.run(Cmd::Go(Place::Folder(home.join("sub"))));
    let deep = item(&mut w, "deep").center();
    w.app.run(Cmd::Drag(vec![home.join("sub")], false));
    over(&mut w, deep, true, all());
    hold(&mut w);
    assert_eq!((w.shown(), held(&mut w).1), (at("sub", &[]), Some(Told::Accept(None))));
    hears(&mut w, Heard::Ended);
    hears(&mut w, Heard::Left);
    w.run(Cmd::Back);
    w.run(Cmd::Split);

    // One that only cannot be written to does open: what is in it may take the drop.
    fs::create_dir(home.join("other/inner")).unwrap();
    fs::set_permissions(home.join("other"), std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    let other = item(&mut w, "other").center();
    w.app.run(Cmd::Drag(vec![home.join("a.txt")], false));
    over(&mut w, other, true, all());
    assert!(held(&mut w).0.is_some_and(|why| why.contains("can't be written to")));
    hold(&mut w);
    assert_eq!(w.shown(), at("other", &[]));
    fs::set_permissions(home.join("other"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[test]
fn the_dragged_items_own_rows_take_nothing_not_even_a_copy() {
    let mut w = window("drag-wobble");
    let home = w.home.clone();
    let names = |w: &Window| fs::read_dir(&w.home).unwrap().count();
    let before = names(&w);
    // Ctrl and a click whose press wobbles: to the window a drag that allows copies, let go where it began.
    let a = item(&mut w, "a.txt").center();
    w.button(a, PointerButton::Primary, true, CTRL);
    w.draw(vec![Event::PointerMoved(a + vec2(4.0, 0.0))], CTRL);
    w.draw(vec![Event::PointerMoved(a + vec2(7.0, 0.0))], CTRL);
    assert_eq!(told(&mut w), [Told::Start(vec![home.join("a.txt")], true, false)]);
    over(&mut w, a + vec2(7.0, 0.0), true, DndAction::Copy);
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    // (The compositor lets nothing be dropped that was refused; if it did, nothing would be made of it.)
    let_go(&mut w, 1, a + vec2(7.0, 0.0), &[home.join("a.txt")], true, (true, false), DndAction::Copy);
    assert_eq!((told(&mut w).pop(), names(&w), w.app.running()), (Some(Told::Finish(DropId(1), None)), before, 0));
    hears(&mut w, Heard::Ended);
    // The same for the files of another window that shows this folder: on the row nothing, on the empty space copies.
    hears(&mut w, Heard::Over { pos: a, own: false, files: true, actions: DndAction::Copy });
    hears(&mut w, Heard::Files(vec![home.join("a.txt")]));
    assert_eq!(held(&mut w), (None, Some(Told::Accept(None))));
    assert!(crate::ui::drag::dragged(&w.app.ctx).contains(&home.join("a.txt")), "faint here too");
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: DndAction::Copy });
    assert_eq!(held(&mut w), (Some("Copying “a.txt” to “Home”".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    hears(&mut w, Heard::Left);
    assert!(crate::ui::drag::dragged(&w.app.ctx).is_empty());
}

/// A window that does not have the keyboard, with `theirs/x.txt` beside its home held over its empty space by a
/// source that allows `actions`, and let go there: the keys held are not known.
fn unseen(tag: &str, actions: DndAction) -> (Window, PathBuf) {
    let mut w = window(tag);
    let theirs = w.home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    w.draw(vec![Event::WindowFocused(false)], NONE);
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    (w, theirs)
}

#[test]
fn a_drop_whose_keys_cannot_be_seen_asks_in_a_menu_before_it_moves_anything() {
    let outcome = |w: &Window, theirs: &Path| (theirs.join("x.txt").exists(), w.home.join("x.txt").is_file(), w.home.join("x.txt").is_symlink());
    for (choice, done, told_last, there) in [
        ("Move here", "Moved “x.txt”", Some(DndAction::Move), (false, true, false)),
        ("Copy here", "Copied “x.txt”", Some(DndAction::Copy), (true, true, false)),
        ("Link here", "Linked “x.txt”", Some(DndAction::Copy), (true, true, true)),
        ("Cancel", "", None, (true, false, false)),
        ("Escape", "", None, (true, false, false)),
        ("elsewhere", "", None, (true, false, false)),
    ] {
        let (mut w, theirs) = unseen(&format!("drag-menu-{}", choice.replace(' ', "-")), all());
        // Held: it will be asked, which the source hears as a move that "ask" stands in for.
        assert_eq!(held(&mut w), (Some("Dropping “x.txt” into “Home”…".into()), Some(Told::Accept(Some(DndAction::Move)))));
        let empty = space(&w, 0);
        hears(&mut w, Heard::LetGo { id: DropId(3), pos: empty, own: false, agreed: DndAction::Ask });
        hears(&mut w, dropped(3, empty, &[theirs.join("x.txt")], None, all()));
        // Nothing is done, and its source is told nothing, until the menu is answered.
        assert_eq!((w.menu_open(), told(&mut w), w.app.running(), outcome(&w, &theirs)), (true, vec![], 0, (true, false, false)), "{choice}");
        let labels: Vec<&str> = ["Move here", "Copy here", "Link here", "Cancel"].into_iter().filter(|label| w.labels.iter().any(|(name, _)| name == label)).collect();
        assert_eq!(labels.len(), 4, "{:?}", w.labels);
        match choice {
            "Escape" => w.press(NONE, Key::Escape),
            "elsewhere" => w.click("Back (Alt+Left)", PointerButton::Primary, NONE),
            choice => w.click(choice, PointerButton::Primary, NONE),
        }
        ends(&mut w);
        assert_eq!((w.menu_open(), told(&mut w), outcome(&w, &theirs)), (false, vec![Told::Finish(DropId(3), told_last)], there), "{choice}");
        assert_eq!(said(&w), done, "{choice}");
    }
}

#[test]
fn a_drop_whose_keys_cannot_be_seen_and_whose_source_cannot_be_asked_is_a_copy() {
    // As GTK's and Qt's sources: a move and a copy, and no asking.
    let (mut w, theirs) = unseen("drag-unseen-copy", DndAction::Copy | DndAction::Move);
    assert_eq!(held(&mut w), (Some("Copying “x.txt” to “Home”".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    let empty = space(&w, 0);
    let_go_unseen(&mut w, 1, empty, &[theirs.join("x.txt")], DndAction::Copy | DndAction::Move);
    assert!(theirs.join("x.txt").exists() && w.home.join("x.txt").exists() && !w.menu_open());
    assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(1), Some(DndAction::Copy))), "Copied “x.txt”, not moved: the keys held could not be seen"));

    // Where its source narrowed it as it began there is nothing to ask: Shift there is a move here, Ctrl a copy.
    for (actions, moved) in [(DndAction::Move, true), (DndAction::Copy, false)] {
        let (mut w, theirs) = unseen(&format!("drag-unseen-{moved}"), actions);
        let empty = space(&w, 0);
        let_go_unseen(&mut w, 2, empty, &[theirs.join("x.txt")], actions);
        assert_eq!((theirs.join("x.txt").exists(), w.home.join("x.txt").exists(), w.menu_open()), (!moved, true, false));
        assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(2), Some(actions))), if moved { "Moved “x.txt”" } else { "Copied “x.txt”" }));
    }
    // And the window that has the keyboard asks nothing: the keys say it.
    let mut w = window("drag-seen");
    let empty = space(&w, 0);
    let theirs = w.home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    let_go(&mut w, 3, empty, &[theirs.join("x.txt")], false, (false, false), all());
    assert_eq!((theirs.join("x.txt").exists(), w.menu_open(), told(&mut w).pop()), (false, false, Some(Told::Finish(DropId(3), Some(DndAction::Move)))));
}

/// Let go over a window that hears of no key.
fn let_go_unseen(w: &mut Window, id: u64, at: egui::Pos2, paths: &[PathBuf], actions: DndAction) {
    hears(w, Heard::LetGo { id: DropId(id), pos: at, own: false, agreed: DndAction::Ask });
    hears(w, dropped(id, at, paths, None, actions));
    ends(w);
}

#[test]
fn a_source_hears_that_its_drop_was_taken_only_once_a_job_has_begun() {
    let mut w = window("drag-finish");
    let home = w.home.clone();
    let (sub, trash) = (item(&mut w, "sub").center(), w.find("Trash").unwrap().center());
    // The Trash asks first: until it is answered nothing was taken, and Cancel leaves it so.
    w.app.settings.confirm_trash = true;
    over(&mut w, trash, false, all());
    hears(&mut w, Heard::LetGo { id: DropId(1), pos: trash, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(1, trash, &[home.join("a.txt")], Some((false, false)), all()));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), None)));
    asks(&mut w);
    w.press(NONE, Key::Escape);
    assert!(home.join("a.txt").exists() && w.app.sheet.is_none());
    // The window is closing and starts no job.
    w.app.closing = true;
    over(&mut w, sub, false, all());
    hears(&mut w, Heard::LetGo { id: DropId(2), pos: sub, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(2, sub, &[home.join("a.txt")], Some((false, false)), all()));
    assert_eq!((told(&mut w).pop(), w.app.running(), home.join("a.txt").exists()), (Some(Told::Finish(DropId(2), None)), 0, true));
    w.app.closing = false;

    // What is dropped is gone by the time it comes: the job says so, as of anything it cannot do.
    hears(&mut w, Heard::Over { pos: sub, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![home.join("gone.txt"), home.join("b.txt")]));
    hears(&mut w, Heard::LetGo { id: DropId(3), pos: sub, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(3, sub, &[home.join("gone.txt"), home.join("b.txt")], Some((false, false)), all()));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(3), Some(DndAction::Move))));
    asks(&mut w);
    assert!(matches!(&w.app.sheet, Some(sheets::Sheet::Asked(_))), "the job asks about what failed");
}

#[test]
fn another_program_s_drag_after_ours_is_judged_as_its_own() {
    let mut w = window("drag-after-ours");
    let home = w.home.clone();
    let theirs = home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    // Ours was one out of the Trash, which only ever moves, and was let go over another program, which has not
    // finished with it.
    w.app.run(Cmd::Drag(vec![home.join("a.txt")], true));
    assert_eq!(told(&mut w), [Told::Start(vec![home.join("a.txt")], false, true)]);
    hears(&mut w, Heard::Ended);
    assert!(crate::ui::drag::dragged(&w.app.ctx).is_empty());
    // Theirs is held with Ctrl: its own files, copied.
    let sub = item(&mut w, "sub").center();
    hears(&mut w, Heard::Over { pos: sub, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    assert_eq!(held(&mut w).0.as_deref(), Some("Moving “x.txt” to “sub”"));
    let_go(&mut w, 1, sub, &[theirs.join("x.txt")], false, (true, false), all());
    assert!(theirs.join("x.txt").exists() && home.join("sub/x.txt").exists() && home.join("a.txt").exists());
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), Some(DndAction::Copy))));
    // And a drag of ours begins while that one is not ended for its source.
    w.app.run(Cmd::Drag(vec![home.join("b.txt")], false));
    assert_eq!(told(&mut w), [Told::Start(vec![home.join("b.txt")], false, false)]);
}

#[test]
fn a_drop_takes_no_more_from_its_source_than_was_agreed_on_while_it_was_held() {
    // As GTK's and Qt's sources, over a window without the keyboard: a copy is agreed on and said.
    let (mut w, theirs) = unseen("drag-agreed", DndAction::Copy | DndAction::Move);
    assert_eq!(held(&mut w), (Some("Copying “x.txt” to “Home”".into()), Some(Told::Accept(Some(DndAction::Copy)))));
    // Where the focus follows the mouse, sway gives the window the keyboard as the drag is let go, and the keys do
    // arrive: none is held, which on one file system would be a move. It is the copy that was agreed on.
    let empty = space(&w, 0);
    hears(&mut w, Heard::LetGo { id: DropId(1), pos: empty, own: false, agreed: DndAction::Copy });
    hears(&mut w, dropped(1, empty, &[theirs.join("x.txt")], Some((false, false)), DndAction::Copy | DndAction::Move));
    ends(&mut w);
    assert!(theirs.join("x.txt").exists() && w.home.join("x.txt").exists());
    // (The keys were seen after all, so that is not what is said.)
    assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(1), Some(DndAction::Copy))), "Copied “x.txt”, not moved: a copy was agreed on"));

    // The same with Shift seen then; and with the pointer gone on to the Trash in the moment it was let go.
    for (to_trash, keys) in [(false, (false, true)), (true, (false, false))] {
        let (mut w, theirs) = unseen(&format!("drag-agreed-{to_trash}"), DndAction::Copy | DndAction::Move);
        let at = if to_trash { w.find("Trash").unwrap().center() } else { space(&w, 0) };
        for heard in [Heard::Over { pos: at, own: false, files: true, actions: DndAction::Copy | DndAction::Move }, Heard::LetGo { id: DropId(2), pos: at, own: false, agreed: DndAction::Copy }] {
            w.app.drags.dnd.as_mut().unwrap().feed(heard);
        }
        hears(&mut w, dropped(2, at, &[theirs.join("x.txt")], Some(keys), DndAction::Copy | DndAction::Move));
        ends(&mut w);
        let copied = (!to_trash).then_some(DndAction::Copy);
        assert_eq!((theirs.join("x.txt").exists(), w.home.join("x.txt").exists(), told(&mut w).pop()), (true, !to_trash, Some(Told::Finish(DropId(2), copied))), "onto the Trash: {to_trash}");
    }

    // A move that was agreed on is still a copy if Ctrl is seen as it is let go: that takes less.
    let mut w = window("drag-agreed-less");
    let theirs = w.home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: DndAction::Copy | DndAction::Move });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    assert_eq!(held(&mut w), (Some("Moving “x.txt” to “Home”".into()), Some(Told::Accept(Some(DndAction::Move)))));
    let_go(&mut w, 3, empty, &[theirs.join("x.txt")], false, (true, false), DndAction::Copy | DndAction::Move);
    assert!(theirs.join("x.txt").exists() && w.home.join("x.txt").exists());
    assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(3), Some(DndAction::Copy))), "Copied “x.txt”"));
}

#[test]
fn what_the_compositor_had_agreed_on_counts_and_not_the_window_s_last_answer() {
    // The window has the keyboard; the drag comes from a copy's place to a move's in the frame before it is let go.
    let mut w = window("drag-compositor");
    let theirs = w.home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: DndAction::Copy | DndAction::Move });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    assert_eq!(held(&mut w), (Some("Moving “x.txt” to “Home”".into()), Some(Told::Accept(Some(DndAction::Move)))));
    // That answer did not reach the source: the compositor still has a copy, and says so as the drag is let go.
    hears(&mut w, Heard::LetGo { id: DropId(1), pos: empty, own: false, agreed: DndAction::Copy });
    hears(&mut w, dropped(1, empty, &[theirs.join("x.txt")], Some((false, false)), DndAction::Copy | DndAction::Move));
    ends(&mut w);
    assert!(theirs.join("x.txt").exists() && w.home.join("x.txt").exists(), "a copy, and no move");
    assert_eq!((told(&mut w).pop(), said(&w)), (Some(Told::Finish(DropId(1), Some(DndAction::Copy))), "Copied “x.txt”, not moved: a copy was agreed on"));
}

#[test]
fn out_of_the_trash_a_drag_restores_to_where_it_is_dropped_and_onto_it_trashes() {
    use super::trashed::{held as in_trash, trash_folder, trashed};
    let mut w = trashed("drag-restore", &["a.txt", "sub/f.txt", "sub"]);
    w.app.drags.dnd = Some(Dnd::standin(&w.app.ctx));
    w.draw(Vec::new(), NONE);
    let home = w.home.clone();
    let files = trash_folder(&w).join("files");
    let place = w.find("Home").unwrap().center();

    // A press on a trashed thing that moves: a drag that only moves, as with Shift.
    let row = item(&mut w, "f.txt").center();
    w.button(row, PointerButton::Primary, true, NONE);
    w.draw(vec![Event::PointerMoved(row + vec2(12.0, 0.0))], NONE);
    assert_eq!(told(&mut w), [Told::Start(vec![files.join("f.txt")], false, true)]);
    // Over a folder it is a restore to that folder, not to where it was; over the Trash itself it is nothing.
    over(&mut w, place, true, DndAction::Move);
    assert_eq!(held(&mut w), (Some("Restoring “f.txt” to “Home”".into()), Some(Told::Accept(Some(DndAction::Move)))));
    let (own_row, empty) = (item(&mut w, "a.txt").center(), space(&w, 0));
    for at in [own_row, empty] {
        over(&mut w, at, true, DndAction::Move);
        assert_eq!((w.app.target_at(at), w.app.drags.says.clone()), (Some(Target::Trash), None));
    }
    over(&mut w, place, true, DndAction::Move);
    let_go(&mut w, 1, place, &[files.join("f.txt")], true, (false, false), DndAction::Move);
    hears(&mut w, Heard::Ended);
    // Its record went with it: nothing of it is left in the Trash, and Undo trashes it again.
    assert_eq!((home.join("f.txt").is_file(), home.join("sub/f.txt").exists(), in_trash(&w), said(&w)), (true, false, (2, 2), "Restored “f.txt”"));
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), Some(DndAction::Move))));
    w.run(Cmd::Undo);
    ends(&mut w);
    assert_eq!((home.join("f.txt").exists(), in_trash(&w)), (false, (3, 3)));

    // What is listed there is no target: a trashed folder takes nothing, the Trash does, and a drop on it trashes.
    let theirs = home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("x.txt"), "x").unwrap();
    fs::write(home.join("b.txt"), "b").unwrap();
    let folder = item(&mut w, "sub").center();
    hears(&mut w, Heard::Over { pos: folder, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![home.join("b.txt")]));
    assert_eq!((w.app.target_at(folder), held(&mut w)), (Some(Target::Trash), (Some("Moving “b.txt” to Trash".into()), Some(Told::Accept(Some(DndAction::Move))))));
    let_go(&mut w, 2, folder, &[home.join("b.txt")], false, (false, false), all());
    assert_eq!((home.join("b.txt").exists(), in_trash(&w), said(&w)), (false, (4, 4), "Moved “b.txt” to Trash"));

    // Into a trashed folder that is looked into nothing is put; out of it things are only copied.
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Enter);
    assert_eq!(w.app.tabs.pane().place(), &Place::Folder(files.join("sub")));
    let empty = space(&w, 0);
    hears(&mut w, Heard::Over { pos: empty, own: false, files: true, actions: all() });
    hears(&mut w, Heard::Files(vec![theirs.join("x.txt")]));
    assert_eq!(held(&mut w), (Some("What is in the Trash can't be changed: restore it first".into()), Some(Told::Accept(None))));
    hears(&mut w, Heard::Left);
    w.app.run(Cmd::Drag(vec![files.join("sub/deep")], false));
    assert_eq!(told(&mut w), [Told::Start(vec![files.join("sub/deep")], true, false)]);
    // Nor is it a bookmark; and what another window drags out of its Trash is not moved here, where nobody knows
    // where it was.
    over(&mut w, empty, true, DndAction::Copy);
    let bookmarks = w.find("Bookmarks").unwrap().center();
    over(&mut w, bookmarks, true, DndAction::Copy);
    assert_eq!(held(&mut w), (Some("What is in the Trash can't be a bookmark".into()), Some(Told::Accept(None))));
    hears(&mut w, Heard::Ended);
    hears(&mut w, Heard::Left);
    hears(&mut w, Heard::Over { pos: place, own: false, files: true, actions: DndAction::Move });
    hears(&mut w, Heard::Files(vec![files.join("a.txt")]));
    assert_eq!(held(&mut w), (Some("What is in the Trash is moved by Restore, or by a drag in the window that shows it".into()), Some(Told::Accept(None))));
    // Nor onto this window's Trash, where it would be said to be moved and then could not be.
    let trash = w.labels_named("Trash").last().unwrap().center();
    hears(&mut w, Heard::Over { pos: trash, own: false, files: true, actions: DndAction::Move });
    assert_eq!((w.app.target_at(trash), w.app.drags.says.as_deref()), (Some(Target::Trash), Some("What is in the Trash is moved by Restore, or by a drag in the window that shows it")));
    assert!(files.join("a.txt").exists() && !home.join("a.txt").exists());
}

#[test]
fn a_press_that_begins_a_drag_gives_the_name_being_typed_first() {
    let mut w = window("drag-name");
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("z");
    assert_eq!(super::ops::typed(&w), Some("z.txt"));
    // The press is one outside the field, as any: the name is given at once, and what is dragged is what was pressed.
    let b = item(&mut w, "b.txt").center();
    w.button(b, PointerButton::Primary, true, NONE);
    assert!(w.app.running() > 0 || w.home.join("z.txt").exists(), "given by the press, before anything is dragged");
    w.draw(vec![Event::PointerMoved(b + vec2(12.0, 0.0))], NONE);
    assert_eq!(told(&mut w), [Told::Start(vec![w.home.join("b.txt")], false, false)]);
    hears(&mut w, Heard::Ended);
    ends(&mut w);
    assert!(w.home.join("z.txt").is_file() && !w.home.join("a.txt").exists());
}

#[test]
fn under_every_sheet_nothing_is_dragged_or_dropped_and_a_sheet_closes_the_drop_s_menu() {
    use super::devices::{plug, volume};
    type Opens = fn(&mut Window);
    let opens: [(&str, Opens); 6] = [
        ("rename several", |w| {
            select(w, &["a.txt", "b.txt"]);
            w.run(Cmd::Rename);
        }),
        ("pattern", |w| w.run(Cmd::SelectMatching)),
        ("properties", |w| w.run(Cmd::Properties)),
        ("compress", |w| {
            select(w, &["a.txt"]);
            w.run(Cmd::Compress);
        }),
        ("settings", |w| w.run(Cmd::Settings)),
        ("unlock", |w| {
            plug(w, vec![crate::volumes::Volume { locked: true, ..volume("secret", None) }], &[]);
            w.click("secret", PointerButton::Primary, NONE);
        }),
    ];
    for (which, open) in opens {
        let mut w = window(&format!("drag-sheet-{}", which.replace(' ', "-")));
        let (sub, home) = (item(&mut w, "sub").center(), w.home.clone());
        over(&mut w, sub, false, all());
        assert_eq!(told(&mut w).pop(), Some(Told::Accept(Some(DndAction::Copy))), "{which}");
        open(&mut w);
        w.draw(Vec::new(), NONE);
        assert!(w.app.sheet.is_some(), "{which}");
        // What is held over it is refused, a drop on it does nothing, and nothing is dragged out from under it.
        assert_eq!((w.app.target_at(sub), told(&mut w)), (None, vec![Told::Accept(None)]), "{which}");
        hears(&mut w, Heard::LetGo { id: DropId(1), pos: sub, own: false, agreed: DndAction::Copy });
        hears(&mut w, dropped(1, sub, &["/elsewhere/x".into()], Some((false, false)), all()));
        assert_eq!((told(&mut w), w.app.running()), (vec![Told::Finish(DropId(1), None)], 0), "{which}");
        w.app.run(Cmd::Drag(vec![home.join("a.txt")], false));
        assert_eq!(told(&mut w), [], "{which}");
    }

    // The menu that asks what a drop is to be is a menu: a sheet that comes closes it, and the drop is given up.
    let (mut w, theirs) = unseen("drag-menu-sheet", all());
    let empty = space(&w, 0);
    told(&mut w);
    hears(&mut w, Heard::LetGo { id: DropId(7), pos: empty, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(7, empty, &[theirs.join("x.txt")], None, all()));
    assert!(w.menu_open() && told(&mut w).is_empty());
    w.run(Cmd::Settings);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.menu_open(), w.app.sheet.is_some(), told(&mut w)), (false, true, vec![Told::Finish(DropId(7), None)]));
    assert!(theirs.join("x.txt").exists() && !w.home.join("x.txt").exists());
    // Nobody said Cancel, so it is said that the drop came to nothing: also when it is a job's question that comes.
    assert_eq!(said(&w), "Nothing was dropped: something else came up first");
    let (mut w, theirs) = unseen("drag-menu-question", all());
    fs::write(w.home.join("sub/a.txt"), "in the way").unwrap();
    let empty = space(&w, 0);
    told(&mut w);
    hears(&mut w, Heard::LetGo { id: DropId(8), pos: empty, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(8, empty, &[theirs.join("x.txt")], None, all()));
    assert!(w.menu_open());
    w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    asks(&mut w);
    assert!(matches!(&w.app.sheet, Some(sheets::Sheet::Asked(_))) && !w.menu_open());
    assert_eq!((told(&mut w), said(&w)), (vec![Told::Finish(DropId(8), None)], "Nothing was dropped: something else came up first"));
    assert!(theirs.join("x.txt").exists() && !w.home.join("x.txt").exists());
    // Cancelled by the person, nothing is said.
    let (mut w, theirs) = unseen("drag-menu-cancel", all());
    let empty = space(&w, 0);
    hears(&mut w, Heard::LetGo { id: DropId(9), pos: empty, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(9, empty, &[theirs.join("x.txt")], None, all()));
    w.press(NONE, Key::Escape);
    assert_eq!((w.menu_open(), said(&w)), (false, ""));
}

#[test]
fn what_another_launch_asks_for_waits_until_a_drag_has_ended() {
    use super::session::{asker, tabs};
    let mut w = window("drag-asked");
    let to = asker(&mut w);
    let (home, sub) = (w.home.clone(), item(&mut w, "sub").center());
    let waits = |w: &mut Window| {
        until(w, "it is looked at", |app| !app.session.found.is_empty());
        for _ in 0..3 {
            w.draw(Vec::new(), NONE);
        }
        assert_eq!(w.tabs(), "[Home]");
        // And the window is not drawn again and again for it.
        assert!(!super::session::drawn_again(w), "{:?}", w.app.ctx.repaint_causes());
    };
    // Our own drag, in flight somewhere.
    w.app.run(Cmd::Drag(vec![home.join("a.txt")], false));
    to.send(Request::Open(vec![home.join("sub/deep")])).unwrap();
    waits(&mut w);
    hears(&mut w, Heard::Ended);
    tabs(&mut w, "Home [deep]");
    // Another program's, held over the window, and let go: until it is known what was dropped.
    w.run(Cmd::CloseTab);
    assert_eq!(w.tabs(), "[Home]");
    over(&mut w, sub, false, all());
    to.send(Request::Open(vec![home.join("sub/deep")])).unwrap();
    waits(&mut w);
    hears(&mut w, Heard::LetGo { id: DropId(1), pos: sub, own: false, agreed: DndAction::Copy });
    waits(&mut w);
    // It lands in the folder it was held over, and only then is the other one shown.
    fs::write(home.join("b.txt"), "b").unwrap();
    hears(&mut w, dropped(1, sub, &[home.join("b.txt")], Some((false, false)), all()));
    tabs(&mut w, "Home [deep]");
    ends(&mut w);
    assert!(home.join("sub/b.txt").exists());
}

#[test]
fn a_sheet_that_comes_after_a_drag_was_let_go_keeps_its_drop_out() {
    // The drop's files and keys, and the worker's word on the folder, come a moment after it is let go: a sheet can
    // open in that moment. `known`: the worker has said what the drop meets before it is let go.
    for (case, known) in [("folder", true), ("worker", false), ("trash", true), ("menu", true)] {
        let mut w = window(&format!("drag-late-sheet-{case}"));
        let home = w.home.clone();
        let theirs = home.parent().unwrap().join("theirs");
        fs::create_dir(&theirs).unwrap();
        fs::write(theirs.join("x.txt"), "x").unwrap();
        w.app.settings.confirm_trash = true;
        if case == "menu" {
            w.draw(vec![Event::WindowFocused(false)], NONE); // no key will be seen: it would ask in its menu
        }
        let at = if case == "trash" { w.find("Trash").unwrap().center() } else { item(&mut w, "sub").center() };
        hears(&mut w, Heard::Over { pos: at, own: false, files: true, actions: all() });
        hears(&mut w, Heard::Files(vec![if known { theirs.join("x.txt") } else { "/elsewhere/x".into() }]));
        assert!(w.app.drags.says.is_some(), "{case}");
        hears(&mut w, Heard::LetGo { id: DropId(1), pos: at, own: false, agreed: DndAction::Ask });
        // The sheet for renaming several, with something typed in it.
        select(&mut w, &["a.txt", "b.txt"]);
        w.run(Cmd::Rename);
        asks(&mut w);
        w.type_text("zz");
        told(&mut w);
        hears(&mut w, dropped(1, at, &[theirs.join("x.txt")], (case != "menu").then_some((false, false)), all()));
        // Nothing is done under it, it is still the one that was open, and no menu lies over it.
        assert_eq!((told(&mut w), w.app.running(), w.menu_open()), (vec![Told::Finish(DropId(1), None)], 0, false), "{case}");
        assert!(matches!(&w.app.sheet, Some(sheets::Sheet::RenameMany(_))) && w.find("zz").is_some(), "{case}: {:?}", w.labels);
        assert!(theirs.join("x.txt").exists() && !home.join("sub/x.txt").exists(), "{case}");
        assert_eq!(said(&w), "Nothing was dropped: something else came up first", "{case}");
    }
}

#[test]
fn what_is_asked_for_waits_for_the_answer_to_a_drop_s_menu() {
    use super::session::{asker, drawn_again, tabs};
    let (mut w, theirs) = unseen("drag-menu-asked", all());
    let to = asker(&mut w);
    let (home, empty) = (w.home.clone(), space(&w, 0));
    hears(&mut w, Heard::LetGo { id: DropId(1), pos: empty, own: false, agreed: DndAction::Ask });
    hears(&mut w, dropped(1, empty, &[theirs.join("x.txt")], None, all()));
    // The menu says where "here" is.
    assert!(w.menu_open() && w.find("Into “Home”").is_some(), "{:?}", w.labels);
    // Another launch asks for a folder: it is not shown under the menu, nor in its place.
    to.send(Request::Open(vec![home.join("sub/deep")])).unwrap();
    until(&mut w, "it is looked at", |app| !app.session.found.is_empty());
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    assert!(w.menu_open() && w.tabs() == "[Home]" && !drawn_again(&mut w), "{} {:?}", w.tabs(), w.app.ctx.repaint_causes());
    // Answered, the drop goes into the folder it was let go over, and then the other one is shown.
    w.click("Move here", PointerButton::Primary, NONE);
    tabs(&mut w, "Home [deep]");
    ends(&mut w);
    assert!(home.join("x.txt").is_file() && !theirs.join("x.txt").exists() && !home.join("sub/deep/x.txt").exists());
}

#[test]
fn nothing_is_put_into_a_trashed_folder_however_it_is_reached() {
    use super::trashed::{trash_folder, trashed};
    const UNCHANGED: &str = "What is in the Trash can't be changed: restore it first";
    let mut w = trashed("drag-into-trash", &["sub"]);
    w.app.drags.dnd = Some(Dnd::standin(&w.app.ctx));
    let (home, trash) = (w.home.clone(), trash_folder(&w));
    let inside = trash.join("files/sub");
    fs::write(home.join("b.txt"), "b").unwrap();
    let within = |folder: &Path| fs::read_dir(folder).unwrap().count();
    let before = [within(&trash), within(&trash.join("files")), within(&inside)];
    // By its path, as it can be typed: the trashed folder, the trash's `files` and the trash itself are the Trash's,
    // and nothing is made or pasted there.
    for folder in [&inside, &trash.join("files"), &trash] {
        w.run(Cmd::Go(Place::Folder(folder.clone())));
        for cmd in [Cmd::NewFolder, Cmd::NewFile(None), Cmd::Paste] {
            w.app.said = None;
            w.run(cmd.clone());
            assert_eq!((said(&w), w.app.jobs.len()), (UNCHANGED, 0), "{cmd:?} in {folder:?}");
        }
    }
    // A bookmark of it, and the other pane that shows it: a drag held there is refused, and a drop does nothing.
    w.run(Cmd::Go(Place::Folder(home.clone())));
    w.app.run(Cmd::EditBookmarks(Edit::Add(inside.clone())));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::Split);
    w.run(Cmd::Go(Place::Folder(inside.clone())));
    w.run(Cmd::OtherPane);
    assert_eq!(w.app.tabs.pane().place(), &Place::Folder(home.clone()));
    let bookmark = w.find("sub").unwrap().center();
    let other = (0..2).map(|pane| space(&w, pane)).find(|at| w.app.panes.iter().position(|pane| pane.contains(*at)) != Some(w.app.tabs.shown().focused)).unwrap();
    for (id, at) in [(1, bookmark), (2, other)] {
        hears(&mut w, Heard::Over { pos: at, own: false, files: true, actions: all() });
        hears(&mut w, Heard::Files(vec![home.join("b.txt")]));
        assert_eq!((w.app.target_at(at).is_some(), w.app.drags.says.as_deref()), (true, Some(UNCHANGED)), "{at:?}");
        told(&mut w);
        hears(&mut w, Heard::LetGo { id: DropId(id), pos: at, own: false, agreed: DndAction::Ask });
        hears(&mut w, dropped(id, at, &[home.join("b.txt")], Some((false, false)), all()));
        assert_eq!((told(&mut w), w.app.running()), (vec![Told::Finish(DropId(id), None)], 0));
    }
    assert_eq!(([within(&trash), within(&trash.join("files")), within(&inside)], home.join("b.txt").exists()), (before, true));
}

#[test]
fn a_drag_of_all_that_a_big_trash_lists_does_not_hold_up_the_window() {
    let mut w = window("drag-many");
    let home = w.home.clone();
    // Twenty thousand things in the Trash, all selected and dragged out.
    let trashed: Vec<Entry> = (0..20_000).map(|n| Entry { origin: Some(home.join(format!("was/{n}"))), ..Entry::bare(home.join(format!("Trash/files/{n}")), Kind::File) }).collect();
    let paths: Vec<PathBuf> = trashed.iter().map(|e| e.path.clone()).collect();
    w.run(Cmd::Go(Place::Trash));
    w.app.tabs.pane_mut().loaded(&Place::Trash, Ok(trashed));
    let begun = Instant::now();
    w.app.run(Cmd::Drag(paths.clone(), true));
    assert_eq!(told(&mut w).len(), 1);
    // Held over a folder for some frames, each of which says what a drop would do.
    let place = w.find("Home").unwrap().center();
    over(&mut w, place, true, DndAction::Move);
    for _ in 0..10 {
        w.draw(Vec::new(), NONE);
    }
    assert_eq!(w.app.drags.says.as_deref(), Some("Restoring 20,000 items to “Home”"));
    // (Each looked for among all that is dragged, as it was, the start alone took 27 s in a test's build.)
    assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
}

#[test]
fn what_another_program_moves_out_of_the_trash_loses_its_record() {
    use super::trashed::{held as in_trash, trash_folder, trashed};
    let mut w = trashed("drag-forget", &["a.txt", "sub/f.txt"]);
    w.app.drags.dnd = Some(Dnd::standin(&w.app.ctx));
    let (files, info) = (trash_folder(&w).join("files"), trash_folder(&w).join("info"));
    // Let go over another program, which says that it moves the file, and does so a moment later: the record goes
    // once the file has, and only that one's.
    w.app.run(Cmd::Drag(vec![files.join("a.txt")], true));
    hears(&mut w, Heard::Ended);
    hears(&mut w, Heard::Finished { paths: vec![files.join("a.txt")], moved: true });
    assert!(w.app.drags.out_is_empty());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(in_trash(&w), (2, 2), "the file is still there, and so is its record");
    fs::rename(files.join("a.txt"), w.home.join("taken.txt")).unwrap();
    until(&mut w, "its record is forgotten", |_| !info.join("a.txt.trashinfo").exists());
    until(&mut w, "the Trash lists the other one alone", |app| app.tabs.pane().entries().len() == 1 && app.trash_count == 1);
    assert_eq!(in_trash(&w), (1, 1));
    // A drag that nobody took, or took as a copy, leaves everything: also if the file goes another way.
    w.app.run(Cmd::Drag(vec![files.join("f.txt")], true));
    hears(&mut w, Heard::Ended);
    fs::rename(files.join("f.txt"), w.home.join("gone.txt")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    w.draw(Vec::new(), NONE);
    assert!(info.join("f.txt.trashinfo").exists());
}

#[test]
fn the_late_end_of_one_drag_out_of_the_trash_leaves_the_next_one_whole() {
    use super::trashed::{held as in_trash, trash_folder, trashed};
    let mut w = trashed("drag-late-end", &["a.txt", "sub/f.txt", "sub"]);
    w.app.drags.dnd = Some(Dnd::standin(&w.app.ctx));
    w.draw(Vec::new(), NONE);
    let (home, files, info) = (w.home.clone(), trash_folder(&w).join("files"), trash_folder(&w).join("info"));
    let place = w.find("Home").unwrap().center();
    // The first goes to another program, which takes its time to finish: the drag is over, its source is not.
    w.app.run(Cmd::Drag(vec![files.join("a.txt")], true));
    hears(&mut w, Heard::Ended);
    // The second begins meanwhile, out of the Trash too.
    w.app.run(Cmd::Drag(vec![files.join("f.txt")], true));
    told(&mut w);
    // Now the first is finished, as a move, and its file is moved away.
    hears(&mut w, Heard::Finished { paths: vec![files.join("a.txt")], moved: true });
    fs::rename(files.join("a.txt"), home.join("taken.txt")).unwrap();
    // The second is let go on a folder here: it is restored there, with what it took out and no other's.
    over(&mut w, place, true, DndAction::Move);
    assert_eq!(w.app.drags.says.as_deref(), Some("Restoring “f.txt” to “Home”"));
    let_go(&mut w, 1, place, &[files.join("f.txt")], true, (false, false), DndAction::Move);
    hears(&mut w, Heard::Ended);
    hears(&mut w, Heard::Finished { paths: vec![files.join("f.txt")], moved: true });
    assert_eq!(told(&mut w).pop(), Some(Told::Finish(DropId(1), Some(DndAction::Move))));
    assert_eq!((home.join("f.txt").is_file(), said(&w)), (true, "Restored “f.txt”"));
    // And the first one's record is forgotten, not the second's looked for in its place: only the folder is left.
    until(&mut w, "the first one's record is forgotten", |_| !info.join("a.txt.trashinfo").exists());
    assert_eq!((in_trash(&w), info.join("sub.trashinfo").exists(), w.app.drags.out_is_empty()), ((1, 1), true, true));

    // A drag that nobody took is done with when its source ends, and one of other things is none of this.
    w.app.run(Cmd::Drag(vec![files.join("sub")], true));
    hears(&mut w, Heard::Ended);
    assert!(!w.app.drags.out_is_empty());
    hears(&mut w, Heard::Finished { paths: vec![home.join("taken.txt")], moved: true });
    assert!(!w.app.drags.out_is_empty());
    hears(&mut w, Heard::Finished { paths: vec![files.join("sub")], moved: false });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((w.app.drags.out_is_empty(), in_trash(&w)), (true, (1, 1)));
}

#[test]
fn two_drops_let_go_one_after_the_other_each_go_where_they_were_let_go() {
    let mut w = window("drag-two-drops");
    let home = w.home.clone();
    let theirs = home.parent().unwrap().join("theirs");
    fs::create_dir(&theirs).unwrap();
    for name in ["x.txt", "y.txt"] {
        fs::write(theirs.join(name), name).unwrap();
    }
    let (sub, other) = (item(&mut w, "sub").center(), item(&mut w, "other").center());
    // The first source is slow to send its files: the next drag is let go, elsewhere, before they are there.
    for (id, at, file) in [(1, sub, "x.txt"), (2, other, "y.txt")] {
        hears(&mut w, Heard::Over { pos: at, own: false, files: true, actions: all() });
        hears(&mut w, Heard::Files(vec![theirs.join(file)]));
        hears(&mut w, Heard::LetGo { id: DropId(id), pos: at, own: false, agreed: DndAction::Ask });
    }
    told(&mut w);
    hears(&mut w, dropped(2, other, &[theirs.join("y.txt")], Some((true, false)), all()));
    hears(&mut w, dropped(1, sub, &[theirs.join("x.txt")], Some((true, false)), all()));
    ends(&mut w);
    let there = |path: &str| home.join(path).exists();
    assert_eq!([there("sub/x.txt"), there("other/y.txt"), there("sub/y.txt"), there("other/x.txt")], [true, true, false, false]);
    assert_eq!(told(&mut w), [Told::Finish(DropId(2), Some(DndAction::Copy)), Told::Finish(DropId(1), Some(DndAction::Copy))]);
    // One that turns out to have no files is over, and nothing waits for it.
    hears(&mut w, Heard::Over { pos: sub, own: false, files: true, actions: all() });
    hears(&mut w, Heard::LetGo { id: DropId(3), pos: sub, own: false, agreed: DndAction::Ask });
    assert!(w.app.drags.busy());
    hears(&mut w, dropped(3, sub, &[], None, all()));
    assert_eq!((w.app.drags.busy(), told(&mut w).iter().filter(|told| matches!(told, Told::Finish(..))).count()), (false, 0));
}

#[test]
fn a_drop_on_a_mount_that_gives_no_answer_is_given_up_and_holds_up_nothing() {
    let mut w = window("drag-silent");
    fs::create_dir(w.home.join("hangs")).unwrap();
    until(&mut w, "it is listed", |app| app.tabs.pane().entries().iter().any(|e| e.name == "hangs"));
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    let (dead, alive) = (item(&mut w, "hangs").center(), item(&mut w, "other").center());
    let a = w.home.join("a.txt");
    let heard = |w: &mut Window, heard: Heard| {
        w.app.drags.dnd.as_mut().unwrap().feed(heard);
        w.draw(Vec::new(), NONE);
    };
    let file = |at| Heard::Over { pos: at, own: false, files: true, actions: all() };
    // Held over the one that is dead, and then over another: what a drop there meets is known.
    heard(&mut w, file(alive));
    heard(&mut w, Heard::Files(vec![a.clone()]));
    until(&mut w, "the other is known", |app| app.drags.says.is_some());
    heard(&mut w, file(dead));
    heard(&mut w, Heard::LetGo { id: DropId(1), pos: dead, own: false, agreed: DndAction::Move });
    heard(&mut w, dropped(1, dead, &[a], Some((false, false)), all()));
    assert!(w.app.drags.busy() && w.app.drags.waiting.len() == 1);
    let asked = super::session::asker(&mut w);
    asked.send(crate::ipc::Request::Open(vec![w.home.join("sub")])).unwrap();
    told(&mut w);
    let since = &mut w.app.drags.waiting[0].0;
    *since = since.checked_sub(Duration::from_secs(5)).unwrap();
    w.draw(Vec::new(), NONE);
    assert_eq!((told(&mut w), said(&w)), (vec![Told::Finish(DropId(1), None)], "Nothing was dropped: “hangs” does not answer"));
    // What another launch asks for is shown, though a path that hangs was asked for before.
    asked.send(crate::ipc::Request::Open(vec![w.home.join("hangs/x")])).unwrap();
    asked.send(crate::ipc::Request::Open(vec![w.home.join("other")])).unwrap();
    super::session::tabs(&mut w, "Home sub [other]");
    assert!(w.home.join("a.txt").exists() && !w.app.drags.busy());
}

#[test]
fn a_drop_that_its_source_would_end_otherwise_takes_nothing_and_says_so() {
    let mut w = window("drop-too-soon");
    let at = item(&mut w, "other").center();
    over(&mut w, at, false, DndAction::Copy | DndAction::Move);
    assert!(w.app.drags.says.is_some());
    told(&mut w);
    // Let go before the compositor had told its source of the last answer.
    hears(&mut w, Heard::TooSoon);
    ends(&mut w);
    assert_eq!((said(&w), w.app.drags.says.clone(), w.app.jobs.len()), ("Nothing was dropped: let go a moment later", None, 0));
    assert!(told(&mut w).iter().all(|told| !matches!(told, Told::Finish(..))), "nothing is finished: the offer was not taken");
    assert_eq!(fs::read_dir(w.home.join("other")).unwrap().count(), 0);
}
