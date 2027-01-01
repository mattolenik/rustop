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
    // Nothing is selected after that: F2 promised a field all the same, and Enter and Delete, which a name's field
    // would have taken, are dropped; not the arrow, for which it has no use. After a pause Delete is a command again.
    burst(&mut w, vec![key(Key::F2, NONE), key(Key::Enter, NONE), key(Key::ArrowUp, NONE), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.names().len(), w.shown().1.len(), said(&w)), (3, 1, "Nothing is selected to rename: what was typed for the name is dropped · pause, click or press Escape"));
    paused(&mut w);
    w.press(NONE, Key::Delete);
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
    // It could not be given: its field is there again, and what was typed behind the name is dropped and said to
    // be, not typed blind into a name that was refused.
    let mut w = slow_rename("slow-refused");
    for event in [key(Key::Backspace, NONE), text("t")] {
        w.draw(vec![event], NONE);
    }
    w.app.rename_ended(u64::MAX, &Done { refused: Some("no".into()), ..Default::default() });
    w.draw(Vec::new(), NONE);
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.shown(), said(&w)), (Some("new.txt"), at("", &["a.txt"]), "What was typed while “a.txt” was renamed is dropped · pause, click or press Escape"));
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
    // (Two seconds are not too long, as for everything else that is awaited: five are.)
    for (secs, waits) in [(3, 2), (2, 0)] {
        let made = &mut w.app.to_rename.as_mut().unwrap().1;
        *made = made.checked_sub(Duration::from_secs(secs)).unwrap();
        (0..2).for_each(|_| w.draw(Vec::new(), NONE));
        assert_eq!((w.app.to_rename.is_some(), w.app.keys.for_name.len()), (waits > 0, waits));
    }
    assert_eq!(said(&w), "Made “New folder” · What was typed for the name of “New folder” is dropped · pause, click or press Escape");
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
    // As New folder says it: the keys are for the name of what this job makes.
    let id = row.job.id;
    w.app.new_asked(id);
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

const DROPPED: &str = "“Home” does not answer: what was typed is dropped · pause, click or press Escape";

/// The job has been waited for so much longer.
fn waited(w: &mut Window, secs: u64) {
    for due in &mut w.app.keys.clock.as_mut().unwrap().due {
        due.since = due.since.checked_sub(Duration::from_secs(secs)).unwrap();
    }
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
    // It ends after all: the field is as it would have been. That keys are dropped is said until the run has ended,
    // which was cut off (`a_run_of_typing_that_was_cut_off_…`); then nothing is said of an answer that did come.
    let mut w = slow_make("typed-ends");
    typed_slowly(&mut w, vec![text("m")]);
    waited(&mut w, 10);
    typed_slowly(&mut w, vec![text("y")]);
    assert_eq!(said(&w), DROPPED);
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    w.draw(Vec::new(), NONE);
    w.draw(Vec::new(), NONE);
    assert_eq!((typed(&w), said(&w)), (Some("sub"), DROPPED));
    paused(&mut w);
    w.type_text("new");
    assert_eq!((typed(&w), said(&w)), (Some("new"), ""));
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
        clock.due.iter_mut().for_each(|due| due.since = ago(due.since));
        clock.over = clock.over.map(ago);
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

const FOR_B: &str = "What was typed for the name of “b.txt” is dropped · pause, click or press Escape";
const NEXT: &str = "What was typed for the next name is dropped · pause, click or press Escape";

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
    assert!(said(&w).ends_with("What was typed for the name of “g.txt” is dropped · pause, click or press Escape"), "{}", said(&w));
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
    // After a pause the field, which has the keyboard, has what is typed, in place of the name that was refused.
    paused(&mut w);
    w.type_text("q");
    assert_eq!(typed(&w), Some("q.txt"));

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
        typed_slowly(&mut w, vec![text("b")]);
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
    assert_eq!((w.app.keys.for_name.len(), said(&w)), (0, "What was typed for the name of “zz” is dropped · pause, click or press Escape"));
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
    // A click leaves the keys for no name, and what was typed before it is dropped. The key after it is a command for
    // what was clicked: it waits while the job still gives the name, and is done when that has ended. No field
    // opens for the item that Tab had asked for.
    let mut w = slow_tab("after-click", "b.txt");
    typed_slowly(&mut w, vec![text("x")]);
    let c = w.labels.iter().find(|(name, _)| name.starts_with("c.txt")).unwrap().1;
    w.click_at(egui::pos2(c.left() + 40.0, c.center().y), PointerButton::Primary, NONE);
    w.press(NONE, Key::ArrowUp);
    assert_eq!((w.shown(), w.app.keys.for_name.len(), said(&w)), (at("", &["c.txt"]), 2, "What was typed for the name of “b.txt” is dropped"));
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!((w.shown(), w.app.keys.for_name.len(), typed(&w)), (at("", &["b.txt"]), 0, None));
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
    // Nor of one that was asked for meanwhile and has nothing typed in it yet: the keys are for that one.
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::F2);
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!((w.app.tabs.pane().renaming.as_ref().map(|name| name.path.clone()), w.app.to_rename.is_none()), (Some(w.home.join("a.txt")), true));
}

// ---- The mode: what the re-review of round 2 ran (K-1 to K-6), and chains of keys at random.

#[test]
fn a_name_refused_at_once_does_not_get_what_was_typed_for_the_next() {
    // `b.txt` is taken: no job begins, and the field keeps the keyboard.
    let mut w = window("tab-taken");
    burst(&mut w, vec![key(Key::F2, NONE), text("b"), key(Key::Tab, NONE), text("z"), text("z"), key(Key::Enter, NONE)]);
    ends(&mut w);
    assert_eq!((w.names(), typed(&w), w.app.running()), (vec!["sub".into(), "a.txt".into(), "b.txt".into(), "c.txt".into()], Some("b.txt"), 0));
    assert!(said(&w).ends_with("What was typed for the next name is dropped · pause, click or press Escape"), "{}", said(&w));
    // After a pause the field, which is still there, has what is typed: in place of the name that was refused,
    // which is marked as a new field's is.
    paused(&mut w);
    w.draw(Vec::new(), NONE);
    w.type_text("q");
    assert_eq!(typed(&w), Some("q.txt"));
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
    assert!(said(&w).ends_with("What was typed for the name of “a.txt” is dropped · pause, click or press Escape"), "{}", said(&w));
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

// ---- The condition: what the third review of round 2 ran (N-1 to N-8), each as it was run.

/// Where an item's row is, to be pressed beside its name.
fn row(w: &Window, name: &str) -> egui::Pos2 {
    let row = w.labels.iter().find(|(label, _)| label.starts_with(name)).unwrap().1;
    egui::pos2(row.left() + 40.0, row.center().y)
}

// N-1.
#[test]
fn a_name_refused_at_enter_does_not_get_what_is_typed_on() {
    // Taken: refused at once. Down, F2 and the next item's name are dropped, and Enter gives nothing.
    let mut w = window("enter-taken");
    burst(&mut w, vec![key(Key::F2, NONE), text("b"), key(Key::Enter, NONE), key(Key::ArrowDown, NONE), key(Key::F2, NONE), text("zzz"), key(Key::Enter, NONE)]);
    ends(&mut w);
    let name = w.app.tabs.pane().renaming.clone().unwrap();
    assert_eq!((w.names().len(), name.text.as_str(), name.error.as_deref(), w.app.running()), (4, "b.txt", Some("“b.txt” is taken"), 0));
    assert!(w.home.join("a.txt").exists() && said(&w).ends_with("What was typed after the name of “a.txt” was refused is dropped · pause, click or press Escape"), "{}", said(&w));
    // Refused by its job: what waited behind Enter is dropped, and what is typed on before a pause.
    let mut w = window("enter-refused");
    w.app.keys.standin = Some((0, Vec::new()));
    burst(&mut w, vec![key(Key::F2, NONE), text("new"), key(Key::Enter, NONE), key(Key::ArrowDown, NONE), key(Key::F2, NONE), text("zzz")]);
    assert_eq!(w.app.keys.for_name.len(), 5, "they wait for the job: Down and F2, their letting go, and the letters");
    let (id, ..) = w.app.keys.standin.as_mut().unwrap().1.remove(0);
    w.app.rename_ended(id, &Done { refused: Some("no".into()), ..Default::default() });
    burst(&mut w, vec![text("z"), key(Key::Enter, NONE)]);
    assert_eq!((typed(&w), w.app.keys.standin.as_ref().unwrap().1.len(), w.shown()), (Some("new.txt"), 0, at("", &["a.txt"])));
    assert_eq!(said(&w), "What was typed while “a.txt” was renamed is dropped · pause, click or press Escape");
    // The name is marked, as a new field's is: after a pause what is typed takes its place.
    paused(&mut w);
    w.type_text("q");
    assert_eq!(typed(&w), Some("q.txt"));
}

// N-2.
#[test]
fn the_keys_are_for_the_newest_thing_that_is_made() {
    let mut w = slow_make("second-make");
    w.click_at(row(&w, "c.txt"), PointerButton::Primary, NONE);
    w.app.run(Cmd::NewFolder);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    until(&mut w, "the second one's name is a field", |app| app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("New folder")));
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.home.join("b.txt").exists(), super::trashed::held(&w)), (Some("b"), true, (0, 0)));
    // The first one ends: no field opens for it.
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert!(w.app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("New folder")) && w.app.to_rename.is_none());
}

// N-3.
#[test]
fn the_window_losing_the_keyboard_makes_no_commands_of_what_is_typed_for_a_name() {
    let away = |w: &mut Window| typed_slowly(w, vec![Event::WindowFocused(false), Event::WindowFocused(true)]);
    // What is being made.
    let mut w = slow_make("away-make");
    away(&mut w);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    assert_eq!((w.app.keys.for_name.len(), w.shown(), said(&w)), (2, at("", &["a.txt"]), ""));
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.home.join("b.txt").exists(), w.app.running()), (Some("b"), true, 1));
    // The next item that Tab asked for.
    let mut w = slow_tab("away-tab", "b.txt");
    away(&mut w);
    typed_slowly(&mut w, vec![text("c"), key(Key::Delete, NONE)]);
    assert_eq!(w.app.keys.for_name.len(), 2);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, Vec::new());
    ends(&mut w);
    // (`c` in place of the name that was marked, and Delete took the letter behind it: no file.)
    assert_eq!((typed(&w), w.names().len(), super::trashed::held(&w)), (Some("ctxt"), 4, (0, 0)));
    assert!(w.app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("b.txt")));
}

// N-4.
#[test]
fn f2_typed_before_the_renamed_item_is_listed_again_names_that_item() {
    for n in 0..8 {
        let mut w = window(&format!("f2-early-{n}"));
        burst(&mut w, vec![key(Key::F2, NONE), text("n"), key(Key::Enter, NONE), key(Key::F2, NONE)]);
        typed_slowly(&mut w, vec![text("c"), key(Key::Delete, NONE)]);
        // (`c` takes the place of the name that is marked, and Delete takes the letter behind it: no file.)
        until(&mut w, "the renamed item's name is a field", |app| app.running() == 0 && app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("n.txt") && name.text == "ctxt"));
        ends(&mut w);
        assert_eq!((w.names(), super::trashed::held(&w)), (vec!["sub".to_string(), "b.txt".into(), "c.txt".into(), "n.txt".into()], (0, 0)), "{n}");
    }
}

// N-5.
#[test]
fn after_a_press_no_field_opens_by_itself() {
    // Tab asked for the next item's name; a press elsewhere; the job ends.
    let mut w = slow_tab("press-then", "b.txt");
    w.click_at(row(&w, "c.txt"), PointerButton::Primary, NONE);
    w.app.rename_ended(u64::MAX, &Done { made: vec![w.home.join("a.txt")], ..Default::default() });
    burst(&mut w, vec![text("s")]);
    assert_eq!((typed(&w), w.shown()), (None, at("", &["sub"])), "`s` found `sub`, and no name has it");
    // New folder; a press on an item and F2, which waits for the job; the job ends: the name is the item's.
    let mut w = slow_make("press-make");
    w.click_at(row(&w, "c.txt"), PointerButton::Primary, NONE);
    typed_slowly(&mut w, vec![key(Key::F2, NONE)]);
    assert_eq!((typed(&w), w.app.keys.for_name.len()), (None, 1));
    w.app.jobs[0].rename = false;
    w.app.to_rename = Some((w.home.join("sub"), Instant::now()));
    burst(&mut w, vec![text("x")]);
    assert_eq!((typed(&w), w.app.tabs.pane().renaming.as_ref().map(|name| name.path.clone()), w.app.to_rename.is_none()), (Some("x.txt"), Some(w.home.join("c.txt")), true));
}

// N-6 and N-8.
#[test]
fn f2_in_a_name_s_field_and_the_keys_behind_it_stay_with_the_names() {
    // Straight after Tab on the last item, F2 asks for that item's name again.
    let mut w = window("f2-after-tab");
    select(&mut w, &["c.txt"]);
    w.draw(Vec::new(), NONE);
    burst(&mut w, vec![key(Key::F2, NONE), key(Key::Tab, NONE), key(Key::F2, NONE), text("x")]);
    assert_eq!((typed(&w), w.app.tabs.pane().renaming.as_ref().map(|name| name.path.clone())), (Some("x.txt"), Some(w.home.join("c.txt"))));
    // F2 in a field that is there, and Tab in the very next frame: on to the next item's name.
    let mut w = window("f2-then-tab");
    w.app.run(Cmd::NewFolder);
    until(&mut w, "its name is a field", |app| app.running() == 0 && app.tabs.pane().renaming.is_some());
    (0..2).for_each(|_| w.draw(Vec::new(), NONE));
    burst(&mut w, vec![key(Key::F2, NONE), key(Key::Tab, NONE), text("b"), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((typed(&w), w.app.tabs.pane().renaming.as_ref().map(|name| name.path.clone()), w.home.join("b.txt").exists(), super::trashed::held(&w)), (Some("b"), Some(w.home.join("sub")), true, (0, 0)));
    // A bookmark's field: F2, for the item selected, leads back to the name that is typed; Down and Delete are its own.
    let mut w = window("f2-bookmark");
    w.app.ask(Req::Bookmarks(worker::Edit::Add(w.home.join("sub"))));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), NONE);
    burst(&mut w, vec![text("m"), key(Key::F2, NONE), key(Key::ArrowDown, NONE), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.app.sidebar.renaming.as_ref().map(|name| name.text.as_str()), w.names().len(), super::trashed::held(&w)), (Some("m"), 4, (0, 0)));
}

// N-7.
#[test]
fn that_keys_are_dropped_is_said_until_the_run_has_ended() {
    // Tab on the last item and a key, and then the job's news: that is shown after.
    let mut w = window("said-on");
    select(&mut w, &["c.txt"]);
    w.draw(Vec::new(), NONE);
    burst(&mut w, vec![key(Key::F2, NONE), text("new"), key(Key::Tab, NONE), text("x")]);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("new.txt").exists());
    ends(&mut w);
    assert_eq!(said(&w), NEXT);
    paused(&mut w);
    w.draw(Vec::new(), NONE);
    assert!(said(&w).starts_with("Renamed “c.txt”"), "{}", said(&w));
}

// What "nothing typed, nothing swallowed" cost: a field that goes from under the keys leaves them nobody's.
#[test]
fn a_name_s_field_that_goes_away_before_anything_was_typed_leaves_the_keys_nobody_s() {
    let mut w = window("field-gone-untyped");
    w.press(NONE, Key::F2);
    fs::remove_file(w.home.join("a.txt")).unwrap();
    until(&mut w, "it is listed no more", |app| app.tabs.pane().entries().len() == 3);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.home.join("b.txt").exists(), super::trashed::held(&w)), (true, (0, 0)));
    assert!(said(&w).ends_with("What was typed for the name of “a.txt” is dropped · pause, click or press Escape"), "{}", said(&w));
    // After a pause the keys are commands again.
    paused(&mut w);
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown().1.len(), 1);
}

// F2 typed while a name is pending is an entry whatever it finds: the item whose name was being given is listed no
// more when F2 is done (its new name begins with a dot), and what was typed behind F2 is nobody's. (The chains found
// it: seed 1683.) With nothing pending, F2 that finds nothing to name is nothing, and the keys behind it are
// commands: `letters_after_f2_are_the_name_s` ends with that.
#[test]
fn f2_for_an_item_that_is_listed_no_more_leaves_what_is_typed_behind_it_nobody_s() {
    let mut w = window("f2-hidden");
    burst(&mut w, vec![key(Key::F2, NONE), key(Key::Home, NONE), text("."), key(Key::Enter, NONE), key(Key::F2, NONE), text("b"), key(Key::Delete, NONE)]);
    until(&mut w, "it has its name", |app| app.running() == 0 && app.roots.home.join(".a.txt").exists());
    ends(&mut w);
    burst(&mut w, Vec::new());
    ends(&mut w);
    assert!(w.home.join("b.txt").exists(), "`b.txt` was not trashed");
    assert_eq!((super::trashed::held(&w), said(&w)), ((0, 0), "Renamed “a.txt” to “.a.txt” · Nothing is selected to rename: what was typed for the name is dropped · pause, click or press Escape"));
    // The same where New folder with selection moves the item away before F2 is done.
    let mut w = window("f2-moved");
    w.app.run(Cmd::NewFolderWithSelection);
    burst(&mut w, vec![key(Key::Escape, NONE), key(Key::F2, NONE), text("b"), key(Key::Delete, NONE)]);
    until(&mut w, "it is moved", |app| app.running() == 0 && app.roots.home.join("New folder/a.txt").exists());
    ends(&mut w);
    burst(&mut w, Vec::new());
    assert_eq!((w.home.join("b.txt").exists(), super::trashed::held(&w), typed(&w)), (true, (0, 0), None));
}

/// In the row of this name, far right of the name: where the list's row is the item's for every button.
fn in_row(w: &mut Window, name: &str) -> egui::Pos2 {
    w.draw(Vec::new(), NONE);
    let row = w.labels.iter().rfind(|(label, _)| label == name || label.starts_with(&format!("{name}, "))).unwrap_or_else(|| panic!("no {name} in {:?}", w.labels)).1;
    pos2(w.app.panes[0].right() - 40.0, row.center().y)
}

/// A press and its release there, and these keys behind it, all in one frame: a user who does not wait.
fn press_and(w: &mut Window, at: egui::Pos2, button: PointerButton, keys: Vec<Event>) {
    let mut events = vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed: true, modifiers: NONE }, Event::PointerButton { pos: at, button, pressed: false, modifiers: NONE }];
    events.extend(keys);
    burst(w, events);
}

#[test]
fn the_other_button_in_a_row_is_a_press_as_any_and_its_menu_leaves_no_key_for_the_list() {
    // With a name being typed: the press gives the name, as a press anywhere does, and the menu is the row's.
    let mut w = window("row-press-name");
    burst(&mut w, vec![key(Key::F2, NONE), text("x")]);
    let row = in_row(&mut w, "c.txt");
    w.click_at(row, PointerButton::Secondary, NONE);
    ends(&mut w);
    assert_eq!((w.menu_open(), typed(&w), w.shown(), w.home.join("x.txt").exists()), (true, None, at("", &["c.txt"]), true));
    // What is typed under the menu is the menu's, which does nothing with it; Escape closes it and does no more: the
    // row is still selected, nothing waits, and nothing was trashed.
    burst(&mut w, vec![key(Key::Delete, NONE)]);
    assert_eq!((w.menu_open(), super::trashed::held(&w)), (true, (0, 0)));
    burst(&mut w, vec![key(Key::Escape, NONE)]);
    assert_eq!((w.menu_open(), w.shown(), w.app.keys_left(), w.app.keys.for_name.is_empty(), super::trashed::held(&w)), (false, at("", &["c.txt"]), false, true, (0, 0)));
    // The press and its release in one frame, which is longer than a click now and then: the name was given before
    // the press chose anything, so the row it chose is still the one selected when the rename has ended, and the
    // menu is still open and the row's. With either button.
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        let mut w = window("row-press-at-once");
        burst(&mut w, vec![key(Key::F2, NONE), text("x")]);
        let row = in_row(&mut w, "c.txt");
        press_and(&mut w, row, button, Vec::new());
        until(&mut w, "it is renamed and listed", |app| app.running() == 0 && app.tabs.pane().lists(&app.roots.home.join("x.txt")));
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        assert_eq!((w.menu_open(), w.shown()), (button == PointerButton::Secondary, at("", &["c.txt"])), "{button:?}");
    }
    // With a next name planned (Tab, its job held): the press takes the plan back. What is typed behind it is no
    // name's: it waits while the job runs, and is then the list's, as after any press. The field of `b.txt` never
    // comes.
    let mut w = window("row-press-plan");
    w.app.keys.standin = Some((0, Vec::new()));
    burst(&mut w, vec![key(Key::F2, NONE), text("new"), key(Key::Tab, NONE)]);
    let row = in_row(&mut w, "c.txt");
    press_and(&mut w, row, PointerButton::Secondary, vec![key(Key::Escape, NONE), text("zz")]);
    assert_eq!((w.menu_open(), w.app.keys.for_name.is_empty()), (false, false), "the menu is closed, and what was typed waits");
    let (id, from, to) = w.app.keys.standin.as_mut().unwrap().1.remove(0);
    fs::rename(&from, &to).unwrap();
    w.app.rename_ended(id, &Done { made: vec![to], ..Default::default() });
    until(&mut w, "it is listed", |app| app.tabs.pane().lists(&app.roots.home.join("new.txt")));
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.app.keys.for_name.is_empty(), w.names()), (None, true, vec!["sub".to_string(), "b.txt".into(), "c.txt".into(), "new.txt".into()]));
    // The same under the last row, where the list has the folder's own menu.
    let mut w = window("row-press-under");
    burst(&mut w, vec![key(Key::F2, NONE), text("y")]);
    let last = in_row(&mut w, "c.txt");
    w.click_at(pos2(last.x, last.y + 27.0), PointerButton::Secondary, NONE);
    ends(&mut w);
    assert_eq!((w.menu_open(), w.find("New folder").is_some(), typed(&w), w.home.join("y.txt").exists()), (true, true, None, true));
    burst(&mut w, vec![key(Key::Escape, NONE)]);
    assert_eq!((w.menu_open(), w.app.keys_left(), w.app.keys.for_name.is_empty()), (false, false, true));
}

#[test]
fn new_folder_from_its_button_is_named_by_what_is_typed_behind_the_press() {
    // The press, the name and Enter in one frame: as Ctrl+Shift+N, the name and Enter are.
    let mut w = window("button-names");
    let button = w.find("New folder (Ctrl+Shift+N)").unwrap().center();
    press_and(&mut w, button, PointerButton::Primary, vec![text("nx"), key(Key::Enter, NONE)]);
    until(&mut w, "it is made and named", |app| app.running() == 0 && app.roots.home.join("nx").is_dir());
    assert_eq!((typed(&w), w.home.join("New folder").exists(), super::trashed::held(&w)), (None, false, (0, 0)));
    // And with a name being typed elsewhere: the press gives that one first, as any press does, and the folder is
    // made. What was typed behind the press is no command and no other item's name. (Whether it is the folder's: the
    // ignored test below.)
    let mut w = window("button-names-after");
    burst(&mut w, vec![key(Key::F2, NONE), text("x")]);
    press_and(&mut w, button, PointerButton::Primary, vec![text("ny"), key(Key::Enter, NONE)]);
    until(&mut w, "the one is named and the other made", |app| app.running() == 0 && app.roots.home.join("x.txt").is_file() && ["New folder", "ny"].iter().any(|name| app.roots.home.join(name).is_dir()));
    burst(&mut w, Vec::new());
    let names = w.names();
    assert!(names.iter().all(|name| !name.contains("ny") || name == "ny") && super::trashed::held(&w) == (0, 0) && w.shown().0.is_empty(), "{names:?} {:?}", w.shown());
}

// H. An entry made by a press is an entry: the press cancels what was planned, and the keys behind it are for what it
// asked to name.
#[test]
fn what_is_typed_behind_a_press_on_new_folder_while_a_name_is_pending_is_the_folder_s_name() {
    let mut w = window("button-names-pending");
    let button = w.find("New folder (Ctrl+Shift+N)").unwrap().center();
    burst(&mut w, vec![key(Key::F2, NONE), text("x")]);
    press_and(&mut w, button, PointerButton::Primary, vec![text("ny"), key(Key::Enter, NONE)]);
    until(&mut w, "both are named", |app| app.running() == 0 && app.roots.home.join("x.txt").is_file() && app.roots.home.join("ny").is_dir());
}

// ---- Fix round 4: what its review ran (A to E), each as it was run.

/// The folder is listed as it is now, and the next frame knows.
fn lists_again(w: &mut Window) {
    let pane = w.app.tabs.pane();
    for reply in worker::answer(Req::List(pane.id(), pane.place().clone(), pane.order()), &w.app.roots) {
        if let worker::Reply::Listed(place, result, ordered) = reply {
            w.app.or_say_not_given(|app| app.listed(&place, result, ordered));
        }
    }
}

/// From here on a listing takes the worker this long.
fn lists_slowly(w: &mut Window) {
    let slow = |req: Req, roots: &Roots| {
        if matches!(req, Req::List(..)) {
            std::thread::sleep(Duration::from_millis(600));
        }
        worker::answer(req, roots)
    };
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), slow);
}

// A.
#[test]
fn a_field_that_goes_in_the_frame_after_it_opened_leaves_no_key_to_the_list() {
    let mut w = window("gone-at-once");
    w.draw(tapped(Key::F2, NONE), NONE);
    fs::remove_file(w.home.join("a.txt")).unwrap();
    lists_again(&mut w);
    w.draw(Vec::new(), NONE);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.home.join("b.txt").exists(), super::trashed::held(&w)), (true, (0, 0)));
    assert!(said(&w).ends_with("What was typed for the name of “a.txt” is dropped · pause, click or press Escape"), "{}", said(&w));
    // The next item that Tab asked for was removed by another program: its field opens as the job ends, by the old
    // listing, and goes with the new one.
    let mut w = window("next-gone-at-once");
    w.app.keys.standin = Some((0, Vec::new()));
    burst(&mut w, vec![key(Key::F2, NONE), text("new"), key(Key::Tab, NONE)]);
    let (id, from, to) = w.app.keys.standin.as_mut().unwrap().1.remove(0);
    fs::rename(&from, &to).unwrap();
    fs::remove_file(w.home.join("b.txt")).unwrap();
    w.app.rename_ended(id, &Done { made: vec![to], ..Default::default() });
    w.draw(Vec::new(), NONE);
    lists_again(&mut w);
    w.draw(Vec::new(), NONE);
    typed_slowly(&mut w, vec![text("s"), key(Key::Enter, NONE)]);
    ends(&mut w);
    assert_eq!((w.shown().0, typed(&w)), (String::new(), None), "`sub` was not opened");
    // What was made is taken back as its field is there again.
    let mut w = window("made-and-undone");
    burst(&mut w, vec![key(Key::N, CTRL_SHIFT), key(Key::Enter, NONE)]);
    until(&mut w, "it is made", |app| app.running() == 0 && app.tabs.pane().entries().len() == 5 && !app.names_pending());
    typed_slowly(&mut w, [Key::Z, Key::F2, Key::Tab, Key::Enter].map(|k| key(k, if k == Key::Z { CTRL } else { NONE })).to_vec());
    ends(&mut w);
    assert_eq!(w.shown().0, "", "no button was pressed");
}

// B.
#[test]
fn the_older_making_that_ends_last_takes_nothing_from_the_newer_one() {
    let mut w = slow_make("older-ends-last");
    lists_slowly(&mut w);
    w.click_at(row(&w, "c.txt"), PointerButton::Primary, NONE);
    w.app.run(Cmd::NewFolder);
    until(&mut w, "the second is made", |app| app.to_rename.is_some());
    w.app.jobs[0].job.set_paused(false);
    until(&mut w, "the first has ended too", |app| app.running() == 0);
    assert!(w.app.to_rename.as_ref().is_some_and(|(path, _)| path.ends_with("New folder")), "{:?}", w.app.to_rename);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    until(&mut w, "the second has its field", |app| app.tabs.pane().renaming.is_some());
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.home.join("b.txt").exists(), super::trashed::held(&w)), (Some("b"), true, (0, 0)));
}

// C. (That it counts for five seconds and no more: `keys_for_a_name_that_never_comes_are_no_commands`.)
#[test]
fn what_was_made_is_awaited_as_long_as_everything_else() {
    let mut w = window("listed-late");
    lists_slowly(&mut w);
    w.app.run(Cmd::NewFolder);
    until(&mut w, "it is made", |app| app.to_rename.is_some());
    let made = &mut w.app.to_rename.as_mut().unwrap().1;
    *made = made.checked_sub(Duration::from_millis(2200)).unwrap();
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    until(&mut w, "it has its field", |app| app.tabs.pane().renaming.is_some());
    burst(&mut w, Vec::new());
    assert_eq!((typed(&w), w.home.join("b.txt").exists(), super::trashed::held(&w)), (Some("b"), true, (0, 0)));
}

// D.
#[test]
fn tab_and_enter_with_the_release_of_a_click_in_the_field_are_the_field_s() {
    for then in [Key::Tab, Key::Enter] {
        let mut w = window(&format!("click-then-{then:?}"));
        w.app.run(Cmd::NewFolder);
        until(&mut w, "its name is a field", |app| app.running() == 0 && app.tabs.pane().renaming.is_some());
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        let at = w.app.ctx.read_response(rename::id(w.app.tabs.pane().id())).unwrap().rect.center();
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: NONE };
        w.draw(vec![Event::PointerMoved(at), button(true)], NONE);
        w.draw([vec![button(false)], tapped(then, NONE), tapped(Key::Delete, NONE)].concat(), NONE);
        burst(&mut w, Vec::new());
        ends(&mut w);
        // (Behind Tab, Delete empties the next name; behind Enter it is a command for the folder.)
        let trashed = (then == Key::Enter) as usize;
        assert_eq!((w.home.join("sub").exists(), super::trashed::held(&w)), (true, (trashed, trashed)), "{then:?}");
        assert_eq!(typed(&w), (then == Key::Tab).then_some(""), "{then:?}");
    }
    // F2, Tab and the window losing the keyboard in one batch, and it is back by the next frame.
    let mut w = window("tab-and-away");
    w.draw([tapped(Key::F2, NONE), tapped(Key::Tab, NONE), vec![Event::WindowFocused(false)]].concat(), NONE);
    w.draw(vec![Event::WindowFocused(true)], NONE);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.names().len(), super::trashed::held(&w)), (4, (0, 0)));
}

/// A key pressed and let go.
fn tapped(k: Key, modifiers: Modifiers) -> Vec<Event> {
    vec![key(k, modifiers), Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers }]
}

// E.
#[test]
fn what_is_behind_an_escape_or_a_press_is_looked_at_once_that_is_done() {
    // A name that is taken, one frame, and then Escape and New folder together: the folder gets the name.
    for frames in 0..4 {
        let mut w = window(&format!("escape-and-new-{frames}"));
        burst(&mut w, vec![key(Key::F2, NONE), text("b")]);
        w.draw(tapped(Key::Enter, NONE), NONE);
        (0..frames).for_each(|_| w.draw(Vec::new(), NONE));
        w.draw([tapped(Key::Escape, NONE), tapped(Key::N, CTRL_SHIFT)].concat(), NONE);
        typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
        until(&mut w, "the folder has its field", |app| app.running() == 0 && app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("New folder")));
        burst(&mut w, Vec::new());
        assert_eq!((typed(&w), w.home.join("b.txt").exists(), super::trashed::held(&w)), (Some("b"), true, (0, 0)), "{frames}");
    }
    // F2, F2 and Delete, and a click with F2 and Enter behind it.
    let mut w = window("press-and-f2");
    let at = row(&w, "c.txt");
    let mut batch = [Key::F2, Key::F2, Key::Delete].map(|k| tapped(k, NONE)).concat();
    batch.extend([Event::PointerMoved(at)].into_iter().chain([true, false].map(|pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: NONE })));
    batch.extend([tapped(Key::F2, NONE), vec![text("q")]].concat());
    w.draw(batch, NONE);
    burst(&mut w, Vec::new());
    assert_eq!((w.shown(), typed(&w), w.names().len()), (at_home(&["c.txt"]), Some("q.txt"), 4));
}

// G. Escape right behind an Enter that is refused is for the field, which is a frame away: it closes that.
#[test]
fn escape_behind_a_refused_enter_closes_the_field() {
    let mut w = window("refused-escape");
    burst(&mut w, vec![key(Key::F2, NONE), text("b"), key(Key::Enter, NONE), key(Key::Escape, NONE)]);
    assert_eq!((typed(&w), w.shown()), (None, at_home(&["a.txt"])));
    // And what follows is the list's.
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown(), at_home(&["b.txt"]));
}

// G. Each thing that is awaited has a clock of its own: a job that hangs counts for five seconds, whatever else begins
// and ends meanwhile.
#[test]
fn a_job_that_hangs_counts_no_longer_for_what_another_does() {
    let mut w = slow_make("own-clock");
    waited(&mut w, 4);
    w.click_at(row(&w, "c.txt"), PointerButton::Primary, NONE);
    w.app.run(Cmd::NewFile(None));
    until(&mut w, "the other is made and has its field", |app| app.running() == 1 && app.tabs.pane().renaming.is_some());
    burst(&mut w, vec![key(Key::Escape, NONE)]);
    assert!(w.app.names_pending());
    waited(&mut w, 1);
    w.draw(Vec::new(), NONE);
    assert!(!w.app.names_pending());
}

// The revised sentence: an entry promises a field, and where it does not come, what is typed for a name is dropped.
#[test]
fn a_name_typed_blind_where_no_field_comes_goes_nowhere() {
    // New folder in a folder that cannot be written to: an arrow is the list's at once, and the name is dropped.
    let mut w = window("blind-read-only");
    let mode = |w: &Window, mode| fs::set_permissions(&w.home, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(&w, 0o555);
    burst(&mut w, vec![key(Key::N, CTRL_SHIFT)]);
    until(&mut w, "it is refused", |app| app.running() == 0);
    mode(&w, 0o755);
    w.press(NONE, Key::ArrowDown);
    assert_eq!((w.shown(), said(&w).contains("dropped")), (at_home(&["b.txt"]), false));
    typed_slowly(&mut w, vec![text("c"), key(Key::Delete, NONE), key(Key::Enter, NONE)]);
    ends(&mut w);
    assert_eq!((w.shown(), w.names().len()), (at_home(&["b.txt"]), 4));
    assert!(said(&w).contains("“New folder” can't be made") && said(&w).ends_with(" · What was typed for the new name is dropped · pause, click or press Escape"), "{}", said(&w));
    // Delete, and F2 before anything is selected again.
    let mut w = window("blind-deleted");
    burst(&mut w, vec![key(Key::Delete, NONE)]);
    until(&mut w, "it is gone", |app| app.running() == 0 && app.tabs.pane().entries().len() == 3 && app.tabs.pane().selected().is_empty());
    burst(&mut w, vec![key(Key::F2, NONE)]);
    typed_slowly(&mut w, vec![text("b"), key(Key::Delete, NONE)]);
    ends(&mut w);
    assert_eq!((w.names().len(), said(&w)), (3, "Moved “a.txt” to Trash · Nothing is selected to rename: what was typed for the name is dropped · pause, click or press Escape"));
    // A command that a field has no use for is done, and the arrow ends the run.
    typed_slowly(&mut w, vec![key(Key::ArrowDown, NONE), key(Key::F5, NONE)]);
    assert_eq!(w.shown().1.len(), 1);
    // Another F2 is another entry, for what is selected by now.
    paused(&mut w);
    burst(&mut w, vec![key(Key::F2, NONE), text("z")]);
    assert!(typed(&w).is_some_and(|name| name.starts_with('z')));
}

// Of what waited for a field that does not come, an arrow is still the list's, and no more than that.
#[test]
fn an_arrow_typed_for_no_name_is_done_when_the_field_does_not_come() {
    let mut w = slow_make("arrow-waited");
    typed_slowly(&mut w, vec![text("x"), key(Key::ArrowDown, NONE), key(Key::F2, NONE), text("z"), key(Key::Delete, NONE)]);
    assert_eq!(w.shown(), at_home(&["a.txt"]));
    let id = w.app.jobs[0].job.id;
    w.app.jobs[0].rename = false;
    w.app.made_ended(id, &Done { refused: Some("no".into()), ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!((w.shown(), typed(&w), w.names().len(), said(&w)), (at_home(&["b.txt"]), None, 4, "no · What was typed for the new name is dropped · pause, click or press Escape"));
}

// J. A refused name stays only while its field has the keyboard: left, the row shows the name the item has, and the
// status row says so.
#[test]
fn a_refused_name_goes_when_the_user_leaves_it() {
    const NOT: &str = "“a.txt” was not renamed: “b.txt” is taken";
    let refused = |tag: &str| {
        let mut w = window(tag);
        burst(&mut w, vec![key(Key::F2, NONE), text("b"), key(Key::Enter, NONE)]);
        assert_eq!((typed(&w), w.app.tabs.pane().renaming.as_ref().unwrap().error.is_some()), (Some("b.txt"), true));
        w
    };
    let rows = |w: &mut Window, name: &str| w.labels_named(name).len() + w.labels.iter().filter(|(label, _)| label.starts_with(&format!("{name}, "))).count();
    // A press on another row.
    let mut w = refused("refused-press");
    let at = row(&w, "c.txt");
    w.click_at(at, PointerButton::Primary, NONE);
    assert_eq!((typed(&w), w.shown(), said(&w)), (None, at_home(&["c.txt"]), NOT));
    assert_eq!((rows(&mut w, "a.txt"), rows(&mut w, "b.txt")), (1, 1));
    // Typed, and given by the press itself.
    let mut w = window("refused-by-press");
    burst(&mut w, vec![key(Key::F2, NONE), text("b")]);
    let at = row(&w, "c.txt");
    w.click_at(at, PointerButton::Primary, NONE);
    assert_eq!((typed(&w), w.shown(), said(&w)), (None, at_home(&["c.txt"]), NOT));
    // Escape, which says nothing: the user gave it up.
    let mut w = refused("refused-then-escape");
    w.press(NONE, Key::Escape);
    assert_eq!((typed(&w), w.shown()), (None, at_home(&["a.txt"])));
    // Down: in the run behind Enter it is dropped, and the field stays; after a pause it chooses the next item.
    let mut w = refused("refused-down");
    w.press(NONE, Key::ArrowDown);
    assert_eq!((typed(&w), w.shown()), (Some("b.txt"), at_home(&["a.txt"])));
    paused(&mut w);
    w.press(NONE, Key::ArrowDown);
    assert_eq!((typed(&w), w.shown(), said(&w)), (None, at_home(&["b.txt"]), NOT));
    // Another tab, also at once: a field keeps no Ctrl+T. The run has ended with it, and an arrow is the list's.
    let mut w = refused("refused-tab");
    w.press(CTRL, Key::T);
    assert_eq!((w.app.tabs.len(), said(&w)), (2, NOT));
    w.draw(vec![key(Key::ArrowDown, NONE)], NONE);
    assert_eq!(w.shown().1.len(), 1);
    w.run(Cmd::Tab(0));
    assert_eq!(typed(&w), None);
    // Refused by its job: the same, once its field is there again.
    let mut w = slow_rename("refused-by-job");
    w.app.rename_ended(u64::MAX, &Done { refused: Some("no".into()), ..Default::default() });
    burst(&mut w, Vec::new());
    assert_eq!(typed(&w), Some("new.txt"));
    let at = row(&w, "c.txt");
    w.click_at(at, PointerButton::Primary, NONE);
    assert_eq!((typed(&w), w.shown(), said(&w)), (None, at_home(&["c.txt"]), "“a.txt” was not renamed: no"));
}

// ---- Fix round 5: what the last review ran, each as it was run.

/// `a.txt` with the name of `b.txt`, which was refused; a frame a key.
fn refused_name(tag: &str) -> Window {
    let mut w = window(tag);
    for events in [tapped(Key::F2, NONE), vec![text("b")], tapped(Key::Enter, NONE)] {
        w.draw(events, NONE);
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    }
    assert!(w.app.tabs.pane().renaming.as_ref().is_some_and(|name| name.text == "b.txt" && name.error.is_some()));
    w
}

// Important 1.
#[test]
fn new_folder_after_a_refused_name_names_the_folder_and_not_the_old_item() {
    let named = |mut w: Window| {
        until(&mut w, "the folder has its name", |app| app.running() == 0 && !app.keys_left() && app.keys.for_name.is_empty() && !app.names_pending());
        ends(&mut w);
        assert_eq!((w.names(), typed(&w)), (["docs", "sub", "a.txt", "b.txt", "c.txt"].map(String::from).to_vec(), None));
    };
    // A key at a time, as somebody types who looks at the window.
    let mut w = refused_name("refused-then-new");
    w.draw(tapped(Key::N, CTRL_SHIFT), NONE);
    assert_eq!((typed(&w), said(&w)), (None, "“a.txt” was not renamed: “b.txt” is taken"));
    until(&mut w, "the folder has its field", |app| app.running() == 0 && app.tabs.pane().renaming.is_some());
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    for letter in ["d", "o", "c", "s"] {
        w.type_text(letter);
    }
    w.draw(tapped(Key::Enter, NONE), NONE);
    named(w);
    // All in one burst.
    let mut w = window("refused-then-new-burst");
    burst(&mut w, vec![key(Key::F2, NONE), text("b"), key(Key::Enter, NONE), key(Key::N, CTRL_SHIFT), text("docs"), key(Key::Enter, NONE)]);
    named(w);
}

// Important 2.
#[test]
fn an_arrow_that_leaves_a_refused_name_and_the_key_beside_it_are_done_in_their_order() {
    for by_click in [false, true] {
        let after = |tag: &str, events: Vec<Event>| {
            let mut w = refused_name(&format!("refused-arrow-{tag}-{by_click}"));
            // The run that was dropped has ended: by a pause, or by a click into the field.
            if by_click {
                let at = w.app.ctx.read_response(rename::id(w.app.tabs.pane().id())).unwrap().rect.center();
                w.click_at(at, PointerButton::Primary, NONE);
            } else {
                paused(&mut w);
                w.draw(Vec::new(), NONE);
            }
            w.draw(events, NONE);
            burst(&mut w, Vec::new());
            ends(&mut w);
            w
        };
        // Down leaves it, and Delete is for what Down chose.
        let w = after("before", [tapped(Key::ArrowDown, NONE), tapped(Key::Delete, NONE)].concat());
        assert_eq!((w.names(), typed(&w)), (["sub", "a.txt", "c.txt"].map(String::from).to_vec(), None), "{by_click}");
        // A key before Down is the field's: no file is trashed by it, and nothing in the list is chosen by a letter.
        let w = after("delete", [tapped(Key::Delete, NONE), tapped(Key::ArrowDown, NONE)].concat());
        assert_eq!((w.names().len(), super::trashed::held(&w)), (4, (0, 0)), "{by_click}");
        let w = after("letter", [vec![text("s")], tapped(Key::ArrowDown, NONE)].concat());
        assert!(typed(&w).is_some_and(|name| name.contains('s')) && w.shown() == at_home(&["a.txt"]), "{by_click}: {:?} {:?}", typed(&w), w.shown());
    }
}

// Important 3.
#[test]
fn f2_behind_another_new_folder_is_kept_when_the_first_is_refused() {
    let mut w = slow_make("kept-f2");
    typed_slowly(&mut w, vec![key(Key::N, CTRL_SHIFT), key(Key::Enter, NONE), key(Key::F2, NONE), text("b"), key(Key::Delete, NONE)]);
    assert_eq!(w.app.keys.for_name.len(), 5);
    let id = w.app.jobs[0].job.id;
    w.app.jobs[0].rename = false;
    w.app.made_ended(id, &Done { refused: Some("no".into()), ..Default::default() });
    until(&mut w, "the second folder's name is a field again", |app| app.running() == 1 && !app.keys_left() && app.keys.for_name.is_empty() && app.tabs.pane().renaming.is_some());
    burst(&mut w, Vec::new());
    // `b` took the place of its name, and Delete was the field's.
    assert_eq!((typed(&w), w.home.join("b.txt").exists(), super::trashed::held(&w)), (Some("b"), true, (0, 0)));
}

// Minor 1.
#[test]
fn a_name_s_field_keeps_its_keys_in_the_frame_the_window_loses_the_keyboard() {
    // A click's release in the field, Tab and Delete as the window loses the keyboard: all in one batch, and the
    // release with the loss and the keys as it is back.
    let keys = [tapped(Key::Tab, NONE), tapped(Key::Delete, NONE)].concat();
    for (tag, before, after) in [("one", keys.clone(), Vec::new()), ("two", Vec::new(), keys)] {
        let mut w = window(&format!("click-tab-away-{tag}"));
        select(&mut w, &["sub"]);
        w.press(NONE, Key::F2);
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        let at = w.app.ctx.read_response(rename::id(w.app.tabs.pane().id())).unwrap().rect.center();
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: NONE };
        w.draw(vec![Event::PointerMoved(at), button(true)], NONE);
        w.draw([vec![button(false)], before, vec![Event::WindowFocused(false)]].concat(), NONE);
        w.draw([vec![Event::WindowFocused(true)], after].concat(), NONE);
        burst(&mut w, Vec::new());
        ends(&mut w);
        // (Delete behind Tab was the next name's.)
        assert_eq!((w.names().len(), super::trashed::held(&w)), (4, (0, 0)), "{tag}");
        let has = w.app.ctx.memory(|m| m.focused()) == Some(rename::id(w.app.tabs.pane().id()));
        assert!(has, "{tag}: Tab did not lead out of the names");
    }
    // Tab, whose frame is before the one in which the window hears that the keyboard has gone: it gives the name.
    let mut w = window("tab-before-away");
    w.press(NONE, Key::F2);
    w.draw([vec![text("x")], tapped(Key::Tab, NONE), vec![Event::WindowFocused(false)]].concat(), NONE);
    burst(&mut w, Vec::new());
    ends(&mut w);
    assert!(w.home.join("x.txt").exists() && !w.home.join("a.txt").exists());
    assert!(w.app.tabs.pane().renaming.as_ref().is_some_and(|name| name.path.ends_with("b.txt")));
}

/// Until a job has made this folder, without a frame of the window.
fn until_made(folder: &Path) {
    let end = Instant::now() + Duration::from_secs(5);
    while !folder.is_dir() {
        assert!(Instant::now() < end, "never made: {folder:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// Two New folders with selection, each of an item that is gone by the time it is moved.
#[test]
fn two_jobs_that_make_what_is_to_be_named_ask_one_after_the_other() {
    let mut w = window("two-questions");
    for (name, folder) in [("a.txt", "New folder"), ("c.txt", "New folder 2")] {
        select(&mut w, &[name]);
        fs::remove_file(w.home.join(name)).unwrap();
        w.app.run(Cmd::NewFolderWithSelection);
        // (Made and listed, and no frame yet: the second is begun before the first comes to ask.)
        until_made(&w.home.join(folder));
        lists_again(&mut w);
    }
    let asking = |app: &App| app.jobs.iter().filter(|row| row.asks().is_some()).count();
    until(&mut w, "both ask", |app| asking(app) == 2);
    let mut asked = Vec::new();
    for left in [1, 0] {
        super::ops::asks(&mut w);
        let Some(sheets::Sheet::Asked(sheet)) = &w.app.sheet else { panic!("another sheet") };
        asked.push(sheet.job);
        w.press(NONE, Key::Escape);
        until(&mut w, "it is answered", |app| app.running() == left);
    }
    assert!(asked[0] != asked[1] && w.app.sheet.is_none());
}

// Ctrl+W deletes a word in a name's field: typed for a name that does not come it is dropped like the rest.
#[test]
fn ctrl_w_typed_for_a_name_that_does_not_come_closes_no_tab() {
    for tabs in [1, 2] {
        let mut w = window(&format!("blind-ctrl-w-{tabs}"));
        if tabs == 2 {
            w.run(Cmd::NewTab);
        }
        w.app.tabs.pane_mut().select_none();
        w.draw(Vec::new(), NONE);
        w.draw(tapped(Key::F2, NONE), NONE);
        w.draw(tapped(Key::W, CTRL), CTRL);
        let closes = |w: &Window| w.asked.iter().any(|asked| matches!(asked, ViewportCommand::Close));
        assert_eq!((w.app.tabs.len(), closes(&w)), (tabs, false));
        w.draw(Vec::new(), NONE);
        assert_eq!((w.app.tabs.len(), closes(&w)), (tabs, false));
        assert_eq!(said(&w), "Nothing is selected to rename: what was typed for the name is dropped · pause, click or press Escape");
        // The run has ended: Ctrl+W is the tab's again, and nothing is said any more of how to end it.
        paused(&mut w);
        w.draw(Vec::new(), NONE);
        assert_eq!(said(&w), "Nothing is selected to rename: what was typed for the name is dropped");
        w.draw(tapped(Key::W, CTRL), CTRL);
        assert!(closes(&w) || w.app.tabs.len() < tabs);
    }
}

/// Chains of what a user does at random, typed ahead of the program: keys, presses of the pointer, the window losing
/// the keyboard, jobs that end at once, late, refused or never, files removed and renamed from outside; in the list,
/// the icons and the columns, with one pane and two, and a bookmark's name. Whatever the chain: nothing is in the
/// Trash, opened, moved or lost, and no name has a letter that was not typed for its item.
mod chains {
    use super::*;
    use crate::ui::open::Desktop;
    use std::collections::{HashMap, HashSet};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

    /// Every name asked for has a letter of its own, which no name has that the program gives: a name says for whom it
    /// was typed.
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMOPQRSTUVWXYZ";

    /// What a name is typed for.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Thing {
        /// What has this inode.
        Item(u64),
        /// What the so-manieth New folder or New file makes.
        Made(usize),
        /// The bookmark.
        Mark,
        /// One thing, which the chain cannot say: only that no other thing has this name's letter too.
        One,
        /// Nothing: what is typed is dropped.
        Nothing,
    }

    /// Whose the keys are, as the rule of `ui/keys.rs` has it for a user who does not wait for the window.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Mode {
        /// No name is asked for: keys are commands, and the chain types only those that do no harm.
        Commands,
        /// The keys are for the name of this.
        Name(Thing),
        /// After Tab with nothing next: what follows is nobody's; F2, typed first, asks for this one's name again.
        Nobody(Option<Thing>),
        /// What is typed is dropped until a pause, a press or Escape.
        Dropped,
        /// The chain cannot say: until a pause, a press or Escape it types nothing that could do harm.
        Unsure,
    }

    struct Model {
        mode: Mode,
        /// Whom each letter is for.
        meant: Vec<Thing>,
        /// A key was typed since the name was asked for.
        typed: bool,
        /// The last key typed was the name's own letter: so it is not empty, nor as it was.
        lettered: bool,
        /// What F2 would name, where that does not depend on what is still on its way.
        focus: Option<Thing>,
        /// The inode of each thing made, once it is there.
        made: Vec<Option<u64>>,
        /// What New folder with selection was to move.
        moved: HashSet<u64>,
        /// What the chain itself removed.
        removed: HashSet<u64>,
    }

    impl Model {
        /// A new name is asked for, or what is typed from here on is another matter: it has a letter of its own.
        fn letter(&mut self, mode: Mode) {
            self.meant.push(match mode {
                Mode::Name(thing) => thing,
                _ => Thing::Nothing,
            });
            (self.mode, self.typed, self.lettered) = (mode, false, false);
        }

        fn own(&self) -> String {
            (LETTERS[self.meant.len() - 1] as char).to_string()
        }

        /// A key that a name's field keeps is typed: nobody's, it begins a run that is dropped.
        fn types(&mut self) {
            if matches!(self.mode, Mode::Nobody(_)) {
                self.letter(Mode::Dropped);
            }
            (self.typed, self.lettered, self.focus) = (true, false, None);
        }
    }

    fn ino(path: &Path) -> Option<u64> {
        fs::symlink_metadata(path).ok().map(|meta| meta.ino())
    }

    /// What is listed is what there is: no row moves before the next press.
    fn all_listed(w: &Window) -> bool {
        let listed = |pane: &Pane| pane.entries().iter().all(|e| e.path.symlink_metadata().is_ok()) && pane.place().folder().and_then(|folder| fs::read_dir(folder).ok()).is_some_and(|all| all.count() == pane.entries().len());
        w.app.tabs.shown().panes.iter().all(listed)
    }

    /// Nothing is on its way: what is listed and selected is what the next key meets.
    fn quiet(w: &Window) -> bool {
        let waiting = w.app.keys.standin.as_ref().is_some_and(|(_, waiting)| !waiting.is_empty());
        let app = &w.app;
        !waiting && app.running() == 0 && !app.keys_left() && app.keys.for_name.is_empty() && app.to_rename.is_none() && app.tabs.shown().panes.iter().all(|pane| !pane.loading()) && all_listed(w)
    }

    /// The one item selected in the pane with the focus.
    fn selected(w: &Window) -> Option<Thing> {
        match &w.app.tabs.pane().selected_paths()[..] {
            [one] => ino(one).map(Thing::Item),
            _ => None,
        }
    }

    /// The name whose field has the keyboard, and where the field is.
    fn field(w: &Window) -> Option<(Thing, Rect)> {
        let ctx = &w.app.ctx;
        let focused = ctx.memory(|m| m.focused())?;
        let rect = ctx.read_response(focused)?.rect;
        if focused == sidebar::field_id() {
            return w.app.sidebar.renaming.as_ref().map(|_| (Thing::Mark, rect));
        }
        let part = w.app.tabs.shown().panes.iter().flat_map(Pane::all).find(|part| focused == rename::id(part.id()))?;
        let name = part.renaming.as_ref().filter(|name| name.job.is_none())?;
        Some((Thing::Item(ino(&name.path)?), rect))
    }

    /// A key is still on its way: waiting for a name, or for its frame.
    fn on_its_way(w: &Window) -> bool {
        !w.app.keys.for_name.is_empty() || w.app.keys_left()
    }

    /// A name that is typed and waits, wherever: F2 and New folder lead to it.
    fn waits(w: &Window) -> bool {
        w.app.sidebar.renaming.is_some() || w.app.tabs.shown().panes.iter().flat_map(Pane::all).any(|part| part.renaming.as_ref().is_some_and(|name| name.job.is_none()))
    }

    /// The name that waits was refused, and an Escape is in this batch, which closes its field.
    fn refused_and_left(w: &Window, batch: &[Event]) -> bool {
        let escape = batch.iter().any(|event| matches!(event, Event::Key { key: Key::Escape, .. }));
        escape && w.app.tabs.pane().renaming.as_ref().is_some_and(|name| name.error.is_some())
    }

    /// No time passes for the keys, but where the chain says so: the five seconds of a job and the second of a run
    /// that is dropped begin in an hour, however long a step takes on a machine that is busy.
    fn no_time(w: &mut Window) {
        let later = Instant::now() + Duration::from_secs(3600);
        if let Some(clock) = w.app.keys.clock.as_mut() {
            clock.due.iter_mut().for_each(|due| due.since = later);
            clock.dropped.iter_mut().chain(clock.missed.iter_mut().map(|(at, _)| at)).for_each(|at| *at = later);
        }
    }

    /// Six seconds pass for all that is on its way.
    fn long_awaited(w: &mut Window) {
        // (Frame by frame: once the keys that began it have come.)
        all_come(w);
        if LOOSE.get() != 0 {
            w.draw(Vec::new(), NONE);
        }
        let ago = Instant::now().checked_sub(Duration::from_secs(6)).unwrap();
        w.app.keys.clock.as_mut().unwrap().due.iter_mut().for_each(|due| due.since = ago);
    }

    /// What a job asks is left unanswered: the sheet is closed. (No time passes for the keys meanwhile either.)
    fn unasked(w: &mut Window) {
        for _ in 0..3 {
            no_time(w);
            if w.app.sheet.is_some() {
                w.time += 1.0;
                w.draw(Vec::new(), NONE);
                w.press(NONE, Key::Escape);
            }
        }
    }

    fn step(w: &mut Window, events: Vec<Event>) {
        no_time(w);
        come(w, events);
    }

    /// From this seed on a chain goes frame by frame: keys come in one frame and the chain goes on after none, one
    /// or two more, whatever is still on its way. What is listed comes late, or in just the frame that the chain says;
    /// the jobs that the test holds end between any two frames. And the chain has the steps that need that: keys in
    /// one frame behind a press, behind the release of a click in a name's field, behind Escape; two things made that
    /// end in either order; what was made listed late; Undo while the next name is typed; the path, the filter, a tab.
    pub(super) const FRAMES: u64 = 200_000;

    thread_local! {
        /// The chain of this thread goes frame by frame: its own source of chance for how many frames; 0 if not.
        static LOOSE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        /// Where such a chain puts a listing that is to come in the next frame.
        static LISTS: std::cell::RefCell<Option<std::sync::mpsc::Sender<worker::Reply>>> = const { std::cell::RefCell::new(None) };
        /// While this is set, the worker's answers do not come to it.
        static UNHEARD: std::cell::RefCell<Arc<AtomicBool>> = std::cell::RefCell::default();
        /// What the chain of this thread has done so far, for one that panics.
        static SAID: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    }

    /// The next frame hears how the folder is now.
    fn listed_now(w: &Window) {
        let pane = w.app.tabs.pane();
        let replies = worker::answer(Req::List(pane.id(), Place::Folder(w.home.clone()), pane.order()), &w.app.roots);
        LISTS.with_borrow(|lists| replies.into_iter().for_each(|reply| drop(lists.as_ref().unwrap().send(reply))));
    }

    /// The worker's own listings come late in such a chain, each by another while: some frames, or many.
    fn lists_late(w: &mut Window) {
        static NTH: AtomicU64 = AtomicU64::new(0);
        let late = |req: Req, roots: &Roots| {
            if matches!(req, Req::List(..)) {
                let nth = NTH.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis([20, 200, 60, 120][nth as usize % 4]));
            }
            worker::answer(req, roots)
        };
        let (requests, replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), late);
        let (to, all) = std::sync::mpsc::channel();
        LISTS.set(Some(to.clone()));
        let unheard = Arc::<AtomicBool>::default();
        UNHEARD.set(unheard.clone());
        std::thread::spawn(move || {
            replies.into_iter().all(|reply| {
                while unheard.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                to.send(reply).is_ok()
            })
        });
        (w.app.requests, w.app.replies) = (requests, all);
    }

    /// The events come: all in one frame, each key let go before the next. Then as many frames as the window asks
    /// for; or, frame by frame, up to two.
    fn come(w: &mut Window, events: Vec<Event>) {
        let loose = LOOSE.get();
        if loose == 0 {
            return burst(w, events);
        }
        let (mut all, mut down) = (Vec::new(), None);
        for event in events {
            if let Event::Key { key, modifiers, .. } = event {
                all.extend(down.replace(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }));
            }
            all.push(event);
        }
        all.extend(down);
        let mut rng = Rng(loose);
        for frame in 0..=rng.next(3) {
            if rng.next(5) == 0 {
                listed_now(w);
            }
            w.draw(if frame == 0 { std::mem::take(&mut all) } else { Vec::new() }, NONE);
        }
        LOOSE.set(rng.0 | 1);
    }

    /// Frames until each key has come, before something that the chain does without a key. (What waits for a name does on.)
    fn all_come(w: &mut Window) {
        for _ in 0..50 {
            if LOOSE.get() == 0 || !w.app.keys_left() {
                break;
            }
            no_time(w);
            w.draw(Vec::new(), NONE);
        }
    }

    /// Where an item is in a pane, to be pressed.
    fn at_item(w: &Window, pane: usize, name: &str) -> Option<egui::Pos2> {
        let within = w.app.panes.get(pane)?;
        let found = w.labels.iter().find(|(label, rect)| (label == name || label.starts_with(&format!("{name}, "))) && within.contains(rect.center()))?.1;
        Some(pos2(found.left() + (found.width() / 2.0).min(30.0), found.center().y))
    }

    /// The job that makes the so-manieth thing, if the test still holds it.
    fn making(w: &Window, holds: &[(usize, u64)], k: usize) -> Option<u64> {
        holds.iter().find(|(made, id)| *made == k && w.app.jobs.iter().any(|row| row.job.id == *id)).map(|(_, id)| *id)
    }

    /// A job asks something, and its question is not shown: it waits for a name to be given or left.
    fn asks_in_vain(w: &Window) -> bool {
        w.app.sheet.is_none() && w.app.jobs.iter().any(|row| row.asks().is_some())
    }

    /// Frames until a job that the test let go has ended, and the one that fills what it made: whatever they ask is
    /// left unanswered.
    fn let_go(w: &mut Window, id: u64) {
        let mut waits = 0;
        for _ in 0..2000 {
            no_time(w);
            w.draw(Vec::new(), NONE);
            if w.app.sheet.is_some() {
                w.time += 1.0;
                w.draw(Vec::new(), NONE);
                w.press(NONE, Key::Escape);
            }
            if w.app.jobs.iter().all(|row| row.job.id != id && (row.job.paused() || !row.names())) {
                break;
            }
            // (What the one that fills it asks does not come while a name is typed or another thing is to be named,
            // `App::names`: it waits for that, and the chain goes on.)
            waits = if asks_in_vain(w) { waits + 1 } else { 0 };
            if waits > 10 && w.app.jobs.iter().all(|row| row.job.id != id) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if LOOSE.get() != 0 {
            return; // what it made need not be listed yet
        }
        w.settle();
        w.draw(Vec::new(), NONE);
    }

    /// A job that gives a name, held by the test, ends: as the window does it for a real one, what it made is selected
    /// where nothing was chosen since it began.
    fn given(w: &mut Window, id: u64, from: &Path, to: PathBuf, since: u64) -> bool {
        if fs::rename(from, &to).is_err() {
            w.app.rename_ended(id, &Done { refused: Some("gone".into()), ..Default::default() });
            return false;
        }
        let folder = Place::Folder(w.home.clone());
        for pane in w.app.tabs.panes_mut() {
            if let Some(column) = pane.column(&folder).filter(|column| column.choice() <= since) {
                column.select_paths(std::slice::from_ref(&to));
            }
        }
        w.app.rename_ended(id, &Done { made: vec![to], ..Default::default() });
        true
    }

    /// From this seed on a chain also does what came with the list's row as one thing, the folder's own menu under the
    /// rows and the New folder button: the other button on an item (in the list anywhere in its row) and Escape for its
    /// menu; a press in a row beside the name; either of them with its release in the same frame; a press, of either
    /// button, on the room under the last row; a press on the New folder button with the name's first letter behind
    /// it. The chains before it are as they were, step by step.
    pub(super) const ROWS: u64 = 100_000;
    const NEW_FOLDER: &str = "New folder (Ctrl+Shift+N)";

    /// A press and its release, in two frames; frame by frame with nothing waited for.
    fn click(w: &mut Window, at: egui::Pos2, button: PointerButton) {
        if LOOSE.get() == 0 {
            w.click_at(at, button, NONE);
            // (Frames follow at once while keys are left: this click is done a second before the next one comes.)
            if w.app.keys_left() {
                burst(w, Vec::new());
                w.time += 1.0;
            }
            return;
        }
        w.button(at, button, true, NONE);
        w.button(at, button, false, NONE);
        come(w, Vec::new());
        all_come(w);
        w.time += 1.0; // the next is no double click
    }

    /// A press and its release, and what is typed behind it, in one frame.
    fn press(w: &mut Window, at: egui::Pos2, button: PointerButton, behind: Vec<Event>) {
        no_time(w);
        let mut events = vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed: true, modifiers: NONE }, Event::PointerButton { pos: at, button, pressed: false, modifiers: NONE }];
        events.extend(behind);
        come(w, events);
        all_come(w);
        w.time += 1.0; // the next is no double click
    }

    /// Escape for a menu that a press opened: it closes that and does no more, and what the press selected is still
    /// what is selected (Escape did not reach the list, and no job that ended meanwhile chose otherwise). Else what
    /// is wrong.
    fn escape_closes(w: &mut Window) -> Option<&'static str> {
        if !w.menu_open() {
            step(w, vec![key(Key::Escape, NONE)]);
            return None;
        }
        let selected = w.app.tabs.pane().selected_paths();
        step(w, vec![key(Key::Escape, NONE)]);
        w.draw(Vec::new(), NONE); // (a press in the very frame after the menu would still be one on it)
        // (Nor what was listed still and is gone.)
        let there = selected.iter().all(|path| path.symlink_metadata().is_ok());
        match () {
            _ if w.menu_open() => Some("Escape left the menu open"),
            _ if on_its_way(w) => Some("the menu's Escape left a key on its way"),
            // (What a job's end lists meanwhile is another matter: only what is there to compare.)
            _ if there && w.app.sheet.is_none() && quiet(w) && w.app.tabs.pane().selected_paths() != selected => Some("what the press selected is not what is selected once its menu is closed"),
            _ => None,
        }
    }

    pub(super) fn chain(seed: u64) -> Result<(), String> {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (rows, frames) = (seed >= ROWS, seed >= FRAMES);
        LOOSE.set(0);
        let mut w = Window::new(&format!("chain-{seed}"), &[]);
        for name in ["b", "c", "d", "e"] {
            fs::write(w.home.join(format!("{name}.txt")), name).unwrap();
        }
        // What stands in for a job that makes something and takes its time. (Out of the chain's reach: with its source
        // moved away it would ask, and of two such questions each waits for the other job's name, `App::names`.)
        let many = w.home.parent().unwrap().join("many");
        fs::create_dir(&many).unwrap();
        for n in 0..300 {
            fs::write(many.join(n.to_string()), "").unwrap();
        }
        lists(&mut w, &["sub", "a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
        let opened: Arc<Mutex<Vec<String>>> = Arc::default();
        let asked = opened.clone();
        w.app.opening.desktop = Desktop { ask: Arc::new(move |ask| {
            asked.lock().unwrap().push(format!("{ask:?}"));
            Ok(None)
        }), apps_for: |_| Default::default(), look_up: |_| None };
        // In a third of the chains the jobs are real and end when they do; in the others the test holds them.
        let real = seed.is_multiple_of(3);
        if !real {
            w.app.keys.standin = Some((0, Vec::new()));
        }
        let view = [View::List, View::Icons, View::Columns][(seed / 3 % 3) as usize];
        w.run(Cmd::SetView(view));
        let two = seed % 4 == 1 && view != View::Columns;
        if two {
            w.run(Cmd::Split);
            w.run(Cmd::OtherPane);
        }
        let marked = seed % 5 == 2;
        if marked {
            w.app.ask(Req::Bookmarks(worker::Edit::Add(w.home.join("sub"))));
            w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
        }
        let first = rng.next(6);
        w.app.tabs.pane_mut().click(first, Default::default());
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        let initial: HashMap<u64, String> = fs::read_dir(&w.home).unwrap().flatten().map(|e| (e.metadata().unwrap().ino(), e.file_name().to_string_lossy().into_owned())).collect();
        if frames {
            lists_late(&mut w);
            LOOSE.set(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
        }
        let mut m = Model { mode: Mode::Commands, meant: Vec::new(), typed: false, lettered: false, focus: None, made: Vec::new(), moved: HashSet::new(), removed: HashSet::new() };
        // The jobs that make things and are held: which thing, and the job.
        let mut holds: Vec<(usize, u64)> = Vec::new();
        let mut read_only = false;
        let mut batch: Vec<Event> = Vec::new();
        let typed = |w: &mut Window, batch: &mut Vec<Event>, events: Vec<Event>, together: bool| {
            batch.extend(events);
            if !together {
                step(w, std::mem::take(batch));
            }
        };
        // What was chosen last when each job that the test holds was given its name.
        let mut since: HashMap<u64, u64> = HashMap::new();
        let (mut chosen_before, mut pressed) = (crate::pane::last_choice(), false);
        let mut said: Vec<String> = Vec::new();
        let mods = |w: &Window, mode: u32| fs::set_permissions(&w.home, PermissionsExt::from_mode(mode)).unwrap();
        for _ in 0..(8 + rng.next(14)) {
            if m.meant.len() + 2 >= LETTERS.len() {
                break;
            }
            // (A sheet has the keys and the pointer: nothing of a chain is done under one.)
            unasked(&mut w);
            let naming = !matches!(m.mode, Mode::Commands | Mode::Unsure);
            // While a name is typed, mostly what one types for a name; else anything.
            const TYPING: [usize; 22] = [0, 0, 0, 0, 0, 7, 7, 9, 10, 10, 10, 16, 16, 16, 19, 20, 21, 22, 22, 23, 24, 24];
            let what = if naming && rng.next(10) < 7 { TYPING[rng.next(TYPING.len())] } else { rng.next(if frames { 78 } else if rows { 58 } else { 48 }) };
            // Frame by frame the jobs that the test holds end at any time, also between a key and the frame after it.
            let held = w.app.keys.standin.as_ref().is_some_and(|(_, waiting)| !waiting.is_empty()) || (0..m.made.len()).any(|k| making(&w, &holds, k).is_some());
            let what = if frames && !real && held && rng.next(4) == 0 { 40 + rng.next(3) } else { what };
            SAID.set(said.join(", "));
            // Keys come alone or several in one frame, ahead of what the window makes of them; before anything
            // else, and before the chain looks at the window, they have all come.
            if !matches!(what, 0..=12 | 15..=27) && !batch.is_empty() {
                step(&mut w, std::mem::take(&mut batch));
                unasked(&mut w);
            }
            // (A name that a press gave was given before the press chose anything.)
            let chosen_last = crate::pane::last_choice();
            for (id, ..) in w.app.keys.standin.iter().flat_map(|(_, waiting)| waiting) {
                since.entry(*id).or_insert(if pressed { chosen_before } else { chosen_last });
            }
            (chosen_before, pressed) = (chosen_last, false);
            let still = batch.is_empty() && quiet(&w);
            match what {
                // The name's own letter.
                0..=6 if naming => {
                    m.types();
                    m.lettered = true;
                    said.push(format!("“{}”", m.own()));
                    typed(&mut w, &mut batch, vec![text(&m.own())], rng.next(2) == 0);
                }
                // A letter among commands: it finds an item by its name, at the most.
                0..=1 if m.mode == Mode::Commands => {
                    m.letter(Mode::Commands);
                    m.focus = None;
                    said.push(format!("“{}” among commands", m.own()));
                    typed(&mut w, &mut batch, vec![text(&m.own())], rng.next(2) == 0);
                }
                // Tab and Shift+Tab, Enter: with the name's letter before it, unless the name is left as it was.
                what @ 7..=12 if naming => {
                    let by = if what == 9 { -1 } else { 1 };
                    let enter = what >= 10;
                    let mut events = Vec::new();
                    if m.typed && !m.lettered && matches!(m.mode, Mode::Name(_)) {
                        events.push(text(&m.own()));
                        m.lettered = true;
                    }
                    said.push(format!("{}{}", if events.is_empty() { "" } else { "its letter and " }, if enter { "Enter" } else if by > 0 { "Tab" } else { "Shift+Tab" }));
                    events.push(key(if enter { Key::Enter } else { Key::Tab }, if by < 0 { SHIFT } else { NONE }));
                    // Who is next, where nothing is on its way and the field is there.
                    let here = field(&w).filter(|_| still).map(|(thing, _)| thing);
                    let next = |w: &Window, of: u64| {
                        let entries = w.app.tabs.pane().entries();
                        let at = entries.iter().position(|e| ino(&e.path) == Some(of))?;
                        at.checked_add_signed(by).and_then(|next| entries.get(next)).and_then(|e| ino(&e.path))
                    };
                    // F2 straight behind Enter is typed while the name is still being given: it is for that item,
                    // wherever its new name puts it, or for none if that is out of the list. (Later, with nothing
                    // pending, F2 is for what is selected, which the chain can say only where it can see it.)
                    let mut given = None;
                    m.focus = None;
                    match m.mode {
                        Mode::Name(Thing::Mark) => m.mode = if enter { Mode::Commands } else { Mode::Unsure },
                        Mode::Name(thing) if enter => (m.mode, given) = (Mode::Commands, Some(thing)),
                        Mode::Name(thing) => match here {
                            Some(Thing::Item(of)) => match next(&w, of) {
                                Some(next) => m.letter(Mode::Name(Thing::Item(next))),
                                None => {
                                    m.letter(Mode::Nobody(Some(thing)));
                                    m.focus = None;
                                }
                            },
                            _ => m.letter(Mode::Name(Thing::One)),
                        },
                        Mode::Nobody(_) => m.letter(Mode::Dropped),
                        _ => {}
                    }
                    // F2 straight after it, every other time: for the same item again, or after Tab for the next.
                    let again = match m.mode {
                        Mode::Commands => given,
                        Mode::Name(thing) | Mode::Nobody(Some(thing)) => Some(thing),
                        _ => None,
                    };
                    if let Some(thing) = again.filter(|thing| *thing != Thing::Mark && rng.next(2) == 0) {
                        said.push("F2".into());
                        m.letter(Mode::Name(thing));
                        events.push(key(Key::F2, NONE));
                    }
                    typed(&mut w, &mut batch, events, rng.next(2) == 0);
                }
                // A name that is taken, and Enter or Tab: refused at once.
                what @ 13..=14 => {
                    let Some((Thing::Item(of), _)) = field(&w).filter(|_| quiet(&w) && matches!(m.mode, Mode::Name(Thing::Item(_)))) else { continue };
                    let Some(other) = w.app.tabs.pane().entries().iter().find(|e| ino(&e.path) != Some(of) && !e.name.as_encoded_bytes().iter().any(|b| LETTERS.contains(b))).map(|e| e.name.to_string_lossy().into_owned()) else { continue };
                    said.push(format!("the name of “{other}”, which is taken, and {}", if what == 13 { "Enter" } else { "Tab" }));
                    m.letter(Mode::Dropped);
                    m.focus = None;
                    let given = vec![key(Key::A, CTRL), text(&other), key(if what == 13 { Key::Enter } else { Key::Tab }, NONE)];
                    if !frames || rng.next(2) == 0 {
                        step(&mut w, given);
                        continue;
                    }
                    // And Escape a moment later, in one frame with what is asked for next: New folder by its key, or
                    // the same name again.
                    step(&mut w, given);
                    let next = if real {
                        said.push("Escape and Ctrl+Shift+N".into());
                        m.letter(Mode::Name(Thing::Made(m.made.len())));
                        m.made.push(None);
                        key(Key::N, CTRL_SHIFT)
                    } else {
                        said.push("Escape and F2".into());
                        m.letter(Mode::Name(Thing::Item(of)));
                        key(Key::F2, NONE)
                    };
                    come(&mut w, vec![key(Key::Escape, NONE), next]);
                }
                15 => {
                    said.push("Escape".into());
                    (m.mode, m.focus) = (Mode::Commands, None);
                    typed(&mut w, &mut batch, vec![key(Key::Escape, NONE)], rng.next(2) == 0);
                }
                // The keys that a name's field keeps, and the list would take for commands.
                what @ 16..=23 if naming => {
                    let other = rng.next(2) == 0;
                    let (name, event) = match what {
                        16..=18 => ("Delete", key(Key::Delete, NONE)),
                        19 => ("Backspace", key(Key::Backspace, NONE)),
                        20 if other => ("Home", key(Key::Home, NONE)),
                        20 => ("End", key(Key::End, NONE)),
                        21 if other => ("Ctrl+A", key(Key::A, CTRL)),
                        21 => ("Ctrl+Z", key(Key::Z, CTRL)),
                        22 => ("Down", key(Key::ArrowDown, NONE)),
                        _ => ("Space", key(Key::Space, NONE)),
                    };
                    said.push(name.into());
                    m.types();
                    // (Down is nothing to a name's field, and where the keys are nobody's it is a command that ends
                    // the run: what follows it is the name's only where the field can be seen.)
                    // (And it leaves a name that was refused.)
                    let refused = w.app.tabs.pane().renaming.as_ref().is_some_and(|name| name.error.is_some());
                    if what == 22 && !(still && field(&w).is_some() && !refused) {
                        m.letter(Mode::Unsure);
                    }
                    typed(&mut w, &mut batch, if what == 23 { vec![event, text(" ")] } else { vec![event] }, rng.next(2) == 0);
                }
                // An arrow in the list.
                16..=17 if m.mode == Mode::Commands && still => {
                    said.push("an arrow in the list".into());
                    m.focus = None;
                    step(&mut w, vec![key(if rng.next(2) == 0 { Key::ArrowDown } else { Key::ArrowUp }, NONE)]);
                }
                // F2: in a name's field, or while one is awaited, for the same one again; after Tab with nothing next
                // for the one before; among commands for what is selected, where that is sure.
                24..=27 => {
                    let mode = match m.mode {
                        Mode::Dropped => Mode::Dropped,
                        // (An untyped bookmark's name gives way to an item's.)
                        Mode::Name(Thing::Mark) if !m.lettered => continue,
                        Mode::Name(thing) => Mode::Name(thing),
                        // (After Tab with nothing next: where the item can be seen to be selected.)
                        Mode::Nobody(Some(thing)) if still && selected(&w) == Some(thing) => Mode::Name(thing),
                        Mode::Nobody(Some(_)) => continue,
                        // (Not for what New folder with selection is moving away: F2 then finds nothing to name.)
                        Mode::Commands => match m.focus.or_else(|| selected(&w).filter(|_| still && !waits(&w))).filter(|thing| !matches!(thing, Thing::Item(of) if m.moved.contains(of))) {
                            Some(thing) => Mode::Name(thing),
                            // It promises a field also where nothing is selected: what is typed for it is dropped.
                            None if frames && still && !waits(&w) && w.app.tabs.pane().selected().is_empty() => Mode::Name(Thing::Nothing),
                            None => continue,
                        },
                        Mode::Nobody(None) | Mode::Unsure => continue,
                    };
                    said.push("F2".into());
                    if mode != Mode::Dropped {
                        m.letter(mode);
                    }
                    // Frame by frame, now and then its item is removed from outside, and the listing knows in the
                    // frame after the one that F2 came in: what is typed for the name is dropped.
                    let its = match mode {
                        Mode::Name(Thing::Item(of)) if frames && still && !read_only && !waits(&w) => w.app.tabs.pane().entries().iter().map(|e| e.path.clone()).find(|path| ino(path) == Some(of) && path.is_file()),
                        _ => None,
                    };
                    if let Some(path) = its.filter(|_| rng.next(4) == 0) {
                        no_time(&mut w);
                        w.draw(vec![key(Key::F2, NONE), Event::Key { key: Key::F2, physical_key: None, pressed: false, repeat: false, modifiers: NONE }], NONE);
                        said.push("its item is removed from outside".into());
                        m.removed.extend(ino(&path));
                        fs::remove_file(&path).unwrap();
                        m.letter(Mode::Dropped);
                        m.focus = None;
                        listed_now(&w);
                        step(&mut w, Vec::new());
                        continue;
                    }
                    typed(&mut w, &mut batch, vec![key(Key::F2, NONE)], rng.next(2) == 0);
                }
                // New folder, New file, New folder with selection: among commands.
                // (Frame by frame also a second one while the first is made: after a click beside the items.)
                what @ (28..=31 | 72..=77) if (m.mode == Mode::Commands || what >= 72 && matches!(m.mode, Mode::Name(Thing::Made(_)))) && (!waits(&w) || frames && real && what == 28 && refused_and_left(&w, &batch)) => {
                    if what >= 72 {
                        let Some(at) = w.app.panes.get(w.app.tabs.shown().focused).map(|pane| if view == View::Columns { pane.left_bottom() + vec2(60.0, -40.0) } else { pane.center() + vec2(0.0, 150.0) }) else { continue };
                        said.push("a click beside the items".into());
                        click(&mut w, at, PointerButton::Primary);
                        m.mode = Mode::Commands;
                        if waits(&w) {
                            continue;
                        }
                    }
                    let with = what == 30 && !w.app.tabs.pane().selected().is_empty();
                    let file = what == 31;
                    let k = m.made.len();
                    if frames && real && what == 28 {
                        said.push("Ctrl+Shift+N".into());
                        m.made.push(None);
                        m.letter(Mode::Name(Thing::Made(k)));
                        m.focus = None;
                        m.types();
                        m.lettered = true;
                        said.push(format!("“{}”", m.own()));
                        typed(&mut w, &mut batch, vec![key(Key::N, CTRL_SHIFT), text(&m.own())], rng.next(2) == 0);
                        continue;
                    }
                    all_come(&mut w);
                    let chosen: Vec<PathBuf> = w.app.tabs.pane().selected_paths(); // (those keys may have chosen another)
                    let jobs = w.app.jobs.len();
                    let id = if real {
                        w.app.run(if with { Cmd::NewFolderWithSelection } else if file { Cmd::NewFile(None) } else { Cmd::NewFolder });
                        w.app.jobs.get(jobs).map(|row| row.job.id)
                    } else {
                        // A copy that is paused stands in for it, begun as New folder begins its own.
                        let (from, base) = (many.clone(), format!("made{}", "x".repeat(k + 1)));
                        let id = w.app.make(|n| crate::names::fresh(&base, n), |path| crate::ops::Op::Copy(vec![(from, path)]));
                        if let Some(row) = w.app.jobs.iter_mut().find(|row| Some(row.job.id) == id) {
                            row.job.set_paused(true);
                            (row.makes_in, row.fill) = (Some(w.home.clone()), if with { chosen.clone() } else { Vec::new() });
                        }
                        id
                    };
                    let Some(id) = id else { continue };
                    said.push(if with { "New folder with selection" } else if file { "New file" } else { "New folder" }.into());
                    if with {
                        m.moved.extend(chosen.iter().filter_map(|path| ino(path)));
                    }
                    m.made.push(None);
                    holds.push((k, id));
                    m.letter(Mode::Name(Thing::Made(k)));
                    m.focus = None;
                    // With real jobs its first letter comes before anything can be known of the job.
                    if real {
                        m.types();
                        m.lettered = true;
                        said.push(format!("“{}”", m.own()));
                        step(&mut w, vec![text(&m.own())]);
                    } else {
                        step(&mut w, Vec::new());
                    }
                }
                // A press on an item, in either pane.
                32..=34 => {
                    let pane = if two { rng.next(2) } else { w.app.tabs.shown().focused };
                    let entries = w.app.tabs.shown().panes[pane].entries();
                    // (Not a folder in the columns: its own column would have the focus.)
                    let files: Vec<(String, PathBuf)> = entries.iter().filter(|e| view != View::Columns || e.path.is_file()).map(|e| (e.name.to_string_lossy().into_owned(), e.path.clone())).collect();
                    if files.is_empty() {
                        continue;
                    }
                    let (name, path) = files[rng.next(files.len())].clone();
                    let Some(at) = at_item(&w, pane, &name) else { continue };
                    // (In the list all of the row is the item's: far right of its name too.)
                    let beside = rows && view == View::List && rng.next(2) == 0;
                    let at = if beside { pos2(w.app.panes[pane].right() - 30.0, at.y) } else { at };
                    // Where its name is a field, the press is one into that.
                    let fields = w.app.tabs.shown().panes.iter().flat_map(Pane::all).filter(|part| part.renaming.as_ref().is_some_and(|name| name.job.is_none() && name.path == path));
                    let into = fields.filter_map(|part| w.app.ctx.read_response(rename::id(part.id()))).any(|field| field.interact_rect.contains(at));
                    // (A key still on its way to the field could give the name before the press comes.)
                    if into && on_its_way(&w) {
                        continue;
                    }
                    // (The press and its release in two frames, or both in one: a frame can take longer than a click.)
                    let at_once = rows && !into && rng.next(2) == 0;
                    said.push(format!("a click {} “{name}”{}{}", if beside { "in the row of" } else { "on" }, if into { ", into its name's field" } else { "" }, if at_once { ", all in one frame" } else { "" }));
                    no_time(&mut w);
                    // Frame by frame, F2 and the name's letter behind the press in its frame: where no name waits
                    // and no job is giving this item another.
                    let sure = !waits(&w) && !w.app.keys.standin.iter().flat_map(|(_, waiting)| waiting).any(|(_, from, _)| *from == path) && w.app.jobs.iter().all(|row| row.names());
                    if frames && at_once && sure && all_listed(&w) && !(real && w.app.running() > 0) && rng.next(2) == 0 && let Some(thing) = ino(&path).map(Thing::Item) {
                        m.letter(Mode::Name(thing));
                        m.focus = None;
                        m.types();
                        m.lettered = true;
                        said.push(format!("F2 and “{}” behind it", m.own()));
                        let behind = vec![key(Key::F2, NONE), text(&m.own())];
                        if still && selected(&w).is_some() && rng.next(2) == 0 {
                            // And before it, in that frame too, a name that is emptied, which the press cannot give.
                            said.push("F2, F2 and Delete before it".into());
                            no_time(&mut w);
                            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: NONE };
                            let before = [Key::F2, Key::F2, Key::Delete].map(|k| key(k, NONE));
                            come(&mut w, before.into_iter().chain([Event::PointerMoved(at), button(true), button(false)]).chain(behind).collect());
                            all_come(&mut w);
                            w.time += 1.0;
                        } else {
                            press(&mut w, at, PointerButton::Primary, behind);
                        }
                        pressed = true;
                        continue;
                    }
                    if at_once { press(&mut w, at, PointerButton::Primary, Vec::new()) } else { click(&mut w, at, PointerButton::Primary) }
                    pressed = true;
                    if into {
                        m.letter(Mode::Name(ino(&path).map_or(Thing::One, Thing::Item)));
                        m.focus = None;
                    } else {
                        // (A name that is typed and still waits is what F2 leads to; and an item whose name a job is
                        // still giving may be out of the list when F2 comes.)
                        let renamed = w.app.keys.standin.iter().flat_map(|(_, waiting)| waiting).any(|(_, from, _)| *from == path) || w.app.jobs.iter().any(|row| !row.names());
                        (m.mode, m.focus) = (Mode::Commands, ino(&path).map(Thing::Item).filter(|thing| !waits(&w) && !renamed && (!frames || selected(&w) == Some(*thing))));
                    }
                }
                // A press on empty space.
                35 => {
                    // (In the columns under the first one's items: a press in another column gives that one the focus.)
                    let Some(at) = w.app.panes.get(w.app.tabs.shown().focused).map(|pane| if view == View::Columns { pane.left_bottom() + vec2(60.0, -40.0) } else { pane.center() + vec2(0.0, 150.0) }) else { continue };
                    said.push("a click beside the items".into());
                    (m.mode, m.focus) = (Mode::Commands, None);
                    no_time(&mut w);
                    click(&mut w, at, PointerButton::Primary);
                    pressed = true;
                }
                // A press into the name's field.
                36..=37 => {
                    // (With no key still on its way to it, which could give the name before the press comes.)
                    let Some((thing, rect)) = field(&w).filter(|(_, rect)| !on_its_way(&w) && (rect.height() > 4.0 && w.app.panes.iter().any(|pane| pane.contains(rect.center())) || w.app.sidebar.renaming.is_some())) else { continue };
                    said.push("a click into the name's field".into());
                    no_time(&mut w);
                    click(&mut w, rect.center(), PointerButton::Primary);
                    pressed = true;
                    // (Where the field was a moment ago: if it is there no more, the press was on whatever is.)
                    if field(&w).map(|(thing, _)| thing) == Some(thing) { m.letter(Mode::Name(thing)) } else { m.mode = Mode::Commands }
                    m.focus = None;
                }
                // The window loses the keyboard and has it again.
                38..=39 => {
                    said.push("the window loses the keyboard and has it again".into());
                    // (What waits is dropped with it: frame by frame, which keys those are the chain cannot say.)
                    if frames && on_its_way(&w) {
                        m.letter(Mode::Unsure);
                    }
                    no_time(&mut w);
                    w.draw(vec![Event::WindowFocused(false)], NONE);
                    step(&mut w, vec![Event::WindowFocused(true)]);
                }
                // A job that the test holds ends, is refused, or never ends.
                what @ 40..=43 => {
                    let renames = w.app.keys.standin.as_ref().map_or(0, |(_, waiting)| waiting.len());
                    let makes: Vec<usize> = (0..m.made.len()).filter(|k| !real && making(&w, &holds, *k).is_some()).collect();
                    if real {
                        said.push("the jobs end".into());
                        no_time(&mut w);
                        until(&mut w, "the jobs end", |app| app.running() == 0 || app.sheet.is_some());
                    } else if renames > 0 && (makes.is_empty() || rng.next(2) == 0) {
                        let (id, from, to) = w.app.keys.standin.as_mut().unwrap().1.remove(0);
                        // Whether the window still awaits it: another name begun since has taken its place.
                        let awaited = w.app.tabs.shown().panes.iter().flat_map(Pane::all).any(|part| part.renaming.as_ref().is_some_and(|name| name.job == Some(id)));
                        // The letters of the names asked for after it: refused, what was typed for them is dropped.
                        let after = to.file_name().unwrap().to_string_lossy().bytes().filter_map(|b| LETTERS.iter().position(|l| *l == b)).max().map_or(m.meant.len(), |own| own + 1);
                        let refuse = |m: &mut Model| {
                            if awaited {
                                m.meant.iter_mut().skip(after).for_each(|thing| *thing = Thing::Nothing);
                                m.letter(Mode::Dropped);
                                m.focus = None;
                            }
                        };
                        match what {
                            40 | 41 => {
                                said.push("the job ends".into());
                                if !given(&mut w, id, &from, to, since.get(&id).copied().unwrap_or(0)) {
                                    refuse(&mut m);
                                }
                            }
                            42 => {
                                said.push("the job is refused".into());
                                refuse(&mut m);
                                w.app.rename_ended(id, &Done { refused: Some("no".into()), ..Default::default() });
                            }
                            _ => {
                                w.app.keys.standin.as_mut().unwrap().1.insert(0, (id, from, to));
                                if !awaited || w.app.keys.clock.is_none() {
                                    continue;
                                }
                                said.push("the job does not end in five seconds, and a letter is typed".into());
                                m.meant.iter_mut().skip(after).for_each(|thing| *thing = Thing::Nothing);
                                m.letter(Mode::Dropped);
                                m.focus = None;
                                long_awaited(&mut w);
                                w.draw(Vec::new(), NONE);
                                w.draw(vec![text(&m.own())], NONE);
                            }
                        }
                        step(&mut w, Vec::new());
                    } else if let Some(k) = makes.get(if frames { rng.next(makes.len().max(1)) } else { 0 }).copied() {
                        // Frame by frame, of two that are made the newer one ends first, and the older before that is listed.
                        if let (true, [.., older, newer], true) = (frames, &makes[..], what != 43) {
                            said.push("the newer making ends, and the older, and then they are listed".into());
                            UNHEARD.with_borrow(|unheard| unheard.store(true, Ordering::Relaxed));
                            for k in [*newer, *older] {
                                let id = making(&w, &holds, k).unwrap();
                                w.app.jobs.iter().find(|row| row.job.id == id).unwrap().job.set_paused(false);
                                let_go(&mut w, id);
                                m.made[k] = ino(&w.home.join(format!("made{}", "x".repeat(k + 1))));
                            }
                            UNHEARD.with_borrow(|unheard| unheard.store(false, Ordering::Relaxed));
                            listed_now(&w);
                            step(&mut w, Vec::new());
                            continue;
                        }
                        let id = making(&w, &holds, k).unwrap();
                        let base = w.home.join(format!("made{}", "x".repeat(k + 1)));
                        let names = w.app.jobs.iter().any(|row| row.job.id == id && row.names());
                        // The letters typed for its name, while the keys are still for it.
                        let own = m.meant.iter().position(|thing| *thing == Thing::Made(k)).unwrap_or(m.meant.len());
                        let asked = m.mode == Mode::Name(Thing::Made(k));
                        if what == 43 {
                            if !names || !asked || w.app.keys.clock.is_none() {
                                continue;
                            }
                            said.push("the making does not end in five seconds, and a letter is typed".into());
                            m.meant.iter_mut().skip(own).for_each(|thing| *thing = Thing::Nothing);
                            m.letter(Mode::Dropped);
                            long_awaited(&mut w);
                            w.draw(Vec::new(), NONE);
                            w.draw(vec![text(&m.own())], NONE);
                            step(&mut w, Vec::new());
                            continue;
                        }
                        let row = w.app.jobs.iter().find(|row| row.job.id == id).unwrap();
                        if what == 42 {
                            row.job.cancel();
                        }
                        row.job.set_paused(false);
                        let_go(&mut w, id);
                        m.made[k] = ino(&base);
                        said.push(if m.made[k].is_some() { "the making ends" } else { "the making is given up" }.into());
                        // Not made: what was typed for its name is dropped, and with nothing typed nothing is.
                        if m.made[k].is_none() && asked {
                            let typed = m.typed;
                            m.meant.iter_mut().skip(own).for_each(|thing| *thing = Thing::Nothing);
                            // (New folder promised a field: with nothing typed yet, the first key for it is dropped.)
                            if typed { m.letter(Mode::Dropped) } else { m.letter(Mode::Nobody(None)) }
                            m.focus = None;
                        }
                        // (And its listing takes its time: more than two seconds.)
                        if frames && rng.next(2) == 0 && let Some((_, made)) = w.app.to_rename.as_mut() {
                            *made = made.checked_sub(Duration::from_millis(2200)).unwrap();
                            said.push("what was made is not listed for two seconds".into());
                        }
                        step(&mut w, Vec::new());
                    }
                }
                // An item is removed from outside, or given another name there.
                what @ 44..=45 => {
                    // (Where a key is still on its way the names and the field may be others by then.)
                    all_come(&mut w);
                    let files: Vec<PathBuf> = w.app.tabs.pane().entries().iter().filter(|e| e.path.is_file()).map(|e| e.path.clone()).collect();
                    // (Nor while a real job may be giving one of them another name.)
                    if files.len() < 3 || read_only || frames && real && w.app.running() > 0 {
                        continue;
                    }
                    let mut path = files[rng.next(files.len())].clone();
                    // (Frame by frame mostly the very one whose name is asked for.)
                    if frames && let Mode::Name(Thing::Item(of)) = m.mode && rng.next(3) > 0 {
                        path = files.iter().find(|path| ino(path) == Some(of)).unwrap_or(&path).clone();
                    }
                    let its = ino(&path).map(Thing::Item);
                    let its_name = matches!(m.mode, Mode::Name(thing) if Some(thing) == its);
                    said.push(format!("“{}” is {} from outside", path.file_name().unwrap().to_string_lossy(), if what == 44 { "removed" } else { "renamed" }));
                    // The name the keys are for: with its field there, what follows is dropped; awaited, who knows.
                    let made = m.made.clone();
                    let is = |thing: Thing| Some(thing) == its || thing == Thing::One || matches!(thing, Thing::Made(k) if made[k].map(Thing::Item) == its);
                    if matches!(m.mode, Mode::Name(thing) | Mode::Nobody(Some(thing)) if is(thing)) {
                        // (Frame by frame the field may be about to open: every entry promises a field, and where that
                        // does not come what is typed for it is dropped.)
                        let there = field(&w).map(|(thing, _)| Some(thing)) == Some(its) || frames && matches!(m.mode, Mode::Name(thing) if Some(thing) == its);
                        m.letter(if there { Mode::Dropped } else { Mode::Unsure });
                    }
                    if m.focus.is_some_and(is) {
                        m.focus = None;
                    }
                    if what == 44 {
                        m.removed.extend(ino(&path));
                        fs::remove_file(&path).unwrap();
                    } else {
                        fs::rename(&path, w.home.join(format!("moved{}", "y".repeat(said.len())))).unwrap();
                    }
                    no_time(&mut w);
                    let gone = path.clone();
                    if !frames {
                        until(&mut w, "the change is listed", move |app| !app.tabs.pane().entries().iter().any(|e| e.path == gone));
                    } else if its_name || rng.next(2) == 0 {
                        listed_now(&w);
                    }
                    step(&mut w, Vec::new());
                }
                // A click in the name's field, and Tab and Delete with the button's release.
                58..=60 if frames => {
                    let Some((thing, rect)) = field(&w).filter(|(thing, rect)| *thing != Thing::Mark && !on_its_way(&w) && rect.height() > 4.0 && w.app.panes.iter().any(|pane| pane.contains(rect.center()))) else { continue };
                    said.push("a press in the name's field, and Tab and Delete as it is let go".into());
                    no_time(&mut w);
                    let at = rect.center();
                    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: NONE };
                    w.draw(vec![Event::PointerMoved(at), button(true)], NONE);
                    pressed = true;
                    // (If the field is there no more, the press was on whatever is.)
                    if field(&w).map(|(thing, _)| thing) != Some(thing) {
                        w.draw(vec![button(false)], NONE);
                        (m.mode, m.focus) = (Mode::Commands, None);
                        continue;
                    }
                    m.letter(Mode::Name(Thing::One));
                    m.types();
                    m.focus = None;
                    step(&mut w, vec![button(false), key(Key::Tab, NONE), key(Key::Delete, NONE)]);
                    w.time += 1.0;
                }
                // The Undo button of the status row, where it takes back a name.
                64..=65 if frames && matches!(w.app.undo.last(), Some(crate::ops::Op::Rename(_) | crate::ops::Op::Move(_))) && w.app.running() == 0 => {
                    let Some(at) = w.labels.iter().find(|(label, _)| label == "Undo").map(|(_, rect)| rect.center()) else { continue };
                    said.push("a press on Undo".into());
                    (m.mode, m.focus) = (Mode::Commands, None);
                    press(&mut w, at, PointerButton::Primary, Vec::new());
                    pressed = true;
                }
                // Another field, whose keys are its own, and back: the path's or the filter's; or a tab and back.
                // (A tab only where it opens at once: the chain could not say which one Ctrl+W finds.)
                66..=71 if frames && !matches!(m.mode, Mode::Dropped | Mode::Nobody(_) | Mode::Unsure) && (what < 70 || !on_its_way(&w) && (field(&w).is_some() || !w.app.names_pending())) => {
                    m.letter(Mode::Commands);
                    m.focus = None;
                    let (name, events) = match what {
                        66..=67 => ("Ctrl+L, its letter and Escape", vec![key(Key::L, CTRL), text(&m.own()), key(Key::Escape, NONE)]),
                        68..=69 => ("Ctrl+I, its letter and Escape", vec![key(Key::I, CTRL), text(&m.own()), key(Key::Escape, NONE), key(Key::Escape, NONE)]),
                        _ => ("Ctrl+T and Ctrl+W", vec![key(Key::T, CTRL), key(Key::W, CTRL)]),
                    };
                    said.push(format!("{name} “{}”", m.own()));
                    let tabs = w.app.tabs.len();
                    typed(&mut w, &mut batch, events, false);
                    // (The user sees where the keyboard is before going on.)
                    all_come(&mut w);
                    w.draw(Vec::new(), NONE);
                    // Within a second of a field that did not come Ctrl+W is dropped, as the status row says: once more
                    // after a pause.
                    if w.app.tabs.len() > tabs && super::said(&w).ends_with("pause, click or press Escape") {
                        super::ops::pause(&mut w);
                        w.press(CTRL, Key::W);
                    }
                }
                // A second without a key: a run that is dropped ends, and whoever has the keyboard has the keys.
                46 => {
                    said.push("a pause".into());
                    for _ in 0..2 {
                        if let Some(at) = w.app.keys.clock.as_mut().and_then(|clock| clock.dropped.as_mut()) {
                            *at = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
                        }
                        w.draw(Vec::new(), NONE);
                    }
                    match (field(&w), m.mode) {
                        // (Keys that still wait may be for it, or for what comes after it.)
                        _ if on_its_way(&w) => m.letter(Mode::Unsure),
                        (Some((thing, _)), mode) if mode != Mode::Name(thing) => m.letter(Mode::Name(thing)),
                        (None, Mode::Dropped | Mode::Nobody(_)) => (m.mode, m.focus) = (Mode::Commands, None),
                        // What the keys were for may still be on its way, or may not come: the chain cannot know.
                        (None, Mode::Name(_)) => m.letter(Mode::Unsure),
                        _ => {}
                    }
                    step(&mut w, Vec::new());
                }
                // The other button on an item, which in the list is anywhere in its row: a press as any, then its menu,
                // which Escape closes.
                48..=51 => {
                    let pane = if two { rng.next(2) } else { w.app.tabs.shown().focused };
                    let entries = w.app.tabs.shown().panes[pane].entries();
                    let files: Vec<(String, PathBuf)> = entries.iter().filter(|e| view != View::Columns || e.path.is_file()).map(|e| (e.name.to_string_lossy().into_owned(), e.path.clone())).collect();
                    if files.is_empty() {
                        continue;
                    }
                    let (name, path) = files[rng.next(files.len())].clone();
                    let Some(at) = at_item(&w, pane, &name) else { continue };
                    let beside = view == View::List && rng.next(2) == 0;
                    let at = if beside { pos2(w.app.panes[pane].right() - 30.0, at.y) } else { at };
                    // (Not into a name's field, which has a menu of its own; nor with a key on its way to one.)
                    let fields = w.app.tabs.shown().panes.iter().flat_map(Pane::all).filter(|part| part.renaming.as_ref().is_some_and(|name| name.job.is_none() && name.path == path));
                    if fields.count() > 0 || on_its_way(&w) {
                        continue;
                    }
                    let at_once = rng.next(2) == 0;
                    said.push(format!("the other button {} “{name}”{}, and Escape", if beside { "in the row of" } else { "on" }, if at_once { ", all in one frame" } else { "" }));
                    no_time(&mut w);
                    if at_once { press(&mut w, at, PointerButton::Secondary, Vec::new()) } else { click(&mut w, at, PointerButton::Secondary) }
                    pressed = true;
                    if let Some(wrong) = escape_closes(&mut w) {
                        return Err(format!("{wrong} after {}", said.join(", ")));
                    }
                    let renamed = w.app.keys.standin.iter().flat_map(|(_, waiting)| waiting).any(|(_, from, _)| *from == path) || w.app.jobs.iter().any(|row| !row.names());
                    // (F2 is for it only where it can be seen to be the one selected.)
                    let its = ino(&path).map(Thing::Item);
                    (m.mode, m.focus) = (Mode::Commands, its.filter(|_| quiet(&w) && selected(&w) == its && !waits(&w) && !renamed));
                }
                // A press on the room under the last row, which the list always has: with the other button the
                // folder's own menu, which Escape closes.
                what @ 52..=54 if view == View::List => {
                    let focused = w.app.tabs.shown().focused;
                    let Some(pane) = w.app.panes.get(focused).copied() else { continue };
                    let names: Vec<String> = w.app.tabs.shown().panes[focused].entries().iter().map(|e| e.name.to_string_lossy().into_owned()).collect();
                    let Some(last) = names.iter().filter_map(|name| at_item(&w, focused, name)).map(|at| at.y).reduce(f32::max) else { continue };
                    let at = pos2(pane.center().x, last + 26.0);
                    if !pane.shrink(8.0).contains(at) {
                        continue;
                    }
                    let other = what == 54;
                    said.push(if other { "the other button under the last row, and Escape" } else { "a click under the last row" }.into());
                    (m.mode, m.focus) = (Mode::Commands, None);
                    no_time(&mut w);
                    click(&mut w, at, if other { PointerButton::Secondary } else { PointerButton::Primary });
                    pressed = true;
                    if other && let Some(wrong) = escape_closes(&mut w) {
                        return Err(format!("{wrong} after {}", said.join(", ")));
                    }
                }
                // A press on the New folder button, and the name's first letter behind it in the same frame: where
                // New folder by its key would begin one, and the button is not greyed.
                55..=57 if m.mode == Mode::Commands && !waits(&w) && real && !read_only && w.app.makes_in.as_ref().is_some_and(|(folder, known)| *folder == w.home && *known == Some(true)) => {
                    let Some(at) = w.labels.iter().find(|(label, _)| label == NEW_FOLDER).map(|(_, rect)| rect.center()) else { continue };
                    let folders = |w: &Window| fs::read_dir(&w.home).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("New folder")).count();
                    let (k, before, jobs) = (m.made.len(), folders(&w), w.app.jobs.len());
                    said.push("a press on the New folder button".into());
                    m.letter(Mode::Name(Thing::Made(k)));
                    let own = m.own();
                    said.push(format!("“{own}”"));
                    press(&mut w, at, PointerButton::Primary, vec![text(&own)]);
                    pressed = true;
                    m.focus = None;
                    // (Begun, if a job is there or its folder is; else the press was a press, and its letter a letter.)
                    if w.app.jobs.len() > jobs || folders(&w) > before || w.app.to_rename.is_some() {
                        m.made.push(None);
                        holds.push((k, 0));
                        (m.typed, m.lettered) = (true, true);
                    } else {
                        *m.meant.last_mut().unwrap() = Thing::Nothing;
                        m.mode = Mode::Commands;
                    }
                }
                // The bookmark's name; or the folder can no longer be written to, or can again.
                _ => {
                    // (Also in place of a step that does not go with whose the keys are now.)
                    if !batch.is_empty() {
                        step(&mut w, std::mem::take(&mut batch));
                        unasked(&mut w);
                    }
                    if marked && m.mode == Mode::Commands && quiet(&w) && !waits(&w) {
                        said.push("Rename, on the bookmark".into());
                        m.letter(Mode::Name(Thing::Mark));
                        m.focus = None;
                        no_time(&mut w);
                        w.run(Cmd::RenameBookmark(w.home.join("sub")));
                        step(&mut w, Vec::new());
                    } else if real && seed % 2 == 1 {
                        read_only = !read_only;
                        said.push(if read_only { "the folder can no longer be written to" } else { "the folder can be written to again" }.into());
                        mods(&w, if read_only { 0o555 } else { 0o755 });
                    }
                }
            }
            // For the hunt: what the window has made of each step, with `CHAIN_SAYS` set.
            if std::env::var_os("CHAIN_SAYS").is_some() {
                let pane = w.app.tabs.pane();
                let name = pane.renaming.as_ref().map(|name| (name.path.file_name().unwrap().to_owned(), name.text.clone(), name.job));
                let selected: Vec<_> = pane.selected_paths().iter().filter_map(|path| path.file_name().map(ToOwned::to_owned)).collect();
                println!("{seed}: {:?} | {:?} | name {name:?} | selected {selected:?} | text field {} | waiting {} | {}", said.last(), m.mode, w.app.ctx.text_edit_focused(), w.app.keys.for_name.len(), super::said(&w));
            }
            unasked(&mut w);
        }
        step(&mut w, std::mem::take(&mut batch));
        mods(&w, 0o755);
        // What is still held ends well: first what is made, whose inode is then known, then the names.
        for (k, id) in holds.clone() {
            if !real && let Some(row) = w.app.jobs.iter().find(|row| row.job.id == id) {
                row.job.set_paused(false);
                let_go(&mut w, id);
                m.made[k] = m.made[k].or(ino(&w.home.join(format!("made{}", "x".repeat(k + 1)))));
            }
        }
        let mut waits = 0;
        for _ in 0..600 {
            w.draw(Vec::new(), NONE);
            if w.app.sheet.is_some() {
                w.time += 1.0;
                w.draw(Vec::new(), NONE);
                w.press(NONE, Key::Escape);
            }
            // A job's question waits while a name is typed (`App::names`), and the chain may end in the middle of
            // one: that name is left as it is, so that the question comes and is left unanswered as every other.
            waits = if asks_in_vain(&w) { waits + 1 } else { 0 };
            if waits > 10 {
                w.press(NONE, Key::Escape);
                waits = 0;
            }
            while let Some((id, from, to)) = w.app.keys.standin.as_mut().and_then(|(_, waiting)| (!waiting.is_empty()).then(|| waiting.remove(0))) {
                given(&mut w, id, &from, to, since.get(&id).copied().unwrap_or(0));
            }
            if w.app.running() == 0 && !w.app.keys_left() && (!frames || w.app.keys.for_name.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = said.join(", ");
        if w.app.running() != 0 {
            let jobs: Vec<String> = w.app.jobs.iter().map(|row| row.job.title.clone()).collect();
            return Err(format!("a job that no name asked for runs or asks ({jobs:?}) after {said}"));
        }
        if super::super::trashed::held(&w) != (0, 0) {
            return Err(format!("something was trashed after {said}"));
        }
        let opened = opened.lock().unwrap().clone();
        let elsewhere = w.app.tabs.shown().panes.iter().any(|pane| pane.place().folder() != Some(&w.home));
        if !opened.is_empty() || w.app.tabs.len() != 1 || elsewhere {
            return Err(format!("something was opened ({opened:?}, {}) after {said}", w.tabs()));
        }
        // Everything that was there is there, or in a folder it was to be moved to; and each name has only letters
        // that were typed for its item.
        let mut found: HashMap<u64, String> = HashMap::new();
        let mut one: HashMap<usize, u64> = HashMap::new();
        let made: HashSet<u64> = m.made.iter().flatten().copied().collect();
        for item in fs::read_dir(&w.home).unwrap().flatten() {
            let (path, name, inode) = (item.path(), item.file_name().to_string_lossy().into_owned(), item.metadata().unwrap().ino());
            found.insert(inode, name.clone());
            let new = !initial.contains_key(&inode);
            // (What was moved into a new folder can be a new folder with things in it.)
            let mut folders = vec![path.clone()];
            while let Some(folder) = folders.pop().filter(|_| new) {
                for inside in fs::read_dir(&folder).into_iter().flatten().flatten() {
                    let within = inside.metadata().unwrap().ino();
                    if initial.contains_key(&within) && !m.moved.contains(&within) {
                        return Err(format!("“{}” was moved into “{name}” after {said}", initial[&within]));
                    }
                    found.insert(within, inside.file_name().to_string_lossy().into_owned());
                    folders.extend(Some(inside.path()).filter(|path| path.is_dir() && !path.ends_with("many")));
                }
            }
            for letter in name.bytes().filter_map(|b| LETTERS.iter().position(|l| *l == b)) {
                let fits = match m.meant.get(letter) {
                    Some(Thing::Item(of)) => *of == inode,
                    // (With real jobs it is not known which thing a job made: then any that was made.)
                    Some(Thing::Made(k)) => m.made[*k].map_or(real && new, |of| of == inode),
                    Some(Thing::One) => *one.entry(letter).or_insert(inode) == inode,
                    _ => false,
                };
                if !fits {
                    let was = initial.get(&inode).cloned().unwrap_or_else(|| if made.contains(&inode) || new { "what was made".into() } else { "?".into() });
                    return Err(format!("“{was}” is called “{name}”: “{}” was typed for {:?}, after {said}", LETTERS[letter] as char, m.meant.get(letter)));
                }
            }
        }
        if let Some((_, lost)) = initial.iter().find(|(inode, _)| !found.contains_key(inode) && !m.removed.contains(inode)) {
            return Err(format!("“{lost}” is gone after {said}"));
        }
        let mark = w.app.sidebar.listed.bookmarks.first().map(|mark| mark.name.clone()).unwrap_or_default();
        if let Some(letter) = mark.bytes().filter_map(|b| LETTERS.iter().position(|l| *l == b)).find(|letter| m.meant.get(*letter) != Some(&Thing::Mark)) {
            return Err(format!("the bookmark is called “{mark}”: “{}” was typed for {:?}, after {said}", LETTERS[letter] as char, m.meant.get(letter)));
        }
        Ok(())
    }

    /// Runs these chains, eight at a time; the answer is what each that failed says.
    fn run(seeds: Vec<u64>) -> Vec<String> {
        let next = Mutex::new(seeds.into_iter());
        std::thread::scope(|scope| {
            let one = || {
                let mut failed = Vec::new();
                loop {
                    let Some(seed) = next.lock().unwrap().next() else { return failed };
                    failed.extend(std::panic::catch_unwind(|| chain(seed)).unwrap_or_else(|_| Err(format!("it panicked after {}", SAID.take()))).err().map(|why| format!("chain {seed}: {why}")));
                }
            };
            let parts: Vec<_> = (0..8).map(|_| scope.spawn(one)).collect();
            parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
        })
    }

    /// The chains that found each fault of the re-review on the code as it was (N-1: 436, 3343; N-2: 1166, 2596;
    /// N-3: 118, 824; N-4: 357; N-5: 1255, 1346; N-8: 137, 2849), those that found F2 naming nothing behind a name
    /// that was given a dot first (1683, 3501, 5802), and the first forty-eight.
    const FOUND: [u64; 14] = [118, 137, 357, 436, 824, 1166, 1255, 1346, 1683, 2596, 2849, 3343, 3501, 5802];

    #[test]
    fn whatever_is_typed_for_names_nothing_else_comes_of_it() {
        let failed = run((1..=48).chain(FOUND).collect());
        assert!(failed.is_empty(), "{} of 62 chains:\n{}", failed.len(), failed.join("\n"));
    }

    /// And with the presses that the list's rows, the folder's own menu and the New folder button added (`ROWS`):
    /// the first twenty-four of those; three that ended with a job left asking when the two lines of work met (799
    /// of the earlier ones, 103696, 104143): what fills a new folder asked about an item that was gone, and its
    /// question waited for a name that the chain had left half typed, which is the window's rule (`App::names`) and
    /// was the generator's to know; and two of the twenty-five in three thousand that found a click whose release
    /// came in the frame of its press losing what it had selected to the name it gave (100707, 101478).
    #[test]
    fn whatever_is_pressed_in_a_row_under_the_rows_or_on_new_folder_nothing_else_comes_of_it() {
        let failed = run((ROWS + 1..=ROWS + 24).chain([799, 103_696, 104_143, 100_707, 101_478]).collect());
        assert!(failed.is_empty(), "{} of 29 chains:\n{}", failed.len(), failed.join("\n"));
    }

    /// Frame by frame (`FRAMES`): those that found each fault of fix round 4 on the code as it was, each time they ran
    /// (A, a field that goes in the frame after it opened: 200692, 200780; B, of two things made the older ends last:
    /// 201476, 201529; C, what was made is listed late: 200236, 200518; D, Tab with the release of a click in the
    /// field: 201826, 202051; E, Escape and F2 in one frame behind a refused name: 201233; the promise of a field where
    /// none comes: 200455, 202270), and the first twenty-four.
    #[test]
    fn whatever_comes_in_the_very_frame_something_ends_nothing_else_comes_of_it() {
        const FOUND: [u64; 11] = [200_692, 200_780, 201_476, 201_529, 200_236, 200_518, 201_826, 202_051, 201_233, 200_455, 202_270];
        let failed = run((FRAMES + 1..=FRAMES + 24).chain(FOUND).collect());
        assert!(failed.is_empty(), "{} of 35 chains:\n{}", failed.len(), failed.join("\n"));
    }

    /// The hunt: `CHAINS=200001-205000 cargo test -p file-explorer chains::many -- --ignored --nocapture`, of any of the
    /// three kinds.
    #[test]
    #[ignore = "as many chains as CHAINS says, from-to: minutes"]
    fn many() {
        let range = std::env::var("CHAINS").unwrap_or_else(|_| "1-2000".into());
        let (from, to) = range.split_once('-').map(|(from, to)| (from.parse().unwrap(), to.parse().unwrap())).unwrap();
        let failed = run((from..=to).collect());
        println!("{}", failed.join("\n"));
        assert!(failed.is_empty(), "{} of {} chains", failed.len(), to - from + 1);
    }
}
