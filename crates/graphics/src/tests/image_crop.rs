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
    assert_eq!(sample(&next, (100, 120))?, Color::BLUE);
    assert_eq!(sample(&next, (50, 100))?, Color::BLUE);
    assert_eq!(
        next.png(400)?,
        Scene::with_assets(&doc, |_| Ok(png.clone()))?.png(400)?
    );
    doc.apply(2, &undo)?;
    assert_eq!(
        original.png(400)?,
        next.updated(&doc, |_| Ok(png.clone()))?.png(400)?
    );
    Ok(())
}
