//! What the user chose (`file-explorer/settings` in the configuration folder) and how the window
//! was left (`file-explorer/window` in the state folder). Both are lines of `key = value`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustop_common::dialog::files::places::{from_uri, to_uri};
use rustop_common::write_atomic;

use crate::pane::{self, Look, View};

/// The window's state is written at most this often.
const EVERY: Duration = Duration::from_secs(1);
/// How wide the sidebar may be, and is at first.
pub const SIDEBAR: std::ops::RangeInclusive<f32> = 150.0..=400.0;
const SIDEBAR_WIDTH: f32 = 180.0;

const VIEWS: [(&str, View); 3] = [("icons", View::Icons), ("list", View::List), ("columns", View::Columns)];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Start with the last session's tabs, not Home.
    pub restore_session: bool,
    pub single_click: bool,
    pub folders_first: bool,
    pub show_hidden: bool,
    pub per_folder_view: bool,
    /// The view and the icon size that new panes have.
    pub view: View,
    pub zoom: usize,
    pub thumbnails: bool,
    pub thumbnail_limit_mb: u64,
    pub confirm_trash: bool,
    pub confirm_empty: bool,
    /// The terminal's command; empty: the first one found.
    pub terminal: String,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            restore_session: false,
            single_click: false,
            folders_first: true,
            show_hidden: false,
            per_folder_view: false,
            view: View::List,
            zoom: pane::ZOOM,
            thumbnails: true,
            thumbnail_limit_mb: 100,
            confirm_trash: false,
            confirm_empty: true,
            terminal: String::new(),
        }
    }
}

/// The key and the value of a line; None for a comment or anything else.
fn pair(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim())).filter(|(key, _)| !key.starts_with('#'))
}

/// Takes a value that makes sense, and leaves `to` as it is for any other.
fn take<T: std::str::FromStr>(to: &mut T, value: &str) {
    if let Ok(value) = value.parse() {
        *to = value;
    }
}

fn read(file: &Path) -> String {
    std::fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for (key, value) in text.lines().filter_map(pair) {
            match key {
                "restore_session" => take(&mut s.restore_session, value),
                "single_click" => take(&mut s.single_click, value),
                "folders_first" => take(&mut s.folders_first, value),
                "show_hidden" => take(&mut s.show_hidden, value),
                "per_folder_view" => take(&mut s.per_folder_view, value),
                "view" => s.view = VIEWS.iter().find(|(name, _)| *name == value).map_or(s.view, |(_, view)| *view),
                "zoom" => s.zoom = value.parse().ok().filter(|zoom| *zoom < pane::ZOOMS).unwrap_or(s.zoom),
                "thumbnails" => take(&mut s.thumbnails, value),
                "thumbnail_limit_mb" => take(&mut s.thumbnail_limit_mb, value),
                "confirm_trash" => take(&mut s.confirm_trash, value),
                "confirm_empty" => take(&mut s.confirm_empty, value),
                "terminal" => s.terminal = value.into(),
                _ => {}
            }
        }
        s
    }

    // Task 19's sheet saves the settings.
    #[allow(dead_code)]
    pub fn print(&self) -> String {
        let view = VIEWS.iter().find(|(_, view)| *view == self.view).map_or("list", |(name, _)| name);
        let lines = [
            ("restore_session", self.restore_session.to_string()),
            ("single_click", self.single_click.to_string()),
            ("folders_first", self.folders_first.to_string()),
            ("show_hidden", self.show_hidden.to_string()),
            ("per_folder_view", self.per_folder_view.to_string()),
            ("view", view.into()),
            ("zoom", self.zoom.to_string()),
            ("thumbnails", self.thumbnails.to_string()),
            ("thumbnail_limit_mb", self.thumbnail_limit_mb.to_string()),
            ("confirm_trash", self.confirm_trash.to_string()),
            ("confirm_empty", self.confirm_empty.to_string()),
            ("terminal", self.terminal.replace(char::is_control, " ")),
        ];
        lines.into_iter().map(|(key, value)| format!("{key} = {value}\n")).collect()
    }

    /// The text of the file with these settings in it: the lines of keys it does not know, and the
    /// comments, stay where they are.
    #[allow(dead_code)]
    pub fn print_over(&self, old: &str) -> String {
        let new = self.print();
        let mut left: Vec<(&str, &str)> = new.lines().filter_map(pair).collect();
        let all: Vec<&str> = left.iter().map(|(key, _)| *key).collect();
        let mut out = String::new();
        for line in old.lines() {
            match pair(line).map(|(key, _)| key).filter(|key| all.contains(key)) {
                // A key that is there twice is written once.
                Some(key) => {
                    if let Some(at) = left.iter().position(|(k, _)| *k == key) {
                        let (key, value) = left.remove(at);
                        out += &format!("{key} = {value}\n");
                    }
                }
                None => out += &format!("{line}\n"),
            }
        }
        left.iter().for_each(|(key, value)| out += &format!("{key} = {value}\n"));
        out
    }

    fn file(config: &Path) -> PathBuf {
        config.join("file-explorer/settings")
    }

    /// Of the configuration folder `config`.
    pub fn load(config: &Path) -> Settings {
        Settings::parse(&read(&Settings::file(config)))
    }

    #[allow(dead_code)]
    pub fn save(&self, config: &Path) -> io::Result<()> {
        let file = Settings::file(config);
        // One that is there and can't be read is not written over.
        let old = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            read => read?,
        };
        // A link to it, as a dotfiles folder has it, stays one; one that leads nowhere is no place to write to.
        let target = match file.canonicalize() {
            Err(e) if file.is_symlink() => return Err(e),
            target => target.unwrap_or(file),
        };
        write_atomic(&target, self.print_over(&old))
    }

    /// What new panes begin with.
    pub fn look(&self) -> Look {
        Look { view: self.view, zoom: self.zoom, hidden: self.show_hidden, folders_first: self.folders_first }
    }
}

/// How the window was left.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub sidebar: bool,
    pub sidebar_width: f32,
    pub preview: bool,
    /// The list's columns and their widths.
    pub columns: Vec<(String, f32)>,
    /// The folder of each tab.
    pub session: Vec<PathBuf>,
}

impl Default for State {
    fn default() -> State {
        State { sidebar: true, sidebar_width: SIDEBAR_WIDTH, preview: false, columns: Vec::new(), session: Vec::new() }
    }
}

impl State {
    pub fn parse(text: &str) -> State {
        let mut s = State::default();
        for (key, value) in text.lines().filter_map(pair) {
            match key {
                "sidebar" => take(&mut s.sidebar, value),
                "sidebar_width" => s.sidebar_width = value.parse().ok().filter(|width| SIDEBAR.contains(width)).unwrap_or(s.sidebar_width),
                "preview" => take(&mut s.preview, value),
                "column" => {
                    let column = value.rsplit_once(' ').and_then(|(name, width)| Some((name.trim().into(), width.parse().ok()?)));
                    s.columns.extend(column.filter(|(_, width): &(String, f32)| width.is_finite() && *width > 0.0));
                }
                "tab" => s.session.extend(from_uri(value)),
                _ => {}
            }
        }
        s
    }

    pub fn print(&self) -> String {
        let mut out = format!("sidebar = {}\nsidebar_width = {}\npreview = {}\n", self.sidebar, self.sidebar_width, self.preview);
        self.columns.iter().for_each(|(name, width)| out += &format!("column = {name} {width}\n"));
        self.session.iter().for_each(|folder| out += &format!("tab = {}\n", to_uri(folder)));
        out
    }

    fn file(state: &Path) -> PathBuf {
        state.join("file-explorer/window")
    }

    /// Of the state folder `state`.
    pub fn load(state: &Path) -> State {
        State::parse(&read(&State::file(state)))
    }

    pub fn save(&self, state: &Path) -> io::Result<()> {
        write_atomic(&State::file(state), self.print())
    }
}

/// Writes the window's state on a thread of its own, at most once a second. Dropped, it writes
/// what is still to be written first.
pub struct Saver {
    states: Option<Sender<State>>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new(folder: PathBuf) -> Saver {
        let (states, waiting) = channel::<State>();
        let thread = std::thread::spawn(move || {
            while let Ok(mut state) = waiting.recv() {
                let due = Instant::now() + EVERY;
                while let Ok(newer) = waiting.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    state = newer;
                }
                if let Err(e) = state.save(&folder) {
                    eprintln!("file-explorer: the window's state is not saved: {e}");
                }
            }
        });
        Saver { states: Some(states), thread: Some(thread) }
    }

    pub fn save(&self, state: State) {
        if let Some(states) = &self.states {
            let _ = states.send(state);
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.states = None;
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let s = Settings::parse("");
        assert_eq!(s, Settings::default());
        assert_eq!((s.restore_session, s.single_click, s.folders_first, s.show_hidden, s.per_folder_view), (false, false, true, false, false));
        assert_eq!((s.view, s.zoom, s.thumbnails, s.confirm_trash, s.confirm_empty, s.terminal.as_str()), (View::List, pane::ZOOM, true, false, true, ""));
    }

    fn other() -> Settings {
        Settings {
            restore_session: true,
            single_click: true,
            folders_first: false,
            show_hidden: true,
            per_folder_view: true,
            view: View::Icons,
            zoom: 4,
            thumbnails: false,
            thumbnail_limit_mb: 7,
            confirm_trash: true,
            confirm_empty: false,
            terminal: "foot --title=\"a = b\"".into(),
        }
    }

    #[test]
    fn a_round_trip() {
        for s in [Settings::default(), other()] {
            assert_eq!(Settings::parse(&s.print()), s);
        }
    }

    #[test]
    fn unknown_keys_and_comments_survive() {
        let old = "# mine\nzoom=2\n\nfrom_the_future = 3\n# view = list\nzoom = 3\nno pair";
        let new = other().print_over(old);
        assert!(new.starts_with("# mine\nzoom = 4\n\nfrom_the_future = 3\n# view = list\nno pair\nrestore_session = true\n"), "{new}");
        assert_eq!((Settings::parse(&new), other().print_over(&new)), (other(), new));

        let config = std::env::temp_dir().join(format!("file-explorer-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&config);
        other().save(&config).unwrap();
        let file = Settings::file(&config);
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::rename(&file, config.join("dotfile")).unwrap();
        std::os::unix::fs::symlink(config.join("dotfile"), &file).unwrap();
        std::fs::write(&file, format!("# mine\n{text}")).unwrap();
        Settings::default().save(&config).unwrap();
        assert!(file.is_symlink() && read(&file).starts_with("# mine\n"));
        assert_eq!(Settings::load(&config), Settings::default());
        // One that is not text is not written over.
        std::fs::write(&file, b"# \xff\n").unwrap();
        assert!(other().save(&config).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"# \xff\n");
        // Nor is a link that leads nowhere replaced.
        std::fs::remove_file(config.join("dotfile")).unwrap();
        assert!(other().save(&config).is_err());
        assert!(file.is_symlink() && !config.join("dotfile").exists());
        std::fs::remove_dir_all(&config).unwrap();
    }

    #[test]
    fn nonsense_values_fall_back() {
        for text in ["zoom = banana", "zoom = 5", "zoom = -1", "view = sideways", "thumbnails = perhaps", "thumbnail_limit_mb = 1e99", "=", "= 3", "zoom", "zoom ="] {
            assert_eq!(Settings::parse(text), Settings::default(), "{text}");
        }
        for text in ["sidebar_width = 9000", "sidebar_width = NaN", "sidebar = 7", "column = Size", "column = Size wide", "column = Size -3", "tab = /not/a/uri", "tab = file:///%zz"] {
            assert_eq!(State::parse(text), State::default(), "{text}");
        }
    }

    #[test]
    fn state_round_trip() {
        use std::os::unix::ffi::OsStringExt;
        let odd = std::ffi::OsString::from_vec(b"/odd \xff%\n = name".to_vec());
        let state = State { sidebar: false, sidebar_width: 222.5, preview: true, columns: vec![("Size".into(), 86.0), ("Date made".into(), 104.5)], session: vec!["/home/m".into(), odd.into()] };
        assert_eq!(State::parse(&state.print()), state);
        assert_eq!(State::parse(&State::default().print()), State::default());

        // Of a burst the last is written, and before the saver is gone.
        let folder = std::env::temp_dir().join(format!("file-explorer-state-{}", std::process::id()));
        let saver = Saver::new(folder.clone());
        (0..5).for_each(|n| saver.save(State { sidebar_width: 200.0 + n as f32, ..state.clone() }));
        drop(saver);
        assert_eq!(State::load(&folder), State { sidebar_width: 204.0, ..state });
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
