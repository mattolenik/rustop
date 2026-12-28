use super::toolbar::label;
use super::*;
use egui::{Event, PointerButton, Pos2, pos2};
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
        let picker = Picker::with_roots(&ctx, roots, Model::new(mode, folder, vec![], 0), name.map(str::to_string));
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
    fn settle(&mut self) {
        let start = Instant::now();
        // It answers in turn, and nothing else asks for this.
        self.picker.sidebar.devices = vec![Place { name: "waiting".into(), path: "/".into() }];
        self.picker.ask(Req::Sidebar);
        while self.picker.sidebar.devices.first().is_some_and(|d| d.name == "waiting") || self.picker.listing.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5), "the worker does not answer");
            self.frame(vec![], Modifiers::NONE);
            std::thread::sleep(Duration::from_millis(1));
        }
        self.frame(vec![], Modifiers::NONE);
    }

    fn press_with(&mut self, key: Key, modifiers: Modifiers) -> Option<Vec<PathBuf>> {
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let picked = self.frame(vec![event(true)], modifiers);
        self.frame(vec![event(false)], Modifiers::NONE);
        self.settle();
        picked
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
        self.settle();
        picked
    }

    /// The middle of the `n`th entry's name.
    fn row(&self, n: usize) -> Pos2 {
        let mut at = Pos2::ZERO;
        let mut output = self.ctx.run_ui(Default::default(), |ui| at.y = rows::height(ui));
        output.textures_delta.clear();
        // The toolbar, its gap, a line, the headers and theirs.
        let top = 28.0 + if self.picker.saving() { 28.0 + GAP + 6.0 } else { 0.0 } + GAP + 1.0 + at.y + 3.0;
        pos2(SIDEBAR + 60.0, top + (n as f32 + 0.5) * at.y)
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
    w.press(Key::ArrowDown);
    w.press(Key::ArrowDown);
    assert_eq!(w.press(Key::Enter), Some(vec![w.at("c.txt")]));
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
    assert_eq!((w.folder(), w.picker.name.as_str()), (w.at("sub").as_path(), "sub"));
    w.text("~");
    w.text("/c.txt");
    assert_eq!(w.press(Key::Enter), None);
    assert_eq!((w.folder(), w.picker.name.as_str()), (w.at("").as_path(), "c.txt"));
    // A click on a file takes its name.
    assert_eq!(w.click(w.row(1), 1, Modifiers::NONE), None);
    assert_eq!(w.picker.name, "a.txt");
}

#[test]
fn typing_at_once_replaces_the_name_before_the_extension() {
    let mut w = Window::new("stem", Mode::Save, Some("a.tar.gz"));
    w.text("new");
    assert_eq!(w.picker.name, "new.gz");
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
    assert_eq!(w.picker.accept(), Some(vec![w.at("made/x")]));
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
