use super::*;

/// Only proven full covers, not a general visibility or contrast assessment.
#[derive(Default)]
pub struct TextCoverage {
    pub checked: usize,
    pub limited: bool,
    pub covered_by: BTreeMap<String, String>,
}

impl Scene {
    /// Query once per immutable scene, never as part of drawing or hit testing.
    pub fn text_coverage(&self) -> &TextCoverage {
        self.coverage.get_or_init(|| self.check_coverage(256_000))
    }

    fn check_coverage(&self, mut budget: usize) -> TextCoverage {
        let mut report = TextCoverage::default();
        for layer in &self.layers {
            let hits = &layer.hits;
            let mut covers = None;
            for (i, hit) in hits.iter().enumerate() {
                let Some(ink) = hit.world_ink() else { continue };
                let index = covers
                    .get_or_insert_with(|| spatial::Index::matching(hits, |h| h.plain && h.opaque));
                let candidates = index.candidates(ink);
                // A stack of thousands of coincident objects must not cause a quadratic scan.
                if candidates.len() > budget {
                    report.limited = true;
                    return report;
                }
                budget -= candidates.len();
                report.checked += 1;
                if let Some(j) = candidates
                    .into_iter()
                    .rev()
                    .take_while(|&j| j > i)
                    .find(|&j| hits[j].covers(ink))
                {
                    report.covered_by.insert(hit.id.clone(), hits[j].id.clone());
                }
            }
        }
        report
    }
}

impl Hit {
    pub(super) fn world_ink(&self) -> Option<Rect> {
        let [x, y, w, h] = self.text.as_ref()?.metrics.ink_xywh;
        let mut ink = Rect::from_xywh(x, y, w, h);
        if ink.is_empty() || !ink.intersect(self.shape.rect()) {
            return None;
        }
        Some(
            self.inverse
                .invert()?
                .map_rect(ink)
                .0
                .with_outset((0.5, 0.5)),
        )
    }

    pub(super) fn covers(&self, ink: Rect) -> bool {
        if !self.bounds.contains(ink) {
            return false;
        }
        // A world bounding box alone cannot prove coverage at a rounded or rotated edge.
        let mut clip = Some(self);
        while let Some(node) = clip {
            if !node.shape.contains(node.inverse.map_rect(ink).0) {
                return false;
            }
            clip = node.parent.as_deref();
        }
        true
    }
}
