use super::*;
use design_core::BooleanOp;
use skia_safe::{Matrix, PathOp, Point, RRect};
mod contrast;
mod coverage;
pub use contrast::{ContrastPair, TextContrast};
pub use coverage::TextCoverage;

pub(super) fn local(n: &Node) -> Matrix {
    let mut m = Matrix::translate((n.x, n.y));
    if n.appearance.rotation != 0. {
        m.pre_rotate(
            n.appearance.rotation,
            Some(Point::new(n.width * 0.5, n.height * 0.5)),
        );
    }
    if let Some([a, b, c, d, x, y]) = n.appearance.affine {
        m.pre_concat(&Matrix::new_all(a, c, x, b, d, y, 0., 0., 1.));
    }
    m
}

// SkPath is Send but not Sync. Draw from the unique owner before publishing the scene;
// only CPU hit tests need the lock afterwards.
pub(super) struct SharedPath(Box<std::sync::Mutex<Path>>);
impl SharedPath {
    fn new(p: Path) -> Self {
        Self(Box::new(std::sync::Mutex::new(p)))
    }
    pub fn drawing(&mut self) -> &Path {
        self.0.get_mut().expect("unpublished path")
    }
    fn contains(&self, point: Point) -> bool {
        self.0.lock().expect("path hit test").contains(point)
    }
}

pub(super) struct Hit {
    pub id: String,
    pub name: String,
    pub text: Option<Box<typography::ShapedText>>,
    pub parent: Option<Arc<Hit>>,
    pub bounds: Rect,
    pub effect_bounds: Option<Rect>,
    pub filtered: bool,
    pub opaque: bool,
    solid: Option<Color>,
    plain: bool,
    inverse: Matrix,
    pub shape: RRect,
    pub mask: Option<SharedPath>,
    pub path: Option<SharedPath>,
    outline: Option<SharedPath>,
}

impl Hit {
    pub fn new(n: &Node, parent: Option<Arc<Hit>>, world: &Matrix, bounds: Rect) -> Result<Self> {
        let mask = n.appearance.mask.as_deref().map(parse_path).transpose()?;
        let path = vector(n)?;
        let outline = match (&path, &n.appearance.stroke) {
            (Some(p), Some(stroke)) => {
                let mut pen = Paint::default();
                pen.set_style(skia_safe::paint::Style::Stroke)
                    .set_stroke_width(stroke.width);
                let mut builder = skia_safe::PathBuilder::new();
                skia_safe::path_utils::fill_path_with_paint(p, &pen, &mut builder, None, None);
                Some(builder.detach())
            }
            _ => None,
        };
        let rect = Rect::from_wh(n.width, n.height);
        let shape = match n.content {
            Content::Ellipse => RRect::new_oval(rect),
            Content::Path { .. } | Content::Text { .. } => RRect::new_rect(rect),
            _ => RRect::new_rect_xy(rect, n.radius, n.radius),
        };
        Ok(Self {
            id: n.id.clone(),
            name: n.name.clone(),
            text: None,
            opaque: false,
            solid: None,
            plain: n.appearance.mask.is_none()
                && n.appearance.opacity.unwrap_or(1.) == 1.
                && n.appearance.blur == 0.
                && n.appearance.blend == design_core::Blend::Normal
                && parent.as_ref().is_none_or(|p| p.plain),
            filtered: n.appearance.blur > 0.
                || n.appearance.shadow.is_some()
                || parent.as_ref().is_some_and(|p| p.filtered),
            parent,
            bounds,
            effect_bounds: None,
            inverse: world.invert().context("non-invertible world transform")?,
            mask: mask.map(SharedPath::new),
            path: path.map(SharedPath::new),
            outline: outline.map(SharedPath::new),
            shape,
        })
    }

    // Only infer clipping for axis-aligned rectangular bounds in the ancestor's
    // local space. A rotated bounding box alone is not evidence of lost ink.
    pub fn clipping_parent(&self, mut ink: Rect) -> Option<&str> {
        if !ink.intersect(self.shape.rect()) {
            return None;
        }
        let world = self.inverse.invert()?;
        let mut current = self.parent.as_deref();
        while let Some(parent) = current {
            let transform = Matrix::concat(&parent.inverse, &world);
            let (bounds, rectangular) = transform.map_rect(ink);
            if rectangular && !parent.shape.rect().with_outset((0.5, 0.5)).contains(bounds) {
                return Some(&parent.id);
            }
            current = parent.parent.as_deref();
        }
        None
    }

    fn contains(&self, world: Point) -> bool {
        if !self.bounds.contains(world) {
            return false;
        }
        let p = self.inverse.map_point(world);
        self.shape.contains_point(p)
            && self.mask.as_ref().is_none_or(|m| m.contains(p))
            && self.path.as_ref().is_none_or(|path| {
                path.contains(p)
                    || self
                        .outline
                        .as_ref()
                        .is_some_and(|stroke| stroke.contains(p))
            })
    }
}

fn vector(n: &Node) -> Result<Option<Path>> {
    let Content::Path { d, combine } = &n.content else {
        return Ok(None);
    };
    let mut result = parse_path(d)?;
    for operand in combine {
        let op = match operand.op {
            BooleanOp::Union => PathOp::Union,
            BooleanOp::Subtract => PathOp::Difference,
            BooleanOp::Intersect => PathOp::Intersect,
            BooleanOp::Xor => PathOp::XOR,
        };
        result = result
            .op(&parse_path(&operand.d)?, op)
            .context("path operation failed")?;
        ensure!(
            result.is_finite() && result.count_points() <= 65536,
            "invalid combined path"
        );
    }
    Ok(Some(result))
}

impl Scene {
    /// Authored layers in front-to-back order. Clipped world bounds are candidates,
    /// not proof of visible pixels through a mask or an overlapping layer.
    pub fn intersecting(&self, [x, y, w, h]: [f32; 4]) -> impl Iterator<Item = (&str, [f32; 4])> {
        let area = Rect::from_xywh(x, y, w, h);
        self.spatial
            .candidates(area)
            .into_iter()
            .rev()
            .filter_map(move |i| {
                let hit = &self.hits[i];
                let b = hit.bounds;
                let mut overlap = b;
                overlap
                    .intersect(area)
                    .then(|| (hit.id.as_str(), [b.left, b.top, b.width(), b.height()]))
            })
    }

    pub fn hit(&self, point: (f32, f32)) -> Option<&str> {
        let p = Point::from(point);
        self.spatial
            .candidates(Rect::new(p.x, p.y, p.x, p.y))
            .into_iter()
            .rev()
            .map(|i| &self.hits[i])
            .find(|h| {
                let mut current = Some(*h);
                while let Some(item) = current {
                    if !item.contains(p) {
                        return false;
                    }
                    current = item.parent.as_ref();
                }
                true
            })
            .map(|h| h.id.as_str())
    }

    pub fn name(&self, id: &str) -> Option<&str> {
        self.object(id).map(|h| h.name.as_str())
    }

    /// Direct editing of a one-label instance creates an override, not an edit of its master.
    pub fn editable_text(&self, id: &str) -> Option<(&str, &str)> {
        let hit = self.object(id)?;
        if let Some(text) = hit.text.as_deref() {
            return Some((&hit.id, &text.value));
        }
        let prefix = format!("{id}/");
        let mut matches = self
            .by_id
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .filter_map(|(key, &i)| {
                let target = key.strip_prefix(&prefix)?;
                let text = self.hits[i].text.as_deref()?;
                (!target.contains('/')).then_some((target, text.value.as_str()))
            });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    pub fn text(&self, id: &str) -> Option<&str> {
        self.editable_text(id).map(|(_, text)| text)
    }

    pub fn parent_delta(&self, id: &str, delta: (f32, f32)) -> Result<(f32, f32)> {
        let hit = self.object(id).context("object not visible")?;
        let Some(parent) = &hit.parent else {
            return Ok(delta);
        };
        let v = parent.inverse.map_vector(delta);
        Ok((v.x, v.y))
    }
}

impl Scene {
    /// Snap to sibling edges/centers and the containing frame; tolerance is in world units.
    pub fn snap(&self, id: &str, delta: (f32, f32), tolerance: f32) -> (f32, f32) {
        let Some(active) = self.object(id) else {
            return delta;
        };
        let mut dx = None;
        let mut dy = None;
        let bounds = active.bounds;
        let x = [
            bounds.left + delta.0,
            bounds.center_x() + delta.0,
            bounds.right + delta.0,
        ];
        let y = [
            bounds.top + delta.1,
            bounds.center_y() + delta.1,
            bounds.bottom + delta.1,
        ];
        let parent = active.parent.as_ref().map(Arc::as_ptr);
        for target in &self.hits {
            let sibling = target.parent.as_ref().map(Arc::as_ptr) == parent;
            if (!sibling && Some(Arc::as_ptr(target)) != parent) || target.id == id {
                continue;
            }
            let b = target.bounds;
            nearest(x, [b.left, b.center_x(), b.right], &mut dx, tolerance);
            nearest(y, [b.top, b.center_y(), b.bottom], &mut dy, tolerance);
        }
        (
            delta.0 + dx.unwrap_or_default(),
            delta.1 + dy.unwrap_or_default(),
        )
    }
}

fn nearest(from: [f32; 3], to: [f32; 3], best: &mut Option<f32>, threshold: f32) {
    for x in from {
        for y in to {
            let delta = y - x;
            if delta.abs() < best.map_or(threshold, f32::abs) {
                *best = Some(delta);
            }
        }
    }
}
