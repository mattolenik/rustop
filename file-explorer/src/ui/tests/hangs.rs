//! What is on a mount that hangs: asked about once, bounded, said, and in nobody else's way.

use super::ops::{select, until};
use super::*;
use crate::worker::Edit;

/// The worker never answers.
fn never() -> Vec<Reply> {
    loop {
        std::thread::park();
    }
}

/// How many requests the worker has not answered, where so many `hang`. What else was asked is answered in a moment,
/// and is given that moment, which a busy machine may not have had yet: the toolbar's question after every listing
/// (whether the folder shown can be written to), and whatever else a listing asks apart. Nothing new is asked here, so
/// the number only falls: more than `hang` after five seconds are more that hang.
fn unanswered(w: &mut Window, hang: usize) -> usize {
    w.wait(|app| app.makes_in.as_ref().is_none_or(|(_, known)| known.is_some()));
    for _ in 0..1000 {
        if w.app.requests.unanswered() <= hang {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    w.app.requests.unanswered()
}

fn long_ago(at: &mut Instant) {
    *at = at.checked_sub(SILENT).unwrap();
}

#[test]
fn a_file_whose_type_is_never_known_is_asked_about_once_and_that_is_said() {
    let mut w = Window::new("open-hangs", &[]);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), |req, roots| if matches!(req, Req::Types(_)) { never() } else { worker::answer(req, roots) });
    select(&mut w, &["a.txt"]);
    w.draw(Vec::new(), NONE);
    // Opened again and again, and its menu twice: one thread looks, and nothing is said yet.
    (0..3).for_each(|_| w.press(NONE, Key::Enter));
    for _ in 0..2 {
        w.press(NONE, Key::Menu);
        assert!(w.find("Looking for applications…").is_none() && w.menu_open());
        w.press(NONE, Key::Escape);
    }
    assert_eq!((unanswered(&mut w, 1), w.app.opening.typing.len(), said(&w)), (1, 2, ""));
    assert!(w.app.types_due().is_some(), "the window draws itself when it is to be said");
    // Long after, the status row says so, once.
    w.app.opening.typing.iter_mut().for_each(|typing| long_ago(&mut typing.since));
    w.draw(Vec::new(), NONE);
    assert_eq!(said(&w), "“a.txt” does not answer");
    w.app.said = None;
    (0..3).for_each(|_| w.draw(Vec::new(), NONE));
    assert_eq!((said(&w), w.app.types_due()), ("", None));
    // Opened again then, it is asked about again: whether that is another thread is the worker's to say.
    w.press(NONE, Key::Enter);
    assert_eq!((unanswered(&mut w, 1), w.app.opening.typing.len()), (1, 2));
}

#[test]
fn what_is_dropped_on_the_bookmarks_from_a_mount_that_hangs_leaves_the_sidebar_alone() {
    let mut w = Window::new("mark-hangs", &[]);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    // As the drop asks: which of these are folders.
    w.app.ask(Req::AreFolders(vec![w.home.join("hangs/x")]));
    w.app.ask(Req::Bookmarks(Edit::Add(w.home.join("sub"))));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    assert_eq!(w.bookmarks(), "file://~/sub\n".replace("file://~/", "~/"));
    // And what is dropped from elsewhere is bookmarked, the folders of it.
    w.app.ask(Req::AreFolders(vec![w.home.join("a.txt"), w.home.join("sub/deep")]));
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 2);
    assert_eq!(w.bookmarks(), "~/sub\n~/sub/deep\n");
}

#[test]
fn the_free_space_of_a_mount_that_hangs_is_asked_for_again_only_after_a_while() {
    let mut w = Window::new("space-hangs", &[]);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), |req, roots| if matches!(req, Req::Space(_)) { never() } else { worker::answer(req, roots) });
    w.app.devices.asking.clear();
    w.run(Cmd::Reload);
    (0..5).for_each(|_| w.draw(Vec::new(), NONE));
    let home = w.home.clone();
    let asked = w.app.devices.asking[&home];
    assert_eq!(unanswered(&mut w, 1), 1);
    // Every listing would ask again: not while it is being asked.
    w.run(Cmd::Reload);
    w.draw(Vec::new(), NONE);
    assert_eq!((w.app.devices.asking[&home], unanswered(&mut w, 1)), (asked, 1));
    // Long after it is, and the thread that hung is given up by the worker's own rule.
    long_ago(w.app.devices.asking.get_mut(&home).unwrap());
    w.run(Cmd::Reload);
    w.draw(Vec::new(), NONE);
    assert!(w.app.devices.asking[&home] > asked);
    assert_eq!(unanswered(&mut w, 1), 1, "the worker still waits for the first");
}

#[test]
fn a_path_that_cannot_be_completed_says_so_and_another_still_is() {
    let mut w = Window::new("complete-hangs", &[]);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    w.press(CTRL, Key::L);
    let typed = |w: &mut Window, text: &str| {
        w.app.location.as_mut().unwrap().text = text.into();
        w.draw(Vec::new(), NONE);
        w.press(NONE, Key::Tab);
    };
    typed(&mut w, "/hangs/x");
    assert_eq!(w.app.location.as_ref().unwrap().error, None);
    long_ago(&mut w.app.completing.as_mut().unwrap().1);
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.location.as_ref().unwrap().error.as_deref(), Some("“/hangs/x” does not answer"));
    // Tab still completes what is elsewhere.
    let text = format!("{}/su", w.home.display());
    typed(&mut w, &text);
    until(&mut w, "it is completed", |app| app.location.as_ref().is_some_and(|path| path.text.ends_with("/sub/")));
}
