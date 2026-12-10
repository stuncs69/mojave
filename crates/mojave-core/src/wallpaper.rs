use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SceneId {
    FujiDawnLake,
    HarbourNeonSkyline,
    RedwoodForestLight,
    CliffVillageSea,
}

impl SceneId {
    pub const ALL: [SceneId; 4] =
        [SceneId::FujiDawnLake, SceneId::HarbourNeonSkyline, SceneId::RedwoodForestLight, SceneId::CliffVillageSea];

    pub fn id(self) -> &'static str {
        match self {
            SceneId::FujiDawnLake => "fuji-dawn-lake",
            SceneId::HarbourNeonSkyline => "harbour-neon-skyline",
            SceneId::RedwoodForestLight => "redwood-forest-light",
            SceneId::CliffVillageSea => "cliff-village-sea",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SceneId::FujiDawnLake => "Fuji Dawn Lake",
            SceneId::HarbourNeonSkyline => "Neon Harbour Ferry",
            SceneId::RedwoodForestLight => "Redwood Forest Light",
            SceneId::CliffVillageSea => "Whitewashed Cliff Village",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            SceneId::FujiDawnLake => "A snow-capped volcano over a mirror lake, with cranes and a small boat.",
            SceneId::HarbourNeonSkyline => "A city skyline over the harbour, with a bridge, traffic and a ferry.",
            SceneId::RedwoodForestLight => "Giant redwoods, ferns and mist, with a hiker on the trail.",
            SceneId::CliffVillageSea => "A whitewashed village on a volcanic cliff above the sea.",
        }
    }
}

impl fmt::Display for SceneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for SceneId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        SceneId::ALL.into_iter().find(|id| id.id() == s).ok_or_else(|| {
            let names: Vec<&str> = SceneId::ALL.iter().map(|id| id.id()).collect();
            format!("unknown wallpaper scene `{s}` ({})", names.join(", "))
        })
    }
}

impl Serialize for SceneId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for SceneId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

pub const IMPORTED_PREFIX: &str = "imported:";
pub const IMPORTED_ID_LEN: usize = 16;

pub fn valid_imported_id(id: &str) -> bool {
    id.len() == IMPORTED_ID_LEN && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallpaperSource {
    Scene(SceneId),
    Imported(String),
    File(PathBuf),
}

impl Default for WallpaperSource {
    fn default() -> Self {
        WallpaperSource::Scene(SceneId::FujiDawnLake)
    }
}

impl WallpaperSource {
    pub fn scene(&self) -> Option<SceneId> {
        match self {
            WallpaperSource::Scene(id) => Some(*id),
            _ => None,
        }
    }

    pub fn is_adaptive(&self) -> bool {
        self.scene().is_some()
    }
}

impl fmt::Display for WallpaperSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WallpaperSource::Scene(id) => f.write_str(id.id()),
            WallpaperSource::Imported(id) => write!(f, "{IMPORTED_PREFIX}{id}"),
            WallpaperSource::File(path) => write!(f, "{}", path.display()),
        }
    }
}

impl FromStr for WallpaperSource {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(id) = s.strip_prefix(IMPORTED_PREFIX) {
            return if valid_imported_id(id) {
                Ok(WallpaperSource::Imported(id.to_owned()))
            } else {
                Err(format!("`{id}` is not an imported wallpaper id"))
            };
        }
        if s.starts_with('/') {
            return Ok(WallpaperSource::File(PathBuf::from(s)));
        }
        s.parse().map(WallpaperSource::Scene)
    }
}

impl Serialize for WallpaperSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for WallpaperSource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Scaling {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
}

impl Scaling {
    pub const ALL: [Scaling; 5] = [Scaling::Fill, Scaling::Fit, Scaling::Stretch, Scaling::Center, Scaling::Tile];

    pub fn id(self) -> &'static str {
        match self {
            Scaling::Fill => "fill",
            Scaling::Fit => "fit",
            Scaling::Stretch => "stretch",
            Scaling::Center => "center",
            Scaling::Tile => "tile",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Scaling::Fill => "Fill",
            Scaling::Fit => "Fit",
            Scaling::Stretch => "Stretch",
            Scaling::Center => "Center",
            Scaling::Tile => "Tile",
        }
    }
}

pub const MIN_FPS: u32 = 1;
pub const MAX_FPS: u32 = 15;
pub const DEFAULT_FPS: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WallpaperConfig {
    pub source: WallpaperSource,
    pub scaling: Scaling,
    pub animate: bool,
    pub fps: u32,
    pub pause_on_battery: bool,
    pub login_screen: bool,
}

impl Default for WallpaperConfig {
    fn default() -> Self {
        Self {
            source: WallpaperSource::default(),
            scaling: Scaling::Fill,
            animate: true,
            fps: DEFAULT_FPS,
            pause_on_battery: true,
            login_screen: true,
        }
    }
}

impl WallpaperConfig {
    pub fn fps(&self) -> u32 {
        self.fps.clamp(MIN_FPS, MAX_FPS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_round_trip_as_strings() {
        for text in ["fuji-dawn-lake", "cliff-village-sea", "imported:0123456789abcdef", "/home/tim/beach.jpg"] {
            let source: WallpaperSource = text.parse().unwrap();
            assert_eq!(source.to_string(), text);
        }
        assert_eq!("redwood-forest-light".parse(), Ok(WallpaperSource::Scene(SceneId::RedwoodForestLight)));
        assert!("imported:../../etc/passwd".parse::<WallpaperSource>().is_err());
        assert!("imported:0123456789ABCDEF".parse::<WallpaperSource>().is_err());
        assert!("beach.jpg".parse::<WallpaperSource>().is_err());
        assert!("aurora".parse::<WallpaperSource>().is_err());
    }

    #[test]
    fn every_scene_has_a_distinct_slug_and_name() {
        let mut ids: Vec<&str> = SceneId::ALL.iter().map(|s| s.id()).collect();
        let mut labels: Vec<&str> = SceneId::ALL.iter().map(|s| s.label()).collect();
        ids.dedup();
        labels.dedup();
        assert_eq!((ids.len(), labels.len()), (4, 4));
        assert!(SceneId::ALL.iter().all(|s| s.id().parse::<SceneId>() == Ok(*s)));
    }

    #[test]
    fn fps_is_clamped() {
        let mut w = WallpaperConfig { fps: 0, ..WallpaperConfig::default() };
        assert_eq!(w.fps(), MIN_FPS);
        w.fps = 120;
        assert_eq!(w.fps(), MAX_FPS);
    }
}
