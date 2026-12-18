use super::*;
use design_core::{Fit, ImageCrop};

fn halves() -> Result<Vec<u8>> {
    let mut left = board();
    left.fill = "#ff0000".into();
    let right = Node {
        x: 200.,
        y: 0.,
        width: 200.,
        height: 300.,
        fill: "#0000ff".into(),
        ..child(Content::Rectangle)
    };
    scene(vec![left, right])?.png(400)
}

fn image(fit: Fit, crop: Option<ImageCrop>) -> Node {
    child(Content::Image {
        asset: "a".repeat(64),
        fit,
        crop,
    })
}

#[test]
fn source_crop_precedes_fit_and_keeps_sampling_inside_the_source() -> Result<()> {
    let blue = ImageCrop {
        left: 0.5,
        top: 0.,
        right: 1.,
        bottom: 1.,
    };
    let png = halves()?;
    for fit in [Fit::Stretch, Fit::Cover, Fit::Contain] {
        let mut doc = Document::default();
        let put = vec![board(), image(fit, Some(blue))];
        doc.apply(
            0,
            &Edit {
                put,
                ..Default::default()
            },
        )?;
        let scene = Scene::with_assets(&doc, |_| Ok(png.clone()))?;
        let metrics = scene
            .image_metrics("object")
            .context("missing image metrics")?;
        assert_eq!(metrics.asset_px, [400, 300]);
        assert_eq!(metrics.crop_px, [200, 300]);
        let expected = match fit {
            Fit::Stretch => [1.2, 0.32],
            Fit::Cover => [1.2, 1.2],
            Fit::Contain => [0.32, 0.32],
        };
        assert_eq!(metrics.scale_xy, expected);
        assert_eq!(sample(&scene, (170, 148))?, Color::BLUE);
        let edge = if fit == Fit::Contain {
            Color::WHITE
        } else {
            Color::BLUE
        };
        assert_eq!(sample(&scene, (50, 148))?, edge);
        assert_eq!(sample(&scene, (289, 148))?, edge);
        assert_eq!(sample(&scene, (290, 148))?, Color::WHITE);
        assert_eq!(scene.hit((170., 148.)), Some("object"));
        let svg = String::from_utf8(scene.svg())?;
        let matrix = match fit {
            Fit::Stretch => "matrix(1.2 0 0 0.32 -190 100)",
            Fit::Cover => "matrix(1.2 0 0 1.2 -190 -32)",
            Fit::Contain => "matrix(0.32 0 0 0.32 74 100)",
        };
        assert!(svg.contains(matrix), "wrong source transform for {fit:?}");
    }
    Ok(())
}

#[test]
fn editing_the_crop_updates_pixels_and_undo_restores_the_original() -> Result<()> {
    let mut doc = Document::default();
    let png = halves()?;
    let put = vec![board(), image(Fit::Stretch, None)];
    doc.apply(
        0,
        &Edit {
            put,
            ..Default::default()
        },
    )?;
    let original = Scene::with_assets(&doc, |_| Ok(png.clone()))?;
    assert_eq!(sample(&original, (100, 120))?, Color::RED);
    let corner = ImageCrop {
        left: 0.9998,
        top: 0.9998,
        right: 1.,
        bottom: 1.,
    };
    let put = vec![image(Fit::Stretch, Some(corner))];
    let undo = doc.apply(
        1,
        &Edit {
            put,
            ..Default::default()
        },
    )?;
    let next = original.updated(&doc, |_| Ok(png.clone()))?;
    let corner = next.image_metrics("object").context("missing corner")?;
    assert_eq!(corner.crop_px, [1, 1]);
    assert_eq!(corner.scale_xy, [240., 96.]);
    assert_eq!(sample(&next, (100, 120))?, Color::BLUE);
    assert_eq!(sample(&next, (50, 100))?, Color::BLUE);
    assert_eq!(
        next.png(400)?,
        Scene::with_assets(&doc, |_| Ok(png.clone()))?.png(400)?
    );
    doc.apply(2, &undo)?;
    let restored = next.updated(&doc, |_| Ok(png.clone()))?;
    assert_eq!(
        restored.image_metrics("object").unwrap().crop_px,
        [400, 300]
    );
    assert_eq!(original.png(400)?, restored.png(400)?);
    Ok(())
}

#[test]
fn image_sampling_uses_world_axes_not_preview_or_clipped_bounds() -> Result<()> {
    let png = halves()?;
    let (small, original) = normalize_with_size(&png, 100)?;
    assert_eq!(original, [400, 300]);
    assert_eq!(paint::decode(&small)?.width(), 100);
    let mut frame = child(Content::Frame);
    frame.id = "parent".into();
    frame.appearance.affine = Some([2., 0., 0., 3., 0., 0.]);
    let mut photo = image(Fit::Stretch, None);
    photo.parent = Some(frame.id.clone());
    photo.x = 0.;
    photo.y = 0.;
    photo.appearance.rotation = 90.;
    let mut doc = Document::default();
    doc.apply(
        0,
        &Edit {
            put: vec![board(), frame, photo],
            ..Default::default()
        },
    )?;
    let scene = Scene::with_assets(&doc, |_| Ok(png.clone()))?;
    let metrics = scene
        .image_metrics("object")
        .context("missing transformed image")?;
    // A quarter turn maps the horizontal axis to the parent's 3× vertical axis.
    assert!((metrics.scale_xy[0] - 1.8).abs() < 0.0001);
    assert!((metrics.scale_xy[1] - 0.64).abs() < 0.0001);
    assert!(scene.image_metrics("parent").is_none());
    Ok(())
}
