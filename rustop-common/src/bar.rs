//! statusbar's layout: which side of the bar each item is on, their order and visibility, and the
//! JSON file that keeps them. Here so that the settings app can read and change it too.

use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item { Apps, Workspaces, Buttons, Scratchpad, Title, Menu, Tray, Airdrop, Bluetooth, Network, Cpu, Memory, Messages, Signal, Mouse, Brightness, Theme, Volume, Weather, Clock, Notifications }

impl Item {
    /// Default order, left to right.
    pub const ALL: [Item; 21] = [
        Item::Apps, Item::Workspaces, Item::Buttons, Item::Scratchpad, Item::Title, Item::Menu,
        Item::Tray, Item::Airdrop, Item::Bluetooth, Item::Network, Item::Cpu, Item::Memory,
        Item::Messages, Item::Signal, Item::Mouse, Item::Brightness, Item::Theme, Item::Volume, Item::Weather, Item::Clock, Item::Notifications,
    ];

    /// How many of `ALL`, from its start, begin on the left side.
    pub const LEFT: usize = 6;

    pub fn id(self) -> &'static str {
        match self {
            Item::Apps => "apps",
            Item::Workspaces => "workspaces",
            Item::Buttons => "workspace-buttons",
            Item::Scratchpad => "scratchpad",
            Item::Title => "title",
            Item::Menu => "menu",
            Item::Tray => "tray",
            Item::Airdrop => "airdrop",
            Item::Bluetooth => "bluetooth",
            Item::Network => "network",
            Item::Cpu => "cpu",
            Item::Memory => "memory",
            Item::Messages => "messages",
            Item::Signal => "signal",
            Item::Theme => "theme",
            Item::Mouse => "mouse",
            Item::Brightness => "brightness",
            Item::Volume => "volume",
            Item::Weather => "weather",
            Item::Clock => "clock",
            Item::Notifications => "notifications",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Item::Apps => "Apps",
            Item::Workspaces => "Workspaces",
            Item::Buttons => "Workspace buttons",
            Item::Scratchpad => "Scratchpad",
            Item::Title => "Window title",
            Item::Menu => "App menu",
            Item::Tray => "Tray",
            Item::Airdrop => "AirDrop",
            Item::Bluetooth => "Bluetooth",
            Item::Network => "Network",
            Item::Cpu => "CPU",
            Item::Memory => "Memory",
            Item::Messages => "Messages",
            Item::Signal => "Signal",
            Item::Theme => "Theme",
            Item::Mouse => "Mouse",
            Item::Brightness => "Brightness",
            Item::Volume => "Volume",
            Item::Weather => "Weather",
            Item::Clock => "Clock",
            Item::Notifications => "Notifications",
        }
    }

    pub fn from_id(id: &str) -> Option<Item> {
        Item::ALL.into_iter().find(|i| i.id() == id)
    }
}

/// `order` always holds every item, each once, left to right across the bar: its first `split`
/// are on the left side, the rest on the right.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout { pub order: Vec<Item>, split: usize, pub hidden: HashSet<Item> }

impl Default for Layout {
    fn default() -> Self {
        Layout { order: Item::ALL.to_vec(), split: Item::LEFT, hidden: HashSet::new() }
    }
}

impl Layout {
    pub fn parse(json: &str) -> Option<Layout> {
        let v: Value = serde_json::from_str(json).ok()?;
        let obj = v.as_object()?;
        let items = |key: &str| -> Vec<Item> {
            obj.get(key).and_then(Value::as_array).into_iter().flatten()
                .filter_map(|s| s.as_str().and_then(Item::from_id)).collect()
        };
        // Each id once: its first mention counts, the left side's before the right's.
        let (mut left, mut right): (Vec<Item>, Vec<Item>) = (Vec::new(), Vec::new());
        for i in items("left") {
            if !left.contains(&i) { left.push(i); }
        }
        for i in items("right") {
            if !left.contains(&i) && !right.contains(&i) { right.push(i); }
        }
        // Ids the file doesn't name join the side they start on, at its end nearest the middle.
        let unnamed = |from: &[Item]| -> Vec<Item> { from.iter().copied().filter(|i| !left.contains(i) && !right.contains(i)).collect() };
        let (new_left, new_right) = (unnamed(&Item::ALL[..Item::LEFT]), unnamed(&Item::ALL[Item::LEFT..]));
        left.extend(new_left);
        let split = left.len();
        let order = left.into_iter().chain(new_right).chain(right).collect();
        Some(Layout { order, split, hidden: items("hidden").into_iter().collect() })
    }

    pub fn to_json(&self) -> String {
        let ids = |items: &[Item]| -> Vec<&str> { items.iter().map(|i| i.id()).collect() };
        let [left, right] = self.sides();
        let hidden: Vec<_> = self.order.iter().filter(|i| self.hidden.contains(i)).map(|i| i.id()).collect();
        json!({ "left": ids(left), "right": ids(right), "hidden": hidden }).to_string()
    }

    /// Every item of the left side and of the right, each left to right.
    pub fn sides(&self) -> [&[Item]; 2] {
        self.order.split_at(self.split).into()
    }

    /// The shown items of the left side and of the right, each left to right.
    pub fn visible(&self) -> [Vec<Item>; 2] {
        self.sides().map(|side| side.iter().copied().filter(|i| !self.hidden.contains(i)).collect())
    }

    /// Moves `item` to the other side, at that side's end nearest the middle.
    pub fn cross(&mut self, item: Item) {
        let Some(x) = self.order.iter().position(|&i| i == item) else { return };
        let was_left = x < self.split;
        self.order.remove(x);
        if was_left { self.split -= 1; }
        self.order.insert(self.split, item);
        if !was_left { self.split += 1; }
    }

    pub fn toggle(&mut self, item: Item) {
        if !self.hidden.remove(&item) { self.hidden.insert(item); }
    }

    /// Moves `a` to the other side of `b`, next to it; they must be on the same side of the bar.
    /// Every other item keeps its place, the ones between them too (hidden, or with nothing to show).
    pub fn move_past(&mut self, a: Item, b: Item) {
        let (Some(x), Some(y)) = (self.order.iter().position(|&i| i == a), self.order.iter().position(|&i| i == b)) else { return };
        let a = self.order.remove(x);
        self.order.insert(y, a);
    }
}

/// `$STATUSBAR_LAYOUT` if set (test hook), else `$XDG_CONFIG_HOME/statusbar/layout.json`,
/// else `$HOME/.config/statusbar/layout.json`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("STATUSBAR_LAYOUT") { return p.into(); }
    crate::config_dir().join("statusbar/layout.json")
}

/// A runtime file of the bar on this compositor: there is a bar for each sway, and they may share
/// the runtime directory.
pub fn runtime_file(prefix: &str, suffix: &str) -> PathBuf {
    crate::runtime_dir().join(file_name(prefix, &std::env::var("WAYLAND_DISPLAY").unwrap_or_default(), suffix))
}

/// `display` may be a full socket path.
fn file_name(prefix: &str, display: &str, suffix: &str) -> String {
    format!("{prefix}-{}{suffix}", display.replace('/', "_"))
}

/// The socket the bar on this compositor listens at; see `highlight_line` for what it is told.
pub fn socket_path() -> PathBuf {
    runtime_file("statusbar", ".sock")
}

/// The message that has the bar highlight `item`, or nothing: one line, `highlight cpu`.
pub fn highlight_line(item: Option<Item>) -> String {
    item.map_or("highlight\n".into(), |i| format!("highlight {}\n", i.id()))
}

/// Reads `highlight_line`'s message: the item to highlight or `Some(None)` for none; `None` if
/// the line is something else. An id this build does not know highlights nothing.
pub fn parse_highlight(line: &str) -> Option<Option<Item>> {
    let mut words = line.split_whitespace();
    (words.next() == Some("highlight")).then(|| words.next().and_then(Item::from_id))
}

/// None when the file is missing or unusable; logs one line to stderr only when unusable.
pub fn load(path: &Path) -> Option<Layout> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => { eprintln!("statusbar: layout {}: {e}", path.display()); return None; }
    };
    let l = Layout::parse(&text);
    if l.is_none() { eprintln!("statusbar: layout {}: not a JSON object", path.display()); }
    l
}

/// Creates the directory and replaces the file by rename.
pub fn save(path: &Path, l: &Layout) -> std::io::Result<()> {
    crate::write_atomic(path, l.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(l: &Layout) -> Vec<&'static str> { l.order.iter().map(|i| i.id()).collect() }

    #[test]
    fn runtime_files_are_per_display_and_have_no_slashes() {
        assert_eq!(file_name("statusbar", "wayland-1", ".lock"), "statusbar-wayland-1.lock");
        assert_eq!(file_name("statusbar", "/run/user/1000/x/wayland-1", ".lock"), "statusbar-_run_user_1000_x_wayland-1.lock");
        assert_eq!(file_name("statusbar-appmenu", "wayland-1", ""), "statusbar-appmenu-wayland-1");
        assert_eq!(file_name("statusbar-appmenu", "/run/user/1000/x/wayland-1", ""), "statusbar-appmenu-_run_user_1000_x_wayland-1");
    }

    #[test]
    fn default_is_todays_order() {
        assert_eq!(ids(&Layout::default()), ["apps", "workspaces", "workspace-buttons", "scratchpad", "title", "menu", "tray", "airdrop", "bluetooth", "network", "cpu", "memory", "messages", "signal", "mouse", "brightness", "theme", "volume", "weather", "clock", "notifications"]);
        assert!(Layout::default().hidden.is_empty());
        let [left, right] = Layout::default().visible();
        assert_eq!((left.last(), right.first()), (Some(&Item::Menu), Some(&Item::Tray)));
    }

    #[test]
    fn menu_item_comes_after_the_title() {
        assert_eq!(Item::from_id("menu"), Some(Item::Menu));
        assert_eq!(Item::Menu.name(), "App menu");
        let left = &Item::ALL[..Item::LEFT];
        assert_eq!(left[left.len() - 2..], [Item::Title, Item::Menu]);
    }

    #[test]
    fn a_layout_saved_before_the_menu_gets_it_once() {
        let old = Layout::default().to_json().replace("\"menu\",", "").replace(",\"menu\"", "");
        let l = Layout::parse(&old).unwrap();
        assert_eq!(l.order.iter().filter(|i| **i == Item::Menu).count(), 1);
        assert_eq!(l.order.len(), Item::ALL.len());
    }

    #[test]
    fn round_trip() {
        let mut l = Layout::default();
        l.move_past(Item::Cpu, Item::Clock);
        l.cross(Item::Volume);
        l.cross(Item::Apps);
        l.toggle(Item::Brightness);
        assert_eq!(Layout::parse(&l.to_json()), Some(l.clone()));
        l.toggle(Item::Brightness);
        assert!(l.hidden.is_empty());
        assert_eq!(l.visible().concat().len(), Item::ALL.len());
    }

    #[test]
    fn move_past_leaves_the_items_between_in_place() {
        let mut l = Layout::default();
        l.move_past(Item::Apps, Item::Title); // over the scratchpad, say with nothing in it
        assert_eq!(l.visible()[0], [Item::Workspaces, Item::Buttons, Item::Scratchpad, Item::Title, Item::Apps, Item::Menu]);
        l.move_past(Item::Apps, Item::Buttons);
        assert_eq!(l.visible()[0], [Item::Workspaces, Item::Apps, Item::Buttons, Item::Scratchpad, Item::Title, Item::Menu]);
        assert_eq!(l.visible()[1], Item::ALL[Item::LEFT..]);
    }

    #[test]
    fn cross_lands_at_the_end_nearest_the_middle() {
        let mut l = Layout::default();
        l.cross(Item::Clock);
        let [left, right] = l.visible();
        assert_eq!(&left[5..], [Item::Menu, Item::Clock]);
        assert!(!right.contains(&Item::Clock));
        l.cross(Item::Apps);
        let [left, right] = l.visible();
        assert_eq!((left[0], &right[..2]), (Item::Workspaces, &[Item::Apps, Item::Tray][..]));
        l.cross(Item::Apps);
        l.cross(Item::Clock);
        assert_eq!(l.visible().concat()[..8], [Item::Workspaces, Item::Buttons, Item::Scratchpad, Item::Title, Item::Menu, Item::Apps, Item::Clock, Item::Tray]);
        assert_eq!(l.order.len(), Item::ALL.len());
    }

    #[test]
    fn parse_repairs_the_order() {
        // Unknown and repeated ids go; ids the file doesn't name join the side they start on, at
        // its end nearest the middle. A file from before the left side could change has no "left".
        let l = Layout::parse(r#"{"right":["volume","bogus","cpu","volume",7],"hidden":["cpu","bogus"]}"#).unwrap();
        assert_eq!(l.order.len(), Item::ALL.len());
        assert_eq!(&ids(&l)[Item::ALL.len() - 2..], ["volume", "cpu"]);
        let [left, right] = l.visible();
        assert_eq!(left, Item::ALL[..Item::LEFT]);
        assert_eq!((right[0], right.last()), (Item::Tray, Some(&Item::Volume))); // CPU is hidden
        assert_eq!(l.hidden, HashSet::from([Item::Cpu]));
        // An item is on the side that names it; named twice, the left side has it.
        let l = Layout::parse(r#"{"left":["clock","title","clock"],"right":["apps","title","volume"]}"#).unwrap();
        let [left, right] = l.visible();
        assert_eq!(left, [Item::Clock, Item::Title, Item::Workspaces, Item::Buttons, Item::Scratchpad, Item::Menu]);
        assert_eq!((right[0], &right[right.len() - 2..]), (Item::Tray, &[Item::Apps, Item::Volume][..]));
        assert_eq!(l.order.len(), Item::ALL.len());
        // Wrong shapes fall back to the default order rather than failing.
        assert_eq!(Layout::parse(r#"{"right":"tray","hidden":3}"#), Some(Layout::default()));
        assert_eq!(Layout::parse("{}"), Some(Layout::default()));
        assert_eq!(Layout::parse("[1,2]"), None);
        assert_eq!(Layout::parse("not json"), None);
    }

    #[test]
    fn highlight_messages_round_trip() {
        for item in Item::ALL.into_iter().map(Some).chain([None]) {
            assert_eq!(parse_highlight(&highlight_line(item)), Some(item));
        }
        assert_eq!((highlight_line(Some(Item::Cpu)), highlight_line(None)), ("highlight cpu\n".into(), "highlight\n".into()));
        assert_eq!(parse_highlight("highlight no-such-item"), Some(None));
        assert_eq!(parse_highlight("something else"), None);
        assert_eq!(parse_highlight(""), None);
    }

    #[test]
    fn load_and_save() {
        let dir = std::env::temp_dir().join(format!("statusbar-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("sub/layout.json");
        assert_eq!(load(&file), None); // missing
        let mut l = Layout::default();
        l.toggle(Item::Volume);
        save(&file, &l).unwrap(); // creates sub/
        assert_eq!(load(&file), Some(l));
        assert_eq!(std::fs::read_dir(dir.join("sub")).unwrap().count(), 1); // no temporary file left
        std::fs::write(&file, "{ truncated").unwrap();
        assert_eq!(load(&file), None); // corrupt
        // A file where the directory should be: the save fails, it doesn't panic.
        std::fs::write(dir.join("blocker"), "").unwrap();
        assert!(save(&dir.join("blocker/layout.json"), &Layout::default()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
