use super::canvas::{Canvas, balance_lift, blend_px, fit_palette};
use super::encode::{Encoder, Levels, Search, build_palette};
use super::math::{Col, Rng, fbm, hex, lerp, mix, noise, pad, ramp, round, through, unit, upto};
use super::{Artwork, lighting, resolve};
use crate::wallpaper::{COLS, Environment, Frame, ROWS};
use mojave_core::phase::{Phase, Sun};

const W: usize = COLS;
const H: usize = ROWS;
const WF: f64 = W as f64;
const HF: f64 = H as f64;
const SKY: u8 = 0;
const HILL: u8 = 1;
const MTN: u8 = 2;
const LAKE: u8 = 3;
const POINT: u8 = 4;
const FORE: u8 = 5;
const HOR: f64 = 66.0;
const CX: f64 = 88.0;
const PEAK: f64 = 16.0;
const SKY_POS: [f64; 7] = [0.0, 0.3, 0.52, 0.68, 0.82, 0.93, 1.0];
const ANCHOR_SHAPE: [(usize, usize); 10] =
    [(8, 13), (2, 2), (3, 4), (6, 7), (3, 4), (7, 10), (2, 2), (3, 3), (2, 2), (2, 2)];
const PINES: [(f64, f64); 9] = [
    (4.0, 22.0),
    (10.0, 26.0),
    (16.0, 19.0),
    (23.0, 24.0),
    (29.0, 15.0),
    (35.0, 18.0),
    (41.0, 12.0),
    (47.0, 9.0),
    (53.0, 7.0),
];
const CRANES: [(f64, f64); 3] = [(0.0, 0.0), (11.0, 4.0), (21.0, -2.0)];

lighting! {
    pub struct Lighting {
        sky: [Col; 7],
        sun_haze: Col,
        sun_core: Col,
        sun_rim: Col,
        moon_core: Col,
        moon_rim: Col,
        moon_haze: Col,
        star: Col,
        far_hill: [Col; 2],
        snow: [Col; 3],
        rock: [Col; 3],
        near_hill: [Col; 2],
        lake_tint: Col,
        glint: Col,
        beak: Col,
        point: Col,
        pine: [Col; 2],
        ink: Col,
        dusk: Col,
        mist: Col,
        crane: Col,
        crane_dark: Col,
        ripple: Col,
        ripple_dark: Col,
        lantern_col: Col,
        anchors: [[Col; 8]; 10],
        sun_pos: [f64; 2],
        sun_vis: f64,
        sun_r: f64,
        glow: f64,
        glow_r: f64,
        moon_pos: [f64; 2],
        moon_vis: f64,
        moon_glow: f64,
        stars: f64,
        glint_x: f64,
        path_amt: f64,
        lake_dim: f64,
        lit_dir: f64,
        mist_amt: f64,
        crane_vis: f64,
        ripple_amt: f64,
        lantern: f64,
        balance: f64,
        lift: f64,
    }
}

impl Lighting {
    pub const NATIVE: Lighting = Lighting {
        sky: [hex(0x4f5a9a), hex(0x6a64a6), hex(0x8a74b0), hex(0xb884b4), hex(0xe59bb0), hex(0xffbf96), hex(0xffdca0)],
        sun_haze: hex(0xffdca0),
        sun_core: hex(0xfff8e0),
        sun_rim: hex(0xffeab0),
        moon_core: hex(0xf4f6ff),
        moon_rim: hex(0xd6def4),
        moon_haze: hex(0xaab8e8),
        star: hex(0xe8eeff),
        far_hill: [hex(0x7a6aa0), hex(0x5c5490)],
        snow: [hex(0xc7c3e6), hex(0xfff2ea), hex(0xe6dcf0)],
        rock: [hex(0x565a98), hex(0x8a76ae), hex(0x857ab4)],
        near_hill: [hex(0x4a4678), hex(0x3e4280)],
        lake_tint: hex(0x2b2f5c),
        glint: hex(0xffd48a),
        beak: hex(0xffd48a),
        point: hex(0x1c1a33),
        pine: [hex(0x1e2a3a), hex(0x2c3a48)],
        ink: hex(0x110f22),
        dusk: hex(0x2a2440),
        mist: hex(0xf0c0c8),
        crane: hex(0xfff2ea),
        crane_dark: hex(0x2a2440),
        ripple: hex(0x8a6c98),
        ripple_dark: hex(0x1f2348),
        lantern_col: hex(0xffc766),
        anchors: [
            pad(&[0x3c4a86, 0x4f5a9a, 0x5e5c9e, 0x8a74b0, 0xb884b4, 0xe59bb0, 0xffbf96, 0xffdca0]),
            pad(&[0xfff8e0, 0xffeab0]),
            pad(&[0x7a6aa0, 0x5c5490, 0x4a4678]),
            pad(&[0x3e4280, 0x4b4f8a, 0x565a98, 0x6b64a0, 0x8a76ae, 0x9a86b8]),
            pad(&[0xc7c3e6, 0xe6dcf0, 0xfff2ea]),
            pad(&[0x1f2348, 0x2b2f5c, 0x3c3f72, 0x5a5288, 0x8a6c98, 0xc48aa0, 0xe8a890]),
            pad(&[0xffd48a, 0xf0b080]),
            pad(&[0x110f22, 0x1c1a33, 0x2a2440]),
            pad(&[0x1e2a3a, 0x2c3a48]),
            pad(&[0xf0c0c8, 0xd8b0c8]),
        ],
        sun_pos: [150.0, 50.0],
        sun_vis: 1.0,
        sun_r: 7.0,
        glow: 0.6,
        glow_r: 48.0,
        moon_pos: [132.0, 24.0],
        moon_vis: 0.0,
        moon_glow: 0.0,
        stars: 0.0,
        glint_x: 150.0,
        path_amt: 0.75,
        lake_dim: 1.0,
        lit_dir: 1.0,
        mist_amt: 0.55,
        crane_vis: 1.0,
        ripple_amt: 1.0,
        lantern: 0.0,
        balance: 0.0,
        lift: 1.0,
    };

    pub const DAYLIGHT: Lighting = Lighting {
        sky: [hex(0x4f92e2), hex(0x62a4ea), hex(0x7db8f0), hex(0x9accf4), hex(0xb6dcf8), hex(0xd0ecfb), hex(0xe6f6fd)],
        sun_haze: hex(0xfff6d2),
        sun_core: hex(0xffffff),
        sun_rim: hex(0xfff3b8),
        far_hill: [hex(0x8aa4c8), hex(0x7690b8)],
        snow: [hex(0xc2cfe8), hex(0xffffff), hex(0xe8f0fb)],
        rock: [hex(0x4a5b86), hex(0x7f94ba), hex(0x93a9cc)],
        near_hill: [hex(0x3f6c5a), hex(0x335a4c)],
        lake_tint: hex(0x1b4a86),
        glint: hex(0xffffff),
        beak: hex(0xff9a4a),
        point: hex(0x143024),
        pine: [hex(0x1a3a2a), hex(0x2e5c3c)],
        ink: hex(0x10261e),
        dusk: hex(0x1f4232),
        mist: hex(0xffffff),
        crane: hex(0xffffff),
        crane_dark: hex(0x46566e),
        ripple: hex(0xb6d6f4),
        ripple_dark: hex(0x1d4a84),
        sun_pos: [128.0, 20.0],
        sun_r: 6.0,
        glow: 0.35,
        glow_r: 40.0,
        glint_x: 128.0,
        path_amt: 0.55,
        lake_dim: 0.8,
        lit_dir: 0.7,
        mist_amt: 0.16,
        balance: 0.75,
        lift: 0.4,
        ..Lighting::NATIVE
    };

    pub const DUSK: Lighting = Lighting {
        sky: [hex(0x24266a), hex(0x44357e), hex(0x7a407c), hex(0xb84e6c), hex(0xe86e4a), hex(0xff9a4a), hex(0xffc274)],
        sun_haze: hex(0xffa858),
        sun_core: hex(0xfff0c0),
        sun_rim: hex(0xffc47c),
        far_hill: [hex(0x7a4876), hex(0x5a3868)],
        snow: [hex(0x9a6a9c), hex(0xffc2a2), hex(0xd88ca2)],
        rock: [hex(0x382e66), hex(0x8a5886), hex(0x7a5a92)],
        near_hill: [hex(0x2e2858), hex(0x3a2c60)],
        lake_tint: hex(0x3a2a5c),
        glint: hex(0xffb070),
        beak: hex(0xffb070),
        point: hex(0x1a1030),
        pine: [hex(0x160e2a), hex(0x2c1c42)],
        ink: hex(0x120a22),
        dusk: hex(0x2a1a3c),
        mist: hex(0xf0a2a4),
        crane: hex(0xffd8c2),
        crane_dark: hex(0x3a2a4c),
        ripple: hex(0xc48298),
        ripple_dark: hex(0x2a1a4a),
        sun_pos: [30.0, 60.0],
        glow: 0.8,
        glow_r: 62.0,
        glint_x: 30.0,
        path_amt: 0.85,
        lit_dir: -0.9,
        mist_amt: 0.42,
        balance: 0.4,
        lift: 0.7,
        ..Lighting::NATIVE
    };

    pub const NIGHT: Lighting = Lighting {
        sky: [hex(0x04061a), hex(0x070c2a), hex(0x0a1438), hex(0x14224e), hex(0x243a74), hex(0x3a5496), hex(0x5874b6)],
        sun_haze: hex(0x5874b6),
        far_hill: [hex(0x1c2652), hex(0x141c44)],
        snow: [hex(0x2e3a6a), hex(0x7a8cc0), hex(0x46568a)],
        rock: [hex(0x0e1434), hex(0x222c5e), hex(0x202c5c)],
        near_hill: [hex(0x0c1230), hex(0x0a0f28)],
        lake_tint: hex(0x060a20),
        glint: hex(0xc8d4ff),
        point: hex(0x060a1e),
        pine: [hex(0x050918), hex(0x34488c)],
        ink: hex(0x0a0f26),
        dusk: hex(0x161e46),
        mist: hex(0x8a9ad0),
        ripple: hex(0x3c4c88),
        ripple_dark: hex(0x060a1c),
        sun_vis: 0.0,
        glow: 0.0,
        moon_vis: 1.0,
        moon_glow: 0.5,
        stars: 1.0,
        glint_x: 132.0,
        path_amt: 0.7,
        lit_dir: 0.6,
        mist_amt: 0.3,
        crane_vis: 0.0,
        ripple_amt: 0.7,
        lantern: 1.0,
        balance: 0.3,
        lift: 1.35,
        ..Lighting::NATIVE
    };

    fn for_phase(phase: Phase, _sun: Sun) -> Lighting {
        match phase {
            Phase::Dawn => Lighting::NATIVE,
            Phase::Daylight => Lighting::DAYLIGHT,
            Phase::Dusk => Lighting::DUSK,
            Phase::Night => Lighting::NIGHT,
        }
    }

    fn extras(&self) -> [Col; 12] {
        [
            self.sun_core,
            self.sun_rim,
            self.moon_core,
            self.moon_rim,
            self.crane,
            self.crane_dark,
            self.beak,
            self.glint,
            self.ripple,
            self.ripple_dark,
            self.ink,
            self.lantern_col,
        ]
    }
}

struct Reed {
    x: f64,
    h: f64,
    ph: f64,
    base: f64,
}

struct Layout {
    stars: Vec<(f64, f64, f64)>,
    reeds: Vec<Reed>,
    ripples: Vec<(f64, f64)>,
}

impl Layout {
    fn new() -> Self {
        let reeds = (0..20)
            .map(|i| {
                let i = f64::from(i);
                let x = 150.0 + i * 2.1 + (i * 7.1).sin() * 1.5;
                Reed {
                    x,
                    h: 5.0 + ((i * 37.0) % 9.0) + unit((i - 6.0) / 14.0) * 6.0,
                    ph: i * 0.61,
                    base: shore(x) + 1.0,
                }
            })
            .collect();
        let ripples = (0..30)
            .map(|i| {
                let i = f64::from(i);
                (((i * 73.0) % 97.0) / 97.0, ((i * 41.0) % 53.0) / 53.0)
            })
            .collect();
        let mut r = Rng::new(5);
        let stars = (0..170)
            .map(|_| {
                let x = (r.next() * WF).floor();
                let y = (r.next().powf(1.7) * (HOR - 8.0)).floor();
                (x, y, 0.3 + 0.7 * r.next())
            })
            .collect();
        Layout { stars, reeds, ripples }
    }
}

fn far_top(x: f64) -> f64 {
    57.0 + 3.0 * (x / 13.0 + 1.0).sin() + 2.5 * fbm(x / 18.0, 2.0, 3, 4)
}

fn near_top(x: f64) -> f64 {
    62.0 + 2.0 * (x / 9.0 + 3.0).sin() + 2.0 * fbm(x / 10.0, 5.0, 3, 8)
}

fn mountain_top(x: f64) -> f64 {
    let d = (x - CX).abs();
    if d < 6.0 {
        return PEAK + if d < 2.0 { 1.0 } else { 0.0 };
    }
    let s = unit((d - 6.0) / 82.0);
    PEAK + (HOR - PEAK) * (1.0 - (1.0 - s).powf(1.75)) + if x < CX { 0.6 } else { 0.0 }
}

fn snow_line(x: f64) -> f64 {
    31.0 + 6.0 * fbm(x / 2.2, 9.0, 3, 21) + 4.0 * (x * 0.9).sin() * (x * 0.23).sin() + (x - CX).abs() * 0.05
}

fn point_top(x: f64) -> f64 {
    64.0 - 3.0 * unit(1.0 - x / 60.0) + 0.5 * noise(x / 3.0, 1.0, 0)
}

fn shore(x: f64) -> f64 {
    101.0 + 2.0 * (x / 17.0).sin() + 1.5 * fbm(x / 6.0, 7.0, 3, 2) - unit((x - 150.0) / 40.0) * 6.0
}

fn paint(l: &Lighting, layout: &Layout) -> Canvas {
    let mut cv = Canvas::new(W, H);
    for y in upto(0.0, HOR) {
        for x in upto(0.0, WF) {
            let c = ramp(&SKY_POS, &l.sky, y / HOR);
            let d = (x - l.sun_pos[0]).hypot((y - l.sun_pos[1]) * 1.4);
            let mut c = mix(c, l.sun_haze, unit(1.0 - d / l.glow_r) * l.glow);
            if l.moon_glow > 0.0 {
                let dm = (x - l.moon_pos[0]).hypot(y - l.moon_pos[1]);
                c = mix(c, l.moon_haze, unit(1.0 - dm / 17.0) * l.moon_glow);
            }
            cv.put(x, y, c, Some(SKY));
        }
    }
    for x in upto(0.0, WF) {
        let ft = far_top(x);
        for y in upto(ft.floor(), HOR) {
            cv.put(x, y, mix(l.far_hill[0], l.far_hill[1], unit((y - ft) / 8.0)), Some(HILL));
        }
    }
    for x in upto(0.0, WF) {
        let lit = unit((l.lit_dir * (x - CX) + 8.0) / 50.0);
        let sl = snow_line(x);
        for y in upto(mountain_top(x).floor().max(0.0), HOR) {
            if y < sl {
                let n = noise(x / 1.5, y / 3.0, 5);
                let ridge = if ((x - CX) * 0.55 + y * 0.05).sin() > 0.55 && x < CX + 30.0 { 0.25 } else { 0.0 };
                let c = mix(l.snow[0], l.snow[1], unit(lit * 1.3 - ridge + (n - 0.5) * 0.3));
                cv.put(x, y, mix(c, l.snow[2], 0.15), Some(MTN));
            } else {
                let k = unit((y - sl) / 26.0);
                let n = fbm(x / 4.0, y / 4.0, 3, 13);
                let mut c = mix(l.rock[0], l.rock[1], unit(lit * 0.9 + (n - 0.5) * 0.4));
                c = mix(c, l.rock[2], unit(k * 0.5) * (1.0 - lit * 0.5));
                cv.put(x, y, c, Some(MTN));
            }
        }
    }
    for x in upto(0.0, WF) {
        let nt = near_top(x);
        for y in upto(nt.floor(), HOR) {
            cv.put(x, y, mix(l.near_hill[0], l.near_hill[1], unit((y - nt) / 4.0)), Some(HILL));
        }
    }
    for y in upto(HOR, HF) {
        for x in upto(0.0, WF) {
            let sy = round(HOR - 1.0 - (y - HOR) * 1.5).max(0.0);
            let k = (y - HOR) / (HF - HOR);
            let mut c = cv.get(sy as usize * W + x as usize);
            c = mix(c, l.lake_tint, (0.12 + 0.3 * k) * l.lake_dim);
            let sd = (x - l.glint_x).abs() / (3.0 + k * 10.0);
            let band = noise(x / 6.0, y * 0.8, 3);
            if sd < 1.0 && band > 0.45 {
                c = mix(c, l.glint, (1.0 - sd) * l.path_amt);
            }
            cv.put(x, y, c, Some(LAKE));
        }
    }
    if l.stars > 0.0 {
        for &(x, y, b) in &layout.stars {
            let a = unit(b * l.stars);
            let spots: &[(f64, f64, f64)] =
                if b > 0.93 { &[(0.0, 0.0, 1.0), (1.0, 0.0, 0.45)] } else { &[(0.0, 0.0, 1.0)] };
            for &(dx, dy, k) in spots {
                let Some(i) = cv.index_round(x + dx, y + dy).filter(|&i| cv.mask[i] == SKY) else { continue };
                cv.set(i, mix(cv.get(i), l.star, a * k));
                let ly = round(HOR + (HOR - 1.0 - (y + dy)) / 1.5);
                if let Some(j) = cv.index_round(x + dx, ly).filter(|&j| cv.mask[j] == LAKE) {
                    cv.set(j, mix(cv.get(j), l.star, a * k * 0.22));
                }
            }
        }
    }
    for x in upto(0.0, 62.0) {
        for y in upto(point_top(x).floor(), 69.0 - x / 30.0) {
            cv.put(x, y, l.point, Some(POINT));
        }
    }
    for (px, h) in PINES {
        let base = point_top(px);
        for j in upto(0.0, h) {
            let y = round(base - j);
            let w = (round((h - j) * 0.28 + if j % 3.0 == 0.0 { 1.0 } else { 0.0 })).max(0.0);
            for x in through(px - w, px + w) {
                cv.put(x, y, if x > px + w - 1.0 && w > 1.0 { l.pine[1] } else { l.pine[0] }, Some(POINT));
            }
        }
    }
    for x in upto(0.0, 62.0) {
        for y in upto(HOR, HF) {
            let sy = round(HOR - 1.0 - (y - HOR) * 1.5) + 2.0;
            if sy >= 0.0 && cv.mask[sy as usize * W + x as usize] == POINT {
                let c = mix(cv.get(y as usize * W + x as usize), l.ink, 0.75);
                cv.put(x, y, c, Some(LAKE));
            }
        }
    }
    for x in upto(0.0, WF) {
        for y in upto(shore(x).floor(), HF) {
            cv.put(x, y, if fbm(x / 3.0, y / 3.0, 2, 31) > 0.55 { l.dusk } else { l.ink }, Some(FORE));
        }
    }
    cv
}

fn composite(base: &Canvas, l: &Lighting, layout: &Layout) -> Canvas {
    let mut cv = Canvas::new(W, H);
    cv.rgb.copy_from_slice(&base.rgb);
    cv.mask.copy_from_slice(&base.mask);
    animate(&mut cv, l, layout, 0.0);
    cv
}

struct Built {
    lighting: Lighting,
    base: Canvas,
    encoder: Encoder,
}

impl Built {
    fn new(lighting: Lighting, layout: &Layout) -> Self {
        let mut base = paint(&lighting, layout);
        if lighting.balance > 0.0 {
            balance_lift(&mut base, lighting.balance, lighting.lift);
        }
        let encoder = if lighting == Lighting::NATIVE {
            let pal = build_palette(&lighting.anchors, &ANCHOR_SHAPE);
            Encoder::seeded_with(
                pal,
                Levels::Classic,
                Search::Exact,
                &composite(&base, &lighting, layout).rgb,
                &base.rgb,
            )
        } else {
            let pal = fit_palette(&base, 50, &lighting.extras(), 62);
            Encoder::seeded_with(pal, Levels::Ink, Search::Integer, &composite(&base, &lighting, layout).rgb, &base.rgb)
        };
        Built { lighting, base, encoder }
    }
}

pub struct Fuji {
    layout: Layout,
    built: Option<Built>,
    work: Canvas,
}

impl Fuji {
    pub fn new() -> Self {
        Fuji { layout: Layout::new(), built: None, work: Canvas::new(W, H) }
    }
}

fn add(cv: &mut Canvas, x: f64, y: f64, c: Col, a: f64, upto: u8) {
    if let Some(i) = cv.index_round(x, y).filter(|&i| cv.mask[i] <= upto) {
        blend_px(&mut cv.rgb, i, c, a);
    }
}

fn animate(cv: &mut Canvas, l: &Lighting, layout: &Layout, t: f64) {
    if l.sun_vis > 0.01 {
        let (s, r) = (l.sun_pos, l.sun_r);
        for y in through(s[1] - r - 1.0, s[1] + r) {
            for x in through(s[0] - r - 1.0, s[0] + r + 1.0) {
                let d = (x - s[0]).hypot(y - s[1]);
                if d < r {
                    add(cv, x, y, if d < r - 1.5 { l.sun_core } else { l.sun_rim }, l.sun_vis, SKY);
                }
            }
        }
    }
    if l.moon_vis > 0.01 {
        let (s, r) = (l.moon_pos, 5.0);
        for y in through(s[1] - r - 1.0, s[1] + r) {
            for x in through(s[0] - r - 1.0, s[0] + r + 1.0) {
                let d = (x - s[0]).hypot(y - s[1]);
                if d < r {
                    add(cv, x, y, if d < r - 1.2 { l.moon_core } else { l.moon_rim }, l.moon_vis, SKY);
                }
            }
        }
    }
    for y in upto(50.0, HOR) {
        for x in upto(0.0, WF) {
            let n = fbm(x / 26.0 - t * 0.05, y / 3.5, 3, 7);
            let a = unit((n - 0.45) * 2.4) * l.mist_amt * (((y - 50.0) / 16.0) * std::f64::consts::PI).sin();
            if a > 0.03 {
                add(cv, x, y, l.mist, a, MTN);
            }
        }
    }
    let ct = ((t + 8.0) % 34.0) / 34.0;
    let cx0 = lerp(WF + 30.0, -30.0, ct);
    let cy0 = 9.0 + (ct * 5.0).sin() * 2.0;
    let cv_ = l.crane_vis;
    for (k, (ox, oy)) in CRANES.iter().enumerate().filter(|_| cv_ > 0.01) {
        let k = k as f64;
        let x = round(cx0 + ox);
        let y = round(cy0 + oy + (t * 0.9 + k).sin() * 0.8);
        let f = (t * 3.2 + k * 1.3).sin();
        for j in through(-2.0, 3.0) {
            add(cv, x + j, y, l.crane, cv_, 255);
        }
        for j in through(3.0, 6.0) {
            add(cv, x - j, y - if j > 5.0 { 1.0 } else { 0.0 }, l.crane, cv_, 255);
        }
        add(cv, x - 7.0, y - 1.0, l.beak, cv_, 255);
        add(cv, x + 4.0, y + 1.0, l.crane_dark, cv_, 255);
        add(cv, x + 5.0, y + 1.0, l.crane_dark, 0.8 * cv_, 255);
        let tip = round(-5.0 * f);
        for j in through(0.0, 4.0) {
            add(cv, x + j * 0.5, y + round(tip * j / 4.0), if j > 2.0 { l.crane_dark } else { l.crane }, cv_, 255);
        }
        add(cv, x - 1.0, y + round(tip / 3.0), l.crane, cv_, 255);
    }
    for &(u, ph) in &layout.ripples {
        let p = (ph + t * 0.035) % 1.0;
        let y = round(HOR + 2.0 + (HF - HOR - 6.0) * p.powf(1.5));
        let len = 3.0 + 22.0 * p;
        let x0 = u * (WF + 30.0) - 15.0 + (t * 0.2 + u * 9.0).sin() * 4.0;
        let near_sun = (x0 - l.glint_x).abs() < 14.0 + p * 10.0;
        let lc = if near_sun { l.glint } else { l.ripple };
        for x in upto(round(x0 - len / 2.0), x0 + len / 2.0) {
            add(cv, x, y, lc, 0.6 * l.ripple_amt, LAKE);
            add(cv, x, y + 1.0, l.ripple_dark, 0.45 * l.ripple_amt, LAKE);
        }
    }
    let bx = round(lerp(-24.0, WF + 24.0, ((t + 30.0) % 70.0) / 70.0));
    let by = 86.0;
    for j in upto(1.0, 14.0) {
        add(cv, bx - 12.0 - j * 1.6, by + 1.0 + (j / 3.0).floor(), l.ripple, 0.7 - j * 0.04, LAKE);
        add(cv, bx - 12.0 - j * 1.6, by - (j / 4.0).floor(), l.ripple, 0.5 - j * 0.03, LAKE);
    }
    for x in through(-11.0, 11.0) {
        add(cv, bx + x, by, l.ink, 1.0, 255);
        if x.abs() < 10.0 {
            add(cv, bx + x, by + 1.0, l.ink, 1.0, 255);
        }
        if x.abs() < 8.0 {
            add(cv, bx + x, by + 2.0, l.ink, 1.0, 255);
        }
        add(cv, bx + x, by + 4.0, l.ink, 0.45, LAKE);
    }
    add(cv, bx - 12.0, by - 1.0, l.ink, 1.0, 255);
    add(cv, bx + 12.0, by - 1.0, l.ink, 1.0, 255);
    add(cv, bx - 13.0, by - 2.0, l.ink, 1.0, 255);
    for x in through(-6.0, -1.0) {
        for y in through(1.0, 3.0) {
            add(cv, bx + x, by - y, l.ink, 1.0, 255);
        }
    }
    for j in through(1.0, 7.0) {
        add(cv, bx + 3.0, by - j, l.ink, 1.0, 255);
        if j < 5.0 {
            add(cv, bx + 4.0, by - j, l.ink, 1.0, 255);
        }
    }
    for x in through(1.0, 6.0) {
        add(cv, bx + x, by - 8.0, l.ink, 1.0, 255);
    }
    add(cv, bx + 3.0, by - 9.0, l.ink, 1.0, 255);
    add(cv, bx + 4.0, by - 9.0, l.ink, 1.0, 255);
    let lean = (t * 0.8).sin() * 2.0;
    for j in upto(0.0, 16.0) {
        add(cv, bx + 5.0 + lean * (j / 12.0) - j * 0.35, by - 4.0 + j, l.ink, 0.9, 255);
    }
    for j in through(1.0, 6.0) {
        add(cv, bx + 2.0, by + 3.0 + j, l.ink, 0.35, LAKE);
    }
    if l.lantern > 0.01 {
        let (lx, ly) = (bx + 12.0, by - 3.0);
        for dy in through(-3.0, 3.0) {
            for dx in through(-3.0, 3.0) {
                let d = (dx * dx + dy * dy).sqrt();
                if d < 3.2 {
                    add(cv, lx + dx, ly + dy, l.lantern_col, l.lantern * (1.0 - d / 3.2).powf(1.4), 255);
                }
            }
        }
        for j in through(0.0, 6.0) {
            add(cv, lx, by + 5.0 + j, l.lantern_col, l.lantern * 0.55 * (1.0 - j / 7.0), LAKE);
        }
    }
    for r in &layout.reeds {
        let sway = (t * 1.1 + r.ph).sin() * 1.6 + (t * 0.37 + r.x * 0.1).sin() * 1.2;
        for j in upto(0.0, r.h) {
            let k = j / r.h;
            add(cv, r.x + sway * k * k, r.base - j, if k > 0.8 { l.dusk } else { l.ink }, 1.0, 255);
        }
    }
}

impl Artwork for Fuji {
    fn render(&mut self, env: &Environment, t: f64, frame: &mut Frame) {
        let lighting = resolve(env, Lighting::for_phase);
        if self.built.as_ref().is_none_or(|b| b.lighting != lighting) {
            let built = Built::new(lighting, &self.layout);
            self.work.mask.copy_from_slice(&built.base.mask);
            frame.palette = built.encoder.palette();
            self.built = Some(built);
        }
        let Some(built) = &mut self.built else { return };
        self.work.rgb.copy_from_slice(&built.base.rgb);
        animate(&mut self.work, &built.lighting, &self.layout, t);
        built.encoder.encode(&self.work.rgb, &mut frame.cells);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sun() -> Sun {
        Sun { elevation: 0.0, progress: 0.0 }
    }

    #[test]
    fn dawn_is_the_native_lighting() {
        assert_eq!(Lighting::for_phase(Phase::Dawn, sun()), Lighting::NATIVE);
    }

    #[test]
    fn phases_change_the_scene_not_only_its_tint() {
        let native = Lighting::NATIVE;
        let day = Lighting::for_phase(Phase::Daylight, sun());
        let dusk = Lighting::for_phase(Phase::Dusk, sun());
        let night = Lighting::for_phase(Phase::Night, sun());
        assert!(day.sun_pos[1] < native.sun_pos[1] && day.mist_amt < native.mist_amt);
        assert!(dusk.sun_pos[0] < native.sun_pos[0] && dusk.lit_dir < 0.0);
        assert!(night.sun_vis == 0.0 && night.moon_vis == 1.0 && night.stars > 0.0);
        assert!(night.crane_vis == 0.0 && night.lantern > 0.0);
        assert!(native.stars == 0.0 && native.moon_vis == 0.0 && native.lantern == 0.0);
    }
}
