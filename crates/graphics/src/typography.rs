use super::*;
use design_core::Alignment;
use skia_safe::{
    FontStyle,
    font_style::{Slant, Width},
    textlayout::{Paragraph, ParagraphBuilder, ParagraphStyle, TextAlign, TextStyle},
};

fn weight(value: u16) -> FontStyle {
    FontStyle::new(i32::from(value).into(), Width::NORMAL, Slant::Upright)
}

/// Local coordinates measured during recording, after component expansion and layout.
#[derive(Clone, Debug, PartialEq)]
pub struct TextMetrics {
    pub lines: usize,
    pub first_baseline: Option<f32>,
    pub unwrapped_width: f32,
    pub paragraph_height: f32,
    pub ink_xywh: [f32; 4],
    pub paint_offset: [f32; 2],
    pub clipped_by: Option<String>,
    pub overflow: bool,
}

pub(super) struct ShapedText {
    pub value: String,
    pub metrics: TextMetrics,
}

impl Scene {
    pub fn text_metrics(&self, id: &str) -> Option<&TextMetrics> {
        self.object(id)?.text.as_ref().map(|t| &t.metrics)
    }
}

fn ink_bounds(paragraph: &mut Paragraph) -> Rect {
    let mut ink = Rect::default();
    paragraph.extended_visit(|_, info| {
        let Some(run) = info else { return };
        let origin = run.origin();
        for (pos, bounds) in run.positions().iter().zip(run.bounds()) {
            if !bounds.is_empty() {
                ink.join(bounds.with_offset(origin + *pos));
            }
        }
    });
    ink
}

// A line box can fit while the actual glyphs extend beyond it. Move the whole
// paragraph only when it fits, keeping wrapping and relative baselines intact.
fn nudge(min: f32, max: f32, limit: f32) -> f32 {
    let (lower, upper) = (-min, limit - max);
    if lower <= upper {
        0_f32.clamp(lower, upper)
    } else {
        0.
    }
}

fn measure(paragraph: &mut Paragraph, node: &Node, hit: Option<&Hit>) -> TextMetrics {
    let mut ink = ink_bounds(paragraph);
    let dx = nudge(ink.left, ink.right, node.width);
    let dy = nudge(ink.top, ink.bottom, node.height);
    ink.offset((dx, dy));
    let clipped_by = hit.and_then(|h| h.clipping_parent(ink)).map(str::to_owned);
    let overflow = clipped_by.is_some()
        || paragraph.height() > node.height + 0.5
        || paragraph.longest_line() > node.width + 0.5
        || ink.width() > node.width + 0.5
        || ink.height() > node.height + 0.5;
    TextMetrics {
        lines: paragraph.line_number(),
        first_baseline: paragraph
            .get_line_metrics_at(0)
            .map(|line| line.baseline as f32 + dy),
        unwrapped_width: paragraph.max_intrinsic_width(),
        paragraph_height: paragraph.height(),
        ink_xywh: [ink.left, ink.top, ink.width(), ink.height()],
        paint_offset: [dx, dy],
        clipped_by,
        overflow,
    }
}

pub(super) fn fonts() -> FontCollection {
    let mut fonts = FontCollection::new();
    fonts.set_default_font_manager(FontMgr::new(), None);
    fonts
}

/// Measure only the resolved text IDs requested by a paged read. This avoids
/// recording a whole scene or decoding unrelated assets for a style query.
#[derive(Default)]
pub struct TextMeasurer(Option<FontCollection>);

impl TextMeasurer {
    pub fn local_metrics(&mut self, doc: &Document, id: &str) -> Result<TextMetrics> {
        let node = doc.resolved(id).context("unknown text id")?;
        let fonts = self.0.get_or_insert_with(fonts);
        let (mut paragraph, _) = shape(fonts, node, &paint::fill(node)?)?;
        Ok(measure(&mut paragraph, node, None))
    }
}

fn shape<'a>(
    fonts: &FontCollection,
    node: &'a Node,
    paint: &Paint,
) -> Result<(Paragraph, &'a str)> {
    let Content::Text {
        text,
        size,
        bold,
        typography: t,
    } = &node.content
    else {
        anyhow::bail!("expected a text node")
    };
    let base = base_style(paint, *size, *bold, t);
    let mut paragraph_style = ParagraphStyle::new();
    paragraph_style.set_text_align(match t.align {
        Alignment::Left => TextAlign::Left,
        Alignment::Center => TextAlign::Center,
        Alignment::Right => TextAlign::Right,
        Alignment::Justify => TextAlign::Justify,
    });
    let mut builder = ParagraphBuilder::new(&paragraph_style, fonts.clone());
    builder.push_style(&base);
    add_runs(&mut builder, &base, text, &t.spans)?;
    let mut paragraph = builder.build();
    paragraph.layout(node.width);
    Ok((paragraph, text))
}

impl Painter<'_, '_> {
    pub(super) fn text(
        &mut self,
        node: &Node,
        paint: &Paint,
        hit: &Hit,
    ) -> Result<Box<ShapedText>> {
        let (mut paragraph, text) = shape(&self.fonts, node, paint)?;
        let metrics = measure(&mut paragraph, node, Some(hit));
        if metrics.overflow {
            self.overflow.push(node.id.clone());
        }
        let [x, y] = metrics.paint_offset;
        paragraph.paint(self.canvas, (x, y));
        Ok(Box::new(ShapedText {
            value: text.to_owned(),
            metrics,
        }))
    }
}

fn base_style(paint: &Paint, size: f32, bold: bool, t: &design_core::Typography) -> TextStyle {
    let mut families = vec![
        "Helvetica Neue",
        "Segoe UI",
        "PingFang SC",
        "Microsoft YaHei",
    ];
    if let Some(family) = t.family.as_deref() {
        families.insert(0, family);
    }
    let mut base = TextStyle::new();
    base.set_foreground_paint(paint)
        .set_font_size(size)
        .set_font_style(weight(t.weight.unwrap_or(if bold { 700 } else { 400 })))
        .set_letter_spacing(t.tracking)
        .set_font_families(&families);
    if let Some(height) = t.line_height {
        base.set_height(height)
            .set_height_override(true)
            .set_half_leading(true);
    }
    base
}

fn add_runs(
    builder: &mut ParagraphBuilder,
    base: &TextStyle,
    text: &str,
    spans: &[design_core::Span],
) -> Result<()> {
    if spans.is_empty() {
        builder.add_text(text);
        return Ok(());
    }
    let offsets: Vec<_> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect();
    let mut pos = 0;
    for span in spans {
        let mut style = base.clone();
        if let Some(color) = &span.style.color {
            let mut p = Paint::default();
            p.set_color(paint::color(color)?).set_anti_alias(true);
            style.set_foreground_paint(&p);
        }
        if let Some(w) = span.style.weight {
            style.set_font_style(weight(w));
        }
        if let Some(s) = span.style.size {
            style.set_font_size(s);
        }
        let (start, end) = (offsets[span.start], offsets[span.end]);
        builder
            .add_text(&text[pos..start])
            .push_style(&style)
            .add_text(&text[start..end])
            .pop();
        pos = end;
    }
    builder.add_text(&text[pos..]);
    Ok(())
}
