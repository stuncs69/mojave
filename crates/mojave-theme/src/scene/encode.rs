use super::math::{Col, clamp, lum, mix, round};
use crate::wallpaper::Cell;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub enum Levels {
    Classic,
    Ink,
}

#[derive(Debug, Clone, Copy)]
pub enum Search {
    Exact,
    Integer,
}

const INK: [f64; 8] = [0.135, 0.257, 0.378, 0.51, 0.635, 0.757, 0.878, 1.0];
const BUCKETS: usize = 1 << 15;
const UNSEEN: u8 = u8::MAX;
const MEMO_LIMIT: usize = 1 << 16;

pub struct Encoder {
    pal: Vec<Col>,
    lum: Vec<f64>,
    levels: Levels,
    table: Vec<u8>,
    memo: HashMap<u32, u8>,
    base: Vec<f32>,
    base_cells: Vec<Cell>,
}

impl Encoder {
    pub fn new(pal: Vec<Col>, levels: Levels, _search: Search) -> Self {
        let lum = pal.iter().map(|c| lum(*c)).collect();
        Encoder {
            pal,
            lum,
            levels,
            table: vec![UNSEEN; BUCKETS],
            memo: HashMap::new(),
            base: Vec::new(),
            base_cells: Vec::new(),
        }
    }

    pub fn seeded_with(pal: Vec<Col>, levels: Levels, search: Search, seed: &[f32], base: &[f32]) -> Self {
        let mut enc = Encoder::new(pal, levels, search);
        for px in seed.as_chunks::<3>().0 {
            let (r, g, b) = clamped(px);
            let bucket = bucket(r, g, b);
            if enc.table[bucket] == UNSEEN {
                enc.table[bucket] = match search {
                    Search::Exact => enc.nearest(r, g, b),
                    Search::Integer => enc.nearest(r.trunc(), g.trunc(), b.trunc()),
                };
            }
        }
        let cells = base.as_chunks::<3>().0.iter().map(|px| enc.cell(px)).collect();
        enc.base = base.to_vec();
        enc.base_cells = cells;
        enc
    }

    pub fn palette(&self) -> Vec<[u8; 3]> {
        self.pal.iter().map(|c| super::canvas::to_u8(*c)).collect()
    }

    fn nearest(&self, r: f64, g: f64, b: f64) -> u8 {
        let (mut best, mut bd) = (0, f64::INFINITY);
        for (i, p) in self.pal.iter().enumerate() {
            let d = (p[0] - r).powi(2) * 0.3 + (p[1] - g).powi(2) * 0.59 + (p[2] - b).powi(2) * 0.11;
            if d < bd {
                bd = d;
                best = i;
            }
        }
        best as u8
    }

    fn lookup(&mut self, r: f64, g: f64, b: f64) -> u8 {
        let seeded = self.table[bucket(r, g, b)];
        if seeded != UNSEEN {
            return seeded;
        }
        let (ri, gi, bi) = (r as u32, g as u32, b as u32);
        let key = (ri << 16) | (gi << 8) | bi;
        if let Some(k) = self.memo.get(&key) {
            return *k;
        }
        let k = self.nearest(f64::from(ri), f64::from(gi), f64::from(bi));
        if self.memo.len() >= MEMO_LIMIT {
            self.memo.clear();
        }
        self.memo.insert(key, k);
        k
    }

    fn cell(&mut self, rgb: &[f32]) -> Cell {
        let (r, g, b) = clamped(rgb);
        let k = usize::from(self.lookup(r, g, b));
        let y = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
        let level = match self.levels {
            Levels::Classic => {
                if y > 0.86 {
                    7
                } else {
                    clamp(round(5.0 + (y - self.lum[k]) * 12.0), 3.0, 6.0) as u8
                }
            }
            Levels::Ink => {
                let want = if self.lum[k] > 0.0 { y / self.lum[k] } else { 0.0 };
                let (mut lv, mut bd) = (7, f64::INFINITY);
                for (l, ink) in INK.iter().enumerate().skip(2) {
                    let d = (ink - want).abs();
                    if d < bd {
                        bd = d;
                        lv = l;
                    }
                }
                lv as u8
            }
        };
        Cell { key: k as u8, level }
    }

    pub fn encode(&mut self, rgb: &[f32], cells: &mut [Cell]) {
        let reuse = self.base.len() == rgb.len();
        for (i, (cell, px)) in cells.iter_mut().zip(rgb.as_chunks::<3>().0).enumerate() {
            *cell = if reuse && px == &self.base[i * 3..i * 3 + 3] { self.base_cells[i] } else { self.cell(px) };
        }
    }
}

fn clamped(px: &[f32]) -> (f64, f64, f64) {
    (clamp(f64::from(px[0]), 0.0, 255.0), clamp(f64::from(px[1]), 0.0, 255.0), clamp(f64::from(px[2]), 0.0, 255.0))
}

fn bucket(r: f64, g: f64, b: f64) -> usize {
    (((r as usize) >> 3) << 10) | (((g as usize) >> 3) << 5) | ((b as usize) >> 3)
}

pub fn build_palette<const K: usize>(anchors: &[[Col; K]], shape: &[(usize, usize)]) -> Vec<Col> {
    let mut pal = Vec::new();
    for (a, &(len, n)) in anchors.iter().zip(shape) {
        for i in 0..n {
            let t = (i as f64 / (n.saturating_sub(1).max(1)) as f64) * (len - 1) as f64;
            if len == 1 {
                pal.push(a[0]);
            } else {
                let k = (len - 2).min(t.floor() as usize);
                pal.push(mix(a[k], a[k + 1], t - k as f64));
            }
        }
    }
    pal
}
