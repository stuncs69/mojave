use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mojave_core::config::{PowerProfile, ScreenshotMode};
use mojave_core::system::{
    AppEntry, AudioState, BatteryInfo, HostInfo, NetworkState, ProcessInfo, SystemSample, WifiNetwork, WorkspaceInfo,
};
use mojave_core::time::LocalTime;

pub mod clock;
pub mod mock;

#[derive(Debug)]
pub enum PlatformError {
    Unsupported(&'static str),
    Command(String),
    Io(std::io::Error),
    Cancelled,
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlatformError::Unsupported(what) => write!(f, "{what} is not supported on this platform"),
            PlatformError::Command(msg) => f.write_str(msg),
            PlatformError::Io(e) => write!(f, "{e}"),
            PlatformError::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for PlatformError {}

impl From<std::io::Error> for PlatformError {
    fn from(e: std::io::Error) -> Self {
        PlatformError::Io(e)
    }
}

pub type Result<T, E = PlatformError> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Terminate,
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAction {
    Lock,
    Suspend,
    Logout,
    Reboot,
    PowerOff,
}

impl SessionAction {
    pub fn label(self) -> &'static str {
        match self {
            SessionAction::Lock => "Lock",
            SessionAction::Suspend => "Suspend",
            SessionAction::Logout => "Log out",
            SessionAction::Reboot => "Restart",
            SessionAction::PowerOff => "Shut down",
        }
    }
}

pub trait SystemMonitor: Send + Sync {
    fn host(&self) -> HostInfo;

    fn sample(&self) -> SystemSample;

    fn processes(&self, limit: usize) -> Vec<ProcessInfo>;
    fn signal(&self, pid: u32, signal: Signal) -> Result<()>;
}

pub trait Power: Send + Sync {
    fn battery(&self) -> Option<BatteryInfo>;
    fn profile(&self) -> PowerProfile;
    fn set_profile(&self, profile: PowerProfile) -> Result<()>;
    fn session(&self, action: SessionAction) -> Result<()>;
}

pub trait Audio: Send + Sync {
    fn state(&self) -> AudioState;
    fn set_volume(&self, volume: f32) -> Result<()>;
    fn set_muted(&self, muted: bool) -> Result<()>;
}

pub trait Display: Send + Sync {
    fn brightness(&self) -> Option<f32>;
    fn set_brightness(&self, value: f32) -> Result<()>;

    fn set_wallpaper(&self, path: &Path) -> Result<()>;

    fn screenshot(&self, _mode: ScreenshotMode, _path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported("screenshots"))
    }

    fn idle_time(&self) -> Option<Duration> {
        None
    }
}

pub trait Network: Send + Sync {
    fn state(&self) -> NetworkState;
    fn scan(&self) -> Vec<WifiNetwork>;
    fn set_wifi_enabled(&self, enabled: bool) -> Result<()>;
    fn connect(&self, ssid: &str, passphrase: Option<&str>) -> Result<()>;
}

pub trait WindowManager: Send + Sync {
    fn workspaces(&self) -> Result<Vec<WorkspaceInfo>>;
    fn focus_workspace(&self, index: u32) -> Result<()>;

    fn watch(&self, on_change: &mut dyn FnMut(Vec<WorkspaceInfo>)) -> Result<()>;

    fn set_border_colors(&self, normal: &str, focused: &str) -> Result<()>;
}

pub trait Apps: Send + Sync {
    fn applications(&self) -> Vec<AppEntry>;
    fn launch(&self, app: &AppEntry) -> Result<()>;

    fn open(&self, target: &Path) -> Result<()>;
}

#[derive(Clone)]
pub struct Platform {
    pub name: &'static str,
    pub system: Arc<dyn SystemMonitor>,
    pub power: Arc<dyn Power>,
    pub audio: Arc<dyn Audio>,
    pub display: Arc<dyn Display>,
    pub network: Arc<dyn Network>,
    pub wm: Arc<dyn WindowManager>,
    pub apps: Arc<dyn Apps>,
}

impl Platform {
    pub fn mock() -> Self {
        mock::platform()
    }

    pub fn native() -> Self {
        #[cfg(target_os = "macos")]
        return macos::platform();
        #[cfg(target_os = "freebsd")]
        return freebsd::platform();
        #[allow(unreachable_code)]
        mock::platform()
    }

    pub fn now() -> LocalTime {
        clock::now()
    }
}

impl fmt::Debug for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Platform").field("name", &self.name).finish_non_exhaustive()
    }
}

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "freebsd")]
pub mod freebsd;

#[cfg(unix)]
pub mod bspwm;

pub mod desktop_entry;

#[cfg(unix)]
mod cmd;

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod sysctl;

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod sysinfo_monitor;

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod ifconfig;

#[cfg(any(target_os = "freebsd", test))]
mod freebsd_parse;

#[cfg(target_os = "freebsd")]
mod x11;

#[cfg(target_os = "freebsd")]
mod wpa_ctrl;
