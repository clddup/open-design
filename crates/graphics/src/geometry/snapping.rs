use super::*;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
struct Guide {
    target: String,
    at: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    pub delta: (f32, f32),
    x: Option<Guide>,
    y: Option<Guide>,
}

fn horizontal(b: Rect) -> [f32; 3] {
    [b.left, b.center_x(), b.right]
}

fn vertical(b: Rect) -> [f32; 3] {
    [b.top, b.center_y(), b.bottom]
}

struct Match<'a> {
    shift: f32,
    at: f32,
    target: &'a str,
}

impl Match<'_> {
    fn guide(self) -> Guide {
        Guide {
            target: self.target.into(),
            at: self.at,
        }
    }
}

fn nearest<'a>(
    bounds: Rect,
    target: &'a Hit,
    axis: fn(Rect) -> [f32; 3],
    raw: f32,
    best: &mut Option<Match<'a>>,
    tolerance: f32,
) {
    let to = axis(target.bounds);
    for a in axis(bounds) {
        for b in to {
            let shift = b - a;
            if (shift - raw).abs() < best.as_ref().map_or(tolerance, |m| (m.shift - raw).abs()) {
                *best = Some(Match {
                    shift,
                    at: b,
                    target: &target.id,
                });
            }
        }
    }
}

impl Scene {
    /// Move siblings as one box. Cross-parent selections retain free movement.
    pub fn snap(&self, ids: &[String], delta: (f32, f32), tolerance: f32) -> Snap {
        let free = Snap {
            delta,
            ..Default::default()
        };
        let Some(first) = ids.first().and_then(|id| self.object(id)) else {
            return free;
        };
        let parent = first.parent.as_ref().map(Arc::as_ptr);
        let mut bounds = first.bounds;
        let mut reflow = first.in_flow;
        let mut others = HashSet::new();
        for id in &ids[1..] {
            let Some(hit) = self.object(id) else {
                return free;
            };
            if hit.parent.as_ref().map(Arc::as_ptr) != parent {
                return free;
            }
            bounds.join(hit.bounds);
            others.insert(id.as_str());
            reflow |= hit.in_flow;
        }
        let (mut x, mut y) = (None, None);
        for target in &self.hits {
            let sibling = target.parent.as_ref().map(Arc::as_ptr) == parent;
            if !sibling && Some(Arc::as_ptr(target)) != parent {
                continue;
            }
            // Detaching a stack item repositions its in-flow siblings in the preview.
            if (sibling && reflow && target.in_flow)
                || target.id == first.id
                || others.contains(target.id.as_str())
            {
                continue;
            }
            nearest(bounds, target, horizontal, delta.0, &mut x, tolerance);
            nearest(bounds, target, vertical, delta.1, &mut y, tolerance);
        }
        Snap {
            delta: (
                x.as_ref().map_or(delta.0, |m| m.shift),
                y.as_ref().map_or(delta.1, |m| m.shift),
            ),
            x: x.map(Match::guide),
            y: y.map(Match::guide),
        }
    }
}

impl Guide {
    // Clipping and layout can change both boxes. Only mark a line the preview still shares.
    fn span(
        &self,
        scene: &Scene,
        active: Rect,
        axis: fn(Rect) -> [f32; 3],
        zoom: f32,
    ) -> Option<Rect> {
        let target = scene.object(&self.target)?.bounds;
        let aligned = |b| axis(b).iter().any(|v| (v - self.at).abs() * zoom < 0.25);
        if !aligned(active) || !aligned(target) {
            return None;
        }
        let mut span = active;
        span.join(target);
        Some(span)
    }
}

impl Snap {
    pub(crate) fn draw(&self, scene: &Scene, c: &Canvas, overlay: &Overlay<'_>, zoom: f32) {
        if self.x.is_none() && self.y.is_none() {
            return;
        }
        let Some([x, y, w, h]) = scene.focus(overlay.selected) else {
            return;
        };
        // The outline leads the asynchronous preview by this exact offset.
        let mut bounds = Rect::from_xywh(x, y, w, h);
        bounds.offset(overlay.delta);
        let mut pen = Paint::default();
        pen.set_color(Color::from_rgb(240, 58, 128))
            .set_anti_alias(true)
            .set_stroke_width(1. / zoom);
        if let Some(g) = &self.x
            && let Some(b) = g.span(scene, bounds, horizontal, zoom)
        {
            c.draw_line((g.at, b.top), (g.at, b.bottom), &pen);
        }
        if let Some(g) = &self.y
            && let Some(b) = g.span(scene, bounds, vertical, zoom)
        {
            c.draw_line((b.left, g.at), (b.right, g.at), &pen);
        }
    }
}
