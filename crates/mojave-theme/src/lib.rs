pub mod color;
pub mod export;
#[cfg(feature = "images")]
pub mod library;
mod scene;
pub mod wallpaper;

use mojave_core::phase::{Phase, PhaseState, Sun};

pub use color::Rgb;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg: Rgb,
    pub surface: Rgb,
    pub elevated: Rgb,
    pub fg: Rgb,
    pub accent: Rgb,
    pub accent2: Rgb,
}

const fn rgb(v: u32) -> Rgb {
    Rgb::hex(v)
}

pub const GRAPHITE: Palette = Palette {
    bg: rgb(0x141618),
    surface: rgb(0x202326),
    elevated: rgb(0x303438),
    fg: rgb(0xE2E0DA),
    accent: rgb(0xB7473D),
    accent2: rgb(0x84958B),
};

pub fn phase_palette(phase: Phase) -> Palette {
    match phase {
        Phase::Dawn => Palette {
            bg: rgb(0xCEC6B9),
            surface: rgb(0xE3DDD3),
            elevated: rgb(0xEDE8E0),
            fg: rgb(0x2A2623),
            accent: rgb(0xA14B37),
            accent2: rgb(0x687A6E),
        },
        Phase::Daylight => Palette {
            bg: rgb(0xC9CDD0),
            surface: rgb(0xDEE1E3),
            elevated: rgb(0xE9EBEC),
            fg: rgb(0x1D2023),
            accent: rgb(0xA3402F),
            accent2: rgb(0x5A6E64),
        },
        Phase::Dusk => Palette {
            bg: rgb(0x1A1715),
            surface: rgb(0x26211E),
            elevated: rgb(0x362F2A),
            fg: rgb(0xE7DED3),
            accent: rgb(0xB86A42),
            accent2: rgb(0x8B9483),
        },
        Phase::Night => GRAPHITE,
    }
}

impl Palette {
    pub fn mix(&self, o: &Palette, t: f32) -> Palette {
        Palette {
            bg: self.bg.mix(o.bg, t),
            surface: self.surface.mix(o.surface, t),
            elevated: self.elevated.mix(o.elevated, t),
            fg: self.fg.mix(o.fg, t),
            accent: self.accent.mix(o.accent, t),
            accent2: self.accent2.mix(o.accent2, t),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Appearance {
    pub state: PhaseState,
    pub palette: Palette,
    pub sun: Sun,
}

impl Appearance {
    pub fn resolve(state: PhaseState, sun: Sun) -> Self {
        let (a, b) = (phase_palette(state.from), phase_palette(state.to));

        let flips = (a.surface.luminance() < 0.2) != (b.surface.luminance() < 0.2);
        let ui_t = if flips { ((state.t - 0.5) * 2.5 + 0.5).clamp(0.0, 1.0) } else { state.t };
        Self { state, palette: a.mix(&b, ui_t), sun }
    }

    pub fn fixed(phase: Phase, sun: Sun) -> Self {
        Self::resolve(PhaseState::fixed(phase), sun)
    }

    pub fn blend(&self, o: &Appearance, t: f32) -> Appearance {
        let t = t.clamp(0.0, 1.0);
        Appearance {
            state: if t < 1.0 { self.state } else { o.state },
            palette: self.palette.mix(&o.palette, t),
            sun: Sun {
                elevation: self.sun.elevation + (o.sun.elevation - self.sun.elevation) * t,
                progress: self.sun.progress + (o.sun.progress - self.sun.progress) * t,
            },
        }
    }

    pub fn is_dark(&self) -> bool {
        self.palette.surface.luminance() < 0.2
    }

    pub fn tokens(&self) -> Tokens {
        Tokens::derive(&self.palette)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tokens {
    pub bg: Rgb,
    pub surface: Rgb,
    pub elevated: Rgb,
    pub sunken: Rgb,
    pub fg: Rgb,
    pub fg_muted: Rgb,
    pub fg_dim: Rgb,
    pub border: Rgb,
    pub border_strong: Rgb,
    pub hover: Rgb,
    pub active: Rgb,
    pub accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_soft: Rgb,
    pub accent_fg: Rgb,
    pub accent2: Rgb,
    pub dark: bool,
}

impl Tokens {
    pub fn derive(p: &Palette) -> Tokens {
        let dark = p.surface.luminance() < 0.2;
        let fg = p.fg.ensure_contrast(p.surface, 7.0);
        let accent = p.accent.ensure_contrast(p.surface, 3.0);
        let on_accent = if accent.contrast(Rgb::hex(0xffffff)) >= accent.contrast(Rgb::hex(0x111111)) {
            Rgb::hex(0xF4F2EE)
        } else {
            Rgb::hex(0x141618)
        };
        Tokens {
            bg: p.bg,
            surface: p.surface,
            elevated: p.elevated,
            sunken: p.surface.mix(p.bg, if dark { 0.6 } else { 0.35 }),
            fg,
            fg_muted: fg.mix(p.surface, 0.30).ensure_contrast(p.surface, 4.5),
            fg_dim: fg.mix(p.surface, 0.52).ensure_contrast(p.surface, 2.6),
            border: p.surface.mix(fg, if dark { 0.12 } else { 0.14 }),
            border_strong: p.surface.mix(fg, if dark { 0.24 } else { 0.26 }),
            hover: p.surface.mix(fg, 0.06),
            active: p.surface.mix(fg, 0.11),
            accent,
            accent_hover: accent.mix(fg, 0.12),
            accent_soft: p.surface.mix(accent, 0.22),
            accent_fg: on_accent,
            accent2: p.accent2.ensure_contrast(p.surface, 2.6),
            dark,
        }
    }

    pub fn entries(&self) -> [(&'static str, Rgb); 16] {
        [
            ("bg", self.bg),
            ("surface", self.surface),
            ("elevated", self.elevated),
            ("sunken", self.sunken),
            ("fg", self.fg),
            ("fg-muted", self.fg_muted),
            ("fg-dim", self.fg_dim),
            ("border", self.border),
            ("border-strong", self.border_strong),
            ("hover", self.hover),
            ("active", self.active),
            ("accent", self.accent),
            ("accent-hover", self.accent_hover),
            ("accent-soft", self.accent_soft),
            ("accent-fg", self.accent_fg),
            ("accent2", self.accent2),
        ]
    }

    pub fn gtk_css(&self) -> String {
        let mut s = String::with_capacity(720);
        for (name, c) in self.entries() {
            s.push_str("@define-color mj_");
            s.push_str(&name.replace('-', "_"));
            s.push(' ');
            s.push_str(&c.to_hex());
            s.push_str(";\n");
        }
        let shadow = if self.dark { 0.45 } else { 0.18 };
        s.push_str(&format!("@define-color mj_shadow {};\n", Rgb::hex(0).rgba(shadow)));
        s.push_str(&format!("@define-color mj_scrim {};\n", self.bg.rgba(0.42)));
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sun() -> Sun {
        Sun { elevation: 0.5, progress: 0.5 }
    }

    #[test]
    fn night_is_reference_graphite() {
        let t = Appearance::fixed(Phase::Night, sun()).tokens();
        assert_eq!(t.bg.to_hex(), "#141618");
        assert_eq!(t.surface.to_hex(), "#202326");
        assert_eq!(t.accent.to_hex(), "#b7473d");
        assert!(t.dark);
    }

    #[test]
    fn text_stays_legible_through_every_transition() {
        for from in Phase::ALL {
            let to = from.next();
            for step in 0..=20 {
                let state = PhaseState { from, to, t: step as f32 / 20.0 };
                let t = Appearance::resolve(state, sun()).tokens();

                let floor = if step == 0 || step == 20 { 7.0 } else { 4.5 };
                assert!(t.fg.contrast(t.surface) >= floor, "{from}->{to} at {step}: fg");
                assert!(t.fg_muted.contrast(t.surface) >= 3.0, "{from}->{to} at {step}: muted");
                assert!(t.accent_fg.contrast(t.accent) >= 3.0, "{from}->{to} at {step}: on accent");
            }
        }
    }

    #[test]
    fn css_names_every_token() {
        let css = Appearance::fixed(Phase::Dusk, sun()).tokens().gtk_css();
        assert!(css.contains("@define-color mj_fg_muted #"));
        assert!(css.contains("@define-color mj_scrim rgba("));
        assert_eq!(css.lines().count(), 18);
    }
}
