use super::canvas::Canvas;
use super::encode::{Encoder, Levels, Search, build_palette};
use super::math::{Col, Rng, fbm, hash, hex, lerp, mix, noise, pad, ramp, round, through, unit, upto};
use super::{Artwork, lighting, resolve};
use crate::wallpaper::{COLS, Environment, Frame, ROWS};
use mojave_core::phase::{Phase, Sun};

const W: usize = COLS;
const H: usize = ROWS;
const WF: f64 = W as f64;
const HF: f64 = H as f64;
const HZ: f64 = 42.0;
const SKY_POS: [f64; 3] = [0.0, 0.5, 1.0];
const SEA_POS: [f64; 4] = [0.0, 0.25, 0.6, 1.0];
const ROCK_POS: [f64; 4] = [0.0, 0.25, 0.6, 1.0];
const GLINT_POS: [f64; 3] = [0.0, 0.5, 1.0];
const ANCHOR_SHAPE: [(usize, usize); 10] =
    [(5, 8), (5, 9), (2, 2), (5, 6), (3, 3), (5, 6), (2, 2), (3, 3), (2, 2), (2, 2)];
const CLOUDS: [(f64, f64, f64, f64); 3] = [(0.1, 10.0, 40.0, 0.8), (0.55, 6.0, 30.0, 0.6), (0.85, 16.0, 26.0, 1.0)];
const GULLS: [(f64, f64, f64); 4] = [(0.0, 16.0, 0.0), (6.0, 19.0, 1.3), (11.0, 14.0, 2.2), (-8.0, 22.0, 0.6)];
const MOON: [f64; 3] = [62.0, 13.0, 3.5];
const SKYK: u8 = 1;
const SEAK: u8 = 2;

lighting! {
    pub struct Lighting {
        sky: [Col; 3],
        island: [Col; 2],
        sea: [Col; 4],
        rock: [Col; 4],
        rock_band: Col,
        wall: [Col; 3],
        door: Col,
        glass: Col,
        pink: [Col; 2],
        dome_light: Col,
        church_dome: Col,
        mill_roof: Col,
        gull: Col,
        sail: Col,
        hull: Col,
        wake: Col,
        spar: Col,
        canvas_sail: Col,
        foam: Col,
        cloud: Col,
        mill: [Col; 2],
        sun: f64,
        sun_x: f64,
        sun_y: f64,
        sun_col: [Col; 3],
        sun_glint: f64,
        sun_glint_col: [Col; 3],
        moon: f64,
        moon_col: [Col; 2],
        moon_glint: f64,
        moon_glint_col: [Col; 3],
        stars: f64,
        star: [Col; 2],
        windows: f64,
        window: Col,
        lamps: f64,
        gulls: f64,
        shadow: f64,
        shadow_col: Col,
        anchors: [[Col; 8]; 10],
    }
}

fn fill(colors: &[Col]) -> [Col; 8] {
    let mut out = [[0.0; 3]; 8];
    out[..colors.len()].copy_from_slice(colors);
    out
}

impl Lighting {
    pub const NATIVE: Lighting = Lighting {
        sky: [hex(0x6aa6e2), hex(0x8cbeea), hex(0xa8d0f0)],
        island: [hex(0x9ab4cc), hex(0x7e9cbc)],
        sea: [hex(0x80bcee), hex(0x5aa0e4), hex(0x3c84d4), hex(0x1e58a8)],
        rock: [hex(0xe8a888), hex(0xd08c6e), hex(0xb07458), hex(0x8a5a46)],
        rock_band: hex(0x6a4436),
        wall: [hex(0xdadad4), hex(0xcfd2d6), hex(0xa2acbc)],
        door: hex(0x2058c0),
        glass: hex(0x3a78d8),
        pink: [hex(0xd84a8a), hex(0xf07ab0)],
        dome_light: hex(0x6a9ae6),
        church_dome: hex(0x3c84d4),
        mill_roof: hex(0x5a4e48),
        gull: hex(0x30343c),
        sail: hex(0xdadad4),
        hull: hex(0xcfd2d6),
        wake: hex(0x8cbeea),
        spar: hex(0x3a3230),
        canvas_sail: hex(0xc8b8a0),
        foam: hex(0x80bcee),
        cloud: hex(0xe0ecf6),
        mill: [hex(0xdadad4), hex(0xa2acbc)],
        sun: 0.0,
        sun_x: 62.0,
        sun_y: 14.0,
        sun_col: [hex(0xffe0a8), hex(0xffecc0), hex(0xfffbe8)],
        sun_glint: 0.0,
        sun_glint_col: [hex(0xc8d8f0), hex(0xe8f0fa), hex(0xffffff)],
        moon: 0.0,
        moon_col: [hex(0xb8c8e8), hex(0xf4f8ff)],
        moon_glint: 0.0,
        moon_glint_col: [hex(0x44587e), hex(0x8a9cc8), hex(0xdce8ff)],
        stars: 0.0,
        star: [hex(0x8c9cc8), hex(0xf0f4ff)],
        windows: 0.0,
        window: hex(0xffc868),
        lamps: 0.0,
        gulls: 1.0,
        shadow: 0.0,
        shadow_col: hex(0x4a3a5a),
        anchors: [
            pad(&[0x6aa6e2, 0x7ab2e6, 0x8cbeea, 0x9cc8ee, 0xa8d0f0]),
            pad(&[0x1e58a8, 0x2c6cc0, 0x3c84d4, 0x5aa0e4, 0x80bcee]),
            pad(&[0x7e9cbc, 0x9ab4cc]),
            pad(&[0xdadad4, 0xcfd2d6, 0xbcc2cc, 0xa2acbc, 0x8a96aa]),
            pad(&[0x2058c0, 0x3a78d8, 0x6a9ae6]),
            pad(&[0x4a2e26, 0x6a4436, 0x8a5a46, 0xb07458, 0xd8987c]),
            pad(&[0xd84a8a, 0xf07ab0]),
            pad(&[0x3a3230, 0x5a4e48, 0xc8b8a0]),
            pad(&[0x30343c, 0x585e6a]),
            pad(&[0xd8e6f2, 0xe0ecf6]),
        ],
    };

    const DAWN: Lighting = Lighting {
        sky: [hex(0x8090c8), hex(0xd8a8b8), hex(0xf4c4a4)],
        island: [hex(0xb494b0), hex(0x9a80a4)],
        sea: [hex(0xd0a0a8), hex(0x9888b0), hex(0x6470a4), hex(0x3c5088)],
        rock: [hex(0xf8b890), hex(0xe49878), hex(0xc47c64), hex(0x8e5c52)],
        rock_band: hex(0x6e4a48),
        wall: [hex(0xe8d2c0), hex(0xdcc0b8), hex(0xa090ac)],
        door: hex(0x2c58b0),
        glass: hex(0x6a8cd0),
        pink: [hex(0xd8508c), hex(0xf088b4)],
        dome_light: hex(0x8aa8e8),
        church_dome: hex(0x4c84d0),
        mill_roof: hex(0x66544f),
        gull: hex(0x44444e),
        sail: hex(0xe8d6c8),
        hull: hex(0xe0ccc0),
        wake: hex(0xe4c4cc),
        spar: hex(0x4a3a3a),
        canvas_sail: hex(0xdcc4a8),
        foam: hex(0xf4d8d0),
        cloud: hex(0xf8cfc8),
        mill: [hex(0xe8d2c0), hex(0xa090ac)],
        sun: 1.0,
        sun_x: 46.0,
        sun_y: 31.0,
        sun_col: [hex(0xffd8b0), hex(0xffe4b8), hex(0xfff6e0)],
        sun_glint: 0.7,
        sun_glint_col: [hex(0xe0a8a8), hex(0xf4c8b0), hex(0xfff0d8)],
        windows: 0.1,
        shadow: 0.25,
        shadow_col: hex(0x5a4a6a),
        ..Lighting::NATIVE
    };

    const DUSK: Lighting = Lighting {
        sky: [hex(0x45549a), hex(0xd88878), hex(0xfab864)],
        island: [hex(0x7c5c84), hex(0x5a4478)],
        sea: [hex(0xf0a868), hex(0xc27c84), hex(0x6a60a0), hex(0x38458e)],
        rock: [hex(0xf8aa62), hex(0xe08a4e), hex(0xb86a48), hex(0x7a4632)],
        rock_band: hex(0x5a3428),
        wall: [hex(0xf0cc98), hex(0xe0b48c), hex(0x967a98)],
        door: hex(0x2c4c9c),
        glass: hex(0x5070c0),
        pink: [hex(0xd04a82), hex(0xf07eaa)],
        dome_light: hex(0x7c9ce2),
        church_dome: hex(0x3e74c0),
        mill_roof: hex(0x5a4038),
        gull: hex(0x3c2c34),
        sail: hex(0xecd0a8),
        hull: hex(0xe0b890),
        wake: hex(0xf0b890),
        spar: hex(0x3c2a2a),
        canvas_sail: hex(0xdca878),
        foam: hex(0xf8c898),
        cloud: hex(0xf4a888),
        mill: [hex(0xf0cc98), hex(0x967a98)],
        sun: 1.0,
        sun_x: 78.0,
        sun_y: 36.0,
        sun_col: [hex(0xffb060), hex(0xffc878), hex(0xfff0c0)],
        sun_glint: 0.85,
        sun_glint_col: [hex(0xc86c58), hex(0xf0a064), hex(0xffd890)],
        stars: 0.12,
        windows: 0.45,
        shadow: 0.45,
        shadow_col: hex(0x4a2a4a),
        ..Lighting::NATIVE
    };

    const NIGHT: Lighting = Lighting {
        sky: [hex(0x1a2650), hex(0x2c3c70), hex(0x44588c)],
        island: [hex(0x121a30), hex(0x0c1224)],
        sea: [hex(0x1e2e56), hex(0x16264a), hex(0x0e1a38), hex(0x081028)],
        rock: [hex(0x5a6486), hex(0x474f72), hex(0x363e5c), hex(0x242a44)],
        rock_band: hex(0x0a0e1c),
        wall: [hex(0x6a789a), hex(0x5c6a8c), hex(0x3a4668)],
        door: hex(0x14244c),
        glass: hex(0x1c3064),
        pink: [hex(0x5e2a4e), hex(0x7a3c64)],
        dome_light: hex(0x34508c),
        church_dome: hex(0x203c70),
        mill_roof: hex(0x0e1220),
        gull: hex(0x1c2030),
        sail: hex(0x7a88a8),
        hull: hex(0x56648a),
        wake: hex(0x34466c),
        spar: hex(0x0c1022),
        canvas_sail: hex(0x3a4668),
        foam: hex(0x3a4c76),
        cloud: hex(0x1a2442),
        mill: [hex(0x0c1022), hex(0x060814)],
        sun: 0.0,
        sun_x: 78.0,
        sun_y: 52.0,
        moon: 1.0,
        moon_glint: 0.8,
        stars: 1.0,
        windows: 0.9,
        lamps: 1.0,
        gulls: 0.0,
        ..Lighting::NATIVE
    };

    fn derived(mut self) -> Lighting {
        let sky = |i: usize| ramp(&SKY_POS, &self.sky, i as f64 / 4.0);
        let sea = |i: usize| ramp(&SEA_POS, &self.sea, 1.0 - i as f64 / 4.0);
        let dark = |c: Col, k: f64| mix(c, [0.0; 3], k);
        self.anchors = [
            fill(&[sky(0), sky(1), sky(2), sky(3), sky(4)]),
            fill(&[sea(0), sea(1), sea(2), sea(3), sea(4)]),
            fill(&[self.island[1], self.island[0]]),
            fill(&[
                self.wall[0],
                self.wall[1],
                mix(self.wall[1], self.wall[2], 0.5),
                self.wall[2],
                dark(self.wall[2], 0.15),
            ]),
            fill(&[self.door, self.glass, self.dome_light]),
            fill(&[
                dark(self.rock_band, 0.25),
                self.rock_band,
                self.rock[3],
                self.rock[2],
                mix(self.rock[1], self.rock[0], 0.5),
            ]),
            fill(&[self.pink[0], self.pink[1]]),
            fill(&[self.spar, self.mill_roof, self.canvas_sail]),
            fill(&[self.gull, mix(self.gull, [255.0; 3], 0.18)]),
            fill(&[dark(self.cloud, 0.03), self.cloud]),
        ];
        self
    }

    fn for_phase(phase: Phase, _sun: Sun) -> Lighting {
        match phase {
            Phase::Daylight => Lighting::NATIVE,
            Phase::Dawn => Lighting::DAWN.derived(),
            Phase::Dusk => Lighting::DUSK.derived(),
            Phase::Night => Lighting::NIGHT.derived(),
        }
    }

    fn extras(&self) -> Vec<Col> {
        let mut v = Vec::new();
        if self.sun > 0.0 {
            v.extend(self.sun_col);
        }
        if self.sun_glint > 0.0 {
            v.extend(self.sun_glint_col);
        }
        if self.moon > 0.0 {
            v.extend(self.moon_col);
        }
        if self.moon_glint > 0.0 {
            v.extend(self.moon_glint_col);
        }
        if self.stars > 0.0 {
            v.extend(self.star);
        }
        if self.windows > 0.0 || self.lamps > 0.0 {
            v.extend([mix(self.window, [0.0; 3], 0.4), self.window, mix(self.window, [255.0; 3], 0.5)]);
        }
        if self.mill != [self.wall[0], self.wall[2]] {
            v.extend(self.mill);
        }
        v
    }
}

struct House {
    x: f64,
    w: f64,
    h: f64,
    base: f64,
    dome: bool,
    pink: bool,
}

struct Layout {
    houses: Vec<House>,
    waves: Vec<(f64, f64, f64)>,
}

fn top(x: f64) -> f64 {
    lerp(66.0, 24.0, unit((x - 92.0) / 100.0)) + (noise(x / 7.0, 1.0, 3) - 0.5) * 4.0
}

impl Layout {
    fn new() -> Self {
        let mut r = Rng::new(21);
        let mut houses = Vec::new();
        let mut x = 98.0;
        while x < WF + 4.0 {
            let w = 6.0 + (r.next() * 7.0).floor();
            let layers = 2 + (r.next() * 3.0).floor() as i64;
            for l in 0..layers {
                let hx = x + (r.next() * 3.0).floor();
                let h = 5.0 + (r.next() * 4.0).floor();
                let base = top(x + w / 2.0) + 3.0 + l as f64 * 7.0 + r.next() * 3.0;
                let dome = r.next() < 0.13;
                let pink = r.next() < 0.25;
                houses.push(House { x: hx, w, h, base, dome, pink });
            }
            x += w - 1.0;
        }
        houses.sort_by(|a, b| a.base.total_cmp(&b.base));
        let waves = (0..40)
            .map(|i| (hash(i, 1) * WF, HZ + 4.0 + hash(i, 2) * (HF - HZ - 6.0), 3.0 + hash(i, 3) * 6.0))
            .collect();
        Layout { houses, waves }
    }
}

fn put(cv: &mut Canvas, x: f64, y: f64, c: Col) {
    if let Some(i) = cv.index_trunc(x, y) {
        cv.set(i, c);
    }
}

fn add(cv: &mut Canvas, x: f64, y: f64, c: Col, a: f64) {
    if a <= 0.0 {
        return;
    }
    if let Some(i) = cv.index_trunc(x, y) {
        cv.blend(i, c, a);
    }
}

fn show(cv: &mut Canvas, x: f64, y: f64, c: Col, a: f64) {
    if a >= 1.0 {
        put(cv, x, y, c);
    } else {
        add(cv, x, y, c, a);
    }
}

fn kind_set(cv: &mut Canvas, x: f64, y: f64, v: u8) {
    let i = y * WF + x;
    if i >= 0.0 && i < (W * H) as f64 {
        cv.mask[i as usize] = v;
    }
}

fn kind_is(cv: &Canvas, x: f64, y: f64, v: u8) -> bool {
    let i = y * WF + x;
    i >= 0.0 && i < (W * H) as f64 && cv.mask[i as usize] == v
}

fn put_kind(cv: &mut Canvas, x: f64, y: f64, c: Col, kind: u8) {
    put(cv, x, y, c);
    kind_set(cv, x, y, kind);
}

fn orb(cv: &mut Canvas, [cx, cy, r]: [f64; 3], [halo, ring, core]: [Col; 3], a: f64) {
    if a <= 0.0 {
        return;
    }
    for y in upto((cy - r * 3.5).floor(), cy + r * 3.5) {
        for x in upto((cx - r * 3.5).floor(), cx + r * 3.5) {
            if !kind_is(cv, x, y, SKYK) {
                continue;
            }
            let d = (x + 0.5 - cx).hypot((y + 0.5 - cy) * 1.1);
            if d < r {
                show(cv, x, y, core, a);
            } else if d < r * 1.6 {
                add(cv, x, y, ring, a * 0.85);
            } else if d < r * 3.4 {
                add(cv, x, y, halo, a * 0.4 * unit(1.0 - (d - r * 1.6) / (r * 1.8)).powi(2));
            }
        }
    }
}

fn paint(l: &Lighting, layout: &Layout) -> Canvas {
    let mut cv = Canvas::new(W, H);
    for y in upto(0.0, HZ) {
        for x in upto(0.0, WF) {
            put_kind(&mut cv, x, y, ramp(&SKY_POS, &l.sky, y / HZ), SKYK);
        }
    }
    if l.stars > 0.0 {
        for i in 0..170 {
            let x = (hash(i, 41) * WF).floor();
            let y = (hash(i, 42) * (HZ - 3.0)).floor();
            let k = hash(i, 43);
            let fade = unit((HZ - y) / HZ * 1.6 + 0.1);
            add(&mut cv, x, y, mix(l.star[0], l.star[1], k), l.stars * (0.5 + 0.5 * k) * fade);
        }
    }
    orb(&mut cv, [l.sun_x, l.sun_y, 3.2], l.sun_col, l.sun);
    orb(&mut cv, MOON, [l.moon_col[0], mix(l.moon_col[0], l.moon_col[1], 0.5), l.moon_col[1]], l.moon);
    for x in upto(6.0, 70.0) {
        let h =
            (7.0 * (((x - 6.0) / 64.0) * std::f64::consts::PI).sin() + (noise(x / 6.0, 2.0, 1) - 0.5) * 3.0).max(0.0);
        for y in upto((HZ - h).floor(), HZ) {
            put_kind(&mut cv, x, y, if y < HZ - h + 1.5 { l.island[0] } else { l.island[1] }, 0);
        }
    }
    for y in upto(HZ, HF) {
        for x in upto(0.0, WF) {
            put_kind(&mut cv, x, y, ramp(&SEA_POS, &l.sea, (y - HZ) / (HF - HZ)), SEAK);
        }
    }
    for x in upto(70.0, WF) {
        for y in upto(top(x.max(92.0)).floor(), HF) {
            let d = y - top(x);
            let n = fbm(x / 9.0, y / 4.0, 3, 7);
            let band = (y * 0.55 + n * 5.0).sin() > 0.3;
            let mut c = ramp(&ROCK_POS, &l.rock, unit(d / 110.0 + (n - 0.5) * 0.5));
            if band && d > 10.0 {
                c = mix(c, l.rock_band, 0.45);
            }
            if x < 99.0 - (y - 62.0) * 0.45 + (noise(y / 4.0, 9.0, 2) - 0.5) * 4.0 {
                continue;
            }
            put_kind(&mut cv, x, y, c, 0);
        }
    }
    let lit = |id: i64, gain: f64| unit((l.windows - hash(id, 5)) * 5.0) * gain;
    for (hi, hs) in layout.houses.iter().enumerate() {
        if hs.base > top(hs.x) + 34.0 {
            continue;
        }
        let y0 = round(hs.base - hs.h);
        let x0 = hs.x;
        if l.shadow > 0.0 {
            let len = hs.h * 1.6;
            for dx in upto(0.0, len) {
                let cover = hs.h * (1.0 - dx / len);
                for y in upto((hs.base - cover).floor(), hs.base) {
                    let x = x0 + hs.w + dx;
                    if let Some(i) = cv.index_trunc(x, y)
                        && cv.mask[i] == 0
                    {
                        cv.blend(i, l.shadow_col, l.shadow * 0.55);
                    }
                }
            }
        }
        let side = 2.0;
        for y in upto(y0, hs.base) {
            for x in upto(x0, x0 + hs.w) {
                let c = if x >= x0 + hs.w - side {
                    l.wall[2]
                } else if y == y0 {
                    l.wall[1]
                } else {
                    l.wall[0]
                };
                put_kind(&mut cv, x, y, c, 0);
            }
        }
        let dx = x0 + 1.0 + ((hs.w - 4.0) * 0.5).floor();
        let door = mix(l.door, l.window, lit(hi as i64 * 4 + 1, 0.9));
        for y in upto(hs.base - 3.0, hs.base) {
            put(&mut cv, dx, y, door);
        }
        if hs.w > 7.0 {
            for (k, sx) in [dx + 3.0, dx - 3.0].into_iter().enumerate() {
                let a = lit(hi as i64 * 4 + 2 + k as i64, 1.0);
                put(&mut cv, sx, y0 + 2.0, mix(l.glass, l.window, a));
                if a > 0.0 {
                    put(&mut cv, sx, y0 + 3.0, mix(l.wall[0], l.window, a));
                }
            }
        }
        if hs.pink {
            for k in 0..6 {
                let k = f64::from(k);
                put(
                    &mut cv,
                    x0 + k % 3.0,
                    hs.base - 1.0 - (k / 3.0).floor(),
                    if k % 2.0 != 0.0 { l.pink[0] } else { l.pink[1] },
                );
            }
        }
        if hs.dome {
            let cx = x0 + hs.w / 2.0 - 1.0;
            let r = 5.0f64.min(hs.w / 2.0);
            for y in upto((y0 - r).floor(), y0) {
                for x in through((cx - r).floor(), cx + r) {
                    let d = (x - cx).hypot((y - y0 + 0.5) * 1.05);
                    if d < r {
                        let c = if x < cx - r * 0.3 && y < y0 - r * 0.5 { l.dome_light } else { l.glass };
                        put_kind(&mut cv, x, y, c, 0);
                    }
                }
            }
            put(&mut cv, round(cx), (y0 - r - 1.0).floor(), l.wall[1]);
        }
    }
    let (ch_x, ch_w, ch_h) = (140.0, 16.0, 10.0);
    let ch_base = top(140.0) + 12.0;
    for y in upto(ch_base - ch_h, ch_base) {
        for x in upto(ch_x, ch_x + ch_w) {
            put(&mut cv, x, y, if x > ch_x + ch_w - 4.0 { l.wall[2] } else { l.wall[0] });
        }
    }
    for y in upto((ch_base - ch_h - 9.0).floor(), ch_base - ch_h) {
        for x in through(ch_x - 1.0, ch_x + ch_w) {
            let cx = ch_x + ch_w / 2.0 - 0.5;
            let d = (x - cx).hypot(y - (ch_base - ch_h));
            if d < 8.5 {
                put(&mut cv, x, y, if x < cx - 2.0 && y < ch_base - ch_h - 4.0 { l.dome_light } else { l.church_dome });
            }
        }
    }
    let church_door = mix(l.door, l.window, unit((l.windows - 0.3) * 5.0) * 0.8);
    for y in upto(ch_base - 6.0, ch_base) {
        for x in upto(ch_x + 5.0, ch_x + 8.0) {
            put(&mut cv, x, y, church_door);
        }
    }
    let mill = [176.0, round(top(176.0)) - 1.0];
    for y in upto(mill[1] - 15.0, mill[1] + 2.0) {
        let half = 4.0 + (y - (mill[1] - 15.0)) * 0.12;
        for x in through(round(mill[0] - half), mill[0] + half) {
            put_kind(&mut cv, x, y, if x > mill[0] + half - 2.5 { l.mill[1] } else { l.mill[0] }, 0);
        }
    }
    for y in upto(mill[1] - 21.0, mill[1] - 15.0) {
        let half = (y - (mill[1] - 22.0)) * 0.8;
        for x in through(round(mill[0] - half), mill[0] + half) {
            put(&mut cv, x, y, l.mill_roof);
        }
    }
    let mill_door = mix(l.door, l.window, unit((l.windows - 0.5) * 5.0) * 0.8);
    for y in upto(mill[1] - 4.0, mill[1] + 1.0) {
        put(&mut cv, mill[0] - 1.0, y, mill_door);
    }
    cv
}

fn hub() -> [f64; 2] {
    [176.0 - 5.0, round(top(176.0)) - 1.0 - 17.0]
}

fn glint(cv: &mut Canvas, cx: f64, strength: f64, cols: &[Col; 3], t: f64, seed: i64) {
    if strength <= 0.0 {
        return;
    }
    for y in upto(HZ + 1.0, HF) {
        let r = y - HZ;
        let spread = 2.0 + r * 0.12;
        if noise(r * 0.5, t * 0.1 + 9.0, seed + 2) < 0.3 {
            continue;
        }
        let centre = cx + (noise(r * 0.35, t * 0.12, seed) - 0.5) * spread * 2.0;
        let len = 1.0 + noise(r * 0.8 + 5.0, t * 0.08, seed + 1) * (2.0 + r * 0.14);
        let w = (0.4 + 0.6 * noise(r * 0.6, t * 0.09 + 3.0, seed + 3)) * unit(1.0 - r / 60.0);
        for x in through((centre - len / 2.0).floor(), centre + len / 2.0) {
            if kind_is(cv, x, y, SEAK) {
                add(cv, x, y, ramp(&GLINT_POS, cols, w), strength * unit(w * 1.4 + 0.2));
            }
        }
    }
}

fn lamp(cv: &mut Canvas, l: &Lighting, x: f64, y: f64) {
    if l.lamps <= 0.0 {
        return;
    }
    show(cv, x, y, l.window, l.lamps);
    for k in 1..4 {
        let k = f64::from(k);
        let (rx, ry) = (x, y + 2.0 + k);
        if kind_is(cv, rx.floor(), ry.floor(), SEAK) {
            add(cv, rx, ry, l.window, l.lamps * (0.5 - k * 0.1));
        }
    }
}

fn animate(cv: &mut Canvas, l: &Lighting, layout: &Layout, t: f64) {
    for (u, v, len, sp) in CLOUDS {
        let cx = ((u * WF + t * sp) % (WF + 60.0)) - 30.0;
        for y in through(v - 3.0, v + 3.0) {
            for x in upto((cx - len / 2.0).floor(), cx + len / 2.0) {
                if !(0.0..WF).contains(&x) || !kind_is(cv, x, y, SKYK) {
                    continue;
                }
                let a =
                    unit(1.0 - (x - cx).abs() / (len / 2.0)) * unit(1.0 - (y - v + (x * 0.3).sin() * 0.8).abs() / 3.0);
                add(cv, x, y, l.cloud, a * 0.85);
            }
        }
    }
    for &(wx, wy, len) in &layout.waves {
        let x0 = ((wx + t * 1.5) % (WF + 10.0)) - 5.0;
        let near = (wy - HZ) / (HF - HZ);
        for k in upto(0.0, len * (0.6 + near)) {
            let (x, y) = ((x0 + k).floor(), wy.floor());
            if (0.0..WF).contains(&x) && kind_is(cv, x, y, SEAK) {
                add(cv, x, y, l.foam, 0.6);
            }
        }
    }
    glint(cv, l.sun_x, l.sun_glint, &l.sun_glint_col, t, 31);
    glint(cv, MOON[0], l.moon_glint, &l.moon_glint_col, t, 41);
    let sx = ((t * 2.2 + 20.0) % (WF + 40.0)) - 20.0;
    let sy = 62.0;
    for k in upto(1.0, 18.0) {
        let x = (sx - k).floor();
        if x >= 0.0 && kind_is(cv, x, sy, SEAK) {
            add(cv, x, sy + 1.0, l.wake, 0.6 - k / 34.0);
        }
    }
    for x in upto(0.0, 9.0) {
        if kind_is(cv, (sx + x).floor(), sy, SEAK) {
            put(cv, sx + x, sy, l.hull);
            if x > 0.0 && x < 8.0 {
                put(cv, sx + x, sy + 1.0, l.spar);
            }
        }
    }
    for y in upto(1.0, 11.0) {
        put(cv, sx + 4.0, sy - y, l.spar);
        for x in upto(5.0, 5.0 + (11.0 - y) * 0.45) {
            put(cv, sx + x, sy - y, l.sail);
        }
        let mut x = 3.0;
        while x > 3.0 - (11.0 - y) * 0.25 {
            put(cv, sx + x, sy - y, l.sail);
            x -= 1.0;
        }
    }
    lamp(cv, l, sx + 4.0, sy - 12.0);
    let mx = WF - ((t * 7.0 + 110.0) % (WF + 120.0)) + 20.0;
    let my = 86.0;
    for k in upto(2.0, 60.0) {
        let x = (mx + k).floor();
        let sp = (k / 14.0).floor();
        if (0.0..WF).contains(&x) && kind_is(cv, x, my, SEAK) {
            add(cv, x, my + sp, l.wake, 0.85 - k / 75.0);
            add(cv, x, my - sp, l.wake, 0.6 - k / 90.0);
        }
    }
    for x in upto(0.0, 12.0) {
        for y in upto(0.0, 2.0) {
            if x > y {
                let px = (mx + x).floor();
                if (0.0..WF).contains(&px) && kind_is(cv, px, my - y, SEAK) {
                    put(cv, px, my - y, if y != 0.0 { l.hull } else { l.sail });
                }
            }
        }
    }
    for x in upto(5.0, 9.0) {
        put(cv, mx + x, my - 2.0, l.canvas_sail);
    }
    lamp(cv, l, mx + 7.0, my - 4.0);
    let hub = hub();
    let a0 = t * 0.9;
    for s in 0..4 {
        let a = a0 + f64::from(s) * std::f64::consts::PI / 2.0;
        let (sa, ca) = a.sin_cos();
        for r in upto(1.0, 13.0) {
            put(cv, hub[0] + ca * r, hub[1] + sa * r, l.spar);
            if r > 3.0 {
                for w in upto(1.0, 4.0) {
                    put(
                        cv,
                        hub[0] + ca * r - sa * w,
                        hub[1] + sa * r + ca * w,
                        if w == 3.0 { l.spar } else { l.canvas_sail },
                    );
                }
            }
        }
    }
    put(cv, hub[0], hub[1], l.spar);
    if l.gulls > 0.0 {
        let gx = ((t * 6.0) % (WF + 80.0)) - 40.0;
        for (dx, gy, ph) in GULLS {
            let x = round(gx + dx);
            let y = round(gy + (t * 0.7 + ph).sin() * 2.0);
            let up = (t * 7.0 + ph * 3.0).sin() > 0.0;
            let (u1, u2) = if up { (1.0, 2.0) } else { (0.0, 0.0) };
            show(cv, x, y, l.gull, l.gulls);
            show(cv, x - 1.0, y - u1, l.gull, l.gulls);
            show(cv, x + 1.0, y - u1, l.gull, l.gulls);
            show(cv, x - 2.0, y - u2, l.gull, l.gulls);
            show(cv, x + 2.0, y - u2, l.gull, l.gulls);
        }
    }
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
        let base = paint(&lighting, layout);
        let mut pal = build_palette(&lighting.anchors, &ANCHOR_SHAPE);
        pal.extend(lighting.extras());
        let encoder = Encoder::seeded_with(
            pal,
            Levels::Classic,
            Search::Exact,
            &composite(&base, &lighting, layout).rgb,
            &base.rgb,
        );
        Built { lighting, base, encoder }
    }
}

pub struct Cliff {
    layout: Layout,
    built: Option<Built>,
    work: Canvas,
}

impl Cliff {
    pub fn new() -> Self {
        Cliff { layout: Layout::new(), built: None, work: Canvas::new(W, H) }
    }
}

impl Artwork for Cliff {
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
