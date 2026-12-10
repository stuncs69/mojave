use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::{Config, DEFAULT_UI_FONT, OutputConfig, Placement};
use crate::phase::AppearanceMode;
use crate::style::UiStyle;
use crate::system::Resolution;
use crate::wallpaper::{MAX_FPS, MIN_FPS, Scaling, SceneId, WallpaperSource};

pub const PROFILE_DIR: &str = "/var/db/mojave/profiles";
pub const PROFILE_DIR_ENV: &str = "MOJAVE_GREET_PROFILES";
pub const MAX_PROFILE_BYTES: usize = 4096;
pub const MAX_OUTPUTS: usize = 8;
pub const MAX_OUTPUT_NAME: usize = 32;
pub const MAX_FONT_NAME: usize = 64;
pub const MAX_MODE_SIDE: u32 = 16384;
pub const MIN_MODE_SIDE: u32 = 320;
pub const MAX_TRANSITION_MINUTES: u32 = 240;
pub const DEFAULT_MONO_FONT: &str = "Iosevka";

pub fn profile_file(uid: u32) -> String {
    format!("{uid}.toml")
}

pub fn wallpaper_file(uid: u32) -> String {
    format!("{uid}.png")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginWallpaper {
    Scene(SceneId),
    Image,
}

impl fmt::Display for LoginWallpaper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoginWallpaper::Scene(id) => f.write_str(id.id()),
            LoginWallpaper::Image => f.write_str("image"),
        }
    }
}

impl FromStr for LoginWallpaper {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "image" { Ok(LoginWallpaper::Image) } else { s.parse().map(LoginWallpaper::Scene) }
    }
}

impl Serialize for LoginWallpaper {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for LoginWallpaper {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginOutput {
    pub name: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Resolution>,
    pub placement: Placement,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginProfile {
    pub style: UiStyle,
    pub mode: AppearanceMode,
    pub transition_minutes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<i16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<i16>,
    pub ui_font: String,
    pub mono_font: String,
    pub font_size: f32,
    pub animations: bool,
    pub wallpaper: LoginWallpaper,
    pub scaling: Scaling,
    pub animate_wallpaper: bool,
    pub fps: u32,
    #[serde(default)]
    pub outputs: Vec<LoginOutput>,
}

impl Default for LoginProfile {
    fn default() -> Self {
        LoginProfile::from_config(&Config::default(), false)
    }
}

fn valid_font(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= MAX_FONT_NAME
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
}

pub fn valid_output_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_OUTPUT_NAME
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !name.starts_with('.')
}

fn valid_mode(r: Resolution) -> bool {
    (MIN_MODE_SIDE..=MAX_MODE_SIDE).contains(&r.width) && (MIN_MODE_SIDE..=MAX_MODE_SIDE).contains(&r.height)
}

fn whole_degrees(v: Option<f64>, limit: f64) -> Option<i16> {
    v.filter(|v| v.is_finite() && v.abs() <= limit).map(|v| v.round() as i16)
}

impl LoginProfile {
    pub fn system(style: UiStyle) -> Self {
        let mut config = Config::default();
        config.appearance.style = style;
        LoginProfile::from_config(&config, false)
    }

    pub fn from_config(config: &Config, image_published: bool) -> Self {
        let a = &config.appearance;
        let w = &config.wallpaper;
        let wallpaper = match &w.source {
            WallpaperSource::Scene(id) => LoginWallpaper::Scene(*id),
            _ if image_published && w.login_screen => LoginWallpaper::Image,
            _ => LoginWallpaper::Scene(SceneId::FujiDawnLake),
        };
        let outputs = config
            .displays
            .outputs
            .iter()
            .map(|(name, o)| LoginOutput {
                name: name.clone(),
                enabled: o.enabled,
                mode: o.mode,
                placement: o.placement,
                primary: o.primary,
            })
            .collect();
        LoginProfile {
            style: a.style,
            mode: a.mode,
            transition_minutes: a.transition_minutes,
            latitude: whole_degrees(a.latitude, 90.0),
            longitude: whole_degrees(a.longitude, 180.0),
            ui_font: a.ui_font.clone(),
            mono_font: a.mono_font.clone(),
            font_size: a.font_size,
            animations: a.animations,
            wallpaper,
            scaling: w.scaling,
            animate_wallpaper: w.animate,
            fps: w.fps,
            outputs,
        }
        .validated()
    }

    pub fn validated(mut self) -> Self {
        self.transition_minutes = self.transition_minutes.min(MAX_TRANSITION_MINUTES);
        self.latitude = self.latitude.filter(|v| (-90..=90).contains(v));
        self.longitude = self.longitude.filter(|v| (-180..=180).contains(v));
        if self.latitude.is_none() || self.longitude.is_none() {
            self.latitude = None;
            self.longitude = None;
        }
        if !valid_font(&self.ui_font) {
            self.ui_font = DEFAULT_UI_FONT.into();
        }
        if !valid_font(&self.mono_font) {
            self.mono_font = DEFAULT_MONO_FONT.into();
        }
        self.font_size = if self.font_size.is_finite() { self.font_size.clamp(7.0, 16.0) } else { 10.0 };
        self.fps = self.fps.clamp(MIN_FPS, MAX_FPS);
        self.outputs.retain(|o| valid_output_name(&o.name));
        self.outputs.dedup_by(|a, b| a.name == b.name);
        self.outputs.truncate(MAX_OUTPUTS);
        for o in &mut self.outputs {
            o.mode = o.mode.filter(|m| valid_mode(*m));
        }
        self
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PROFILE_BYTES {
            return Err(format!("profile is larger than {MAX_PROFILE_BYTES} bytes"));
        }
        let profile: LoginProfile = toml::from_str(text).map_err(|e| e.to_string())?;
        Ok(profile.validated())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("login profiles serialize")
    }

    pub fn apply(&self, config: &mut Config) {
        let a = &mut config.appearance;
        a.style = self.style;
        a.mode = self.mode;
        a.transition_minutes = self.transition_minutes;
        a.latitude = self.latitude.map(f64::from);
        a.longitude = self.longitude.map(f64::from);
        a.ui_font = self.ui_font.clone();
        a.mono_font = self.mono_font.clone();
        a.font_size = self.font_size;
        a.animations = self.animations;
        let w = &mut config.wallpaper;
        if let LoginWallpaper::Scene(id) = self.wallpaper {
            w.source = WallpaperSource::Scene(id);
        }
        w.scaling = self.scaling;
        w.animate = self.animate_wallpaper;
        w.fps = self.fps;
        config.displays.outputs = self
            .outputs
            .iter()
            .map(|o| {
                let c = OutputConfig { enabled: o.enabled, mode: o.mode, placement: o.placement, primary: o.primary };
                (o.name.clone(), c)
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(width: u32, height: u32) -> Resolution {
        Resolution { width, height }
    }

    fn busy_config() -> Config {
        let mut c = Config::default();
        c.apply_style(UiStyle::Console);
        c.appearance.mode = AppearanceMode::Fixed(crate::phase::Phase::Dusk);
        c.appearance.latitude = Some(52.37403);
        c.appearance.longitude = Some(4.88969);
        c.appearance.mono_font = "IBM Plex Mono".into();
        c.wallpaper.source = WallpaperSource::Imported("0123456789abcdef".into());
        c.wallpaper.scaling = Scaling::Fit;
        c.displays.outputs.insert(
            "Virtual-1".into(),
            OutputConfig { enabled: true, mode: Some(res(1920, 1080)), placement: Placement::Right, primary: true },
        );
        c
    }

    #[test]
    fn profile_carries_appearance_but_no_paths_or_precise_location() {
        let p = LoginProfile::from_config(&busy_config(), true);
        assert_eq!(p.style, UiStyle::Console);
        assert_eq!(p.wallpaper, LoginWallpaper::Image);
        assert_eq!((p.latitude, p.longitude), (Some(52), Some(5)));
        assert_eq!(p.outputs[0].mode, Some(res(1920, 1080)));
        let text = p.to_toml();
        assert!(!text.contains("0123456789abcdef") && !text.contains('/'), "{text}");
        assert!(!text.contains("52.37"));
        assert_eq!(LoginProfile::parse(&text).unwrap(), p);

        let unpublished = LoginProfile::from_config(&busy_config(), false);
        assert_eq!(unpublished.wallpaper, LoginWallpaper::Scene(SceneId::FujiDawnLake));
        let mut private = busy_config();
        private.wallpaper.login_screen = false;
        assert_eq!(LoginProfile::from_config(&private, true).wallpaper, LoginWallpaper::Scene(SceneId::FujiDawnLake));
    }

    #[test]
    fn applying_a_profile_reproduces_the_appearance() {
        let source = busy_config();
        let mut c = Config::default();
        LoginProfile::from_config(&source, true).apply(&mut c);
        assert_eq!(c.appearance.style, source.appearance.style);
        assert_eq!(c.appearance.mode, source.appearance.mode);
        assert_eq!(c.appearance.mono_font, "IBM Plex Mono");
        assert_eq!(c.wallpaper.scaling, Scaling::Fit);
        assert_eq!(c.displays, source.displays);
    }

    #[test]
    fn hostile_values_are_rejected_or_neutralised() {
        assert!(LoginProfile::parse("style = \"modern\"\nexec = \"/bin/sh\"\n").is_err(), "unknown fields");
        assert!(LoginProfile::parse(&"#".repeat(MAX_PROFILE_BYTES + 1)).is_err());

        let p = LoginProfile {
            ui_font: "Inter\"; } * { background-image: url(file:///etc/master.passwd".into(),
            mono_font: "x".repeat(200),
            font_size: f32::NAN,
            fps: 1000,
            transition_minutes: 100_000,
            latitude: Some(400),
            longitude: Some(5),
            outputs: (0..20)
                .map(|i| LoginOutput {
                    name: if i == 0 { "../../etc".into() } else { format!("HDMI-{i}") },
                    enabled: true,
                    mode: Some(if i == 1 { res(1, 99_999) } else { res(1280, 720) }),
                    placement: Placement::Right,
                    primary: false,
                })
                .collect(),
            ..LoginProfile::default()
        };
        let p = LoginProfile::parse(&p.to_toml()).unwrap();
        assert_eq!((p.ui_font.as_str(), p.mono_font.as_str()), (DEFAULT_UI_FONT, DEFAULT_MONO_FONT));
        assert_eq!((p.font_size, p.fps, p.transition_minutes), (10.0, MAX_FPS, MAX_TRANSITION_MINUTES));
        assert_eq!((p.latitude, p.longitude), (None, None));
        assert_eq!(p.outputs.len(), MAX_OUTPUTS);
        assert!(p.outputs.iter().all(|o| valid_output_name(&o.name)));
        assert_eq!(p.outputs[0].mode, None, "an impossible mode is dropped, the output kept");
        assert!(LoginProfile::parse("style = \"glass\"").is_err());
        assert!(
            LoginProfile::parse(&LoginProfile::default().to_toml().replace("fuji-dawn-lake", "/etc/passwd")).is_err()
        );
    }

    #[test]
    fn output_names_are_restricted() {
        for ok in ["eDP-1", "HDMI-A-1", "Virtual1", "DP-1.2", "VGA_0"] {
            assert!(valid_output_name(ok), "{ok}");
        }
        for bad in ["", "../x", "a/b", ".hidden", "x y", "名前", &"x".repeat(33)] {
            assert!(!valid_output_name(bad), "{bad}");
        }
    }
}
