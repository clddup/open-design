use super::*;

fn heading(height: f32) -> Node {
    let mut n = child(Content::Text {
        text: "begin.".into(),
        size: 88.,
        bold: false,
        typography: Typography {
            weight: Some(300),
            line_height: Some(1.),
            ..Default::default()
        },
    });
    n.width = 320.;
    n.height = height;
    n
}

fn painted_rows(scene: &Scene) -> Result<Vec<usize>> {
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("surface")?;
    let canvas = surface.canvas();
    scene.export(canvas);
    let pixels = canvas.peek_pixels().context("pixels")?;
    Ok((0..300)
        .map(|y| {
            (0..400)
                .filter(|x| pixels.get_color((*x, y)) != Color::WHITE)
                .count()
        })
        .filter(|n| *n > 0)
        .collect())
}

#[test]
fn compact_headline_retains_the_descender() -> Result<()> {
    let loose = scene(vec![board(), heading(125.)])?;
    let original = loose.text_metrics("object").unwrap();
    let h = original.ink_xywh[3].ceil().max(88.);
    let tight = scene(vec![board(), heading(h)])?;
    let measured = tight.text_metrics("object").unwrap();
    assert!(!measured.overflow);
    assert_eq!(measured.lines, 1);
    assert!(measured.ink_xywh[1] + measured.ink_xywh[3] <= h);
    assert_eq!(tight.text("object"), Some("begin."));
    assert_eq!(tight.focus(&["object".into()]), Some([50., 100., 320., h]));
    let rows = painted_rows(&loose)?;
    assert!(!rows.is_empty());
    assert_eq!(painted_rows(&tight)?, rows);
    if let Some(dir) = std::env::var_os("OD_LAYOUT_CAPTURES") {
        let dir = std::path::Path::new(&dir);
        std::fs::write(dir.join("headline.png"), tight.png(400)?)?;
        std::fs::write(dir.join("headline.svg"), tight.svg())?;
    }
    Ok(())
}

#[test]
fn wrapped_text_reports_real_dimensions_without_shrinking() -> Result<()> {
    let mut title = heading(40.);
    title.width = 84.;
    let short = scene(vec![board(), title])?;
    let metrics = short.text_metrics("object").unwrap();
    assert!(metrics.lines > 1);
    assert!(metrics.unwrapped_width > 84.);
    assert!(metrics.paragraph_height > 120.);
    assert!(metrics.overflow);
    assert_eq!(metrics.paint_offset[1], 0.);
    assert_eq!(short.text_overflow(), ["object"]);
    Ok(())
}

#[test]
fn parent_clipping_tracks_real_ink_and_updates_without_changing_text() -> Result<()> {
    let mut frame = child(Content::Frame);
    frame.id = "banner".into();
    frame.height = 55.;
    frame.width = 320.;
    let mut title = heading(125.);
    title.parent = Some(frame.id.clone());
    title.x = 0.;
    title.y = 0.;
    let mut doc = Document::default();
    doc.apply(
        0,
        &Edit {
            put: vec![board(), frame.clone(), title],
            remove: vec![],
        },
    )?;
    let clipped = Scene::new(&doc)?;
    let m = clipped.text_metrics("object").unwrap();
    assert_eq!(m.clipped_by.as_deref(), Some("banner"));
    assert_eq!(clipped.text_overflow(), ["object"]);
    frame.height = 125.;
    doc.apply(
        1,
        &Edit {
            put: vec![frame],
            remove: vec![],
        },
    )?;
    let restored = clipped.updated(&doc, |_| anyhow::bail!("unexpected asset"))?;
    assert_eq!(restored.text_metrics("object").unwrap().clipped_by, None);
    assert!(restored.text_overflow().is_empty());
    assert!(m.overflow);
    Ok(())
}
