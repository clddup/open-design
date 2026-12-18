use super::*;
use skia_safe::{FilterMode, Image};

pub const LOGO_SIZES: [i32; 3] = [32, 64, 128];
const CELL: i32 = 272;
const DISPLAY: i32 = 256;

impl Scene {
    /// Each pair of rows shows the same raster samples over light and dark backgrounds.
    pub fn logo_proof(&self, ids: &[String]) -> Result<Vec<u8>> {
        let width = CELL * LOGO_SIZES.len() as i32;
        let height = (CELL * 2)
            .checked_mul(i32::try_from(ids.len())?)
            .context("proof size")?;
        ensure!((1..=8192).contains(&height), "invalid proof size");
        let mut samples = Vec::new();
        for id in ids {
            let (bounds, picture) = self.review_target(id)?;
            for size in LOGO_SIZES {
                samples.push(sample(picture, bounds, size)?);
            }
        }
        let sheet = Rect::from_wh(width as f32, height as f32);
        Self::raster(sheet, width.max(height) as u32, |canvas| {
            for (index, images) in samples.chunks_exact(LOGO_SIZES.len()).enumerate() {
                let top = index as i32 * CELL * 2;
                row(canvas, top, Color::WHITE, images);
                row(canvas, top + CELL, Color::from_rgb(24, 24, 27), images);
            }
        })
    }
}

// Rasterize at the actual target resolution before magnification. Playback at
// display size would hide strokes and gaps lost to subpixel coverage.
fn sample(picture: &Picture, bounds: Rect, size: i32) -> Result<Image> {
    let scale = size as f32 / bounds.width().max(bounds.height());
    let offset = |length: f32| ((size as f32 - length * scale) * 0.5).floor().max(0.);
    let mut surface = surfaces::raster_n32_premul((size, size)).context("logo sample")?;
    let c = surface.canvas();
    c.clear(Color::TRANSPARENT);
    c.translate((offset(bounds.width()), offset(bounds.height())));
    c.scale((scale, scale));
    c.translate((-bounds.left, -bounds.top));
    c.clip_rect(bounds, None, true);
    c.draw_picture(picture, None, None);
    Ok(surface.image_snapshot())
}

fn row(canvas: &Canvas, top: i32, color: Color, images: &[Image]) {
    let inset = (CELL - DISPLAY) / 2;
    for (column, image) in images.iter().enumerate() {
        let left = column as i32 * CELL;
        let square = |padding: i32, size: i32| {
            Rect::from_xywh(
                (left + padding) as f32,
                (top + padding) as f32,
                size as f32,
                size as f32,
            )
        };
        canvas.draw_rect(square(0, CELL), Paint::default().set_color(color));
        canvas.draw_image_rect_with_sampling_options(
            image,
            None,
            square(inset, DISPLAY),
            FilterMode::Nearest,
            &Paint::default(),
        );
    }
}
