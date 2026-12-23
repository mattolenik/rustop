//! The right side's item order and visibility, and the JSON file that keeps them.

use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item { Tray, Airdrop, Bluetooth, Network, Cpu, Memory, Messages, Signal, Mouse, Brightness, Theme, Volume, Weather, Clock, Power, Notifications }

impl Item {
    /// Default order, left to right.
    pub const ALL: [Item; 16] = [
        Item::Tray, Item::Airdrop, Item::Bluetooth, Item::Network, Item::Cpu, Item::Memory,
        Item::Messages, Item::Signal, Item::Mouse, Item::Brightness, Item::Theme, Item::Volume, Item::Weather, Item::Clock, Item::Power, Item::Notifications,
    ];

    pub fn id(self) -> &'static str {
        match self {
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
            Item::Power => "power",
            Item::Notifications => "notifications",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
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
            Item::Power => "Power",
            Item::Notifications => "Notifications",
        }
    }

    fn from_id(id: &str) -> Option<Item> {
        Item::ALL.into_iter().find(|i| i.id() == id)
    }
}

/// `order` always holds every item, each once.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout { pub order: Vec<Item>, pub hidden: HashSet<Item> }

impl Default for Layout {
    fn default() -> Self {
        Layout { order: Item::ALL.to_vec(), hidden: HashSet::new() }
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
        let mut order: Vec<Item> = Vec::new();
        for i in items("right") {
            if !order.contains(&i) { order.push(i); }
        }
        let mut full: Vec<Item> = Item::ALL.into_iter().filter(|i| !order.contains(i)).collect();
        full.extend(order);
        Some(Layout { order: full, hidden: items("hidden").into_iter().collect() })
    }

    pub fn to_json(&self) -> String {
        let right: Vec<_> = self.order.iter().map(|i| i.id()).collect();
        let hidden: Vec<_> = self.order.iter().filter(|i| self.hidden.contains(i)).map(|i| i.id()).collect();
        json!({ "right": right, "hidden": hidden }).to_string()
    }

    pub fn visible(&self) -> impl Iterator<Item = Item> + '_ {
        self.order.iter().copied().filter(|i| !self.hidden.contains(i))
    }

    pub fn toggle(&mut self, item: Item) {
        if !self.hidden.remove(&item) { self.hidden.insert(item); }
    }

    pub fn swap(&mut self, a: Item, b: Item) {
        let (Some(x), Some(y)) = (self.order.iter().position(|&i| i == a), self.order.iter().position(|&i| i == b)) else { return };
        self.order.swap(x, y);
    }
}

/// `$STATUSBAR_LAYOUT` if set (test hook), else `$XDG_CONFIG_HOME/statusbar/layout.json`,
/// else `$HOME/.config/statusbar/layout.json`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("STATUSBAR_LAYOUT") { return p.into(); }
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(x) => PathBuf::from(x),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
    };
    base.join("statusbar/layout.json")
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

/// Creates the directory, writes `<path>.tmp` beside it, renames into place.
pub fn save(path: &Path, l: &Layout) -> std::io::Result<()> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, l.to_json())?;
    std::fs::rename(&tmp, path)
}

/// The right side's layout and its edit state, owned by main.
#[derive(Debug, Default)]
pub struct Arrange { pub layout: Layout, pub on: bool, pub drag: Option<Drag> }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    pub item: Item,
    /// Pointer x minus the item's left edge at the press.
    pub grab: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(l: &Layout) -> Vec<&'static str> { l.order.iter().map(|i| i.id()).collect() }

    #[test]
    fn default_is_todays_order() {
        assert_eq!(ids(&Layout::default()), ["tray", "airdrop", "bluetooth", "network", "cpu", "memory", "messages", "signal", "mouse", "brightness", "theme", "volume", "weather", "clock", "power", "notifications"]);
        assert!(Layout::default().hidden.is_empty());
    }

    #[test]
    fn round_trip() {
        let mut l = Layout::default();
        l.swap(Item::Cpu, Item::Clock);
        l.toggle(Item::Brightness);
        assert_eq!(Layout::parse(&l.to_json()), Some(l.clone()));
        l.toggle(Item::Brightness);
        assert!(l.hidden.is_empty());
        assert_eq!(l.visible().count(), Item::ALL.len());
    }

    #[test]
    fn parse_repairs_the_order() {
        // Unknown and repeated ids go; ids the file doesn't name are added at the left end.
        let l = Layout::parse(r#"{"right":["power","bogus","cpu","power",7],"hidden":["cpu","bogus"]}"#).unwrap();
        assert_eq!(l.order.len(), Item::ALL.len());
        assert_eq!(&ids(&l)[Item::ALL.len() - 2..], ["power", "cpu"]);
        assert_eq!(ids(&l)[0], "tray");
        assert_eq!(l.hidden, HashSet::from([Item::Cpu]));
        // Wrong shapes fall back to the default order rather than failing.
        assert_eq!(Layout::parse(r#"{"right":"tray","hidden":3}"#), Some(Layout::default()));
        assert_eq!(Layout::parse("{}"), Some(Layout::default()));
        assert_eq!(Layout::parse("[1,2]"), None);
        assert_eq!(Layout::parse("not json"), None);
    }

    #[test]
    fn load_and_save() {
        let dir = std::env::temp_dir().join(format!("statusbar-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("sub/layout.json");
        assert_eq!(load(&file), None); // missing
        let mut l = Layout::default();
        l.toggle(Item::Power);
        save(&file, &l).unwrap(); // creates sub/
        assert_eq!(load(&file), Some(l));
        assert!(!dir.join("sub/layout.json.tmp").exists());
        std::fs::write(&file, "{ truncated").unwrap();
        assert_eq!(load(&file), None); // corrupt
        // A file where the directory should be: the save fails, it doesn't panic.
        std::fs::write(dir.join("blocker"), "").unwrap();
        assert!(save(&dir.join("blocker/layout.json"), &Layout::default()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
