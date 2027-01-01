//! Properties with the permissions, Compress… and Extract here, against real files.

use super::ops::{asks, ends, lists, select, until};
use super::*;
use crate::pane::Mods;
use sheets::Sheet;
use std::os::unix::fs::{PermissionsExt, symlink};

const ALT: Modifiers = Modifiers::ALT;

fn mode(w: &Window, name: &str) -> u32 {
    fs::metadata(w.home.join(name)).unwrap().permissions().mode() & 0o7777
}

fn set(w: &Window, name: &str, mode: u32) {
    fs::set_permissions(w.home.join(name), fs::Permissions::from_mode(mode)).unwrap();
}

/// What a line of the sheet says.
fn line(app: &App, name: &str) -> Option<String> {
    let Some(Sheet::Properties(of)) = &app.sheet else { return None };
    of.lines().into_iter().find(|(line, _)| *line == name).map(|(_, text)| text)
}

/// Opens the sheet of what is selected, until its facts are read.
fn properties(w: &mut Window) {
    w.press(ALT, Key::Enter);
    asks(w);
    until(w, "the facts are read", |app| matches!(&app.sheet, Some(Sheet::Properties(of)) if of.read));
}

fn sheet_name(w: &Window) -> &str {
    match &w.app.sheet {
        Some(Sheet::Compress(compress)) => &compress.name,
        _ => "",
    }
}

#[test]
fn what_is_known_of_a_file_a_folder_a_link_and_several() {
    let mut w = Window::new("properties", &["sub"]);
    fs::write(w.home.join("sub/deep/more"), "12345").unwrap();
    fs::write(w.home.join("sub/script"), "#!/bin/sh\n").unwrap();
    symlink("script", w.home.join("sub/to script")).unwrap();
    lists(&mut w, &["deep", "f.txt", "script", "to script"]);
    let sub = w.home.join("sub").display().to_string();
    // Its name tells nothing, what is in it does.
    select(&mut w, &["script"]);
    properties(&mut w);
    assert_eq!(["Type", "Location", "Size"].map(|name| line(&w.app, name)), [Some("text/x-shellscript".into()), Some(sub.clone()), Some("10 B".into())]);
    assert!(line(&w.app, "Modified").is_some() && line(&w.app, "Points to").is_none());
    // Nothing is to be applied, so Enter closes it; the view under it does nothing with the key.
    w.press(NONE, Key::Enter);
    assert!(w.app.sheet.is_none() && w.app.jobs.is_empty() && w.shown() == at("sub", &["script"]));

    // A folder counts up what is in it.
    select(&mut w, &["deep"]);
    properties(&mut w);
    until(&mut w, "the folder is summed", |app| line(app, "Size").is_some_and(|size| !size.contains("counting")));
    assert_eq!(line(&w.app, "Size").as_deref(), Some("4 items · 19 B")); // `listed`, `.hidden` (7), `broken` (7) and `more`
    w.press(NONE, Key::Escape);

    // A link is itself: it has no size of a file, and only its target's permissions, to be looked at.
    select(&mut w, &["to script"]);
    properties(&mut w);
    assert_eq!((line(&w.app, "Points to").as_deref(), line(&w.app, "Size")), (Some("script"), None));
    assert!(w.find("Owner: Read").is_some() && w.find("Apply").is_none(), "{:?}", w.labels);
    let before = mode(&w, "sub/script");
    w.click("Owner: Execute", PointerButton::Primary, NONE);
    w.click("Close", PointerButton::Primary, NONE);
    assert_eq!((w.app.sheet.is_none(), w.app.jobs.len(), mode(&w, "sub/script")), (true, 0, before));

    // Several: how many, how much; the folder too with what is in it.
    select(&mut w, &["deep", "script", "f.txt"]);
    properties(&mut w);
    until(&mut w, "they are summed", |app| line(app, "Size").is_some_and(|size| !size.contains("counting")));
    assert_eq!((line(&w.app, "Size").as_deref(), line(&w.app, "Location")), (Some("3 items here, 7 with what is inside · 29 B"), Some(sub)));
    assert!(w.find("3 items").is_some());
    w.press(NONE, Key::Escape);

    // Nothing selected: the folder shown.
    w.app.tabs.pane_mut().select_none();
    properties(&mut w);
    assert_eq!(line(&w.app, "Location"), Some(w.home.display().to_string()));
    w.press(NONE, Key::Escape);

    // A link that leads nowhere has no permissions at all; and what is gone meanwhile says so.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
    select(&mut w, &["broken"]);
    properties(&mut w);
    assert!(w.find("Owner: Read").is_none() && w.find("Broken link").is_some());
    w.press(NONE, Key::Escape);
    select(&mut w, &["more"]);
    fs::remove_file(w.home.join("sub/deep/more")).unwrap();
    w.app.run(Cmd::Properties);
    asks(&mut w);
    until(&mut w, "it is said to be gone", |app| line(app, "Type").is_none());
    w.draw(Vec::new(), NONE);
    assert!(w.labels.iter().any(|(label, _)| label.starts_with("It can't be read: ")) && w.find("Apply").is_none(), "{:?}", w.labels);
}

#[test]
fn permissions_are_changed_where_they_were_clicked_and_undone() {
    let mut w = Window::new("chmod", &["sub"]);
    for (name, mode) in [("one", 0o644), ("two", 0o755), ("other", 0o600)] {
        fs::write(w.home.join("sub").join(name), "").unwrap();
        set(&w, &format!("sub/{name}"), mode);
    }
    symlink("other", w.home.join("sub/link")).unwrap();
    lists(&mut w, &["deep", "f.txt", "link", "one", "other", "two"]);
    let modes = |w: &Window| ["sub/one", "sub/two", "sub/other"].map(|name| mode(w, name));

    // Execute is mixed among them. In its first moment the sheet takes no click.
    select(&mut w, &["one", "two", "link"]);
    w.press(ALT, Key::Enter);
    until(&mut w, "the sheet is read", |app| line(app, "Size").is_some());
    w.click("Others: Read", PointerButton::Primary, NONE);
    properties(&mut w);
    // What is selected by now does not matter: it is for those it was opened for.
    w.app.tabs.pane_mut().click(0, Mods::default());
    w.click("Apply", PointerButton::Primary, NONE);
    assert!(w.app.sheet.is_some() && w.app.jobs.is_empty(), "there is nothing to apply");
    w.click("Others: Read", PointerButton::Primary, NONE);
    // Mixed, set, cleared, and mixed again.
    for _ in 0..3 {
        w.click("Owner: Execute", PointerButton::Primary, NONE);
    }
    w.click("Group: Write", PointerButton::Primary, NONE);
    w.press(NONE, Key::Enter);
    ends(&mut w);
    assert_eq!((modes(&w), said(&w)), ([0o660, 0o771, 0o600], "Changed the permissions of 2 items"));
    w.press(CTRL, Key::Z);
    ends(&mut w);
    assert_eq!(modes(&w), [0o644, 0o755, 0o600]);
    w.press(CTRL_SHIFT, Key::Z);
    ends(&mut w);
    assert_eq!(modes(&w), [0o660, 0o771, 0o600]);

    // Changed by another job or program while the sheet is open: only what was clicked is changed, in each file,
    // also in one that had it so when it was read.
    select(&mut w, &["one", "two"]);
    properties(&mut w);
    set(&w, "sub/one", 0o4604);
    set(&w, "sub/two", 0o700);
    w.click("Others: Read", PointerButton::Primary, NONE);
    w.click("Others: Read", PointerButton::Primary, NONE);
    w.click("Others: Execute", PointerButton::Primary, NONE);
    w.click("Apply", PointerButton::Primary, NONE);
    ends(&mut w);
    assert_eq!(modes(&w), [0o4605, 0o701, 0o600]);
    w.press(CTRL, Key::Z);
    ends(&mut w);
    assert_eq!(modes(&w), [0o4604, 0o700, 0o600]);

    // By the keyboard, and Escape changes nothing.
    select(&mut w, &["other"]);
    properties(&mut w);
    w.press(NONE, Key::Tab);
    w.press(NONE, Key::Space);
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.sheet.is_none(), w.app.jobs.len(), mode(&w, "sub/other")), (true, 0, 0o600));

    // Another's file is only looked at.
    if fs::metadata("/etc/hostname").is_ok() && trash::own_uid() != 0 {
        w.run(Cmd::Go(Place::Folder("/etc".into())));
        select(&mut w, &["hostname"]);
        properties(&mut w);
        assert!(w.find("Only its owner can change them.").is_some() && w.find("root").is_some() && w.find("Apply").is_none(), "{:?}", w.labels);
        w.click("Others: Write", PointerButton::Primary, NONE);
        w.press(NONE, Key::Enter);
        assert!(w.app.sheet.is_none() && w.app.jobs.is_empty());
    }
}

#[test]
fn of_what_is_in_the_trash_it_says_where_it_was() {
    let mut w = Window::new("properties-trash", &["sub"]);
    select(&mut w, &["f.txt"]);
    w.run(Cmd::Trash);
    lists(&mut w, &["deep"]);
    w.run(Cmd::Go(Place::Trash));
    select(&mut w, &["f.txt"]);
    properties(&mut w);
    assert_eq!((line(&w.app, "Was in"), line(&w.app, "Deleted").is_some(), line(&w.app, "Location")), (Some(w.home.join("sub").display().to_string()), true, None));
    assert!(w.find("What is in the Trash can't be changed: restore it first.").is_some() && w.find("Apply").is_none());
    w.click("Owner: Write", PointerButton::Primary, NONE);
    w.press(NONE, Key::Enter);
    assert!(w.app.sheet.is_none() && w.app.jobs.is_empty());
}

#[test]
fn several_are_compressed_and_extracted() {
    let mut w = Window::new("archives", &["sub"]);
    fs::write(w.home.join("sub/f.txt"), "f").unwrap();
    fs::write(w.home.join("sub/Archive.zip"), "in the way").unwrap();
    lists(&mut w, &["deep", "Archive.zip", "f.txt"]);
    // One item gives the archive its name, and another at that name a number.
    select(&mut w, &["f.txt"]);
    w.run(Cmd::Compress);
    assert_eq!(sheet_name(&w), "f.txt.zip");
    asks(&mut w);
    w.press(NONE, Key::Escape);
    select(&mut w, &["deep", "f.txt"]);
    w.run(Cmd::Compress);
    asks(&mut w);
    assert_eq!(sheet_name(&w), "Archive 2.zip");
    // The name is selected without its ending; the ending is typed or picked, and one that is none makes nothing.
    w.type_text("both");
    assert_eq!(sheet_name(&w), "both.zip");
    w.click("tar.gz", PointerButton::Primary, NONE);
    assert_eq!(sheet_name(&w), "both.tar.gz");
    w.press(NONE, Key::End);
    w.type_text("x");
    w.press(NONE, Key::Enter);
    assert_eq!((sheet_name(&w), w.app.jobs.len()), ("both.tar.gzx", 0));
    w.press(NONE, Key::Backspace);
    if std::process::Command::new("bsdtar").arg("--version").output().is_err() {
        return eprintln!("bsdtar is missing: nothing is packed");
    }
    w.press(NONE, Key::Enter);
    lists(&mut w, &["deep", "Archive.zip", "both.tar.gz", "f.txt"]);
    assert_eq!((said(&w), w.shown()), ("Compressed 2 items", at("sub", &["both.tar.gz"])));

    // Two things come out in a folder of their own; what is there already is left as it is.
    w.run(Cmd::ExtractHere);
    lists(&mut w, &["both", "deep", "Archive.zip", "both.tar.gz", "f.txt"]);
    assert_eq!((said(&w), w.shown()), ("Extracted “both.tar.gz”", at("sub", &["both"])));
    assert_eq!(fs::read_to_string(w.home.join("sub/both/f.txt")).unwrap(), "f");
    assert!(w.home.join("sub/both/deep/listed").is_file());
    // Undo is of the archive, which goes to the Trash.
    w.press(CTRL, Key::Z);
    lists(&mut w, &["both", "deep", "Archive.zip", "f.txt"]);

    // Only of archives, all of them.
    let offered = |w: &Window| menu::context(&w.app, true).iter().any(|item| matches!(item, menu::MenuItem::Cmd { cmd: Cmd::ExtractHere, .. }));
    select(&mut w, &["Archive.zip"]);
    assert!(offered(&w));
    select(&mut w, &["Archive.zip", "f.txt"]);
    assert!(!offered(&w));
    w.run(Cmd::ExtractHere);
    assert!(w.app.jobs.is_empty());
}

#[test]
fn a_tar_is_compressed_by_the_name_it_is_offered() {
    let mut w = Window::new("archives-tar", &["sub"]);
    fs::write(w.home.join("sub/backup.tar"), "").unwrap();
    lists(&mut w, &["deep", "backup.tar", "f.txt"]);
    select(&mut w, &["backup.tar"]);
    w.run(Cmd::Compress);
    asks(&mut w);
    let problem = |w: &Window| if let Some(Sheet::Compress(compress)) = &w.app.sheet { compress.problem() } else { panic!("no sheet") };
    assert_eq!((sheet_name(&w), problem(&w)), ("backup.tar.zip", None));
    for (format, name) in [("7z", "backup.tar.7z"), ("tar.gz", "backup.tar.tar.gz"), ("zip", "backup.tar.zip")] {
        w.click(format, PointerButton::Primary, NONE);
        assert_eq!((sheet_name(&w), problem(&w)), (name, None));
    }
}

#[test]
fn what_is_in_several_folders_is_not_compressed_together() {
    let mut w = Window::new("archives-found", &[]);
    super::merged::look_for(&mut w, "txt");
    until(&mut w, "both are found", |app| app.tabs.pane().entries().len() == 2);
    w.run(Cmd::SelectAll);
    w.run(Cmd::Compress);
    assert_eq!((said(&w), w.app.sheet.is_none()), ("Only what is in one folder can be compressed together", true));
    properties(&mut w);
    assert_eq!(line(&w.app, "Location").as_deref(), Some("Several folders"));
}

/// What text opens with by the desktop's own word: what `gio mime` says after it has written, or not.
static DEFAULT: std::sync::Mutex<&str> = std::sync::Mutex::new("edit");

#[test]
fn what_a_type_opens_with_is_said_and_changed() {
    use crate::ui::open::Ask;
    let mut w = Window::new("properties-opens", &[]);
    for file in ["b.txt", "c.pdf"] {
        fs::write(w.home.join(file), "").unwrap();
    }
    lists(&mut w, &["sub", "a.txt", "b.txt", "c.pdf"]);
    let desktop = super::open::Standin::new(&mut w);
    let opens = |w: &mut Window, names: &[&str]| {
        select(w, names);
        properties(w);
        // (What the thread says comes a moment after the facts.)
        std::thread::sleep(Duration::from_millis(60));
        w.draw(Vec::new(), NONE);
        line(&w.app, "Opens with")
    };
    // The default of the one type, of one file and of several; of two types, and of a type that nothing opens, no line.
    assert_eq!(opens(&mut w, &["a.txt"]).as_deref(), Some("The editor"));
    w.press(NONE, Key::Escape);
    assert_eq!(opens(&mut w, &["a.txt", "b.txt"]).as_deref(), Some("The editor"));
    w.press(NONE, Key::Escape);
    assert_eq!(opens(&mut w, &["a.txt", "c.pdf"]), None);
    w.press(NONE, Key::Escape);
    w.app.opening.desktop.apps_for = |_| {
        let default = *DEFAULT.lock().unwrap();
        crate::apps::Apps { default: Some(default.into()), others: ["edit", "view"].into_iter().filter(|id| *id != default).map(Into::into).collect() }
    };
    // Nor for a folder, though one has a default: the session's own list names it, which `gio` does not write.
    assert_eq!(opens(&mut w, &["sub"]), None);
    w.press(NONE, Key::Escape);

    // Change… lists the type's applications that are there; Escape closes its menu, and the sheet stays.
    assert_eq!(opens(&mut w, &["a.txt"]).as_deref(), Some("The editor"));
    w.click("Change…", PointerButton::Primary, NONE);
    assert!(w.find("The viewor").is_some() && w.find("The goneor").is_none(), "{:?}", w.labels);
    w.press(NONE, Key::Escape);
    assert!(w.find("The viewor").is_none() && w.app.sheet.is_some());
    // The one picked is made the default, by the desktop and not on this thread; the sheet stays, with what it is told then.
    w.click("Change…", PointerButton::Primary, NONE);
    w.click("The viewor", PointerButton::Primary, NONE);
    assert_eq!(desktop.asked(&mut w, 1), [Ask::SetDefault("text/plain".into(), "view".into())]);
    // Written, and yet another is read back: a list that outranks the one written names it, which is said.
    until(&mut w, "it is the other still", |app| line(app, "Opens with").as_deref() == Some("The editor"));
    until(&mut w, "it is said", |app| matches!(&app.sheet, Some(Sheet::Properties(of)) if of.unset.is_some()));
    assert!(w.find("Another list of this session names another program for this type").is_some(), "{:?}", w.labels);
    // The session's own is called by its name, if it is there and names the type.
    fs::create_dir_all(&w.app.roots.config).unwrap();
    fs::write(w.app.roots.config.join("rustop-mimeapps.list"), "[Default Applications]\ntext/plain=edit\n").unwrap();
    w.click("Change…", PointerButton::Primary, NONE);
    w.click("The viewor", PointerButton::Primary, NONE);
    desktop.asked(&mut w, 1);
    until(&mut w, "it is named", |app| matches!(&app.sheet, Some(Sheet::Properties(of)) if of.unset.as_deref() == Some("The session's own list names another: rustop-mimeapps.list")));
    // If that fails it is said, and the line is as it was.
    *desktop.answer.lock().unwrap() = Err("gio could not write mimeapps.list".into());
    w.click("Change…", PointerButton::Primary, NONE);
    w.click("The viewor", PointerButton::Primary, NONE);
    desktop.asked(&mut w, 1);
    // In the sheet, under the line, and not under the sheet in the status row.
    until(&mut w, "it is said", |app| matches!(&app.sheet, Some(Sheet::Properties(of)) if of.unset.as_ref().is_some_and(|why| why.starts_with("gio"))));
    assert!(w.find("gio could not write mimeapps.list").is_some() && w.app.said.is_none(), "{:?}", w.app.said);
    assert_eq!(line(&w.app, "Opens with").as_deref(), Some("The editor"));
    // The next pick takes it away again.
    *DEFAULT.lock().unwrap() = "view";
    *desktop.answer.lock().unwrap() = Ok(None);
    w.click("Change…", PointerButton::Primary, NONE);
    w.click("The viewor", PointerButton::Primary, NONE);
    desktop.asked(&mut w, 1);
    until(&mut w, "it is gone", |app| matches!(&app.sheet, Some(Sheet::Properties(of)) if of.unset.is_none()));
    until(&mut w, "it is the default", |app| line(app, "Opens with").as_deref() == Some("The viewor"));
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none());

    // Of what is in the Trash nothing is said: it is not opened there.
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::Delete);
    ends(&mut w);
    w.run(Cmd::Go(Place::Trash));
    assert_eq!(opens(&mut w, &["a.txt"]), None);
    desktop.none(&mut w);
}
