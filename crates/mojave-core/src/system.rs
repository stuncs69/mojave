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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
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
}
