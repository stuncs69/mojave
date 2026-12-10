#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damage {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Damage {
    pub fn full(width: u32, height: u32) -> Damage {
        Damage { x: 0, y: 0, width, height }
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    fn clipped(&self, width: u32, height: u32) -> Damage {
        let x = self.x.min(width);
        let y = self.y.min(height);
        Damage { x, y, width: self.right().min(width) - x, height: self.bottom().min(height) - y }
    }

    fn touches(&self, other: &Damage) -> bool {
        self.x <= other.right() && other.x <= self.right() && self.y <= other.bottom() && other.y <= self.bottom()
    }

    fn union(&self, other: &Damage) -> Damage {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Damage { x, y, width: self.right().max(other.right()) - x, height: self.bottom().max(other.bottom()) - y }
    }

    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

const MAX_RECTS: usize = 8;

pub fn merge_damage(damage: &[Damage], width: u32, height: u32) -> Vec<Damage> {
    let mut rects: Vec<Damage> = damage.iter().map(|d| d.clipped(width, height)).filter(|d| !d.is_empty()).collect();
    let mut i = 0;
    while i < rects.len() {
        match (i + 1..rects.len()).find(|&j| rects[i].touches(&rects[j])) {
            Some(j) => {
                let other = rects.swap_remove(j);
                rects[i] = rects[i].union(&other);
                i = 0;
            }
            None => i += 1,
        }
    }
    if rects.len() > MAX_RECTS {
        let all = rects.iter().skip(1).fold(rects[0], |acc, r| acc.union(r));
        rects = vec![all];
    }
    rects.sort_by_key(|r| (r.y, r.x));
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(x: u32, y: u32, width: u32, height: u32) -> Damage {
        Damage { x, y, width, height }
    }

    #[test]
    fn overlapping_and_touching_rectangles_merge() {
        let merged = merge_damage(&[d(0, 0, 10, 10), d(5, 5, 10, 10), d(15, 0, 5, 5), d(100, 100, 4, 4)], 200, 200);
        assert_eq!(merged, [d(0, 0, 20, 15), d(100, 100, 4, 4)]);
    }

    #[test]
    fn separate_rectangles_stay_separate_and_empty_ones_vanish() {
        let merged = merge_damage(&[d(50, 0, 5, 5), d(0, 0, 5, 5), d(20, 20, 0, 9)], 100, 100);
        assert_eq!(merged, [d(0, 0, 5, 5), d(50, 0, 5, 5)]);
    }

    #[test]
    fn rectangles_are_clipped_to_the_screen() {
        assert_eq!(merge_damage(&[d(90, 90, 50, 50)], 100, 100), [d(90, 90, 10, 10)]);
        assert!(merge_damage(&[d(120, 0, 5, 5)], 100, 100).is_empty());
        assert_eq!(merge_damage(&[d(0, 0, u32::MAX, u32::MAX)], 64, 32), [Damage::full(64, 32)]);
    }

    #[test]
    fn a_swarm_of_rectangles_collapses_to_their_bounding_box() {
        let swarm: Vec<Damage> = (0..20).map(|i| d(i * 10, i * 10, 2, 2)).collect();
        assert_eq!(merge_damage(&swarm, 1000, 1000), [d(0, 0, 192, 192)]);
    }
}
