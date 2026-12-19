use super::*;
use skia_safe::{FilterMode, Image};

pub const LOGO_SIZES: [i32; 3] = [32, 64, 128];
const CELL: i32 = 272;
const DISPLAY: i32 = 256;

impl Scene {
    /// Compare with the same resolved layout minus path leaves, not a reflowed document.
    pub fn logo_path_pixels(
        &self,
        doc: &Document,
        board: &str,
        mut load: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<[usize; LOGO_SIZES.len()]> {
        let layer = self.export_layer(board)?;
        let (root, key) = doc
            .boards()
            .find(|(_, key)| *key == layer.key)
            .context("logo measurement requires the captured board version")?;
        let mut counts = [0; LOGO_SIZES.len()];
        if !doc
            .rendered(Some(board))
            .any(|n| matches!(n.content, Content::Path { .. }))
        {
            return Ok(counts);
        }
        let mut resources = Resources::default();
        let mut children = resources.children(doc, board, &mut load)?;
        for siblings in children.values_mut() {
            siblings.retain(|n| !matches!(n.content, Content::Path { .. }));
        }
        let without = resources.record_children(root, key, children)?;
        let (bounds, original) = self.review_target(board)?;
        for (count, size) in counts.iter_mut().zip(LOGO_SIZES) {
            let a = sample(original, bounds, size)?;
            let b = sample(&without.picture, bounds, size)?;
            let before = a.peek_pixels().context("logo pixels")?;
            let after = b.peek_pixels().context("logo comparison pixels")?;
            for y in 0..size {
                for x in 0..size {
                    if before.get_color((x, y)) != after.get_color((x, y)) {
                        *count += 1;
                    }
                }
            }
        }
        Ok(counts)
    }

    /// Each pair of rows shows the same raster samples over light and dark backgrounds.
    pub fn logo_proof(&self, ids: &[String]) -> Result<Vec<u8>> {
        let width = CELL * LOGO_SIZES.len() as i32;
        let height = (CELL * 2)
            .checked_mul(i32::try_from(ids.len())?)
            .context("proof size")?;
        ensure!((1..=8192).contains(&height), "invalid proof size");
        let mut rows = Vec::new();
        for id in ids {
            let (bounds, picture) = self.review_target(id)?;
            let samples = LOGO_SIZES
                .into_iter()
                .map(|size| sample(picture, bounds, size))
                .collect::<Result<Vec<_>>>()?;
            for color in [Color::WHITE, Color::from_rgb(24, 24, 27)] {
                let images = samples
                    .iter()
                    .map(|image| composite(image, color))
                    .collect::<Result<Vec<_>>>()?;
                rows.push((color, images));
            }
        }
        let sheet = Rect::from_wh(width as f32, height as f32);
        Self::raster(sheet, width.max(height) as u32, |canvas| {
            for (index, (color, images)) in rows.iter().enumerate() {
                row(canvas, index as i32 * CELL, *color, images);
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

// Composite at 1:1 like a decoded preview. Skia's scaled blend can round differently.
fn composite(image: &Image, color: Color) -> Result<Image> {
    let mut surface = surfaces::raster_n32_premul(image.dimensions()).context("logo background")?;
    let canvas = surface.canvas();
    canvas.clear(color);
    canvas.draw_image(image, (0, 0), None);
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
