//! The window without a screen, against real folders.

use super::*;
use crate::entry::Kind;
use eframe::egui::{Key, Modifiers};
use std::ffi::OsString;
use std::fs;

mod clip;
mod ops;
mod names;
mod trashed;
mod properties;
mod session;
mod drag;
mod keys;
mod looks;

/// A window without a screen, in a home of its own with `sub/` (`deep/`, `f.txt`, `.dot`) and
/// `a.txt`; in `sub/deep/`, `listed`, which its `.hidden` file names, and `broken`, a link to nowhere.
struct Window {
    app: App,
    home: PathBuf,
    time: f64,
    size: egui::Vec2,
    /// Whether the window has the keyboard, as egui-winit says with every `WindowFocused`.
    focused: bool,
    /// What the last frame asked of the window itself.
    asked: Vec<ViewportCommand>,
    /// The text that the last frame put on the clipboard: a field's.
    copied: Option<String>,
    /// What a screen reader was told of in it: what it is called, and where it is.
    labels: Vec<(String, Rect)>,
    /// What it painted.
    shapes: Vec<egui::Shape>,
    // After `app`, which writes its state when it goes.
    _dir: Dir,
}

/// What the status row says just happened; empty if nothing did.
fn said(w: &Window) -> &str {
    w.app.said.as_ref().map_or("", |(what, _)| what.as_str())
}

/// Removed on drop.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Window {
    fn new(tag: &str, args: &[&str]) -> Window {
        let dir = std::env::temp_dir().join(format!("file-explorer-ui-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let home = dir.join("home");
        fs::create_dir_all(home.join("sub/deep")).unwrap();
        for file in ["a.txt", "sub/f.txt", "sub/.dot", "sub/deep/listed"] {
            fs::write(home.join(file), "").unwrap();
        }
        fs::write(home.join("sub/deep/.hidden"), "listed\n").unwrap();
        std::os::unix::fs::symlink("nowhere", home.join("sub/deep/broken")).unwrap();
        Window::open(dir, args)
    }

    /// In the folder of a window that was there before, or would have been.
    fn open(dir: PathBuf, args: &[&str]) -> Window {
        let home = dir.join("home");
        let launch = crate::args::parse(args.iter().map(OsString::from), &home);
        let roots = Roots { home: home.clone(), config: dir.join("config"), state: dir.join("state") };
        // (Its Trash is `Trash` in `dir`: `trash::Roots::of`.)
        let app = App::with(egui::Context::default(), roots, dir.join("cache"), launch);
        app.ctx.enable_accesskit();
        let mut window = Window { app, home, time: 0.0, size: vec2(900.0, 500.0), focused: true, asked: Vec::new(), copied: None, labels: Vec::new(), shapes: Vec::new(), _dir: Dir(dir) };
        window.settle();
        window
    }

    /// Takes the worker's answers until `done`.
    fn wait(&mut self, done: impl Fn(&App) -> bool) {
        for _ in 0..1000 {
            self.app.receive();
            if done(&self.app) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the worker does not answer");
    }

    /// Until the place shown is listed, and watched: a change before that would be told by nothing.
    fn settle(&mut self) {
        self.wait(|app| app.watcher.in_place() && app.tabs.shown().panes.iter().all(|pane| !pane.starting && !pane.loading()));
    }

    fn run(&mut self, cmd: Cmd) {
        self.app.run(cmd);
        self.settle();
    }

    /// A frame of the window with these events in it.
    fn draw(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
        events.insert(0, Event::ModifiersChanged(modifiers));
        self.time += 0.05;
        let screen = Rect::from_min_size(egui::Pos2::ZERO, self.size);
        let focus = |event: &Event| if let Event::WindowFocused(focused) = event { Some(*focused) } else { None };
        self.focused = events.iter().filter_map(focus).next_back().unwrap_or(self.focused);
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), focused: self.focused, events, ..Default::default() };
        let (ctx, app) = (self.app.ctx.clone(), &mut self.app);
        let mut input = input;
        eframe::App::raw_input_hook(app, &ctx, &mut input); // a drag's release, and where it is
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear(); // epaint insists they are handled
        self.shapes.clear();
        let mut painted: Vec<egui::Shape> = std::mem::take(&mut out.shapes).into_iter().map(|clipped| clipped.shape).collect();
        while let Some(shape) = painted.pop() {
            if let egui::Shape::Vec(inner) = shape { painted.extend(inner) } else { self.shapes.push(shape) }
        }
        self.copied = out.platform_output.commands.iter().find_map(|command| if let egui::OutputCommand::CopyText(text) = command { Some(text.clone()) } else { None });
        let nodes = out.platform_output.accesskit_update.map(|update| update.nodes).unwrap_or_default();
        let label = |node: &egui::accesskit::Node| {
            let b = node.bounds()?;
            // A text's words are its value.
            Some((node.label().or(node.value())?.to_owned(), Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))))
        };
        self.labels = nodes.iter().filter_map(|(_, node)| label(node)).collect();
        self.labels.sort_by_key(|(_, rect)| (rect.top() as i32, rect.left() as i32));
        self.asked = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
    }

    /// A key pressed and let go, and the window drawn again once the worker has answered.
    fn press(&mut self, modifiers: Modifiers, key: Key) {
        let events = [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        self.draw(events.to_vec(), modifiers);
        self.settle();
        self.draw(Vec::new(), Modifiers::NONE);
    }

    /// Where the first thing called so is, from the top left, in a frame drawn now.
    fn find(&mut self, label: &str) -> Option<Rect> {
        self.draw(Vec::new(), Modifiers::NONE);
        self.labels.iter().find(|(name, _)| name == label).map(|(_, rect)| *rect)
    }

    /// Where all that is called so is.
    fn labels_named(&mut self, label: &str) -> Vec<Rect> {
        self.draw(Vec::new(), Modifiers::NONE);
        self.labels.iter().filter(|(name, _)| name == label).map(|(_, rect)| *rect).collect()
    }

    fn button(&mut self, at: egui::Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
        self.draw(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers }], modifiers);
    }

    /// A click on the first thing called so, and the window drawn again once the worker has answered.
    fn click(&mut self, label: &str, button: PointerButton, modifiers: Modifiers) {
        let at = self.find(label).unwrap_or_else(|| panic!("no {label} in {:?}", self.labels)).center();
        self.click_at(at, button, modifiers);
    }

    fn click_at(&mut self, at: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
        self.button(at, button, true, modifiers);
        self.button(at, button, false, modifiers);
        self.settle();
        self.draw(Vec::new(), Modifiers::NONE);
        self.time += 1.0; // the next is no double click
    }

    /// The folders of the tabs, the active one in brackets, and the two of a split one with the focused one first.
    fn tabs(&self) -> String {
        let tabs = &self.app.tabs;
        let name = |pane: &Pane| title(pane.place(), &self.home);
        let tab = |i: usize| {
            let tab = tabs.tab(i);
            let both = tab.panes.iter().filter(|pane| pane.id() != tab.pane().id()).fold(name(tab.pane()), |all, pane| format!("{all}+{}", name(pane)));
            if i == tabs.active() { format!("[{both}]") } else { both }
        };
        (0..tabs.len()).map(tab).collect::<Vec<_>>().join(" ")
    }

    fn bookmarks(&self) -> String {
        let file = self.home.parent().unwrap().join("config/gtk-3.0/bookmarks");
        fs::read_to_string(file).unwrap_or_default().replace(&format!("file://{}/", self.home.display()), "~/")
    }

    /// Letters typed.
    fn type_text(&mut self, text: &str) {
        self.draw(vec![Event::Text(text.into())], Modifiers::NONE);
        self.draw(Vec::new(), Modifiers::NONE);
    }

    /// The names listed.
    fn names(&self) -> Vec<String> {
        self.app.tabs.pane().entries().iter().map(|e| e.name.to_string_lossy().into_owned()).collect()
    }

    fn menu_open(&self) -> bool {
        egui::Popup::is_any_open(&self.app.ctx)
    }

    /// The folder shown, from home on, and the names selected in it.
    fn shown(&self) -> (String, Vec<String>) {
        let pane = self.app.tabs.pane();
        let folder = pane.place().folder().unwrap().strip_prefix(&self.home).unwrap().display().to_string();
        (folder, pane.selected().iter().map(|&i| pane.entries()[i].name.to_string_lossy().into_owned()).collect())
    }
}

fn at(folder: &str, selected: &[&str]) -> (String, Vec<String>) {
    (folder.into(), selected.iter().map(|s| s.to_string()).collect())
}

#[test]
fn a_launch_shows_home_a_folder_or_a_file_in_its_folder() {
    assert_eq!(Window::new("home", &[]).shown(), at("", &[]));
    let mut w = Window::new("folder", &["sub"]);
    assert_eq!(w.shown(), at("sub", &[]));
    // Nothing leads back from where it began.
    w.run(Cmd::Back);
    assert_eq!(w.shown(), at("sub", &[]));
    let mut w = Window::new("file", &["sub/f.txt"]);
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    w.run(Cmd::Back);
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    assert_eq!(Window::new("select", &["--select", "sub"]).shown(), at("", &["sub"]));
    // A hidden one is shown to be selected: hidden by its dot, or by the folder's `.hidden` file.
    let w = Window::new("hidden", &["sub/.dot"]);
    assert_eq!((w.shown(), w.app.tabs.pane().hidden()), (at("sub", &[".dot"]), true));
    let w = Window::new("listed", &["sub/deep/listed"]);
    assert_eq!((w.shown(), w.app.tabs.pane().hidden()), (at("sub/deep", &["listed"]), true));
    // A link that leads nowhere is an item of its folder like any other.
    let w = Window::new("broken", &["sub/deep/broken"]);
    assert_eq!((w.shown(), w.app.tabs.pane().hidden(), w.app.tabs.pane().error()), (at("sub/deep", &["broken"]), false, None));
    let w = Window::new("missing", &["nope/x"]);
    assert_eq!((w.shown(), w.app.tabs.pane().error().is_some()), (at("nope/x", &[]), true));
}

#[test]
fn moving_around() {
    let mut w = Window::new("moving", &[]);
    w.app.tabs.pane_mut().click(1, Default::default()); // folders come first
    w.run(Cmd::Open);
    assert_eq!(w.shown(), at("", &["a.txt"]), "a file is not gone into");
    w.app.tabs.pane_mut().click(0, Default::default());
    w.run(Cmd::Open);
    assert_eq!(w.shown(), at("sub", &[]));
    w.run(Cmd::Up);
    assert_eq!(w.shown(), at("", &["sub"]), "where it came from is selected");
    w.run(Cmd::Back);
    assert_eq!(w.shown(), at("sub", &[]));
    w.run(Cmd::Jump(-1));
    w.run(Cmd::Forward);
    assert_eq!(w.shown(), at("sub", &[]));
    w.run(Cmd::Home);
    assert_eq!(w.shown(), at("", &[]));
    // A place that is no folder is left like any other.
    w.run(Cmd::Go(Place::Trash));
    assert_eq!((w.names(), w.app.tabs.pane().error()), (vec![], None));
    w.run(Cmd::Back);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
    assert_eq!(w.shown(), at("sub/deep", &[]));

    // A typed path: a file's is its folder with the file selected, and a wrong one stays to be put right.
    w.run(Cmd::EditLocation);
    let typed = |w: &mut Window, text: &str| {
        let path = w.app.location.as_mut().unwrap();
        (path.text, path.error) = (text.into(), None); // as typing does
        w.app.run(Cmd::GoTo(text.into()));
        w.wait(|app| app.location.as_ref().is_none_or(|path| path.error.is_some()));
        w.settle();
    };
    typed(&mut w, "~/sub/nope");
    assert!(w.app.location.as_ref().unwrap().error.is_some());
    assert_eq!(w.shown(), at("sub/deep", &[]));
    typed(&mut w, "../f.txt");
    assert_eq!((w.shown(), w.app.location.is_none()), (at("sub", &["f.txt"]), true));
    // One hidden by the folder's `.hidden` file is shown for it, and a broken link is found.
    for name in ["broken", "listed"] {
        w.run(Cmd::EditLocation);
        typed(&mut w, &format!("deep/{name}"));
        assert_eq!((w.shown(), w.app.tabs.pane().hidden()), (at("sub/deep", &[name]), name == "listed"));
        w.run(Cmd::Up);
    }
    // Back and Forward select again what had the focus.
    w.run(Cmd::Back);
    assert_eq!(w.shown(), at("sub/deep", &["listed"]));
    w.run(Cmd::Back);
    w.run(Cmd::Back);
    assert_eq!(w.shown(), at("sub/deep", &["broken"]));
    w.run(Cmd::Jump(3));
    assert_eq!(w.shown(), at("sub", &["deep"]));
    w.run(Cmd::ToggleHidden);
    // An answer for a path that was given up is dropped.
    w.app.found("~".into(), Ok((w.home.clone(), None)));
    assert_eq!(w.shown(), at("sub", &["deep"]));

    w.run(Cmd::SortBy(crate::order::SortKey::Size));
    w.run(Cmd::SortBy(crate::order::SortKey::Size));
    assert_eq!((w.app.tabs.pane().sort().key, w.app.tabs.pane().sort().descending), (crate::order::SortKey::Size, true));
    w.run(Cmd::Escape);
    assert!(w.app.tabs.pane().selected().is_empty());
}

#[test]
fn a_key_is_a_command_or_the_field_s_and_never_both() {
    const NONE: Modifiers = Modifiers::NONE;
    // As winit sends Ctrl on Linux, which is what egui's own shortcuts go by.
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const ALT: Modifiers = Modifiers::ALT;
    let mut w = Window::new("keys", &["sub"]);
    let zoom = |w: &Window| (w.app.tabs.pane().zoom, w.app.ctx.zoom_factor());
    let text = |w: &Window| w.app.location.as_ref().map(|path| path.text.clone());

    // Nothing has the keyboard: a key is its command, and egui's own zoom stays out of it.
    w.press(ALT, Key::ArrowUp);
    assert_eq!(w.shown(), at("", &["sub"]));
    w.press(CTRL, Key::H);
    assert!(w.app.tabs.pane().hidden());
    w.press(NONE, Key::Backspace);
    assert_eq!(w.shown(), at("sub", &[]));
    w.press(CTRL, Key::Plus);
    w.press(CTRL, Key::Equals);
    assert_eq!(zoom(&w), (pane::ZOOM + 2, 1.0));
    w.press(CTRL, Key::Minus);
    assert_eq!(zoom(&w), (pane::ZOOM + 1, 1.0));
    w.press(CTRL, Key::Num0);
    assert_eq!(zoom(&w), (pane::ZOOM, 1.0));

    // The path field has the keys it edits with: each takes a character, and does nothing else.
    w.press(CTRL, Key::L);
    let whole = text(&w).unwrap();
    assert!(whole.ends_with("/sub/"));
    w.press(CTRL, Key::H);
    w.press(NONE, Key::Backspace);
    assert_eq!((text(&w).as_deref(), w.app.tabs.pane().hidden(), w.shown()), (Some(&whole[..whole.len() - 2]), true, at("sub", &[])));
    // Every other key is its command there too, and the field does not get it as well.
    w.press(CTRL, Key::Plus);
    assert_eq!((text(&w).as_deref(), zoom(&w)), (Some(&whole[..whole.len() - 2]), (pane::ZOOM + 1, 1.0)));
    w.press(ALT, Key::ArrowRight); // Forward, and no word to the right
    assert_eq!((text(&w), w.shown()), (None, at("", &["sub"])));

    // Escape goes back one level at a time: the field, then the selection.
    w.app.tabs.pane_mut().click(0, Default::default());
    w.press(CTRL, Key::L);
    w.press(NONE, Key::Escape);
    assert_eq!((text(&w), w.shown()), (None, at("", &["sub"])));
    w.press(NONE, Key::Escape);
    assert_eq!(w.shown(), at("", &[]));
}

#[test]
fn a_focused_button_leaves_the_view_its_keys() {
    const NONE: Modifiers = Modifiers::NONE;
    let focused = |w: &Window| w.app.ctx.memory(|m| m.focused());
    let mut w = Window::new("tabbed", &["sub"]);
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Tab);
    let button = focused(&w);
    assert!(button.is_some(), "Tab reaches the toolbar");
    // The arrows and typing are still the view's, and the focus stays on the button.
    w.press(NONE, Key::ArrowDown);
    w.press(Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!((w.shown(), focused(&w)), (at("sub", &["deep", "f.txt"]), button));
    w.type_text("d");
    assert_eq!((w.shown(), focused(&w)), (at("sub", &["deep"]), button));
    // So are the commands: Backspace is Back, not the button's.
    w.run(Cmd::Open);
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Backspace);
    assert_eq!((w.shown(), focused(&w)), (at("sub", &["deep"]), button));
    // Space presses the button, and selects nothing: the first stop is Up.
    w.press(NONE, Key::Space);
    assert_eq!((w.shown(), focused(&w)), (at("", &["sub"]), button));
    // Escape lets go of the button first, then of the selection.
    w.press(NONE, Key::Escape);
    assert_eq!((focused(&w), w.shown()), (None, at("", &["sub"])));
    w.press(NONE, Key::Escape);
    assert_eq!(w.shown(), at("", &[]));
}

#[test]
fn selecting_with_the_keys_the_filter_and_escape() {
    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const SHIFT: Modifiers = Modifiers::SHIFT;
    let mut w = Window::new("selecting", &[]);
    for name in ["b.txt", "c.rs", "d.rs"] {
        fs::write(w.home.join(name), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 5); // the folder is watched, or else read again
    assert_eq!(w.names(), ["sub", "a.txt", "b.txt", "c.rs", "d.rs"]);
    w.draw(Vec::new(), NONE);

    // The view's keys go through the list to the items.
    w.press(NONE, Key::ArrowDown);
    w.press(SHIFT, Key::ArrowDown);
    w.press(SHIFT, Key::ArrowDown);
    assert_eq!(w.shown(), at("", &["sub", "a.txt", "b.txt"]));
    w.press(CTRL, Key::ArrowDown);
    w.press(NONE, Key::Space);
    assert_eq!(w.shown(), at("", &["sub", "a.txt", "b.txt", "c.rs"]));
    w.press(CTRL | SHIFT, Key::A);
    assert_eq!(w.shown(), at("", &["d.rs"]));
    w.press(CTRL, Key::A);
    assert_eq!(w.shown().1.len(), 5);
    w.type_text("c");
    assert_eq!(w.shown(), at("", &["c.rs"]));

    // The filter: its field has the keyboard, and the names that pass are left.
    w.press(CTRL, Key::I);
    assert!(w.app.tabs.pane().filtering);
    w.type_text("*.rs");
    assert_eq!((w.app.tabs.pane().filter(), w.names(), w.shown()), ("*.rs", vec!["c.rs".into(), "d.rs".into()], at("", &["c.rs"])));
    w.press(NONE, Key::ArrowDown); // the field's, not the view's
    assert_eq!(w.shown(), at("", &["c.rs"]));
    // Enter gives the keyboard back to the view, and the filter stays.
    w.press(NONE, Key::Enter);
    w.press(NONE, Key::ArrowDown);
    assert_eq!((w.shown(), w.app.tabs.pane().filter()), (at("", &["d.rs"]), "*.rs"));
    w.press(Modifiers::SHIFT, Key::ArrowUp);
    w.press(CTRL, Key::I);
    w.type_text("x");
    assert!(w.names().is_empty());

    // Escape, a level at a time: the path field, the filter, the selection.
    w.press(CTRL, Key::L);
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.location.is_none(), w.app.tabs.pane().filtering, w.app.tabs.pane().filter()), (true, true, "*.rsx"));
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.tabs.pane().filtering, w.app.tabs.pane().filter(), w.names().len(), w.shown()), (false, "", 5, at("", &["c.rs", "d.rs"])));
    w.press(NONE, Key::Escape);
    assert_eq!(w.shown(), at("", &[]));

    // The filter goes with the place.
    w.press(CTRL, Key::I);
    w.type_text("s");
    w.app.tabs.pane_mut().click(0, Default::default());
    w.run(Cmd::Open);
    assert_eq!((w.shown(), w.app.tabs.pane().filtering, w.app.tabs.pane().filter()), (at("sub", &[]), false, ""));
}

#[test]
fn the_menus() {
    const NONE: Modifiers = Modifiers::NONE;
    let labels = |items: &[menu::MenuItem]| -> Vec<String> {
        let label = |item: &menu::MenuItem| match item {
            menu::MenuItem::Cmd { label, enabled, on, one, .. } => format!("{label}{}{}", if *enabled { "" } else { " (off)" }, on.map_or("", |on| [[" ·", " ✓"], [" ○", " ●"]][usize::from(*one)][usize::from(on)])),
            menu::MenuItem::App { name, .. } => name.clone(),
            menu::MenuItem::Separator => "-".into(),
            menu::MenuItem::Sub(label, items) => format!("{label} ▸ {}", items.len()),
        };
        items.iter().map(label).collect()
    };
    let mut w = Window::new("menus", &[]);
    assert_eq!(labels(&menu::context(&w.app, false)), ["New folder", "New file", "-", "Paste (off)", "-", "Select all", "Select matching…", "-", "Sort by ▸ 4", "Group by ▸ 4", "-", "Open terminal here", "-", "Properties"]);
    w.app.tabs.pane_mut().click(0, Default::default());
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open with ▸ 3", "Open in new tab", "Open in new window", "Add to bookmarks", "Quick Look", "-", "Cut", "Copy", "Paste into folder (off)", "Copy path", "-", "Copy to…", "Move to…", "-", "Rename", "Duplicate", "Make link", "Compress…", "New folder with selection", "-", "Move to Trash", "Delete…", "-", "Properties"]);
    w.app.tabs.pane_mut().click(1, Default::default()); // a file
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open with ▸ 3", "Quick Look", "-", "Cut", "Copy", "Copy path", "-", "Copy to…", "Move to…", "E-mail…", "-", "Rename", "Duplicate", "Make link", "Compress…", "New folder with selection", "-", "Move to Trash", "Delete…", "-", "Properties"]);
    w.run(Cmd::Split);
    assert_eq!(labels(&menu::context(&w.app, true)), ["Open", "Open with ▸ 3", "Quick Look", "-", "Cut", "Copy", "Copy path", "-", "Copy to…", "Move to…", "Copy to the other pane", "Move to the other pane", "E-mail…", "-", "Rename", "Duplicate", "Make link", "Compress…", "New folder with selection", "-", "Move to Trash", "Delete…", "-", "Properties"]);
    // What is only for a folder is there for one, and for nothing else.
    w.app.tabs.pane_mut().click(0, Default::default());
    assert_eq!(labels(&menu::context(&w.app, true))[..7], ["Open", "Open with ▸ 3", "Open in new tab", "Open in new window", "Open in the other pane", "Add to bookmarks", "Quick Look"]);
    w.app.tabs.pane_mut().click(1, Default::default());
    // Several are renamed in a sheet, and nothing is made where there is no folder.
    w.app.tabs.pane_mut().click(0, crate::pane::Mods { ctrl: true, shift: false });
    assert!(labels(&menu::context(&w.app, true)).contains(&"Rename…".to_string()));
    w.run(Cmd::Go(Place::Recent));
    assert_eq!(labels(&menu::context(&w.app, false)), ["Select all", "Select matching…", "-", "Sort by ▸ 5", "Group by ▸ 4"]);
    w.run(Cmd::Back);
    w.app.tabs.pane_mut().click(1, Default::default());
    w.run(Cmd::Split);
    w.run(Cmd::ToggleHidden);
    w.run(Cmd::SortBy(crate::order::SortKey::Size));
    assert_eq!(labels(&menu::main(&w.app)), ["New tab", "New window", "-", "New folder", "New file", "Paste (off)", "-", "Undo (off)", "Redo (off)", "-", "Select ▸ 3", "-", "Sort by ▸ 4", "Group by ▸ 4", "Show hidden files ✓", "Filter…", "Reload", "-", "Show ▸ 3", "-", "Add to bookmarks", "Open terminal here", "Properties", "-", "Settings…"]);
    let menu = menu::main(&w.app);
    let sub = |name: &str| menu.iter().find_map(|item| if let menu::MenuItem::Sub(label, items) = item { (label == name).then(|| labels(items)) } else { None }).unwrap_or_default();
    assert_eq!(sub("Sort by"), ["Name ○", "Size ↑ ●", "Modified ○", "Kind ○"], "the key it goes by says which way");
    assert_eq!(sub("Group by"), ["None ●", "Kind ○", "Modified ○", "Size ○"]);
    assert_eq!(sub("Select"), ["All", "Invert", "Matching…"]);
    assert_eq!(sub("Show"), ["Sidebar ✓", "Preview pane ·", "Split view ·"]);

    // An entry says the key that sends its command: what `cmd::for_key` has for it, and nothing where that has none.
    let keys = |items: &[menu::MenuItem]| -> Vec<String> {
        let key = |item: &menu::MenuItem| if let menu::MenuItem::Cmd { label, cmd, .. } = item { cmd::key_text(cmd).map(|key| format!("{label} {key}")) } else { None };
        items.iter().filter_map(key).collect()
    };
    assert_eq!(keys(&menu), ["New tab Ctrl+T", "New window Ctrl+N", "New folder Ctrl+Shift+N", "Paste Ctrl+V", "Undo Ctrl+Z", "Redo Ctrl+Y", "Show hidden files Ctrl+H", "Filter… Ctrl+I", "Reload F5", "Add to bookmarks Ctrl+D", "Open terminal here Shift+F4", "Properties Alt+Enter", "Settings… Ctrl+,"]);
    let subs: Vec<String> = menu.iter().filter_map(|item| if let menu::MenuItem::Sub(_, items) = item { Some(keys(items)) } else { None }).flatten().collect();
    assert_eq!(subs, ["All Ctrl+A", "Invert Ctrl+Shift+A", "Sidebar F9", "Preview pane Alt+P", "Split view F3"]);
    assert_eq!(keys(&menu::context(&w.app, true)), ["Open Enter", "Quick Look Space", "Cut Ctrl+X", "Copy Ctrl+C", "Copy path Ctrl+Shift+C", "Rename F2", "Duplicate Ctrl+Shift+D", "Move to Trash Delete", "Delete… Shift+Delete", "Properties Alt+Enter"]);
    assert_eq!(keys(&menu::context(&w.app, false)), ["New folder Ctrl+Shift+N", "Paste Ctrl+V", "Select all Ctrl+A", "Open terminal here Shift+F4", "Properties Alt+Enter"]);
    // Drawn, the menu has them all, a window high enough for it.
    w.size = vec2(900.0, 700.0);
    let more = w.find("More").unwrap().center();
    w.click_at(more, PointerButton::Primary, NONE);
    for entry in ["New tab", "New file", "Select", "Sort by", "Show hidden files", "Reload", "Show", "Settings…"] {
        assert!(w.labels.iter().any(|(label, _)| label == entry), "no {entry} in {:?}", w.labels);
    }
    w.press(NONE, Key::Escape);
    assert!(!w.menu_open());

    // From the keyboard it opens, takes the keys while it is open, and Escape closes it and nothing else.
    w.draw(Vec::new(), NONE);
    w.press(Modifiers::SHIFT, Key::F10);
    assert!(w.menu_open());
    w.press(NONE, Key::Backspace); // Back, were it not open
    w.press(NONE, Key::Escape);
    assert_eq!((w.menu_open(), w.shown()), (false, at("", &["a.txt"])));
    w.press(NONE, Key::Menu);
    assert!(w.menu_open());
}

#[test]
fn a_change_in_the_folder_shown_is_listed_by_itself() {
    let mut w = Window::new("watched", &["sub"]);
    w.app.tabs.pane_mut().click(1, Default::default());
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    std::thread::sleep(Duration::from_millis(200)); // the watch is asked for, and in place a moment later
    fs::write(w.home.join("sub/a new one"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    assert_eq!((w.names(), w.shown()), (vec!["deep".into(), "a new one".into(), "f.txt".into()], at("sub", &["f.txt"])));
    fs::remove_file(w.home.join("sub/a new one")).unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 2);
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    // Another folder is no longer watched once it is left.
    w.run(Cmd::Up);
    std::thread::sleep(Duration::from_millis(200));
    fs::write(w.home.join("sub/unseen"), "").unwrap();
    fs::write(w.home.join("seen"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    assert_eq!(w.shown(), at("", &["sub"]));
}

#[test]
fn a_folder_made_again_is_watched_again() {
    let mut w = Window::new("again", &["sub/deep"]);
    std::thread::sleep(Duration::from_millis(200));
    let deep = w.home.join("sub/deep");
    // The same while something holds the old folder open, a shell in it say: nothing tells of
    // its end then, and reading it again finds the new one.
    let held = fs::File::open(&deep).unwrap();
    fs::remove_dir_all(&deep).unwrap();
    fs::create_dir(&deep).unwrap();
    w.app.run(Cmd::Reload);
    w.wait(|app| app.tabs.pane().entries().is_empty());
    // Until nothing more is told of the old folder's files: the next listing is the new one's doing.
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(400));
        w.app.receive();
    }
    fs::write(deep.join("in the new one"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 1);
    drop(held);
    // Deleted and made again before the window looks: as `rm -rf build && mkdir build` does.
    fs::remove_dir_all(&deep).unwrap();
    fs::create_dir(&deep).unwrap();
    w.wait(|app| app.tabs.pane().entries().is_empty());
    assert_eq!((w.shown(), w.app.tabs.pane().error(), w.app.said.is_none()), (at("sub/deep", &[]), None, true));
    std::thread::sleep(Duration::from_millis(200));
    fs::write(deep.join("new"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 1);
    // Made only after the window saw it missing: Reload shows it, and watches it.
    w.run(Cmd::Up);
    w.run(Cmd::Back);
    fs::remove_dir_all(&deep).unwrap();
    w.wait(|app| app.said.is_some());
    w.settle();
    w.run(Cmd::Back);
    assert!(w.app.tabs.pane().error().is_some());
    fs::create_dir(&deep).unwrap();
    w.app.run(Cmd::Reload);
    w.wait(|app| app.tabs.pane().error().is_none());
    std::thread::sleep(Duration::from_millis(200));
    fs::write(deep.join("newer"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 1);
}

#[test]
fn a_folder_that_goes_away_or_may_no_longer_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = Window::new("gone", &[]);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
    std::thread::sleep(Duration::from_millis(200));
    // Its permissions are taken: the error is in the view, and it is still the place shown.
    let deep = w.home.join("sub/deep");
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o000)).unwrap();
    w.wait(|app| app.tabs.pane().error().is_some());
    assert_eq!((w.shown(), w.app.said.is_none()), (at("sub/deep", &[]), true));
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();
    w.wait(|app| app.tabs.pane().error().is_none());
    // It is deleted with the folder it is in: the nearest one left is shown, and the status row says why.
    fs::remove_dir_all(w.home.join("sub")).unwrap();
    w.wait(|app| app.said.is_some());
    w.settle();
    assert_eq!((w.shown(), w.app.said.as_ref().map(|(what, _)| what.as_str())), (at("", &[]), Some("“deep” is gone")));
    assert_eq!(w.names(), ["a.txt"]);
    // Back to it is a wrong path like any other, and stays one when it is read again.
    w.run(Cmd::Back);
    assert_eq!((w.shown(), w.app.tabs.pane().error().is_some()), (at("sub/deep", &[]), true));
    w.run(Cmd::Reload);
    assert_eq!((w.shown(), w.app.tabs.pane().error().is_some(), w.app.said.is_none()), (at("sub/deep", &[]), true, true));
}

const NONE: Modifiers = Modifiers::NONE;
// As winit sends Ctrl on Linux.
const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..CTRL };

#[test]
fn tabs_by_the_keys_and_the_mouse() {
    let mut w = Window::new("tabs", &[]);
    w.draw(Vec::new(), NONE);
    assert_eq!(w.find("New tab (Ctrl+T)"), None, "one tab has no row");
    w.press(CTRL, Key::T);
    w.press(NONE, Key::ArrowDown); // `sub`, in the new one
    w.press(CTRL, Key::Enter);
    assert_eq!((w.tabs(), w.names()), ("Home Home [sub]".into(), vec!["deep".into(), "f.txt".into()]));
    w.press(CTRL, Key::Tab);
    assert_eq!((w.tabs(), w.shown()), ("[Home] Home sub".into(), at("", &[])));
    w.press(CTRL_SHIFT, Key::Tab);
    w.press(CTRL_SHIFT, Key::Tab);
    assert_eq!((w.tabs(), w.shown()), ("Home [Home] sub".into(), at("", &["sub"])), "each keeps its own");
    w.press(Modifiers::ALT, Key::Num3);
    w.press(Modifiers::ALT, Key::Num9); // there is none
    assert_eq!(w.tabs(), "Home Home [sub]");
    w.press(CTRL, Key::W);
    w.press(CTRL_SHIFT, Key::T);
    assert_eq!(w.tabs(), "Home Home [sub]");
    // In the path field Ctrl+W deletes a word, and closes nothing; Ctrl+T is a tab there too.
    w.press(CTRL, Key::L);
    w.press(CTRL, Key::W);
    assert_eq!((w.tabs(), w.app.location.is_some()), ("Home Home [sub]".into(), true));
    w.press(CTRL, Key::T);
    assert_eq!((w.tabs(), w.app.location.is_none()), ("Home Home sub [sub]".into(), true), "the path typed was the other tab's");
    w.press(CTRL, Key::W);

    // The mouse: a click shows one, + opens, × and the middle button close, a drag reorders.
    w.click("New tab (Ctrl+T)", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "Home Home sub [sub]");
    w.click("Home", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "[Home] Home sub sub");
    w.click("Close sub", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "[Home] Home sub");
    w.click("Home", PointerButton::Middle, NONE);
    assert_eq!(w.tabs(), "[Home] sub");
    let (from, to) = (w.find("sub").unwrap().center(), w.find("Home").unwrap().center());
    w.button(from, PointerButton::Primary, true, NONE);
    w.draw(vec![Event::PointerMoved(from + (to - from) / 2.0)], NONE);
    w.draw(vec![Event::PointerMoved(to)], NONE);
    w.button(to, PointerButton::Primary, false, NONE);
    assert_eq!(w.tabs(), "sub [Home]");

    // A folder with the middle button, and the last tab closes the window.
    let row = w.labels.iter().find(|(name, _)| name.starts_with("sub, ")).unwrap().1.center();
    w.click_at(row, PointerButton::Middle, NONE);
    assert_eq!(w.tabs(), "sub Home [sub]");
    for left in ["sub [Home]", "[sub]"] {
        w.press(CTRL, Key::W);
        assert_eq!(w.tabs(), left);
    }
    w.draw(vec![Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }], CTRL);
    assert_eq!((w.tabs().as_str(), &w.asked[..]), ("[sub]", &[ViewportCommand::Close][..]));
}

#[test]
fn two_panes_and_the_focus() {
    let mut w = Window::new("split", &["sub"]);
    w.press(NONE, Key::F3);
    assert_eq!(w.tabs(), "[sub+sub]");
    w.press(NONE, Key::F3);
    assert_eq!(w.tabs(), "[sub]");
    w.press(NONE, Key::F3);
    // The keys, and what they do, are the focused pane's alone.
    w.press(NONE, Key::F6);
    w.press(NONE, Key::Backspace); // nowhere: its history is its own
    w.press(Modifiers::ALT, Key::ArrowUp);
    assert_eq!((w.tabs(), w.shown()), ("[Home+sub]".into(), at("", &["sub"])));
    assert!(w.app.tabs.other().unwrap().selected().is_empty());
    w.type_text("a");
    assert_eq!((w.shown(), w.app.tabs.other().unwrap().selected()), (at("", &["a.txt"]), vec![]));
    // The filter of each is its own, and stays where the focus leaves.
    w.press(CTRL, Key::I);
    w.type_text("a");
    assert_eq!(w.names(), ["a.txt"]);
    w.press(NONE, Key::F6);
    assert_eq!((w.names().len(), w.app.tabs.other().unwrap().filter()), (2, "a"));
    w.type_text("f");
    assert_eq!((w.shown(), w.app.tabs.other().unwrap().filter()), (at("sub", &["f.txt"]), "a"), "the keyboard went with the focus");
    // Escape there is that pane's.
    w.press(NONE, Key::Escape);
    assert_eq!((w.shown(), w.app.tabs.other().unwrap().filter()), (at("sub", &[]), "a"));

    // A press in a pane gives it the focus first, whatever the press is for.
    let right = w.app.panes[1].center() + vec2(0.0, 150.0);
    w.click_at(right, PointerButton::Primary, NONE);
    assert_eq!((w.tabs(), w.shown()), ("[Home+sub]".into(), at("", &[])));
    let left = w.app.panes[0].center() + vec2(0.0, 150.0);
    w.click_at(left, PointerButton::Secondary, NONE);
    assert!(w.menu_open());
    assert_eq!(w.tabs(), "[sub+Home]");
    w.press(NONE, Key::Escape);
    // The side button is Back in the pane it is pressed over.
    w.click_at(right, PointerButton::Extra1, NONE);
    assert_eq!(w.tabs(), "[sub+sub]");
    assert_eq!(w.app.tabs.shown().focused, 1);

    // Into the other pane, which does not take the focus.
    w.type_text("d");
    w.run(Cmd::OpenInOther);
    assert_eq!((w.tabs(), w.app.tabs.shown().focused), ("[sub+deep]".into(), 1));
    // Splitting again leaves the one with the focus.
    w.press(NONE, Key::F3);
    assert_eq!(w.tabs(), "[sub]");
}

#[test]
fn every_pane_shown_hears_of_a_change() {
    let mut w = Window::new("panes", &["sub"]);
    let count = |app: &App, i: usize| app.tabs.shown().panes[i].entries().len();
    w.run(Cmd::Split);
    std::thread::sleep(Duration::from_millis(200));
    // Both on one folder.
    fs::write(w.home.join("sub/new"), "").unwrap();
    w.wait(|app| count(app, 0) == 3 && count(app, 1) == 3);
    // Each on its own, the one without the focus too.
    w.run(Cmd::Home);
    std::thread::sleep(Duration::from_millis(400));
    fs::write(w.home.join("sub/newer"), "").unwrap();
    fs::write(w.home.join("new"), "").unwrap();
    w.wait(|app| count(app, 0) == 3 && count(app, 1) == 4);
    // Of a tab that is not shown nothing is heard: it is read again when it is.
    w.run(Cmd::NewTab);
    std::thread::sleep(Duration::from_millis(200));
    fs::remove_file(w.home.join("sub/newer")).unwrap();
    w.app.run(Cmd::PreviousTab);
    w.wait(|app| count(app, 1) == 3);

    // A folder goes away under both panes: both go to what is left.
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    std::thread::sleep(Duration::from_millis(400));
    fs::remove_dir_all(w.home.join("sub")).unwrap();
    w.wait(|app| app.said.is_some());
    w.settle();
    assert_eq!(w.tabs(), "[Home+Home] Home");
}

#[test]
fn folders_are_counted_in_both_panes() {
    let mut w = Window::new("counts", &[]);
    w.run(Cmd::Split);
    w.run(Cmd::Go(Place::Folder(w.home.join("sub"))));
    w.draw(Vec::new(), NONE);
    let (sub, deep) = (w.home.join("sub"), w.home.join("sub/deep"));
    w.wait(|app| app.tabs.pane().items(&deep) == Some(3) && app.tabs.other().unwrap().items(&sub) == Some(3));
}

#[test]
fn a_launch_with_several_paths_and_what_is_remembered() {
    let mut w = Window::new("several", &["sub", "a.txt", "sub", "nope"]);
    assert_eq!(w.tabs(), "[sub] Home sub nope");
    w.wait(|app| (0..4).all(|i| !app.tabs.tab(i).pane().starting));
    w.press(CTRL, Key::Tab);
    assert_eq!(w.shown(), at("", &["a.txt"]));
    w.press(Modifiers::ALT, Key::Num4);
    assert!(w.app.tabs.pane().error().is_some());
    w.run(Cmd::CloseTab);
    w.run(Cmd::Go(Place::Trash)); // no folder, so it is not kept
    w.run(Cmd::ToggleSidebar);
    w.draw(Vec::new(), NONE);

    // Closed, and opened again: Home, unless the settings say otherwise. A path given comes first.
    let dir = w.home.parent().unwrap().to_owned();
    let again = |w: Window, settings: &str, args: &[&str]| {
        let Window { app, _dir, .. } = w;
        drop(app); // writes the state
        std::mem::forget(_dir);
        fs::create_dir_all(dir.join("config/file-explorer")).unwrap();
        fs::write(dir.join("config/file-explorer/settings"), settings).unwrap();
        Window::open(dir.clone(), args)
    };
    let saved = "restore_session = true\nshow_hidden = true\nzoom = 3\nview = icons\nfolders_first = false";
    let mut w = again(w, saved, &[]);
    assert_eq!((w.tabs(), w.app.state.sidebar), ("[sub] Home".into(), false));
    let pane = |w: &Window| (w.app.tabs.pane().hidden(), w.app.tabs.pane().zoom, w.app.tabs.pane().view, w.names());
    let want = || (true, 3, pane::View::Icons, vec![".dot".into(), "deep".into(), "f.txt".into()]);
    assert_eq!(pane(&w), want());
    w.run(Cmd::NewTab);
    assert_eq!(pane(&w), want());
    w.draw(Vec::new(), NONE);
    // Another window begins at Home, not with all of this one's tabs.
    let w = again(w, saved, &["--new-window"]);
    assert_eq!(w.tabs(), "[Home]");
    let w = again(w, saved, &["sub/deep"]);
    assert_eq!(w.tabs(), "[deep]");
    let w = again(w, "", &[]);
    assert_eq!(w.tabs(), "[Home]");
}

#[test]
fn the_sidebar() {
    let mut w = Window::new("sidebar", &["sub"]);
    for name in ["one", "two", "three"] {
        fs::create_dir(w.home.join(name)).unwrap();
    }
    assert!(w.find("Recent").is_some());
    // Ctrl+D: the selected folder, else the one shown.
    w.press(CTRL, Key::D);
    w.type_text("d");
    w.press(CTRL, Key::D);
    let marks = |w: &mut Window, n: usize| w.wait(|app| app.sidebar.listed.bookmarks.len() == n);
    marks(&mut w, 2);
    for name in ["one", "two", "three"] {
        w.app.run(Cmd::EditBookmarks(Edit::Add(w.home.join(name))));
    }
    marks(&mut w, 5);
    assert_eq!(w.bookmarks(), "~/sub\n~/sub/deep\n~/one\n~/two\n~/three\n");

    // A click goes there; the middle button and Ctrl open a tab.
    w.click("one", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "[one]");
    w.click("two", PointerButton::Middle, NONE);
    w.click("three", PointerButton::Primary, CTRL);
    assert_eq!(w.tabs(), "one two [three]");
    w.click("Trash", PointerButton::Primary, NONE);
    assert_eq!(w.tabs(), "one two [Trash]");
    w.run(Cmd::CloseTab);
    w.run(Cmd::CloseTab);

    // Renamed in place: the keys are the field's, Escape gives it up, Enter renames.
    for (typed, done, name) in [("no", Key::Escape, "deep"), ("Down there", Key::Enter, "Down there"), ("", Key::Enter, "deep")] {
        let at = w.app.sidebar.listed.bookmarks[1].name.clone();
        w.click(&at, PointerButton::Secondary, NONE);
        w.click("Rename", PointerButton::Primary, NONE);
        assert!(w.app.sidebar.renaming.is_some());
        w.press(NONE, Key::Backspace); // all of it is selected
        w.type_text(typed);
        w.press(NONE, done);
        assert!(w.app.sidebar.renaming.is_none());
        w.wait(|app| app.sidebar.listed.bookmarks[1].name == name);
        assert_eq!(w.tabs(), "[one]");
    }

    // Dragged under the last: a line shows where it goes, and letting go moves it.
    let (from, to) = (w.find("sub").unwrap().center(), w.find("three").unwrap().center() + vec2(0.0, 4.0));
    w.button(from, PointerButton::Primary, true, NONE);
    w.draw(vec![Event::PointerMoved(from + (to - from) / 2.0)], NONE);
    w.draw(vec![Event::PointerMoved(to)], NONE);
    w.button(to, PointerButton::Primary, false, NONE);
    w.wait(|app| app.sidebar.listed.bookmarks[4].name == "sub");
    assert_eq!((w.bookmarks().as_str(), w.tabs().as_str()), ("~/sub/deep\n~/one\n~/two\n~/three\n~/sub\n", "[one]"));
    w.click("two", PointerButton::Secondary, NONE);
    w.click("Remove", PointerButton::Primary, NONE);
    marks(&mut w, 4);
    // Bookmarks that can't be written stay, and the status row says why.
    fs::write(w.home.parent().unwrap().join("config/gtk-3.0/bookmarks"), b"\xff").unwrap();
    w.app.run(Cmd::Bookmark);
    w.wait(|app| app.said.as_ref().is_some_and(|(said, _)| said.contains("can't be read")));

    // Its edge is dragged, within limits; F9 hides it, and so does a narrow window.
    let edge = pos2(w.app.state.sidebar_width, 300.0);
    w.button(edge, PointerButton::Primary, true, NONE);
    w.draw(vec![Event::PointerMoved(edge + vec2(40.0, 0.0))], NONE);
    w.draw(vec![Event::PointerMoved(edge + vec2(60.0, 0.0))], NONE);
    assert_eq!(w.app.state.sidebar_width, edge.x + 60.0);
    w.draw(vec![Event::PointerMoved(edge + vec2(600.0, 0.0))], NONE);
    w.button(edge + vec2(600.0, 0.0), PointerButton::Primary, false, NONE);
    assert_eq!(w.app.state.sidebar_width, 400.0);
    w.press(NONE, Key::F9);
    assert_eq!(w.find("Recent"), None);
    w.press(NONE, Key::F9);
    assert!(w.find("Recent").is_some());
    w.size.x = 619.0;
    assert_eq!(w.find("Recent"), None);
    w.size.x = 620.0;
    assert!(w.find("Recent").is_some());
}

#[test]
fn a_crumb_s_arrow_lists_its_folders() {
    let mut w = Window::new("crumbs", &["sub/deep"]);
    for name in ["other", ".hidden one"] {
        fs::create_dir(w.home.join(name)).unwrap();
    }
    w.click("Folders in Home", PointerButton::Primary, NONE);
    w.wait(|app| app.inside.as_ref().is_some_and(|inside| inside.folders.is_some()));
    assert!(w.menu_open());
    assert_eq!(w.find(".hidden one"), None);
    w.click("other", PointerButton::Primary, NONE);
    assert_eq!((w.shown(), w.menu_open()), (at("other", &[]), false));
}

#[test]
fn the_pane_s_focus_follows_the_keyboard() {
    let mut w = Window::new("follow", &["sub"]);
    w.press(CTRL, Key::I);
    w.press(NONE, Key::F3);
    w.press(NONE, Key::F6);
    w.press(CTRL, Key::I);
    w.press(NONE, Key::F6);
    let field = |w: &Window, i: usize| filter_id(w.app.tabs.shown().panes[i].id());
    let focused = |w: &Window| w.app.ctx.memory(|m| m.focused());
    let filters = |w: &Window| w.app.tabs.shown().panes.iter().map(|pane| (pane.filter().to_owned(), pane.filtering)).collect::<Vec<_>>();
    assert_eq!((w.app.tabs.shown().focused, focused(&w)), (0, None));

    // Tab from field to field: the pane it is in has the focus, and Escape is that pane's.
    let tab_to = |w: &mut Window, mods: Modifiers, id: egui::Id| {
        for _ in 0..30 {
            w.press(mods, Key::Tab);
            if focused(w) == Some(id) {
                return;
            }
        }
        panic!("Tab does not reach it");
    };
    let (left, right) = (field(&w, 0), field(&w, 1));
    tab_to(&mut w, NONE, right);
    assert_eq!(w.app.tabs.shown().focused, 1);
    w.type_text("deep");
    assert_eq!((filters(&w), w.names()), (vec![("".into(), true), ("deep".into(), true)], vec!["deep".to_string()]));
    w.press(NONE, Key::Escape);
    assert_eq!(filters(&w), [("".into(), true), ("".into(), false)]);
    // And back.
    tab_to(&mut w, Modifiers::SHIFT, left);
    assert_eq!(w.app.tabs.shown().focused, 0);

    // A header of the left pane: F6 takes the keyboard from it, so Enter is not its any more.
    w.press(NONE, Key::Tab);
    assert!(focused(&w).is_some_and(|id| id != left));
    assert_eq!(w.app.tabs.shown().focused, 0);
    w.press(NONE, Key::F6);
    assert_eq!((w.app.tabs.shown().focused, focused(&w)), (1, None));
    w.press(NONE, Key::Enter);
    assert_eq!(w.app.tabs.shown().focused, 1);
    assert!(w.app.tabs.shown().panes.iter().all(|pane| !pane.sort().descending));

    // In a window so narrow that the left pane has only the name's header, Tab goes on into the right one.
    w.size.x = 520.0;
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::F6);
    tab_to(&mut w, NONE, left);
    for pane in [0, 1] {
        w.press(NONE, Key::Tab);
        assert_eq!(w.app.tabs.shown().focused, pane, "{:?}", focused(&w));
    }
}

#[test]
fn a_bookmark_s_name_left_as_it_was_is_not_written() {
    let mut w = Window::new("unchanged", &["sub"]);
    w.press(CTRL, Key::D);
    w.wait(|app| app.sidebar.listed.bookmarks.len() == 1);
    for elsewhere in [false, true] {
        w.run(Cmd::RenameBookmark(w.home.join("sub")));
        w.draw(Vec::new(), NONE);
        if elsewhere {
            w.click_at(w.app.panes[0].center(), PointerButton::Primary, NONE);
        } else {
            w.press(NONE, Key::Enter);
        }
        assert!(w.app.sidebar.renaming.is_none());
        // Its answer comes after that of an edit, had there been one.
        w.app.sidebar.listed.bookmarks.clear();
        w.app.ask(Req::Sidebar);
        w.wait(|app| !app.sidebar.listed.bookmarks.is_empty());
        assert_eq!(w.bookmarks(), "~/sub\n");
    }
}

/// The headers of the list, from the left; of two panes, both panes'.
fn headers(w: &mut Window) -> Vec<String> {
    w.draw(Vec::new(), NONE);
    let titles = ["Name", "Size", "Modified", "Kind", "Created", "Permissions", "Owner"];
    w.labels.iter().map(|(name, _)| name.clone()).filter(|name| titles.contains(&name.as_str())).collect()
}

#[test]
fn the_columns_are_chosen_and_dragged_and_remembered() {
    let mut w = Window::new("columns", &["sub"]);
    assert_eq!(headers(&mut w), ["Name", "Size", "Modified", "Kind"]);
    assert!(w.app.state.columns.is_empty(), "nothing was chosen yet");
    w.click("Size", PointerButton::Secondary, NONE);
    assert!(w.menu_open());
    w.click("Owner", PointerButton::Primary, NONE);
    // The menu stays for the next one, which is ticked in it too; Escape closes it.
    let in_menu = |w: &mut Window, title: &str| w.labels_named(title).into_iter().map(|rect| rect.center()).max_by_key(|at| at.y as i32).unwrap();
    assert!(w.menu_open() && w.labels_named("Owner").len() == 2, "{:?}", w.labels);
    let created = in_menu(&mut w, "Created");
    w.click_at(created, PointerButton::Primary, NONE);
    w.click_at(created, PointerButton::Primary, NONE);
    w.press(NONE, Key::Escape);
    assert_eq!((headers(&mut w), w.menu_open()), (vec!["Name".into(), "Size".into(), "Modified".into(), "Kind".into(), "Owner".into()], false));
    // Beside the headers too.
    let kind = w.find("Kind").unwrap();
    w.click_at(pos2(890.0, kind.center().y), PointerButton::Secondary, NONE);
    let item = in_menu(&mut w, "Kind");
    w.click_at(item, PointerButton::Primary, NONE);
    w.press(NONE, Key::Escape);
    assert_eq!(headers(&mut w), ["Name", "Size", "Modified", "Owner"]);
    // No click on a divider or with the other button sorts.
    assert_eq!(w.app.tabs.pane().sort().key, crate::order::SortKey::Name);

    // The divider between Name and Size goes with the pointer.
    let size = w.find("Size").unwrap();
    let from = pos2(size.left() - 6.0, size.center().y);
    w.button(from, PointerButton::Primary, true, NONE);
    for by in [-20.0, -30.0] {
        w.draw(vec![Event::PointerMoved(from + vec2(by, 0.0))], NONE);
    }
    w.button(from + vec2(-30.0, 0.0), PointerButton::Primary, false, NONE);
    assert_eq!(w.find("Size").unwrap().left(), size.left() - 30.0);
    let saved = w.app.state.columns.clone();
    assert_eq!(saved.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Name", "Size", "Modified", "Owner"]);
    let Window { app, _dir, .. } = w;
    drop(app); // writes the state
    let dir = _dir.0.clone();
    std::mem::forget(_dir);
    let mut w = Window::open(dir, &["sub"]);
    assert_eq!((headers(&mut w), &w.app.state.columns), (vec!["Name".into(), "Size".into(), "Modified".into(), "Owner".into()], &saved));
}

#[test]
fn columns_without_room_are_dropped_not_cut() {
    let mut w = Window::new("narrow", &["sub"]);
    w.press(NONE, Key::F9);
    w.press(NONE, Key::F3);
    for (width, each) in [(1200.0, &["Name", "Size", "Modified", "Kind"][..]), (900.0, &["Name", "Size", "Modified"]), (690.0, &["Name", "Size"]), (520.0, &["Name"]), (1200.0, &["Name", "Size", "Modified", "Kind"])] {
        w.size.x = width;
        assert_eq!(headers(&mut w), [each, each].concat(), "{width}");
        let panes = w.app.panes.clone();
        let cut = w.labels.iter().filter(|(name, _)| each.contains(&name.as_str())).find(|(_, rect)| !panes.iter().any(|pane| pane.contains_rect(*rect)));
        assert_eq!(cut, None, "{width}");
    }
}

#[test]
fn kinds_are_described_and_then_sorted_by() {
    let Some(text) = mime::describe("text/plain") else { return }; // no database on this system
    let mut w = Window::new("kinds", &["sub"]);
    fs::write(w.home.join("sub/z.no-such-type"), "").unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3);
    w.run(Cmd::SortBy(crate::order::SortKey::Kind));
    let kind = |app: &App, name: &str| app.tabs.pane().entries().iter().find(|e| e.name == name).map(|e| app.tabs.pane().kind(e)).unwrap();
    w.wait(|app| kind(app, "f.txt") == text);
    assert_eq!(kind(&w.app, "z.no-such-type"), "NO-SUCH-TYPE file");
    let kinds: Vec<String> = w.app.tabs.pane().entries().iter().skip(1).map(|e| w.app.tabs.pane().kind(e).to_lowercase()).collect();
    assert!(kinds.is_sorted(), "{kinds:?}");
    w.find("Kind");
    assert!(w.labels.iter().any(|(label, _)| label.starts_with("f.txt, ") && label.ends_with(&text)), "{:?}", w.labels);
}

#[test]
fn the_icon_view() {
    let mut w = Window::new("grid", &["sub"]);
    for i in 0..60 {
        fs::write(w.home.join(format!("sub/file {i}")), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 62);
    w.press(NONE, Key::F9);
    w.press(CTRL, Key::Num1);
    assert_eq!((w.app.tabs.pane().view, w.find("Size")), (View::Icons, None));
    let row = |w: &mut Window, y: f32| w.labels.iter().filter(|(name, rect)| (name.starts_with("file ") || name == "deep" || name == "f.txt") && rect.top() == y).count();
    let top = w.find("deep").unwrap().top();
    let columns = row(&mut w, top);
    assert!((5..12).contains(&columns), "{columns}");
    assert!(w.labels.len() < 60, "only what is in view is laid out");

    // The items are the list's: a click, the arrows by a cell and by a row, a double click, the menu.
    w.click("f.txt", PointerButton::Primary, NONE);
    assert_eq!(w.shown(), at("sub", &["f.txt"]));
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.app.tabs.pane().selected(), [1 + columns]);
    w.press(NONE, Key::ArrowLeft);
    assert_eq!(w.app.tabs.pane().selected(), [columns]);
    w.press(NONE, Key::End);
    w.draw(Vec::new(), NONE); // egui scrolls in the frame after the next
    assert!(w.find("file 59").is_some() && w.labels.iter().all(|(name, _)| name != "deep"), "scrolled to the focus");
    // Scrolled halfway, what is at the top stays there at another size, from the first frame on.
    let notch = Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 9.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: NONE };
    w.draw(vec![Event::PointerMoved(w.app.panes[0].center()), notch], NONE);
    (0..20).for_each(|_| w.draw(Vec::new(), NONE));
    let top_line = |w: &Window| {
        let files: Vec<_> = w.labels.iter().filter(|(name, _)| name.starts_with("file ")).collect();
        files.iter().filter(|(_, rect)| rect.top() == files[0].1.top()).map(|(name, _)| name.clone()).collect::<Vec<_>>()
    };
    let first = top_line(&w)[0].clone();
    assert!(w.labels.iter().all(|(name, _)| name != "deep" && name != "file 59"), "{first}");
    for key in [Key::Plus, Key::Plus, Key::Minus, Key::Minus] {
        w.draw(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }], CTRL);
        assert!(top_line(&w).contains(&first), "{first}: {:?}", top_line(&w));
    }
    w.press(NONE, Key::End);
    w.draw(Vec::new(), NONE);
    // Another size, or the list, still has it in view.
    w.press(CTRL, Key::Plus);
    w.press(CTRL, Key::Num2);
    assert!(w.find("Size").is_some());
    assert!(w.labels.iter().any(|(name, _)| name.starts_with("file 59, ")));
    w.press(CTRL, Key::Num1);
    w.press(NONE, Key::Home);
    w.draw(Vec::new(), NONE);
    w.click("deep", PointerButton::Secondary, NONE);
    assert!(w.menu_open());
    w.press(NONE, Key::Escape);

    // Ctrl and the wheel, a step a notch, and little by little on a touchpad; within the sizes there are.
    let wheel = |w: &mut Window, unit, y: f32, modifiers| {
        let at = w.app.panes[0].center();
        let turn = Event::MouseWheel { unit, delta: vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers };
        w.draw(vec![Event::PointerMoved(at), turn], modifiers);
        w.app.tabs.pane().zoom
    };
    use egui::MouseWheelUnit::{Line, Point};
    w.press(CTRL, Key::Num0);
    assert_eq!([wheel(&mut w, Line, 1.0, CTRL), wheel(&mut w, Line, 1.0, NONE), wheel(&mut w, Line, -1.0, CTRL)], [2, 2, 1]);
    assert_eq!([wheel(&mut w, Point, 40.0, CTRL), wheel(&mut w, Point, 40.0, CTRL)], [1, 2]);
    assert_eq!([wheel(&mut w, Line, 9.0, CTRL), wheel(&mut w, Line, -9.0, CTRL)], [4, 0]);
    // The toolbar's buttons.
    w.click("List (Ctrl+2)", PointerButton::Primary, NONE);
    assert_eq!(w.app.tabs.pane().view, View::List);
    w.click("Icons (Ctrl+1)", PointerButton::Primary, NONE);
    assert_eq!(w.app.tabs.pane().view, View::Icons);
}

#[test]
fn a_held_divider_brings_no_column_back() {
    let mut w = Window::new("held", &["sub"]);
    w.press(NONE, Key::F9);
    w.size.x = 554.0; // 538 for a row, beside the handle's room, 22 short of Kind
    assert_eq!(headers(&mut w), ["Name", "Size", "Modified"]);
    for (title, back) in [("Size", false), ("Modified", true)] {
        w.app.state.columns.clear();
        let edge = |w: &mut Window| w.find(title).unwrap().left() - 6.0;
        let (from, y) = (edge(&mut w), w.find(title).unwrap().center().y);
        w.button(pos2(from, y), PointerButton::Primary, true, NONE);
        for by in 1..=50 {
            w.draw(vec![Event::PointerMoved(pos2(from + by as f32, y))], NONE);
        }
        assert_eq!(headers(&mut w), ["Name", "Size", "Modified"], "{title}");
        let moved = edge(&mut w) - from;
        assert!(if back { moved == 50.0 } else { (15.0..=22.0).contains(&moved) }, "{title}: {moved}");
        w.button(pos2(from + 50.0, y), PointerButton::Primary, false, NONE);
        // Let go, what has room is shown again.
        assert_eq!(headers(&mut w).contains(&"Kind".to_string()), back, "{title}");
    }
}

#[test]
fn a_filter_taken_away_has_the_kinds_described() {
    let mut w = Window::new("filtered-kinds", &["sub"]);
    for name in ["a.png", "b.rs"] {
        fs::write(w.home.join("sub").join(name), "").unwrap();
    }
    w.wait(|app| app.tabs.pane().entries().len() == 4);
    w.press(CTRL, Key::I);
    w.type_text("f.txt");
    w.run(Cmd::SortBy(crate::order::SortKey::Kind));
    let png = mime::of(&Entry::bare("/x.png".into(), Kind::File));
    w.app.described.remove(&png); // it was in view before the filter
    w.app.run(Cmd::Escape); // and nothing is drawn since
    assert!(w.app.described.contains(&png));
    w.press(CTRL, Key::I);
    w.type_text("b.rs");
    w.app.described.remove(&png);
    let id = filter_id(w.app.tabs.pane().id());
    w.app.ctx.memory_mut(|m| m.request_focus(id));
    // Taken out letter by letter in the field; the list has no Kind column to ask by itself.
    list::toggle(&mut w.app.state.columns, "Kind");
    for _ in 0..4 {
        w.press(NONE, Key::Backspace);
    }
    assert_eq!((w.names().len(), w.app.described.contains(&png)), (4, true));
}

#[test]
fn the_preview_follows_the_selection() {
    const NONE: Modifiers = Modifiers::NONE;
    let mut w = Window::new("preview", &[]);
    w.size = vec2(1000.0, 600.0);
    fs::write(w.home.join("a.txt"), "how it begins").unwrap();
    crate::thumbs::write(&w.home.join("p.png"), &egui::ColorImage::filled([300, 200], egui::Color32::RED), &crate::thumbs::Meta { uri: String::new(), mtime: 0, size: None }).unwrap();
    std::os::unix::fs::symlink("a.txt", w.home.join("z")).unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 4 && app.tabs.pane().entries()[1].size == 13);
    // The lines once the worker has answered; `with` is in the last of them to come.
    let lines = |w: &mut Window, with: &str| {
        for _ in 0..1000 {
            w.draw(Vec::new(), NONE);
            let pane = w.app.tabs.pane();
            let (name, lines) = w.app.preview.lines(pane, &pane.selected(), "Home");
            let lines: Vec<String> = lines.into_iter().filter(|line| !line.starts_with("Modified") && !line.starts_with("Created")).collect();
            if lines.iter().any(|line| line.contains(with)) {
                return format!("{name}: {}", lines.join(", "));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no {with}");
    };
    let view = |w: &mut Window| {
        w.draw(Vec::new(), NONE);
        w.app.panes[0].width()
    };
    let wide = view(&mut w);
    w.press(NONE, Key::F11);
    assert_eq!(view(&mut w), wide - preview::width(1000.0));
    assert!(lines(&mut w, "free").starts_with("Home: 4 items, "));
    let select = |w: &mut Window, i: usize| w.app.tabs.pane_mut().click(i, Default::default());
    select(&mut w, 0);
    assert_eq!(lines(&mut w, "items"), "sub: Folder · 3 items");
    select(&mut w, 1);
    assert!(lines(&mut w, "13 B").starts_with("a.txt: "));
    select(&mut w, 2);
    assert!(lines(&mut w, "pixels").ends_with(", 300 × 200 pixels"));
    select(&mut w, 3);
    assert!(lines(&mut w, "Points").ends_with("Points to a.txt"));
    w.press(Modifiers::CTRL, Key::A);
    assert!(w.app.preview.follow(w.app.tabs.pane(), &w.app.tabs.pane().selected()).is_none());
    // The folder has no size, the link its own.
    assert!(lines(&mut w, "B").starts_with("4 items: "));
    // Remembered, but not drawn where there is no room.
    w.size.x = 899.0;
    let narrow = view(&mut w);
    assert!(w.app.state.preview);
    w.press(Modifiers::ALT, Key::P);
    assert_eq!((view(&mut w), w.app.state.preview), (narrow, false));
    // The thumbnails went to the cache of its own.
    assert!(w.home.parent().unwrap().join("cache/thumbnails/normal").is_dir());
}

/// In the view of columns, with all of them listed.
fn columns(w: &mut Window) {
    for _ in 0..4 {
        w.draw(Vec::new(), NONE);
        w.wait(|app| app.tabs.shown().panes.iter().flat_map(Pane::all).all(|pane| !pane.loading()));
    }
    w.draw(Vec::new(), NONE);
}

/// The columns of the pane with the focus, from the left, each with what is selected; its own in brackets.
fn shown_columns(w: &mut Window) -> String {
    columns(w);
    let home = w.home.clone();
    let pane = w.app.tabs.pane_mut();
    let places = pane.columns(&home);
    let mut text = |place: &Place| {
        let own = place == pane.place();
        let column = pane.column(place).unwrap();
        let selected: Vec<String> = column.selected_paths().iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let text = format!("{}:{}", title(place, &home), selected.join("+"));
        if own { format!("[{text}]") } else { text }
    };
    places.iter().map(&mut text).collect::<Vec<_>>().join(" ")
}

#[test]
fn the_view_of_columns() {
    let mut w = Window::new("miller", &["sub/deep"]);
    w.press(CTRL, Key::Num3);
    assert_eq!(shown_columns(&mut w), "Home:sub sub:deep [deep:]");
    assert!(w.find("Size").is_none());
    // The keys are the focused column's; Left and Right go to the others.
    w.press(NONE, Key::ArrowLeft);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:deep] deep:");
    w.press(NONE, Key::ArrowDown);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:f.txt]");
    w.press(NONE, Key::ArrowUp);
    columns(&mut w);
    w.press(NONE, Key::ArrowRight);
    assert_eq!(shown_columns(&mut w), "Home:sub sub:deep [deep:broken]");
    w.press(NONE, Key::ArrowRight); // a file
    assert_eq!(shown_columns(&mut w), "Home:sub sub:deep [deep:broken]");
    w.press(NONE, Key::Backspace);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:deep] deep:", "each is a step of the history");
    w.type_text("f");
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:f.txt]");
    w.press(CTRL, Key::H);
    assert_eq!(w.names(), ["deep", ".dot", "f.txt"]);
    w.press(CTRL, Key::H);

    // A click in another column selects there, at once, and that column has the focus.
    w.click("a.txt", PointerButton::Primary, NONE);
    assert_eq!(shown_columns(&mut w), "[Home:a.txt]");
    assert!(w.labels.iter().filter(|(label, _)| label == "a.txt").count() > 1, "and its preview is beside it: {:?}", w.labels);
    w.click("sub", PointerButton::Primary, NONE);
    assert_eq!(shown_columns(&mut w), "[Home:sub] sub:");
    // Into the one at the right too, and all of a folder's row leads on.
    let row = w.find("deep").unwrap();
    w.click_at(pos2(row.right() - 20.0, row.center().y), PointerButton::Primary, NONE);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:deep] deep:");
    // The menu of another column is that column's.
    w.click("a.txt", PointerButton::Secondary, NONE);
    assert_eq!((w.menu_open(), w.shown()), (true, at("", &["a.txt"])));
    w.press(NONE, Key::Escape);
    // Its empty space is that folder, with nothing selected.
    w.click("sub", PointerButton::Primary, NONE);
    columns(&mut w); // read: a click waits for the pane's own only
    let empty = w.find("f.txt").unwrap().center() + vec2(0.0, 200.0);
    w.click_at(empty, PointerButton::Primary, NONE);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:]");
    // The side button is Back there, and nothing else.
    w.click("sub", PointerButton::Extra1, NONE);
    assert_eq!(shown_columns(&mut w), "[Home:sub] sub:");

    // The other columns are watched, and read again by Reload.
    w.press(NONE, Key::ArrowRight);
    columns(&mut w);
    std::thread::sleep(Duration::from_millis(200));
    fs::write(w.home.join("new above"), "").unwrap();
    let home = Place::Folder(w.home.clone());
    let count = |app: &App| app.tabs.pane().all().find(|pane| *pane.place() == home).unwrap().entries().len();
    w.wait(|app| count(app) == 3);
    let asked = |w: &Window| w.app.tabs.pane().all().map(|pane| pane.asked).min().unwrap();
    let before = asked(&w);
    w.press(NONE, Key::F5);
    assert!(asked(&w) > before);
    // One that can't be read says so in its place.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(w.home.join("sub/deep"), fs::Permissions::from_mode(0o000)).unwrap();
    w.wait(|app| app.tabs.pane().others.iter().any(|pane| pane.error().is_some()));
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:deep] deep:");
    fs::set_permissions(w.home.join("sub/deep"), fs::Permissions::from_mode(0o755)).unwrap();
    w.wait(|app| app.tabs.pane().others.iter().all(|pane| pane.error().is_none()));
    // A double click goes in.
    let sub = w.find("sub").unwrap().center();
    w.time += 1.0;
    for pressed in [true, false, true, false] {
        w.button(sub, PointerButton::Primary, pressed, NONE);
    }
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:]");
    w.press(NONE, Key::Backspace);
    columns(&mut w);
    w.time += 1.0;
    w.click("deep", PointerButton::Primary, NONE);
    // Another view has one folder, and no others are kept.
    w.click("List (Ctrl+2)", PointerButton::Primary, NONE);
    assert!(w.find("Size").is_some() && w.app.tabs.pane().others.is_empty());
    w.click("Columns (Ctrl+3)", PointerButton::Primary, NONE);
    assert_eq!(shown_columns(&mut w), "Home:sub [sub:deep] deep:");
    // The folder goes away with the one it is in: what is left of the way is shown.
    std::thread::sleep(Duration::from_millis(200));
    fs::remove_dir_all(w.home.join("sub")).unwrap();
    w.wait(|app| app.said.is_some());
    w.wait(|app| app.tabs.pane().entries().iter().all(|e| e.name != "sub"));
    assert_eq!(shown_columns(&mut w), "[Home:]");
}

#[test]
fn columns_stay_under_the_pointer_and_then_show_the_last() {
    let mut w = Window::new("sideways", &["sub/deep"]);
    fs::create_dir_all(w.home.join("sub/deep/1/2")).unwrap();
    fs::write(w.home.join("sub/deep/1/2/end"), "").unwrap();
    w.press(NONE, Key::F9);
    w.press(CTRL, Key::Num3);
    w.size.x = 620.0; // not three columns
    w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep/1"))));
    columns(&mut w);
    // Under the toolbar, whose crumbs have the same names.
    let item = |w: &mut Window, name: &str| {
        w.draw(Vec::new(), NONE);
        w.labels.iter().rfind(|(label, _)| label == name).map(|(_, rect)| *rect)
    };
    // `2` is in the last column of four, which is in view.
    let two = item(&mut w, "2").unwrap();
    assert!((400.0..620.0).contains(&two.right()), "{two:?}");
    w.button(two.center(), PointerButton::Primary, true, NONE);
    w.button(two.center(), PointerButton::Primary, false, NONE);
    assert_eq!(item(&mut w, "2"), Some(two), "a second click would find it");
    // As a double click is over the new column is brought into view.
    w.time += 1.0;
    columns(&mut w);
    assert_eq!(item(&mut w, "2").map(|now| now.left()), Some(two.left() - 220.0));
    assert!(item(&mut w, "end").unwrap().left() < 620.0);
    // A press far to the left, where the columns at its right go: it stays where it is. (In a window with room for
    // three: they begin at a column's edge, so in a narrower one the two at the right are all there is.)
    w.size.x = 700.0;
    w.time += 1.0;
    columns(&mut w);
    let deep = item(&mut w, "1").unwrap();
    assert!(deep.left() < 20.0, "no sliver of a column at the left: {deep:?}");
    w.button(deep.center(), PointerButton::Primary, true, NONE);
    w.draw(Vec::new(), NONE);
    assert_eq!(item(&mut w, "1"), Some(deep));
    w.button(deep.center(), PointerButton::Primary, false, NONE);
    assert_eq!(shown_columns(&mut w), "Home:sub sub:deep [deep:1] 1:");
    // By the keys the one with the focus is always all in view, in a window with room for one.
    w.size.x = 520.0;
    w.press(NONE, Key::F3);
    for (key, name) in [(Key::ArrowRight, "2"), (Key::ArrowLeft, "1"), (Key::ArrowLeft, "deep")] {
        w.time += 1.0;
        w.press(NONE, key);
        columns(&mut w);
        let pane = w.app.panes[0];
        // (The other pane has names too.)
        let at = w.labels.iter().rfind(|(label, rect)| label == name && rect.left() < pane.right()).unwrap().1;
        assert!(at.left() >= pane.left() && at.right() <= pane.right(), "{name}: {at:?} in {pane:?}");
    }
}

#[test]
fn space_is_quick_look_unless_ctrl_moved_the_focus() {
    let mut w = Window::new("space", &["sub"]);
    w.draw(Vec::new(), NONE);
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_none(), "nothing is selected");
    w.press(NONE, Key::ArrowDown);
    w.press(NONE, Key::Space);
    assert_eq!((w.app.quick.is_some(), w.shown()), (true, at("sub", &["deep"])));
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_none());
    // After Ctrl and an arrow it is the selection's, as often as it is pressed.
    w.press(CTRL, Key::ArrowDown);
    w.press(NONE, Key::Space);
    assert_eq!((w.app.quick.is_none(), w.shown()), (true, at("sub", &["deep", "f.txt"])));
    w.press(NONE, Key::Space);
    assert_eq!((w.app.quick.is_none(), w.shown()), (true, at("sub", &["deep"])));
    // Until the focus is moved with a plain key or a click.
    w.press(NONE, Key::ArrowDown);
    w.press(NONE, Key::ArrowUp);
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_some());
    w.press(NONE, Key::Escape);
    assert_eq!((w.app.quick.is_none(), w.shown()), (true, at("sub", &["deep"])), "Escape closes it, and nothing more");
    // Ctrl and Space is the selection's always.
    w.press(CTRL, Key::Space);
    assert_eq!((w.app.quick.is_none(), w.shown()), (true, at("sub", &[])));
    // In a name being typed it is a letter, in a field too, and a button is pressed by it.
    w.type_text("f");
    w.press(NONE, Key::Space);
    assert_eq!((w.app.quick.is_none(), w.shown()), (true, at("sub", &["f.txt"])));
    w.press(CTRL, Key::I);
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_none());
    w.press(NONE, Key::Escape);
    w.press(NONE, Key::Tab);
    std::thread::sleep(Duration::from_millis(1100)); // the name is over
    w.press(NONE, Key::Space);
    assert!(w.app.quick.is_none());
}

#[test]
fn quick_look_covers_the_window_and_goes_to_the_neighbours() {
    use crate::look::Look;
    let mut w = Window::new("look", &["sub"]);
    fs::write(w.home.join("sub/f.txt"), "what it says").unwrap();
    crate::thumbs::write(&w.home.join("sub/p.png"), &egui::ColorImage::filled([300, 200], egui::Color32::RED), &crate::thumbs::Meta { uri: String::new(), mtime: 0, size: None }).unwrap();
    w.wait(|app| app.tabs.pane().entries().len() == 3 && app.tabs.pane().entries()[1].size == 12);
    // Until it shows what `is` takes.
    let look = |w: &mut Window, is: fn(&Look) -> bool| {
        for _ in 0..1000 {
            w.draw(Vec::new(), NONE);
            if w.app.quick.as_ref().and_then(|quick| quick.look()).is_some_and(is) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it shows something else");
    };
    w.app.tabs.pane_mut().click(0, Default::default());
    w.draw(Vec::new(), NONE);
    let row = w.labels.iter().find(|(name, _)| name.starts_with("deep, ")).unwrap().1.center();
    w.click_at(row, PointerButton::Secondary, NONE);
    w.click("Quick Look", PointerButton::Primary, NONE);
    look(&mut w, |look| matches!(look, Look::Folder(sum) if sum.done && sum.items == Some(3)));
    assert!(w.find("Recent").is_none() && w.find("Close").is_some() && w.find("3 items").is_some(), "{:?}", w.labels);
    w.press(NONE, Key::ArrowLeft); // there is none before the first
    w.press(NONE, Key::ArrowRight);
    look(&mut w, |look| matches!(look, Look::Text(text, false) if text == "what it says"));
    w.press(NONE, Key::ArrowRight);
    look(&mut w, |look| matches!(look, Look::Picture(size, _) if *size == vec2(300.0, 200.0)));
    // A file that is written again is read again.
    fs::write(w.home.join("sub/p.png"), "no picture now").unwrap();
    w.wait(|app| app.tabs.pane().entries()[2].size == 14);
    look(&mut w, |look| matches!(look, Look::Nothing(Some(_))));
    // Where nothing scrolls ↑ and ↓ go on as well: on the picture, and on a text that fits; a longer one they scroll.
    w.press(NONE, Key::ArrowUp);
    look(&mut w, |look| matches!(look, Look::Text(..)));
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown().1, ["p.png"]);
    w.press(NONE, Key::ArrowUp);
    fs::write(w.home.join("sub/f.txt"), "line\n".repeat(500)).unwrap();
    look(&mut w, |look| matches!(look, Look::Text(text, _) if text.len() > 2000));
    w.press(NONE, Key::ArrowDown);
    assert_eq!(w.shown().1, ["f.txt"]);
    w.press(NONE, Key::ArrowRight);
    // No other key gets through, and the window under it is not to be clicked.
    w.press(NONE, Key::Backspace);
    w.press(CTRL, Key::A);
    w.press(CTRL, Key::T);
    w.click_at(pos2(300.0, 100.0), PointerButton::Primary, NONE);
    assert_eq!((w.app.quick.is_some(), w.tabs(), w.shown()), (true, "[sub]".into(), at("sub", &["p.png"])));
    w.click("Close", PointerButton::Primary, NONE);
    assert!(w.app.quick.is_none() && w.find("Recent").is_some());
    // Enter opens what is shown.
    w.press(NONE, Key::Home);
    w.press(NONE, Key::Space);
    w.press(NONE, Key::Enter);
    assert_eq!((w.app.quick.is_none(), w.shown()), (true, at("sub/deep", &[])));
    // It closes when the file goes.
    w.press(NONE, Key::ArrowDown);
    w.press(NONE, Key::Space);
    std::thread::sleep(Duration::from_millis(200));
    fs::remove_file(w.home.join("sub/deep/broken")).unwrap();
    w.wait(|app| app.tabs.pane().entries().is_empty());
    w.draw(Vec::new(), NONE);
    assert!(w.app.quick.is_none());
}

#[test]
fn a_zoom_is_for_all_columns() {
    let mut w = Window::new("column-zoom", &["sub/deep"]);
    w.press(CTRL, Key::Num3);
    columns(&mut w);
    let zooms = |w: &Window| w.app.tabs.pane().all().map(|pane| pane.zoom).collect::<Vec<_>>();
    w.press(CTRL, Key::Plus);
    assert_eq!(zooms(&w), [pane::ZOOM + 1; 3]);
    w.press(NONE, Key::ArrowLeft);
    w.press(CTRL, Key::Num2);
    assert_eq!(zooms(&w), [pane::ZOOM + 1]);
}

#[test]
fn a_column_left_before_it_was_read_is_read() {
    // Does not answer for `other` as long as `closed` is in `busy`.
    fn held(req: Req, roots: &Roots) -> Vec<Reply> {
        if let Req::List(_, Place::Folder(dir), _) = &req
            && dir.ends_with("other")
        {
            while dir.join("../../busy/closed").exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        worker::answer(req, roots)
    }
    let mut w = Window::new("left-unread", &["sub/deep"]);
    let (busy, other) = (w.home.join("busy"), Place::Folder(w.home.join("sub/other")));
    fs::create_dir(&busy).unwrap();
    fs::create_dir(other.folder().unwrap()).unwrap();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), held);
    w.press(CTRL, Key::Num3);
    w.press(NONE, Key::F5);
    columns(&mut w);
    for by_key in [false, true] {
        fs::write(busy.join("closed"), "").unwrap();
        w.app.run(Cmd::Go(other.clone()));
        w.draw(Vec::new(), NONE);
        if by_key {
            w.draw(vec![Event::Key { key: Key::ArrowLeft, physical_key: None, pressed: true, repeat: false, modifiers: NONE }], NONE);
            // The folder it is in now has changed.
            let id = w.app.tabs.pane().id();
            w.app.list(|pane| pane.id() == id);
        } else {
            w.app.run(Cmd::Up);
        }
        w.draw(Vec::new(), NONE);
        assert!(w.app.tabs.pane_mut().column(&other).unwrap().loading());
        fs::remove_file(busy.join("closed")).unwrap();
        w.wait(|app| app.tabs.pane().all().all(|pane| !pane.loading()));
        assert_eq!(shown_columns(&mut w), "Home:sub [sub:other] other:");
        w.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
        columns(&mut w);
    }
}

#[test]
fn a_column_left_while_its_change_was_still_to_be_read_has_the_change() {
    // What `other` has is read at once, and told only once `closed` in `busy` is gone.
    fn held(req: Req, roots: &Roots) -> Vec<Reply> {
        let waits = matches!(&req, Req::List(_, Place::Folder(dir), _) if dir.ends_with("other"));
        let said = worker::answer(req, roots);
        while waits && roots.home.join("busy/closed").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        said
    }
    let mut w = Window::new("left-changed", &["sub/deep"]);
    let (busy, other) = (w.home.join("busy"), Place::Folder(w.home.join("sub/other")));
    fs::create_dir(&busy).unwrap();
    fs::create_dir(other.folder().unwrap()).unwrap();
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), held);
    w.run(Cmd::Go(other.clone()));
    w.press(CTRL, Key::Num3);
    columns(&mut w);
    // The column with the focus is read again, and changes once more while that is under way: that waits. Then it is left.
    fs::write(busy.join("closed"), "").unwrap();
    let id = w.app.tabs.pane().id();
    w.app.list(|pane| pane.id() == id);
    std::thread::sleep(Duration::from_millis(50));
    fs::write(other.folder().unwrap().join("new"), "").unwrap();
    // (Told by the watcher, which says it once.)
    for _ in 0..100 {
        w.app.receive();
        std::thread::sleep(Duration::from_millis(5));
    }
    w.app.run(Cmd::Up);
    assert_eq!(w.app.tabs.pane().place(), &Place::Folder(w.home.join("sub")));
    fs::remove_file(busy.join("closed")).unwrap();
    w.wait(|app| app.tabs.pane().all().any(|pane| pane.place() == &other && pane.entries().len() == 1));
}

#[test]
fn a_column_that_can_t_be_read_leaves_the_others_to_be_scrolled() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = Window::new("unreadable-column", &["sub"]);
    let deep = w.home.join("sub/deep");
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o000)).unwrap();
    w.press(CTRL, Key::Num3);
    w.press(NONE, Key::ArrowDown);
    columns(&mut w);
    w.press(NONE, Key::ArrowRight);
    columns(&mut w);
    let pane = w.app.tabs.pane();
    assert_eq!((pane.place().folder(), pane.error().is_some(), pane.scroll == Scroll::Focus), (Some(&*deep), true, false));
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();
}

mod search;
mod devices;
mod merged;
mod open;
mod frame;
mod hangs;
mod rows;
mod chrome;

#[test]
fn a_huge_folder_is_put_in_order_without_the_window() {
    let mut w = Window::new("huge", &["sub"]);
    let huge = w.home.join("huge");
    fs::create_dir(&huge).unwrap();
    // More than are put in order while the window waits; the last by name is the first by size.
    for i in 0..5_100 {
        fs::File::create(huge.join(format!("f{i}"))).unwrap().set_len(6_000 - i).unwrap();
    }
    let first = |w: &Window| (w.app.tabs.pane().entries()[0].name.to_str().unwrap().to_owned(), w.app.tabs.pane().sorting());
    // Listed in its order.
    w.run(Cmd::Go(Place::Folder(huge.clone())));
    assert_eq!(first(&w), ("f0".into(), false));
    w.app.run(Cmd::SortBy(crate::order::SortKey::Size));
    w.draw(Vec::new(), Modifiers::NONE);
    w.wait(|app| !app.tabs.pane().sorting());
    assert_eq!(first(&w), ("f5099".into(), false));
    // By kind, its types' names are read before.
    w.app.run(Cmd::GroupBy(GroupBy::Kind));
    w.draw(Vec::new(), Modifiers::NONE);
    w.wait(|app| !app.tabs.pane().sorting());
    assert_eq!(w.app.tabs.pane().rows()[0], pane::Row::Header("File".into()));
    // It may not be read any more while a thread puts it in order: that is what is shown, and then all of it again.
    w.app.run(Cmd::SortBy(crate::order::SortKey::Name));
    w.draw(Vec::new(), Modifiers::NONE);
    let may = |mode| fs::set_permissions(&huge, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    may(0o000);
    w.wait(|app| app.tabs.pane().error().is_some());
    assert_eq!((w.app.tabs.pane().entries().len(), w.app.tabs.pane().sorting()), (0, false));
    may(0o755);
    w.wait(|app| app.tabs.pane().error().is_none() && !app.tabs.pane().sorting());
    assert_eq!((first(&w), w.app.tabs.pane().entries().len()), (("f0".into(), false), 5_100));
    // It goes away while it is put in order.
    w.app.run(Cmd::SortBy(crate::order::SortKey::Size));
    w.draw(Vec::new(), Modifiers::NONE);
    fs::rename(&huge, w.home.join("moved")).unwrap();
    w.wait(|app| app.tabs.pane().place().folder() == Some(&app.roots.home) && !app.tabs.pane().loading());
    assert_eq!((w.app.said.as_ref().map(|(what, _)| what.as_str()), w.app.tabs.pane().sorting()), (Some("“huge” is gone"), false));
}

/// As on a mount that hangs: whatever is asked about the folder `hangs` is never answered.
fn hangs(req: Req, roots: &Roots) -> Vec<Reply> {
    if format!("{req:?}").contains("/hangs") {
        loop {
            std::thread::park();
        }
    }
    worker::answer(req, roots)
}

#[test]
fn a_folder_that_gives_no_answer_says_so_and_holds_up_no_other() {
    let mut w = Window::new("silent", &["sub"]);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    fs::create_dir(w.home.join("hangs")).unwrap();
    let long_ago = || Instant::now().checked_sub(DEAD);
    let dead = Place::Folder(w.home.join("hangs"));
    w.app.run(Cmd::OpenTab(dead.clone()));
    assert!(w.find("This folder does not answer. Reload (F5) asks it again.").is_none());
    w.app.tabs.pane_mut().unanswered = long_ago();
    assert!(w.find("This folder does not answer. Reload (F5) asks it again.").is_some());
    // Asked again, also when a job has ended, it says so still.
    w.app.run(Cmd::Reload);
    assert!(w.find("This folder does not answer. Reload (F5) asks it again.").is_some());
    // Every other place is read as ever, the Trash too.
    for place in [Place::Folder(w.home.join("sub/deep")), Place::Trash, Place::Folder(w.home.clone())] {
        w.run(Cmd::Go(place));
    }
    assert_eq!(w.shown(), at("", &[]));
    // One that was listed keeps what it shows, and the status row says that this may be old.
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), |req, roots| if matches!(req, Req::List(..)) { hangs(Req::Locate("/hangs".into()), roots) } else { worker::answer(req, roots) });
    w.app.run(Cmd::Reload);
    assert_eq!(w.app.waiting(), None);
    w.app.tabs.pane_mut().unanswered = long_ago();
    w.draw(Vec::new(), NONE);
    assert_eq!(w.app.waiting(), Some("This folder does not answer: what is shown may be old"));
    assert!(w.names().contains(&"a.txt".to_string()));
}

#[test]
fn a_folder_bookmarked_twice_is_one_row() {
    let mut w = Window::new("twice", &[]);
    let file = w.home.parent().unwrap().join("config/gtk-3.0/bookmarks");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let line = |path: &str| format!("file://{}/{path}\n", w.home.display());
    fs::write(&file, [line("sub"), line("sub"), line("sub/deep"), line("sub")].concat()).unwrap();
    w.run(Cmd::Reload);
    w.app.ask(Req::Sidebar);
    w.wait(|app| !app.sidebar.listed.bookmarks.is_empty());
    assert_eq!(w.app.sidebar.listed.bookmarks.len(), 2);
    w.run(Cmd::RenameBookmark(w.home.join("sub")));
    w.draw(Vec::new(), Modifiers::NONE);
    w.draw(Vec::new(), Modifiers::NONE);
    w.type_text("xy");
    assert_eq!(w.app.sidebar.renaming.as_ref().map(|name| name.text.as_str()), Some("xy"));
    w.press(Modifiers::NONE, Key::Escape);
    // To the first place among the rows, whatever lines are between them in the file.
    w.run(Cmd::EditBookmarks(Edit::Move(w.home.join("sub/deep"), 0)));
    w.wait(|app| app.sidebar.listed.bookmarks[0].name == "deep");
    w.run(Cmd::EditBookmarks(Edit::Move(w.home.join("sub/deep"), 1)));
    w.wait(|app| app.sidebar.listed.bookmarks[0].name == "sub");
}

#[test]
fn a_place_that_gives_no_answer_says_so_by_itself() {
    // When the window is next drawn if nothing happens: egui draws a few frames more after each event, so without any.
    let due = |w: &mut Window| {
        let mut delay = Duration::ZERO;
        for _ in 0..10 {
            w.time += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, w.size)), time: Some(w.time), ..Default::default() };
            let (ctx, app) = (w.app.ctx.clone(), &mut w.app);
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        assert!(delay > Duration::from_secs(1) && delay <= SILENT, "{delay:?}");
    };
    let mut w = Window::new("silent-column", &[]);
    fs::create_dir(w.home.join("hangs")).unwrap();
    ops::until(&mut w, "it is listed", |app| app.tabs.pane().entries().len() == 3);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    w.app.run(Cmd::SetView(View::Columns));
    w.app.tabs.pane_mut().click(0, Default::default());
    w.draw(Vec::new(), Modifiers::NONE);
    assert_eq!(w.shown().1, ["hangs"]);
    std::thread::sleep(2 * SLOW);
    due(&mut w);
    // A path given at launch.
    let dead = w.home.join("hangs/x");
    w.app.tabs.open(Place::Folder(dead.clone()));
    w.app.tabs.pane_mut().starting = true;
    w.app.ask(Req::Locate(dead));
    std::thread::sleep(2 * SLOW);
    due(&mut w);
}

#[test]
fn a_folder_that_cannot_be_asked_says_that_too_many_give_no_answer() {
    let mut w = Window::new("too-many", &["sub"]);
    (w.app.requests, w.app.replies) = worker::start(w.app.ctx.clone(), w.app.roots.clone(), hangs);
    for n in 0..worker::AT_ONCE {
        w.app.ask(Req::List(u64::MAX - n as u64, Place::Folder(format!("/hangs/{n}").into()), w.app.tabs.pane().order()));
    }
    w.app.run(Cmd::Go(Place::Folder(w.home.join("sub/deep"))));
    w.app.tabs.pane_mut().unanswered = Instant::now().checked_sub(SILENT);
    assert!(w.find("Too many folders do not answer: this one waits for them").is_some());
}
