mod paint;
use anyhow::{Context, Result, ensure};
use design_core::{Content, Document, Node};
pub use paint::normalize;
use skia_safe::textlayout::{FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle};
use skia_safe::{
    Canvas, Color, Contains, EncodedImageFormat, FontMgr, FontStyle, Paint, Path, Picture,
    PictureRecorder, Rect, surfaces, svg,
};
use std::collections::BTreeMap;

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

pub struct Scene {
    picture: Picture,
    bounds: Rect,
    hits: Vec<(String, Rect)>,
}

type Children<'a> = BTreeMap<Option<&'a str>, Vec<&'a Node>>;

impl Scene {
    pub fn new(doc: &Document) -> Result<Self> {
        Self::with_assets(doc, |_| anyhow::bail!("missing asset resolver"))
    }

    pub fn with_assets(
        doc: &Document,
        mut load: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        let mut images = BTreeMap::new();
        let mut children = Children::new();
        for node in doc.nodes().values() {
            if let Content::Image { asset, .. } = &node.content
                && !images.contains_key(asset)
            {
                images.insert(asset.clone(), paint::decode(&load(asset)?)?);
            }
            children
                .entry(node.parent.as_deref())
                .or_default()
                .push(node);
        }
        for list in children.values_mut() {
            list.sort_by_key(|node| node.z);
        }
        let mut bounds = Rect::default();
        for n in children.get(&None).into_iter().flatten() {
            bounds.join(Rect::from_xywh(n.x, n.y, n.width, n.height));
        }
        if bounds.is_empty() {
            bounds = Rect::from_wh(1., 1.);
        }
        let mut fonts = FontCollection::new();
        fonts.set_default_font_manager(FontMgr::new(), None);
        let mut recorder = PictureRecorder::new();
        let mut hits = Vec::new();
        let canvas = recorder.begin_recording(bounds, true);
        let mut painter = Painter {
            canvas,
            fonts,
            children,
            images,
            hits: &mut hits,
        };
        painter.branch(None, bounds, (0., 0.))?;
        let picture = recorder
            .finish_recording_as_picture(None)
            .context("record scene")?;
        Ok(Self {
            picture,
            bounds,
            hits,
        })
    }

    pub fn hit(&self, point: (f32, f32)) -> Option<&str> {
        self.hits
            .iter()
            .rev()
            .find(|(_, r)| r.contains(skia_safe::Point::from(point)))
            .map(|(id, _)| id.as_str())
    }

    pub fn inside(&self, [(x, y), (u, v)]: [(f32, f32); 2]) -> impl Iterator<Item = &String> {
        self.hits
            .iter()
            .filter(move |(_, r)| {
                r.left >= x.min(u)
                    && r.top >= y.min(v)
                    && r.right <= x.max(u)
                    && r.bottom <= y.max(v)
            })
            .map(|(id, _)| id)
    }
    pub fn has(&self, id: &str) -> bool {
        self.hits.iter().any(|(key, _)| key == id)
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
        selected: &[String],
        marquee: Option<[(f32, f32); 2]>,
        delta: (f32, f32),
        dark: bool,
    ) {
        c.clear(if dark {
            Color::from_rgb(30, 31, 34)
        } else {
            Color::from_rgb(241, 242, 244)
        });
        c.save();
        c.translate((view.x, view.y));
        c.scale((view.zoom, view.zoom));
        c.draw_picture(&self.picture, None, None);
        let mut p = Paint::default();
        p.set_color(Color::from_rgb(36, 120, 255))
            .set_style(skia_safe::paint::Style::Stroke)
            .set_stroke_width(1.5 / view.zoom);
        if let Some([(x, y), (u, v)]) = marquee {
            c.draw_rect(Rect::new(x.min(u), y.min(v), x.max(u), y.max(v)), &p);
        }
        if !selected.is_empty() {
            c.translate(delta);
            let ids: std::collections::HashSet<_> = selected.iter().collect();
            for (id, r) in &self.hits {
                if ids.contains(id) {
                    c.draw_rect(r, &p);
                }
            }
        }
        c.restore();
    }

    pub fn png(&self, max_edge: u32) -> Result<Vec<u8>> {
        ensure!((1..=8192).contains(&max_edge), "invalid export size");
        let s = (max_edge as f32 / self.bounds.width().max(self.bounds.height())).min(1.);
        let size = (
            (self.bounds.width() * s).ceil() as i32,
            (self.bounds.height() * s).ceil() as i32,
        );
        ensure!(
            i64::from(size.0) * i64::from(size.1) <= 32_000_000,
            "export too large"
        );
        let mut surface = surfaces::raster_n32_premul(size).context("PNG surface")?;
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        canvas.scale((s, s));
        self.export(canvas);
        canvas
            .peek_pixels()
            .context("pixels")?
            .encode(EncodedImageFormat::PNG, None)
            .context("PNG encoding")
    }

    pub fn svg(&self) -> Vec<u8> {
        let canvas = svg::Canvas::new(
            Rect::from_wh(self.bounds.width(), self.bounds.height()),
            svg::canvas::Flags::CONVERT_TEXT_TO_PATHS,
        );
        self.export(&canvas);
        canvas.end().as_bytes().to_vec()
    }

    fn export(&self, c: &Canvas) {
        c.translate((-self.bounds.left, -self.bounds.top));
        c.draw_picture(&self.picture, None, None);
    }
}

struct Painter<'a, 'b> {
    canvas: &'a Canvas,
    images: BTreeMap<String, skia_safe::Image>,
    fonts: FontCollection,
    children: Children<'b>,
    hits: &'a mut Vec<(String, Rect)>,
}

impl<'b> Painter<'_, 'b> {
    fn branch(&mut self, parent: Option<&'b str>, clip: Rect, (x, y): (f32, f32)) -> Result<()> {
        for n in self.children.remove(&parent).unwrap_or_default() {
            let mut world = Rect::from_xywh(x + n.x, y + n.y, n.width, n.height);
            if !world.intersect(clip) {
                continue;
            }
            self.hits.push((n.id.clone(), world));
            let count = self.canvas.save();
            self.canvas.translate((n.x, n.y));
            paint::layer(self.canvas, &n.appearance)?;
            self.draw(n)?;
            self.branch(Some(&n.id), world, (x + n.x, y + n.y))?;
            self.canvas.restore_to_count(count);
        }
        Ok(())
    }

    fn draw(&self, n: &Node) -> Result<()> {
        let c = self.canvas;
        let rect = Rect::from_wh(n.width, n.height);
        let p = paint::fill(n)?;
        c.clip_rect(rect, None, false);
        let r = skia_safe::RRect::new_rect_xy(rect, n.radius, n.radius);
        match &n.content {
            Content::Image { asset, fit } => {
                c.clip_rrect(r, None, true);
                paint::image_rect(c, &self.images[asset], rect, *fit);
            }
            Content::Ellipse => {
                c.draw_oval(rect, &p);
            }
            Content::Text { text, size, bold } => self.text(text, *size, *bold, n.width, &p),
            Content::Path { d } => {
                c.draw_path(&parse_path(d)?, &p);
            }
            _ => {
                c.draw_rrect(r, &p);
                if n.radius > 0. {
                    c.clip_rrect(r, None, true);
                }
            }
        }
        if let Some(stroke) = &n.appearance.stroke {
            let mut outline = Paint::default();
            outline
                .set_anti_alias(true)
                .set_color(paint::color(&stroke.color)?)
                .set_style(skia_safe::paint::Style::Stroke)
                .set_stroke_width(stroke.width * 2.);
            match &n.content {
                Content::Path { d } => {
                    c.draw_path(&parse_path(d)?, &outline);
                }
                Content::Ellipse => {
                    c.draw_oval(rect, &outline);
                }
                _ => {
                    c.draw_rrect(r, &outline);
                }
            }
        }
        Ok(())
    }

    fn text(&self, text: &str, size: f32, bold: bool, width: f32, paint: &Paint) {
        let mut style = TextStyle::new();
        style
            .set_foreground_paint(paint)
            .set_font_size(size)
            .set_font_families(&[
                "Helvetica Neue",
                "Segoe UI",
                "PingFang SC",
                "Microsoft YaHei",
            ]);
        if bold {
            style.set_font_style(FontStyle::bold());
        }
        let mut builder = ParagraphBuilder::new(&ParagraphStyle::new(), self.fonts.clone());
        builder.push_style(&style).add_text(text);
        let mut paragraph = builder.build();
        paragraph.layout(width);
        paragraph.paint(self.canvas, (0., 0.));
    }
}

pub fn parse_path(d: &str) -> Result<Path> {
    Path::from_svg(d)
        .filter(|p| p.is_finite() && !p.is_empty())
        .context("invalid SVG path")
}
