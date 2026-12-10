use super::math::{round, unit};
use crate::wallpaper::{COLS, Frame, PAPER, ROWS, Rect};
use std::sync::LazyLock;

const INK: [f64; 8] = [0.135, 0.257, 0.378, 0.51, 0.635, 0.757, 0.878, 1.0];
const SIZES: [f64; 4] = [0.2, 0.5, 0.85, 1.32];
const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
const DENSITY: f64 = 1.31;
const LOW: f64 = 0.04;
const HIGH: f64 = 0.985;
const CURVE: f64 = 1.1;
const SATURATION: f64 = 0.82;
const BINS: usize = 512;
const MIN_RADIUS: f64 = 0.3;
const TILE: usize = 8;
const OFFSETS: usize = 25;

struct Sample {
    idx: [u32; 4],
    tx: f64,
    ty: f64,
    near: u32,
}

struct Grid {
    gx: usize,
    gy: usize,
    samples: Vec<Sample>,
}

static GRID: LazyLock<Grid> = LazyLock::new(|| {
    let step = 1.0 / DENSITY;
    let gx = (round(COLS as f64 / step) as usize).max(1);
    let gy = (round(ROWS as f64 / step) as usize).max(1);
    let (sx, sy) = (COLS as f64 / gx as f64, ROWS as f64 / gy as f64);
    let mut samples = Vec::with_capacity(gx * gy);
    for j in 0..gy {
        for i in 0..gx {
            let fx = (i as f64 + 0.5) * sx - 0.5;
            let fy = (j as f64 + 0.5) * sy - 0.5;
            let c0 = fx.floor().clamp(0.0, (COLS - 1) as f64) as usize;
            let r0 = fy.floor().clamp(0.0, (ROWS - 1) as f64) as usize;
            let c1 = (COLS - 1).min(c0 + 1);
            let r1 = (ROWS - 1).min(r0 + 1);
            let tx = (fx - c0 as f64).clamp(0.0, 1.0);
            let ty = (fy - r0 as f64).clamp(0.0, 1.0);
            let nr = ((ROWS - 1) as f64).min(round(fy)).max(0.0) as usize;
            let nc = ((COLS - 1) as f64).min(round(fx)).max(0.0) as usize;
            samples.push(Sample {
                idx: [
                    (r0 * COLS + c0) as u32,
                    (r0 * COLS + c1) as u32,
                    (r1 * COLS + c0) as u32,
                    (r1 * COLS + c1) as u32,
                ],
                tx,
                ty,
                near: (nr * COLS + nc) as u32,
            });
        }
    }
    Grid { gx, gy, samples }
});

fn grid() -> &'static Grid {
    &GRID
}

struct Mask {
    radius: i32,
    n: usize,
    cover: Vec<f32>,
}

impl Mask {
    fn new(radius: f64, ox: f64, oy: f64) -> Self {
        let r = (radius + 1.0).ceil() as i32;
        let n = (r * 2 + 1) as usize;
        let mut cover = vec![0f32; n * n];
        for j in 0..n {
            for i in 0..n {
                let mut c = 0;
                for sj in 0..4 {
                    for si in 0..4 {
                        let dx = f64::from(i as i32 - r) + (f64::from(si) + 0.5) / 4.0 - ox;
                        let dy = f64::from(j as i32 - r) + (f64::from(sj) + 0.5) / 4.0 - oy;
                        if dx * dx + dy * dy <= radius * radius {
                            c += 1;
                        }
                    }
                }
                cover[j * n + i] = c as f32 / 16.0;
            }
        }
        Mask { radius: r, n, cover }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Dot {
    level: i8,
    rgb: [u8; 3],
}

const NONE: Dot = Dot { level: -1, rgb: [0; 3] };

#[derive(Clone, Copy)]
struct Place {
    bx: i32,
    by: i32,
    slot: u8,
}

pub struct Raster {
    width: u32,
    height: u32,
    offset: [f64; 2],
    spacing: [f64; 2],
    radius: [f64; 4],
    masks: Vec<Mask>,
    reach: i32,
    places: Vec<Place>,
    dots: Vec<Dot>,
    fresh: Vec<Dot>,
    dirty: Vec<bool>,
    vals: Vec<f32>,
    bright: Vec<[u8; 3]>,
    light: Vec<f64>,
    drawn: Option<(usize, usize)>,
}

fn brighten(c: [u8; 3]) -> [u8; 3] {
    let mx = f64::from(c[0].max(c[1]).max(c[2]).max(1));
    let f = (255.0 / mx) * SATURATION + (1.0 - SATURATION);
    c.map(|v| round((f64::from(v) * f).min(255.0)) as u8)
}

fn light(c: [u8; 3]) -> f64 {
    0.2126 * (f64::from(c[0]) / 255.0) + 0.7152 * (f64::from(c[1]) / 255.0) + 0.0722 * (f64::from(c[2]) / 255.0)
}

impl Raster {
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let (wf, hf) = (f64::from(width), f64::from(height));
        let cw = (wf / COLS as f64).max(hf / ROWS as f64);
        let offset = [(wf - COLS as f64 * cw) / 2.0, (hf - ROWS as f64 * cw) / 2.0];
        let g = grid();
        let spacing = [COLS as f64 * cw / g.gx as f64, ROWS as f64 * cw / g.gy as f64];
        let size = 0.51 / 0.85;
        let radius = SIZES.map(|s| 0.5 * cw * size * s);
        let mut masks = Vec::new();
        let mut reach = 0;
        for r in radius {
            for slot in 0..OFFSETS {
                if r < MIN_RADIUS {
                    masks.push(Mask { radius: 0, n: 0, cover: Vec::new() });
                    continue;
                }
                let q = round(r * 4.0) / 4.0;
                let (ox, oy) = ((slot % 5) as f64 - 2.0, (slot / 5) as f64 - 2.0);
                let m = Mask::new(q, ox / 4.0, oy / 4.0);
                reach = reach.max(m.radius);
                masks.push(m);
            }
        }
        let mut places = Vec::with_capacity(g.gx * g.gy);
        for j in 0..g.gy {
            for i in 0..g.gx {
                let cx = offset[0] + (i as f64 + 0.5) * spacing[0];
                let cy = offset[1] + (j as f64 + 0.5) * spacing[1];
                let (bx, by) = (cx.floor(), cy.floor());
                let qx = round((cx - bx - 0.5) * 4.0) as i32 + 2;
                let qy = round((cy - by - 0.5) * 4.0) as i32 + 2;
                places.push(Place { bx: bx as i32, by: by as i32, slot: (qy * 5 + qx) as u8 });
            }
        }
        let tiles = g.gx.div_ceil(TILE) * g.gy.div_ceil(TILE);
        Raster {
            width,
            height,
            offset,
            spacing,
            radius,
            masks,
            reach,
            places,
            dots: vec![NONE; g.gx * g.gy],
            fresh: vec![NONE; g.gx * g.gy],
            dirty: vec![false; tiles],
            vals: vec![0.0; COLS * ROWS],
            bright: Vec::new(),
            light: Vec::new(),
            drawn: None,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn draw(&mut self, frame: &Frame, out: &mut Vec<u8>) -> Option<Rect> {
        debug_assert!(frame.cols == COLS && frame.rows == ROWS);
        let (w, h) = (self.width as usize, self.height as usize);
        let expected = w * h * 4;
        let mut full = out.len() != expected;
        out.resize(expected, 0);
        let identity = (out.as_ptr() as usize, out.len());
        full |= self.drawn != Some(identity);

        self.bright.clear();
        self.light.clear();
        self.bright.extend(frame.palette.iter().map(|c| brighten(*c)));
        self.light.extend(frame.palette.iter().map(|c| light(*c)));
        let paper = (brighten(PAPER), light(PAPER));
        let mut vmax = 0.0f64;
        for (v, cell) in self.vals.iter_mut().zip(&frame.cells) {
            let l = self.light.get(usize::from(cell.key)).copied().unwrap_or(paper.1);
            *v = (INK[usize::from(cell.level.min(7))] * l) as f32;
            vmax = vmax.max(f64::from(*v));
        }
        let mut hist = [0u32; BINS];
        for v in &self.vals {
            hist[((f64::from(*v) / if vmax == 0.0 { 1.0 } else { vmax } * BINS as f64).floor() as usize)
                .min(BINS - 1)] += 1;
        }
        let total = self.vals.len() as f64;
        let percentile = |q: f64| {
            let want = q * total;
            let mut acc = 0.0;
            for (k, n) in hist.iter().enumerate() {
                acc += f64::from(*n);
                if acc >= want {
                    return ((k as f64 + 0.5) / BINS as f64) * vmax;
                }
            }
            vmax
        };
        let lo = percentile(LOW);
        let hi = percentile(HIGH).max(lo + 1e-4);

        let g = grid();
        self.dirty.fill(false);
        let tiles_x = g.gx.div_ceil(TILE);
        let mut dirty_tiles = 0;
        for j in 0..g.gy {
            for i in 0..g.gx {
                let n = j * g.gx + i;
                let s = &g.samples[n];
                let v = |k: usize| f64::from(self.vals[s.idx[k] as usize]);
                let val = v(0) * (1.0 - s.tx) * (1.0 - s.ty)
                    + v(1) * s.tx * (1.0 - s.ty)
                    + v(2) * (1.0 - s.tx) * s.ty
                    + v(3) * s.tx * s.ty;
                let t = unit((val - lo) / (hi - lo)).powf(CURVE);
                let x = t * 4.0 - 0.5;
                let mut level = x.floor();
                if x - level > (f64::from(BAYER[(j & 3) * 4 + (i & 3)]) + 0.5) / 16.0 {
                    level += 1.0;
                }
                let dot = if level < 0.0 {
                    NONE
                } else {
                    let level = (level as usize).min(3);
                    if self.radius[level] < MIN_RADIUS {
                        NONE
                    } else {
                        let key = usize::from(frame.cells[s.near as usize].key);
                        Dot { level: level as i8, rgb: self.bright.get(key).copied().unwrap_or(paper.0) }
                    }
                };
                self.fresh[n] = dot;
                if dot != self.dots[n] {
                    let tile = (j / TILE) * tiles_x + i / TILE;
                    if !self.dirty[tile] {
                        self.dirty[tile] = true;
                        dirty_tiles += 1;
                    }
                }
            }
        }
        std::mem::swap(&mut self.dots, &mut self.fresh);
        self.drawn = Some(identity);

        if full || dirty_tiles * 2 > self.dirty.len() {
            let all = Rect { x: 0, y: 0, width: self.width, height: self.height };
            self.render(out, all);
            return Some(all);
        }
        if dirty_tiles == 0 {
            return None;
        }
        let mut bounds: Option<(u32, u32, u32, u32)> = None;
        let tiles_y = g.gy.div_ceil(TILE);
        for ty in 0..tiles_y {
            let mut tx = 0;
            while tx < tiles_x {
                if !self.dirty[ty * tiles_x + tx] {
                    tx += 1;
                    continue;
                }
                let start = tx;
                while tx < tiles_x && self.dirty[ty * tiles_x + tx] {
                    tx += 1;
                }
                let (i0, i1) = (start * TILE, (tx * TILE).min(g.gx));
                let (j0, j1) = (ty * TILE, ((ty + 1) * TILE).min(g.gy));
                let pad = f64::from(self.reach + 1);
                let x0 = (self.offset[0] + i0 as f64 * self.spacing[0] - pad).floor().max(0.0) as u32;
                let y0 = (self.offset[1] + j0 as f64 * self.spacing[1] - pad).floor().max(0.0) as u32;
                let x1 = ((self.offset[0] + i1 as f64 * self.spacing[0] + pad).ceil().max(0.0) as u32).min(self.width);
                let y1 = ((self.offset[1] + j1 as f64 * self.spacing[1] + pad).ceil().max(0.0) as u32).min(self.height);
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                self.render(out, Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 });
                bounds = Some(match bounds {
                    None => (x0, y0, x1, y1),
                    Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
                });
            }
        }
        bounds.map(|(x0, y0, x1, y1)| Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
    }

    fn render(&self, out: &mut [u8], rect: Rect) {
        let w = self.width as usize;
        let (x0, y0, x1, y1) =
            (rect.x as i32, rect.y as i32, (rect.x + rect.width) as i32, (rect.y + rect.height) as i32);
        for y in y0..y1 {
            let row = &mut out[(y as usize * w + x0 as usize) * 4..(y as usize * w + x1 as usize) * 4];
            for px in row.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&[PAPER[0], PAPER[1], PAPER[2], 255]);
            }
        }
        let g = grid();
        let pad = f64::from(self.reach + 1);
        let range = |lo: i32, hi: i32, off: f64, step: f64, count: usize| {
            let a = ((f64::from(lo) - pad - off) / step - 0.5).floor().max(0.0) as usize;
            let b = (((f64::from(hi) + pad - off) / step).ceil().max(0.0) as usize).min(count);
            a..b
        };
        let irange = range(x0, x1, self.offset[0], self.spacing[0], g.gx);
        let jrange = range(y0, y1, self.offset[1], self.spacing[1], g.gy);
        for level in 0..4 {
            if self.radius[level] < MIN_RADIUS {
                continue;
            }
            for j in jrange.clone() {
                for i in irange.clone() {
                    let n = j * g.gx + i;
                    let dot = self.dots[n];
                    if dot.level != level as i8 {
                        continue;
                    }
                    let place = self.places[n];
                    let mask = &self.masks[level * OFFSETS + usize::from(place.slot)];
                    stamp(out, w, (x0, y0, x1, y1), place, mask, dot.rgb);
                }
            }
        }
    }
}

fn stamp(out: &mut [u8], w: usize, clip: (i32, i32, i32, i32), place: Place, mask: &Mask, rgb: [u8; 3]) {
    let (cx0, cy0, cx1, cy1) = clip;
    let left = place.bx - mask.radius;
    let top = place.by - mask.radius;
    let i0 = (cx0 - left).max(0) as usize;
    let i1 = ((cx1 - left).max(0) as usize).min(mask.n);
    let color = rgb.map(f64::from);
    for j in 0..mask.n {
        let y = top + j as i32;
        if y < cy0 || y >= cy1 {
            continue;
        }
        let cover = &mask.cover[j * mask.n..(j + 1) * mask.n];
        for (i, &cov) in cover.iter().enumerate().take(i1).skip(i0) {
            let c = f64::from(cov);
            if c <= 0.0 {
                continue;
            }
            let o = (y as usize * w + (left + i as i32) as usize) * 4;
            for k in 0..3 {
                let v = color[k] * c + f64::from(out[o + k]) * (1.0 - c);
                out[o + k] = v.round_ties_even().clamp(0.0, 255.0) as u8;
            }
        }
    }
}
