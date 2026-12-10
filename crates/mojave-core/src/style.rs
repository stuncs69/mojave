use serde::{Deserialize, Serialize};

use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiStyle {
    #[default]
    Modern,
    Classic,
    Soft,
    Console,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub bar_height: u32,
    pub window_gap: u32,
    pub border_width: u32,
    pub corner_radius: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub bar_inset: u32,
    pub bar_radius: u32,
    pub control_height: u32,
    pub motion: bool,
}

impl UiStyle {
    pub const ALL: [UiStyle; 4] = [UiStyle::Modern, UiStyle::Classic, UiStyle::Soft, UiStyle::Console];

    pub fn id(self) -> &'static str {
        match self {
            UiStyle::Modern => "modern",
            UiStyle::Classic => "classic",
            UiStyle::Soft => "soft",
            UiStyle::Console => "console",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            UiStyle::Modern => "Modern",
            UiStyle::Classic => "Classic",
            UiStyle::Soft => "Soft",
            UiStyle::Console => "Console",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            UiStyle::Modern => "Flat and compact, with hairline borders.",
            UiStyle::Classic => "Raised buttons and sunken fields; every control looks clickable.",
            UiStyle::Soft => "Rounded and roomy, with a floating bar. Good for touchpads and HiDPI.",
            UiStyle::Console => "Monospace text, dense rows and keyboard hints.",
        }
    }

    pub fn ui_font(self) -> &'static str {
        match self {
            UiStyle::Modern => "IBM Plex Sans",
            UiStyle::Classic => "IBM Plex Sans Condensed",
            UiStyle::Soft => "Inter",
            UiStyle::Console => "Iosevka",
        }
    }

    pub fn preset(self) -> Preset {
        match self {
            UiStyle::Modern => Preset { bar_height: 26, window_gap: 8, border_width: 1, corner_radius: 5 },
            UiStyle::Classic => Preset { bar_height: 32, window_gap: 10, border_width: 2, corner_radius: 0 },
            UiStyle::Soft => Preset { bar_height: 40, window_gap: 14, border_width: 2, corner_radius: 16 },
            UiStyle::Console => Preset { bar_height: 20, window_gap: 4, border_width: 1, corner_radius: 0 },
        }
    }

    pub fn metrics(self) -> Metrics {
        match self {
            UiStyle::Modern => Metrics { bar_inset: 0, bar_radius: 0, control_height: 24, motion: true },
            UiStyle::Classic => Metrics { bar_inset: 0, bar_radius: 0, control_height: 26, motion: false },
            UiStyle::Soft => Metrics { bar_inset: 10, bar_radius: 14, control_height: 36, motion: true },
            UiStyle::Console => Metrics { bar_inset: 0, bar_radius: 0, control_height: 20, motion: false },
        }
    }
}

impl Config {
    pub fn apply_style(&mut self, style: UiStyle) {
        let p = style.preset();
        self.appearance.style = style;
        self.bar.height = p.bar_height;
        self.tiling.window_gap = p.window_gap;
        self.tiling.border_width = p.border_width;
        self.tiling.corner_radius = p.corner_radius;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_preset_matches_the_config_defaults() {
        let mut c = Config::default();
        let before = c.clone();
        assert_eq!(c.appearance.style, UiStyle::Modern);
        c.apply_style(UiStyle::Modern);
        assert_eq!(c, before);
    }

    #[test]
    fn style_round_trips_and_defaults_when_missing() {
        let c = Config::from_toml("[appearance]\nstyle = \"console\"\n").unwrap();
        assert_eq!(c.appearance.style, UiStyle::Console);
        assert_eq!(Config::from_toml("").unwrap().appearance.style, UiStyle::Modern);
        assert!(Config::from_toml("[appearance]\nstyle = \"glass\"\n").is_err());
        let mut c = Config::default();
        c.set_key("appearance.style", "soft").unwrap();
        assert_eq!(c.appearance.style, UiStyle::Soft);
    }

    #[test]
    fn apply_style_writes_the_preset() {
        let mut c = Config::default();
        c.apply_style(UiStyle::Soft);
        assert_eq!((c.bar.height, c.tiling.window_gap, c.tiling.corner_radius), (40, 14, 16));
    }
}
