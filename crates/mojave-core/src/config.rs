use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::phase::AppearanceMode;
use crate::style::UiStyle;
use crate::system::Resolution;
use crate::wallpaper::{SceneId, WallpaperConfig, WallpaperSource};

pub const CONFIG_VERSION: u32 = 6;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    pub appearance: Appearance,
    pub wallpaper: WallpaperConfig,
    pub tiling: Tiling,
    pub bar: Bar,
    pub notifications: Notifications,
    pub launcher: Launcher,
    pub power: Power,
    pub displays: Displays,
    pub input: Input,
    pub keybindings: Keybindings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            appearance: Appearance::default(),
            wallpaper: WallpaperConfig::default(),
            tiling: Tiling::default(),
            bar: Bar::default(),
            notifications: Notifications::default(),
            launcher: Launcher::default(),
            power: Power::default(),
            displays: Displays::default(),
            input: Input::default(),
            keybindings: Keybindings::default(),
        }
    }
}

pub const DEFAULT_UI_FONT: &str = "IBM Plex Sans";

pub const MIN_BACKGROUND_OPACITY: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub style: UiStyle,
    pub mode: AppearanceMode,
    pub transition_minutes: u32,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub ui_font: String,
    pub mono_font: String,
    pub font_size: f32,
    pub animations: bool,
    pub renderer: Renderer,
    pub background_opacity: u32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            style: UiStyle::Modern,
            mode: AppearanceMode::Adaptive,
            transition_minutes: 40,
            latitude: None,
            longitude: None,
            ui_font: DEFAULT_UI_FONT.into(),
            mono_font: "Iosevka".into(),
            font_size: 10.0,
            animations: true,
            renderer: Renderer::Auto,
            background_opacity: 94,
        }
    }
}

impl Appearance {
    pub fn location(&self) -> Option<(f64, f64)> {
        Some((self.latitude?, self.longitude?))
    }

    pub fn background_alpha(&self) -> f32 {
        self.background_opacity.clamp(MIN_BACKGROUND_OPACITY, 100) as f32 / 100.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    #[default]
    Auto,
    Gl,
    Vulkan,
    Cairo,
}

impl Renderer {
    pub fn gsk_name(self) -> Option<&'static str> {
        match self {
            Renderer::Auto => None,
            Renderer::Gl => Some("ngl"),
            Renderer::Vulkan => Some("vulkan"),
            Renderer::Cairo => Some("cairo"),
        }
    }

    pub fn choose(self, env: Option<&str>, accelerated: impl FnOnce() -> bool) -> RendererChoice {
        if let Some(name) = self.gsk_name() {
            return RendererChoice::Configured(name);
        }
        if env.is_some_and(|v| !v.is_empty()) {
            RendererChoice::Environment
        } else if accelerated() {
            RendererChoice::GtkDefault
        } else {
            RendererChoice::Software
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererChoice {
    Configured(&'static str),
    Environment,
    GtkDefault,
    Software,
}

impl RendererChoice {
    pub fn gsk_renderer(self) -> Option<&'static str> {
        match self {
            RendererChoice::Configured(name) => Some(name),
            RendererChoice::Software => Some("cairo"),
            RendererChoice::Environment | RendererChoice::GtkDefault => None,
        }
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
            workspaces: 10,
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
        Self { terminal: "alacritty".into(), max_results: 8 }
    }
}

impl Launcher {
    pub fn terminal_command(&self) -> String {
        terminal_command(&self.terminal)
    }
}

pub fn terminal_command(terminal: &str) -> String {
    let terminal = terminal.trim();
    let (program, rest) = terminal.split_once(char::is_whitespace).unwrap_or((terminal, ""));
    let own_config = rest.split_whitespace().any(|w| w == "--config-file" || w.starts_with("--config-file="));
    if !(program == "alacritty" || program.ends_with("/alacritty")) || own_config {
        return terminal.to_string();
    }
    let path = paths::alacritty_config();
    let quoted = format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"));
    if rest.is_empty() {
        format!("{program} --config-file {quoted}")
    } else {
        format!("{program} --config-file {quoted} {rest}")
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Displays {
    pub outputs: BTreeMap<String, OutputConfig>,
}

impl Displays {
    pub fn output(&self, name: &str) -> OutputConfig {
        self.outputs.get(name).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub enabled: bool,
    pub mode: Option<Resolution>,
    pub placement: Placement,
    pub primary: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self { enabled: true, mode: None, placement: Placement::Right, primary: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    #[default]
    Right,
    Left,
    Above,
    Below,
    Mirror,
}

impl Placement {
    pub const ALL: [Placement; 5] =
        [Placement::Right, Placement::Left, Placement::Above, Placement::Below, Placement::Mirror];

    pub fn label(self) -> &'static str {
        match self {
            Placement::Right => "Right of primary",
            Placement::Left => "Left of primary",
            Placement::Above => "Above primary",
            Placement::Below => "Below primary",
            Placement::Mirror => "Mirror primary",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub tap_to_click: bool,
    pub natural_scrolling: bool,
    pub pointer_speed: f64,
    pub disable_while_typing: bool,
}

impl Default for Input {
    fn default() -> Self {
        Self { tap_to_click: true, natural_scrolling: false, pointer_speed: 0.0, disable_while_typing: true }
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
    Shortcuts,
    SwitchWindow,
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
            Action::Shortcuts => "Show keyboard shortcuts".into(),
            Action::SwitchWindow => "Switch windows".into(),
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
        const HJKL: [(&str, Direction); 4] =
            [("h", Direction::West), ("j", Direction::South), ("k", Direction::North), ("l", Direction::East)];
        let mut v = vec![
            kb("super + Return", Terminal),
            kb("super + d", Launcher),
            kb("super + space", ControlCenter),
            kb("super + n", Notifications),
            kb("super + shift + comma", Settings),
            kb("super + e", Files),
            kb("super + shift + Escape", Monitor),
            kb("super + q", Close),
            kb("super + m", ToggleMonocle),
            kb("super + shift + p", NextPhase),
            kb("super + slash", Shortcuts),
            kb("super + w", SwitchWindow),
        ];
        for (key, dir) in HJKL {
            v.push(kb(&format!("super + {key}"), Focus(dir)));
            v.push(kb(&format!("super + shift + {key}"), Swap(dir)));
        }
        for n in 1..=10 {
            let key = n % 10;
            v.push(kb(&format!("super + {key}"), Workspace(n)));
            v.push(kb(&format!("super + shift + {key}"), MoveToWorkspace(n)));
        }
        v.extend([
            kb("super + x", Lock),
            kb("super + alt + q", Logout),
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
        let exec = |chord: &str, cmd: &str| kb(chord, Exec(cmd.into()));
        v.extend([
            exec("super + Escape", "mojavectl generate sxhkd --write && pkill -USR1 -x sxhkd"),
            exec("super + alt + r", "bspc wm -r"),
            exec("super + shift + q", "bspc node -k"),
            exec("super + y", "bspc node newest.marked.local -n newest.!automatic.local"),
            exec("super + g", "bspc node -s biggest.window"),
            exec("super + t", "bspc node -t tiled"),
            exec("super + shift + t", "bspc node -t pseudo_tiled"),
            exec("super + s", "bspc node -t floating"),
            exec("super + f", "bspc node -t fullscreen"),
            exec("super + shift + space", "bspc node -t ~floating"),
            exec("super + ctrl + m", "bspc node -g marked"),
            exec("super + ctrl + x", "bspc node -g locked"),
            exec("super + ctrl + y", "bspc node -g sticky"),
            exec("super + ctrl + z", "bspc node -g private"),
            exec("super + p", "bspc node -f @parent"),
            exec("super + b", "bspc node -f @brother"),
            exec("super + comma", "bspc node -f @first"),
            exec("super + period", "bspc node -f @second"),
            exec("super + c", "bspc node -f next.local.!hidden.window"),
            exec("super + shift + c", "bspc node -f prev.local.!hidden.window"),
            exec("super + bracketleft", "bspc desktop -f prev.local"),
            exec("super + bracketright", "bspc desktop -f next.local"),
            exec("super + grave", "bspc node -f last"),
            exec("super + Tab", "bspc desktop -f last"),
            exec("super + o", "bspc wm -h off; bspc node older -f; bspc wm -h on"),
            exec("super + i", "bspc wm -h off; bspc node newer -f; bspc wm -h on"),
        ]);
        for (key, dir) in HJKL {
            v.push(exec(&format!("super + ctrl + {key}"), &format!("bspc node -p {}", dir.bspc())));
        }
        for n in 1..=9 {
            v.push(exec(&format!("super + ctrl + {n}"), &format!("bspc node -o 0.{n}")));
        }
        v.extend([
            exec("super + ctrl + space", "bspc node -p cancel"),
            exec("super + ctrl + shift + space", "bspc query -N -d | xargs -I id -n 1 bspc node id -p cancel"),
        ]);
        let resize = [
            ("h", "left -20 0", "right -20 0", "Left", "-20 0"),
            ("j", "bottom 0 20", "top 0 20", "Down", "0 20"),
            ("k", "top 0 -20", "bottom 0 -20", "Up", "0 -20"),
            ("l", "right 20 0", "left 20 0", "Right", "20 0"),
        ];
        for (key, expand, contract, arrow, step) in resize {
            v.push(exec(&format!("super + alt + {key}"), &format!("bspc node -z {expand}")));
            v.push(exec(&format!("super + alt + shift + {key}"), &format!("bspc node -z {contract}")));
            v.push(exec(&format!("super + {arrow}"), &format!("bspc node -v {step}")));
        }
        Keybindings(v)
    }
}

fn kb(chord: &str, action: Action) -> Keybinding {
    Keybinding { chord: chord.into(), action }
}

fn same_chord(a: &str, b: &str) -> bool {
    a.chars().filter(|c| !c.is_whitespace()).eq(b.chars().filter(|c| !c.is_whitespace()))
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
        let table: toml::Table = toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))?;
        let legacy = legacy_wallpaper(&table);
        let mut config: Self =
            toml::Value::Table(table).try_into().map_err(|e: toml::de::Error| ConfigError::Parse(e.to_string()))?;
        if let Some(source) = legacy {
            config.wallpaper.source = source;
        }
        config.migrate();
        Ok(config)
    }

    fn migrate(&mut self) {
        if self.version < 1 {
            self.add_default_bindings(Action::runs_in_daemon);
        }
        if self.version < 2 {
            self.add_default_bindings(|a| *a == Action::Shortcuts);
        }
        if self.version < 3 {
            self.add_default_bindings(|a| *a == Action::SwitchWindow);
        }
        if self.version < 5 && self.launcher.terminal.trim() == "xterm" {
            self.launcher.terminal = Launcher::default().terminal;
        }
        if self.version < 6 {
            self.add_default_bindings(|a| matches!(a, Action::Logout | Action::Exec(_)));
        }
        self.version = self.version.max(CONFIG_VERSION);
    }

    fn add_default_bindings(&mut self, pick: impl Fn(&Action) -> bool) {
        let bound = &self.keybindings.0;
        let added: Vec<Keybinding> = Keybindings::default()
            .0
            .into_iter()
            .filter(|kb| pick(&kb.action))
            .filter(|kb| !bound.iter().any(|b| b.action == kb.action || same_chord(&b.chord, &kb.chord)))
            .collect();
        self.keybindings.0.extend(added);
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
        let known = table.contains_key(*last) || matches!(*last, "latitude" | "longitude") && path == ["appearance"];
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

fn legacy_wallpaper(table: &toml::Table) -> Option<WallpaperSource> {
    if table.contains_key("wallpaper") {
        return None;
    }
    let a = table.get("appearance")?.as_table()?;
    let adaptive = a.get("adaptive_wallpaper").and_then(toml::Value::as_bool);
    let picture = a.get("wallpaper").and_then(toml::Value::as_str).filter(|p| p.starts_with('/')).map(PathBuf::from);
    match (adaptive, picture) {
        (Some(false), Some(path)) => Some(WallpaperSource::File(path)),
        (Some(_), _) | (None, Some(_)) => Some(WallpaperSource::Scene(SceneId::FujiDawnLake)),
        (None, None) => None,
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
    fn renderer_defaults_to_auto_and_is_settable() {
        assert_eq!(Config::from_toml("").unwrap().appearance.renderer, Renderer::Auto);
        let mut c = Config::default();
        c.set_key("appearance.renderer", "cairo").unwrap();
        assert_eq!(c.appearance.renderer.gsk_name(), Some("cairo"));
        assert!(c.set_key("appearance.renderer", "metal").is_err());
        assert_eq!(Config::from_toml(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn renderer_follows_config_then_environment_then_hardware() {
        let never = || -> bool { panic!("probed although the answer was known") };
        assert_eq!(Renderer::Cairo.choose(Some("vulkan"), never), RendererChoice::Configured("cairo"));
        assert_eq!(Renderer::Gl.choose(None, never), RendererChoice::Configured("ngl"));
        assert_eq!(Renderer::Auto.choose(Some("vulkan"), never), RendererChoice::Environment);
        assert_eq!(Renderer::Auto.choose(Some(""), || true), RendererChoice::GtkDefault);
        assert_eq!(Renderer::Auto.choose(None, || false), RendererChoice::Software);
        assert_eq!(RendererChoice::Software.gsk_renderer(), Some("cairo"));
        assert_eq!(RendererChoice::GtkDefault.gsk_renderer(), None);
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

    #[test]
    fn pre_version_keybindings_gain_new_defaults_once() {
        let old = "[[keybindings]]\nchord = \"super + Return\"\naction = { do = \"terminal\" }\n\n\
                   [[keybindings]]\nchord = \"Print\"\naction = { do = \"exec\", arg = \"my-shot\" }\n\n\
                   [[keybindings]]\nchord = \"super+F1\"\naction = { do = \"volume_up\" }\n";
        let c = Config::from_toml(old).unwrap();
        assert_eq!(c.version, CONFIG_VERSION);
        let chords = |action: &Action| -> Vec<&str> {
            c.keybindings.0.iter().filter(|kb| kb.action == *action).map(|kb| kb.chord.as_str()).collect()
        };
        assert_eq!(chords(&Action::ToggleMute), ["XF86AudioMute"]);
        assert_eq!(chords(&Action::VolumeUp), ["super+F1"]);
        assert_eq!(chords(&Action::Exec("my-shot".into())), ["Print"]);
        assert!(chords(&Action::Screenshot(ScreenshotMode::Screen)).is_empty());
        assert_eq!(chords(&Action::Screenshot(ScreenshotMode::Area)), ["shift + Print", "super + shift + s"]);
        assert!(chords(&Action::Workspace(1)).is_empty());
        assert_eq!(chords(&Action::Shortcuts), ["super + slash"]);
        assert_eq!(chords(&Action::SwitchWindow), ["super + w"]);

        let mut saved = c.clone();
        saved.keybindings.0.retain(|kb| kb.action != Action::ToggleMute);
        assert_eq!(Config::from_toml(&saved.to_toml()).unwrap(), saved);
    }

    #[test]
    fn xterm_moves_to_alacritty_once() {
        let old = Config::from_toml("version = 4\n[launcher]\nterminal = \"xterm\"\n").unwrap();
        assert_eq!(old.launcher.terminal, "alacritty");
        let custom = Config::from_toml("version = 4\n[launcher]\nterminal = \"xterm -fa Mono\"\n").unwrap();
        assert_eq!(custom.launcher.terminal, "xterm -fa Mono");
        let chosen = Config::from_toml("version = 5\n[launcher]\nterminal = \"xterm\"\n").unwrap();
        assert_eq!(chosen.launcher.terminal, "xterm");
    }

    #[test]
    fn alacritty_gets_mojaves_config_before_its_own_arguments() {
        let cfg = paths::alacritty_config().to_string_lossy().into_owned();
        assert_eq!(terminal_command("alacritty"), format!("alacritty --config-file '{cfg}'"));
        assert_eq!(terminal_command(" alacritty -e tmux "), format!("alacritty --config-file '{cfg}' -e tmux"));
        assert_eq!(terminal_command("alacritty --config-file=/x.toml"), "alacritty --config-file=/x.toml");
        assert_eq!(terminal_command("xterm -e tmux"), "xterm -e tmux");
    }

    #[test]
    fn default_chords_are_unique() {
        let defaults = Keybindings::default().0;
        for (i, a) in defaults.iter().enumerate() {
            assert!(!defaults[i + 1..].iter().any(|b| same_chord(&a.chord, &b.chord)), "`{}` is bound twice", a.chord);
        }
    }

    #[test]
    fn version_2_gains_the_switcher_unless_its_chord_is_taken() {
        let v2 = "version = 2\n\n[[keybindings]]\nchord = \"super + q\"\naction = { do = \"close\" }\n";
        let c = Config::from_toml(v2).unwrap();
        assert_eq!(c.version, CONFIG_VERSION);
        let actions: Vec<&Action> = c
            .keybindings
            .0
            .iter()
            .map(|kb| &kb.action)
            .filter(|a| !matches!(a, Action::Logout | Action::Exec(_)))
            .collect();
        assert_eq!(actions, [&Action::Close, &Action::SwitchWindow]);

        let taken = "version = 2\n\n[[keybindings]]\nchord = \"super+w\"\naction = { do = \"exec\", arg = \"rofi\" }\n";
        let c = Config::from_toml(taken).unwrap();
        assert!(c.keybindings.0.iter().all(|kb| kb.action != Action::SwitchWindow));

        let switched =
            Config::from_toml("[[keybindings]]\nchord = \"alt + Tab\"\naction = { do = \"switch_window\" }\n");
        assert_eq!(switched.unwrap().keybindings.0.iter().filter(|kb| kb.action == Action::SwitchWindow).count(), 1);
    }

    #[test]
    fn version_5_keeps_its_bindings_and_gains_window_bindings_on_free_chords() {
        let bind = |chord: &str, action: &str| {
            format!("[[keybindings]]\nchord = \"{chord}\"\naction = {{ do = \"{action}\" }}\n\n")
        };
        let mut v5 = String::from("version = 5\n\n");
        for (chord, action) in [
            ("super + space", "launcher"),
            ("super + c", "control_center"),
            ("super+f", "toggle_monocle"),
            ("super + Tab", "switch_window"),
            ("super + Escape", "lock"),
            ("super + p", "files"),
        ] {
            v5.push_str(&bind(chord, action));
        }
        v5.push_str("[[keybindings]]\nchord = \"super + x\"\naction = { do = \"exec\", arg = \"xkill\" }\n");
        let c = Config::from_toml(&v5).unwrap();
        assert_eq!(c.version, CONFIG_VERSION);
        let chords = |action: &Action| -> Vec<&str> {
            c.keybindings.0.iter().filter(|kb| kb.action == *action).map(|kb| kb.chord.as_str()).collect()
        };
        assert_eq!(chords(&Action::Launcher), ["super + space"]);
        assert_eq!(chords(&Action::ControlCenter), ["super + c"]);
        assert_eq!(chords(&Action::ToggleMonocle), ["super+f"]);
        assert_eq!(chords(&Action::SwitchWindow), ["super + Tab"]);
        assert_eq!(chords(&Action::Lock), ["super + Escape"]);
        assert_eq!(chords(&Action::Files), ["super + p"]);
        assert_eq!(chords(&Action::Exec("xkill".into())), ["super + x"]);
        let exec = |cmd: &str| chords(&Action::Exec(cmd.into()));
        assert_eq!(exec("bspc node -t ~floating"), ["super + shift + space"]);
        assert_eq!(exec("bspc node -t floating"), ["super + s"]);
        assert_eq!(exec("bspc node -t tiled"), ["super + t"]);
        assert!(exec("bspc node -t fullscreen").is_empty());
        assert_eq!(exec("bspc node -z right 20 0"), ["super + alt + l"]);
        assert_eq!(exec("bspc node -z left 20 0"), ["super + alt + shift + l"]);
        assert_eq!(exec("bspc node -v 0 -20"), ["super + Up"]);
        assert!(exec("bspc node -f @parent").is_empty());
        assert!(exec("mojavectl generate sxhkd --write && pkill -USR1 -x sxhkd").is_empty());
        let all = &c.keybindings.0;
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].iter().any(|b| same_chord(&a.chord, &b.chord)), "`{}` is bound twice", a.chord);
        }

        let current = Config::from_toml(&c.to_toml()).unwrap();
        assert_eq!(current, c);
    }

    #[test]
    fn displays_and_input_round_trip_through_toml() {
        let text = "[displays.outputs.HDMI-1]\nmode = \"1280x720\"\nplacement = \"mirror\"\n\n\
                    [displays.outputs.eDP-1]\nprimary = true\n\n[input]\npointer_speed = -0.25\n";
        let c = Config::from_toml(text).unwrap();
        let hdmi = c.displays.output("HDMI-1");
        assert_eq!(hdmi.mode, Some(Resolution { width: 1280, height: 720 }));
        assert_eq!(hdmi.placement, Placement::Mirror);
        assert!(hdmi.enabled && !hdmi.primary);
        assert!(c.displays.output("eDP-1").primary);
        assert_eq!(c.displays.output("DP-2"), OutputConfig::default());
        assert_eq!(c.input.pointer_speed, -0.25);
        assert!(c.input.tap_to_click && c.input.disable_while_typing && !c.input.natural_scrolling);
        assert_eq!(Config::from_toml(&c.to_toml()).unwrap(), c);
        assert!(Config::from_toml("[displays.outputs.X]\nmode = \"wide\"\n").is_err());
        assert!(Config::from_toml("[displays.outputs.X]\nmode = \"0x768\"\n").is_err());
    }

    #[test]
    fn legacy_wallpaper_keys_become_the_wallpaper_section() {
        let picture = Config::from_toml(
            "version = 3\n[appearance]\nstyle = \"classic\"\nadaptive_wallpaper = false\nwallpaper = \"/home/tim/sea.jpg\"\n",
        )
        .unwrap();
        assert_eq!(picture.wallpaper.source, WallpaperSource::File("/home/tim/sea.jpg".into()));
        assert_eq!(picture.appearance.style, UiStyle::Classic);
        assert!(!picture.to_toml().contains("adaptive_wallpaper"));

        let adaptive = Config::from_toml("[appearance]\nadaptive_wallpaper = true\n").unwrap();
        assert_eq!(adaptive.wallpaper.source, WallpaperSource::Scene(SceneId::FujiDawnLake));
        let relative = Config::from_toml("[appearance]\nadaptive_wallpaper = false\nwallpaper = \"sea.jpg\"\n");
        assert_eq!(relative.unwrap().wallpaper.source, WallpaperSource::default());

        let current = "[appearance]\nadaptive_wallpaper = false\nwallpaper = \"/a.png\"\n\n\
                       [wallpaper]\nsource = \"harbour-neon-skyline\"\n";
        let c = Config::from_toml(current).unwrap();
        assert_eq!(c.wallpaper.source, WallpaperSource::Scene(SceneId::HarbourNeonSkyline), "new section wins");
        assert_eq!(Config::from_toml(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn interface_style_and_wallpaper_are_independent() {
        let mut c = Config::default();
        c.wallpaper.source = WallpaperSource::Imported("0123456789abcdef".into());
        c.wallpaper.scaling = crate::wallpaper::Scaling::Tile;
        c.wallpaper.animate = false;
        let wallpaper = c.wallpaper.clone();
        for style in UiStyle::ALL {
            c.apply_style(style);
            assert_eq!(c.wallpaper, wallpaper, "{style:?} changed the wallpaper");
            c.set_key("appearance.style", style.id()).unwrap();
            assert_eq!(c.wallpaper, wallpaper);
        }

        let (style, appearance) = (c.appearance.style, c.appearance.clone());
        c.set_key("wallpaper.source", "cliff-village-sea").unwrap();
        c.set_key("wallpaper.scaling", "fit").unwrap();
        c.set_key("wallpaper.animate", "true").unwrap();
        assert_eq!((c.appearance.style, &c.appearance), (style, &appearance), "wallpaper changed the interface");
        assert!(c.set_key("wallpaper.source", "aurora").is_err());
        assert!(c.set_key("wallpaper.scaling", "zoom").is_err());
    }
}
