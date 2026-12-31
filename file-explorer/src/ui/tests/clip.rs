//! Cut, Copy, Paste and Copy path, with a clipboard that stands in for the session's.

use super::ops::{ends, select, until};
use super::*;
use crate::clipboard::fake::TEXTS;
use crate::ui::clip::cut;

/// Until all that was asked of the clipboard is answered, and the window knows what is on it.
fn known(w: &mut Window) {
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

    // Held down, the key sends the event again and again: pasted once, until it is let go.
    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::C);
    let before = w.app.undo.len();
    for _ in 0..5 {
        w.draw(vec![Event::Paste("x".into())], CTRL);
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

#[test]
fn a_text_field_keeps_the_three_keys() {
    let mut w = Window::new("clip-field", &[]);
    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::C);
    known(&mut w);
    assert!(w.app.pasteable);
    w.press(CTRL, Key::I);
    w.type_text("a");
    w.press(CTRL, Key::A);
    w.press(CTRL, Key::X);
    assert_eq!(w.app.tabs.pane().filter(), "");
    w.press(CTRL, Key::V);
    assert_eq!(w.app.tabs.pane().filter(), "pasted");
    known(&mut w);
    assert_eq!((faint(&w), w.app.running(), w.app.undo.len()), (vec![], 0, 0));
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
    let held = Some((vec![a.clone()], true));
    w.app.pasted(None, Some(w.home.clone()), held);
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
fn text_marked_in_the_preview_is_what_copy_is_for() {
    let mut w = Window::new("clip-marked", &[]);
    w.size.x = 1200.0; // room for the preview
    select(&mut w, &["a.txt"]);
    w.run(Cmd::TogglePreview);
    let name = w.find("a.txt").expect("the preview's name");
    w.button(name.left_center() + vec2(1.0, 0.0), PointerButton::Primary, true, NONE);
    w.draw(vec![Event::PointerMoved(name.right_center())], NONE);
    w.button(name.right_center(), PointerButton::Primary, false, NONE);
    w.press(CTRL, Key::C);
    known(&mut w);
    assert!(!w.app.pasteable);
    // A click in the view unmarks it, and Copy is the files' again.
    let view = w.app.panes[0].center() + vec2(0.0, 100.0);
    w.click_at(view, PointerButton::Primary, NONE);
    select(&mut w, &["a.txt"]);
    w.press(CTRL, Key::C);
    known(&mut w);
    assert!(w.app.pasteable);
}
