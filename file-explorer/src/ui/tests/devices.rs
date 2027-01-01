//! The volumes in the window. Nothing here gets near UDisks2: what a click does is answered by a stand-in.

use super::*;
use crate::ui::devices::{News, devices, look};
use crate::volumes::{Act, Done, Volume};
use rustop_common::dialog::files::{self, places};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub(super) fn volume(name: &str, mount: Option<&Path>) -> Volume {
    Volume { id: format!("/{name}"), name: name.into(), device: format!("/dev/{name}"), mount: mount.map(Path::to_owned), is_root: mount == Some("/".as_ref()), size: 1, locked: false, system: false, ejectable: true, can_power_off: false, in_use_by_system: false, drive: Some(format!("/drive of {name}")) }
}

fn mount(name: &str, path: &Path) -> places::Place {
    places::Place { name: name.into(), path: path.into() }
}

/// These volumes are there, and mounted is what of them is, and `others`.
pub(super) fn plug(w: &mut Window, volumes: Vec<Volume>, others: &[places::Place]) {
    let mounts = volumes.iter().filter_map(|v| Some(mount(&v.name, v.mount.as_ref()?))).chain(others.iter().cloned()).collect();
    w.app.devices.volumes = volumes;
    w.app.sidebar_read(files::Sidebar { devices: mounts, ..w.app.sidebar.listed.clone() });
    w.settle();
}

fn place(w: &Window) -> &Place {
    w.app.tabs.pane().place()
}

/// What stands in for UDisks2: it notes what is asked, and answers when it is told what.
struct Standin {
    asked: Arc<Mutex<Vec<String>>>,
    answer: Sender<Result<Done, String>>,
}

impl Standin {
    fn new(w: &mut Window) -> Standin {
        let (answer, answers) = channel();
        let (asked, answers) = (Arc::new(Mutex::new(Vec::new())), Mutex::new(answers));
        let notes = asked.clone();
        w.app.devices.act = Arc::new(move |volume, act| {
            let act = match &act {
                Act::Mount => "mount".into(),
                Act::Eject => "eject".into(),
                Act::Unlock(password) => format!("unlock with {password}:"),
            };
            notes.lock().unwrap().push(format!("{act} {}", volume.name));
            answers.lock().unwrap().recv().unwrap()
        });
        Standin { asked, answer }
    }

    /// Ends what is being done.
    fn answer(&self, w: &mut Window, result: Result<Done, String>) {
        self.answer.send(result).unwrap();
        w.wait(|app| app.devices.busy.is_empty());
        w.settle();
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

#[test]
fn what_is_listed_and_what_has_an_eject_button() {
    let system = |name: &str, at: Option<&str>| Volume { system: true, ejectable: false, ..volume(name, at.map(Path::new)) };
    let volumes = [
        system("windows", None),
        Volume { in_use_by_system: true, ..system("root", Some("/")) },
        Volume { in_use_by_system: true, ..system("boot", Some("/boot")) },
        Volume { locked: true, ..system("vault", None) },
        system("data", Some("/mnt/data")),
        volume("stick", Some("/run/media/m/stick".as_ref())),
        volume("card", None),
        Volume { ejectable: false, ..volume("fixed", None) },
        Volume { in_use_by_system: true, ..volume("srv", Some("/srv".as_ref())) },
        Volume { locked: true, ..volume("secret", None) },
    ];
    let mounts = [mount("stick", "/run/media/m/stick".as_ref()), mount("nas", "/home/m/nas".as_ref())];
    let found: Vec<_> = devices(&volumes, &mounts).into_iter().map(|d| (d.name.clone(), d.mounted.is_some(), d.can_eject())).collect();
    let want = [("root", true, false), ("stick", true, true), ("card", false, true), ("fixed", false, false), ("secret", false, true), ("windows", false, false), ("vault", false, false), ("data", true, true), ("nas", true, false)];
    assert_eq!(found, want.map(|(name, mounted, eject)| (name.to_string(), mounted, eject)));
    // Without UDisks2, what is mounted; `/` has a name of its own then, as it has without a label.
    let names = |volumes: &[Volume]| devices(volumes, &mounts).into_iter().map(|d| d.name).collect::<Vec<_>>();
    assert_eq!(names(&[]), ["System", "stick", "nas"]);
    // By any of its mount points, not only the first.
    assert_eq!(names(&[Volume { in_use_by_system: true, is_root: true, ..system("arch", Some("/home")) }])[0], "arch");
    assert_eq!(names(&[Volume { in_use_by_system: true, ..system(&crate::volumes::unnamed(1), Some("/")) }]), ["System", "stick", "nas"]);
}

#[test]
fn a_burst_of_changes_is_one_look() {
    let (changed, changes) = channel();
    let (tell, told) = channel();
    let looks = std::sync::atomic::AtomicUsize::new(0);
    (0..5).for_each(|_| changed.send(()).unwrap());
    drop(changed);
    let snapshot = || match looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
        0 => Ok(vec![volume("stick", None)]),
        _ => Err("no UDisks2".into()),
    };
    look(&changes, snapshot, |news| tell.send(news).unwrap());
    let found: Vec<usize> = told.try_iter().map(|news| if let News::There(volumes) = news { volumes.len() } else { panic!("something else") }).collect();
    assert_eq!((found, looks.into_inner()), (vec![1], 2), "a look that fails leaves the volumes as they were known");
}

#[test]
fn a_look_that_fails_is_made_again_and_not_for_ever() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // What UDisks2 answers to each look, None where it takes too long; after the last nothing changes any more.
    let looked = |answers: &[Option<usize>]| {
        let (changed, changes) = channel();
        let (tell, told) = channel();
        changed.send(()).unwrap(); // a stick is plugged in
        let (looks, changed) = (AtomicUsize::new(0), std::cell::RefCell::new(Some(changed)));
        let snapshot = || {
            let nth = looks.fetch_add(1, Ordering::Relaxed);
            if nth + 1 >= answers.len() {
                changed.borrow_mut().take();
            }
            answers.get(nth).copied().flatten().map(|volumes| (0..volumes).map(|n| volume(&n.to_string(), None)).collect()).ok_or_else(|| "UDisks2 did not answer".to_string())
        };
        look(&changes, snapshot, |news| tell.send(news).unwrap());
        let found: Vec<usize> = told.try_iter().map(|news| if let News::There(volumes) = news { volumes.len() } else { panic!("something else") }).collect();
        (found, looks.into_inner())
    };
    // It takes too long twice: the volumes stay as they were known, and are looked at again without anything changing.
    assert_eq!(looked(&[Some(1), None, None, Some(2)]), (vec![1, 2], 4));
    assert_eq!(looked(&[None, None, Some(2)]), (vec![2], 3));
    // It never answers: after four looks it waits for the next change.
    static LOOKS: AtomicUsize = AtomicUsize::new(0);
    let (changed, changes) = channel::<()>();
    let never = std::thread::spawn(move || {
        look(&changes, || Err(format!("the {}th time", LOOKS.fetch_add(1, Ordering::Relaxed))), |_| panic!("nothing was found"));
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((LOOKS.load(Ordering::Relaxed), never.is_finished()), (4, false));
    drop(changed);
    never.join().unwrap();
}

#[test]
fn a_click_mounts_and_shows_it() {
    let mut w = Window::new("mounts", &["sub"]);
    let udisks = Standin::new(&mut w);
    let deep = w.home.join("sub/deep");
    let sub = w.home.join("sub");
    let plugged = vec![volume("stick", None), volume("other", Some(&deep)), Volume { locked: true, ..volume("secret", None) }];
    plug(&mut w, plugged, &[]);
    assert_eq!(w.find("Eject System"), None);
    w.click("System", PointerButton::Primary, NONE);
    assert_eq!((place(&w), udisks.asked()), (&Place::Folder("/".into()), vec![]));
    w.run(Cmd::Back);
    // Mounted: only shown.
    w.click("other", PointerButton::Primary, NONE);
    assert_eq!((w.shown(), udisks.asked()), (at("sub/deep", &[]), vec![]));

    w.click("stick", PointerButton::Primary, NONE);
    w.click("stick", PointerButton::Primary, NONE); // it is being mounted already
    assert_eq!(w.app.devices.text(w.app.tabs.pane()).as_deref(), Some("Mounting stick…"));
    udisks.answer(&mut w, Ok(Done::Mounted(sub)));
    assert_eq!((w.shown(), udisks.asked()), (at("sub", &[]), vec!["mount stick".into()]));

    // In UDisks2's words.
    w.click("stick", PointerButton::Primary, NONE);
    udisks.answer(&mut w, Err("Not authorized".into()));
    assert_eq!((said(&w), w.tabs()), ("Not authorized", "[sub]".into()));
    // Gone elsewhere meanwhile: it stays there.
    w.click("stick", PointerButton::Primary, NONE);
    w.run(Cmd::Home);
    udisks.answer(&mut w, Ok(Done::Mounted(deep.clone())));
    assert_eq!((said(&w), w.tabs()), ("“stick” is mounted", "[Home]".into()));
    w.click("stick", PointerButton::Primary, CTRL);
    udisks.answer(&mut w, Ok(Done::Mounted(deep)));
    assert_eq!(w.tabs(), "Home [deep]");
    udisks.asked();

    // A locked one is asked about first: `a_locked_volume_asks_for_its_password`.
    w.click("secret", PointerButton::Primary, NONE);
    assert_eq!((w.app.sheet.is_some(), udisks.asked(), w.app.devices.busy.len()), (true, vec![], 0));
}

/// A moment passes: a sheet that has just come takes no answer before that.
fn ready(w: &mut Window) {
    w.time += 1.0;
    w.draw(Vec::new(), NONE);
}

#[test]
fn a_locked_volume_asks_for_its_password() {
    let mut w = Window::new("unlocks", &["sub"]);
    let udisks = Standin::new(&mut w);
    let deep = w.home.join("sub/deep");
    plug(&mut w, vec![Volume { locked: true, ..volume("secret", None) }], &[]);
    let open = |w: &mut Window| {
        w.click("secret", PointerButton::Primary, NONE);
        ready(w);
    };
    open(&mut w);
    assert!(w.find("“secret” is locked").is_some(), "{:?}", w.labels);
    // An empty password is never sent: not by Enter in the field, which keeps the keyboard, nor by the button, which is off.
    w.press(NONE, Key::Enter);
    w.press(NONE, Key::Enter);
    w.click("Unlock", PointerButton::Primary, NONE);
    w.click("secret", PointerButton::Primary, NONE); // under the sheet: nothing
    assert_eq!((w.app.sheet.is_some(), udisks.asked(), w.app.devices.busy.len()), (true, vec![], 0));

    // What is typed is shown as dots, and Enter in the field sends it.
    w.type_text("hunter2");
    assert!(w.labels.iter().all(|(label, _)| !label.contains("hunter2")) && w.labels.iter().any(|(label, _)| label == "•••••••"), "{:?}", w.labels);
    w.press(NONE, Key::Enter);
    assert_eq!(w.app.devices.text(w.app.tabs.pane()).as_deref(), Some("Unlocking secret…"));
    // While UDisks2 has it, it is not sent again.
    w.press(NONE, Key::Enter);
    w.click("Unlock", PointerButton::Primary, NONE);
    // Wrong: UDisks2's words are in the sheet, which stays, with the field emptied; the status row says nothing.
    udisks.answer(&mut w, Err("The passphrase does not match".into()));
    w.draw(Vec::new(), NONE);
    assert_eq!((udisks.asked(), w.app.sheet.is_some(), said(&w)), (vec!["unlock with hunter2: secret".to_string()], true, ""));
    assert!(w.find("The passphrase does not match").is_some() && w.labels.iter().all(|(label, _)| !label.contains('•')), "{:?}", w.labels);
    w.press(NONE, Key::Enter);
    assert_eq!(udisks.asked(), Vec::<String>::new(), "emptied, there is nothing to send");
    // The field has the keyboard again, and the button sends too. Unlocked, it is mounted, and shown.
    w.type_text("right one");
    w.click("Unlock", PointerButton::Primary, NONE);
    udisks.answer(&mut w, Ok(Done::Mounted(deep)));
    assert_eq!((udisks.asked(), w.app.sheet.is_none(), w.shown()), (vec!["unlock with right one: secret".to_string()], true, at("sub/deep", &[])));

    // A password can be pasted, the program's own way, and never copied or cut out of the field.
    open(&mut w);
    super::clip::text_elsewhere(&mut w, "pasted");
    w.press(CTRL, Key::V);
    super::ops::until(&mut w, "it is in the field", |app| app.field_paste.is_none());
    assert!(w.find("••••••").is_some(), "{:?}", w.labels);
    w.press(CTRL, Key::A);
    for key in [Key::C, Key::X] {
        w.draw(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }], CTRL);
        assert_eq!(w.copied, None);
    }
    w.press(NONE, Key::Escape);
    // Escape gives it up, and so does Cancel: nothing is sent.
    for cancel in [false, true] {
        open(&mut w);
        w.type_text("typed");
        if cancel {
            w.click("Cancel", PointerButton::Primary, NONE);
        } else {
            w.press(NONE, Key::Escape);
        }
        assert_eq!((w.app.sheet.is_none(), udisks.asked(), w.app.devices.busy.len()), (true, vec![], 0));
    }
    // Unlocked, but what is in it could not be mounted: the password is not asked for again, and why is in the status
    // row. Whichever is heard of first: that it failed, or that the volume is no longer a locked one.
    let locked = || vec![Volume { locked: true, ..volume("secret", None) }];
    for failure_first in [true, false] {
        plug(&mut w, locked(), &[]);
        open(&mut w);
        w.type_text("right");
        w.press(NONE, Key::Enter);
        if failure_first {
            udisks.answer(&mut w, Err("It has no file system that is known".into()));
            w.draw(Vec::new(), NONE);
            assert!(w.app.sheet.is_some() && w.find("It has no file system that is known").is_some());
            // UDisks2 not answering for a moment says nothing of it.
            plug(&mut w, vec![], &[]);
            assert!(w.app.sheet.is_some());
        }
        plug(&mut w, vec![volume("inside secret", None)], &[]);
        assert!(w.app.sheet.is_none(), "failure first: {failure_first}");
        if !failure_first {
            udisks.answer(&mut w, Err("It has no file system that is known".into()));
        }
        assert_eq!((said(&w), udisks.asked().len()), ("It has no file system that is known", 1));
    }
    plug(&mut w, locked(), &[]);
    // Given up while UDisks2 has it: what comes of it is said where it is seen.
    open(&mut w);
    w.type_text("late");
    w.press(NONE, Key::Enter);
    w.press(NONE, Key::Escape);
    assert!(w.app.sheet.is_none());
    udisks.answer(&mut w, Err("Not authorized".into()));
    assert_eq!((udisks.asked(), said(&w)), (vec!["unlock with late: secret".to_string()], "Not authorized"));
}

#[test]
fn panes_leave_what_was_ejected() {
    let mut w = Window::new("ejects", &[]);
    let udisks = Standin::new(&mut w);
    let (sub, deep) = (w.home.join("sub"), w.home.join("sub/deep"));
    plug(&mut w, vec![volume("stick", Some(&deep))], &[mount("disk", &sub)]);
    assert_eq!(w.find("Eject disk"), None);
    let click = |w: &mut Window| w.click("Eject stick", PointerButton::Primary, NONE);
    // Refused: everything is as it was.
    click(&mut w);
    assert_eq!(w.app.devices.text(w.app.tabs.pane()).as_deref(), Some("Ejecting stick…"));
    // Nothing is opened by a click meanwhile, on the button or beside it.
    click(&mut w);
    w.click("stick", PointerButton::Primary, NONE);
    assert_eq!(w.shown(), at("", &[]));
    udisks.answer(&mut w, Err("target is busy".into()));
    assert_eq!((said(&w), w.shown(), udisks.asked()), ("target is busy", at("", &[]), vec!["eject stick".into()]));
    w.run(Cmd::Go(Place::Folder(deep.clone())));
    // Only what is out is said to be safe.
    click(&mut w);
    udisks.answer(&mut w, Ok(Done::Unmounted));
    assert_eq!((said(&w), w.shown()), ("“stick” is unmounted", at("", &[])));
    w.run(Cmd::Go(Place::Folder(deep.clone())));
    click(&mut w);
    // What there is can be heard of before how it ended.
    w.app.devices.volumes[0].mount = None;
    udisks.answer(&mut w, Ok(Done::Ejected));
    assert_eq!((said(&w), w.shown()), ("“stick” is safe to remove", at("", &[])));
    // What is read of the mounts after that says no more.
    plug(&mut w, vec![], &[]);
    assert_eq!(said(&w), "“stick” is safe to remove");
}

#[test]
fn a_mount_that_goes_away_leads_home() {
    let mut w = Window::new("unplugged", &["sub"]);
    let (sub, deep) = (w.home.join("sub"), w.home.join("sub/deep"));
    let nas = [mount("nas", &sub)];
    plug(&mut w, vec![volume("stick", Some(&deep))], &nas);
    w.run(Cmd::OpenTab(Place::Folder(deep.clone())));
    w.run(Cmd::OpenTab(Place::Search { root: deep.clone(), text: "x".into(), contents: false }));
    // UDisks2 can't be asked for a moment: nothing was unmounted for that.
    let mounts = w.app.sidebar.listed.clone();
    w.app.devices.volumes.clear();
    w.app.sidebar_read(mounts);
    assert_eq!((w.tabs().as_str(), said(&w)), ("sub deep [“x” in deep]", ""));
    plug(&mut w, vec![], &nas);
    assert_eq!((w.tabs().as_str(), said(&w)), ("sub Home [Home]", "“stick” is no longer mounted"));

    // Its folder went with it, and that is heard first.
    plug(&mut w, vec![volume("stick", Some(&deep))], &nas);
    w.run(Cmd::Go(Place::Folder(deep.clone())));
    w.app.gone(Place::Folder(deep.clone()), "No such file".into(), sub.clone());
    w.settle();
    assert_eq!((w.tabs().as_str(), said(&w)), ("sub Home [Home]", "“deep” is gone"));
    // A folder on a volume that is there is any folder.
    w.run(Cmd::Go(Place::Folder(deep.join("in"))));
    w.app.listed(&Place::Folder(deep.join("in")), Ok(vec![]), None);
    w.app.gone(Place::Folder(deep.join("in")), "No such file".into(), deep);
    assert_eq!(w.tabs(), "sub Home [deep]");
}

#[test]
fn the_free_space_follows_the_place() {
    let mut w = Window::new("space", &["sub"]);
    let text = |w: &mut Window| {
        w.draw(Vec::new(), NONE);
        w.wait(|app| app.devices.asking.is_empty());
        w.app.devices.text(w.app.tabs.pane())
    };
    // (The sidebar is read as the window opens, and its answer has the space asked for once more.)
    w.wait(|app| !app.sidebar.listed.places.is_empty());
    assert!(text(&mut w).unwrap().ends_with(" free"));
    let first = w.app.devices.asked.clone().unwrap();
    text(&mut w);
    assert_eq!(w.app.devices.asked, Some(first.clone()), "asked once a listing");
    w.run(Cmd::Reload);
    assert!(text(&mut w).is_some());
    assert_ne!(w.app.devices.asked, Some(first));
    // The sidebar read again has it asked again, and the space of what is mounted.
    let stick = volume("stick", Some(&w.home));
    let home = w.home.clone();
    plug(&mut w, vec![stick], &[]);
    assert_eq!(w.app.devices.asked, None);
    assert!(text(&mut w).is_some() && w.app.devices.space(&home).is_some_and(|(free, total)| free <= total));
    plug(&mut w, vec![], &[]);
    assert_eq!(w.app.devices.space(&home), None);
    // Of a volume that does not answer the last one's is not said for long.
    let elsewhere = PathBuf::from("/nowhere");
    let long_ago = Instant::now().checked_sub(SLOW).unwrap();
    w.app.devices.asked = Some((elsewhere.clone(), long_ago, long_ago));
    w.app.devices.free = Some((elsewhere, 1));
    assert_eq!(w.app.devices.text(w.app.tabs.pane()), None);
    // Recent is on no volume.
    w.app.run(Cmd::Go(Place::Trash));
    assert_eq!(text(&mut w), None);
}

#[test]
fn a_drive_is_ejected_once() {
    let mut w = Window::new("one-drive", &[]);
    let udisks = Standin::new(&mut w);
    let on = |name: &str, drive: Option<&str>, mount: Option<&Path>| Volume { drive: drive.map(str::to_owned), ..volume(name, mount) };
    let deep = w.home.join("sub/deep");
    plug(&mut w, vec![on("a", Some("/x"), Some(&deep)), on("b", Some("/x"), None), on("c", None, None), on("d", None, None)], &[]);
    w.click("Eject a", PointerButton::Primary, NONE);
    w.click("Eject b", PointerButton::Primary, NONE);
    w.click("b", PointerButton::Primary, NONE);
    // The mounted one is not gone to either, which could keep it from being ejected; and that is said.
    assert_eq!(said(&w), "");
    w.click("a", PointerButton::Primary, NONE);
    assert_eq!((said(&w), place(&w)), ("“a” can't be opened now: Ejecting a…", &Place::Folder(w.home.clone())));
    udisks.answer(&mut w, Ok(Done::Ejected));
    assert_eq!(udisks.asked(), ["eject a"]);
    // Two that name no drive are not on one.
    w.click("Eject c", PointerButton::Primary, NONE);
    w.click("Eject d", PointerButton::Primary, NONE);
    udisks.answer.send(Ok(Done::Ejected)).unwrap();
    udisks.answer(&mut w, Ok(Done::Ejected));
    let mut asked = udisks.asked();
    asked.sort();
    assert_eq!(asked, ["eject c", "eject d"]);
}

#[test]
fn why_an_eject_failed_half_way_stays() {
    let mut w = Window::new("half-way", &["sub/deep"]);
    let udisks = Standin::new(&mut w);
    let deep = w.home.join("sub/deep");
    for heard_first in [false, true] {
        plug(&mut w, vec![volume("stick", Some(&deep))], &[]);
        w.run(Cmd::Go(Place::Folder(deep.clone())));
        w.click("Eject stick", PointerButton::Primary, NONE);
        udisks.answer(&mut w, Err("it can't be turned off".into()));
        // Unmounted it was: the panes leave, and the reason is still what is said.
        if heard_first {
            w.app.gone(Place::Folder(deep.clone()), "No such file".into(), w.home.join("sub"));
        }
        plug(&mut w, vec![volume("stick", None)], &[]);
        assert_eq!((said(&w), w.shown()), ("it can't be turned off", at("", &[])));
    }
    // Longer than other news, but not for ever.
    let ago = |w: &mut Window, seconds: u64| {
        w.app.said.as_mut().unwrap().1 = Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap();
        w.draw(Vec::new(), NONE);
        w.app.said.is_some()
    };
    assert!(ago(&mut w, 7) && !ago(&mut w, 9));
    w.app.say("something".into());
    assert!(!ago(&mut w, 3));
}

#[test]
fn a_held_button_stays_its_volume_s() {
    let mut w = Window::new("held", &[]);
    let udisks = Standin::new(&mut w);
    plug(&mut w, vec![volume("b", None)], &[]);
    let button = w.find("Eject b").unwrap().center();
    w.button(button, PointerButton::Primary, true, NONE);
    // Another is plugged in, and is where the pointer is now.
    plug(&mut w, vec![volume("a", None), volume("b", None)], &[]);
    w.draw(Vec::new(), NONE);
    w.button(button, PointerButton::Primary, false, NONE);
    // egui has the click go to what was pressed, wherever that is by now.
    udisks.answer(&mut w, Ok(Done::Ejected));
    assert_eq!(udisks.asked(), ["eject b"]);
}

#[test]
fn the_password_s_field_takes_nothing_from_a_name_being_typed() {
    use super::ops::{select, typed, until};
    let mut w = Window::new("unlock-name", &[]);
    let udisks = Standin::new(&mut w);
    plug(&mut w, vec![Volume { locked: true, ..volume("secret", None) }], &[]);
    select(&mut w, &["a.txt"]);
    w.press(NONE, Key::F2);
    w.type_text("half");
    // The sheet comes by a command, the name's field having the keyboard: what is typed is the password's alone, and
    // Escape gives up the sheet, not the name.
    w.app.run(Cmd::OpenVolume { id: "/secret".into(), tab: false });
    ready(&mut w);
    w.type_text("pw");
    assert_eq!((w.app.sheet.is_some(), typed(&w)), (true, Some("half.txt")));
    assert!(w.labels.iter().any(|(label, _)| label == "••"), "{:?}", w.labels);
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.sheet.is_some(), typed(&w), w.home.join("a.txt").is_file()), (false, Some("half.txt"), true));
    // The name's field has the keyboard again, as after any sheet.
    w.type_text("!");
    assert_eq!(typed(&w), Some("half!.txt"));
    // A click on the volume is a press outside the field: the name is given, and then the password is asked for.
    w.click("secret", PointerButton::Primary, NONE);
    until(&mut w, "it is renamed", |app| app.running() == 0 && app.roots.home.join("half!.txt").is_file());
    assert_eq!((w.app.sheet.is_some(), typed(&w), udisks.asked()), (true, None, vec![]));
}

#[test]
fn a_mount_that_comes_or_goes_says_what_was_not_renamed_in_the_folder_left() {
    use super::ops::{select, typed};
    let mut w = Window::new("mount-name", &[]);
    let udisks = Standin::new(&mut w);
    let deep = w.home.join("sub/deep");
    plug(&mut w, vec![volume("stick", None)], &[]);
    // Half a name, which waits; a click on a volume, which is mounted and then shown in place of the folder.
    let half = |w: &mut Window, item: &str| {
        select(w, &[item]);
        w.press(NONE, Key::F2);
        w.draw(Vec::new(), NONE);
        w.type_text("half");
        w.press(CTRL, Key::L);
        w.press(NONE, Key::Escape);
    };
    half(&mut w, "a.txt");
    w.click("stick", PointerButton::Primary, NONE);
    // (It is asked on a thread that the click starts: once that has had its turn.)
    w.wait(|_| !udisks.asked.lock().unwrap().is_empty());
    assert_eq!((udisks.asked(), typed(&w)), (vec!["mount stick".to_string()], Some("half.txt")));
    w.app.devices.volumes[0].mount = Some(deep.clone());
    udisks.answer(&mut w, Ok(Done::Mounted(deep.clone())));
    assert_eq!((w.shown(), typed(&w), said(&w), w.home.join("a.txt").is_file()), (at("sub/deep", &[]), None, "“a.txt” was not renamed", true));
    // And one under a mount that goes away: the pane goes Home, which is said, and then this.
    plug(&mut w, vec![volume("stick", Some(&deep))], &[]);
    half(&mut w, "broken");
    plug(&mut w, vec![], &[]);
    assert_eq!((w.shown(), typed(&w), said(&w)), (at("", &[]), None, "“stick” is no longer mounted · “broken” was not renamed"));
    assert_eq!(udisks.asked(), Vec::<String>::new());
}
