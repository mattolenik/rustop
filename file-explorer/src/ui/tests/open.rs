//! Opening in the window. Nothing here starts an application, a terminal or a dialog: a stand-in is asked in their place.

use super::ops::{asks, ends, select, until};
use super::*;
use crate::apps::Apps;
use crate::ui::open::{Ask, Desktop};
use std::sync::{Arc, Mutex};

const SHIFT: Modifiers = Modifiers::SHIFT;

/// Notes what is asked, and answers with `answer`; a dialog stays open for as long as `person` is locked.
pub(super) struct Standin {
    pub(super) asked: Arc<Mutex<Vec<Ask>>>,
    pub(super) answer: Arc<Mutex<Result<Option<PathBuf>, String>>>,
    person: Arc<Mutex<()>>,
    /// Whether the person cancels the choice of an application.
    cancels: Arc<Mutex<bool>>,
}

impl Standin {
    pub(super) fn new(w: &mut Window) -> Standin {
        let standin = Standin { asked: Default::default(), answer: Arc::new(Mutex::new(Ok(None))), person: Default::default(), cancels: Default::default() };
        let (asked, answer, person, cancels) = (standin.asked.clone(), standin.answer.clone(), standin.person.clone(), standin.cancels.clone());
        let ask = move |ask: Ask| {
            let dialog = !matches!(ask, Ask::Launch(..) | Ask::Terminal(..) | Ask::SetDefault(..));
            let chosen = if let Ask::Choose(file) = &ask { Some(file.clone()) } else { None };
            asked.lock().unwrap().push(ask);
            if dialog {
                drop(person.lock().unwrap());
            }
            if chosen.is_some() {
                return Ok(chosen.filter(|_| !*cancels.lock().unwrap()));
            }
            answer.lock().unwrap().clone()
        };
        let apps_for = |mime: &str| match mime {
            "text/plain" => Apps { default: Some("edit".into()), others: vec!["view".into(), "gone".into()] },
            "application/pdf" => Apps { default: Some("view".into()), others: vec![] },
            "image/png" => Apps { default: Some("gone".into()), others: vec![] },
            "text/markdown" => Apps { default: Some("edit".into()), others: vec![] },
            _ => Apps::default(),
        };
        let look_up = |id: &str| (id != "gone").then(|| (format!("The {id}or"), None));
        w.app.opening.desktop = Desktop { ask: Arc::new(ask), apps_for, look_up };
        standin
    }

    /// Waits until so many things were asked, and forgets them.
    pub(super) fn asked(&self, w: &mut Window, n: usize) -> Vec<Ask> {
        until(w, &format!("{n} asked"), |_| self.asked.lock().unwrap().len() >= n);
        self.none(w);
        let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
        assert_eq!(asked.len(), n, "{asked:?}");
        asked.sort_by_key(|ask| format!("{ask:?}"));
        asked
    }

    /// A moment in which something more would have been asked.
    pub(super) fn none(&self, w: &mut Window) {
        let before = self.asked.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(60));
        w.draw(Vec::new(), NONE);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(self.asked.lock().unwrap().len(), before, "{:?}", self.asked.lock().unwrap());
    }
}

/// A window on home with these files too, which are empty.
fn window(tag: &str, files: &[&str]) -> (Window, Standin) {
    let mut w = Window::new(tag, &[]);
    for file in files {
        fs::write(w.home.join(file), "").unwrap();
    }
    w.run(Cmd::Reload);
    until(&mut w, "the files are listed", |app| files.iter().all(|file| app.tabs.pane().lists(&app.roots.home.join(file))));
    let standin = Standin::new(&mut w);
    (w, standin)
}

fn launch(w: &Window, app: &str, files: &[&str]) -> Ask {
    Ask::Launch(app.into(), files.iter().map(|file| w.home.join(file)).collect())
}

/// Where an item's name is in the list.
fn row(w: &mut Window, name: &str) -> egui::Pos2 {
    w.draw(Vec::new(), NONE);
    w.labels.iter().find(|(label, _)| label.starts_with(&format!("{name}, "))).unwrap_or_else(|| panic!("no {name} in {:?}", w.labels)).1.center()
}

#[test]
fn files_open_with_the_default_of_their_type_each_application_once() {
    let (mut w, desktop) = window("open", &["b.txt", "c.pdf", "d.md", "e.pdf"]);
    // A double click, and Enter.
    let row = row(&mut w, "a.txt");
    for _ in 0..2 {
        w.button(row, PointerButton::Primary, true, NONE);
        w.button(row, PointerButton::Primary, false, NONE);
    }
    let one = launch(&w, "edit", &["a.txt"]);
    assert_eq!(desktop.asked(&mut w, 1), [one]);
    // Two types can have one application, and it gets all of them; the folder among them has a tab.
    select(&mut w, &["sub", "a.txt", "b.txt", "c.pdf", "d.md", "e.pdf"]);
    w.press(NONE, Key::Enter);
    let both = [launch(&w, "edit", &["a.txt", "b.txt", "d.md"]), launch(&w, "view", &["c.pdf", "e.pdf"])];
    assert_eq!(desktop.asked(&mut w, 2), both);
    assert_eq!(w.tabs(), "Home [sub]");
    w.run(Cmd::CloseTabAt(1));
    // What could not be started is said.
    *desktop.answer.lock().unwrap() = Err("The editor could not be started".into());
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Enter);
    until(&mut w, "it is said", |app| app.said.as_ref().is_some_and(|(said, _)| said == "The editor could not be started"));
    desktop.asked(&mut w, 1);
    // Folders, several: each in a tab of its own, and nothing is asked.
    fs::create_dir(w.home.join("sub2")).unwrap();
    until(&mut w, "it is listed", |app| app.tabs.pane().lists(&app.roots.home.join("sub2")));
    select(&mut w, &["sub", "sub2"]);
    w.press(NONE, Key::Enter);
    assert_eq!(w.tabs(), "Home [sub] sub2");
    w.run(Cmd::CloseTabAt(2));
    w.run(Cmd::CloseTabAt(1));
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Enter);
    assert_eq!(w.shown().0, "sub");
    desktop.none(&mut w);
}

#[test]
fn what_could_run_is_opened_like_any_file() {
    use std::os::unix::fs::PermissionsExt;
    let (mut w, desktop) = window("open-run", &["x.desktop", "run.txt"]);
    fs::write(w.home.join("script"), "#!/bin/sh\ntouch ran\n").unwrap();
    fs::write(w.home.join("x.desktop"), "[Desktop Entry]\nType=Application\nName=x\nExec=touch ran\n").unwrap();
    for file in ["script", "x.desktop", "run.txt"] {
        fs::set_permissions(w.home.join(file), fs::Permissions::from_mode(0o755)).unwrap();
    }
    until(&mut w, "it is listed", |app| app.tabs.pane().lists(&app.roots.home.join("script")));
    select(&mut w, &["script", "x.desktop", "run.txt"]);
    w.press(NONE, Key::Enter);
    // The two have no application here, so it is asked for.
    let asked = desktop.asked(&mut w, 3);
    assert_eq!(asked, [Ask::Choose(w.home.join("script")), Ask::Choose(w.home.join("x.desktop")), launch(&w, "edit", &["run.txt"])]);
    assert!(!w.home.join("ran").exists());
}

#[test]
fn what_has_no_application_is_asked_about_in_one_dialog_at_a_time() {
    let (mut w, desktop) = window("open-choose", &["one.nosuchtype", "two.nosuchtype"]);
    fs::write(w.home.join("one.nosuchtype"), "a\0b").unwrap();
    fs::write(w.home.join("two.nosuchtype"), "a\0b").unwrap();
    let person = desktop.person.clone();
    let deciding = person.lock().unwrap();
    select(&mut w, &["one.nosuchtype", "two.nosuchtype"]);
    w.press(NONE, Key::Enter);
    let choose = |w: &Window, file: &str| Ask::Choose(w.home.join(file));
    // The second waits for the first, and so does whoever asks again: that is said.
    let first = choose(&w, "one.nosuchtype");
    assert_eq!(desktop.asked(&mut w, 1), [first]);
    w.press(NONE, Key::Enter);
    until(&mut w, "it is said", |app| app.said.as_ref().is_some_and(|(said, _)| said == "A dialog for that is open already"));
    w.run(Cmd::OpenWithOther);
    desktop.none(&mut w);
    // The window goes on meanwhile, and another kind of dialog opens.
    w.run(Cmd::Email);
    let files = ["one.nosuchtype", "two.nosuchtype"].map(|file| w.home.join(file)).to_vec();
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Email(files)]);
    drop(deciding);
    let second = choose(&w, "two.nosuchtype");
    assert_eq!(desktop.asked(&mut w, 1), [second]);
    until(&mut w, "both are closed", |app| app.opening.idle());
    // Then it opens again.
    select(&mut w, &["two.nosuchtype"]);
    w.run(Cmd::OpenWithOther);
    let again = choose(&w, "two.nosuchtype");
    assert_eq!(desktop.asked(&mut w, 1), [again]);
    until(&mut w, "it is closed", |app| app.opening.idle());
    // Cancelled, the rest are not asked about.
    *desktop.cancels.lock().unwrap() = true;
    select(&mut w, &["one.nosuchtype", "two.nosuchtype"]);
    w.press(NONE, Key::Enter);
    let only = choose(&w, "one.nosuchtype");
    assert_eq!(desktop.asked(&mut w, 1), [only]);
    until(&mut w, "it is closed too", |app| app.opening.idle());
}

#[test]
fn a_default_that_is_not_there_is_said_and_another_asked_for() {
    let (mut w, desktop) = window("open-gone", &["p.png"]);
    select(&mut w, &["a.txt", "p.png"]);
    w.press(NONE, Key::Enter);
    let asked = [Ask::Choose(w.home.join("p.png")), launch(&w, "edit", &["a.txt"])];
    assert_eq!(desktop.asked(&mut w, 2), asked);
    assert_eq!(said(&w), "gone, which these files open with, was not found");
}

#[test]
fn a_file_in_the_trash_is_not_opened_and_a_folder_is_looked_into() {
    let (mut w, desktop) = window("open-trash", &[]);
    w.run(Cmd::Go(Place::Trash));
    let trashed = [Entry::bare(w.home.join("sub"), Kind::Folder), Entry::bare(w.home.join("a.txt"), Kind::File)];
    w.app.tabs.pane_mut().loaded(&Place::Trash, Ok(trashed.to_vec()));
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Enter);
    assert_eq!((said(&w), w.app.tabs.pane().place()), ("Restore it to open it", &Place::Trash));
    desktop.none(&mut w);
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Enter);
    assert_eq!(w.shown().0, "sub");
}

#[test]
fn in_the_trash_what_opens_is_refused_and_what_copies_out_is_not() {
    use super::trashed::{held, trash_folder, trashed};
    // Two of one name, so that the second has another in the Trash; and a folder.
    let mut w = trashed("open-gate", &["a.txt", "sub"]);
    fs::write(w.home.join("a.txt"), "second").unwrap();
    trash::put(&w.home.join("a.txt"), &trash::Roots::of(&w.app.roots), std::time::SystemTime::now()).unwrap();
    until(&mut w, "all are listed", |app| app.tabs.pane().entries().len() == 3);
    let desktop = Standin::new(&mut w);
    let second = w.app.tabs.pane().entries().iter().position(|e| e.path.ends_with("a 2.txt")).unwrap();
    let refused = |w: &mut Window, cmd: Cmd, why: &str| {
        w.app.said = None;
        w.run(cmd.clone());
        assert_eq!((said(w), w.app.jobs.len()), (why, 0), "{cmd:?}");
    };
    w.app.tabs.pane_mut().click(second, Default::default());
    for cmd in [Cmd::OpenWith("edit".into()), Cmd::OpenWithOther, Cmd::Email, Cmd::Print] {
        refused(&mut w, cmd, "Restore it to open it");
    }
    refused(&mut w, Cmd::MoveTo, "Use Restore to move it out of the Trash");
    refused(&mut w, Cmd::OpenTerminal, "A terminal is not opened in the Trash");
    // A double click, and Enter in Quick Look.
    let row = row(&mut w, "a.txt");
    for _ in 0..2 {
        w.button(row, PointerButton::Primary, true, NONE);
        w.button(row, PointerButton::Primary, false, NONE);
    }
    assert_eq!(said(&w), "Restore it to open it");
    w.app.said = None;
    w.app.tabs.pane_mut().click(second, Default::default());
    w.press(NONE, Key::Space);
    w.draw(Vec::new(), NONE);
    assert!(w.app.quick.is_some());
    w.press(NONE, Key::Enter);
    assert_eq!((said(&w), w.app.quick.is_none()), ("Restore it to open it", true));
    desktop.none(&mut w);
    // Its menu has no Open with, and looks for no applications.
    w.app.offer_apps();
    desktop.none(&mut w);
    assert!(!offered_at_all(&w));

    // Copy to… copies out, under the name it had; the Trash keeps what it has.
    fs::create_dir(w.home.join("out")).unwrap();
    *desktop.answer.lock().unwrap() = Ok(Some(w.home.join("out")));
    w.app.tabs.pane_mut().click(second, Default::default());
    w.run(Cmd::CopyTo);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Folder("Copy “a.txt” to".into(), None)]);
    until(&mut w, "it is copied", |app| app.running() == 0 && app.roots.home.join("out/a.txt").is_file());
    assert_eq!((fs::read_to_string(w.home.join("out/a.txt")).unwrap(), held(&w)), ("second".into(), (3, 3)));

    // In a trashed folder that is looked into, files open as anywhere; nothing is moved out of it, and no terminal opens.
    select(&mut w, &["sub"]);
    w.press(NONE, Key::Enter);
    let inside = trash_folder(&w).join("files/sub");
    assert_eq!(w.app.tabs.pane().place(), &Place::Folder(inside.clone()));
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::Enter);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Launch("edit".into(), vec![inside.join("f.txt")])]);
    w.run(Cmd::OpenWith("view".into()));
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Launch("view".into(), vec![inside.join("f.txt")])]);
    w.run(Cmd::Email);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Email(vec![inside.join("f.txt")])]);
    until(&mut w, "the dialog is closed", |app| app.opening.idle());
    refused(&mut w, Cmd::MoveTo, "What is in the Trash can't be changed: restore it first");
    refused(&mut w, Cmd::OpenTerminal, "A terminal is not opened in the Trash");
    // The dialog does not begin in the trashed folder, where nothing can be put: at Home.
    w.run(Cmd::CopyTo);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Folder("Copy “f.txt” to".into(), Some(w.home.clone()))]);
    until(&mut w, "it is copied too", |app| app.running() == 0 && app.roots.home.join("out/f.txt").is_file());
    assert!(inside.join("f.txt").is_file());

    // A folder in a trash that is chosen all the same takes nothing: not a copy from there, nor a move from elsewhere.
    let within = |folder: &Path| fs::read_dir(folder).unwrap().count();
    let (files, before) = (trash_folder(&w).join("files"), (within(&inside), within(&trash_folder(&w).join("files"))));
    let unchanged = |w: &mut Window, cmd: Cmd, chosen: &Path| {
        *desktop.answer.lock().unwrap() = Ok(Some(chosen.into()));
        w.app.said = None;
        w.run(cmd.clone());
        desktop.asked(w, 1);
        until(w, "it is refused", |app| app.said.as_ref().is_some_and(|(said, _)| said == "What is in the Trash can't be changed: restore it first"));
        assert_eq!(w.app.jobs.len(), 0, "{cmd:?}");
    };
    unchanged(&mut w, Cmd::CopyTo, &inside);
    w.run(Cmd::Go(Place::Folder(w.home.clone())));
    select(&mut w, &["out"]);
    for chosen in [&inside, &files] {
        unchanged(&mut w, Cmd::MoveTo, chosen);
        unchanged(&mut w, Cmd::CopyTo, chosen);
    }
    assert_eq!(((within(&inside), within(&files)), w.home.join("out").is_dir()), (before, true));
}

#[test]
fn archives_are_extracted_into_a_folder_that_is_chosen() {
    let (mut w, desktop) = window("open-extract", &[]);
    let packed = |archive: &str, files: &[&str]| std::process::Command::new("bsdtar").arg("-cf").arg(w.home.join(archive)).arg("-C").arg(&w.home).args(files).status().is_ok_and(|status| status.success());
    if !packed("one.tar", &["a.txt"]) || !packed("two.tar", &["sub/f.txt"]) {
        return eprintln!("bsdtar is missing: nothing is unpacked");
    }
    fs::create_dir(w.home.join("out")).unwrap();
    until(&mut w, "they are listed", |app| app.tabs.pane().lists(&app.roots.home.join("two.tar")));
    let offered = |w: &Window| menu::context(&w.app, true).iter().any(|item| matches!(item, menu::MenuItem::Cmd { cmd: Cmd::ExtractTo, .. }));
    // Only where all that is selected is archives.
    select(&mut w, &["one.tar", "a.txt"]);
    assert!(!offered(&w));
    w.run(Cmd::ExtractTo);
    desktop.none(&mut w);
    select(&mut w, &["one.tar", "two.tar"]);
    assert!(offered(&w));
    // Cancelled, nothing is unpacked. One dialog for a folder at a time, as for Copy to….
    let person = desktop.person.clone();
    let deciding = person.lock().unwrap();
    w.run(Cmd::ExtractTo);
    let asked = Ask::Folder("Extract 2 items to".into(), Some(w.home.clone()));
    assert_eq!(desktop.asked(&mut w, 1), std::slice::from_ref(&asked));
    w.run(Cmd::CopyTo);
    until(&mut w, "it is said", |app| app.said.as_ref().is_some_and(|(said, _)| said == "A dialog for that is open already"));
    drop(deciding);
    until(&mut w, "it is closed", |app| app.opening.idle());
    assert_eq!(w.app.jobs.len(), 0);
    // Chosen: each straight into it, with no folder of its own.
    *desktop.answer.lock().unwrap() = Ok(Some(w.home.join("out")));
    w.run(Cmd::ExtractTo);
    assert_eq!(desktop.asked(&mut w, 1), [asked]);
    until(&mut w, "both are unpacked", |app| app.running() == 0 && app.roots.home.join("out/a.txt").is_file() && app.roots.home.join("out/sub/f.txt").is_file());
    assert!(!w.home.join("out/one").exists() && !w.home.join("one").exists());
    // A folder in a trash is chosen: nothing is unpacked into it.
    let trashed = super::trashed::trash_folder(&w).join("files/kept");
    fs::create_dir_all(&trashed).unwrap();
    *desktop.answer.lock().unwrap() = Ok(Some(trashed.clone()));
    w.app.said = None;
    w.run(Cmd::ExtractTo);
    desktop.asked(&mut w, 1);
    until(&mut w, "it is refused", |app| app.said.as_ref().is_some_and(|(said, _)| said == "What is in the Trash can't be changed: restore it first"));
    assert_eq!((w.app.jobs.len(), fs::read_dir(&trashed).unwrap().count()), (0, 0));
}

/// Whether the selection's menu has Open with ▸.
fn offered_at_all(w: &Window) -> bool {
    menu::context(&w.app, true).iter().any(|item| matches!(item, menu::MenuItem::Sub(label, _) if label == "Open with"))
}

#[test]
fn looking_for_applications_stops_with_its_menu_and_once_there_can_be_none() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let (mut w, _desktop) = window("open-stops", &["b.nosuchtype", "c.pdf"]);
    w.app.opening.desktop.apps_for = |_| {
        ASKED.fetch_add(1, Ordering::Relaxed);
        Apps::default()
    };
    let (desktop, ctx) = (w.app.opening.desktop.clone(), w.app.ctx.clone());
    let files = ["a.txt", "b.nosuchtype", "c.pdf"].map(|file| w.home.join(file));
    let types = files.map(|file| mime::to_open(&file)); // as the worker finds them
    let look = |wanted: bool| crate::ui::open::choices(&desktop, &ctx, &types, || wanted).map(|choices| choices.len());
    assert_eq!((look(false), ASKED.load(Ordering::Relaxed)), (None, 0));
    assert_eq!((look(true), ASKED.load(Ordering::Relaxed)), (Some(0), 1), "the first type has none, so the others are not looked up");
}

#[test]
fn more_than_ten_are_asked_about() {
    let names: Vec<String> = (0..11).map(|n| format!("n{n:02}.txt")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut w, desktop) = window("open-many", &names);
    select(&mut w, &names);
    w.press(NONE, Key::Enter);
    asks(&mut w);
    assert!(w.find("Open 11 files?").is_some());
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none());
    desktop.none(&mut w);
    w.press(NONE, Key::Enter);
    asks(&mut w);
    w.press(NONE, Key::Enter);
    let all = launch(&w, "edit", &names);
    assert_eq!(desktop.asked(&mut w, 1), [all]);
    // With one application too: some are started once for each file.
    w.run(Cmd::OpenWith("view".into()));
    asks(&mut w);
    assert!(w.find("Open 11 files?").is_some());
    w.press(NONE, Key::Escape);
    desktop.none(&mut w);
    w.run(Cmd::OpenWith("view".into()));
    asks(&mut w);
    w.press(NONE, Key::Enter);
    let viewed = launch(&w, "view", &names);
    assert_eq!(desktop.asked(&mut w, 1), [viewed]);
    // As many dialogs one after the other, too.
    w.run(Cmd::OpenWithOther);
    asks(&mut w);
    w.press(NONE, Key::Escape);
    select(&mut w, &names[1..]);
    w.press(NONE, Key::Enter);
    let ten = launch(&w, "edit", &names[1..]);
    assert_eq!(desktop.asked(&mut w, 1), [ten]);
}

#[test]
fn a_file_opens_from_quick_look_a_search_and_recent() {
    let (mut w, desktop) = window("open-places", &["b.txt"]);
    select(&mut w, &["b.txt", "a.txt"]);
    w.press(NONE, Key::Space);
    w.draw(Vec::new(), NONE);
    assert!(w.app.quick.is_some());
    w.press(NONE, Key::Enter);
    let shown = launch(&w, "edit", &["a.txt"]);
    assert_eq!((desktop.asked(&mut w, 1), w.app.quick.is_none()), (vec![shown], true));
    let home = Place::Folder(w.home.clone());
    w.run(Cmd::SearchFor { pane: w.app.tabs.pane().id(), from: home, text: "f.t".into(), contents: false });
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::Enter);
    let found = launch(&w, "edit", &["sub/f.txt"]);
    assert_eq!(desktop.asked(&mut w, 1), [found]);
    // Of a search the terminal opens in the folder searched.
    w.press(SHIFT, Key::F4);
    let terminal = Ask::Terminal(w.home.clone(), String::new());
    assert_eq!(desktop.asked(&mut w, 1), [terminal]);

    fs::write(w.home.join("xbel"), format!("<bookmark href='file://{}/sub/f.txt' modified='2026-01-01T00:00:00Z'/>", w.home.display())).unwrap();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), super::search::recent);
    w.run(Cmd::Go(Place::Recent));
    select(&mut w, &["f.txt"]);
    w.press(NONE, Key::Enter);
    let used = launch(&w, "edit", &["sub/f.txt"]);
    assert_eq!(desktop.asked(&mut w, 1), [used]);
    w.press(SHIFT, Key::F4);
    desktop.none(&mut w);
}

/// What Open with ▸ has in it.
fn offered(w: &Window) -> Vec<String> {
    let menu = menu::context(&w.app, true);
    let Some(menu::MenuItem::Sub(_, items)) = menu.into_iter().find(|item| matches!(item, menu::MenuItem::Sub(label, _) if label == "Open with")) else { panic!("no Open with") };
    let label = |item| match item {
        menu::MenuItem::App { name, .. } => name,
        menu::MenuItem::Cmd { label, .. } => label,
        _ => "-".into(),
    };
    items.into_iter().map(label).collect()
}

#[test]
fn open_with_has_what_opens_all_of_them() {
    let (mut w, desktop) = window("open-with", &["b.txt", "c.pdf"]);
    let menu = |w: &mut Window, names: &[&str]| {
        w.press(NONE, Key::Escape);
        select(w, names);
        w.press(SHIFT, Key::F10);
        until(w, "the applications are known", |app| app.opening.offered.is_some());
        offered(w)
    };
    // The default first; one that is not installed is not offered.
    assert_eq!(menu(&mut w, &["a.txt", "b.txt"]), ["The editor", "The viewor", "-", "Other…"]);
    w.click("Open with", PointerButton::Primary, NONE);
    w.click("The viewor", PointerButton::Primary, NONE);
    let both = launch(&w, "view", &["a.txt", "b.txt"]);
    assert_eq!((desktop.asked(&mut w, 1), w.menu_open()), (vec![both], false));
    assert_eq!(menu(&mut w, &["a.txt", "c.pdf"]), ["The viewor", "-", "Other…"]);
    assert_eq!(menu(&mut w, &["sub"]), ["Other…"]);
    // What the menu before was of is not offered while it is looked for.
    w.app.opening.offered = None;
    assert_eq!(offered(&w), ["Looking for applications…", "-", "Other…"]);
}

#[test]
fn copy_to_and_move_to_a_folder_that_is_chosen() {
    let (mut w, desktop) = window("open-to", &["b.txt"]);
    let folder = |w: &Window, title: &str| Ask::Folder(title.into(), Some(w.home.clone()));
    // Cancelled.
    select(&mut w, &["a.txt"]);
    w.run(Cmd::CopyTo);
    let asked = folder(&w, "Copy “a.txt” to");
    assert_eq!(desktop.asked(&mut w, 1), [asked]);
    assert_eq!((w.app.running(), said(&w)), (0, ""));
    // What was selected when it was asked for, whatever is by the time a folder is chosen; one dialog at a time.
    *desktop.answer.lock().unwrap() = Ok(Some(w.home.join("sub")));
    let person = desktop.person.clone();
    let deciding = person.lock().unwrap();
    select(&mut w, &["a.txt", "b.txt"]);
    w.run(Cmd::CopyTo);
    select(&mut w, &["sub"]);
    w.run(Cmd::MoveTo);
    let asked = folder(&w, "Copy 2 items to");
    assert_eq!(desktop.asked(&mut w, 1), [asked]);
    drop(deciding);
    until(&mut w, "they are copied", |app| app.running() == 0 && app.undo.len() == 1);
    assert!(["a.txt", "b.txt", "sub/a.txt", "sub/b.txt"].iter().all(|file| w.home.join(file).is_file()));
    // Moved, and undone.
    fs::write(w.home.join("m.txt"), "").unwrap();
    until(&mut w, "it is listed", |app| app.tabs.pane().lists(&app.roots.home.join("m.txt")));
    select(&mut w, &["m.txt"]);
    w.run(Cmd::MoveTo);
    until(&mut w, "it is moved", |app| app.running() == 0 && app.undo.len() == 2);
    assert!(w.home.join("sub/m.txt").is_file() && !w.home.join("m.txt").exists());
    w.press(CTRL, Key::Z);
    ends(&mut w);
    assert!(w.home.join("m.txt").is_file());
    // No portal.
    *desktop.answer.lock().unwrap() = Err("no session bus".into());
    select(&mut w, &["a.txt"]);
    w.run(Cmd::MoveTo);
    until(&mut w, "it is said", |app| app.said.as_ref().is_some_and(|(said, _)| said == "no session bus"));
}

#[test]
fn e_mail_takes_files_and_print_one_pdf() {
    let (mut w, desktop) = window("open-mail", &["b.pdf", "c.pdf"]);
    let has = |w: &mut Window, names: &[&str]| {
        select(w, names);
        let menu = menu::context(&w.app, true);
        ["E-mail…", "Print…"].map(|entry| menu.iter().any(|item| matches!(item, menu::MenuItem::Cmd { label, .. } if label == entry)))
    };
    assert_eq!(has(&mut w, &["a.txt"]), [true, false]);
    assert_eq!(has(&mut w, &["b.pdf", "c.pdf"]), [true, false]);
    assert_eq!(has(&mut w, &["sub", "a.txt"]), [false, false]);
    w.run(Cmd::Email); // not a folder, whatever asks for it
    w.run(Cmd::Print);
    desktop.none(&mut w);
    assert_eq!(has(&mut w, &["b.pdf"]), [true, true]);
    w.run(Cmd::Print);
    let pdf = w.home.join("b.pdf");
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Print(pdf.clone())]);
    w.run(Cmd::Email);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::Email(vec![pdf])]);
}

#[test]
fn the_terminal_opens_in_the_folder_shown_with_the_setting_s_command() {
    let (mut w, desktop) = window("open-terminal", &[]);
    w.app.settings.terminal = "foot -e fish".into();
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.press(SHIFT, Key::F4);
    let terminal = Ask::Terminal(w.home.join("sub"), "foot -e fish".into());
    assert_eq!(desktop.asked(&mut w, 1), [terminal]);
}

#[test]
fn one_click_opens_as_a_setting() {
    let (mut w, desktop) = window("open-click", &[]);
    w.app.settings.single_click = true;
    let file = row(&mut w, "a.txt");
    w.click_at(file, PointerButton::Primary, NONE);
    let one = launch(&w, "edit", &["a.txt"]);
    assert_eq!(desktop.asked(&mut w, 1), [one]);
    let folder = row(&mut w, "sub");
    w.click_at(folder, PointerButton::Primary, NONE);
    assert_eq!(w.shown().0, "sub");
}

#[test]
fn a_menu_that_the_window_is_too_low_for_scrolls_to_what_the_keys_reach() {
    let (mut w, _desktop) = window("open-low", &[]);
    w.size = vec2(700.0, 360.0);
    select(&mut w, &["a.txt"]);
    w.press(SHIFT, Key::F10);
    let last = |w: &mut Window| w.find("Properties").unwrap().bottom();
    assert!(last(&mut w) > 360.0, "it is cut off");
    down_to_last(&mut w, "Properties");
    assert!(last(&mut w) <= 360.0);
}

/// Goes down a menu with the arrow until its last entry has the keyboard, and lets it scroll there.
fn down_to_last(w: &mut Window, entry: &str) {
    for _ in 0..60 {
        w.press(NONE, Key::ArrowDown);
        let at = w.find(entry).unwrap_or_else(|| panic!("no {entry} in {:?}", w.labels));
        let focused = w.app.ctx.memory(|m| m.focused()).and_then(|id| w.app.ctx.read_response(id));
        if focused.is_some_and(|focused| at.contains(focused.rect.center())) {
            for _ in 0..20 {
                w.draw(Vec::new(), NONE); // it moves there in steps
            }
            return;
        }
    }
    panic!("Down does not reach {entry}");
}

#[test]
fn the_toolbar_s_menu_scrolls_in_the_lowest_window() {
    let (mut w, _desktop) = window("open-more", &[]);
    w.size = vec2(520.0, 360.0);
    w.click("More", PointerButton::Primary, NONE);
    assert!(w.menu_open());
    // It has more than there is room for under its button: what is below that is reached with the arrows, and seen.
    let last = |w: &mut Window| w.find("Settings…").unwrap();
    assert!(last(&mut w).bottom() > 360.0, "it would be cut off");
    down_to_last(&mut w, "Settings…");
    let (settings, button) = (last(&mut w), w.find("More").unwrap());
    assert!(settings.bottom() <= 360.0 && settings.top() > button.bottom(), "{settings:?}");
    w.press(NONE, Key::Enter);
    w.draw(Vec::new(), NONE);
    assert!(matches!(w.app.sheet, Some(sheets::Sheet::Settings(_))) && !w.menu_open());
}

#[test]
fn as_many_folders_as_a_launch_opens_are_opened_at_once_beside_the_files() {
    let mut w = Window::new("open-folders", &["sub"]);
    let desktop = Standin::new(&mut w);
    for n in 10..32 {
        fs::create_dir(w.home.join(format!("sub/d{n}"))).unwrap();
    }
    until(&mut w, "they are listed", |app| app.tabs.pane().entries().len() == 24);
    w.press(CTRL, Key::A);
    w.press(NONE, Key::Enter);
    desktop.asked(&mut w, 1); // f.txt
    assert_eq!((w.app.tabs.len(), w.shown().0.as_str(), said(&w)), (1 + crate::request::MOST, "sub/d10", "20 folders are shown, 3 more are not"));
}
