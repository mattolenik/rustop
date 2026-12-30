//! Shared state types every module fills in (no logic).

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Workspace {
    pub name: String,
    pub focused: bool,
    pub visible: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScratchWin {
    pub con_id: i64,
    pub app_id: String,
    pub title: String,
    pub shown: bool,
    pub ft_ident: Option<String>,
}

/// Where an app serves its menu bar over D-Bus.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuAddr {
    pub service: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Focus {
    /// A workspace has the focus, or would get it back from a layer surface that holds the keyboard.
    #[default]
    Nothing,
    /// A layer surface holds the keyboard (the bar's own menu, rearranging) and a window waits behind it.
    Elsewhere,
    /// `xid`: the X11 window id, for an xwayland window only.
    Window { con_id: i64, menu: Option<MenuAddr>, xid: Option<u32> },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SwayState {
    pub workspaces: Vec<Workspace>,
    pub mode: String,
    pub title: Option<String>,
    pub scratch: Vec<ScratchWin>,
    /// A window on a visible workspace is fullscreen (the night light pauses for it).
    pub fullscreen: bool,
    /// The brightness-panel popup is open (it writes DDC too).
    pub brightness_panel: bool,
    /// The x and width of each of the bar's popups that hangs from it.
    pub popup_tops: Vec<(i32, i32)>,
    pub focus: Focus,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mem {
    pub used_gib: f32,
    pub total_gib: f32,
    pub swap_used_gib: f32,
    pub swap_total_gib: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Net {
    Wifi { ssid: String, signal: u8 },
    WifiOffline,
    Wired,
    #[default]
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Volume {
    pub percent: u32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub temp_f: i32,
    pub code: u8,
    pub is_day: bool,
    pub fetched: i64,
    pub outlook: Option<Outlook>,
}

/// Precipitation outlook from weatherd: `at` is when it ends (ongoing) or starts (upcoming).
#[derive(Debug, Clone, PartialEq)]
pub struct Outlook {
    pub ongoing: bool,
    pub status: String,
    pub at: i64,
}

/// A StatusNotifierItem shown in the tray; `addr` is its D-Bus address, its icon is `Update::Icon("tray:<addr>")`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrayItem {
    pub addr: String,
    pub title: String,
    /// Left click opens the menu instead of activating.
    pub is_menu: bool,
    pub has_menu: bool,
    pub menu: Vec<TrayEntry>,
}

/// One row of a tray's or an app's menu, submenus flattened in order with their `depth`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrayEntry {
    pub id: i32,
    pub label: String,
    pub depth: u8,
    pub enabled: bool,
    pub separator: bool,
    /// A submenu's title row: not clickable, its children follow at `depth + 1`.
    pub header: bool,
    /// Checkmark or radio state.
    pub checked: Option<bool>,
    /// "" for none; app menus only.
    pub shortcut: String,
    /// Some: a submenu's row that opens in place; None: any other row.
    pub open: Option<bool>,
}

/// Bluetooth's rfkill block: On = not blocked. Whether BlueZ is ready is the panel's business.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Bt {
    /// No Bluetooth rfkill entry.
    #[default]
    Hidden,
    Off,
    On,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BarState {
    pub sway: SwayState,
    pub cpu: Option<u8>,
    pub mem: Option<Mem>,
    pub net: Vec<Net>,
    pub bt: Bt,
    pub volume: Option<Volume>,
    pub brightness: Option<u32>,
    pub weather: Option<Weather>,
    pub clock: (String, String),
    pub tray: Vec<TrayItem>,
    /// The focused app's top-level menus; their `addr` is `appmenu:<id>`.
    pub appmenu: Vec<TrayItem>,
    /// Notification count and do-not-disturb, from ~/widgets/rustop/notifications; `None` until it answers.
    pub notifications: Option<(u32, bool)>,
    /// The item the settings app has the pointer on, drawn on a lit background.
    pub highlight: Option<crate::layout::Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Sway(SwayState),
    /// `None`: /proc unreadable, hide the item.
    Cpu(Option<u8>),
    Mem(Option<Mem>),
    Net(Vec<Net>),
    Bluetooth(Bt),
    Volume(Option<Volume>),
    /// Percent; `None`: no DDC/CI monitor answered, the item shows `--`.
    Brightness(Option<u32>),
    /// `None`: weatherd missing, or no place set.
    Weather(Option<Weather>),
    Tick,
    Tray(Vec<TrayItem>),
    AppMenu(Vec<TrayItem>),
    Notifications(Option<(u32, bool)>),
    /// A loaded app icon at bar and preview size (None if none was found), from the icon loader.
    Icon(String, Option<egui::ColorImage>, Option<egui::ColorImage>),
    /// From the bar itself: it gave back the keyboard.
    KeyboardReleased,
    /// The saved colour scheme changed.
    Theme,
    /// The layout file changed (the settings app shows, hides and moves items).
    Layout,
    /// The settings app's pointer is on this item's name, or left it.
    Highlight(Option<crate::layout::Item>),
}
