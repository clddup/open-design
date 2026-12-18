//! A spatial index over immutable world bounds. Leaf offsets always refer to paint order.
use super::{Arc, Hit, Rect};
use std::ops::Range;

pub(super) struct Index {
    order: Vec<usize>,
    root: Bucket,
}

struct Bucket {
    bounds: Rect,
    range: Range<usize>,
    split: Option<Box<[Bucket; 2]>>,
}

impl Bucket {
    fn build(rect: &impl Fn(usize) -> Rect, order: &mut [usize], offset: usize) -> Self {
        let mut bounds = Rect::default();
        for &i in order.iter() {
            bounds.join(rect(i));
        }
        let range = offset..offset + order.len();
        let split = if order.len() <= 16 {
            None
        } else {
            let center = |i: usize| {
                let b = rect(i);
                if bounds.width() > bounds.height() {
                    b.center_x()
                } else {
                    b.center_y()
                }
            };
            let mid = order.len() / 2;
            order.select_nth_unstable_by(mid, |&a, &b| center(a).total_cmp(&center(b)));
            let (a, b) = order.split_at_mut(mid);
            Some(Box::new([
                Self::build(rect, a, offset),
                Self::build(rect, b, offset + mid),
            ]))
        };
        Self {
            bounds,
            range,
            split,
        }
    }

    fn collect(&self, order: &[usize], region: Rect, out: &mut Vec<usize>) {
        let b = self.bounds;
        if b.right < region.left
            || b.left > region.right
            || b.bottom < region.top
            || b.top > region.bottom
        {
            return;
        }
        if let Some(children) = &self.split {
            for child in children.iter() {
                child.collect(order, region, out);
            }
        } else {
            out.extend_from_slice(&order[self.range.clone()]);
        }
    }
}

impl Index {
    pub fn matching(hits: &[Arc<Hit>], include: impl Fn(&Hit) -> bool) -> Self {
        Self::with_bounds(hits, include, |hit| hit.bounds)
    }

    pub fn with_bounds(
        hits: &[Arc<Hit>],
        include: impl Fn(&Hit) -> bool,
        rect: impl Fn(&Hit) -> Rect,
    ) -> Self {
        let mut order: Vec<_> = (0..hits.len()).filter(|&i| include(&hits[i])).collect();
        let root = Bucket::build(&|i| rect(&hits[i]), &mut order, 0);
        Self { order, root }
    }

    // Candidates may overlap in any spatial order. Restore stacking before exact path tests.
    pub fn candidates(&self, region: Rect) -> Vec<usize> {
        let mut out = Vec::new();
        self.root.collect(&self.order, region, &mut out);
        out.sort_unstable();
        out
    }
}
