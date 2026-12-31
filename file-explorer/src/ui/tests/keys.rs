//! Keys that come together, in one frame: each does what it would have done alone.

use super::ops::{ends, lists, select, typed, until};
use super::*;
use crate::ops::Done;

const SHIFT: Modifiers = Modifiers::SHIFT;

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn text(text: &str) -> Event {
    Event::Text(text.into())
}

/// All of these in one frame, each key let go before the next, and as many frames as the window then asks for.
fn burst(w: &mut Window, events: Vec<Event>) {
    let mut all = Vec::new();
    let mut down = None;
    for event in events {
        if let Event::Key { key, modifiers, .. } = event {
            all.extend(down.replace(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }));
        }
        all.push(event);
    }
    all.extend(down);
    w.draw(all, NONE);
    for _ in 0..50 {
        if !w.app.keys_left() {
            break;
        }
        w.draw(Vec::new(), NONE);
    }
    w.settle();
    w.draw(Vec::new(), NONE);
}

/// Home with `sub/`, `a.txt`, `b.txt` and `c.txt`, and `a.txt` selected.
fn window(tag: &str) -> Window {
    let mut w = Window::new(tag, &[]);
    for name in ["b.txt", "c.txt"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    lists(&mut w, &["sub", "a.txt", "b.txt", "c.txt"]);
    select(&mut w, &["a.txt"]);
    w.draw(Vec::new(), NONE);
    w
}

#[test]
fn a_command_is_about_what_the_arrow_before_it_chose() {
    let mut w = window("burst-delete");
    burst(&mut w, vec![key(Key::ArrowDown, NONE), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.names(), w.home.join("a.txt").exists()), (vec!["sub".into(), "a.txt".into(), "c.txt".into()], true));

    let mut w = window("burst-enter");
    burst(&mut w, vec![key(Key::ArrowUp, NONE), key(Key::Enter, NONE)]);
    assert_eq!(w.shown(), at("sub", &[]));
    let mut w = window("burst-letter");
    burst(&mut w, vec![text("s"), key(Key::Enter, NONE)]);
    assert_eq!(w.shown(), at("sub", &[]));
    // An arrow after a command is about what that left.
    let mut w = window("burst-all");
    burst(&mut w, vec![key(Key::A, CTRL), key(Key::ArrowUp, NONE), key(Key::ArrowDown, SHIFT)]);
    assert_eq!(w.shown(), at("", &["sub", "a.txt"]));
    // Ctrl and an arrow, then Space: what has the focus is selected too, and Quick Look does not open.
    burst(&mut w, vec![key(Key::ArrowDown, CTRL), key(Key::Space, NONE), text(" ")]);
    assert_eq!((w.shown(), w.app.quick.is_some()), (at("", &["sub", "a.txt", "b.txt"]), false));
}

#[test]
fn a_click_and_a_key_in_one_frame_are_done_in_their_order() {
    let mut w = window("burst-click");
    let c = w.labels.iter().find(|(name, _)| name.starts_with("c.txt")).unwrap().1;
    let at = egui::pos2(c.left() + 40.0, c.center().y);
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: NONE };
    w.draw(vec![Event::PointerMoved(at)], NONE);
    burst(&mut w, vec![button(true), button(false), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!(w.names(), ["sub", "a.txt", "b.txt"]);
}

#[test]
fn letters_after_f2_are_the_name_s() {
    let mut w = window("burst-f2");
    burst(&mut w, vec![key(Key::F2, NONE), text("b"), text("c")]);
    assert_eq!((typed(&w), w.shown()), (Some("bc.txt"), at("", &["a.txt"])));
    // The whole of a rename, the next one's by Tab, and an arrow in the list after it.
    burst(&mut w, vec![key(Key::Tab, NONE), text("x"), key(Key::Enter, NONE), key(Key::ArrowUp, NONE)]);
    until(&mut w, "both are renamed", |app| app.running() == 0 && app.roots.home.join("x.txt").exists());
    assert!(w.home.join("bc.txt").exists() && !w.home.join("a.txt").exists());
    until(&mut w, "the arrow is done", |app| app.keys.for_name.is_empty());
    assert_eq!(typed(&w), None);
    // Left as it is, a name is gone from at once: the next key is a command again.
    lists(&mut w, &["sub", "bc.txt", "c.txt", "x.txt"]);
    select(&mut w, &["bc.txt"]);
    burst(&mut w, vec![key(Key::F2, NONE), key(Key::Tab, NONE), text("d"), key(Key::Escape, NONE), key(Key::ArrowDown, NONE), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.names(), typed(&w)), (vec!["sub".into(), "bc.txt".into(), "c.txt".into()], None));
    burst(&mut w, vec![key(Key::F2, NONE), key(Key::Enter, NONE), key(Key::ArrowUp, NONE), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!(w.names().len(), 2);
}

#[test]
fn a_path_typed_at_once_is_all_in_its_field() {
    let mut w = window("burst-path");
    burst(&mut w, vec![text("/"), text("u"), text("s")]);
    assert_eq!(w.app.location.as_ref().map(|path| path.text.as_str()), Some("/us"));
    burst(&mut w, vec![key(Key::Escape, NONE), key(Key::ArrowDown, NONE)]);
    assert_eq!((w.app.location.is_none(), w.shown()), (true, at("", &["b.txt"])));
    // A filter, and Enter leads back to the view: its letters choose nothing there.
    burst(&mut w, vec![key(Key::I, CTRL), text("txt"), key(Key::Enter, NONE), key(Key::ArrowDown, NONE)]);
    assert_eq!((w.app.tabs.pane().filter(), w.shown()), ("txt", at("", &["c.txt"])));
}

#[test]
fn arrows_in_the_columns_are_done_in_their_order() {
    let mut w = window("burst-columns");
    w.press(CTRL, Key::Num3);
    w.app.tabs.pane_mut().click(0, Default::default());
    // Until the column of `sub` is listed, which `settle` does not wait for: keys that come before that choose nothing in it.
    columns(&mut w);
    burst(&mut w, vec![key(Key::ArrowRight, NONE), key(Key::ArrowDown, NONE)]);
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
}

#[test]
fn a_menu_is_gone_through_a_step_a_key() {
    let mut w = window("burst-menu");
    // How far it is to Quick Look, a key at a time.
    w.press(NONE, Key::Menu);
    let row = w.find("Quick Look").unwrap().center();
    let there = |w: &Window| w.app.ctx.memory(|m| m.focused()).and_then(|id| w.app.ctx.read_response(id)).is_some_and(|on| on.rect.contains(row));
    let steps = (1..20).find(|_| {
        w.press(NONE, Key::ArrowDown);
        there(&w)
    });
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::Menu);
    let keys = std::iter::repeat_n(Key::ArrowDown, steps.unwrap()).chain([Key::Enter]).map(|k| key(k, NONE));
    burst(&mut w, keys.collect());
    assert_eq!((w.menu_open(), w.app.quick.is_some()), (false, true));
    // Closed by a key, and the next is the window's.
    burst(&mut w, vec![key(Key::Escape, NONE), key(Key::ArrowDown, NONE)]);
    assert_eq!((w.app.quick.is_some(), w.shown()), (false, at("", &["b.txt"])));
}

/// As `window`, with a new name for `a.txt` given to a job that has not ended yet.
fn slow_rename(tag: &str) -> Window {
    let mut w = window(tag);
    w.press(NONE, Key::F2);
    w.type_text("new");
    w.app.tabs.pane_mut().renaming.as_mut().unwrap().job = Some(u64::MAX);
    w.draw(Vec::new(), NONE);
    w
}

#[test]
fn keys_wait_while_a_job_gives_the_name() {
    let slow = |tag: &str| {
        let mut w = slow_rename(tag);
        for event in [key(Key::Backspace, NONE), key(Key::Delete, NONE), key(Key::Enter, NONE), text("s")] {
            w.draw(vec![event], NONE);
        }
        w.draw(Vec::new(), NONE);
        assert_eq!((w.shown(), w.app.running(), w.app.sheet.is_none()), (at("", &["a.txt"]), 0, true));
        assert!(!w.app.keys_left(), "it does not draw itself again and again");
        w
    };
    // It could not be given: they are for the field, which is there again.
    let mut w = slow_rename("slow-refused");
    for event in [key(Key::Backspace, NONE), text("t")] {
        w.draw(vec![event], NONE);
    }
    w.app.rename_ended(u64::MAX, &Done { refused: Some("no".into()), ..Default::default() });
    w.draw(Vec::new(), NONE);
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.shown()), (Some("net.txt"), at("", &["a.txt"])));
    // It was: they are the view's, as they would have been a moment later.
    let mut w = slow_rename("slow-given");
    w.draw(vec![key(Key::ArrowDown, NONE)], NONE);
    assert_eq!(w.shown(), at("", &["a.txt"]));
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    w.draw(Vec::new(), NONE);
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.shown()), (None, at("", &["b.txt"])));
    // A click means something else, and what was typed before it is not done to that.
    let mut w = slow("slow-click");
    let c = w.labels.iter().find(|(name, _)| name.starts_with("c.txt")).unwrap().1;
    w.click_at(egui::pos2(c.left() + 40.0, c.center().y), PointerButton::Primary, NONE);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!((w.shown(), w.app.running(), w.names().len()), (at("", &["c.txt"]), 0, 4));
    // Enter was let go in that time, and is a new press now.
    w.press(NONE, Key::Delete);
    ends(&mut w);
    assert_eq!(w.names().len(), 3);
}

/// All that a key can have changed.
fn state(w: &mut Window) -> String {
    (0..8).for_each(|_| w.draw(Vec::new(), NONE)); // what is typed to be searched for waits for a moment
    ends(w);
    until(w, "no key waits", |app| !app.keys_left());
    let tabs = w.tabs().replace(&w.home.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned(), "over home");
    let app = &w.app;
    let pane = app.tabs.pane();
    let selected: Vec<String> = pane.selected_paths().iter().map(|path| path.file_name().unwrap().to_string_lossy().replace("together", "alone")).collect();
    let mut files: Vec<String> = fs::read_dir(&w.home).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    files.sort();
    let path = app.location.as_ref().map(|path| path.text.replace(&w.home.display().to_string(), "~"));
    let view = (pane.view, pane.zoom, pane.hidden(), pane.filtering, pane.filter());
    let window = (app.state.sidebar, app.state.preview, app.tabs.shown().focused, app.sidebar.listed.bookmarks.len(), app.undo.len(), app.redo.len());
    let over = (app.sheet.is_some(), app.quick.is_some(), w.menu_open(), app.ctx.text_edit_focused());
    format!("{} {selected:?} {files:?} {path:?} {:?} {view:?} {window:?} {over:?}", tabs, pane.renaming.as_ref().map(|name| &name.text))
}

#[test]
fn every_key_does_together_with_others_what_it_does_alone() {
    let all_mods = [NONE, SHIFT, CTRL, CTRL_SHIFT, Modifiers::ALT];
    let keys = Key::ALL.iter().flat_map(|k| all_mods.map(|mods| (*k, mods)));
    // (Not those that close the window or start another.)
    let table: Vec<(Key, Modifiers)> = keys.filter(|(k, mods)| cmd::for_key(*k, *mods).is_some_and(|cmd| !matches!(cmd, Cmd::Quit | Cmd::CloseTab | Cmd::NewWindow))).collect();
    assert!(table.len() > 50);
    // In the view, and in the field of a name.
    let before = [vec![key(Key::ArrowDown, NONE)], vec![key(Key::F2, NONE), text("q")]];
    let compare = |(k, mods): (Key, Modifiers), n: usize| {
        let mut events = before[n].clone();
        events.push(key(k, mods));
        events.extend((k == Key::Space).then(|| text(" ")));
        // Letters choose nothing in a place that is still to be read.
        let elsewhere = matches!(cmd::for_key(k, mods), Some(Cmd::Up | Cmd::Back | Cmd::Forward | Cmd::Home | Cmd::Open | Cmd::OpenInNewTab | Cmd::NewTab | Cmd::Split));
        events.extend((!elsewhere).then(|| text("s")));
        let mut together = window(&format!("together-{n}-{k:?}-{}", mods.ctrl as u8 + 2 * mods.shift as u8));
        burst(&mut together, events.clone());
        let mut alone = window(&format!("alone-{n}-{k:?}-{}", mods.ctrl as u8 + 2 * mods.shift as u8));
        for event in events {
            burst(&mut alone, vec![event]);
            until(&mut alone, "it is done with", |app| app.running() == 0 && !app.keys_left());
            alone.settle();
        }
        assert_eq!(state(&mut together), state(&mut alone), "{k:?} {mods:?} after {:?}", before[n]);
    };
    // Mostly it waits: so in the view, and in the field of a name, several at once.
    std::thread::scope(|scope| {
        for part in table.chunks(table.len().div_ceil(8)) {
            let compare = &compare;
            scope.spawn(move || part.iter().for_each(|k| [0, 1].into_iter().for_each(|n| compare(*k, n))));
        }
    });
}
