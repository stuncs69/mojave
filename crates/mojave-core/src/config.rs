use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::phase::AppearanceMode;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub appearance: Appearance,
    pub tiling: Tiling,
    pub bar: Bar,
    pub notifications: Notifications,
    pub launcher: Launcher,
    pub power: Power,
    pub keybindings: Keybindings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub mode: AppearanceMode,
    pub transition_minutes: u32,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub ui_font: String,
    pub mono_font: String,
    pub font_size: f32,
    pub adaptive_wallpaper: bool,
    pub wallpaper: Option<PathBuf>,
    pub animations: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: AppearanceMode::Adaptive,
            transition_minutes: 40,
            latitude: None,
            longitude: None,
            ui_font: "IBM Plex Sans".into(),
            mono_font: "Iosevka".into(),
            font_size: 10.0,
            adaptive_wallpaper: true,
            wallpaper: None,
            animations: true,
        }
    }
}

impl Appearance {
    pub fn location(&self) -> Option<(f64, f64)> {
        Some((self.latitude?, self.longitude?))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tiling {
    pub workspaces: u32,
    pub window_gap: u32,
    pub border_width: u32,
    pub split_ratio: f32,
    pub corner_radius: u32,
    pub focus_follows_pointer: bool,
    pub gapless_monocle: bool,
}

impl Default for Tiling {
    fn default() -> Self {
        Self {
            workspaces: 5,
            window_gap: 8,
            border_width: 1,
            split_ratio: 0.52,
            corner_radius: 5,
            focus_follows_pointer: false,
            gapless_monocle: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub height: u32,
    pub show_seconds: bool,
    pub show_date: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self { height: 26, show_seconds: false, show_date: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub timeout_secs: u32,
    pub do_not_disturb: bool,
    pub max_visible: u32,
    pub history_limit: u32,
}

impl Default for Notifications {
    fn default() -> Self {
        Self { timeout_secs: 5, do_not_disturb: false, max_visible: 3, history_limit: 100 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launcher {
    pub terminal: String,
    pub max_results: u32,
}

impl Default for Launcher {
    fn default() -> Self {
        Self { terminal: "xterm".into(), max_results: 8 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PowerProfile {
    Saver,
    #[default]
    Balanced,
    Performance,
}

impl PowerProfile {
    pub const ALL: [PowerProfile; 3] = [PowerProfile::Saver, PowerProfile::Balanced, PowerProfile::Performance];

    pub fn label(self) -> &'static str {
        match self {
            PowerProfile::Saver => "Saver",
            PowerProfile::Balanced => "Balanced",
            PowerProfile::Performance => "Performance",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    pub profile: PowerProfile,
    pub idle_lock_minutes: u32,
    pub idle_suspend_minutes: u32,
    pub low_battery_percent: u32,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            profile: PowerProfile::Balanced,
            idle_lock_minutes: 10,
            idle_suspend_minutes: 15,
            low_battery_percent: 15,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keybinding {
    pub chord: String,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "do", content = "arg")]
pub enum Action {
    Launcher,
    Terminal,
    ControlCenter,
    Notifications,
    Settings,
    Files,
    Monitor,
    Workspace(u32),
    MoveToWorkspace(u32),
    Focus(Direction),
    Swap(Direction),
    Close,
    ToggleMonocle,
    NextPhase,
    Logout,
    Lock,
    VolumeUp,
    VolumeDown,
    ToggleMute,
    BrightnessUp,
    BrightnessDown,
    MediaPlayPause,
    MediaNext,
    MediaPrevious,
    Screenshot(ScreenshotMode),
    Exec(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotMode {
    Screen,
    Window,
    Area,
}

impl ScreenshotMode {
    pub fn label(self) -> &'static str {
        match self {
            ScreenshotMode::Screen => "screen",
            ScreenshotMode::Window => "window",
            ScreenshotMode::Area => "area",
        }
    }
}

impl Action {
    pub fn label(&self) -> String {
        match self {
            Action::Launcher => "Open launcher".into(),
            Action::Terminal => "Open terminal".into(),
            Action::ControlCenter => "Toggle control center".into(),
            Action::Notifications => "Toggle notification history".into(),
            Action::Settings => "Open settings".into(),
            Action::Files => "Open files".into(),
            Action::Monitor => "Open monitor".into(),
            Action::Workspace(n) => format!("Go to workspace {n}"),
            Action::MoveToWorkspace(n) => format!("Move window to workspace {n}"),
            Action::Focus(d) => format!("Focus {}", d.label()),
            Action::Swap(d) => format!("Swap {}", d.label()),
            Action::Close => "Close window".into(),
            Action::ToggleMonocle => "Toggle monocle".into(),
            Action::NextPhase => "Next appearance phase".into(),
            Action::Logout => "Log out".into(),
            Action::Lock => "Lock screen".into(),
            Action::VolumeUp => "Raise volume".into(),
            Action::VolumeDown => "Lower volume".into(),
            Action::ToggleMute => "Mute or unmute".into(),
            Action::BrightnessUp => "Raise brightness".into(),
            Action::BrightnessDown => "Lower brightness".into(),
            Action::MediaPlayPause => "Play or pause media".into(),
            Action::MediaNext => "Next track".into(),
            Action::MediaPrevious => "Previous track".into(),
            Action::Screenshot(mode) => format!("Screenshot of the {}", mode.label()),
            Action::Exec(cmd) => format!("Run `{cmd}`"),
        }
    }

    pub fn runs_in_daemon(&self) -> bool {
        matches!(
            self,
            Action::Lock
                | Action::VolumeUp
                | Action::VolumeDown
                | Action::ToggleMute
                | Action::BrightnessUp
                | Action::BrightnessDown
                | Action::MediaPlayPause
                | Action::MediaNext
                | Action::MediaPrevious
                | Action::Screenshot(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    West,
    South,
    North,
    East,
}

impl Direction {
    pub fn label(self) -> &'static str {
        match self {
            Direction::West => "left",
            Direction::South => "down",
            Direction::North => "up",
            Direction::East => "right",
        }
    }

    pub fn bspc(self) -> &'static str {
        match self {
            Direction::West => "west",
            Direction::South => "south",
            Direction::North => "north",
            Direction::East => "east",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Keybindings(pub Vec<Keybinding>);

impl Default for Keybindings {
    fn default() -> Self {
        use Action::*;
        let mut v = vec![
            kb("super + Return", Terminal),
            kb("super + space", Launcher),
            kb("super + c", ControlCenter),
            kb("super + n", Notifications),
            kb("super + comma", Settings),
            kb("super + e", Files),
            kb("super + m", Monitor),
            kb("super + q", Close),
            kb("super + f", ToggleMonocle),
            kb("super + p", NextPhase),
        ];
        for (key, dir) in
            [("h", Direction::West), ("j", Direction::South), ("k", Direction::North), ("l", Direction::East)]
        {
            v.push(kb(&format!("super + {key}"), Focus(dir)));
            v.push(kb(&format!("super + shift + {key}"), Swap(dir)));
        }
        for n in 1..=5 {
            v.push(kb(&format!("super + {n}"), Workspace(n)));
            v.push(kb(&format!("super + shift + {n}"), MoveToWorkspace(n)));
        }
        v.extend([
            kb("super + Escape", Lock),
            kb("XF86AudioRaiseVolume", VolumeUp),
            kb("XF86AudioLowerVolume", VolumeDown),
            kb("XF86AudioMute", ToggleMute),
            kb("XF86MonBrightnessUp", BrightnessUp),
            kb("XF86MonBrightnessDown", BrightnessDown),
            kb("XF86AudioPlay", MediaPlayPause),
            kb("XF86AudioNext", MediaNext),
            kb("XF86AudioPrev", MediaPrevious),
            kb("Print", Screenshot(ScreenshotMode::Screen)),
            kb("alt + Print", Screenshot(ScreenshotMode::Window)),
            kb("shift + Print", Screenshot(ScreenshotMode::Area)),
            kb("super + shift + s", Screenshot(ScreenshotMode::Area)),
        ]);
        Keybindings(v)
    }
}

fn kb(chord: &str, action: Action) -> Keybinding {
    Keybinding { chord: chord.into(), action }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Parse(String),
    Key(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "config I/O: {e}"),
            ConfigError::Parse(e) => write!(f, "config parse: {e}"),
            ConfigError::Key(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<io::Error> for ConfigError {
    fn from(e: io::Error) -> Self {
        ConfigError::Io(e)
    }
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("config serializes")
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, self.to_toml())?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn get_key(&self, key: &str) -> Result<String, ConfigError> {
        let root = toml::Value::try_from(self).map_err(|e| ConfigError::Parse(e.to_string()))?;
        let mut cur = &root;
        for part in key.split('.').filter(|p| !p.is_empty()) {
            cur = cur.get(part).ok_or_else(|| ConfigError::Key(format!("unknown key `{key}`")))?;
        }
        Ok(match cur {
            toml::Value::String(s) => s.clone(),
            toml::Value::Table(t) => toml::to_string_pretty(t).unwrap_or_default(),
            other => other.to_string(),
        })
    }

    pub fn set_key(&mut self, key: &str, value: &str) -> Result<(), ConfigError> {
        let mut root = toml::Value::try_from(&*self).map_err(|e| ConfigError::Parse(e.to_string()))?;
        let parts: Vec<&str> = key.split('.').filter(|p| !p.is_empty()).collect();
        let (last, path) = parts.split_last().ok_or_else(|| ConfigError::Key("empty key".into()))?;
        let mut cur = &mut root;
        for part in path {
            cur = cur
                .get_mut(*part)
                .filter(|v| v.is_table())
                .ok_or_else(|| ConfigError::Key(format!("unknown key `{key}`")))?;
        }
        let table = cur.as_table_mut().expect("checked table");
        let known = table.contains_key(*last)
            || matches!(*last, "latitude" | "longitude" | "wallpaper") && path == ["appearance"];
        if !known {
            return Err(ConfigError::Key(format!("unknown key `{key}`")));
        }
        let parsed = toml::from_str::<toml::Table>(&format!("v = {value}"))
            .ok()
            .and_then(|mut t| t.remove("v"))
            .unwrap_or_else(|| toml::Value::String(value.to_string()));
        table.insert((*last).to_string(), parsed);
        *self = root
            .try_into()
            .map_err(|e: toml::de::Error| ConfigError::Key(format!("invalid value for `{key}`: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phase::Phase;

    #[test]
    fn partial_file_uses_defaults() {
        let c = Config::from_toml("[tiling]\nwindow_gap = 12\n").unwrap();
        assert_eq!(c.tiling.window_gap, 12);
        assert_eq!(c.tiling.border_width, 1);
        assert_eq!(c.appearance.mode, AppearanceMode::Adaptive);
        assert!(!c.keybindings.0.is_empty());
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.appearance.mode = AppearanceMode::Fixed(Phase::Dusk);
        c.appearance.latitude = Some(35.0);
        assert_eq!(Config::from_toml(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn set_key_type_checks() {
        let mut c = Config::default();
        c.set_key("tiling.window_gap", "14").unwrap();
        assert_eq!(c.tiling.window_gap, 14);
        c.set_key("appearance.mode", "night").unwrap();
        assert_eq!(c.appearance.mode, AppearanceMode::Fixed(Phase::Night));
        c.set_key("appearance.latitude", "34.9").unwrap();
        assert_eq!(c.appearance.latitude, Some(34.9));
        assert!(c.set_key("tiling.window_gap", "wide").is_err());
        assert!(c.set_key("appearance.mode", "noon").is_err());
        assert!(c.set_key("tiling.nope", "1").is_err());
        assert_eq!(c.get_key("tiling.window_gap").unwrap(), "14");
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("mojave-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = Config::default();
        c.bar.show_seconds = true;
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
        fs::remove_dir_all(dir).unwrap();
    }
}
