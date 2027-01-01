//! What others ask of the window, what it asks of the desktop, the settings and each folder's own view.

use super::ops::{asks, ends, lists, select, typed, until};
use super::*;
use crate::order::{GroupBy, SortKey};
use crate::pane::View;
use sheets::Sheet;
use std::sync::mpsc::{Sender, channel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The way later launches and D-Bus reach the window.
pub(super) fn asker(w: &mut Window) -> Sender<Request> {
    let (to, asked) = channel();
    w.app.session.asked = asked;
    to
}

fn at_home(w: &Window, paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(|path| w.home.join(path)).collect()
}

/// Whether the window itself asks to be drawn again frame after frame: what is held to be shown must not have it
/// drawn for ever. (A test's frames always ask, for the events they bring; and a folder that changed asks once.)
pub(super) fn drawn_again(w: &mut Window) -> bool {
    (0..5).all(|_| {
        w.draw(Vec::new(), NONE);
        w.app.ctx.repaint_causes().iter().any(|cause| cause.file.ends_with("ui/mod.rs"))
    })
}

/// Until the tabs are these.
pub(super) fn tabs(w: &mut Window, want: &str) {
    let begun = Instant::now();
    while w.tabs() != want {
        assert!(begun.elapsed() < Duration::from_secs(5), "{} and not {want}", w.tabs());
        w.draw(Vec::new(), NONE);
    }
    w.settle();
    w.draw(Vec::new(), NONE);
}

#[test]
fn what_is_opened_is_a_tab_each_unless_it_is_shown_already() {
    let mut w = Window::new("asked-open", &["sub"]);
    let to = asker(&mut w);
    to.send(Request::Open(at_home(&w, &["sub/deep", "a.txt"]))).unwrap();
    tabs(&mut w, "sub [deep] Home");
    w.run(Cmd::NextTab);
    assert_eq!(w.shown(), at("", &["a.txt"]));
    // Shown already, in a pane without the focus too: nothing new.
    w.run(Cmd::Split);
    w.run(Cmd::Go(Place::Trash));
    tabs(&mut w, "sub deep [Trash+Home]");
    to.send(Request::Open(at_home(&w, &["sub"]))).unwrap();
    tabs(&mut w, "[sub] deep Trash+Home");
    to.send(Request::Open(at_home(&w, &["."]))).unwrap();
    tabs(&mut w, "sub deep [Home+Trash]");
    // One that is not there is said, and opens nothing; no path at all is nothing.
    to.send(Request::Open(vec![])).unwrap();
    to.send(Request::Open(at_home(&w, &["nope"]))).unwrap();
    until(&mut w, "it says so", |app| app.said.is_some());
    assert_eq!((said(&w), w.tabs().as_str()), ("“nope” is not there", "sub deep [Home+Trash]"));
    // At most twenty at once.
    let many: Vec<PathBuf> = (0..25).map(|n| w.home.join(format!("sub/{n}"))).collect();
    many.iter().for_each(|folder| fs::create_dir(folder).unwrap());
    to.send(Request::Open(many)).unwrap();
    until(&mut w, "they are opened", |app| app.tabs.len() > 3);
    assert_eq!((w.app.tabs.len(), said(&w)), (23, "20 folders are shown, 5 more are not"));
}

#[test]
fn what_is_selected_is_seen_also_in_a_tab_that_is_there() {
    let mut w = Window::new("asked-select", &["sub", "sub/deep"]);
    let to = asker(&mut w);
    w.app.tabs.activate(0);
    w.app.tabs.pane_mut().filtering = true;
    w.app.tabs.pane_mut().set_filter("nothing");
    w.app.tabs.activate(1);
    // Made after that tab was read; and one of them is hidden.
    fs::write(w.home.join("sub/new"), "").unwrap();
    to.send(Request::Select(at_home(&w, &["sub/new", "sub/.dot"]))).unwrap();
    tabs(&mut w, "[sub] deep");
    until(&mut w, "both are selected", |app| app.tabs.pane().selected().len() == 2);
    assert_eq!((w.shown(), w.app.tabs.pane().filtering), (at("sub", &[".dot", "new"]), false));
    // It is scrolled to, wherever it is.
    (0..200).for_each(|n| fs::write(w.home.join(format!("sub/deep/{n:03}")), "").unwrap());
    to.send(Request::Select(at_home(&w, &["sub/deep/199"]))).unwrap();
    tabs(&mut w, "sub [deep]");
    until(&mut w, "it is selected", |app| app.tabs.pane().selected().len() == 1);
    until(&mut w, "it is in view", |app| app.tabs.pane().scroll == Scroll::Stay);
    w.draw(Vec::new(), NONE);
    let row = w.labels.iter().find(|(label, _)| label.starts_with("199,")).expect("the row is drawn").1;
    assert!(row.top() > 0.0 && row.bottom() < w.size.y, "{row:?}");
}

#[test]
fn the_properties_of_what_was_asked_for() {
    let mut w = Window::new("asked-properties", &[]);
    let to = asker(&mut w);
    to.send(Request::Properties(at_home(&w, &["sub/f.txt"]))).unwrap();
    to.send(Request::Open(at_home(&w, &["sub/deep"]))).unwrap();
    asks(&mut w);
    let Some(Sheet::Properties(of)) = &w.app.sheet else { panic!("another sheet") };
    assert!(of.lines().contains(&("Location", w.home.join("sub").display().to_string())));
    // What comes meanwhile waits until the sheet is gone.
    assert_eq!((w.tabs().as_str(), w.shown()), ("Home [sub]", at("sub", &["f.txt"])));
    w.press(NONE, Key::Escape);
    tabs(&mut w, "Home sub [deep]");
}

#[test]
fn started_for_a_call_the_window_has_no_tab_of_its_own() {
    let mut w = Window::new("asked-first", &["--service"]);
    let first = Request::Select(at_home(&w, &["sub/f.txt", "a.txt"]));
    w.app.wait_for(first);
    w.settle();
    tabs(&mut w, "[sub] Home");
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    // Nothing leads back to the empty pane, and nothing opens it again.
    w.run(Cmd::Back);
    w.run(Cmd::ReopenTab);
    assert_eq!(w.tabs(), "[sub] Home");
    // With nothing to show it is Home.
    let mut w = Window::new("asked-nothing", &["--select", "nope"]);
    assert_eq!((w.tabs().as_str(), said(&w)), ("[Home]", "“nope” is not there"));
    lists(&mut w, &["sub", "a.txt"]);
    // Several of one folder are one tab.
    let mut w = Window::new("asked-several", &["--select", "sub", "a.txt"]);
    tabs(&mut w, "[Home]");
    assert_eq!(w.shown(), at("", &["sub", "a.txt"]));
}

/// The worker has looked at this request, and the next frame hears of it.
fn arrives(w: &mut Window, request: Request) {
    w.app.session.found.push_back((request.clone(), crate::request::look(request)));
}

fn key(key: Key) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: NONE }).to_vec()
}

#[test]
fn what_is_asked_for_waits_until_the_user_has_finished_typing() {
    let mut w = Window::new("asked-typing", &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    let request = Request::Select(at_home(&w, &["sub/f.txt"]));
    arrives(&mut w, request.clone());
    // The key is the field's.
    w.draw(key(Key::Delete), NONE);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.tabs().as_str(), typed(&w)), ("[Home]", Some("halftxt")));
    assert_eq!(w.app.waiting(), Some("A folder is waiting to be shown: finish typing"));
    // Under a sheet the field has no keyboard, and has it again in the frame after the sheet.
    w.run(Cmd::Settings);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.tabs().as_str(), typed(&w)), ("[Home]", Some("halftxt")));
    w.press(NONE, Key::Enter);
    tabs(&mut w, "Home [sub]");
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    assert!(w.home.join("halftxt").is_file() && w.home.join("sub/f.txt").is_file() && w.app.jobs.is_empty());

    // A path, the search and a filter are typed too.
    for field in [Cmd::EditLocation, Cmd::Filter, Cmd::Search] {
        w.time += 1.0;
        w.app.tabs.activate(0);
        w.app.run(field.clone());
        (0..3).for_each(|_| w.draw(Vec::new(), NONE));
        w.type_text("x");
        arrives(&mut w, request.clone());
        w.draw(Vec::new(), NONE);
        assert_eq!(w.app.tabs.active(), 0, "{field:?}");
        w.press(NONE, Key::Escape);
        until(&mut w, "it is shown", |app| app.tabs.active() == 1);
    }

    // A new folder's name is typed in a moment.
    w.time += 1.0;
    w.app.tabs.activate(0);
    w.run(Cmd::Go(Place::Folder(w.home.clone())));
    w.app.run(Cmd::NewFolder);
    arrives(&mut w, request);
    until(&mut w, "its name is a field", |app| app.tabs.pane().renaming.is_some());
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!((w.tabs().as_str(), typed(&w)), ("[Home] sub", Some("New folder")));
}

#[test]
fn a_key_pressed_as_something_is_shown_does_nothing_to_it() {
    let mut w = Window::new("asked-stray", &[]);
    select(&mut w, &["a.txt"]);
    let request = Request::Select(at_home(&w, &["sub"]));
    arrives(&mut w, request);
    // In the very frame, and in the one after.
    w.draw(key(Key::Delete), NONE);
    assert_eq!(w.shown(), at("", &["sub"]));
    w.draw(key(Key::Delete), NONE);
    assert_eq!(w.app.running(), 0);
    // A moment later it is meant for what is shown.
    w.time += 1.0;
    w.draw(key(Key::Delete), NONE);
    lists(&mut w, &["a.txt"]);
}

/// A copy of `a.txt` onto the one in `sub`, which waits to be asked about that.
fn waiting_copy(w: &mut Window) {
    fs::write(w.home.join("sub/a.txt"), "other").unwrap();
    let pair = (w.home.join("a.txt"), w.home.join("sub/a.txt"));
    w.app.start(Op::Copy(vec![pair]));
}

#[test]
fn sleep_is_held_off_once_while_jobs_run() {
    /// Counts itself while it is held.
    struct Counted(Arc<Mutex<(usize, usize)>>);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.lock().unwrap().1 += 1;
        }
    }
    let mut w = Window::new("awake", &[]);
    let held = Arc::new(Mutex::new((0, 0)));
    let count = held.clone();
    w.app.session.inhibit = Arc::new(move || {
        count.lock().unwrap().0 += 1;
        Some(Box::new(Counted(count.clone())))
    });
    let now = || *held.lock().unwrap();
    // Not for one that is over at once. (It has ended before a frame sees it run: a frame that took long, with other
    // tests running, would else have it held for a job of a moment.)
    w.run(Cmd::NewFolder);
    w.wait(|app| app.roots.home.join("New folder").is_dir());
    std::thread::sleep(Duration::from_millis(100));
    ends(&mut w);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(now(), (0, 0));
    w.press(NONE, Key::Escape);
    waiting_copy(&mut w);
    asks(&mut w);
    w.app.start(Op::NewFolder(w.home.join("another")));
    until(&mut w, "it is held", |_| now() == (1, 0));
    until(&mut w, "the other has ended", |app| app.running() == 1);
    assert_eq!(now(), (1, 0));
    w.press(NONE, Key::Enter); // Skip
    ends(&mut w);
    until(&mut w, "it is let go", |_| now() == (1, 1));
}

#[test]
fn the_end_of_a_slow_job_is_told_while_the_user_is_elsewhere() {
    let mut w = Window::new("told", &[]);
    let (tell, told) = channel();
    let tell = Mutex::new(tell);
    w.app.session.notify = Arc::new(move |id, title, text| tell.lock().unwrap().send((id.to_owned(), title.to_owned(), text.to_owned())).unwrap());
    let long_ago = Instant::now().checked_sub(Duration::from_secs(11)).unwrap();
    // (ago, whether the window has the focus, the copy's source)
    let copy = |w: &mut Window, slow: bool, focused: bool, from: &str| {
        w.draw(vec![Event::WindowFocused(focused)], NONE);
        w.app.start(Op::Copy(vec![(w.home.join(from), w.home.join("sub").join(from))]));
        if slow {
            w.app.jobs.last_mut().unwrap().started = long_ago;
        }
        until(w, "it ends", |app| app.running() == 0);
        told.recv_timeout(Duration::from_millis(200)).ok()
    };
    fs::write(w.home.join("b"), "").unwrap();
    fs::write(w.home.join("c"), "").unwrap();
    assert_eq!(copy(&mut w, true, true, "a.txt"), None);
    assert_eq!(copy(&mut w, false, false, "b"), None);
    let (id, title, text) = copy(&mut w, true, false, "c").unwrap();
    assert!(id.starts_with("job-"));
    assert_eq!((title.as_str(), text.as_str()), ("Copied “c” to “sub”", ""));
    // How it failed.
    w.app.start(Op::Copy(vec![(w.home.join("sub"), w.home.join("sub/deep/sub"))]));
    w.app.jobs.last_mut().unwrap().started = long_ago;
    until(&mut w, "it ends", |app| app.running() == 0);
    let (_, title, text) = told.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!((title.as_str(), text.as_str()), ("Copying “sub”", said(&w)));
    assert!(text.contains("itself"), "{text}");
}

/// What the window asks of itself in a turn of its logic alone, which is all that a hidden one has.
fn hidden(w: &mut Window, close: bool) -> Vec<ViewportCommand> {
    let mut input = egui::RawInput::default();
    input.viewports.entry(egui::ViewportId::ROOT).or_default().events.extend(close.then_some(egui::ViewportEvent::Close));
    let (ctx, app) = (w.app.ctx.clone(), &mut w.app);
    let mut out = ctx.run_logic(&input, |ctx| app.jobs_end(ctx));
    out.viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
}

/// Until the window, hidden, closes.
fn closes_hidden(w: &mut Window) {
    let begun = Instant::now();
    while !hidden(w, false).contains(&ViewportCommand::Close) {
        assert!(begun.elapsed() < Duration::from_secs(5), "it never closes");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_hidden_window_is_not_closed_over_its_jobs() {
    let mut w = Window::new("hidden", &[]);
    let closing = Arc::new(AtomicBool::new(false));
    let (_to, asked) = channel();
    w.app.session.start(asked, closing.clone());
    w.app.session.inhibit = Arc::new(|| None);
    w.app.session.notify = Arc::new(|_, _, _| {});
    let refuses = || closing.load(Ordering::Relaxed);
    waiting_copy(&mut w);
    asks(&mut w);
    assert_eq!(hidden(&mut w, true), [ViewportCommand::CancelClose]);
    assert!(hidden(&mut w, false).is_empty() && w.app.running() == 1 && !refuses());
    // Asked once it is seen again; until that is answered later launches go elsewhere.
    w.draw(Vec::new(), NONE);
    assert!(matches!(&w.app.sheet, Some(Sheet::Confirm(_))));
    w.draw(Vec::new(), NONE);
    assert!(refuses());
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Enter); // Keep working
    w.draw(Vec::new(), NONE);
    assert!(!refuses() && w.app.running() == 1);
    // Stopped, and hidden before the job has ended: it closes all the same, and shows nothing more.
    w.app.stop_and_close();
    let request = Request::Open(at_home(&w, &["sub"]));
    arrives(&mut w, request);
    w.app.receive();
    closes_hidden(&mut w);
    assert_eq!((w.tabs().as_str(), refuses()), ("[Home]", true));

    // One whose job ends well before it is seen closes then.
    let mut w = Window::new("hidden-ends", &[]);
    w.app.start(Op::Copy(vec![(w.home.join("a.txt"), w.home.join("sub/a.txt"))]));
    assert_eq!(hidden(&mut w, true), [ViewportCommand::CancelClose]);
    closes_hidden(&mut w);
    assert!(w.home.join("sub/a.txt").is_file());
    // With nothing running it is closed at once.
    let mut w = Window::new("hidden-idle", &[]);
    assert!(!hidden(&mut w, true).contains(&ViewportCommand::CancelClose));
}

#[test]
fn what_is_held_while_the_window_closes_does_not_have_it_drawn_again_and_again() {
    let mut w = Window::new("asked-closing", &[]);
    let to = asker(&mut w);
    waiting_copy(&mut w); // until it ends the window stays
    w.app.closing = true;
    to.send(Request::Open(at_home(&w, &["sub"]))).unwrap();
    until(&mut w, "it is looked at", |app| !app.session.found.is_empty());
    for _ in 0..3 {
        w.draw(Vec::new(), NONE);
    }
    assert!(!drawn_again(&mut w), "{:?}", w.app.ctx.repaint_causes());
    assert_eq!(w.tabs(), "[Home]");
}

#[test]
fn what_waits_as_the_window_closes_is_shown_by_another() {
    let mut w = Window::new("asked-passed-on", &[]);
    let to = asker(&mut w);
    let passed = Arc::new(Mutex::new(Vec::new()));
    let into = passed.clone();
    w.app.session.pass_on = Arc::new(move |request| into.lock().unwrap().push(request));
    let request = |w: &Window, name: &str| Request::Open(at_home(w, &[name]));
    // One waits for the user to finish typing, and one has not been looked at yet.
    let first = request(&w, "sub");
    let second = Request::Select(at_home(&w, &["a.txt"]));
    w.press(CTRL, Key::I);
    to.send(first.clone()).unwrap();
    until(&mut w, "it is looked at", |app| !app.session.found.is_empty());
    to.send(second.clone()).unwrap();
    assert!(passed.lock().unwrap().is_empty());
    hidden(&mut w, true);
    hidden(&mut w, false);
    assert_eq!(*passed.lock().unwrap(), [first, second], "each once");
}

#[test]
fn what_gives_no_answer_is_not_passed_on_from_window_to_window() {
    let mut w = Window::new("asked-hangs", &[]);
    let passed = Arc::new(Mutex::new(Vec::new()));
    let hand_over = |w: &mut Window| {
        let into = passed.clone();
        w.app.session.pass_on = Arc::new(move |request| into.lock().unwrap().push(request));
        (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    };
    let to = asker(&mut w);
    hand_over(&mut w);
    // More than are looked at at once: the others wait, which is said.
    for n in 0..worker::AT_ONCE + 2 {
        to.send(Request::Select(vec![format!("/hangs/{n}").into()])).unwrap();
    }
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.waiting(), None);
    std::thread::sleep(Duration::from_millis(1100));
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.waiting(), Some("Too many folders do not answer: what was asked for waits"));
    hidden(&mut w, true);
    let never_begun = [worker::AT_ONCE, worker::AT_ONCE + 1].map(|n| Request::Select(vec![format!("/hangs/{n}").into()]));
    assert_eq!(std::mem::take(&mut *passed.lock().unwrap()), never_begun);
    // One taken a moment before is passed on, whatever it asks for.
    let mut w = Window::new("asked-just-now", &[]);
    let to = asker(&mut w);
    hand_over(&mut w);
    let path = vec!["/hangs/x".into()];
    let requests = [Request::Open(path.clone()), Request::Select(path.clone()), Request::Properties(path)];
    requests.iter().for_each(|request| to.send(request.clone()).unwrap());
    w.draw(Vec::new(), NONE);
    hidden(&mut w, true);
    assert_eq!(std::mem::take(&mut *passed.lock().unwrap()), requests);
    // Not is what the window was itself started for, answered or not.
    for (name, path) in [("first-hangs", "/hangs/x"), ("first-answers", "/")] {
        let mut w = Window::new(name, &[]);
        hand_over(&mut w);
        let first = Request::Select(vec![path.into()]);
        w.app.wait_for(first.clone());
        if name == "first-answers" {
            w.app.looked_at(first.clone(), crate::request::look(first));
        }
        hidden(&mut w, true);
        assert_eq!(*passed.lock().unwrap(), [], "{name}");
    }
}

/// Clicks beside the name of a setting, `by` from where the names end.
fn set(w: &mut Window, name: &str, by: f32) {
    // A switch is called as its name is, which is at the left.
    let row = w.labels_named(name).into_iter().min_by(|a, b| a.left().total_cmp(&b.left())).unwrap_or_else(|| panic!("no {name}"));
    w.click_at(pos2(row.left() + 218.0 + by, row.center().y), PointerButton::Primary, NONE);
}

/// The settings as they are on the disk, once they are `want`.
fn saved(w: &mut Window, want: impl Fn(&Settings) -> bool) {
    let config = w.app.roots.config.clone();
    until(w, "it is saved", |_| want(&Settings::load(&config)));
}

#[test]
fn each_setting_holds_at_once_and_is_saved() {
    let mut w = Window::new("settings", &["sub", "."]);
    w.size = vec2(900.0, 700.0);
    w.press(CTRL, Key::Comma);
    // Not in its first moment.
    set(&mut w, "Show hidden files", 10.0);
    assert!(!w.app.settings.show_hidden);
    asks(&mut w);
    set(&mut w, "Show hidden files", 10.0);
    set(&mut w, "Folders first", 10.0);
    assert!(w.app.settings.show_hidden && !w.app.settings.folders_first);
    // Both tabs, and one that is new.
    assert_eq!(w.names(), [".dot", "deep", "f.txt"]);
    w.click("Icons", PointerButton::Primary, NONE);
    w.click("128", PointerButton::Primary, NONE);
    for i in 0..2 {
        let pane = w.app.tabs.tab(i).pane();
        assert_eq!((pane.view, pane.zoom, pane.hidden(), pane.sort().folders_first), (View::Icons, 3, true, false));
    }
    for (name, is) in [("Open with one click", (|s| s.single_click) as fn(&Settings) -> bool), ("Remember view per folder", |s| s.per_folder_view), ("Ask before moving to Trash", |s| s.confirm_trash), ("Ask before emptying Trash", |s| !s.confirm_empty)] {
        assert!(!is(&w.app.settings));
        set(&mut w, name, 10.0);
        assert!(is(&w.app.settings), "{name}");
    }
    w.click("Last tabs", PointerButton::Primary, NONE);
    assert!(w.app.settings.restore_session);

    // The size limit: what is no number is said, and changes nothing.
    set(&mut w, "Largest file to make a thumbnail for (MB)", 60.0);
    w.press(CTRL, Key::A);
    w.type_text("x");
    assert!(w.find("The size takes a whole number").is_some());
    assert_eq!(w.app.settings.thumbnail_limit_mb, 100);
    w.press(CTRL, Key::A);
    w.type_text("7");
    assert_eq!(w.app.settings.thumbnail_limit_mb, 7);
    // The terminal's command, pasted as in any field.
    w.app.ask(Req::HoldText("foot -e".into()));
    set(&mut w, "Terminal", 60.0);
    w.press(CTRL, Key::V);
    until(&mut w, "it is pasted", |app| app.settings.terminal == "foot -e");
    // Enter in a field is no answer, and Escape closes the sheet.
    w.press(NONE, Key::Enter);
    assert!(w.app.sheet.is_some());
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none());
    let now = w.app.settings.clone();
    saved(&mut w, |settings| *settings == now);
    w.run(Cmd::NewTab);
    let pane = w.app.tabs.pane();
    assert_eq!((pane.view, pane.zoom, pane.hidden(), pane.sort().folders_first), (View::Icons, 3, true, false));

    // It can't be saved: said in the sheet.
    let file = w.app.roots.config.join("file-explorer/settings");
    fs::write(&file, b"\xff").unwrap();
    w.run(Cmd::Settings);
    asks(&mut w);
    set(&mut w, "Folders first", 10.0);
    until(&mut w, "it says so", |app| app.unsaved.is_some());
    let labels = w.labels.clone();
    w.draw(Vec::new(), NONE);
    assert!(w.labels.iter().any(|(label, _)| label.starts_with("The settings can't be saved")), "{labels:?}");
}

#[test]
fn one_click_and_the_terminal_are_as_the_settings_say_at_once() {
    let mut w = Window::new("settings-open", &[]);
    w.size = vec2(900.0, 700.0);
    let desktop = super::open::Standin::new(&mut w);
    use crate::ui::open::Ask;
    w.draw(Vec::new(), NONE);
    let file = w.labels.iter().find(|(label, _)| label.starts_with("a.txt, ")).map(|(_, row)| row.center()).unwrap();
    // As it is at first: a click selects, and the terminal is the first one found.
    w.click_at(file, PointerButton::Primary, NONE);
    desktop.none(&mut w);
    w.press(Modifiers::SHIFT, Key::F4);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Terminal(w.home.clone(), String::new())]);
    // Changed in the sheet, both hold for the pane that is open, with nothing started anew.
    w.press(CTRL, Key::Comma);
    asks(&mut w);
    set(&mut w, "Open with one click", 10.0);
    w.app.ask(Req::HoldText("foot -e fish".into()));
    set(&mut w, "Terminal", 60.0);
    w.press(CTRL, Key::V);
    until(&mut w, "it is pasted", |app| app.settings.terminal == "foot -e fish");
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none() && w.app.settings.single_click);
    w.app.tabs.pane_mut().select_none();
    w.click_at(file, PointerButton::Primary, NONE);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Launch("edit".into(), vec![w.home.join("a.txt")])]);
    w.press(Modifiers::SHIFT, Key::F4);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Terminal(w.home.clone(), "foot -e fish".into())]);
    saved(&mut w, |settings| settings.single_click && settings.terminal == "foot -e fish");
}

#[test]
fn a_folder_opens_in_a_window_of_its_own() {
    // In place of the worker's own answer, which starts the program: where the window would be.
    fn answer(req: Req, roots: &Roots) -> Vec<Reply> {
        match req {
            Req::NewWindow(place) => vec![Reply::Failed(format!("a window at {place:?}"))],
            req => worker::answer(req, roots),
        }
    }
    let mut w = Window::new("new-window", &[]);
    let home = w.home.clone();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), answer);
    let entry = |w: &Window| menu::context(&w.app, true).into_iter().find_map(|item| if let menu::MenuItem::Cmd { cmd: Cmd::OpenInNewWindow, enabled, .. } = item { Some(enabled) } else { None });
    let window = |w: &mut Window, at: Option<PathBuf>| {
        let want = format!("a window at {at:?}");
        until(w, &want, |app| app.said.as_ref().is_some_and(|(said, _)| *said == want));
        w.app.said = None;
    };
    select(&mut w, &["sub"]);
    assert_eq!(entry(&w), Some(true));
    w.run(Cmd::OpenInNewWindow);
    window(&mut w, Some(home.join("sub")));
    // As Ctrl+N does for the folder shown. Of a file there is no window.
    w.press(CTRL, Key::N);
    window(&mut w, Some(home.clone()));
    select(&mut w, &["a.txt"]);
    assert_eq!(entry(&w), None);
    w.run(Cmd::OpenInNewWindow);
    for _ in 0..5 {
        w.draw(Vec::new(), NONE);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(w.app.said, None);
}

#[test]
fn thumbnails_are_made_once_they_are_wanted() {
    let mut w = Window::new("thumbs-setting", &[]);
    w.app.choose(Settings { thumbnails: false, ..w.app.settings.clone() });
    crate::thumbs::write(&w.home.join("p.png"), &egui::ColorImage::filled([300, 200], egui::Color32::RED), &crate::thumbs::Meta { uri: String::new(), mtime: 0, size: None }).unwrap();
    lists(&mut w, &["sub", "a.txt", "p.png"]);
    let e = w.app.tabs.pane().entries()[2].clone();
    let comes = |w: &mut Window| {
        (0..200).any(|_| {
            let there = w.app.icons.thumbs.get(&e, "image/png", 100).is_some();
            w.draw(Vec::new(), NONE);
            std::thread::sleep(Duration::from_millis(2));
            there
        })
    };
    let settled = |w: &mut Window| until(w, "they are made anew", |app| app.session.thumbs_due.is_none());
    settled(&mut w);
    assert!(!comes(&mut w));
    w.app.choose(Settings { thumbnails: true, ..w.app.settings.clone() });
    settled(&mut w);
    assert!(comes(&mut w));
    // Nothing is over a limit of none, and under it nothing is.
    w.app.choose(Settings { thumbnail_limit_mb: 0, ..w.app.settings.clone() });
    assert!(comes(&mut w), "not with each key");
    settled(&mut w);
    assert!(!comes(&mut w));
}

#[test]
fn each_folder_keeps_its_view_over_a_restart() {
    let mut w = Window::new("views", &["sub"]);
    // Off, nothing is kept.
    w.run(Cmd::SetView(View::Icons));
    w.run(Cmd::SetView(View::List));
    assert_eq!(w.app.views, Views::default());
    w.app.choose(Settings { per_folder_view: true, ..w.app.settings.clone() });
    let how = |w: &Window| {
        let pane = w.app.tabs.pane();
        (pane.view, pane.zoom, pane.sort().key, pane.sort().descending, pane.group())
    };
    let plain = (View::List, pane::ZOOM, SortKey::Name, false, GroupBy::None);
    let own = (View::Icons, pane::ZOOM + 1, SortKey::Size, true, GroupBy::Kind);
    for cmd in [Cmd::SetView(View::Icons), Cmd::ZoomIn, Cmd::SortBy(SortKey::Size), Cmd::SortBy(SortKey::Size), Cmd::GroupBy(GroupBy::Kind)] {
        w.run(cmd);
    }
    assert_eq!(how(&w), own);
    // Another folder begins as new ones do, and this one is as it was left, however it is come to.
    w.run(Cmd::Up);
    assert_eq!(how(&w), plain);
    w.run(Cmd::Go(Place::Recent));
    w.run(Cmd::Back);
    assert_eq!(how(&w), plain);
    w.run(Cmd::Back);
    assert_eq!(how(&w), own);
    w.run(Cmd::NewTab);
    assert_eq!(how(&w), own);
    // The settings' view is for the folders without one of their own.
    w.app.choose(Settings { view: View::Columns, ..w.app.settings.clone() });
    assert_eq!(how(&w), own);
    w.run(Cmd::Up);
    assert_eq!(how(&w).0, View::Columns);
    // In the columns the focus goes from one to the next, and the view stays.
    select(&mut w, &["sub"]);
    w.draw(Vec::new(), NONE);
    w.settle();
    w.press(NONE, Key::ArrowRight);
    assert_eq!((w.shown().0.as_str(), how(&w).0), ("sub", View::Columns));

    let dir = w.home.parent().unwrap().to_owned();
    let Window { app, _dir, .. } = w;
    drop(app); // writes what is to be kept
    std::mem::forget(_dir);
    let mut w = Window::open(dir, &["sub"]);
    assert_eq!(how(&w), own);
    w.run(Cmd::Up);
    assert_eq!(how(&w).0, View::Columns);
}
