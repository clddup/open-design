use super::*;

/// Nominal solid sRGB fills, not a pixel-level accessibility verdict.
pub struct ContrastPair {
    pub background_id: String,
    pub foreground: String,
    pub background: String,
    pub ratio: f64,
}

impl ContrastPair {
    pub fn low(&self) -> bool {
        self.ratio < 3.
    }
}

#[derive(Default)]
pub struct TextContrast {
    pub total: usize,
    pub limited: bool,
    pub pairs: BTreeMap<String, ContrastPair>,
    pub low_ids: Vec<String>,
}

impl Scene {
    pub fn text_contrast(&self) -> &TextContrast {
        self.contrast.get_or_init(|| self.check_contrast(256_000))
    }

    fn check_contrast(&self, mut budget: usize) -> TextContrast {
        let mut report = TextContrast::default();
        for layer in &self.layers {
            let hits = &layer.hits;
            let mut index = None;
            for (i, hit) in hits.iter().enumerate() {
                let Some(text) = &hit.text else { continue };
                report.total += 1;
                if report.limited
                    || text.metrics.overflow
                    || hit.solid.is_none_or(|c| c == Color::TRANSPARENT)
                {
                    continue;
                }
                let Some(ink) = hit.world_ink() else { continue };
                let candidates = index
                    .get_or_insert_with(|| {
                        spatial::Index::with_bounds(
                            hits,
                            |h| h.solid != Some(Color::TRANSPARENT),
                            Hit::paint_bounds,
                        )
                    })
                    .candidates(ink);
                if candidates.len() > budget {
                    report.limited = true;
                    continue;
                }
                budget -= candidates.len();
                if let Some(pair) = contrast_pair(hits, i, ink, candidates) {
                    if pair.low() {
                        report.low_ids.push(hit.id.clone());
                    }
                    report.pairs.insert(hit.id.clone(), pair);
                }
            }
        }
        report
    }
}

impl Hit {
    fn paint_bounds(&self) -> Rect {
        self.effect_bounds.unwrap_or(self.bounds)
    }

    // None means unknown, not transparent. Never look through complex paint to a
    // simpler surface underneath it.
    pub(crate) fn record_fill(&mut self, node: &Node, paint: &Paint) {
        if !self.plain || self.filtered || node.appearance.stroke.is_some() {
            return;
        }
        self.solid = match &node.content {
            Content::Group => Some(Color::TRANSPARENT),
            Content::Image { .. } | Content::Path { .. } => None,
            Content::Text { typography, .. }
                if typography.spans.iter().any(|s| s.style.color.is_some()) =>
            {
                None
            }
            _ if paint.shader().is_some() => None,
            _ if paint.alpha_f() == 1. => Some(paint.color()),
            _ if paint.alpha_f() == 0. => Some(Color::TRANSPARENT),
            _ => None,
        };
    }
}

fn contrast_pair(
    hits: &[Arc<Hit>],
    i: usize,
    ink: Rect,
    candidates: Vec<usize>,
) -> Option<ContrastPair> {
    let fg = hits[i].solid?;
    // The frontmost other intersecting layer must be behind the label and
    // contain all of its ink. A partial overlap is deliberately inconclusive.
    let j = candidates.into_iter().rev().find(|&j| {
        let mut bounds = hits[j].paint_bounds();
        j != i && bounds.intersect(ink)
    })?;
    let surface = &hits[j];
    if j > i || !surface.opaque || !surface.covers(ink) {
        return None;
    }
    let bg = surface.solid?;
    let (a, b) = (luminance(fg), luminance(bg));
    let hex = |c: Color| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    Some(ContrastPair {
        background_id: surface.id.clone(),
        foreground: hex(fg),
        background: hex(bg),
        ratio: (a.max(b) + 0.05) / (a.min(b) + 0.05),
    })
}

fn luminance(color: Color) -> f64 {
    let linear = |channel: u8| {
        let c = f64::from(channel) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}
