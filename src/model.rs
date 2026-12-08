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

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SwayState {
    pub workspaces: Vec<Workspace>,
    pub mode: String,
    pub title: Option<String>,
    pub scratch: Vec<ScratchWin>,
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

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BarState {
    pub sway: SwayState,
    pub cpu: Option<u8>,
    pub mem: Option<Mem>,
    pub net: Vec<Net>,
    pub volume: Option<Volume>,
    pub brightness: Option<u32>,
    pub weather: Option<Weather>,
    pub clock: (String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Sway(SwayState),
    /// `None`: /proc unreadable, hide the item.
    Cpu(Option<u8>),
    Mem(Option<Mem>),
    Net(Vec<Net>),
    Volume(Option<Volume>),
    /// Percent; `None`: no DDC/CI monitor, hide the item.
    Brightness(Option<u32>),
    /// `None`: weatherd missing, or no place set.
    Weather(Option<Weather>),
    Tick,
    /// A loaded app icon at bar and preview size (None if none was found), from the icon loader.
    Icon(String, Option<egui::ColorImage>, Option<egui::ColorImage>),
}
