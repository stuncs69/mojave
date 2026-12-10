use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HostInfo {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub machine: String,
    pub cpu_model: String,
    pub cpu_threads: u32,
    pub memory_total: u64,
    pub simulated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DiskInfo {
    pub mount: String,
    pub filesystem: String,
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SystemSample {
    pub cpu_total: f32,
    pub cpu_cores: Vec<f32>,
    pub cpu_freq_mhz: Option<u32>,
    pub memory_used: u64,
    pub memory_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub load: [f32; 3],
    pub uptime_secs: u64,
    pub net_rx_bps: u64,
    pub net_tx_bps: u64,
    pub temperature_c: Option<f32>,
    pub disks: Vec<DiskInfo>,
}

impl SystemSample {
    pub fn memory_fraction(&self) -> f32 {
        if self.memory_total == 0 { 0.0 } else { self.memory_used as f32 / self.memory_total as f32 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub user: Option<String>,
    pub cpu: f32,
    pub memory: u64,
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BatteryState {
    Charging,
    Discharging,
    Full,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BatteryInfo {
    pub percent: f32,
    pub state: BatteryState,
    pub minutes_remaining: Option<u32>,
    pub ac_online: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AudioState {
    pub volume: f32,
    pub muted: bool,
    pub device: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    Wifi,
    Ethernet,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub kind: LinkKind,
    pub interface: String,
    pub name: String,
    pub signal: Option<u8>,
    pub address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NetworkState {
    pub wifi_enabled: bool,
    pub link: Option<Link>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WifiSecurity {
    #[default]
    Open,
    Owe,
    Wep,
    Psk,
    Sae,
    PskSae,
    Enterprise,
}

impl WifiSecurity {
    pub fn needs_password(self) -> bool {
        matches!(self, Self::Psk | Self::Sae | Self::PskSae)
    }

    pub fn unsupported(self) -> Option<&'static str> {
        match self {
            Self::Wep => Some("uses WEP, which is insecure and not supported. Switch the router to WPA2 or WPA3."),
            Self::Enterprise => {
                Some("is a WPA Enterprise (802.1X) network. Add it to /etc/wpa_supplicant.conf to use it.")
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    #[serde(default)]
    pub security: WifiSecurity,
    pub connected: bool,
    #[serde(default)]
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub index: u32,
    pub name: String,
    pub occupied: bool,
    pub focused: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    pub exec: String,
    pub icon: Option<String>,
    pub keywords: Vec<String>,
    pub categories: Vec<String>,
    pub terminal: bool,
    #[serde(default)]
    pub mime_types: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Display for Resolution {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl std::str::FromStr for Resolution {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let (w, h) = s.split_once('x').unwrap_or_default();
        match (w.parse(), h.parse()) {
            (Ok(width), Ok(height)) if width > 0 && height > 0 => Ok(Resolution { width, height }),
            _ => Err(format!("`{s}` is not a resolution like 1920x1080")),
        }
    }
}

impl TryFrom<String> for Resolution {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Resolution> for String {
    fn from(r: Resolution) -> String {
        r.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Geometry {
    pub fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    pub fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.x <= x && i64::from(x) < self.right() && self.y <= y && i64::from(y) < self.bottom()
    }

    pub fn overlaps_horizontally(&self, other: &Geometry) -> bool {
        i64::from(self.x) < other.right() && i64::from(other.x) < self.right()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Monitor {
    pub name: String,
    pub primary: bool,
    pub geometry: Geometry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    pub monitors: Vec<Monitor>,
}

impl Screen {
    pub fn single(width: u32, height: u32) -> Screen {
        let geometry = Geometry { x: 0, y: 0, width, height };
        Screen { width, height, monitors: vec![Monitor { name: String::new(), primary: true, geometry }] }
    }

    pub fn primary(&self) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.primary).or(self.monitors.first())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputMode {
    pub size: Resolution,
    pub current: bool,
    pub preferred: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub connected: bool,
    pub primary: bool,
    pub geometry: Option<Geometry>,
    pub modes: Vec<OutputMode>,
}

impl OutputInfo {
    pub fn enabled(&self) -> bool {
        self.geometry.is_some()
    }

    pub fn preferred(&self) -> Option<Resolution> {
        self.modes.iter().find(|m| m.preferred).or(self.modes.first()).map(|m| m.size)
    }

    pub fn current(&self) -> Option<Resolution> {
        self.modes.iter().find(|m| m.current).map(|m| m.size)
    }

    pub fn has_mode(&self, size: Resolution) -> bool {
        self.modes.iter().any(|m| m.size == size)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PointerFeatures {
    pub tap_to_click: bool,
    pub natural_scrolling: bool,
    pub pointer_speed: bool,
    pub disable_while_typing: bool,
}

impl PointerFeatures {
    pub fn any(self) -> bool {
        self.tap_to_click || self.natural_scrolling || self.pointer_speed || self.disable_while_typing
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PointerDevice {
    pub id: u32,
    pub name: String,
    pub touchpad: bool,
    pub features: PointerFeatures,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AudioOutput {
    pub id: String,
    pub name: String,
    pub default: bool,
}

pub const MIN_BRIGHTNESS: f32 = 0.05;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WindowInfo {
    pub id: u64,
    pub desktop: u32,
    pub title: String,
    pub class: String,
    pub focused: bool,
    pub recency: u32,
}
