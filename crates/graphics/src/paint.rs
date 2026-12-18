use anyhow::{Context, Result, ensure};
use design_core::{Appearance, Blend, Fit, ImageCrop, Node};
use skia_safe::{
    BlendMode, Canvas, Color, Color4f, Data, EncodedImageFormat, FilterMode, Image, Paint, Rect,
    TileMode,
    canvas::{SaveLayerRec, SrcRectConstraint},
    gradient::{self, Colors, Gradient, Interpolation},
    image_filters, surfaces,
};

pub fn color(hex: &str) -> Result<Color> {
    ensure!(design_core::valid_color(hex), "invalid color");
    let bits = u32::from_str_radix(&hex[1..], 16)?;
    Ok(Color::from(if hex.len() == 7 {
        bits | 0xff000000
    } else {
        bits.rotate_right(8)
    }))
}

pub fn layer(canvas: &Canvas, a: &Appearance) -> Result<Option<skia_safe::ImageFilter>> {
    if a.shadow.is_none() && a.opacity.is_none() && a.blur == 0. && a.blend == Blend::Normal {
        return Ok(None);
    }
    let mut paint = Paint::default();
    paint.set_alpha_f(a.opacity.unwrap_or(1.0));
    paint.set_blend_mode(match a.blend {
        Blend::Normal => BlendMode::SrcOver,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::Overlay => BlendMode::Overlay,
        Blend::Lighten => BlendMode::Lighten,
        Blend::Darken => BlendMode::Darken,
    });
    let mut filter = None;
    if a.blur > 0. {
        filter = Some(image_filters::blur((a.blur, a.blur), None, None, None).context("blur")?);
    }
    if let Some(s) = &a.shadow {
        filter = Some(
            image_filters::drop_shadow(
                (s.x, s.y),
                (s.sigma, s.sigma),
                Color4f::from(color(&s.color)?),
                None,
                filter,
                None,
            )
            .context("shadow")?,
        );
    }
    paint.set_image_filter(filter);
    canvas.save_layer(&SaveLayerRec::default().paint(&paint));
    Ok(paint.image_filter())
}

pub fn fill(n: &Node) -> Result<Paint> {
    let mut paint = Paint::default();
    let start = color(&n.fill)?;
    paint.set_color(start).set_anti_alias(true);
    if let Some(spec) = &n.appearance.gradient {
        paint
            .set_color(Color::WHITE)
            .set_shader(shader(n, spec, start)?);
    } else if let Some(end) = &n.appearance.gradient_to {
        let colors = [Color4f::from(start), Color4f::from(color(end)?)];
        let gradient = Gradient::new(
            Colors::new(&colors, None, TileMode::Clamp, None),
            Interpolation::default(),
        );
        paint.set_color(Color::WHITE).set_shader(
            gradient::shaders::linear_gradient(((0., 0.), (n.width, n.height)), &gradient, None)
                .context("gradient")?,
        );
    }
    Ok(paint)
}

fn shader(n: &Node, spec: &design_core::Gradient, start: Color) -> Result<skia_safe::Shader> {
    use design_core::Gradient::{Linear, Radial};
    let mut colors = Vec::with_capacity(1 + spec.stops().len());
    let mut positions = Vec::with_capacity(1 + spec.stops().len());
    colors.push(Color4f::from(start));
    positions.push(0.);
    for stop in spec.stops() {
        colors.push(Color4f::from(color(&stop.color)?));
        positions.push(stop.offset);
    }
    let gradient = Gradient::new(
        Colors::new(&colors, Some(&positions), TileMode::Clamp, None),
        Interpolation::default(),
    );
    let local = |[x, y]: [f32; 2]| (x * n.width, y * n.height);
    match spec {
        Linear { from, to, .. } => {
            gradient::shaders::linear_gradient((local(*from), local(*to)), &gradient, None)
        }
        Radial { center, radii, .. } => {
            let transform = skia_safe::Matrix::scale_translate(local(*radii), local(*center));
            gradient::shaders::radial_gradient(((0., 0.), 1.), &gradient, &transform)
        }
    }
    .context("cannot create gradient")
}

pub fn decode(bytes: &[u8]) -> Result<Image> {
    ensure!(
        bytes.len() <= 16 * 1024 * 1024
            && (bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff])),
        "只支持 16 MB 以内的 PNG 或 JPEG"
    );
    let image = Image::from_encoded(Data::new_copy(bytes)).context("无法解码图片")?;
    ensure!(
        image.width() > 0
            && image.height() > 0
            && i64::from(image.width()) * i64::from(image.height()) <= 24_000_000,
        "图片像素过大"
    );
    Ok(image)
}

/// Re-encode pixels rather than disclosing source metadata to providers and MCP.
pub fn normalize(bytes: &[u8], max_edge: u32) -> Result<Vec<u8>> {
    normalize_with_size(bytes, max_edge).map(|(png, _)| png)
}

/// Return the dimensions of the input asset, not its downsampled preview.
pub fn normalize_with_size(bytes: &[u8], max_edge: u32) -> Result<(Vec<u8>, [i32; 2])> {
    ensure!((1..=8192).contains(&max_edge), "invalid image dimensions");
    let image = decode(bytes)?;
    let w = image.width() as f32;
    let h = image.height() as f32;
    let scale = (max_edge as f32 / w.max(h)).min(1.);
    let size = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    let mut surface = surfaces::raster_n32_premul(size).context("image surface")?;
    let c = surface.canvas();
    c.clear(Color::TRANSPARENT);
    let metrics = image_rect(
        c,
        &image,
        Rect::from_wh(size.0 as f32, size.1 as f32),
        Fit::Stretch,
        None,
    );
    let png = c
        .peek_pixels()
        .context("image read")?
        .encode(EncodedImageFormat::PNG, None)
        .context("image export")?;
    ensure!(png.len() <= 16 * 1024 * 1024, "规范化图片超过 16 MB");
    Ok((png, metrics.asset_px))
}

fn source_rect(image: &Image, crop: ImageCrop) -> Rect {
    let (w, h) = (image.width() as f32, image.height() as f32);
    // Snap to source pixel edges, retaining at least one texel even on tiny assets.
    let left = (crop.left * w).round().min(w - 1.);
    let top = (crop.top * h).round().min(h - 1.);
    Rect::new(
        left,
        top,
        (crop.right * w).round().max(left + 1.),
        (crop.bottom * h).round().max(top + 1.),
    )
}

pub struct ImageMetrics {
    pub asset_px: [i32; 2],
    pub crop_px: [i32; 2],
    /// World units per source pixel along each image axis, before viewport zoom.
    pub scale_xy: [f32; 2],
}

pub fn image_rect(
    c: &Canvas,
    image: &Image,
    r: Rect,
    fit: Fit,
    crop: Option<ImageCrop>,
) -> ImageMetrics {
    let src = crop.map(|crop| source_rect(image, crop));
    let (w, h) = src
        .as_ref()
        .map_or((image.width() as f32, image.height() as f32), |rect| {
            (rect.width(), rect.height())
        });
    let (x, y) = (r.width() / w, r.height() / h);
    let s = match fit {
        Fit::Cover => x.max(y),
        Fit::Contain => x.min(y),
        Fit::Stretch => 1.,
    };
    let dst = if fit == Fit::Stretch {
        r
    } else {
        Rect::from_xywh(
            (r.width() - w * s) / 2.,
            (r.height() - h * s) / 2.,
            w * s,
            h * s,
        )
    };
    c.draw_image_rect_with_sampling_options(
        image,
        src.as_ref().map(|r| (r, SrcRectConstraint::Strict)),
        dst,
        FilterMode::Linear,
        &Paint::default(),
    );
    let world = c.local_to_device_as_3x3();
    ImageMetrics {
        asset_px: [image.width(), image.height()],
        crop_px: [w as i32, h as i32],
        scale_xy: [
            world.map_vector((dst.width() / w, 0.)).length(),
            world.map_vector((0., dst.height() / h)).length(),
        ],
    }
}
