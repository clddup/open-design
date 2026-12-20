mod geometry;
mod icons;
pub use icons::icon_path;
mod layers;
pub use layers::{LOGO_SIZES, MotionCache};
use std::sync::Arc;
mod spatial;
use geometry::Hit;
pub use geometry::{ContrastPair, Snap, TextContrast, TextCoverage};
mod paint;
mod typography;
use anyhow::{Context, Result, ensure};
use design_core::{Content, Document, Node};
pub use paint::{ImageMetrics, normalize, normalize_with_size};
use skia_safe::textlayout::FontCollection;
use skia_safe::{
    Canvas, Color, Contains, EncodedImageFormat, FontMgr, Paint, Path, Picture, PictureRecorder,
    Rect, surfaces, svg,
};
use std::collections::BTreeMap;
pub use typography::{TextMeasurer, TextMetrics};

#[cfg(windows)]
mod d3d;
#[cfg(target_os = "macos")]
mod metal;
#[cfg(windows)]
pub use d3d::Display;
#[cfg(target_os = "macos")]
pub use metal::Display;

#[derive(PartialEq, Copy, Clone, Debug)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.,
            x: 0.,
            y: 0.,
        }
    }
}

impl View {
    pub fn world(&self, (x, y): (f32, f32)) -> (f32, f32) {
        ((x - self.x) / self.zoom, (y - self.y) / self.zoom)
    }
    pub fn zoom_at(&mut self, center: (f32, f32), factor: f32) {
        let (x, y) = self.world(center);
        self.zoom = (self.zoom * factor).clamp(0.001, 32.);
        self.x = center.0 - x * self.zoom;
        self.y = center.1 - y * self.zoom;
    }
}

#[derive(Default)]
pub struct Overlay<'a> {
    pub selected: &'a [String],
    pub marquee: Option<[(f32, f32); 2]>,
    pub delta: (f32, f32),
    pub snap: Option<&'a Snap>,
}

pub struct Scene {
    layers: Vec<Arc<layers::Layer>>,
    bounds: Rect,
    hits: Vec<Arc<Hit>>,
    spatial: spatial::Index,
    by_id: BTreeMap<String, usize>,
    overflow: Vec<String>,
    coverage: std::sync::OnceLock<TextCoverage>,
    contrast: std::sync::OnceLock<TextContrast>,
}

type Children<'a> = BTreeMap<Option<&'a str>, Vec<&'a Node>>;

fn empty_grid(c: &Canvas, view: View, dark: bool) {
    use skia_safe::paint::Cap;
    let Some(bounds) = c.local_clip_bounds() else {
        return;
    };
    let mut paint = Paint::default();
    paint
        .set_color(if dark {
            Color::from_rgb(61, 63, 67)
        } else {
            Color::from_rgb(210, 213, 218)
        })
        .set_anti_alias(true)
        .set_stroke_cap(Cap::Round)
        .set_stroke_width(1.6);
    // Fade between adjacent world-aligned scales instead of popping a new grid at 100%.
    let phase = view.zoom.log2().rem_euclid(1.);
    let pitch = 20. * phase.exp2();
    for (spacing, opacity) in [(pitch, 1. - phase), (pitch * 0.5, phase)] {
        if opacity > 0. {
            paint.set_alpha_f(opacity);
            grid_dots(c, bounds, view, spacing, &paint);
        }
    }
}

fn grid_dots(c: &Canvas, bounds: Rect, view: View, pitch: f32, paint: &Paint) {
    use skia_safe::{Point, canvas::PointMode};
    let mut row = Vec::new();
    let mut x = view.x.rem_euclid(pitch);
    while x < bounds.right() {
        row.push(Point::new(x, 0.));
        x += pitch;
    }
    c.save();
    c.translate((0., view.y.rem_euclid(pitch)));
    for _ in 0..(bounds.bottom() / pitch).ceil() as u32 {
        c.draw_points(PointMode::Points, &row, paint);
        c.translate((0., pitch));
    }
    c.restore();
}

impl Scene {
    pub fn new(doc: &Document) -> Result<Self> {
        Self::with_assets(doc, |_| anyhow::bail!("missing asset resolver"))
    }

    pub fn with_assets(doc: &Document, load: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Self> {
        Self::for_board(doc, None, load)
    }

    pub fn text_overflow(&self) -> &[String] {
        &self.overflow
    }
    pub fn inside(&self, [(x, y), (u, v)]: [(f32, f32); 2]) -> impl Iterator<Item = &String> {
        let area = Rect::new(x.min(u), y.min(v), x.max(u), y.max(v));
        self.spatial
            .candidates(area)
            .into_iter()
            .map(|i| &self.hits[i])
            .filter(move |hit| area.contains(hit.bounds))
            .map(|h| &h.id)
    }
    fn object(&self, id: &str) -> Option<&Hit> {
        self.by_id.get(id).map(|&i| self.hits[i].as_ref())
    }
    pub fn has(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }
    pub fn empty(&self) -> bool {
        self.hits.is_empty()
    }
    pub fn fit(&self, width: f32, height: f32) -> View {
        let zoom = ((width - 64.) / self.bounds.width())
            .min((height - 64.) / self.bounds.height())
            .clamp(0.001, 1.);
        View {
            zoom,
            x: width * 0.5 - self.bounds.center_x() * zoom,
            y: height * 0.5 - self.bounds.center_y() * zoom,
        }
    }

    pub fn paint(
        &self,
        c: &Canvas,
        view: View,
        overlay: Overlay<'_>,
        dark: bool,
        moving: Option<&mut MotionCache>,
    ) {
        c.clear(if dark {
            Color::from_rgb(30, 31, 34)
        } else {
            Color::from_rgb(241, 242, 244)
        });
        if self.empty() {
            empty_grid(c, view, dark);
        }
        c.save();
        c.translate((view.x, view.y));
        c.scale((view.zoom, view.zoom));
        if let Some(cache) = moving {
            cache.draw(self, c);
        } else {
            self.draw_layers(c);
        }
        let mut p = Paint::default();
        p.set_color(Color::from_rgb(36, 120, 255))
            .set_style(skia_safe::paint::Style::Stroke)
            .set_stroke_width(1.5 / view.zoom);
        if let Some([(x, y), (u, v)]) = overlay.marquee {
            let region = Rect::new(x.min(u), y.min(v), x.max(u), y.max(v));
            let mut tint = Paint::default();
            tint.set_color(Color::from_argb(26, 36, 120, 255));
            c.draw_rect(region, &tint);
            c.draw_rect(region, &p);
        }
        if !overlay.selected.is_empty() {
            for h in overlay.selected.iter().filter_map(|id| self.object(id)) {
                let mut outline = h.bounds;
                outline.offset(overlay.delta);
                c.draw_rect(outline, &p);
            }
            if let Some(snap) = overlay.snap {
                snap.draw(self, c, &overlay, view.zoom);
            }
        }
        c.restore();
    }

    pub fn canvas_bounds(&self) -> [f32; 4] {
        let b = self.bounds;
        [b.left, b.top, b.width(), b.height()]
    }

    pub fn png(&self, max_edge: u32) -> Result<Vec<u8>> {
        Self::raster(self.bounds, max_edge, |c| self.draw_layers(c))
    }

    pub fn invalid_region_field(area: [f32; 4]) -> Option<usize> {
        area.into_iter().enumerate().position(|(i, v)| {
            let min = if i < 2 { -1e8 } else { 0.01 };
            !(min..=1e8).contains(&v)
        })
    }

    pub fn validate_region(area: [f32; 4]) -> Result<()> {
        ensure!(
            Self::invalid_region_field(area).is_none(),
            "invalid preview region"
        );
        Ok(())
    }

    pub fn crop(&self, [x, y, w, h]: [f32; 4], max_edge: u32) -> Result<Vec<u8>> {
        Self::validate_region([x, y, w, h])?;
        Self::raster(Rect::from_xywh(x, y, w, h), max_edge, |c| {
            self.draw_layers(c)
        })
    }

    pub fn focus(&self, ids: &[String]) -> Option<[f32; 4]> {
        if ids.is_empty() {
            return None;
        }
        let mut bounds = Rect::default();
        for hit in ids.iter().filter_map(|id| self.object(id)) {
            bounds.join(hit.bounds);
        }
        (!bounds.is_empty()).then_some([bounds.left, bounds.top, bounds.width(), bounds.height()])
    }

    fn raster(region: Rect, max_edge: u32, draw: impl FnOnce(&Canvas)) -> Result<Vec<u8>> {
        ensure!(!region.is_empty(), "empty preview region");
        ensure!((1..=8192).contains(&max_edge), "invalid export size");
        let s = (max_edge as f32 / region.width().max(region.height())).min(1.);
        let size = (
            (region.width() * s).ceil() as i32,
            (region.height() * s).ceil() as i32,
        );
        ensure!(
            i64::from(size.0) * i64::from(size.1) <= 32_000_000,
            "export too large"
        );
        let mut surface = surfaces::raster_n32_premul(size).context("PNG surface")?;
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        canvas.scale((s, s));
        canvas.translate((-region.left, -region.top));
        draw(canvas);
        canvas
            .peek_pixels()
            .context("pixels")?
            .encode(EncodedImageFormat::PNG, None)
            .context("PNG encoding")
    }

    pub fn svg(&self) -> Vec<u8> {
        Self::vector(self.bounds, |c| self.export(c))
    }

    fn vector(bounds: Rect, draw: impl FnOnce(&Canvas)) -> Vec<u8> {
        let canvas = svg::Canvas::new(
            Rect::from_wh(bounds.width(), bounds.height()),
            svg::canvas::Flags::CONVERT_TEXT_TO_PATHS,
        );
        draw(&canvas);
        canvas.end().as_bytes().to_vec()
    }

    fn export(&self, c: &Canvas) {
        c.translate((-self.bounds.left, -self.bounds.top));
        self.draw_layers(c);
    }
}

struct Painter<'a, 'b> {
    canvas: &'a Canvas,
    images: &'a BTreeMap<String, skia_safe::Image>,
    fonts: FontCollection,
    children: Children<'b>,
    hits: &'a mut Vec<Arc<Hit>>,
    overflow: &'a mut Vec<String>,
}

impl<'b> Painter<'_, 'b> {
    fn branch(
        &mut self,
        parent: Option<&'b str>,
        clip: Rect,
        ancestor: Option<&Arc<Hit>>,
        matrix: skia_safe::Matrix,
    ) -> Result<()> {
        for n in self.children.remove(&parent).unwrap_or_default() {
            let local = geometry::local(n);
            let world = skia_safe::Matrix::concat(&matrix, &local);
            let mut bounds = world.map_rect(Rect::from_wh(n.width, n.height)).0;
            ensure!(
                bounds.is_finite() && bounds.width() <= 1e8 && bounds.height() <= 1e8,
                "invalid transformed bounds"
            );
            let visible = bounds.intersect(clip);
            let mut hit = Hit::new(n, ancestor.cloned(), &world, bounds)?;
            if !visible {
                // Validate even clipped descendants before publishing a durable revision.
                self.branch(Some(&n.id), Rect::default(), None, world)?;
                continue;
            }
            let count = self.canvas.save();
            self.canvas.concat(&local);
            if let Some(mask) = &mut hit.mask {
                self.canvas.clip_path(mask.drawing(), None, true);
            }
            if let Some(filter) = paint::layer(self.canvas, &n.appearance)? {
                hit.effect_bounds = Some(if filter.can_compute_fast_bounds() {
                    let local = filter.compute_fast_bounds(hit.shape.rect());
                    let mut area = world.map_rect(local).0;
                    area.join(bounds);
                    area
                } else {
                    clip
                });
            }
            self.draw(n, &mut hit)?;
            let hit = Arc::new(hit);
            self.hits.push(hit.clone());
            self.branch(Some(&n.id), bounds, Some(&hit), world)?;
            self.canvas.restore_to_count(count);
        }
        Ok(())
    }

    fn draw(&mut self, n: &Node, hit: &mut Hit) -> Result<()> {
        let c = self.canvas;
        let rect = Rect::from_wh(n.width, n.height);
        let p = paint::fill(n)?;
        hit.record_fill(n, &p);
        c.clip_rect(rect, None, false);
        match &n.content {
            Content::Image { asset, fit, crop } => {
                c.clip_rrect(hit.shape, None, true);
                let metrics = paint::image_rect(c, &self.images[asset], rect, *fit, *crop);
                hit.image = Some(Box::new(metrics));
            }
            Content::Text { .. } => hit.text = Some(self.text(n, &p, hit)?),
            Content::Group => {}
            _ => match &mut hit.path {
                Some(path) => {
                    c.draw_path(path.drawing(), &p);
                }
                None => {
                    hit.opaque = p.alpha_f() == 1. && p.shader().is_none_or(|s| s.is_opaque());
                    c.draw_rrect(hit.shape, &p);
                }
            },
        }
        if n.radius > 0. && hit.path.is_none() {
            c.clip_rrect(hit.shape, None, true);
        }
        if let Some(stroke) = &n.appearance.stroke {
            let mut outline = Paint::default();
            outline
                .set_anti_alias(true)
                .set_color(paint::color(&stroke.color)?)
                .set_style(skia_safe::paint::Style::Stroke)
                .set_stroke_width(stroke.width);
            if let Some(path) = &mut hit.path {
                c.draw_path(path.drawing(), &outline);
            } else {
                if matches!(n.content, Content::Ellipse) && n.radius == 0. {
                    c.clip_rrect(hit.shape, None, true);
                }
                outline.set_stroke_width(stroke.width * 2.);
                c.draw_rrect(hit.shape, &outline);
            }
        }
        Ok(())
    }
}

pub fn scale_path(data: &str, factor: f32) -> Result<String> {
    let p = parse_path(data)?.make_transform(&skia_safe::Matrix::scale((factor, factor)));
    ensure!(p.is_finite(), "path overflow");
    Ok(p.to_svg())
}

pub fn parse_path(d: &str) -> Result<Path> {
    Path::from_svg(d)
        .filter(|p| p.is_finite() && !p.is_empty())
        .context("invalid SVG path")
}

#[cfg(test)]
mod tests;

fn scene_bounds(children: &Children<'_>) -> Rect {
    let mut bounds = Rect::default();
    for n in children.get(&None).into_iter().flatten() {
        bounds.join(
            geometry::local(n)
                .map_rect(Rect::from_wh(n.width, n.height))
                .0,
        );
    }
    if bounds.is_empty() {
        bounds = Rect::from_wh(1., 1.);
    }
    bounds
}
