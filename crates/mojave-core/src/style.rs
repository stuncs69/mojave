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
pub enum Density {
    Dense,
    Compact,
    Comfortable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Hairline,
    Bevel,
    Filled,
    Open,
}

impl Surface {
    pub fn banded(self) -> bool {
        matches!(self, Surface::Bevel | Surface::Open)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Ring { width: u32, offset: i32 },
    Dotted { offset: i32 },
    Invert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Tint,
    Accent,
    Invert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    Butt,
    Square,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub xs: u32,
    pub sm: u32,
    pub md: u32,
    pub lg: u32,
    pub xl: u32,
    pub xxl: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Radii {
    pub small: u32,
    pub control: u32,
    pub card: u32,
    pub panel: u32,
    pub track: u32,
    pub round: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Borders {
    pub divider: u32,
    pub control: u32,
    pub card: u32,
    pub float: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Weights {
    pub regular: u32,
    pub emphasis: u32,
    pub heading: u32,
    pub display: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeScale {
    pub caption_pct: u32,
    pub small_pct: u32,
    pub title_pct: u32,
    pub big_pct: u32,
    pub title_tracking_milli_em: i32,
    pub weights: Weights,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchSize {
    pub width: u32,
    pub height: u32,
    pub thumb_width: u32,
    pub thumb_height: u32,
    pub inset: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    pub control_pad: u32,
    pub field_pad: u32,
    pub compact: u32,
    pub row: u32,
    pub list_row: u32,
    pub menu_row: u32,
    pub toolbar: u32,
    pub statusline: u32,
    pub header: u32,
    pub tile: u32,
    pub check: u32,
    pub switch: SwitchSize,
    pub track: u32,
    pub thumb_width: u32,
    pub thumb_height: u32,
    pub meter: u32,
    pub scrollbar: u32,
    pub tooltip_pad_y: u32,
    pub tooltip_pad_x: u32,
    pub popover_pad: u32,
    pub card_pad_y: u32,
    pub card_pad_x: u32,
    pub page_pad_y: u32,
    pub page_pad_x: u32,
    pub dialog_width: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shadow {
    pub x: i32,
    pub y: i32,
    pub blur: u32,
    pub spread: i32,
    pub strength_pct: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Elevation {
    pub card: Option<Shadow>,
    pub float: Option<Shadow>,
    pub window: Option<Shadow>,
    pub compositor: Option<Shadow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconPolicy {
    pub decorative: bool,
    pub stroke_milli_px: u32,
    pub cap: Stroke,
    pub round_join: bool,
    pub scale_pct: u32,
}

impl IconPolicy {
    pub fn scaled(&self, size: i32) -> i32 {
        (size * self.scale_pct as i32 + 50) / 100
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Animation {
    pub fast_ms: u32,
    pub reveal_ms: u32,
    pub easing: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terminal {
    pub padding: u32,
    pub size_pct: u32,
    pub line_pct: u32,
    pub underline_cursor: bool,
    pub blink: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub bar_inset: u32,
    pub bar_radius: u32,
    pub control_height: u32,
    pub motion: bool,
    pub density: Density,
    pub surface: Surface,
    pub text_first: bool,
    pub space: Space,
    pub radius: Radii,
    pub border: Borders,
    pub type_scale: TypeScale,
    pub size: Sizes,
    pub elevation: Elevation,
    pub focus: Focus,
    pub selection: Selection,
    pub icons: IconPolicy,
    pub animation: Animation,
    pub terminal: Terminal,
}

impl Metrics {
    pub fn fast_ms(&self, animations: bool) -> u32 {
        if animations { self.animation.fast_ms } else { 0 }
    }

    pub fn reveal_ms(&self, animations: bool) -> u32 {
        if animations { self.animation.reveal_ms } else { 0 }
    }
}

const fn shadow(x: i32, y: i32, blur: u32, spread: i32, strength_pct: u32) -> Option<Shadow> {
    Some(Shadow { x, y, blur, spread, strength_pct })
}

const MODERN: Metrics = Metrics {
    bar_inset: 0,
    bar_radius: 0,
    control_height: 26,
    motion: true,
    density: Density::Compact,
    surface: Surface::Hairline,
    text_first: false,
    space: Space { xs: 2, sm: 4, md: 6, lg: 8, xl: 12, xxl: 16 },
    radius: Radii { small: 3, control: 4, card: 5, panel: 6, track: 2, round: 4 },
    border: Borders { divider: 1, control: 1, card: 1, float: 1 },
    type_scale: TypeScale {
        caption_pct: 85,
        small_pct: 82,
        title_pct: 110,
        big_pct: 160,
        title_tracking_milli_em: 0,
        weights: Weights { regular: 400, emphasis: 400, heading: 600, display: 300 },
    },
    size: Sizes {
        control_pad: 8,
        field_pad: 8,
        compact: 22,
        row: 30,
        list_row: 24,
        menu_row: 22,
        toolbar: 30,
        statusline: 22,
        header: 30,
        tile: 46,
        check: 13,
        switch: SwitchSize { width: 30, height: 16, thumb_width: 13, thumb_height: 13, inset: 1 },
        track: 3,
        thumb_width: 8,
        thumb_height: 14,
        meter: 4,
        scrollbar: 4,
        tooltip_pad_y: 3,
        tooltip_pad_x: 7,
        popover_pad: 4,
        card_pad_y: 8,
        card_pad_x: 10,
        page_pad_y: 8,
        page_pad_x: 14,
        dialog_width: 300,
    },
    elevation: Elevation {
        card: None,
        float: shadow(0, 6, 18, -4, 100),
        window: shadow(0, 2, 8, -3, 100),
        compositor: shadow(-8, -6, 10, 0, 28),
    },
    focus: Focus::Ring { width: 1, offset: -1 },
    selection: Selection::Tint,
    icons: IconPolicy { decorative: true, stroke_milli_px: 1250, cap: Stroke::Butt, round_join: false, scale_pct: 100 },
    animation: Animation { fast_ms: 120, reveal_ms: 160, easing: "ease-out" },
    terminal: Terminal { padding: 8, size_pct: 100, line_pct: 100, underline_cursor: false, blink: false },
};

const CLASSIC: Metrics = Metrics {
    bar_inset: 0,
    bar_radius: 0,
    control_height: 26,
    motion: false,
    density: Density::Compact,
    surface: Surface::Bevel,
    text_first: false,
    space: Space { xs: 2, sm: 4, md: 6, lg: 8, xl: 12, xxl: 16 },
    radius: Radii { small: 0, control: 2, card: 2, panel: 2, track: 0, round: 2 },
    border: Borders { divider: 1, control: 1, card: 1, float: 1 },
    type_scale: TypeScale {
        caption_pct: 85,
        small_pct: 82,
        title_pct: 110,
        big_pct: 160,
        title_tracking_milli_em: 0,
        weights: Weights { regular: 400, emphasis: 600, heading: 600, display: 300 },
    },
    size: Sizes {
        control_pad: 10,
        field_pad: 8,
        compact: 24,
        row: 34,
        list_row: 24,
        menu_row: 24,
        toolbar: 32,
        statusline: 24,
        header: 24,
        tile: 46,
        check: 13,
        switch: SwitchSize { width: 36, height: 18, thumb_width: 16, thumb_height: 14, inset: 1 },
        track: 6,
        thumb_width: 11,
        thumb_height: 22,
        meter: 6,
        scrollbar: 10,
        tooltip_pad_y: 3,
        tooltip_pad_x: 7,
        popover_pad: 3,
        card_pad_y: 8,
        card_pad_x: 10,
        page_pad_y: 8,
        page_pad_x: 18,
        dialog_width: 300,
    },
    elevation: Elevation {
        card: None,
        float: shadow(3, 3, 0, 0, 62),
        window: shadow(3, 3, 0, 0, 62),
        compositor: shadow(3, 3, 0, 0, 28),
    },
    focus: Focus::Dotted { offset: -4 },
    selection: Selection::Accent,
    icons: IconPolicy {
        decorative: true,
        stroke_milli_px: 1200,
        cap: Stroke::Square,
        round_join: false,
        scale_pct: 100,
    },
    animation: Animation { fast_ms: 0, reveal_ms: 0, easing: "linear" },
    terminal: Terminal { padding: 6, size_pct: 100, line_pct: 100, underline_cursor: false, blink: false },
};

const SOFT: Metrics = Metrics {
    bar_inset: 10,
    bar_radius: 14,
    control_height: 36,
    motion: true,
    density: Density::Comfortable,
    surface: Surface::Filled,
    text_first: false,
    space: Space { xs: 3, sm: 6, md: 9, lg: 12, xl: 18, xxl: 24 },
    radius: Radii { small: 6, control: 10, card: 14, panel: 18, track: 999, round: 999 },
    border: Borders { divider: 0, control: 0, card: 0, float: 0 },
    type_scale: TypeScale {
        caption_pct: 85,
        small_pct: 82,
        title_pct: 125,
        big_pct: 160,
        title_tracking_milli_em: -20,
        weights: Weights { regular: 400, emphasis: 500, heading: 600, display: 300 },
    },
    size: Sizes {
        control_pad: 16,
        field_pad: 12,
        compact: 30,
        row: 44,
        list_row: 32,
        menu_row: 32,
        toolbar: 44,
        statusline: 28,
        header: 44,
        tile: 60,
        check: 18,
        switch: SwitchSize { width: 44, height: 24, thumb_width: 18, thumb_height: 18, inset: 3 },
        track: 8,
        thumb_width: 22,
        thumb_height: 22,
        meter: 8,
        scrollbar: 6,
        tooltip_pad_y: 6,
        tooltip_pad_x: 10,
        popover_pad: 8,
        card_pad_y: 12,
        card_pad_x: 16,
        page_pad_y: 12,
        page_pad_x: 28,
        dialog_width: 340,
    },
    elevation: Elevation {
        card: shadow(0, 1, 2, 0, 14),
        float: shadow(0, 18, 44, -14, 110),
        window: shadow(0, 14, 36, -18, 110),
        compositor: shadow(-20, -10, 20, 0, 34),
    },
    focus: Focus::Ring { width: 2, offset: 2 },
    selection: Selection::Accent,
    icons: IconPolicy { decorative: true, stroke_milli_px: 1500, cap: Stroke::Round, round_join: true, scale_pct: 112 },
    animation: Animation { fast_ms: 180, reveal_ms: 220, easing: "cubic-bezier(0.25, 0.8, 0.25, 1)" },
    terminal: Terminal { padding: 12, size_pct: 100, line_pct: 110, underline_cursor: false, blink: true },
};

const CONSOLE: Metrics = Metrics {
    bar_inset: 0,
    bar_radius: 0,
    control_height: 20,
    motion: false,
    density: Density::Dense,
    surface: Surface::Open,
    text_first: true,
    space: Space { xs: 0, sm: 2, md: 4, lg: 6, xl: 8, xxl: 12 },
    radius: Radii { small: 0, control: 0, card: 0, panel: 0, track: 0, round: 0 },
    border: Borders { divider: 1, control: 0, card: 0, float: 1 },
    type_scale: TypeScale {
        caption_pct: 100,
        small_pct: 100,
        title_pct: 100,
        big_pct: 130,
        title_tracking_milli_em: 0,
        weights: Weights { regular: 400, emphasis: 600, heading: 600, display: 400 },
    },
    size: Sizes {
        control_pad: 4,
        field_pad: 2,
        compact: 20,
        row: 20,
        list_row: 20,
        menu_row: 20,
        toolbar: 20,
        statusline: 20,
        header: 20,
        tile: 20,
        check: 13,
        switch: SwitchSize { width: 30, height: 12, thumb_width: 13, thumb_height: 10, inset: 1 },
        track: 10,
        thumb_width: 2,
        thumb_height: 14,
        meter: 10,
        scrollbar: 4,
        tooltip_pad_y: 0,
        tooltip_pad_x: 6,
        popover_pad: 0,
        card_pad_y: 2,
        card_pad_x: 8,
        page_pad_y: 4,
        page_pad_x: 14,
        dialog_width: 300,
    },
    elevation: Elevation { card: None, float: None, window: None, compositor: None },
    focus: Focus::Invert,
    selection: Selection::Invert,
    icons: IconPolicy {
        decorative: false,
        stroke_milli_px: 1100,
        cap: Stroke::Square,
        round_join: false,
        scale_pct: 100,
    },
    animation: Animation { fast_ms: 0, reveal_ms: 0, easing: "linear" },
    terminal: Terminal { padding: 4, size_pct: 100, line_pct: 100, underline_cursor: true, blink: false },
};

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
            UiStyle::Modern => MODERN,
            UiStyle::Classic => CLASSIC,
            UiStyle::Soft => SOFT,
            UiStyle::Console => CONSOLE,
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

    #[test]
    fn the_animation_policy_is_per_style_and_gated_by_the_setting() {
        for style in UiStyle::ALL {
            let m = style.metrics();
            assert_eq!(m.motion, m.animation.fast_ms > 0 && m.animation.reveal_ms > 0, "{style:?}");
            assert_eq!(m.fast_ms(false), 0);
            assert_eq!(m.reveal_ms(false), 0);
        }
        assert_eq!(UiStyle::Classic.metrics().fast_ms(true), 0);
        assert_eq!(UiStyle::Console.metrics().reveal_ms(true), 0);
        assert!(UiStyle::Modern.metrics().fast_ms(true) > 0);
        assert!(UiStyle::Soft.metrics().reveal_ms(true) > UiStyle::Modern.metrics().reveal_ms(true));
    }

    #[test]
    fn console_is_text_first_with_no_decoration() {
        let m = UiStyle::Console.metrics();
        assert!(m.text_first && !m.icons.decorative);
        assert_eq!(m.radius, Radii { small: 0, control: 0, card: 0, panel: 0, track: 0, round: 0 });
        assert_eq!(m.elevation, Elevation { card: None, float: None, window: None, compositor: None });
        assert_eq!(m.focus, Focus::Invert);
        for style in [UiStyle::Modern, UiStyle::Classic, UiStyle::Soft] {
            let m = style.metrics();
            assert!(!m.text_first && m.icons.decorative, "{style:?}");
        }
    }

    #[test]
    fn density_orders_the_control_dimensions() {
        let h = |s: UiStyle| s.metrics().control_height;
        assert!(h(UiStyle::Console) < h(UiStyle::Modern));
        assert!(h(UiStyle::Modern) <= h(UiStyle::Classic));
        assert!(h(UiStyle::Classic) < h(UiStyle::Soft));
        for style in UiStyle::ALL {
            let m = style.metrics();
            assert!(m.size.row >= m.control_height, "{style:?}");
            assert!(m.size.toolbar >= m.control_height, "{style:?}");
            assert!(m.size.compact <= m.control_height, "{style:?}");
            assert!(m.space.xs <= m.space.sm && m.space.sm <= m.space.md && m.space.md <= m.space.lg);
            assert!(m.space.lg <= m.space.xl && m.space.xl <= m.space.xxl);
        }
        assert_eq!(UiStyle::Modern.metrics().density, Density::Compact);
        assert_eq!(UiStyle::Soft.metrics().density, Density::Comfortable);
        assert_eq!(UiStyle::Console.metrics().density, Density::Dense);
    }

    #[test]
    fn icon_scaling_follows_the_policy() {
        assert_eq!(UiStyle::Modern.metrics().icons.scaled(14), 14);
        assert_eq!(UiStyle::Soft.metrics().icons.scaled(14), 16);
        assert_eq!(UiStyle::Soft.metrics().icons.scaled(16), 18);
    }
}
