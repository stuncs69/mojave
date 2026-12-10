mod damage;

pub use damage::{Damage, merge_damage};

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mojave_core::config::{Displays, PowerProfile, ScreenshotMode};
use mojave_core::system::{
    AppEntry, AudioOutput, AudioState, BatteryInfo, Geometry, HostInfo, NetworkState, OutputInfo, PointerDevice,
    ProcessInfo, Screen, SystemSample, WifiNetwork, WindowInfo, WorkspaceInfo,
};
use mojave_core::time::LocalTime;

pub mod clock;
pub mod layout;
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

    fn outputs(&self) -> Result<Vec<AudioOutput>> {
        Err(PlatformError::Unsupported("choosing the audio output"))
    }

    fn set_output(&self, _id: &str) -> Result<()> {
        Err(PlatformError::Unsupported("choosing the audio output"))
    }
}

pub trait RootCanvas: Send {
    fn present(&mut self, width: u32, height: u32, rgba: &[u8], damage: &[Damage]) -> Result<()>;
}

pub trait Display: Send + Sync {
    fn brightness(&self) -> Option<f32>;
    fn set_brightness(&self, value: f32) -> Result<()>;

    fn screen(&self) -> Result<Screen> {
        Err(PlatformError::Unsupported("screen geometry"))
    }

    fn root_canvas(&self) -> Result<Box<dyn RootCanvas>> {
        Err(PlatformError::Unsupported("drawing the desktop background"))
    }

    fn screen_saver_active(&self) -> Option<bool> {
        None
    }

    fn watch_screen(&self, _on_change: &mut dyn FnMut()) -> Result<()> {
        Err(PlatformError::Unsupported("screen change events"))
    }

    fn screenshot(&self, _mode: ScreenshotMode, _path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported("screenshots"))
    }

    fn idle_time(&self) -> Option<Duration> {
        None
    }

    fn outputs(&self, _probe: bool) -> Result<Vec<OutputInfo>> {
        Err(PlatformError::Unsupported("display configuration"))
    }

    fn apply_outputs(&self, _config: &Displays) -> Result<()> {
        Err(PlatformError::Unsupported("display configuration"))
    }
}

pub trait Input: Send + Sync {
    fn pointers(&self) -> Result<Vec<PointerDevice>> {
        Err(PlatformError::Unsupported("pointer settings"))
    }

    fn apply(&self, _config: &mojave_core::config::Input) -> Result<()> {
        Err(PlatformError::Unsupported("pointer settings"))
    }
}

pub trait Network: Send + Sync {
    fn state(&self) -> NetworkState;
    fn scan(&self) -> Vec<WifiNetwork>;
    fn set_wifi_enabled(&self, enabled: bool) -> Result<()>;
    fn connect(&self, ssid: &str, passphrase: Option<&str>) -> Result<()>;
    fn forget(&self, ssid: &str) -> Result<()>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum WmEvent {
    Workspaces(Vec<WorkspaceInfo>),
    Windows,
}

pub trait WindowManager: Send + Sync {
    fn workspaces(&self) -> Result<Vec<WorkspaceInfo>>;
    fn focus_workspace(&self, index: u32) -> Result<()>;

    fn watch(&self, on_change: &mut dyn FnMut(WmEvent)) -> Result<()>;

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        Err(PlatformError::Unsupported("window list"))
    }

    fn focus_window(&self, _id: u64) -> Result<()> {
        Err(PlatformError::Unsupported("window list"))
    }

    fn reserve_top(&self, _monitor: Geometry, _height: u32) -> Result<()> {
        Err(PlatformError::Unsupported("bar placement"))
    }

    fn set_border_colors(&self, normal: &str, focused: &str) -> Result<()>;

    fn arrange_monitors(&self, _monitors: &[String], _workspaces: u32) -> Result<()> {
        Err(PlatformError::Unsupported("monitor arrangement"))
    }
}

pub trait Apps: Send + Sync {
    fn applications(&self) -> Vec<AppEntry>;
    fn launch(&self, app: &AppEntry) -> Result<()>;

    fn open(&self, target: &Path) -> Result<()>;
}

pub trait Media: Send + Sync {
    fn volumes(&self) -> Result<Vec<media::Volume>> {
        Ok(Vec::new())
    }

    fn eject(&self, _volume: &media::Volume) -> Result<()> {
        Err(PlatformError::Unsupported("ejecting media"))
    }
}

pub trait DefaultApps: Send + Sync {
    fn handlers(&self) -> Vec<AppEntry> {
        Vec::new()
    }

    fn defaults(&self) -> Result<mime_apps::Defaults> {
        Err(PlatformError::Unsupported("default apps"))
    }

    fn set_defaults(&self, _changes: &[(&str, Option<&str>)]) -> Result<()> {
        Err(PlatformError::Unsupported("default apps"))
    }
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
    pub input: Arc<dyn Input>,
    pub media: Arc<dyn Media>,
    pub default_apps: Arc<dyn DefaultApps>,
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
pub mod media;
pub mod mime_apps;

#[cfg(unix)]
mod cmd;

#[cfg(unix)]
pub mod screenlock;

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod sysctl;

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod sysinfo_monitor;

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod ifconfig;

#[cfg(any(target_os = "freebsd", test))]
mod freebsd_parse;

#[cfg(unix)]
pub mod x11;

#[cfg(any(target_os = "freebsd", test))]
#[cfg_attr(not(target_os = "freebsd"), allow(dead_code))]
mod xtitle;

#[cfg(target_os = "freebsd")]
mod wpa_ctrl;

#[cfg(any(target_os = "freebsd", test))]
mod xrandr;

#[cfg(any(target_os = "freebsd", test))]
mod xinput;
