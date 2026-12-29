use super::toolbar::label;
use super::*;
use egui::{Event, PointerButton, Pos2};
use std::fs;
use std::time::Duration;

/// Its own home, with sub/ (deep/), b.png, a.txt and c.txt; removed on drop.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The picker in a window, with files of its own.
struct Window {
    dir: Dir,
    picker: Picker,
    ctx: egui::Context,
    time: f64,
}

impl Window {
    fn new(tag: &str, mode: Mode, name: Option<&str>) -> Window {
        let home = std::env::temp_dir().join(format!("rustop-common-picker-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("sub/deep")).unwrap();
        for name in ["a.txt", "c.txt", ".hid"] {
            fs::write(home.join(name), name).unwrap();
        }
        image::RgbImage::from_pixel(8, 4, image::Rgb([255, 0, 0])).save(home.join("b.png")).unwrap();
        Window::open(Dir(home), mode, Some(""), name)
    }

    /// `folder` in home, or the one last used.
    fn open(dir: Dir, mode: Mode, folder: Option<&str>, name: Option<&str>) -> Window {
        let ctx = egui::Context::default();
        let roots = Roots { home: dir.0.clone(), config: dir.0.join(".config"), state: dir.0.join(".state") };
        let folder = folder.map(|f| absolute(&dir.0.join(f))).unwrap_or_default();
        let picker = Picker::with_roots(&ctx, roots, Model::new(mode, folder, vec![], 0), name.map(OsString::from));
        let mut w = Window { dir, picker, ctx, time: 0.0 };
        w.settle();
        w
    }

    fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) -> Option<Vec<PathBuf>> {
        events.insert(0, Event::ModifiersChanged(modifiers));
        self.time += 0.05;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 500.0));
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
        let mut picked = Picked::None;
        let picker = &mut self.picker;
        self.ctx.run_ui(input, |ui| picked = picker.show(ui)).textures_delta.clear(); // epaint insists they are handled
        match picked {
            Picked::Accept(paths) => Some(paths),
            Picked::None => None,
        }
    }

    /// Until the worker has answered everything asked so far.
    fn settle(&mut self) -> Option<Vec<PathBuf>> {
        let mut picked = None;
        let start = Instant::now();
        // It answers in turn, and nothing else asks for this.
        self.picker.sidebar.devices = vec![Place { name: "waiting".into(), path: "/".into() }];
        self.picker.ask(Req::Sidebar);
        while self.picker.sidebar.devices.first().is_some_and(|d| d.name == "waiting") || self.picker.listing.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5), "the worker does not answer");
            picked = self.frame(vec![], Modifiers::NONE).or(picked);
            std::thread::sleep(Duration::from_millis(1));
        }
        self.frame(vec![], Modifiers::NONE).or(picked)
    }

    fn press_with(&mut self, key: Key, modifiers: Modifiers) -> Option<Vec<PathBuf>> {
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let picked = self.frame(vec![event(true)], modifiers);
        let picked = picked.or(self.frame(vec![event(false)], Modifiers::NONE));
        picked.or(self.settle())
    }

    fn press(&mut self, key: Key) -> Option<Vec<PathBuf>> {
        self.press_with(key, Modifiers::NONE)
    }

    fn text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.into())], Modifiers::NONE);
        self.settle();
    }

    fn click(&mut self, at: Pos2, count: usize, modifiers: Modifiers) -> Option<Vec<PathBuf>> {
        self.time += 5.0;
        self.frame(vec![Event::PointerMoved(at)], modifiers);
        let mut picked = None;
        for pressed in [true, false].repeat(count) {
            let event = Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers };
            picked = self.frame(vec![event], modifiers).or(picked);
        }
        picked.or(self.settle())
    }

    /// The middle of the `n`th entry's name.
    fn row(&self, n: usize) -> Pos2 {
        self.picker.drawn[n].1.left_center() + vec2(60.0, 0.0)
    }

    /// Two quick clicks on `at`, with idle frames after each, as in a window; `between` them.
    fn double_click(&mut self, at: Pos2, between: impl FnOnce(&mut Window)) -> Option<Vec<PathBuf>> {
        self.time += 5.0;
        self.frame(vec![Event::PointerMoved(at)], Modifiers::NONE);
        let click = |w: &mut Window| {
            let button = |pressed| vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }];
            w.frame(button(true), Modifiers::NONE);
            let picked = w.frame(button(false), Modifiers::NONE);
            w.frame(vec![], Modifiers::NONE);
            picked.or(w.frame(vec![], Modifiers::NONE))
        };
        let first = click(self);
        between(self);
        let second = click(self);
        first.or(second)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.0.join(path)
    }

    fn folder(&self) -> &Path {
        self.picker.model.folder()
    }

    fn chosen(&self) -> Vec<String> {
        self.picker.model.chosen().map(|e| e.name.to_string_lossy().into_owned()).collect()
    }
}

#[test]
fn a_path_in_parts() {
    let names = |path: &str| parts(path.as_ref(), "/home/m".as_ref()).into_iter().map(|p| p.name).collect::<Vec<_>>();
    assert_eq!(names("/home/m/Pictures"), ["Home", "Pictures"]);
    assert_eq!(names("/usr/share"), ["/", "usr", "share"]);
    assert_eq!((names("/home/m"), names("/")), (vec!["Home".to_string()], vec!["/".to_string()]));
    assert_eq!(parts("/usr/share".as_ref(), "/home/m".as_ref())[1].path, Path::new("/usr"));
}

#[test]
fn dates() {
    // SAFETY: as in `date_text`; `mktime` reads and corrects its argument.
    let time = |year: i32, month: i32, day: i32| unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_isdst) = (year - 1900, month - 1, day, 14, 2, -1);
        libc::mktime(&mut tm)
    };
    let now = time(2026, 12, 28);
    assert_eq!(date_text(time(2026, 12, 27), now), "Dec 27 14:02");
    assert_eq!(date_text(time(2026, 11, 2), now), "Nov 02 14:02");
    assert_eq!(date_text(time(2024, 12, 27), now), "Dec 27 2024");
    for odd in [i64::MIN, i64::MAX] {
        date_text(odd, now);
    }
}

#[test]
fn file_types_and_the_nearest_place() {
    let filter = |name: &str, patterns: &[&str]| Filter { name: name.into(), patterns: patterns.iter().map(|p| p.to_string()).collect() };
    assert_eq!(label(&filter("Pictures", &["*.png", "*.jpg"])), "Pictures (*.png *.jpg)");
    assert_eq!(label(&filter("Text (*.txt)", &["*.txt"])), "Text (*.txt)");
    assert_eq!(label(&filter("*.txt", &["*.txt"])), "*.txt");
    assert_eq!(label(&filter("All files", &[])), "All files");
    assert_eq!(label(&filter("All files", &["*"])), "All files");
    assert!(label(&filter("Pictures", &["*.x"; 100])).len() < 60);

    let places = ["/home/m", "/home/m/Pictures", "/mnt/x", "/home/m/Pictures"].map(|p| Place { name: p.into(), path: p.into() });
    let nearest = |folder: &str| sidebar::nearest(places.iter(), folder.as_ref());
    assert_eq!((nearest("/home/m/Pictures/trip"), nearest("/home/m/x"), nearest("/usr")), (Some(1), Some(0), None));
}

#[test]
fn typing_enter_and_backspace() {
    let mut w = Window::new("typing", Mode::Open, None);
    assert_eq!(w.press(Key::Enter), None); // nothing is chosen
    w.text("SU");
    assert_eq!(w.chosen(), ["sub"]);
    assert!(w.picker.wants_escape());
    assert_eq!(w.press(Key::Enter), None);
    assert_eq!((w.folder(), w.picker.model.typed()), (w.at("sub").as_path(), ""));
    w.press(Key::Backspace);
    assert_eq!(w.folder(), w.at(""));
    w.press_with(Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(w.folder(), w.at("sub"));
    w.press_with(Key::ArrowUp, Modifiers::ALT);
    // Backspace takes a letter first.
    w.text("c");
    w.press(Key::Backspace);
    assert_eq!((w.folder(), w.picker.model.typed()), (w.at("").as_path(), ""));
    // From the top: the match that was selected went with the filter.
    w.press(Key::ArrowDown);
    w.press(Key::ArrowDown);
    assert_eq!(w.press(Key::Enter), Some(vec![w.at("a.txt")]));
}

#[test]
fn escape_closes_one_thing_at_a_time() {
    let mut w = Window::new("escape", Mode::Open, None);
    w.text("a");
    w.press_with(Key::L, Modifiers::COMMAND);
    assert!(w.picker.path.is_some());
    w.press(Key::Escape);
    assert!(w.picker.path.is_none() && w.picker.wants_escape());
    w.press(Key::Escape);
    assert!(!w.picker.wants_escape());
}

#[test]
fn a_typed_path() {
    let mut w = Window::new("path", Mode::Open, None);
    w.text("~");
    w.text("/su");
    let path = |w: &Window| w.picker.path.as_ref().map(|p| p.text.clone());
    assert_eq!(path(&w).as_deref(), Some("~/su"));
    w.press(Key::Tab);
    assert_eq!(path(&w).as_deref(), Some("~/sub/"));
    w.press(Key::Enter);
    assert_eq!((w.folder(), path(&w)), (w.at("sub").as_path(), None));
    // One to a file selects it, a hidden one too.
    for file in ["c.txt", ".hid"] {
        w.text(&format!("{}/{file}", w.dir.0.display()));
        assert_eq!(w.press(Key::Enter), None);
        assert_eq!((w.folder(), w.chosen()), (w.at("").as_path(), vec![file.to_string()]));
    }
    // The button is Enter while the path is open.
    w.text("/nope/x");
    assert_eq!(w.picker.accept(), None);
    w.settle();
    assert!(w.picker.path.as_ref().unwrap().error.is_some());
}

#[test]
fn a_double_click_and_the_preview() {
    let mut w = Window::new("mouse", Mode::OpenMany, None);
    w.click(w.row(2), 1, Modifiers::NONE);
    assert_eq!(w.chosen(), ["b.png"]);
    assert!(w.picker.preview.is_some());
    w.click(w.row(3), 1, Modifiers::COMMAND);
    assert_eq!(w.chosen(), ["b.png", "c.txt"]);
    assert!(w.picker.preview.is_none());
    w.click(w.row(1), 1, Modifiers::SHIFT); // from the last one clicked
    assert_eq!(w.picker.accept(), Some(["a.txt", "b.png", "c.txt"].map(|n| w.at(n)).to_vec()));
    assert_eq!(w.click(w.row(1), 2, Modifiers::NONE), Some(vec![w.at("a.txt")]));
    assert_eq!(w.click(w.row(0), 2, Modifiers::NONE), None);
    assert_eq!(w.folder(), w.at("sub"));
}

#[test]
fn saving_asks_before_it_replaces() {
    let mut w = Window::new("save", Mode::Save, Some("a.txt"));
    assert_eq!(w.press(Key::Enter), None);
    assert!(w.picker.question.is_some() && w.picker.wants_escape());
    // Neither Enter nor the button is the answer: Cancel has the focus.
    assert_eq!(w.picker.accept(), None);
    assert_eq!(w.press(Key::Enter), None);
    assert!(w.picker.question.is_none());
    w.press(Key::Enter);
    w.press(Key::Tab);
    assert_eq!(w.press(Key::Enter), Some(vec![w.at("a.txt")]));
    w.press(Key::Escape);

    // Typing replaces the name and leaves the extension.
    w.picker.set_name("a.txt".into());
    w.text("new");
    assert_eq!(w.press(Key::Enter), Some(vec![w.at("new.txt")]));
    assert!(!w.at("new.txt").exists());
    w.picker.set_name("a/b".into());
    assert_eq!(w.picker.accept(), None);
    assert!(w.picker.message.is_some());
    // The name of a folder leads into it, and stays for the user to change.
    w.picker.set_name("sub".into());
    assert_eq!(w.press(Key::Enter), None);
    assert_eq!((w.folder(), w.picker.name_text.as_str()), (w.at("sub").as_path(), "sub"));
    w.text("~");
    w.text("/c.txt");
    assert_eq!(w.press(Key::Enter), None);
    assert_eq!((w.folder(), w.picker.name_text.as_str()), (w.at("").as_path(), "c.txt"));
    // A click on a file takes its name.
    assert_eq!(w.click(w.row(1), 1, Modifiers::NONE), None);
    assert_eq!(w.picker.name, "a.txt");
}

#[test]
fn typing_at_once_replaces_the_name_before_the_extension() {
    let mut w = Window::new("stem", Mode::Save, Some("a.tar.gz"));
    w.text("new");
    assert_eq!((w.picker.name.to_str(), w.picker.name_text.as_str()), (Some("new.gz"), "new.gz"));
}

#[test]
fn a_new_folder() {
    let mut w = Window::new("folder", Mode::Save, Some("x"));
    let new = |w: &mut Window, name: &str| {
        w.picker.new_folder = Some(NewFolder::default());
        w.ctx.memory_mut(|m| m.request_focus(id("new folder")));
        w.settle();
        w.text(name);
        assert_eq!(w.picker.accept(), None);
        w.press(Key::Enter);
    };
    for bad in ["sub", "..", "a/b"] {
        new(&mut w, bad);
        assert!(w.picker.new_folder.as_ref().unwrap().error.is_some(), "{bad}");
    }
    w.press(Key::Escape);
    assert!(w.picker.new_folder.is_none());
    new(&mut w, "made");
    assert_eq!(w.folder(), w.at("made"));
    assert_eq!(w.picker.accept(), None);
    assert_eq!(w.settle(), Some(vec![w.at("made/x")]));
}

#[test]
fn folders_and_the_one_last_used() {
    let mut w = Window::new("folders", Mode::Folder, None);
    assert_eq!(w.picker.accept(), Some(vec![w.at("")]));
    w.press(Key::ArrowDown);
    assert_eq!(w.picker.accept(), Some(vec![w.at("sub")]));
    assert_eq!(w.press(Key::Enter), None);
    assert_eq!(w.press(Key::Enter), Some(vec![w.at("sub")]));
    w.picker.remember();
    let Window { dir, .. } = w;
    let w = Window::open(dir, Mode::Open, None, None);
    assert_eq!(w.folder(), w.at("sub"));
    fs::remove_dir_all(w.at("sub")).unwrap();
    let Window { dir, .. } = w;
    let w = Window::open(dir, Mode::Open, None, None);
    assert_eq!((w.folder(), w.picker.model.can_back(), w.picker.model.error()), (w.at("").as_path(), false, None));
}

#[test]
fn hidden_files_bookmarks_and_a_name_to_select() {
    let mut w = Window::new("keys", Mode::Open, Some("c.txt"));
    assert_eq!(w.chosen(), ["c.txt"]);
    w.press_with(Key::H, Modifiers::COMMAND);
    assert!(w.picker.model.hidden() && w.picker.model.visible().iter().any(|e| e.name == ".hid"));
    w.press_with(Key::D, Modifiers::COMMAND);
    assert_eq!(w.picker.sidebar.bookmarks.iter().map(|b| b.path.clone()).collect::<Vec<_>>(), [absolute(&w.at(""))]);
    assert!(w.at(".config/gtk-3.0/bookmarks").exists());
}

#[test]
fn a_double_click_under_a_message_opens_what_it_was_on() {
    for (n, name) in [(1, "a.txt"), (2, "b.png"), (3, "c.txt")] {
        let mut w = Window::new("message", Mode::Open, None);
        w.picker.message = Some("something went wrong".into());
        w.frame(vec![], Modifiers::NONE);
        assert_eq!(w.picker.drawn[n].0, name);
        let at = w.row(n);
        assert_eq!(w.double_click(at, |_| {}), Some(vec![w.at(name)]));
    }
}

#[test]
fn two_clicks_on_two_entries_are_no_double_click() {
    // `.hid` pushes the files one row down.
    let mut w = Window::new("moved", Mode::Open, None);
    let at = w.row(2);
    let show_hidden = |w: &mut Window| {
        w.picker.model.toggle_hidden();
        w.frame(vec![], Modifiers::NONE); // egui looks where the rows were in the frame before
    };
    assert_eq!(w.double_click(at, show_hidden), None);
    assert_eq!(w.chosen(), ["a.txt"]);
}

#[test]
fn a_name_that_is_not_utf8_is_saved_over_as_it_is() {
    let odd = OsStr::from_bytes(b"a\xff.txt");
    let mut w = Window::new("odd", Mode::Save, Some("new.txt"));
    fs::write(w.dir.0.join(odd), "x").unwrap();
    w.picker.go(w.dir.0.clone());
    w.settle();
    let at = w.row(2);
    assert_eq!(w.picker.drawn[2].0, odd);
    assert_eq!(w.double_click(at, |_| {}), None);
    w.settle();
    assert_eq!(w.picker.question, Some(w.dir.0.join(odd)));
    // Until the field is edited.
    w.press(Key::Escape);
    w.text("b");
    assert_eq!(w.picker.name.to_str(), Some(w.picker.name_text.as_str()));
}

#[test]
fn a_given_name_keeps_its_bytes() {
    let odd = |b: &[u8]| OsStr::from_bytes(b).to_os_string();
    let mut w = Window::new("given", Mode::Save, None);
    w.picker.set_name(odd(b"\xff.txt"));
    assert_eq!(w.press(Key::Enter), Some(vec![w.dir.0.join(odd(b"\xff.txt"))]));
    // Of two that look the same, the one named.
    for name in [b"\xfe.png", b"\xff.png"] {
        fs::write(w.dir.0.join(odd(name)), "").unwrap();
    }
    let roots = w.picker.roots.clone();
    for name in [b"\xfe.png", b"\xff.png"] {
        w.picker = Picker::with_roots(&w.ctx, roots.clone(), Model::new(Mode::Open, w.dir.0.clone(), vec![], 0), Some(odd(name)));
        w.settle();
        assert_eq!(w.picker.accept(), Some(vec![w.dir.0.join(odd(name))]));
    }
}

#[test]
fn what_is_found_for_another_name_or_folder_is_dropped() {
    let mut w = Window::new("stale", Mode::Save, Some("new.txt"));
    assert_eq!(w.picker.accept(), None);
    w.picker.set_name("a.txt".into());
    assert_eq!(w.settle(), None);
    assert!(w.picker.question.is_none() && w.picker.checking.is_none());
    assert_eq!(w.picker.accept(), None);
    w.picker.go(w.at("sub"));
    assert_eq!(w.settle(), None);
    assert!(w.picker.question.is_none());
    // An old reply for the path that is asked about again is as good as the new one; another is not.
    assert_eq!(w.picker.accept(), None);
    assert_eq!(w.picker.checked(w.at("a.txt"), Ok(There::Nothing)), None);
    assert!(w.picker.checking.is_some());
    assert_eq!(w.settle(), Some(vec![w.at("sub/a.txt")]));
}

#[test]
fn nothing_is_answered_before_the_folder_is_read() {
    let mut w = Window::new("early", Mode::Folder, None);
    w.picker.list();
    assert_eq!(w.picker.accept(), None);
    w.settle();
    assert_eq!(w.picker.accept(), Some(vec![w.at("")]));
    // Nor the folder shown, while the user looks for one that is not in it.
    w.text("zzz");
    assert_eq!(w.picker.accept(), None);
    assert!(w.picker.message.is_some());
}

/// Home with a hidden folder beside `sub`, and `text` typed into the filter.
fn typed(tag: &str, mode: Mode, text: &str) -> Window {
    let mut w = Window::new(tag, mode, None);
    fs::create_dir(w.at(".conf")).unwrap();
    w.picker.go(w.dir.0.clone());
    w.settle();
    w.text(text);
    w
}

#[test]
fn a_match_that_ctrl_h_shows_is_the_one_enter_takes() {
    let mut w = typed("ctrl-h", Mode::Folder, "conf");
    assert_eq!(w.press(Key::Enter), None);
    assert!(w.picker.message.is_some());
    w.press_with(Key::H, Modifiers::COMMAND);
    assert_eq!((w.chosen(), w.picker.message.clone()), (vec![".conf".to_string()], None));
    assert_eq!(w.press(Key::Enter), None);
    assert_eq!(w.folder(), w.at(".conf"));
    // Hidden again, it is no answer either, and nor is the folder shown.
    let mut w = typed("ctrl-h-off", Mode::Folder, "conf");
    w.press_with(Key::H, Modifiers::COMMAND);
    w.press_with(Key::H, Modifiers::COMMAND);
    assert_eq!((w.chosen().len(), w.picker.accept()), (0, None));
}

#[test]
fn the_folder_shown_is_no_answer_while_a_filter_is_typed() {
    let mut w = typed("ctrl-click", Mode::Folders, "su");
    assert_eq!(w.chosen(), ["sub"]);
    w.click(w.row(0), 1, Modifiers::COMMAND);
    assert!(w.chosen().is_empty());
    assert_eq!(w.picker.accept(), None);
    assert_eq!(w.press(Key::Enter), None);
    assert!(w.picker.message.is_some());
    w.press(Key::Escape);
    assert!(w.picker.message.is_none());
    assert_eq!(w.picker.accept(), Some(vec![w.at("")]));
}

#[test]
fn what_only_the_filter_selected_goes_with_it() {
    let mut w = typed("auto", Mode::Folder, "su");
    assert_eq!(w.chosen(), ["sub"]);
    w.press(Key::Escape);
    assert_eq!(w.picker.accept(), Some(vec![w.at("")]));
    // What the user picked stays.
    w.text("su");
    w.press(Key::ArrowDown);
    w.press(Key::Escape);
    assert_eq!(w.picker.accept(), Some(vec![w.at("sub")]));
}

#[test]
fn sorting_back_and_up_choose_nothing() {
    let mut w = typed("paths", Mode::Folder, "zzz");
    assert_eq!(w.picker.accept(), None);
    w.picker.model.sort_by(super::super::SortKey::Size);
    assert_eq!(w.picker.accept(), None);
    w.press(Key::Escape);
    w.picker.go(w.at("sub"));
    w.settle();
    for (key, folder) in [(Key::ArrowUp, ""), (Key::ArrowLeft, "sub")] {
        w.text("zzz");
        assert_eq!(w.picker.accept(), None);
        w.press_with(key, Modifiers::ALT);
        assert!(w.picker.message.is_none() && w.chosen().is_empty());
        assert_eq!(w.picker.accept(), Some(vec![w.at(folder)]));
    }
}

#[test]
fn accepting_nothing_says_so() {
    for mode in [Mode::Open, Mode::OpenMany] {
        let mut w = Window::new("nothing", mode, None);
        assert_eq!(w.picker.accept(), None);
        assert_eq!(w.picker.message.as_deref(), Some("Nothing is selected: choose a file first"));
        // And it goes once there is something.
        w.click(w.row(1), 1, Modifiers::NONE);
        assert_eq!(w.picker.message, None);
        assert!(w.picker.accept().is_some());
    }
    // There it means the folder shown.
    let mut w = Window::new("nothing", Mode::Folder, None);
    assert!(w.picker.accept().is_some() && w.picker.message.is_none());
}
