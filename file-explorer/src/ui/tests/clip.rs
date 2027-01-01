//! Cut, Copy, Paste and Copy path, with a clipboard that stands in for the session's.

use super::ops::{asks, ends, select, until};
use super::*;
use crate::clipboard::fake::{FROZEN, IS_FROZEN, TEXTS};
use crate::ui::clip::cut;

/// Until all that was asked of the clipboard is answered, and the window knows what is on it.
pub(super) fn known(w: &mut Window) {
    w.app.ask(Req::Clipboard);
    std::thread::sleep(Duration::from_millis(50));
    w.draw(Vec::new(), NONE);
}

/// Another program puts these on the clipboard, and the window is not told.
fn elsewhere(w: &mut Window, paths: &[PathBuf], cut: bool) {
    w.app.ask(Req::Hold(paths.to_vec(), cut));
    while !matches!(w.app.replies.recv_timeout(Duration::from_secs(5)), Ok(Reply::Clipboard(_))) {}
}

fn faint(w: &Window) -> Vec<PathBuf> {
    cut(&w.app.ctx).iter().cloned().collect()
}

fn text(w: &Window, path: &str) -> String {
    fs::read_to_string(w.home.join(path)).unwrap_or_else(|_| "none".into())
}

#[test]
fn a_copy_is_pasted_where_the_window_is() {
    let mut w = Window::new("copy", &[]);
    fs::write(w.home.join("a.txt"), "a").unwrap();
    // Nothing selected, nothing copied; and nothing to paste is said.
    w.press(CTRL, Key::C);
    w.press(CTRL, Key::V);
    until(&mut w, "it says so", |app| app.said.as_ref().is_some_and(|(said, _)| said == "There are no files on the clipboard"));
    assert!(!w.app.can_paste());

    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::C);
    w.press(CTRL, Key::V);
    until(&mut w, "a copy beside it", |app| app.running() == 0 && app.roots.home.join("a copy.txt").is_file());
    ends(&mut w);
    assert_eq!((w.shown(), w.app.can_paste(), faint(&w)), (at("", &["a copy.txt"]), true, vec![]));
    // Into the one folder selected.
    select(&mut w, &["sub"]);
    w.press(CTRL, Key::V);
    until(&mut w, "it is in sub", |app| app.running() == 0 && app.roots.home.join("sub/a.txt").is_file());
    // But a folder still selected after it was copied is not to go into itself.
    ends(&mut w);
    select(&mut w, &["sub"]);
    w.press(CTRL, Key::C);
    w.press(CTRL, Key::V);
    until(&mut w, "a copy of the folder", |app| app.running() == 0 && app.roots.home.join("sub copy/deep").is_dir());
    ends(&mut w);

    // Held down, the key pastes once, until it is let go.
    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::C);
    let before = w.app.undo.len();
    for _ in 0..5 {
        w.draw(vec![Event::Key { key: Key::V, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }], CTRL);
    }
    known(&mut w);
    ends(&mut w);
    assert_eq!(w.app.undo.len(), before + 1);
    w.draw(vec![Event::Key { key: Key::V, physical_key: None, pressed: false, repeat: false, modifiers: CTRL }], CTRL);
    w.press(CTRL, Key::V);
    until(&mut w, "pasted again", |app| app.running() == 0 && app.undo.len() == before + 2);

    // Where there is no folder nothing is pasted.
    w.run(Cmd::Go(Place::Recent));
    w.press(CTRL, Key::V);
    assert!(!w.app.can_paste());
}

/// Puts a text on the clipboard, as another program does.
pub(super) fn text_elsewhere(w: &mut Window, text: &str) {
    w.app.ask(Req::HoldText(text.into()));
    while !matches!(w.app.replies.recv_timeout(Duration::from_secs(5)), Ok(Reply::Clipboard(_))) {}
}

#[test]
fn a_text_field_has_the_three_keys_for_its_text() {
    let mut w = Window::new("clip-field", &["sub"]);
    w.press(CTRL, Key::D);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    select(&mut w, &["f.txt"]);
    // The path field: Copy and Cut are of what is marked in it, and no file is touched.
    w.press(CTRL, Key::L);
    let path = w.app.location.as_ref().unwrap().text.clone();
    let key = |key| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }, Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: CTRL }];
    w.press(CTRL, Key::A);
    w.draw(key(Key::C), CTRL);
    assert_eq!(w.copied.as_ref(), Some(&path));
    w.draw(key(Key::X), CTRL);
    assert_eq!((w.copied.as_ref(), w.app.location.as_ref().unwrap().text.as_str()), (Some(&path), ""));
    known(&mut w);
    assert!(!w.app.pasteable && cut(&w.app.ctx).is_empty());
    // Paste is there with the frame after the worker's answer.
    text_elsewhere(&mut w, "~/x\r\n");
    w.draw(key(Key::V), CTRL);
    w.wait(|app| app.field_paste.as_ref().is_some_and(|paste| paste.text.is_some()));
    assert_eq!(w.app.location.as_ref().unwrap().text, "");
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.location.as_ref().unwrap().text.trim_end(), "~/x");
    assert!(w.app.field_paste.is_none());

    // The other fields: the filter's, a name's, a bookmark's.
    text_elsewhere(&mut w, "pasted");
    w.press(NONE, Key::Escape);
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::F2);
    w.press(CTRL, Key::V);
    until(&mut w, "in the name", |app| app.tabs.pane().renaming.as_ref().is_some_and(|renaming| renaming.text == "pasted.txt"));
    w.press(NONE, Key::Escape);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    w.press(CTRL, Key::V);
    until(&mut w, "in the field", |app| app.field_paste.is_none());
    w.press(NONE, Key::Enter);
    w.wait(|app| app.sidebar.listed.bookmarks[0].name == "pasted");
    w.press(CTRL, Key::I);
    w.press(CTRL, Key::V);
    until(&mut w, "in the filter", |app| app.tabs.pane().filter() == "pasted");
    assert_eq!((w.app.running(), w.app.undo.len()), (0, 0));
}

#[test]
fn a_frozen_program_s_text_holds_up_nothing_and_is_dropped_once_the_field_is_left() {
    use std::sync::atomic::Ordering;
    let mut w = Window::new("clip-frozen", &["sub"]);
    text_elsewhere(&mut w, FROZEN);
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::F2);
    w.press(CTRL, Key::V);
    // The window goes on: what is typed is drawn, while the worker still waits.
    w.type_text("typed");
    assert_eq!(w.app.tabs.pane().renaming.as_ref().unwrap().text, "typed.txt");
    assert!(w.app.field_paste.as_ref().is_some_and(|paste| paste.text.is_none()));
    // Left, and then another name in the very same field: the text is not for that one.
    w.press(NONE, Key::Escape);
    select(&mut w, &["deep"]);
    w.press(NONE, Key::F2);
    assert!(w.app.field_paste.is_none());
    IS_FROZEN.store(false, Ordering::Relaxed);
    known(&mut w);
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.tabs.pane().renaming.as_ref().unwrap().text, "deep");
    // One that came, but as the focus had just gone, is dropped as well.
    w.press(CTRL, Key::A);
    w.draw(vec![Event::Key { key: Key::V, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }], CTRL);
    w.wait(|app| app.field_paste.as_ref().is_some_and(|paste| paste.text.is_some()));
    w.app.run(Cmd::Filter);
    w.draw(Vec::new(), NONE);
    assert!(w.app.field_paste.is_none() && w.app.tabs.pane().filter().is_empty());
}

#[test]
fn what_is_cut_is_faint_until_it_is_moved() {
    use std::os::unix::ffi::OsStrExt;
    let mut w = Window::new("cut", &[]);
    let odd = std::ffi::OsStr::from_bytes(b"-\xff\n%.txt");
    fs::write(w.home.join(odd), "odd").unwrap();
    fs::write(w.home.join("a.txt"), "a").unwrap();
    until(&mut w, "the odd one is listed", |app| app.tabs.pane().entries().len() == 3);
    w.run(Cmd::SelectAll);
    let i = w.app.tabs.pane().entries().iter().position(|e| e.name == "sub").unwrap();
    w.app.tabs.pane_mut().click(i, crate::pane::Mods { ctrl: true, shift: false });
    w.press(CTRL, Key::X);
    known(&mut w);
    assert_eq!(faint(&w).len(), 2);
    // Pasted where they are, they stay there, and cut.
    w.app.tabs.pane_mut().select_none();
    w.press(CTRL, Key::V);
    known(&mut w);
    ends(&mut w);
    known(&mut w);
    assert_eq!((faint(&w).len(), text(&w, "a.txt").as_str(), w.app.undo.len()), (2, "a", 0));
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.press(CTRL, Key::V);
    until(&mut w, "both are moved", |app| app.running() == 0 && app.undo.len() == 1);
    until(&mut w, "the clipboard is empty", |app| !app.pasteable);
    assert_eq!((text(&w, "sub/a.txt"), fs::read(w.home.join("sub").join(odd)).unwrap(), text(&w, "a.txt")), ("a".into(), b"odd".to_vec(), "none".into()));
    assert_eq!(faint(&w), Vec::<PathBuf>::new());

    // What another program cut is moved and cleared the same; what it put there meanwhile stays.
    let (a, f) = (w.home.join("sub/a.txt"), w.home.join("sub/f.txt"));
    w.run(Cmd::Home);
    fs::write(w.home.join("a.txt"), "there").unwrap();
    elsewhere(&mut w, std::slice::from_ref(&a), true);
    w.press(CTRL, Key::V);
    until(&mut w, "it asks about the name", |app| app.sheet.is_some());
    // The job waits: pasted once more, it is not begun again.
    let held = Ok(Some((vec![a.clone()], true)));
    w.app.pasted(None, Some(w.home.clone()), held, vec![a.clone()]);
    assert_eq!((w.app.running(), w.app.said.as_ref().unwrap().0.as_str()), (1, "These are being moved already"));
    elsewhere(&mut w, std::slice::from_ref(&f), false);
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
    w.click("Replace", PointerButton::Primary, NONE);
    ends(&mut w);
    known(&mut w);
    assert_eq!((text(&w, "a.txt").as_str(), a.exists(), w.app.pasteable), ("a", false, true));
}

#[test]
fn the_window_hears_of_the_clipboard_when_it_gets_the_focus_and_when_a_menu_opens() {
    let mut w = Window::new("clip-focus", &[]);
    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::X);
    known(&mut w);
    let a = w.home.join("a.txt");
    assert_eq!(faint(&w), std::slice::from_ref(&a));
    // Something else is copied elsewhere: known once the window has the focus again.
    let f = w.home.join("sub/f.txt");
    elsewhere(&mut w, std::slice::from_ref(&f), false);
    assert_eq!(faint(&w), std::slice::from_ref(&a));
    w.draw(vec![Event::WindowFocused(false)], NONE);
    w.draw(vec![Event::WindowFocused(true)], NONE);
    until(&mut w, "it is no longer faint", |app| cut(&app.ctx).is_empty());
    assert!(w.app.can_paste());
    // A path as text is no file; the menu asks as it opens.
    select(&mut w, &["a.txt", "sub"]);
    w.press(CTRL_SHIFT, Key::C);
    until(&mut w, "no files any more", |app| !app.pasteable);
    let both = format!("{}\n{}", w.home.join("sub").display(), a.display());
    assert!(TEXTS.lock().unwrap().contains(&both));
    elsewhere(&mut w, &[f], false);
    w.press(Modifiers::SHIFT, Key::F10);
    until(&mut w, "the menu knows", |app| app.pasteable);
}

#[test]
fn a_click_on_a_text_of_the_preview_leaves_copy_to_the_files() {
    let mut w = Window::new("clip-label", &[]);
    w.size.x = 1200.0; // room for the preview
    select(&mut w, &["sub"]);
    w.run(Cmd::TogglePreview);
    let name = w.labels_named("sub").into_iter().map(|at| at.center()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    assert!(name.x > w.app.panes[0].right(), "the preview's");
    w.click_at(name, PointerButton::Primary, NONE);
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown(), at("", &["a.txt"]));
    w.press(CTRL, Key::C);
    known(&mut w);
    assert!(w.app.pasteable);
}

#[test]
fn a_text_does_not_follow_tab_into_the_next_name() {
    let mut w = Window::new("clip-tab", &["sub"]);
    text_elsewhere(&mut w, "pasted");
    select(&mut w, &["deep"]);
    w.press(NONE, Key::F2);
    // Tab before the worker's answer is taken: nothing was typed, so the next name follows at once.
    let key = |key, modifiers| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
    w.draw([key(Key::V, CTRL), key(Key::Tab, NONE)].concat(), NONE);
    assert!(w.app.tabs.pane().renaming.as_ref().is_some_and(|renaming| renaming.path.ends_with("f.txt")));
    std::thread::sleep(Duration::from_millis(50));
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    assert_eq!(w.app.tabs.pane().renaming.as_ref().unwrap().text, "f.txt");
}

#[test]
fn a_move_that_left_things_behind_leaves_them_cut() {
    // A merge given up at the first file in it: the folder is whole where it was.
    let mut w = Window::new("cut-merge", &["sub"]);
    fs::create_dir(w.home.join("deep")).unwrap();
    fs::write(w.home.join("deep/listed"), "there").unwrap();
    select(&mut w, &["deep"]);
    w.press(CTRL, Key::X);
    known(&mut w);
    w.run(Cmd::Home);
    w.press(CTRL, Key::V);
    asks(&mut w);
    w.click("Merge", PointerButton::Primary, NONE);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    known(&mut w);
    let deep = w.home.join("sub/deep");
    assert!(deep.join("listed").is_file());
    assert_eq!((faint(&w), w.app.pasteable), (vec![deep], true));

    // Given up after the first of two: the other is still cut, and can be pasted.
    let mut w = Window::new("cut-part", &[]);
    fs::write(w.home.join("b.txt"), "b").unwrap();
    fs::write(w.home.join("sub/b.txt"), "there").unwrap();
    until(&mut w, "b.txt is listed", |app| app.tabs.pane().entries().len() == 3);
    select(&mut w, &["a.txt", "b.txt"]);
    w.press(CTRL, Key::X);
    known(&mut w);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.press(CTRL, Key::V);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    ends(&mut w);
    known(&mut w);
    assert_eq!((w.home.join("sub/a.txt").is_file(), faint(&w)), (true, vec![w.home.join("b.txt")]));
    w.press(CTRL, Key::V);
    asks(&mut w);
    w.click("Replace", PointerButton::Primary, NONE);
    ends(&mut w);
    known(&mut w);
    assert_eq!((text(&w, "sub/b.txt").as_str(), faint(&w).len(), w.app.pasteable), ("b", 0, false));
}

#[test]
fn what_is_gone_is_not_pasted_and_a_clipboard_that_is_silent_says_so() {
    let mut w = Window::new("clip-gone", &[]);
    let (a, gone) = (w.home.join("sub/f.txt"), w.home.join("gone"));
    let says = |w: &mut Window, what: &str| {
        w.press(CTRL, Key::V);
        until(w, what, |app| app.said.as_ref().is_some_and(|(said, _)| said == what));
        assert_eq!((w.app.running(), w.app.sheet.is_some()), (0, false));
    };
    elsewhere(&mut w, std::slice::from_ref(&gone), true);
    says(&mut w, "There is nothing left to paste: the files are gone");
    elsewhere(&mut w, &[FROZEN.into()], false);
    says(&mut w, "The clipboard doesn't answer");
    // What is left of them is pasted, with no question about the rest; and then nothing of them is on it.
    elsewhere(&mut w, &[gone, a.clone()], true);
    w.press(CTRL, Key::V);
    until(&mut w, "the one is moved", |app| app.running() == 0 && app.roots.home.join("f.txt").is_file());
    until(&mut w, "the clipboard is empty", |app| !app.pasteable);
    assert!(!a.exists() && w.app.sheet.is_none());
}
