#[cfg(test)]
use super::*;
use cpui_icons::{GRID, IconName, STROKE_WIDTH, Shape};
use skia_safe::Point;

const HALF: f32 = STROKE_WIDTH / 2.;

/// Freeze the line art as a filled path. Saved designs do not need a symbol catalog.
/// Keep circular arcs: converting every cap to quadratics bloats the next model request.
pub fn icon_path(icon: IconName, size: std::num::NonZeroU16) -> String {
    let scale = f32::from(size.get()) / GRID;
    let mut d = String::new();
    for &shape in &icon.shapes() {
        append(&mut d, shape, scale);
    }
    d
}

fn append(d: &mut String, shape: Shape, scale: f32) {
    let number = |n: f32| (n * scale * 1000.).round() / 1000.;
    let xy = |p: Point| format!("{} {}", number(p.x), number(p.y));
    let cap = number(HALF);
    let (a, b, c, e, outer, inner) = match shape {
        Shape::Line { from, to } => {
            let (a, b) = (Point::from(from), Point::from(to));
            let v = b - a;
            let mut n = Point::new(v.y, -v.x);
            if !n.set_length(HALF) {
                *d += &ring(a, cap, &xy, HALF);
                return;
            }
            (a + n, b + n, b - n, a - n, "L".into(), "L".into())
        }
        Shape::Circle { center, radius } => {
            let center = Point::from(center);
            *d += &ring(center, number(radius + HALF), &xy, radius + HALF);
            if radius > HALF {
                *d += &ring(center, number(radius - HALF), &xy, HALF - radius);
            }
            return;
        }
        Shape::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let (r, s) = (radius + HALF, (radius - HALF).max(0.));
            let large = u8::from(end - start > 180.);
            let arc = |r: f32, sweep| format!("A{0} {0} 0 {large} {sweep} ", number(r));
            let p = Point::from(center);
            let (a, b) = (direction(start), direction(end));
            (
                p + a * r,
                p + b * r,
                p + b * s,
                p + a * s,
                arc(r, 1),
                arc(s, 0),
            )
        }
    };
    let turn = format!("A{cap} {cap} 0 0 1 ");
    let [a, b, c, e] = [a, b, c, e].map(xy);
    *d += &format!("M{a}{outer}{b}{turn}{c}{inner}{e}{turn}{a}Z");
}

fn direction(deg: f32) -> Point {
    let (sin, cos) = deg.to_radians().sin_cos();
    Point::new(cos, sin)
}

fn ring(center: Point, r: f32, xy: &impl Fn(Point) -> String, offset: f32) -> String {
    // Negative offsets reverse the inner contour for the nonzero fill rule.
    let v = Point::new(offset.abs(), 0.);
    let (a, b) = (xy(center - v), xy(center + v));
    let sweep = u8::from(offset > 0.);
    format!("M{a}A{r} {r} 0 0 {sweep} {b}A{r} {r} 0 0 {sweep} {a}Z")
}

#[cfg(test)]
fn draw_reference(canvas: &Canvas, icon: IconName) {
    use skia_safe::paint;
    let mut pen = Paint::default();
    pen.set_style(paint::Style::Stroke)
        .set_stroke_cap(paint::Cap::Round)
        .set_stroke_width(STROKE_WIDTH)
        .set_anti_alias(true);
    for &shape in &icon.shapes() {
        match shape {
            Shape::Line { from, to } => {
                canvas.draw_line(from, to, &pen);
            }
            // At this thickness the inner circle disappears, leaving a solid dot.
            Shape::Circle { center, radius } if radius <= HALF => {
                canvas.draw_circle(center, radius + HALF, Paint::default().set_anti_alias(true));
            }
            Shape::Circle { center, radius } => {
                canvas.draw_circle(center, radius, &pen);
            }
            Shape::Arc {
                center: (x, y),
                radius: r,
                start,
                end,
            } => {
                canvas.draw_arc(
                    Rect::new(x - r, y - r, x + r, y + r),
                    start,
                    end - start,
                    false,
                    &pen,
                );
            }
        }
    }
}

#[test]
fn compact_paths_follow_the_original_strokes() -> Result<()> {
    let mut failures = vec![];
    for &icon in IconName::ALL {
        let d = icon_path(icon, 24.try_into()?);
        let path = parse_path(&d)?;
        let mut surface = surfaces::raster_n32_premul((192, 96)).context("surface")?;
        let c = surface.canvas();
        c.clear(Color::TRANSPARENT);
        c.scale((4., 4.));
        draw_reference(c, icon);
        c.translate((24., 0.));
        c.draw_path(&path, Paint::default().set_anti_alias(true));
        let pixels = c.peek_pixels().context("pixels")?;
        let mut diff = 0usize;
        let mut ink = 0usize;
        for y in 0..96 {
            for x in 0..96 {
                let alpha = |i| pixels.get_color((i, y)).a();
                ink += usize::from(alpha(x));
                diff += usize::from(alpha(x).abs_diff(alpha(x + 96)));
            }
        }
        // Separate antialiased strokes can overlap at joins, unlike a single outline.
        if ink == 0 || diff * 100 > ink * 3 {
            failures.push((icon, diff / 255, ink / 255));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}
