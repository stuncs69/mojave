pub type Col = [f64; 3];

pub const fn hex(v: u32) -> Col {
    [((v >> 16) & 255) as f64, ((v >> 8) & 255) as f64, (v & 255) as f64]
}

pub const fn pad<const N: usize>(colors: &[u32]) -> [Col; N] {
    let mut out = [[0.0; 3]; N];
    let mut i = 0;
    while i < colors.len() {
        out[i] = hex(colors[i]);
        i += 1;
    }
    out
}

pub fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub fn unit(v: f64) -> f64 {
    clamp(v, 0.0, 1.0)
}

pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

pub fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

pub fn mix(a: Col, b: Col, t: f64) -> Col {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

pub fn ramp(pos: &[f64], cols: &[Col], t: f64) -> Col {
    let t = unit(t);
    for i in 1..pos.len() {
        if t <= pos[i] {
            let span = pos[i] - pos[i - 1];
            return mix(cols[i - 1], cols[i], (t - pos[i - 1]) / if span == 0.0 { 1.0 } else { span });
        }
    }
    cols[pos.len() - 1]
}

pub fn lum(c: Col) -> f64 {
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0
}

pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Rng(seed)
    }

    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4294967296.0
    }
}

fn hash2(x: i64, y: i64, s: i64) -> f64 {
    let h = x.wrapping_mul(374761393).wrapping_add(y.wrapping_mul(668265263)).wrapping_add(s.wrapping_mul(2147483647))
        as u32;
    let h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    f64::from(h ^ (h >> 16)) / 4294967296.0
}

pub fn hash(a: i64, b: i64) -> f64 {
    let h = (a.wrapping_mul(374761393).wrapping_add(b.wrapping_mul(668265263)) as u32).wrapping_mul(1274126177);
    let h = h ^ (h >> 15);
    f64::from(h.wrapping_mul(2246822519) ^ (h >> 13)) / 4294967296.0
}

pub fn noise(x: f64, y: f64, seed: i64) -> f64 {
    let (xf, yf) = (x.floor(), y.floor());
    let (xi, yi) = (xf as i64, yf as i64);
    let (fx, fy) = (smooth(x - xf), smooth(y - yf));
    let a = hash2(xi, yi, seed);
    let b = hash2(xi + 1, yi, seed);
    let c = hash2(xi, yi + 1, seed);
    let d = hash2(xi + 1, yi + 1, seed);
    lerp(lerp(a, b, fx), lerp(c, d, fx), fy)
}

pub fn fbm(x: f64, y: f64, octaves: i64, seed: i64) -> f64 {
    let (mut v, mut amp, mut f, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for i in 0..octaves {
        v += amp * noise(x * f, y * f, seed + i * 17);
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    v / norm
}

pub trait Blend: Sized {
    fn blend(&self, to: &Self, t: f64) -> Self;
}

impl Blend for f64 {
    fn blend(&self, to: &Self, t: f64) -> Self {
        lerp(*self, *to, t)
    }
}

impl<T: Blend, const N: usize> Blend for [T; N] {
    fn blend(&self, to: &Self, t: f64) -> Self {
        std::array::from_fn(|i| self[i].blend(&to[i], t))
    }
}

pub fn upto(a: f64, b: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(a), |v| Some(v + 1.0)).take_while(move |v| *v < b)
}

pub fn through(a: f64, b: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(a), |v| Some(v + 1.0)).take_while(move |v| *v <= b)
}
