use super::canvas::{Canvas, balance_lift, fit_palette};
use super::encode::{Encoder, Levels, Search, build_palette};
use super::math::{Col, Rng, fbm, hash, hex, lerp, mix, noise, pad, ramp, round, through, unit, upto};
use super::{Artwork, lighting, resolve};
use crate::wallpaper::{COLS, Environment, Frame, ROWS};
use mojave_core::phase::{Phase, Sun};

const W: usize = COLS;
const H: usize = ROWS;
const WF: f64 = W as f64;
const HF: f64 = H as f64;
const HZ: f64 = 74.0;
const SKY_POS: [f64; 8] = [0.0, 0.25, 0.45, 0.6, 0.74, 0.86, 0.95, 1.0];
const WATER_POS: [f64; 5] = [0.0, 0.12, 0.35, 0.7, 1.0];
const ANCHOR_SHAPE: [(usize, usize); 10] =
    [(8, 15), (3, 3), (4, 4), (4, 4), (4, 4), (4, 4), (4, 5), (3, 3), (5, 5), (2, 2)];
const BRIDGE_TOWERS: [f64; 2] = [140.0, 176.0];

lighting! {
    pub struct Lighting {
        sky: [Col; 8],
        moon_halo: Col,
        moon_core: Col,
        moon_rim: Col,
        far: [Col; 2],
        tower_edge: Col,
        tower_body: Col,
        spire: Col,
        neon: [Col; 2],
        neon_off: Col,
        deck: [Col; 2],
        bridge_lamp: Col,
        deck_lamp: Col,
        car_front: [Col; 2],
        tail: Col,
        cloud: Col,
        water: [Col; 5],
        night: Col,
        moon_path: Col,
        windows: [Col; 3],
        window_off: Col,
        dark: Col,
        wake: Col,
        white: Col,
        grey: Col,
        red: Col,
        anchors: [[Col; 8]; 10],
        body_pos: [f64; 2],
        body_r: f64,
        halo: f64,
        halo_r: f64,
        lit: f64,
        neon_amt: f64,
        cloud_amt: f64,
        facade_var: f64,
        reflect: f64,
        path_amt: f64,
        balance: f64,
        lift: f64,
    }
}

impl Lighting {
    pub const NATIVE: Lighting = Lighting {
        sky: [
            hex(0x1c2060),
            hex(0x2c2e7c),
            hex(0x5038a0),
            hex(0x8a48b0),
            hex(0xd060a8),
            hex(0xff8c96),
            hex(0xffb09a),
            hex(0xffd4a8),
        ],
        moon_halo: hex(0xa87a9a),
        moon_core: hex(0xfffbea),
        moon_rim: hex(0xfff0c4),
        far: [hex(0xc090cc), hex(0xa476c0)],
        tower_edge: hex(0x1e2140),
        tower_body: hex(0x0c0e1e),
        spire: hex(0x14172e),
        neon: [hex(0xff3fa4), hex(0x3fe6ff)],
        neon_off: hex(0x2a2e4c),
        deck: [hex(0x3a3c5a), hex(0x262840)],
        bridge_lamp: hex(0xf0bc68),
        deck_lamp: hex(0xf0bc68),
        car_front: [hex(0xfff4dc), hex(0xf0bc68)],
        tail: hex(0xff3a3a),
        cloud: hex(0xffb0b0),
        water: [hex(0xffb09a), hex(0xff8c96), hex(0xd060a8), hex(0x5038a0), hex(0x2c2e7c)],
        night: hex(0x06070f),
        moon_path: hex(0xffd4a8),
        windows: [hex(0xf0bc68), hex(0xe09a50), hex(0xc87e46)],
        window_off: hex(0x14172e),
        dark: hex(0x090d26),
        wake: hex(0xffc49a),
        white: hex(0xe8e8f2),
        grey: hex(0x9aa0c0),
        red: hex(0xff3a3a),
        anchors: [
            pad(&[0x1c2060, 0x2c2e7c, 0x5038a0, 0x8a48b0, 0xd060a8, 0xff8c96, 0xffb09a, 0xffd4a8]),
            pad(&[0x8a60b0, 0xa476c0, 0xc090cc]),
            pad(&[0x06070f, 0x0c0e1e, 0x14172e, 0x1e2140]),
            pad(&[0xf0bc68, 0xe09a50, 0xc87e46, 0x7a4a3a]),
            pad(&[0xff3fa4, 0xff9ad4, 0x3fe6ff, 0xb0f6ff]),
            pad(&[0xfffbea, 0xfff0c4, 0xe6d2b8, 0xa87a9a]),
            pad(&[0x04060f, 0x090d26, 0x111843, 0x1c2258]),
            pad(&[0x5a2a68, 0x8a3f74, 0xc6a7a0]),
            pad(&[0x262840, 0x3a3c5a, 0xff3a3a, 0xff8a6a, 0xfff4dc]),
            pad(&[0xe8e8f2, 0x9aa0c0]),
        ],
        body_pos: [50.0, 24.0],
        body_r: 8.0,
        halo: 0.5,
        halo_r: 26.0,
        lit: 0.42,
        neon_amt: 1.0,
        cloud_amt: 0.0,
        facade_var: 0.0,
        reflect: 1.2,
        path_amt: 0.9,
        balance: 0.0,
        lift: 1.0,
    };

    pub const DAWN: Lighting = Lighting {
        sky: [
            hex(0x0e1a4a),
            hex(0x1a2c68),
            hex(0x32488a),
            hex(0x5a68a0),
            hex(0x9a84a8),
            hex(0xe0a0a0),
            hex(0xffc4a0),
            hex(0xffe0b4),
        ],
        moon_halo: hex(0x9a8cb4),
        moon_core: hex(0xe8e6f0),
        moon_rim: hex(0xcfd0e4),
        far: [hex(0xb8a0c8), hex(0xa08cb8)],
        tower_edge: hex(0x3a3f66),
        tower_body: hex(0x1a2040),
        spire: hex(0x2a3050),
        neon_off: hex(0x2a2e4c),
        deck: [hex(0x5a5c80), hex(0x3a3c60)],
        cloud: hex(0xf4b8b0),
        water: [hex(0xffc4a0), hex(0xf0a098), hex(0xb080a8), hex(0x5a68a0), hex(0x2a3c78)],
        night: hex(0x0e1020),
        moon_path: hex(0xffd0b0),
        window_off: hex(0x2a3258),
        dark: hex(0x1a2048),
        wake: hex(0xffd8b8),
        white: hex(0xf0f0f8),
        grey: hex(0xa8aec8),
        red: hex(0xff4a4a),
        body_pos: [50.0, 32.0],
        body_r: 7.0,
        halo: 0.22,
        halo_r: 22.0,
        lit: 0.3,
        neon_amt: 0.5,
        cloud_amt: 0.38,
        facade_var: 0.2,
        reflect: 1.1,
        path_amt: 0.4,
        balance: 0.35,
        lift: 0.6,
        ..Lighting::NATIVE
    };

    pub const DAYLIGHT: Lighting = Lighting {
        sky: [
            hex(0x82bcf4),
            hex(0x92c8f6),
            hex(0xa4d3f8),
            hex(0xb6dffa),
            hex(0xc8e8fc),
            hex(0xd8f0fd),
            hex(0xe8f7fe),
            hex(0xf4fbff),
        ],
        moon_halo: hex(0xfff6d8),
        moon_core: hex(0xfff8c8),
        moon_rim: hex(0xffe9a0),
        far: [hex(0xb4c6dc), hex(0x9fb4d0)],
        tower_edge: hex(0xdde4f0),
        tower_body: hex(0xa4b0c8),
        spire: hex(0x8c98b2),
        neon_off: hex(0x6a7088),
        deck: [hex(0xaab4c8), hex(0x7a869e)],
        bridge_lamp: hex(0x9aa4b8),
        deck_lamp: hex(0xffffff),
        car_front: [hex(0xe0e6f2), hex(0xb4bed2)],
        tail: hex(0xb83030),
        cloud: hex(0xffffff),
        water: [hex(0xc4e6f6), hex(0xa4d2ec), hex(0x84bade), hex(0x68a2cc), hex(0x5090bc)],
        night: hex(0x5a7898),
        moon_path: hex(0xffffff),
        windows: [hex(0xe8d89a), hex(0xd8c88a), hex(0xc8b87a)],
        window_off: hex(0x34507a),
        dark: hex(0x2a4a78),
        wake: hex(0xffffff),
        white: hex(0xf4f6fa),
        grey: hex(0x8c98b0),
        red: hex(0xe03030),
        body_pos: [58.0, 20.0],
        body_r: 7.0,
        halo: 0.55,
        halo_r: 36.0,
        lit: 0.03,
        neon_amt: 0.0,
        cloud_amt: 0.4,
        facade_var: 0.3,
        reflect: 1.0,
        path_amt: 0.55,
        balance: 0.7,
        lift: 0.4,
        ..Lighting::NATIVE
    };

    pub const DUSK: Lighting = Lighting {
        sky: [
            hex(0x241c5e),
            hex(0x3e2a7a),
            hex(0x6a3a90),
            hex(0xa8468c),
            hex(0xd85a78),
            hex(0xff7a5a),
            hex(0xffa060),
            hex(0xffc888),
        ],
        moon_halo: hex(0xff9060),
        moon_core: hex(0xfff0c8),
        moon_rim: hex(0xffc080),
        far: [hex(0xa0609c), hex(0x8a5090)],
        tower_edge: hex(0x5a2c5c),
        tower_body: hex(0x1a1236),
        spire: hex(0x2a1c44),
        neon_off: hex(0x3a2a4a),
        deck: [hex(0x6a4a6a), hex(0x3a2a4a)],
        bridge_lamp: hex(0xffc070),
        cloud: hex(0xff9080),
        water: [hex(0xffa060), hex(0xff7a5a), hex(0xd85a78), hex(0x8a4090), hex(0x3e2a7a)],
        night: hex(0x140c28),
        moon_path: hex(0xffc088),
        window_off: hex(0x2a1c44),
        dark: hex(0x2a1a4a),
        wake: hex(0xffd0a0),
        body_pos: [158.0, 46.0],
        body_r: 8.0,
        halo: 0.65,
        halo_r: 36.0,
        lit: 0.64,
        neon_amt: 0.85,
        cloud_amt: 0.5,
        facade_var: 0.2,
        reflect: 1.25,
        path_amt: 0.85,
        balance: 0.35,
        lift: 0.65,
        ..Lighting::NATIVE
    };

    fn for_phase(phase: Phase, _sun: Sun) -> Lighting {
        match phase {
            Phase::Dawn => Lighting::DAWN,
            Phase::Daylight => Lighting::DAYLIGHT,
            Phase::Dusk => Lighting::DUSK,
            Phase::Night => Lighting::NATIVE,
        }
    }

    fn extras(&self) -> [Col; 14] {
        [
            self.moon_core,
            self.moon_rim,
            self.windows[0],
            self.windows[1],
            self.windows[2],
            self.window_off,
            self.dark,
            self.wake,
            self.white,
            self.grey,
            self.red,
            self.deck_lamp,
            self.car_front[0],
            self.tail,
        ]
    }
}

struct Tower {
    x: f64,
    w: f64,
    h: f64,
}

struct Window {
    x: f64,
    y: f64,
    id: i64,
    seed: f64,
}

struct Car {
    ph: f64,
    sp: f64,
    dir: bool,
}

struct Ripple {
    y: f64,
    len: f64,
    start: f64,
    speed: f64,
}

struct Layout {
    far: Vec<(f64, f64, f64)>,
    towers: Vec<Tower>,
    windows: Vec<Window>,
    cars: Vec<Car>,
    ripples: Vec<Ripple>,
}

impl Layout {
    fn new() -> Self {
        let mut r = Rng::new(7);
        let mut far = Vec::new();
        let mut x = 0.0;
        while x < WF {
            let w = 3.0 + (r.next() * 7.0).floor();
            let h = 4.0 + (r.next() * 9.0 * (0.6 + 0.6 * (x / 30.0).sin())).floor();
            far.push((x, w, h));
            x += w + if r.next() < 0.3 { 1.0 } else { 0.0 };
        }
        let mut towers = Vec::new();
        let mut x = -2.0;
        while x < 128.0 {
            let w = 6.0 + (r.next() * 9.0).floor();
            let mut h = 14.0 + (r.next() * 26.0).floor();
            if x > 78.0 && x < 92.0 {
                h = 58.0;
            }
            towers.push(Tower { x, w, h });
            x += w + 1.0;
        }
        let mut windows = Vec::new();
        for tw in &towers {
            let top = HZ - tw.h;
            for y in std::iter::successors(Some(top + 2.0), |v| Some(v + 3.0)).take_while(|v| *v < HZ - 2.0) {
                for x in
                    std::iter::successors(Some(tw.x + 1.0), |v| Some(v + 2.0)).take_while(|v| *v < tw.x + tw.w - 1.0)
                {
                    let id = windows.len() as i64;
                    windows.push(Window { x, y, id, seed: hash(id, 1) * 9.0 });
                }
            }
        }
        let cars = (0..9).map(|i| Car { ph: hash(i, 3), sp: 0.05 + hash(i, 9) * 0.03, dir: i % 2 == 1 }).collect();
        let ripples = (0..14)
            .map(|r| Ripple {
                y: HZ + 3.0 + (hash(r, 5) * 30.0).floor(),
                len: 6.0 + hash(r, 6) * 14.0,
                start: hash(r, 7) * WF,
                speed: 2.0 + hash(r, 8) * 3.0,
            })
            .collect();
        Layout { far, towers, windows, cars, ripples }
    }
}

fn deck_y(x: f64) -> f64 {
    lerp(70.0, 61.0, (x - 118.0) / 74.0)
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

fn get(cv: &Canvas, x: f64, y: f64) -> Col {
    let x = x.trunc().clamp(0.0, WF - 1.0);
    let y = y.trunc().clamp(0.0, HF - 1.0);
    cv.get(y as usize * W + x as usize)
}

fn cable(cv: &mut Canvas, c: Col, xa: f64, ya: f64, xb: f64, yb: f64, sag: f64) {
    let mut s = 0.0;
    while s <= 1.0 {
        put(cv, lerp(xa, xb, s), lerp(ya, yb, s) + sag * 4.0 * s * (1.0 - s), c);
        s += 0.004;
    }
}

fn shade(c: Col, f: f64) -> Col {
    c.map(|v| (v * f).min(255.0))
}

fn paint(l: &Lighting, layout: &Layout) -> Canvas {
    let mut cv = Canvas::new(W, H);
    for y in upto(0.0, HZ) {
        for x in upto(0.0, WF) {
            let mut c = ramp(&SKY_POS, &l.sky, y / HZ);
            if l.cloud_amt > 0.0 {
                let n = fbm(x / 22.0, y / 5.0, 3, 11);
                c = mix(c, l.cloud, unit((n - 0.5) * 3.2) * l.cloud_amt * (1.0 - 0.45 * y / HZ));
            }
            let d = (x - l.body_pos[0]).hypot(y - l.body_pos[1]);
            c = mix(c, l.moon_halo, unit(1.0 - (d - l.body_r) / l.halo_r) * l.halo);
            if d < l.body_r {
                c = if d < l.body_r - 1.5 { l.moon_core } else { l.moon_rim };
            }
            put(&mut cv, x, y, c);
        }
    }
    for &(x, w, h) in &layout.far {
        for xx in upto(x, (x + w).min(WF)) {
            for y in upto(HZ - h, HZ) {
                put(&mut cv, xx, y, mix(l.far[0], l.far[1], (y - (HZ - h)) / h));
            }
        }
    }
    for (ti, tw) in layout.towers.iter().enumerate() {
        let top = HZ - tw.h;
        let tone = if l.facade_var > 0.0 { 1.0 + (hash(ti as i64, 21) - 0.5) * l.facade_var } else { 1.0 };
        let (body, edge) = (shade(l.tower_body, tone), shade(l.tower_edge, tone));
        for xx in upto(tw.x, tw.x + tw.w) {
            for y in upto(top, HZ) {
                put(&mut cv, xx, y, if xx == tw.x { edge } else { body });
            }
        }
        if tw.h == 58.0 {
            for y in upto(top - 6.0, top) {
                let inset = ((top - y) / 3.0).floor();
                for xx in upto(tw.x + 2.0 + inset, tw.x + tw.w - 2.0 - inset) {
                    put(&mut cv, xx, y, body);
                }
            }
            for y in upto(top - 16.0, top - 6.0) {
                put(&mut cv, tw.x + (tw.w as i64 >> 1) as f64, y, l.spire);
            }
        }
    }
    let neon = [(3, 0), (7, 1), (11, 0), (14, 1)];
    for (ti, ci) in neon {
        let Some(tw) = layout.towers.get(ti) else { continue };
        let y0 = HZ - tw.h + 3.0;
        let neon_col = if l.neon_amt >= 1.0 { l.neon[ci] } else { mix(l.neon_off, l.neon[ci], l.neon_amt) };
        for xx in upto(tw.x + 1.0, tw.x + tw.w - 1.0) {
            for k in 0..3 {
                put(&mut cv, xx, y0 + f64::from(k), neon_col);
            }
        }
    }
    for bx in upto(118.0, WF) {
        let y = round(deck_y(bx));
        for yy in upto(y, y + 3.0) {
            put(&mut cv, bx, yy, if yy == y { l.deck[0] } else { l.deck[1] });
        }
        for yy in upto(y + 3.0, HZ + 1.0) {
            if bx % 22.0 == 0.0 || bx % 22.0 == 1.0 {
                put(&mut cv, bx, yy, l.deck[1]);
            }
        }
    }
    for tx in BRIDGE_TOWERS {
        let top = round(deck_y(tx)) - if tx > 160.0 { 34.0 } else { 26.0 };
        for y in upto(top, HZ) {
            for xx in through(tx - 2.0, tx + 1.0) {
                put(&mut cv, xx, y, l.deck[1]);
            }
        }
    }
    let tt = BRIDGE_TOWERS.map(|tx| (tx, round(deck_y(tx)) - if tx > 160.0 { 34.0 } else { 26.0 }));
    cable(&mut cv, l.deck[0], tt[0].0, tt[0].1, tt[1].0, tt[1].1, 22.0);
    let mut sx = tt[0].0 + 4.0;
    while sx < tt[1].0 - 2.0 {
        let s = (sx - tt[0].0) / (tt[1].0 - tt[0].0);
        let cy = lerp(tt[0].1, tt[1].1, s) + 22.0 * 4.0 * s * (1.0 - s);
        for y in upto(round(cy), deck_y(sx)) {
            put(&mut cv, sx, y, l.deck[1]);
        }
        sx += 4.0;
    }
    for (tx, ty) in tt {
        for xx in through(tx - 2.0, tx + 2.0) {
            put(&mut cv, xx, ty + 4.0, l.deck[1]);
            put(&mut cv, xx, ty + 12.0, l.deck[1]);
        }
    }
    cable(&mut cv, l.deck[0], 118.0, deck_y(118.0), tt[0].0, tt[0].1, 3.0);
    cable(&mut cv, l.deck[0], tt[1].0, tt[1].1, WF + 10.0, deck_y(WF) - 30.0, 8.0);
    let mut lx = 122.0;
    while lx < WF {
        put(&mut cv, lx, round(deck_y(lx)) - 1.0, l.bridge_lamp);
        lx += 9.0;
    }
    for y in upto(HZ, HF) {
        for xx in upto(0.0, WF) {
            let v = (y - HZ) / (HF - HZ);
            let mut c = ramp(&WATER_POS, &l.water, v);
            let band = fbm(xx / 26.0, y * 0.9, 3, 4);
            let src = get(&cv, xx, 2.0 * HZ - y - 1.0);
            let a = unit((band - 0.35) * 2.5) * (0.8 - v * 0.4);
            c = mix(c, mix(src, l.night, 0.3), a * l.reflect);
            if (xx - l.body_pos[0]).abs() < 6.0 - v * 3.0 && noise(xx / 3.0, y * 1.3, 8) > 0.38 {
                c = mix(c, l.moon_path, l.path_amt - v * 0.5);
            }
            put(&mut cv, xx, y, c);
        }
    }
    for xx in upto(0.0, 124.0) {
        put(&mut cv, xx, HZ, l.night);
    }
    cv
}

fn animate(cv: &mut Canvas, l: &Lighting, layout: &Layout, t: f64) {
    for w in &layout.windows {
        let per = 4.0 + (w.id % 7) as f64 * 1.7;
        let k = (t / per + w.seed).floor() as i64;
        let on = hash(w.id, k) < l.lit;
        put(cv, w.x, w.y, if on { l.windows[(w.id % 3) as usize] } else { l.window_off });
    }
    for r in &layout.ripples {
        let period = WF + 30.0;
        let x0 = ((r.start - t * r.speed) % period + period) % period - 15.0;
        for xx in upto(0.0, r.len) {
            add(cv, x0 + xx, r.y, l.dark, 0.6);
        }
    }
    let fx = ((t * 4.0 + 70.0) % (WF + 70.0)) - 35.0;
    let fy = 84.0;
    for k in upto(1.0, 34.0) {
        let sx = fx - k;
        let spread = (k / 6.0).floor();
        add(cv, sx, fy + 1.0 + spread, l.wake, 0.7 - k / 50.0);
        add(cv, sx, fy + 1.0 - spread.min(1.0), l.wake, 0.4 - k / 90.0);
    }
    for xx in upto(0.0, 26.0) {
        for yy in upto(0.0, 3.0) {
            if xx > yy && xx < 25.0 - if yy == 2.0 { 1.0 } else { 0.0 } {
                put(cv, fx + xx, fy - yy + 1.0, l.night);
            }
        }
    }
    for xx in upto(4.0, 21.0) {
        put(cv, fx + xx, fy - 2.0, l.white);
        put(cv, fx + xx, fy - 3.0, if xx % 2.0 != 0.0 { l.deck_lamp } else { l.white });
    }
    for xx in upto(7.0, 18.0) {
        put(cv, fx + xx, fy - 4.0, l.grey);
        put(cv, fx + xx, fy - 5.0, if xx % 2.0 != 0.0 { l.deck_lamp } else { l.white });
    }
    for yy in upto(6.0, 9.0) {
        put(cv, fx + 12.0, fy - yy, l.red);
        put(cv, fx + 13.0, fy - yy, l.night);
    }
    for c in &layout.cars {
        let u = (c.ph + t * c.sp) % 1.0;
        let bx = if c.dir { lerp(WF + 4.0, 118.0, u) } else { lerp(118.0, WF + 4.0, u) };
        let by = round(deck_y(bx)) - 1.0;
        if !(119.0..WF).contains(&bx) {
            continue;
        }
        if c.dir {
            put(cv, bx, by + 1.0, l.car_front[0]);
            put(cv, bx + 1.0, by + 1.0, l.car_front[1]);
        } else {
            put(cv, bx, by + 2.0, l.tail);
            put(cv, bx - 1.0, by + 2.0, l.tail);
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
        let mut base = paint(&lighting, layout);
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
            balance_lift(&mut base, lighting.balance, lighting.lift);
            let pal = fit_palette(&base, 50, &lighting.extras(), 62);
            Encoder::seeded_with(pal, Levels::Ink, Search::Integer, &composite(&base, &lighting, layout).rgb, &base.rgb)
        };
        Built { lighting, base, encoder }
    }
}

pub struct Harbour {
    layout: Layout,
    built: Option<Built>,
    work: Canvas,
}

impl Harbour {
    pub fn new() -> Self {
        Harbour { layout: Layout::new(), built: None, work: Canvas::new(W, H) }
    }
}

impl Artwork for Harbour {
    fn render(&mut self, env: &Environment, t: f64, frame: &mut Frame) {
        let lighting = resolve(env, Lighting::for_phase);
        if self.built.as_ref().is_none_or(|b| b.lighting != lighting) {
            let built = Built::new(lighting, &self.layout);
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
    fn night_is_the_native_lighting() {
        assert_eq!(Lighting::for_phase(Phase::Night, sun()), Lighting::NATIVE);
    }

    #[test]
    fn daytime_city_is_not_a_brightened_night() {
        let night = Lighting::NATIVE;
        let day = Lighting::for_phase(Phase::Daylight, sun());
        let dawn = Lighting::for_phase(Phase::Dawn, sun());
        let dusk = Lighting::for_phase(Phase::Dusk, sun());
        assert!(day.lit * 10.0 < night.lit);
        assert!(day.neon_amt == 0.0 && night.neon_amt == 1.0);
        assert!(dusk.lit > dawn.lit && dawn.neon_amt < dusk.neon_amt);
        assert!(day.tower_body[0] > night.tower_body[0] * 4.0);
        assert_ne!(day.car_front, night.car_front);
        assert!(day.facade_var > 0.0 && night.facade_var == 0.0);
    }
}
