use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const fn hex(v: u32) -> Rgb {
        Rgb { r: ((v >> 16) & 0xff) as f32 / 255.0, g: ((v >> 8) & 0xff) as f32 / 255.0, b: (v & 0xff) as f32 / 255.0 }
    }

    pub fn parse(s: &str) -> Option<Rgb> {
        let s = s.strip_prefix('#').unwrap_or(s);
        (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok().map(Rgb::hex)).flatten()
    }

    pub fn to_u8(self) -> [u8; 3] {
        [to_byte(self.r), to_byte(self.g), to_byte(self.b)]
    }

    pub fn to_hex(self) -> String {
        let [r, g, b] = self.to_u8();
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    pub fn rgba(self, alpha: f32) -> String {
        let [r, g, b] = self.to_u8();
        format!("rgba({r},{g},{b},{:.3})", alpha.clamp(0.0, 1.0))
    }

    pub fn luminance(self) -> f32 {
        0.2126 * to_linear(self.r) + 0.7152 * to_linear(self.g) + 0.0722 * to_linear(self.b)
    }

    pub fn contrast(self, other: Rgb) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let (a, b) = (self.to_oklab(), other.to_oklab());
        let t = t.clamp(0.0, 1.0);
        Rgb::from_oklab([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t])
    }

    #[inline]
    pub fn lerp(self, other: Rgb, t: f32) -> Rgb {
        Rgb {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
        }
    }

    pub fn ensure_contrast(self, bg: Rgb, min: f32) -> Rgb {
        if self.contrast(bg) >= min {
            return self;
        }
        let (black, white) = (Rgb::hex(0x000000), Rgb::hex(0xffffff));
        let toward = |target: Rgb| -> Option<Rgb> {
            if target.contrast(bg) < min {
                return None;
            }
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..16 {
                let mid = (lo + hi) / 2.0;
                if self.mix(target, mid).contrast(bg) >= min { hi = mid } else { lo = mid }
            }
            Some(self.mix(target, hi))
        };

        let (first, second) = if self.luminance() >= bg.luminance() { (white, black) } else { (black, white) };
        toward(first)
            .or_else(|| toward(second))
            .unwrap_or_else(|| if white.contrast(bg) >= black.contrast(bg) { white } else { black })
    }

    pub fn to_oklab(self) -> [f32; 3] {
        let (r, g, b) = (to_linear(self.r), to_linear(self.g), to_linear(self.b));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    pub fn from_oklab([l, a, b]: [f32; 3]) -> Rgb {
        let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        Rgb {
            r: from_linear(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
            g: from_linear(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_),
            b: from_linear(-0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
        }
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn from_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        assert_eq!(Rgb::parse("#B7473D").unwrap().to_hex(), "#b7473d");
        assert!(Rgb::parse("#12345").is_none());
    }

    #[test]
    fn oklab_round_trip() {
        let c = Rgb::hex(0x84958b);
        let back = Rgb::from_oklab(c.to_oklab());
        assert_eq!(back.to_hex(), c.to_hex());
    }

    #[test]
    fn mix_endpoints() {
        let (a, b) = (Rgb::hex(0x141618), Rgb::hex(0xe2e0da));
        assert_eq!(a.mix(b, 0.0).to_hex(), "#141618");
        assert_eq!(a.mix(b, 1.0).to_hex(), "#e2e0da");
    }

    #[test]
    fn contrast_is_enforced() {
        let bg = Rgb::hex(0x6a6a6a);
        let fixed = Rgb::hex(0x808080).ensure_contrast(bg, 4.5);
        assert!(fixed.contrast(bg) >= 4.5);
    }
}
