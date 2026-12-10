use super::math::{Col, clamp, lerp, lum, round};

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<f32>,
    pub mask: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, rgb: vec![0.0; w * h * 3], mask: vec![0; w * h] }
    }

    pub fn index_round(&self, x: f64, y: f64) -> Option<usize> {
        self.index(round(x), round(y))
    }

    pub fn index_trunc(&self, x: f64, y: f64) -> Option<usize> {
        self.index(x.trunc(), y.trunc())
    }

    fn index(&self, x: f64, y: f64) -> Option<usize> {
        if x < 0.0 || y < 0.0 || x >= self.w as f64 || y >= self.h as f64 {
            None
        } else {
            Some(y as usize * self.w + x as usize)
        }
    }

    pub fn set(&mut self, i: usize, c: Col) {
        self.rgb[i * 3] = c[0] as f32;
        self.rgb[i * 3 + 1] = c[1] as f32;
        self.rgb[i * 3 + 2] = c[2] as f32;
    }

    pub fn get(&self, i: usize) -> Col {
        [f64::from(self.rgb[i * 3]), f64::from(self.rgb[i * 3 + 1]), f64::from(self.rgb[i * 3 + 2])]
    }

    pub fn blend(&mut self, i: usize, c: Col, a: f64) {
        blend_px(&mut self.rgb, i, c, a);
    }

    pub fn put(&mut self, x: f64, y: f64, c: Col, m: Option<u8>) {
        if let Some(i) = self.index_round(x, y) {
            self.set(i, c);
            if let Some(m) = m {
                self.mask[i] = m;
            }
        }
    }

    pub fn add(&mut self, x: f64, y: f64, c: Col, a: f64) {
        if a <= 0.0 {
            return;
        }
        if let Some(i) = self.index_round(x, y) {
            self.blend(i, c, a.min(1.0));
        }
    }

    pub fn each(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, mut f: impl FnMut(usize, usize) -> Option<Col>, m: u8) {
        let ys = y0.floor().max(0.0) as usize;
        let ye = (y1.ceil().min(self.h as f64)).max(0.0) as usize;
        let xs = x0.floor().max(0.0) as usize;
        let xe = (x1.ceil().min(self.w as f64)).max(0.0) as usize;
        for y in ys..ye {
            for x in xs..xe {
                if let Some(c) = f(x, y) {
                    self.put(x as f64, y as f64, c, Some(m));
                }
            }
        }
    }

    pub fn rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, c: Col, m: Option<u8>) {
        let ys = y0.floor().max(0.0) as usize;
        let ye = (y1.ceil().min(self.h as f64)).max(0.0) as usize;
        let xs = x0.floor().max(0.0) as usize;
        let xe = (x1.ceil().min(self.w as f64)).max(0.0) as usize;
        for y in ys..ye {
            for x in xs..xe {
                self.put(x as f64, y as f64, c, m);
            }
        }
    }
}

pub fn blend_px(rgb: &mut [f32], i: usize, c: Col, a: f64) {
    for k in 0..3 {
        let v = f64::from(rgb[i * 3 + k]);
        rgb[i * 3 + k] = (v + (c[k] - v) * a) as f32;
    }
}

pub fn balance(cv: &mut Canvas, k: f64) {
    balance_lift(cv, k, 1.0);
}

pub fn balance_lift(cv: &mut Canvas, k: f64, lift: f64) {
    let n = cv.w * cv.h;
    let mut ys = vec![0f32; n];
    for (i, y) in ys.iter_mut().enumerate() {
        let c = cv.get(i);
        *y = ((0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0) as f32;
    }
    let mut sorted: Vec<f32> = (0..cv.h)
        .step_by(2)
        .flat_map(|y| (0..cv.w).step_by(2).map(move |x| (y, x)))
        .map(|(y, x)| ys[y * cv.w + x])
        .collect();
    sorted.sort_by(f32::total_cmp);
    for (i, &y) in ys.iter().enumerate() {
        let m = sorted.len();
        if f64::from(y) <= 0.002 {
            continue;
        }
        let rank = sorted.partition_point(|v| *v < y) as f64 / m as f64;
        let y = f64::from(y);
        let eq = 0.05 + rank * 0.9;
        let eq = if lift < 1.0 {
            1.0 - (1.0 - eq).powf(1.0 / lift)
        } else if lift > 1.0 {
            eq.powf(lift)
        } else {
            eq
        };
        let want = lerp(y, eq, k);
        let f = want / y;
        for c in 0..3 {
            cv.rgb[i * 3 + c] = (f64::from(cv.rgb[i * 3 + c]) * f).min(255.0) as f32;
        }
    }
}

pub fn fit_palette(cv: &Canvas, n: usize, extras: &[Col], keys: usize) -> Vec<Col> {
    let mut px: Vec<Col> = Vec::with_capacity(cv.w * cv.h / 4 + 1);
    for y in (0..cv.h).step_by(2) {
        for x in (0..cv.w).step_by(2) {
            px.push(cv.get(y * cv.w + x));
        }
    }
    let mut boxes = vec![px];
    while boxes.len() < n {
        let (mut bi, mut best, mut bc) = (None, 0.0, 0);
        for (i, b) in boxes.iter().enumerate() {
            if b.len() < 2 {
                continue;
            }
            for c in 0..3 {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for p in b {
                    lo = lo.min(p[c]);
                    hi = hi.max(p[c]);
                }
                let s = (hi - lo) * (b.len() as f64).sqrt();
                if s > best {
                    best = s;
                    bi = Some(i);
                    bc = c;
                }
            }
        }
        let Some(bi) = bi.filter(|_| best >= 1.0) else { break };
        let mut b = std::mem::take(&mut boxes[bi]);
        b.sort_by(|p, q| p[bc].total_cmp(&q[bc]));
        let tail = b.split_off(b.len() >> 1);
        boxes[bi] = b;
        boxes.insert(bi + 1, tail);
    }
    let mut pal: Vec<Col> = boxes
        .iter()
        .map(|b| {
            let mut s = [0.0; 3];
            for p in b {
                s[0] += p[0];
                s[1] += p[1];
                s[2] += p[2];
            }
            let n = b.len() as f64;
            [s[0] / n, s[1] / n, s[2] / n]
        })
        .collect();
    for e in extras {
        if pal.len() >= keys {
            break;
        }
        if !pal.iter().any(|p| (p[0] - e[0]).powi(2) + (p[1] - e[1]).powi(2) + (p[2] - e[2]).powi(2) < 140.0) {
            pal.push(*e);
        }
    }
    pal.sort_by(|a, b| lum(*a).total_cmp(&lum(*b)));
    pal.truncate(keys);
    pal
}

pub fn to_u8(c: Col) -> [u8; 3] {
    [round(clamp(c[0], 0.0, 255.0)) as u8, round(clamp(c[1], 0.0, 255.0)) as u8, round(clamp(c[2], 0.0, 255.0)) as u8]
}
