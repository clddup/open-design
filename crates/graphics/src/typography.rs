use super::*;
use design_core::Alignment;
use skia_safe::{
    FontStyle,
    font_style::{Slant, Width},
    textlayout::{ParagraphBuilder, ParagraphStyle, TextAlign, TextStyle},
};

fn weight(value: u16) -> FontStyle {
    FontStyle::new(i32::from(value).into(), Width::NORMAL, Slant::Upright)
}

impl Painter<'_, '_> {
    pub(super) fn text(&mut self, node: &Node, paint: &Paint) -> Result<()> {
        let Content::Text {
            text,
            size,
            bold,
            typography: t,
        } = &node.content
        else {
            unreachable!()
        };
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
            .set_font_size(*size)
            .set_font_style(weight(t.weight.unwrap_or(if *bold { 700 } else { 400 })))
            .set_letter_spacing(t.tracking)
            .set_font_families(&families);
        if let Some(height) = t.line_height {
            base.set_height(height)
                .set_height_override(true)
                .set_half_leading(true);
        }
        let mut paragraph_style = ParagraphStyle::new();
        paragraph_style.set_text_align(match t.align {
            Alignment::Left => TextAlign::Left,
            Alignment::Center => TextAlign::Center,
            Alignment::Right => TextAlign::Right,
            Alignment::Justify => TextAlign::Justify,
        });
        let mut builder = ParagraphBuilder::new(&paragraph_style, self.fonts.clone());
        builder.push_style(&base);
        add_runs(&mut builder, &base, text, &t.spans)?;
        let mut paragraph = builder.build();
        paragraph.layout(node.width);
        if paragraph.height() > node.height + 0.5 || paragraph.longest_line() > node.width + 0.5 {
            self.overflow.push(node.id.clone());
        }
        paragraph.paint(self.canvas, (0., 0.));
        Ok(())
    }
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
        if let Some(color) = &span.color {
            let mut p = Paint::default();
            p.set_color(paint::color(color)?).set_anti_alias(true);
            style.set_foreground_paint(&p);
        }
        if let Some(w) = span.weight {
            style.set_font_style(weight(w));
        }
        if let Some(s) = span.size {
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
