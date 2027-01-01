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

#[test]
fn keys_that_come_as_the_window_is_hidden_are_done_in_their_order() {
    let mut w = window("hidden-keys");
    // As eframe does for a window that is not seen: the hook, no frame, and what it left comes again before what is new.
    let mut input = egui::RawInput { events: vec![Event::ModifiersChanged(NONE), key(Key::ArrowDown, NONE), key(Key::Delete, NONE)], ..Default::default() };
    let ctx = w.app.ctx.clone();
    for _ in 0..3 {
        eframe::App::raw_input_hook(&mut w.app, &ctx, &mut input);
    }
    assert_eq!(input.events.len(), 2);
    burst(&mut w, input.events.split_off(1));
    ends(&mut w);
    assert_eq!(w.names(), ["sub", "a.txt", "c.txt"]);
}

/// Each of these in a frame of its own.
fn typed_slowly(w: &mut Window, events: Vec<Event>) {
    events.into_iter().for_each(|event| w.draw(vec![event], NONE));
}

#[test]
fn keys_for_a_name_that_never_comes_are_no_commands() {
    // It could not be made.
    let mut w = window("no-folder");
    let mode = |w: &Window, mode| fs::set_permissions(&w.home, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(&w, 0o555);
    burst(&mut w, vec![key(Key::N, CTRL_SHIFT), text("s"), key(Key::Enter, NONE)]);
    until(&mut w, "it has failed", |app| app.running() == 0 || app.sheet.is_some());
    mode(&w, 0o755);
    if w.app.sheet.is_some() {
        w.time += 1.0;
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Escape);
    }
    ends(&mut w);
    assert_eq!(w.shown().0, "", "`sub` was not opened");
    assert!(w.app.keys.for_name.is_empty());

    // It was made, and is not listed in time.
    let mut w = window("unlisted-folder");
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), |req, roots| if matches!(req, Req::List(..)) { hangs(Req::Locate("/hangs".into()), roots) } else { worker::answer(req, roots) });
    w.app.run(Cmd::NewFolder);
    until(&mut w, "it is made", |app| app.to_rename.is_some());
    typed_slowly(&mut w, vec![text("a"), key(Key::Delete, NONE)]);
    assert_eq!(w.app.keys.for_name.len(), 2);
    let made = &mut w.app.to_rename.as_mut().unwrap().1;
    *made = made.checked_sub(Duration::from_secs(3)).unwrap();
    for _ in 0..5 {
        w.draw(Vec::new(), NONE);
    }
    assert!(w.app.to_rename.is_none() && w.app.keys.for_name.is_empty());
    assert!(w.home.join("a.txt").exists() && w.app.running() == 0);
}

/// As `window`, where New folder has begun in Home and does not end: a copy that is paused stands in for it.
fn slow_make(tag: &str) -> Window {
    let mut w = window(tag);
    fs::create_dir(w.home.join("sub/many")).unwrap();
    for n in 0..500 {
        fs::write(w.home.join(format!("sub/many/{n}")), "").unwrap();
    }
    w.app.start(crate::ops::Op::Copy(vec![(w.home.join("sub/many"), w.home.join("sub/deep/many"))]));
    let home = w.home.clone();
    let row = w.app.jobs.last_mut().unwrap();
    row.job.set_paused(true);
    (row.rename, row.makes_in) = (true, Some(home));
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.running(), 1);
    w
}

#[test]
fn a_job_that_hangs_does_not_keep_the_keyboard() {
    // The keys wait only where the folder is shown that the thing is made in.
    let mut w = slow_make("hang-elsewhere");
    w.app.tabs.open(Place::Folder(w.home.join("sub")));
    w.app.turned();
    w.settle();
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown(), at("sub", &["deep"]));

    // Escape and Ctrl+Q are never held, and what was typed before them is given up with them.
    let mut w = slow_make("hang-escape");
    typed_slowly(&mut w, vec![text("s"), key(Key::Delete, NONE)]);
    assert_eq!(w.shown(), at("", &["a.txt"]));
    w.draw(vec![key(Key::Escape, NONE)], NONE);
    assert_eq!((w.shown(), w.app.keys.for_name.is_empty()), (at("", &[]), true));
    w.draw(vec![key(Key::Q, CTRL)], CTRL);
    w.draw(Vec::new(), NONE);
    assert!(w.app.sheet.is_some(), "it asks whether to stop the job");

    // Pressed twice it is two presses: the filter goes, and then what is selected.
    let mut w = slow_make("hang-escape-twice");
    w.run(Cmd::Filter);
    w.app.tabs.pane_mut().set_filter("txt");
    w.app.elsewhere(); // the view has the keyboard
    w.draw(Vec::new(), NONE);
    for _ in 0..2 {
        w.press(NONE, Key::Escape);
    }
    assert_eq!((w.app.tabs.pane().filtering, w.shown()), (false, at("", &[])));
    // And a sheet that comes after it hears it.
    w.press(CTRL, Key::Q);
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
    assert!(w.app.sheet.is_some());
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none());
}

const DROPPED: &str = "“Home” does not answer: what was typed is dropped";

/// The job has been waited for so much longer.
fn waited(w: &mut Window, secs: u64) {
    let since = &mut w.app.keys.clock.as_mut().unwrap().since;
    *since = since.checked_sub(Duration::from_secs(secs)).unwrap();
}

/// Nothing was typed for a while.
fn paused(w: &mut Window) {
    let last = w.app.keys.clock.as_mut().unwrap().dropped.as_mut().unwrap();
    *last = last.checked_sub(Duration::from_secs(1)).unwrap();
}

#[test]
fn what_is_typed_on_for_a_name_that_takes_too_long_is_no_command() {
    let slow = |tag: &str| [slow_make(&format!("{tag}-make")), slow_rename(&format!("{tag}-rename"))];
    for mut w in slow("typed-on") {
        typed_slowly(&mut w, vec![text("m"), text("y")]);
        assert_eq!((w.app.keys.for_name.len(), said(&w)), (2, ""));
        waited(&mut w, 10);
        typed_slowly(&mut w, vec![text("s"), text("u"), text("b"), key(Key::Enter, NONE)]);
        w.draw(Vec::new(), NONE);
        assert_eq!((w.shown(), said(&w)), (at("", &["a.txt"]), DROPPED));
        // After a pause they are commands again.
        paused(&mut w);
        typed_slowly(&mut w, vec![key(Key::ArrowDown, NONE)]);
        assert_eq!(w.shown(), at("", &["b.txt"]));
    }
    // Also where nothing was typed before.
    for mut w in slow("typed-late") {
        w.draw(Vec::new(), NONE);
        waited(&mut w, 10);
        w.draw(Vec::new(), NONE);
        assert_eq!(said(&w), "");
        typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
        w.draw(Vec::new(), NONE);
        assert_eq!((w.shown(), said(&w)), (at("", &["a.txt"]), DROPPED));
        assert!(w.home.join("b.txt").exists() && w.home.join("a.txt").exists());
        // Escape gives it up, and what comes after that is a command at once.
        burst(&mut w, vec![key(Key::Escape, NONE), key(Key::Home, NONE)]);
        assert_eq!(w.shown(), at("", &["sub"]));
    }
    // It ends after all: the field is as it would have been, and nothing is said of an answer that did not come.
    let mut w = slow_make("typed-ends");
    typed_slowly(&mut w, vec![text("m")]);
    waited(&mut w, 10);
    typed_slowly(&mut w, vec![text("y")]);
    assert_eq!(said(&w), DROPPED);
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    w.draw(Vec::new(), NONE);
    w.draw(Vec::new(), NONE);
    assert_eq!((typed(&w), said(&w)), (Some("sub"), ""));
    // (What is typed on without a pause is of the run that was cut off: `a_run_of_typing_that_was_cut_off_…`.)
    paused(&mut w);
    w.type_text("new");
    assert_eq!(typed(&w), Some("new"));
}

#[test]
fn the_time_under_a_sheet_and_that_of_a_field_do_not_count() {
    for mut w in [slow_make("sheet-make"), slow_rename("sheet-rename")] {
        typed_slowly(&mut w, vec![text("m")]);
        w.app.confirm(sheets::Confirm { title: "?".into(), detail: "", no: "No", yes: "Yes", enter_is_yes: false, then: sheets::Then::Close });
        w.draw(Vec::new(), NONE);
        // Ten seconds pass under it.
        let clock = w.app.keys.clock.as_mut().unwrap();
        let ago = |at: Instant| at.checked_sub(Duration::from_secs(10)).unwrap();
        (clock.since, clock.over) = (ago(clock.since), clock.over.map(ago));
        assert!(clock.over.is_some());
        w.app.sheet = None;
        for _ in 0..3 {
            w.draw(Vec::new(), NONE);
        }
        typed_slowly(&mut w, vec![key(Key::ArrowDown, NONE)]);
        assert_eq!((w.shown(), said(&w), w.app.keys.for_name.len()), (at("", &["a.txt"]), "", 2));
    }
    // Listed while the sheet was there: its field has what was typed for it.
    let mut w = slow_make("sheet-field");
    typed_slowly(&mut w, vec![text("m")]);
    waited(&mut w, 10);
    w.app.confirm(sheets::Confirm { title: "?".into(), detail: "", no: "No", yes: "Yes", enter_is_yes: false, then: sheets::Then::Close });
    w.draw(Vec::new(), NONE);
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    w.draw(Vec::new(), NONE);
    w.app.sheet = None;
    for _ in 0..4 {
        w.draw(Vec::new(), NONE);
    }
    assert_eq!((typed(&w), said(&w)), (Some("m"), ""));
}

#[test]
fn a_key_before_a_press_in_one_frame_is_not_done_to_what_was_pressed() {
    let mut w = slow_rename("press-batch");
    let c = w.labels.iter().find(|(name, _)| name.starts_with("c.txt")).unwrap().1;
    let at_c = egui::pos2(c.left() + 40.0, c.center().y);
    let button = |pressed| Event::PointerButton { pos: at_c, button: PointerButton::Primary, pressed, modifiers: NONE };
    w.draw(vec![key(Key::Delete, NONE), Event::PointerMoved(at_c), button(true), button(false)], NONE);
    w.draw(Vec::new(), NONE);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    ends(&mut w);
    assert_eq!((w.shown(), w.names().len()), (at("", &["c.txt"]), 4));
}

#[test]
fn a_new_name_listed_under_a_sheet_is_marked_once_that_is_gone() {
    let mut w = window("named-under-sheet");
    w.app.run(Cmd::NewFolder);
    w.app.confirm(sheets::Confirm { title: "?".into(), detail: "", no: "No", yes: "Yes", enter_is_yes: false, then: sheets::Then::Close });
    until(&mut w, "it is listed", |app| app.running() == 0 && app.tabs.pane().renaming.is_some());
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    w.time += 1.0;
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none());
    burst(&mut w, vec![text("m"), text("y"), key(Key::Enter, NONE)]);
    until(&mut w, "it has its name", |app| app.running() == 0 && app.roots.home.join("my").is_dir());
    assert!(!w.home.join("New folder").exists());
}

/// As `slow_rename`, where Tab asked for the name of `next` after it: the job of the first name has not ended.
fn slow_tab(tag: &str, next: &str) -> Window {
    let mut w = window(tag);
    w.press(NONE, Key::F2);
    w.type_text("new");
    let next = w.home.join(next);
    let name = w.app.tabs.pane_mut().renaming.as_mut().unwrap();
    (name.job, name.then) = (Some(u64::MAX), Some(next));
    w.draw(Vec::new(), NONE);
    w
}

const FOR_B: &str = "What was typed for the name of “b.txt” is dropped";

#[test]
fn keys_for_the_next_name_are_no_commands_where_the_pane_has_gone_meanwhile() {
    let mut w = window("next-elsewhere");
    fs::write(w.home.join("sub/g.txt"), "").unwrap();
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    lists(&mut w, &["deep", "f.txt", "g.txt"]);
    select(&mut w, &["f.txt"]);
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::F2);
    w.type_text("new");
    let next = w.home.join("sub/g.txt");
    let name = w.app.tabs.pane_mut().renaming.as_mut().unwrap();
    (name.job, name.then) = (Some(u64::MAX), Some(next));
    w.draw(Vec::new(), NONE);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    // The folder goes, and the pane to Home, where `b` would choose `b.txt`.
    fs::remove_dir_all(w.home.join("sub")).unwrap();
    until(&mut w, "it shows Home", |app| app.tabs.pane().place().folder() == Some(&app.roots.home) && !app.tabs.pane().loading());
    burst(&mut w, Vec::new());
    ends(&mut w);
    assert!(w.home.join("b.txt").exists(), "`b.txt` was not trashed");
    assert_eq!(w.shown(), at("", &[]));
    assert!(said(&w).ends_with("What was typed for the name of “g.txt” is dropped"), "{}", said(&w));
}

#[test]
fn keys_for_a_next_name_that_is_gone_are_no_commands() {
    let mut w = slow_tab("next-gone", "b.txt");
    typed_slowly(&mut w, vec![text("c"), key(Key::Delete, NONE)]);
    fs::remove_file(w.home.join("b.txt")).unwrap();
    until(&mut w, "it is listed no more", |app| app.tabs.pane().entries().len() == 3);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    ends(&mut w);
    assert!(w.home.join("c.txt").exists(), "`c.txt` was not trashed");
    assert_eq!((typed(&w), said(&w)), (None, FOR_B));
}

#[test]
fn a_refused_name_does_not_get_what_was_typed_for_the_next() {
    let mut w = slow_tab("next-refused", "b.txt");
    typed_slowly(&mut w, vec![text("z"), text("z"), key(Key::Enter, NONE)]);
    w.app.rename_ended(u64::MAX, &Done { refused: Some("no".into()), ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.app.running(), said(&w)), (Some("new.txt"), 0, FOR_B));
    // Nor the rest of it, typed before the user can have seen that.
    typed_slowly(&mut w, vec![text("z"), key(Key::Enter, NONE)]);
    w.draw(Vec::new(), NONE);
    assert_eq!((typed(&w), w.app.running()), (Some("new.txt"), 0));
    // After a pause the field, which has the keyboard, has what is typed.
    paused(&mut w);
    w.type_text("q");
    assert_eq!(typed(&w), Some("newq.txt"));

    // For real, in a folder that cannot be written to.
    let mut w = window("next-read-only");
    let mode = |w: &Window, mode| fs::set_permissions(&w.home, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(&w, 0o555);
    burst(&mut w, vec![key(Key::F2, NONE), text("new"), key(Key::Tab, NONE), text("zzz"), key(Key::Enter, NONE)]);
    until(&mut w, "it has failed", |app| app.running() == 0 || app.sheet.is_some());
    mode(&w, 0o755);
    if w.app.sheet.is_some() {
        w.time += 1.0;
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Escape);
    }
    ends(&mut w);
    burst(&mut w, Vec::new());
    ends(&mut w);
    assert_eq!(w.names(), ["sub", "a.txt", "b.txt", "c.txt"]);
    assert_eq!(typed(&w), Some("new.txt"));
}

#[test]
fn a_job_that_hangs_is_waited_for_once_whatever_comes_over_the_window() {
    for mut w in [slow_make("once-make"), slow_rename("once-rename")] {
        typed_slowly(&mut w, vec![text("m")]);
        waited(&mut w, 10);
        w.draw(Vec::new(), NONE);
        assert_eq!(said(&w), DROPPED);
        // A sheet comes and goes. The job still hangs, which is still said; and it is not waited for another five seconds.
        w.app.confirm(sheets::Confirm { title: "?".into(), detail: "", no: "No", yes: "Yes", enter_is_yes: false, then: sheets::Then::Close });
        w.draw(Vec::new(), NONE);
        w.app.sheet = None;
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        typed_slowly(&mut w, vec![key(Key::ArrowDown, NONE)]);
        assert_eq!((w.shown(), said(&w), w.app.keys.for_name.len()), (at("", &["a.txt"]), DROPPED, 0));
        paused(&mut w);
        typed_slowly(&mut w, vec![key(Key::ArrowDown, NONE)]);
        assert_eq!((w.shown(), w.app.keys.for_name.len()), (at("", &["b.txt"]), 0));
    }
}

/// A frame with these events; the answer is what of them, or of those before, the window was given for it.
fn given(w: &mut Window, events: Vec<Event>) -> Vec<Event> {
    w.time += 0.05;
    let screen = Rect::from_min_size(egui::Pos2::ZERO, w.size);
    let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(w.time), focused: true, events, ..Default::default() };
    let (ctx, app) = (w.app.ctx.clone(), &mut w.app);
    eframe::App::raw_input_hook(app, &ctx, &mut input);
    let given = input.events.clone();
    ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
    given
}

// The first of the module's invariants, and the fifth: nothing is swallowed where every wait ends with its field.
#[test]
fn each_key_comes_to_a_frame_once_and_in_its_order_whatever_it_waited_for() {
    // F2, a name, Tab, the next one's name, Enter, and keys of the view: two jobs and three fields are waited for.
    let keys = vec![key(Key::F2, NONE), text("0"), text("1"), key(Key::Tab, NONE), text("2"), key(Key::Backspace, NONE), text("3"), key(Key::Enter, NONE), key(Key::ArrowDown, NONE), key(Key::ArrowUp, NONE)];
    let pressed = |events: Vec<Event>| events.into_iter().filter(|event| matches!(event, Event::Key { pressed: true, .. } | Event::Text(_)));
    let run = |tag: &str, frames: Vec<Vec<Event>>| {
        let mut w = window(tag);
        let mut got: Vec<Event> = frames.into_iter().flat_map(|frame| pressed(given(&mut w, frame)).collect::<Vec<_>>()).collect();
        for _ in 0..2000 {
            if w.app.running() == 0 && !w.app.keys_left() && w.app.keys.for_name.is_empty() && w.home.join("3.txt").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
            got.extend(pressed(given(&mut w, Vec::new())));
        }
        assert_eq!(got, keys, "{tag}");
        assert!(w.home.join("01.txt").exists() && w.home.join("3.txt").exists(), "{tag}");
    };
    run("once-together", vec![keys.clone()]);
    run("once-apart", keys.iter().map(|key| vec![key.clone()]).collect());
}

// The second: a key that waited is the field's, and no command too.
#[test]
fn a_key_that_waited_for_a_name_is_its_field_s_and_no_command() {
    let mut w = slow_tab("field-not-command", "b.txt");
    typed_slowly(&mut w, vec![key(Key::Delete, NONE), text("x")]);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    ends(&mut w);
    // Delete took what was marked of the name, and no file.
    assert_eq!((typed(&w), w.names().len(), w.app.running()), (Some("x.txt"), 4, 0));
}

// The third: what is held is bounded in number and in time.
#[test]
fn what_waits_for_a_name_is_bounded() {
    let mut w = slow_tab("too-many", "b.txt");
    // (Many a frame: a key a frame would take the five seconds where the machine is busy.)
    for frame in 1..=5 {
        w.draw(vec![text("x"); 64], NONE);
        assert_eq!(w.app.keys.for_name.len(), if frame <= 4 { frame * 64 } else { 0 });
    }
    assert_eq!((said(&w), typed(&w)), (FOR_B, Some("new.txt")));
    // In time: a job has five seconds (`what_is_typed_on_for_a_name_that_takes_too_long_is_no_command`), and what it
    // made as long again to be there.
    let mut w = slow_make("made-late");
    typed_slowly(&mut w, vec![text("m")]);
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("zz"), Instant::now()));
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.keys.for_name.len(), 1);
    waited(&mut w, 4);
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.keys.for_name.len(), 1);
    waited(&mut w, 1);
    w.app.to_rename = Some((w.home.join("zz"), Instant::now()));
    w.draw(Vec::new(), NONE);
    assert_eq!((w.app.keys.for_name.len(), said(&w)), (0, "What was typed for the name of “zz” is dropped"));
}

// The fifth: a key that was typed into no wait is done, also right after one.
#[test]
fn no_key_is_swallowed_that_was_not_typed_for_a_name() {
    // The field came, and had its keys: the next ones are as ever.
    let mut w = slow_tab("after-field", "b.txt");
    typed_slowly(&mut w, vec![text("x")]);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!(typed(&w), Some("x.txt"));
    burst(&mut w, vec![text("y"), key(Key::Enter, NONE), key(Key::ArrowUp, NONE)]);
    until(&mut w, "it has its name", |app| app.running() == 0 && app.roots.home.join("xy.txt").exists());
    ends(&mut w);
    burst(&mut w, vec![key(Key::Home, NONE)]);
    assert_eq!(w.shown(), at("", &["sub"]));
    // A click ends the wait: the key after it is for what was clicked, at once, though the job still runs.
    let mut w = slow_tab("after-click", "b.txt");
    typed_slowly(&mut w, vec![text("x")]);
    let c = w.labels.iter().find(|(name, _)| name.starts_with("c.txt")).unwrap().1;
    w.click_at(egui::pos2(c.left() + 40.0, c.center().y), PointerButton::Primary, NONE);
    w.press(NONE, Key::ArrowUp);
    assert_eq!((w.shown(), w.app.keys.for_name.len()), (at("", &["b.txt"]), 0));
    // Nor is a key that comes to a window with nothing awaited.
    let mut w = window("no-wait");
    let keys = vec![key(Key::ArrowDown, NONE), text("c"), key(Key::ArrowUp, NONE), key(Key::F2, NONE), text("n"), key(Key::Escape, NONE), key(Key::Delete, NONE)];
    let mut got = given(&mut w, keys.clone());
    for _ in 0..50 {
        got.extend(given(&mut w, Vec::new()));
    }
    got.retain(|event| matches!(event, Event::Key { pressed: true, .. } | Event::Text(_)));
    assert_eq!(got, keys);
}

#[test]
fn what_waits_is_dropped_when_the_window_loses_the_keyboard() {
    // The key is let go where this window does not hear of it: handed on later, egui would take it for held down.
    let mut w = slow_tab("focus-lost", "b.txt");
    typed_slowly(&mut w, vec![key(Key::ArrowDown, NONE), Event::WindowFocused(false), Event::WindowFocused(true)]);
    assert_eq!((w.app.keys.for_name.len(), said(&w)), (0, FOR_B));
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.app.ctx.input(|i| i.keys_down.is_empty())), (Some("b.txt"), true));
}

#[test]
fn a_click_is_made_with_the_keys_held_then_and_two_in_one_frame_are_two() {
    let mut w = window("burst-clicks");
    let at = |w: &Window, name: &str| {
        let row = w.labels.iter().find(|(label, _)| label.starts_with(name)).unwrap().1;
        egui::pos2(row.left() + 40.0, row.center().y)
    };
    let (b, c) = (at(&w, "b.txt"), at(&w, "c.txt"));
    let click = |at, modifiers| [true, false].map(|pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers });
    // Ctrl down, a click, Ctrl up, all before a frame: `c.txt` beside what was selected.
    w.draw(vec![Event::PointerMoved(c)], NONE);
    let [press, release] = click(c, CTRL);
    burst(&mut w, vec![Event::ModifiersChanged(CTRL), press, release, Event::ModifiersChanged(NONE)]);
    assert_eq!(w.shown(), at_home(&["a.txt", "c.txt"]));
    // A click on `b.txt` and one with Ctrl on `sub`: neither is lost.
    w.time += 1.0;
    let sub = at(&w, "sub");
    let ([press_b, release_b], [press_sub, release_sub]) = (click(b, NONE), click(sub, CTRL));
    burst(&mut w, vec![Event::PointerMoved(b), press_b, release_b, Event::ModifiersChanged(CTRL), Event::PointerMoved(sub), press_sub, release_sub, Event::ModifiersChanged(NONE)]);
    assert_eq!(w.shown(), at_home(&["sub", "b.txt"]));
}

fn at_home(selected: &[&str]) -> (String, Vec<String>) {
    at("", selected)
}

#[test]
fn a_click_that_comes_with_the_keyboard_s_going_and_coming_back_gives_no_name() {
    let mut w = window("back-in-one-batch");
    w.press(NONE, Key::F2);
    w.type_text("half");
    let beside = w.app.panes[0].center() + vec2(0.0, 150.0);
    let press = |pressed: bool| Event::PointerButton { pos: beside, button: PointerButton::Primary, pressed, modifiers: NONE };
    // As a window hears it that drew nothing meanwhile: the keyboard gone, back again, and the press that brought it.
    w.draw(vec![Event::WindowFocused(false), Event::WindowFocused(true), Event::PointerMoved(beside), press(true)], NONE);
    w.draw(vec![press(false)], NONE);
    ends(&mut w);
    assert_eq!((typed(&w), w.home.join("a.txt").is_file(), w.app.undo.len()), (Some("half.txt"), true, 0));
}

#[test]
fn what_was_made_does_not_take_the_place_of_a_name_begun_meanwhile() {
    let mut w = window("made-meanwhile");
    w.press(NONE, Key::F2);
    w.type_text("half");
    // A folder made a moment ago is listed now: its name would be typed next.
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    let name = w.app.tabs.pane().renaming.as_ref().unwrap();
    assert_eq!((name.path.clone(), name.text.as_str(), w.app.to_rename.is_none()), (w.home.join("a.txt"), "half.txt", true));
    // With nothing typed in it, a field gives way.
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::F2);
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!(w.app.tabs.pane().renaming.as_ref().map(|name| name.path.clone()), Some(w.home.join("sub")));
}

// ---- The mode: what the re-review of round 2 ran (K-1 to K-6), and chains of keys at random.

#[test]
fn a_name_refused_at_once_does_not_get_what_was_typed_for_the_next() {
    // `b.txt` is taken: no job begins, and the field keeps the keyboard.
    let mut w = window("tab-taken");
    burst(&mut w, vec![key(Key::F2, NONE), text("b"), key(Key::Tab, NONE), text("z"), text("z"), key(Key::Enter, NONE)]);
    ends(&mut w);
    assert_eq!((w.names(), typed(&w), w.app.running()), (vec!["sub".into(), "a.txt".into(), "b.txt".into(), "c.txt".into()], Some("b.txt"), 0));
    assert!(said(&w).ends_with("What was typed for the next name is dropped"), "{}", said(&w));
    // After a pause the field, which is still there, has what is typed.
    paused(&mut w);
    w.draw(Vec::new(), NONE);
    w.type_text("q");
    assert_eq!(typed(&w), Some("bq.txt"));
    // A name that cannot be.
    let mut w = window("tab-no-name");
    burst(&mut w, vec![key(Key::F2, NONE), text("/"), key(Key::Tab, NONE), text("z"), key(Key::Enter, NONE)]);
    ends(&mut w);
    assert_eq!((w.names().len(), typed(&w), w.app.running()), (4, Some("/.txt"), 0));
}

/// The job that waits in the test's hands ends well: the file has its name, and the listing knows.
fn name_given(w: &mut Window) {
    let (id, from, to) = w.app.keys.standin.as_mut().unwrap().1.remove(0);
    fs::rename(&from, &to).unwrap();
    w.app.rename_ended(id, &Done { made: vec![to], ..Default::default() });
    w.run(Cmd::Reload);
    burst(w, Vec::new());
}

#[test]
fn after_tab_on_the_last_item_nothing_is_a_command() {
    for (tag, keys) in [("tab-last-delete", vec![text("a"), key(Key::Delete, NONE)]), ("tab-last-enter", vec![text("s"), key(Key::Enter, NONE)])] {
        let mut w = window(tag);
        w.app.keys.standin = Some((0, Vec::new()));
        select(&mut w, &["c.txt"]);
        w.draw(Vec::new(), NONE);
        burst(&mut w, vec![key(Key::F2, NONE), text("new"), key(Key::Tab, NONE)]);
        typed_slowly(&mut w, keys);
        name_given(&mut w);
        ends(&mut w);
        // The name is given; `a.txt` is not trashed, nor `sub` opened.
        assert_eq!((w.shown().0, w.names()), (String::new(), vec!["sub".to_string(), "a.txt".into(), "b.txt".into(), "new.txt".into()]), "{tag}");
    }
    // Shift and Tab on the first.
    let mut w = window("tab-first");
    w.app.keys.standin = Some((0, Vec::new()));
    select(&mut w, &["sub"]);
    w.draw(Vec::new(), NONE);
    burst(&mut w, vec![key(Key::F2, NONE), text("top"), key(Key::Tab, SHIFT)]);
    typed_slowly(&mut w, vec![text("a"), key(Key::Delete, NONE)]);
    name_given(&mut w);
    ends(&mut w);
    assert_eq!((w.shown().0, w.names()), (String::new(), vec!["top".to_string(), "a.txt".into(), "b.txt".into(), "c.txt".into()]));
}

#[test]
fn who_typed_nothing_for_a_name_loses_no_key() {
    // New folder where none can be made, and nothing typed for its name: the arrows are the view's, each of them.
    let mut w = window("nothing-typed");
    let mode = |w: &Window, mode| fs::set_permissions(&w.home, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(&w, 0o555);
    w.app.run(Cmd::NewFolder);
    until(&mut w, "it has failed", |app| app.running() == 0 || app.sheet.is_some());
    mode(&w, 0o755);
    if w.app.sheet.is_some() {
        w.time += 1.0;
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Escape);
    }
    ends(&mut w);
    assert_eq!(w.shown(), at("", &["a.txt"]));
    for name in ["b.txt", "c.txt"] {
        w.press(NONE, Key::ArrowDown);
        assert_eq!((w.shown(), said(&w).contains("dropped")), (at("", &[name]), false));
    }
}

#[test]
fn a_run_of_typing_that_was_cut_off_is_not_taken_up_again() {
    // `x` and Tab, for `b.txt` and then `c.txt`, are dropped as too late; then `b.txt`'s field comes after all.
    let mut w = slow_tab("run-cut", "b.txt");
    typed_slowly(&mut w, vec![text("x"), key(Key::Tab, NONE)]);
    waited(&mut w, 10);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.app.keys.for_name.len(), said(&w)), (0, DROPPED));
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!(typed(&w), Some("b.txt"));
    // What was meant for `c.txt` does not name `b.txt`.
    typed_slowly(&mut w, vec![text("y"), key(Key::Enter, NONE)]);
    ends(&mut w);
    assert_eq!((typed(&w), w.app.running(), w.names().len()), (Some("b.txt"), 0, 4));
    // After a pause the field has what is typed.
    paused(&mut w);
    w.draw(Vec::new(), NONE);
    w.type_text("y");
    assert_eq!(typed(&w), Some("y.txt"));
}

#[test]
fn escape_takes_back_what_tab_asked_for() {
    let mut w = slow_tab("escape-then", "b.txt");
    w.press(NONE, Key::Escape);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!(typed(&w), None, "no field opens for `b.txt`");
}

#[test]
fn keys_for_a_folder_that_is_filled_first_are_its_name_s() {
    let mut w = window("filled-first");
    w.app.run(Cmd::NewFolderWithSelection);
    burst(&mut w, vec![text("x"), key(Key::Delete, NONE)]);
    until(&mut w, "it is made and filled", |app| app.running() == 0 && app.roots.home.join("New folder/a.txt").exists());
    ends(&mut w);
    burst(&mut w, Vec::new());
    assert_eq!((super::trashed::held(&w), w.home.join("New folder").is_dir()), ((0, 0), true), "the new folder is not trashed");
    assert_eq!(typed(&w), Some("x"));
}

#[test]
fn keys_after_a_name_s_item_was_removed_are_no_commands() {
    let mut w = window("field-item-gone");
    w.press(NONE, Key::F2);
    w.type_text("n");
    fs::remove_file(w.home.join("a.txt")).unwrap();
    until(&mut w, "it is listed no more", |app| app.tabs.pane().entries().len() == 3);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert!(w.home.join("b.txt").exists(), "`b.txt` was not trashed");
    assert_eq!(super::trashed::held(&w), (0, 0));
    assert!(said(&w).ends_with("What was typed for the name of “a.txt” is dropped"), "{}", said(&w));
}

#[test]
fn naming_begins_with_a_click_into_a_name_and_with_a_bookmark_s_field() {
    // A name that rests, since the user went to the path field: a click into it, and the keys are its own again.
    let mut w = window("entry-click");
    w.app.keys.standin = Some((0, Vec::new()));
    w.press(NONE, Key::F2);
    w.type_text("half");
    let field = w.app.ctx.read_response(rename::id(w.app.tabs.pane().id())).unwrap().rect;
    w.press(CTRL, Key::L);
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::ArrowDown);
    assert_eq!((typed(&w), w.shown()), (Some("half.txt"), at("", &["b.txt"])), "the keys are the view's while it rests");
    w.click_at(field.left_center() + vec2(60.0, 0.0), PointerButton::Primary, NONE);
    w.press(NONE, Key::End);
    // Tab from it, with the last item next: then nothing more, and what follows is nobody's.
    select(&mut w, &["a.txt"]);
    burst(&mut w, vec![text("!"), key(Key::Tab, NONE)]);
    assert_eq!(w.app.tabs.pane().renaming.as_ref().map(|name| (name.text.as_str(), name.job.is_some())), Some(("half.txt!", true)));
    typed_slowly(&mut w, vec![text("x"), key(Key::Tab, NONE), key(Key::Delete, NONE)]);
    assert_eq!(w.app.keys.for_name.len(), 3, "they wait for `b.txt`'s field");
    name_given(&mut w);
    name_given(&mut w);
    ends(&mut w);
    assert_eq!((typed(&w), w.names().len(), super::trashed::held(&w)), (Some(".txt"), 4, (0, 0)), "`x`, Tab and Delete were `b.txt`'s and then `c.txt`'s");

    // A bookmark's field: Tab gives its name, and there is no next one.
    let mut w = window("entry-bookmark");
    w.app.ask(Req::Bookmarks(worker::Edit::Add(w.home.join("sub"))));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    burst(&mut w, vec![text("mine"), key(Key::Tab, NONE), key(Key::Delete, NONE)]);
    w.wait(|app| app.sidebar.listed.bookmarks[0].name == "mine");
    ends(&mut w);
    assert_eq!((w.names().len(), super::trashed::held(&w)), (4, (0, 0)), "Delete after Tab trashed nothing");
    paused(&mut w);
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown(), at("", &["b.txt"]));
}

/// Chains of keys at random, with the jobs that give names ended, refused or left hanging and files removed at random
/// points. Whatever the chain: nothing is trashed, nothing is opened, and no item gets a name that was not typed for it.
mod chains {
    use super::*;
    use crate::ui::open::Desktop;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    struct Rng(u64);

    impl Rng {
        fn next(&mut self, below: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % below as u64) as usize
        }
    }

    /// What the chain's keys are for, as the rule has it, by the item's text: names change.
    struct Model {
        naming: bool,
        /// The text of the item whose name the keys are for; `NEW`: the folder being made.
        target: Option<String>,
        /// The digit that is typed now: another after each Tab and each F2, so a name says for whom it was typed.
        digit: u8,
        meant: HashMap<u8, Option<String>>,
        /// Whether the order of the items says who is next: not after Shift and Tab, which goes back to what was renamed.
        strict: bool,
        typed: bool,
    }

    const NEW: &str = "a folder";

    fn text_of(path: &Path) -> String {
        if path.is_dir() { if path.join("deep").exists() { "sub".into() } else { NEW.into() } } else { fs::read_to_string(path).unwrap_or_default() }
    }

    /// The item before or after the model's in the listing, as it is now.
    fn beside(w: &Window, target: &Option<String>, by: isize) -> Option<String> {
        let entries = w.app.tabs.pane().entries();
        let target = target.as_ref()?;
        match entries.iter().position(|e| text_of(&e.path) == *target) {
            Some(at) => at.checked_add_signed(by).and_then(|next| entries.get(next)).map(|e| text_of(&e.path)),
            // The folder that is being made will be the first.
            None if target == NEW && by > 0 => entries.first().map(|e| text_of(&e.path)),
            None => None,
        }
    }

    fn step(w: &mut Window, events: Vec<Event>) {
        burst(w, events);
    }

    fn chain(seed: u64) -> Result<(), String> {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut w = Window::new(&format!("chain-{seed}"), &[]);
        for name in ["a", "b", "c", "d", "e"] {
            fs::write(w.home.join(format!("{name}.txt")), name).unwrap();
        }
        lists(&mut w, &["sub", "a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
        let opened: Arc<Mutex<Vec<String>>> = Arc::default();
        let asked = opened.clone();
        w.app.opening.desktop = Desktop { ask: Arc::new(move |ask| {
            asked.lock().unwrap().push(format!("{ask:?}"));
            Ok(None)
        }), apps_for: |_| Default::default(), look_up: |_| None };
        w.app.keys.standin = Some((0, Vec::new()));
        let first = rng.next(6);
        w.app.tabs.pane_mut().click(first, Default::default());
        w.draw(Vec::new(), NONE);
        let mut m = Model { naming: false, target: None, digit: 0, meant: HashMap::new(), strict: true, typed: false };
        let mut said = Vec::new();
        for _ in 0..(6 + rng.next(10)) {
            let pending = w.app.keys.standin.as_ref().is_some_and(|(_, waiting)| !waiting.is_empty());
            // Outside a name only what begins one is typed; and a name's first key is a letter of it.
            // Outside a name a job that still gives one is ended first: what is typed behind Enter are commands, which
            // wait for it, and here none is typed but what begins a name.
            let what = if !m.naming && pending { 13 } else if !m.naming { 100 + rng.next(3) } else if !m.typed { 0 } else { rng.next(16) };
            // While a name is typed no other is begun: F2 and New folder then only give its field the keyboard.
            let typed = w.app.tabs.pane().renaming.as_ref().filter(|name| name.job.is_none() && name.changed()).map(|name| text_of(&name.path));
            match what {
                100..=102 if typed.is_some() => {
                    said.push("F2 or New folder, refused for the name that is typed");
                    m.digit += 1;
                    (m.naming, m.typed, m.target) = (true, false, typed);
                    m.meant.insert(m.digit, m.target.clone());
                    step(&mut w, vec![key(if what == 102 { Key::N } else { Key::F2 }, if what == 102 { CTRL_SHIFT } else { NONE })]);
                }
                100 | 101 => {
                    let selected = w.app.tabs.pane().selected_paths();
                    said.push("F2");
                    if let [one] = &selected[..] {
                        m.digit += 1;
                        (m.naming, m.typed, m.target) = (true, false, Some(text_of(one)));
                        m.meant.insert(m.digit, m.target.clone());
                    }
                    step(&mut w, vec![key(Key::F2, NONE)]);
                }
                102 => {
                    let with = !seed.is_multiple_of(2) && !w.app.tabs.pane().selected().is_empty();
                    said.push(if with { "new folder with selection" } else { "new folder" });
                    m.digit += 1;
                    (m.naming, m.typed, m.target) = (true, false, Some(NEW.into()));
                    m.meant.insert(m.digit, m.target.clone());
                    if with { w.app.run(Cmd::NewFolderWithSelection) } else { step(&mut w, vec![key(Key::N, CTRL_SHIFT)]) }
                }
                0..=4 => {
                    said.push("digit");
                    m.typed = true;
                    step(&mut w, vec![text(&m.digit.to_string())]);
                }
                5 | 6 => {
                    said.push("Tab");
                    m.target = beside(&w, &m.target, 1);
                    m.digit += 1;
                    m.meant.insert(m.digit, m.target.clone());
                    step(&mut w, vec![key(Key::Tab, NONE)]);
                }
                7 => {
                    said.push("Shift+Tab");
                    (m.target, m.strict) = (beside(&w, &m.target, -1), false);
                    m.digit += 1;
                    m.meant.insert(m.digit, m.target.clone());
                    step(&mut w, vec![key(Key::Tab, SHIFT)]);
                }
                8 => {
                    said.push("Enter");
                    m.naming = false;
                    step(&mut w, vec![key(Key::Enter, NONE)]);
                }
                9 => {
                    said.push("Escape");
                    m.naming = false;
                    step(&mut w, vec![key(Key::Escape, NONE)]);
                }
                10 => {
                    said.push("Delete");
                    step(&mut w, vec![key(Key::Delete, NONE)]);
                }
                11 => {
                    said.push("an arrow");
                    step(&mut w, vec![key(if rng.next(2) == 0 { Key::ArrowDown } else { Key::ArrowUp }, NONE)]);
                }
                12 => {
                    said.push("Backspace");
                    step(&mut w, vec![key(Key::Backspace, NONE)]);
                }
                13 if pending => {
                    let (id, from, to) = w.app.keys.standin.as_mut().unwrap().1.remove(0);
                    match rng.next(if m.naming { 3 } else { 2 }) {
                        0 => {
                            said.push("the job ends");
                            let done = if fs::rename(&from, &to).is_ok() { Done { made: vec![to], ..Default::default() } } else { Done { refused: Some("gone".into()), ..Default::default() } };
                            w.app.rename_ended(id, &done);
                            w.run(Cmd::Reload);
                        }
                        1 => {
                            said.push("the job is refused");
                            w.app.rename_ended(id, &Done { refused: Some("no".into()), ..Default::default() });
                        }
                        _ => {
                            said.push("the job hangs");
                            w.app.keys.standin.as_mut().unwrap().1.insert(0, (id, from, to));
                            if let Some(clock) = w.app.keys.clock.as_mut() {
                                clock.since = clock.since.checked_sub(Duration::from_secs(6)).unwrap();
                            }
                        }
                    }
                    step(&mut w, Vec::new());
                }
                14 => {
                    // The item whose name the keys are for is removed from outside.
                    let path = w.app.tabs.pane().entries().iter().map(|e| e.path.clone()).find(|path| Some(text_of(path)) == m.target && path.is_file());
                    if let Some(path) = path {
                        said.push("its item is removed");
                        fs::remove_file(&path).unwrap();
                        w.run(Cmd::Reload);
                        m.target = None;
                        step(&mut w, Vec::new());
                    }
                }
                _ => {
                    said.push("a click");
                    m.naming = false;
                    let row = rng.next(w.app.tabs.pane().entries().len().max(1));
                    let name = w.app.tabs.pane().entries().get(row).map(|e| e.name.to_string_lossy().into_owned());
                    let at = name.and_then(|name| w.labels.iter().find(|(label, _)| label.starts_with(&format!("{name}, "))).map(|(_, rect)| egui::pos2(rect.left() + 30.0, rect.center().y)));
                    if let Some(at) = at {
                        w.click_at(at, PointerButton::Primary, NONE);
                    }
                }
            }
            // (A folder moved into a new one can meet something there: what that asks is left unanswered.)
            for _ in 0..3 {
                if w.app.sheet.is_some() {
                    w.time += 1.0;
                    w.draw(Vec::new(), NONE);
                    w.press(NONE, Key::Escape);
                }
            }
        }
        // What still waits ends well; then the jobs end.
        while let Some((id, from, to)) = w.app.keys.standin.as_mut().and_then(|(_, waiting)| waiting.pop()) {
            let done = if fs::rename(&from, &to).is_ok() { Done { made: vec![to], ..Default::default() } } else { Done { refused: Some("gone".into()), ..Default::default() } };
            w.app.rename_ended(id, &done);
        }
        for _ in 0..400 {
            w.draw(Vec::new(), NONE);
            if w.app.sheet.is_some() {
                w.time += 1.0;
                w.draw(Vec::new(), NONE);
                w.press(NONE, Key::Escape);
            }
            if w.app.running() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if w.app.running() != 0 {
            let jobs: Vec<String> = w.app.jobs.iter().map(|row| row.job.title.clone()).collect();
            return Err(format!("a job that no name asked for runs or asks ({jobs:?}) after {said:?}"));
        }
        w.run(Cmd::Reload);
        let trashed = super::super::trashed::held(&w);
        if trashed != (0, 0) {
            return Err(format!("something was trashed after {said:?}"));
        }
        let opened = opened.lock().unwrap().clone();
        if !opened.is_empty() || w.app.tabs.len() != 1 || w.app.tabs.pane().place().folder() != Some(&w.home) {
            return Err(format!("something was opened ({opened:?}, {}) after {said:?}", w.tabs()));
        }
        for item in fs::read_dir(&w.home).unwrap().flatten() {
            let (path, name) = (item.path(), item.file_name().to_string_lossy().into_owned());
            let text = text_of(&path);
            // (Whatever else was done to the name in its field: the digits say for whom it was typed. A second new
            // folder has a number of its own.)
            let typed = if text == NEW { name.strip_prefix("New folder").unwrap_or(&name).trim_start_matches(" 2") } else { &name };
            let digits: Vec<u8> = typed.bytes().filter(u8::is_ascii_digit).map(|d| d - b'0').collect();
            let meant = |digit: &u8| m.meant.get(digit).cloned().flatten();
            let its_own = digits.iter().all(|digit| meant(digit).as_deref() == Some(text.as_str()));
            // (After Shift and Tab the order no longer says whose a name was to be: then only that it is one name's.)
            if !its_own && (m.strict || digits.iter().any(|other| *other != digits[0])) {
                return Err(format!("“{text}” is called “{name}”, which was typed for {:?}, after {said:?}", digits.iter().map(meant).collect::<Vec<_>>()));
            }
        }
        Ok(())
    }

    #[test]
    fn whatever_is_typed_for_names_nothing_else_comes_of_it() {
        let failed: Vec<String> = std::thread::scope(|scope| {
            let run = |seed: u64| std::panic::catch_unwind(|| chain(seed)).unwrap_or_else(|_| Err("it panicked".into())).err().map(|why| format!("chain {seed}: {why}"));
            let parts: Vec<_> = (0..8u64).map(|part| scope.spawn(move || (0..60u64).filter_map(|n| run(part * 60 + n + 1)).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
        });
        assert!(failed.is_empty(), "{} of 480 chains:\n{}", failed.len(), failed.join("\n"));
    }
}
