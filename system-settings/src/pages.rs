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
    Windows,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Themes, Page::Statusbar, Page::Windows];

    /// The command-line word: `system-settings statusbar`.
    pub fn word(self) -> &'static str {
        match self {
            Page::Themes => "themes",
            Page::Statusbar => "statusbar",
            Page::Windows => "windows",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Themes => "Themes",
            Page::Statusbar => "Status bar",
            Page::Windows => "Windows",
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

/// One step of `item` along the bar: past its neighbour on its side, or over to the other side
/// when it is at its side's end nearest the middle. False at an end of the bar.
pub fn step(layout: &mut Layout, item: Item, forward: bool) -> bool {
    let [left, right] = layout.sides();
    let at_middle = if forward { left.last() == Some(&item) } else { right.first() == Some(&item) };
    let side = if left.contains(&item) { left } else { right };
    let at = side.iter().position(|&i| i == item);
    let neighbour = at.and_then(|k| if forward { side.get(k + 1) } else { k.checked_sub(1).and_then(|k| side.get(k)) }).copied();
    match (at_middle, neighbour) {
        (true, _) => layout.cross(item),
        (false, Some(n)) => layout.move_past(item, n),
        (false, None) => return false,
    }
    true
}

/// Which way a name dragged to height `y` in the list should step, if at all: up (false) once
/// above the middle of the row before it, down (true) once below the middle of the row after it.
/// `rows` has the middle of each item's row, and `boundary` that of the heading between the two
/// sides, which stands in for the neighbour where a side ends.
pub fn drag_step(layout: &Layout, item: Item, y: f32, rows: &[(Item, f32)], boundary: f32) -> Option<bool> {
    let [left, right] = layout.sides();
    let (side, on_left) = if left.contains(&item) { (left, true) } else { (right, false) };
    let k = side.iter().position(|&i| i == item)?;
    let middle = |i: &Item| rows.iter().find(|r| r.0 == *i).map(|r| r.1);
    let above = match k.checked_sub(1) {
        Some(k) => middle(&side[k]),
        None => (!on_left).then_some(boundary),
    };
    let below = match side.get(k + 1) {
        Some(next) => middle(next),
        None => on_left.then_some(boundary),
    };
    if above.is_some_and(|a| y < a) {
        Some(false)
    } else if below.is_some_and(|b| y > b) {
        Some(true)
    } else {
        None
    }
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
    fn steps_walk_an_item_along_the_bar_and_across_the_middle() {
        let mut l = Layout::default();
        let left = |l: &Layout| l.sides()[0].to_vec();
        // Apps is the bar's first item: it cannot go further up.
        assert!(!step(&mut l, Item::Apps, false));
        assert!(step(&mut l, Item::Apps, true));
        assert_eq!(left(&l)[..2], [Item::Workspaces, Item::Apps]);
        // The left side's last item steps over to the right side, as its first; and back.
        assert!(step(&mut l, Item::Title, true));
        assert_eq!((left(&l).len(), l.sides()[1][0]), (4, Item::Title));
        assert!(step(&mut l, Item::Title, true));
        assert_eq!(l.sides()[1][..2], [Item::Tray, Item::Title]);
        assert!(step(&mut l, Item::Title, false) && step(&mut l, Item::Title, false));
        assert_eq!(left(&l).last(), Some(&Item::Title));
        // The bar's last item cannot go further down; every item is still there once.
        assert!(!step(&mut l, Item::Notifications, true));
        assert_eq!(l.order.len(), Item::ALL.len());
    }

    #[test]
    fn a_dragged_name_steps_past_the_middle_of_its_neighbours() {
        let l = Layout::default();
        // Rows 30 apart from y 100; the "Right side" heading sits at 260, between Title and Tray.
        let rows: Vec<(Item, f32)> = l.order.iter().enumerate().map(|(n, &i)| (i, 100.0 + 30.0 * n as f32 + if n >= Item::LEFT { 50.0 } else { 0.0 })).collect();
        let dir = |item, y| drag_step(&l, item, y, &rows, 260.0);
        // Workspaces is at 130, between Apps (100) and Workspace buttons (160).
        assert_eq!(dir(Item::Workspaces, 130.0), None);
        assert_eq!(dir(Item::Workspaces, 101.0), None);
        assert_eq!(dir(Item::Workspaces, 99.0), Some(false));
        assert_eq!(dir(Item::Workspaces, 161.0), Some(true));
        // At a side's end the heading is the neighbour.
        assert_eq!(dir(Item::Title, 259.0), None);
        assert_eq!(dir(Item::Title, 261.0), Some(true));
        assert_eq!(dir(Item::Tray, 261.0), None);
        assert_eq!(dir(Item::Tray, 259.0), Some(false));
        // The ends of the bar have nothing beyond them.
        assert_eq!(dir(Item::Apps, -500.0), None);
        assert_eq!(dir(Item::Notifications, 5000.0), None);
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
