use super::canvas::{Canvas, balance, fit_palette};
use super::encode::{Encoder, Levels, Search};
use super::math::{Col, Rng, fbm, hash, hex, lerp, mix, noise, ramp, round, through, unit, upto};
use super::{Artwork, lighting, resolve};
use crate::wallpaper::{COLS, Environment, Frame, ROWS};
use mojave_core::phase::{Phase, Sun};

const W: usize = COLS;
const H: usize = ROWS;
const WF: f64 = W as f64;
const HF: f64 = H as f64;
const AIR: u8 = 1;
const TRUNK: u8 = 2;
const FLOOR: u8 = 3;
const TRAIL: u8 = 4;
const GROUND: f64 = 84.0;
const AIR_POS: [f64; 3] = [0.0, 0.6, 1.0];
const RANKS: [(f64, usize, f64, f64); 4] =
    [(0.8, 7, 3.0, 5.0), (0.55, 5, 5.0, 7.0), (0.25, 3, 8.0, 12.0), (0.0, 2, 16.0, 22.0)];
const KEYS: usize = 62;
const FLIES: usize = 8;

lighting! {
    pub struct Lighting {
        air: [Col; 3],
        trunk_lit: [Col; 2],
        trunk_shade: [Col; 2],
        fern: [Col; 3],
        trail: Col,
        beam: Col,
        mist: Col,
        white: Col,
        body: Col,
        head: Col,
        legs: Col,
        pack: Col,
        lamp: Col,
        firefly: Col,
        rim_col: Col,
        rim: f64,
        balance: f64,
        beam_gain: f64,
        beam_tilt: f64,
        mist_gain: f64,
        mist_cut: f64,
        mist_y0: f64,
        mist_y1: f64,
        motes: f64,
        fireflies: f64,
        lamp_gain: f64,
    }
}

impl Lighting {
    pub const NATIVE: Lighting = Lighting {
        air: [hex(0xe8eed8), hex(0xc8d4b0), hex(0xa8bc94)],
        trunk_lit: [hex(0xe8a07a), hex(0xc8d0b0)],
        trunk_shade: [hex(0x7a3e32), hex(0xa0ac8c)],
        fern: [hex(0xb8dc80), hex(0x6a9a50), hex(0x3a5a32)],
        trail: hex(0xd8c4a0),
        beam: hex(0xfff8e0),
        mist: hex(0xf4f4e4),
        white: hex(0xffffff),
        body: hex(0xe86a4a),
        head: hex(0xe8c8a0),
        legs: hex(0x2a2420),
        pack: hex(0x3a6aa8),
        lamp: hex(0xfff0b0),
        firefly: hex(0xd8f070),
        rim_col: hex(0xffc890),
        rim: 0.0,
        balance: 0.45,
        beam_gain: 1.0,
        beam_tilt: 0.55,
        mist_gain: 0.4,
        mist_cut: 0.45,
        mist_y0: 60.0,
        mist_y1: 92.0,
        motes: 1.0,
        fireflies: 0.0,
        lamp_gain: 0.0,
    };

    const DAWN: Lighting = Lighting {
        air: [hex(0xa8b6c8), hex(0xe8c8b8), hex(0xd8b09c)],
        trunk_lit: [hex(0xf4a870), hex(0xdcc8a8)],
        trunk_shade: [hex(0x5e3c46), hex(0x8c98a2)],
        fern: [hex(0xc8d890), hex(0x6c9468), hex(0x2e4a3c)],
        trail: hex(0xe0c4a0),
        beam: hex(0xffd8a0),
        mist: hex(0xf8e8e0),
        white: hex(0xfff0e0),
        rim: 0.3,
        beam_gain: 0.8,
        beam_tilt: 0.8,
        mist_gain: 0.65,
        mist_cut: 0.36,
        mist_y0: 66.0,
        mist_y1: 104.0,
        motes: 0.8,
        ..Lighting::NATIVE
    };

    const DUSK: Lighting = Lighting {
        air: [hex(0xa89070), hex(0x8c7050), hex(0x5c4838)],
        trunk_lit: [hex(0xd8804e), hex(0xa89878)],
        trunk_shade: [hex(0x2a1214), hex(0x4c4034)],
        fern: [hex(0xa0a860), hex(0x52703c), hex(0x22341f)],
        trail: hex(0xb89870),
        beam: hex(0xf0b868),
        mist: hex(0xe0a868),
        white: hex(0xf0d8b0),
        body: hex(0xc85a3c),
        rim: 0.25,
        rim_col: hex(0xf0a060),
        balance: 0.35,
        beam_gain: 0.45,
        beam_tilt: 0.8,
        mist_gain: 0.5,
        mist_cut: 0.42,
        mist_y0: 62.0,
        mist_y1: 94.0,
        motes: 0.5,
        ..Lighting::NATIVE
    };

    const NIGHT: Lighting = Lighting {
        air: [hex(0x141a1e), hex(0x1e272b), hex(0x222c2e)],
        trunk_lit: [hex(0x242c32), hex(0x2a3236)],
        trunk_shade: [hex(0x0a0e12), hex(0x1c262a)],
        fern: [hex(0x26322e), hex(0x182220), hex(0x0c1214)],
        trail: hex(0x2a3234),
        beam: hex(0xa8b4c0),
        mist: hex(0x66727a),
        white: hex(0xc0c8d0),
        body: hex(0x3a2a30),
        head: hex(0x7a6a60),
        legs: hex(0x0c0c10),
        pack: hex(0x1a2a48),
        rim: 0.22,
        rim_col: hex(0x8a96a2),
        balance: 0.1,
        beam_gain: 0.14,
        beam_tilt: 0.35,
        mist_gain: 0.07,
        mist_cut: 0.5,
        mist_y0: 62.0,
        mist_y1: 94.0,
        motes: 0.1,
        fireflies: 1.0,
        lamp_gain: 1.0,
        ..Lighting::NATIVE
    };

    fn for_phase(phase: Phase, _sun: Sun) -> Lighting {
        match phase {
            Phase::Daylight => Lighting::NATIVE,
            Phase::Dawn => Lighting::DAWN,
            Phase::Dusk => Lighting::DUSK,
            Phase::Night => Lighting::NIGHT,
        }
    }

    fn extras(&self) -> Vec<Col> {
        let mut v = vec![self.white, self.beam, self.legs, self.pack, self.body, self.head];
        if self.lamp_gain > 0.0 {
            v.push(self.lamp);
        }
        if self.fireflies > 0.0 {
            v.push(self.firefly);
        }
        v
    }
}

struct Trunk {
    far: f64,
    cx: f64,
    w: f64,
    id: i64,
}

struct Layout {
    trunks: Vec<Trunk>,
}

impl Layout {
    fn new() -> Self {
        let mut r = Rng::new(21);
        let mut trunks = Vec::new();
        for (far, n, wmin, wmax) in RANKS {
            for i in 0..n {
                let cx = ((i as f64 + 0.2 + r.next() * 0.6) / n as f64) * WF;
                let w = wmin + r.next() * (wmax - wmin);
                trunks.push(Trunk { far, cx, w, id: i as i64 });
            }
        }
        Layout { trunks }
    }
}

fn trail(y: f64) -> f64 {
    96.0 + (y / 6.0).sin() * 10.0 - (y - GROUND) * 1.4
}

fn paint(l: &Lighting, layout: &Layout) -> Canvas {
    let mut cv = Canvas::new(W, H);
    cv.each(0.0, 0.0, WF, GROUND + 2.0, |_, y| Some(ramp(&AIR_POS, &l.air, y as f64 / (GROUND + 2.0))), AIR);
    for tr in &layout.trunks {
        let far = tr.far;
        let lit = mix(l.trunk_lit[0], l.trunk_lit[1], far);
        let sh = mix(l.trunk_shade[0], l.trunk_shade[1], far);
        let base0 = GROUND + (1.0 - far) * 10.0;
        for y in upto(0.0, HF.min(base0)) {
            let flare = if y > base0 - 10.0 { (y - base0 + 10.0) * 0.25 * (1.0 - far) } else { 0.0 };
            for x in through((tr.cx - tr.w / 2.0 - flare).floor(), tr.cx + tr.w / 2.0 + flare) {
                let u = (x - tr.cx + tr.w / 2.0 + flare) / (tr.w + 2.0 * flare);
                let furrow = (x * (2.6 - far) + noise(x / 2.0, y / 10.0, tr.id) * 2.0).sin() > 0.55;
                let mut c = mix(mix(sh, lit, unit(u * 1.2 - 0.1)), sh, if furrow { 0.45 } else { 0.0 });
                if l.rim > 0.0 {
                    c = mix(c, l.rim_col, l.rim * unit(1.0 - u * 10.0) * (1.0 - far * 0.6));
                }
                cv.put(x, y, c, Some(TRUNK));
            }
        }
    }
    for y in upto(GROUND, HF) {
        for x in upto(0.0, WF) {
            if cv.mask[y as usize * W + x as usize] == TRUNK && y < GROUND + 4.0 {
                continue;
            }
            let n = fbm(x / 4.0, y / 2.5, 3, 5);
            let frond = noise(x / 1.6, y / 1.2, 7) > 0.45 - n * 0.3;
            let c = mix(if frond { l.fern[0] } else { l.fern[1] }, l.fern[2], unit((y - GROUND) / 50.0));
            cv.put(x, y, c, Some(FLOOR));
        }
    }
    for y in upto(GROUND, HF) {
        let w = 1.0 + (y - GROUND) * 0.18;
        cv.rect(trail(y) - w, y, trail(y) + w, y + 1.0, l.trail, Some(TRAIL));
    }
    balance(&mut cv, l.balance);
    cv
}

fn mist(cv: &mut Canvas, l: &Lighting, t: f64) {
    let (y0, y1, a, speed, scale, cut, seed) = (l.mist_y0, l.mist_y1, l.mist_gain, 0.06, 24.0, l.mist_cut, 3);
    for y in upto(y0, y1) {
        for x in upto(0.0, WF) {
            let n = fbm(x / scale - t * speed, y / (scale * 0.2) + seed as f64, 3, seed);
            let edge = 1.0 - ((y - y0) / (y1 - y0) - 0.5).abs() * 2.0;
            let al = unit((n - cut) * 2.4) * a * unit(edge * 1.6);
            if al > 0.02 {
                cv.add(x, y, l.mist, al);
            }
        }
    }
}

fn show(cv: &mut Canvas, x: f64, y: f64, c: Col, a: f64) {
    if a >= 1.0 {
        cv.put(x, y, c, None);
    } else {
        cv.add(x, y, c, a);
    }
}

fn animate(cv: &mut Canvas, l: &Lighting, t: f64) {
    if l.beam_gain > 0.0 {
        let shift = (0.55 - l.beam_tilt) * 40.0;
        for b in 0..4 {
            let x0 = 40.0 + f64::from(b) * 38.0;
            for y in upto(0.0, GROUND + 6.0) {
                for dx in through(-4.0, 4.0) {
                    let x = x0 + y * l.beam_tilt + shift + dx;
                    let n = fbm(x / 10.0 - t * 0.12, y / 8.0, 2, i64::from(b) + 3);
                    let a = (1.0 - dx.abs() / 5.0) * unit(n * 1.5 - 0.15) * 0.75 * l.beam_gain;
                    if a > 0.02 {
                        cv.add(x, y, l.beam, a);
                    }
                }
            }
        }
    }
    mist(cv, l, t);
    for k in 0..20 {
        let a = unit(l.motes * 20.0 - f64::from(k));
        if a <= 0.0 {
            continue;
        }
        let k = f64::from(k);
        let x = (k * 37.0 + t * 2.0) % WF;
        let y = (k * 23.0 + (t * 0.5 + k).sin() * 4.0) % 80.0;
        cv.add(x, y, l.beam, 0.6 * a);
    }
    for k in 0..FLIES {
        let a = unit(l.fireflies * FLIES as f64 - k as f64);
        if a <= 0.0 {
            continue;
        }
        let i = k as i64;
        let x = (hash(i, 71) * WF + t * (0.5 + hash(i, 72)) + (t * 0.3 + k as f64 * 2.0).sin() * 6.0).rem_euclid(WF);
        let y = 52.0 + hash(i, 73) * 30.0 + (t * 0.4 + k as f64).sin() * 5.0;
        cv.add(x, y, l.firefly, 0.95 * a);
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            cv.add(x + dx, y + dy, l.firefly, 0.22 * a);
        }
    }
    let p = (t % 30.0) / 30.0;
    let y = round(lerp(HF - 4.0, GROUND + 4.0, p));
    let x = trail(y);
    let step = (t * 3.0).floor() % 2.0;
    if l.lamp_gain > 0.0 {
        for dy in upto(-9.0, -2.0) {
            for dx in through(-5.0, 5.0) {
                let d = (dx / 5.0).hypot((dy + 5.5) / 3.5);
                cv.add(x + dx, y + dy, l.lamp, l.lamp_gain * 0.45 * unit(1.0 - d));
            }
        }
    }
    cv.put(x, y - 3.0, l.head, None);
    cv.put(x, y - 2.0, l.body, None);
    cv.put(x, y - 1.0, l.body, None);
    cv.put(x - step, y, l.legs, None);
    cv.put(x + 1.0 - step, y, l.legs, None);
    cv.rect(x - 1.0, y - 2.0, x, y - 1.0, l.pack, None);
    show(cv, x, y - 3.0, l.lamp, l.lamp_gain);
}

fn composite(base: &Canvas, l: &Lighting) -> Canvas {
    let mut cv = Canvas::new(W, H);
    cv.rgb.copy_from_slice(&base.rgb);
    cv.mask.copy_from_slice(&base.mask);
    animate(&mut cv, l, 0.0);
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
        let pal = fit_palette(&base, 50, &lighting.extras(), KEYS);
        let encoder =
            Encoder::seeded_with(pal, Levels::Ink, Search::Integer, &composite(&base, &lighting).rgb, &base.rgb);
        Built { lighting, base, encoder }
    }
}

pub struct Redwood {
    layout: Layout,
    built: Option<Built>,
    work: Canvas,
}

impl Redwood {
    pub fn new() -> Self {
        Redwood { layout: Layout::new(), built: None, work: Canvas::new(W, H) }
    }
}

impl Artwork for Redwood {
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
        animate(&mut self.work, &built.lighting, t);
        built.encoder.encode(&self.work.rgb, &mut frame.cells);
    }
}
