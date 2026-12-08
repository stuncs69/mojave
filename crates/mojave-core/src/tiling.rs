use serde::{Deserialize, Serialize};

use crate::config::Direction;

pub type WindowId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn inset(&self, d: f64) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }

    fn centre(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    fn split(&self, vertical: bool, ratio: f32, gap: f64) -> (Rect, Rect) {
        let r = f64::from(ratio);
        if vertical {
            let avail = (self.w - gap).max(0.0);
            let a = (avail * r).round();
            (Rect::new(self.x, self.y, a, self.h), Rect::new(self.x + a + gap, self.y, avail - a, self.h))
        } else {
            let avail = (self.h - gap).max(0.0);
            let a = (avail * r).round();
            (Rect::new(self.x, self.y, self.w, a), Rect::new(self.x, self.y + a + gap, self.w, avail - a))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Node {
    Leaf(WindowId),
    Split { vertical: bool, ratio: f32, a: Box<Node>, b: Box<Node> },
}

impl Node {
    fn contains(&self, id: WindowId) -> bool {
        match self {
            Node::Leaf(w) => *w == id,
            Node::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    fn first_leaf(&self) -> WindowId {
        match self {
            Node::Leaf(w) => *w,
            Node::Split { a, .. } => a.first_leaf(),
        }
    }

    fn collect(&self, out: &mut Vec<WindowId>) {
        match self {
            Node::Leaf(w) => out.push(*w),
            Node::Split { a, b, .. } => {
                a.collect(out);
                b.collect(out);
            }
        }
    }

    fn layout(&self, area: Rect, gap: f64, out: &mut Vec<(WindowId, Rect)>) {
        match self {
            Node::Leaf(w) => out.push((*w, area)),
            Node::Split { vertical, ratio, a, b } => {
                let (ra, rb) = area.split(*vertical, *ratio, gap);
                a.layout(ra, gap, out);
                b.layout(rb, gap, out);
            }
        }
    }

    fn insert_at(&mut self, target: WindowId, new: WindowId, area: Rect, ratio: f32, gap: f64) -> bool {
        match self {
            Node::Leaf(w) if *w == target => {
                let vertical = area.w >= area.h;
                *self = Node::Split { vertical, ratio, a: Box::new(Node::Leaf(target)), b: Box::new(Node::Leaf(new)) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { vertical, ratio: r, a, b } => {
                let (ra, rb) = area.split(*vertical, *r, gap);
                a.insert_at(target, new, ra, ratio, gap) || b.insert_at(target, new, rb, ratio, gap)
            }
        }
    }

    fn remove(self, id: WindowId) -> Option<Node> {
        match self {
            Node::Leaf(w) if w == id => None,
            leaf @ Node::Leaf(_) => Some(leaf),
            Node::Split { vertical, ratio, a, b } => match (a.remove(id), b.remove(id)) {
                (Some(a), Some(b)) => Some(Node::Split { vertical, ratio, a: Box::new(a), b: Box::new(b) }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }

    fn swap_ids(&mut self, x: WindowId, y: WindowId) {
        match self {
            Node::Leaf(w) if *w == x => *w = y,
            Node::Leaf(w) if *w == y => *w = x,
            Node::Leaf(_) => {}
            Node::Split { a, b, .. } => {
                a.swap_ids(x, y);
                b.swap_ids(x, y);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Workspace {
    root: Option<Node>,
    focused: Option<WindowId>,
    pub monocle: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutParams {
    pub area: Rect,
    pub gap: f64,
    pub ratio: f32,
    pub gapless_monocle: bool,
}

impl Workspace {
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn focused(&self) -> Option<WindowId> {
        self.focused
    }

    pub fn windows(&self) -> Vec<WindowId> {
        let mut v = Vec::new();
        if let Some(r) = &self.root {
            r.collect(&mut v);
        }
        v
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.root.as_ref().is_some_and(|r| r.contains(id))
    }

    pub fn insert(&mut self, id: WindowId, p: &LayoutParams) {
        let area = p.area.inset(p.gap);
        match (&mut self.root, self.focused) {
            (None, _) => self.root = Some(Node::Leaf(id)),
            (Some(root), focus) => {
                let target = focus.filter(|f| root.contains(*f)).unwrap_or_else(|| root.first_leaf());
                let ok = root.insert_at(target, id, area, p.ratio, p.gap);
                debug_assert!(ok);
            }
        }
        self.focused = Some(id);
    }

    pub fn remove(&mut self, id: WindowId) -> bool {
        let Some(root) = self.root.take() else { return false };
        let had = root.contains(id);
        self.root = root.remove(id);
        if self.focused == Some(id) {
            self.focused = self.root.as_ref().map(Node::first_leaf);
        }
        had
    }

    pub fn focus(&mut self, id: WindowId) -> bool {
        if self.contains(id) {
            self.focused = Some(id);
            true
        } else {
            false
        }
    }

    fn content_area(&self, p: &LayoutParams) -> Rect {
        let single = matches!(self.root, Some(Node::Leaf(_)));
        if p.gapless_monocle && (single || self.monocle) { p.area } else { p.area.inset(p.gap) }
    }

    pub fn layout(&self, p: &LayoutParams) -> Vec<(WindowId, Rect)> {
        let Some(root) = &self.root else { return Vec::new() };
        let area = self.content_area(p);
        if self.monocle {
            return self.focused.map(|f| vec![(f, area)]).unwrap_or_default();
        }
        let mut out = Vec::new();
        root.layout(area, p.gap, &mut out);
        out
    }

    pub fn neighbour(&self, dir: Direction, p: &LayoutParams) -> Option<WindowId> {
        let focused = self.focused?;
        let mut rects = Vec::new();
        self.root.as_ref()?.layout(self.content_area(p), p.gap, &mut rects);
        let from = rects.iter().find(|(id, _)| *id == focused)?.1;
        let (fx, fy) = from.centre();
        rects
            .iter()
            .filter(|(id, _)| *id != focused)
            .filter(|(_, r)| match dir {
                Direction::West => r.x + r.w <= from.x + 0.5,
                Direction::East => r.x >= from.x + from.w - 0.5,
                Direction::North => r.y + r.h <= from.y + 0.5,
                Direction::South => r.y >= from.y + from.h - 0.5,
            })
            .min_by(|(_, a), (_, b)| {
                let score = |r: &Rect| {
                    let (cx, cy) = r.centre();
                    let (along, across) = match dir {
                        Direction::West | Direction::East => ((cx - fx).abs(), (cy - fy).abs()),
                        Direction::North | Direction::South => ((cy - fy).abs(), (cx - fx).abs()),
                    };
                    along + 2.0 * across
                };
                score(a).total_cmp(&score(b))
            })
            .map(|(id, _)| *id)
    }

    pub fn focus_dir(&mut self, dir: Direction, p: &LayoutParams) -> Option<WindowId> {
        let n = self.neighbour(dir, p)?;
        self.focused = Some(n);
        Some(n)
    }

    pub fn swap_dir(&mut self, dir: Direction, p: &LayoutParams) -> bool {
        let (Some(f), Some(n)) = (self.focused, self.neighbour(dir, p)) else { return false };
        if let Some(root) = &mut self.root {
            root.swap_ids(f, n);
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Desktop {
    pub workspaces: Vec<Workspace>,
    pub active: usize,
}

impl Desktop {
    pub fn new(count: usize) -> Self {
        Self { workspaces: vec![Workspace::default(); count.max(1)], active: 0 }
    }

    pub fn active(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    pub fn active_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.active]
    }

    pub fn switch(&mut self, index: usize) -> bool {
        if index < self.workspaces.len() && index != self.active {
            self.active = index;
            true
        } else {
            false
        }
    }

    pub fn workspace_of(&self, id: WindowId) -> Option<usize> {
        self.workspaces.iter().position(|w| w.contains(id))
    }

    pub fn move_focused(&mut self, index: usize, p: &LayoutParams) -> Option<WindowId> {
        if index >= self.workspaces.len() || index == self.active {
            return None;
        }
        let id = self.active().focused()?;
        self.active_mut().remove(id);
        self.workspaces[index].insert(id, p);
        Some(id)
    }

    pub fn resize(&mut self, count: usize, p: &LayoutParams) {
        let count = count.max(1);
        while self.workspaces.len() > count {
            let gone = self.workspaces.pop().expect("len > count >= 1");
            let last = self.workspaces.last_mut().expect("count >= 1");
            for id in gone.windows() {
                last.insert(id, p);
            }
        }
        self.workspaces.resize_with(count, Workspace::default);
        self.active = self.active.min(count - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> LayoutParams {
        LayoutParams { area: Rect::new(0.0, 0.0, 1000.0, 600.0), gap: 10.0, ratio: 0.5, gapless_monocle: true }
    }

    #[test]
    fn single_window_fills_area_when_gapless() {
        let mut w = Workspace::default();
        w.insert(1, &params());
        assert_eq!(w.layout(&params()), vec![(1, Rect::new(0.0, 0.0, 1000.0, 600.0))]);
    }

    #[test]
    fn second_window_splits_longer_side_with_gaps() {
        let p = params();
        let mut w = Workspace::default();
        w.insert(1, &p);
        w.insert(2, &p);
        let l = w.layout(&p);

        assert_eq!(l[0], (1, Rect::new(10.0, 10.0, 485.0, 580.0)));
        assert_eq!(l[1], (2, Rect::new(505.0, 10.0, 485.0, 580.0)));
        assert_eq!(w.focused(), Some(2));

        w.insert(3, &p);
        let l = w.layout(&p);
        assert_eq!(l[1].1.w, l[2].1.w);
        assert!(l[2].1.y > l[1].1.y);
    }

    #[test]
    fn remove_collapses_parent() {
        let p = params();
        let mut w = Workspace::default();
        for id in 1..=3 {
            w.insert(id, &p);
        }
        assert!(w.remove(2));
        assert_eq!(w.windows(), vec![1, 3]);
        assert!(w.remove(1) && w.remove(3));
        assert!(w.is_empty());
        assert_eq!(w.focused(), None);
    }

    #[test]
    fn directional_focus_and_swap() {
        let p = params();
        let mut w = Workspace::default();
        for id in 1..=3 {
            w.insert(id, &p);
        }

        assert_eq!(w.neighbour(Direction::North, &p), Some(2));
        assert_eq!(w.neighbour(Direction::West, &p), Some(1));
        assert_eq!(w.neighbour(Direction::East, &p), None);
        assert!(w.swap_dir(Direction::West, &p));
        assert_eq!(w.windows(), vec![3, 2, 1]);
        assert_eq!(w.focused(), Some(3));
    }

    #[test]
    fn move_between_workspaces() {
        let p = params();
        let mut d = Desktop::new(3);
        d.active_mut().insert(7, &p);
        assert_eq!(d.move_focused(2, &p), Some(7));
        assert!(d.active().is_empty());
        assert_eq!(d.workspace_of(7), Some(2));
        d.resize(2, &p);
        assert_eq!(d.workspace_of(7), Some(1));
    }
}
