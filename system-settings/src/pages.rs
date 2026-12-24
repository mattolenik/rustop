//! The pages, how a second launch hands one to the window that is open, and the Status bar
//! page's one change to the bar's layout file.
use rustop_common::bar::{self, Item, Layout};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Themes,
    Statusbar,
}

impl Page {
    pub const ALL: [Page; 2] = [Page::Themes, Page::Statusbar];

    /// The command-line word: `system-settings statusbar`.
    pub fn word(self) -> &'static str {
        match self {
            Page::Themes => "themes",
            Page::Statusbar => "statusbar",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Themes => "Themes",
            Page::Statusbar => "Status bar",
        }
    }

    pub fn parse(word: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.word() == word.trim())
    }
}

/// Where a second launch leaves the page it was asked for.
pub fn request_file() -> PathBuf {
    rustop_common::runtime_dir().join("system-settings.page")
}

/// The window is already open: hands it `page`, if one was asked for, and has sway focus it.
pub fn hand_over(page: Option<Page>, app_id: &str) {
    if let Some(page) = page
        && let Err(e) = rustop_common::write_atomic(&request_file(), page.word())
    {
        eprintln!("system-settings: {e}");
    }
    let _ = rustop_common::run(&["swaymsg", &format!("[app_id=\"{app_id}\"] focus")], Duration::from_secs(2));
}

/// The page a second launch asked for, once.
pub fn take_request(file: &Path) -> Option<Page> {
    let page = std::fs::read_to_string(file).ok().and_then(|w| Page::parse(&w));
    let _ = std::fs::remove_file(file);
    page
}

/// Shows or hides `item` in the layout file at `path`, starting from what the file holds now (the
/// bar may have rearranged it since it was read). Returns the layout as saved.
pub fn set_shown(path: &Path, item: Item, shown: bool) -> io::Result<Layout> {
    let mut layout = bar::load(path).unwrap_or_default();
    if layout.hidden.contains(&item) == shown {
        layout.toggle(item);
    }
    bar::save(path, &layout)?;
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("system-settings-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn page_words_round_trip() {
        for p in Page::ALL {
            assert_eq!(Page::parse(p.word()), Some(p));
        }
        assert_eq!(Page::parse("statusbar\n"), Some(Page::Statusbar));
        assert_eq!(Page::parse("nonsense"), None);
    }

    #[test]
    fn a_request_is_taken_once() {
        let file = scratch("request").join("page");
        assert_eq!(take_request(&file), None); // no file
        std::fs::write(&file, "statusbar").unwrap();
        assert_eq!(take_request(&file), Some(Page::Statusbar));
        assert_eq!(take_request(&file), None);
        std::fs::write(&file, "garbage").unwrap();
        assert_eq!(take_request(&file), None);
        assert!(!file.exists());
    }

    #[test]
    fn set_shown_keeps_the_order_on_disk() {
        let file = scratch("layout").join("statusbar/layout.json");
        // No file yet: the default layout, with the one item hidden.
        let l = set_shown(&file, Item::Cpu, false).unwrap();
        assert!(l.hidden.contains(&Item::Cpu) && l.order == Layout::default().order);
        // The bar rearranges in between: the next change keeps that.
        let mut moved = bar::load(&file).unwrap();
        moved.cross(Item::Clock);
        bar::save(&file, &moved).unwrap();
        let l = set_shown(&file, Item::Cpu, true).unwrap();
        assert!(l.hidden.is_empty());
        assert_eq!(l.sides()[0].last(), Some(&Item::Clock));
        assert_eq!(bar::load(&file), Some(l));
        // Asking for what already holds changes nothing.
        assert!(set_shown(&file, Item::Cpu, true).unwrap().hidden.is_empty());
    }
}
