use super::*;
use design_core::{Appearance, Edit, Span, Typography};

pub(super) fn board() -> Node {
    Node {
        id: "board".into(),
        name: "Board".into(),
        parent: None,
        x: 0.,
        y: 0.,
        width: 400.,
        height: 300.,
        z: 0,
        fill: "#ffffff".into(),
        radius: 0.,
        content: Content::Artboard,
        layout: Default::default(),
        styles: Default::default(),
        appearance: Appearance::default(),
    }
}

pub(super) fn child(content: Content) -> Node {
    Node {
        id: "object".into(),
        name: "Object".into(),
        parent: Some("board".into()),
        x: 50.,
        y: 100.,
        width: 240.,
        height: 96.,
        fill: "#222222".into(),
        content,
        ..board()
    }
}

#[test]
fn mixed_script_spans_are_validated_and_measured_at_paint_time() -> Result<()> {
    let mut doc = Document::default();
    let mut n = child(Content::Text {
        text: "Morrow 晨光".into(),
        size: 24.,
        bold: false,
        typography: Typography::default(),
    });
    let update = |nodes| Edit {
        put: nodes,
        remove: vec![],
    };
    doc.apply(0, &update(vec![board(), n.clone()]))?;
    let plain = Scene::new(&doc)?.png(400)?;
    let Content::Text { typography: t, .. } = &mut n.content else {
        unreachable!()
    };
    t.spans.push(Span {
        start: 7,
        end: 9,
        style: design_core::SpanStyle {
            color: Some("#cc2222".into()),
            weight: Some(800),
            size: Some(30.),
        },
    });
    t.line_height = Some(1.3);
    t.tracking = 1.;
    doc.apply(1, &update(vec![n.clone()]))?;
    let scene = Scene::new(&doc)?;
    assert!(scene.text_overflow().is_empty());
    assert_ne!(scene.png(400)?, plain);
    assert!(scene.text_contrast().pairs.is_empty());
    n.height = 8.;
    doc.apply(2, &update(vec![n.clone()]))?;
    assert_eq!(Scene::new(&doc)?.text_overflow(), &["object"]);
    let Content::Text { typography: t, .. } = &mut n.content else {
        unreachable!()
    };
    t.spans[0].end = 10;
    assert!(doc.apply(3, &update(vec![n])).is_err());
    assert_eq!(doc.revision(), 3);
    Ok(())
}

#[test]
fn resizing_vector_preserves_bezier_geometry() -> Result<()> {
    let raw = "M0 0 C10 0 10 10 20 10 Z";
    let path = parse_path(&scale_path(raw, 2.)?)?;
    assert_eq!(path.bounds().width(), 40.);
    assert_eq!(path.bounds().height(), 20.);
    Ok(())
}

fn sample(scene: &Scene, point: (i32, i32)) -> Result<Color> {
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("surface")?;
    let c = surface.canvas();
    c.clear(Color::TRANSPARENT);
    scene.draw_layers(c);
    Ok(c.peek_pixels().context("pixels")?.get_color(point))
}

fn scene(objects: Vec<Node>) -> Result<Scene> {
    let mut doc = Document::default();
    doc.apply(
        0,
        &Edit {
            put: objects,
            remove: vec![],
        },
    )?;
    Scene::new(&doc)
}

#[test]
fn region_overlaps_clipped_world_bounds_without_changing_marquee_selection() -> Result<()> {
    let mut frame = child(Content::Frame);
    frame.appearance.rotation = 180.;
    let rect = Node {
        id: "rect".into(),
        parent: Some("object".into()),
        x: 220.,
        y: 0.,
        width: 60.,
        ..child(Content::Rectangle)
    };
    let s = scene(vec![board(), frame, rect])?;
    let layers: Vec<_> = s.intersecting([45., 125., 10., 10.]).collect();
    assert_eq!(layers[0], ("rect", [50., 100., 20., 96.]));
    assert_eq!(layers[1].0, "object");
    assert_eq!(layers[2].0, "board");
    assert!(s.inside([(45., 125.), (55., 135.)]).next().is_none());
    let touching = s.intersecting([40., 125., 10., 10.]);
    assert_eq!(touching.map(|(id, _)| id).collect::<Vec<_>>(), ["board"]);
    assert!(s.intersecting([-200., 5., 10., 10.]).next().is_none());
    Ok(())
}

#[test]
fn holes_rounding_and_parent_masks_reject_hit_tests() -> Result<()> {
    let ring = child(Content::Path {
        d: "M0 0 H100 V90 H0 Z".into(),
        combine: vec![design_core::PathOperand {
            op: design_core::BooleanOp::Subtract,
            d: "M20 20 H80 V70 H20 Z".into(),
        }],
    });
    let s = scene(vec![board(), ring])?;
    assert_eq!(s.hit((56., 104.)), Some("object"));
    assert_eq!(s.hit((100., 145.)), Some("board"));
    let s = scene(vec![board(), child(Content::Ellipse)])?;
    assert_eq!(s.hit((51., 101.)), Some("board"));
    let mut group = child(Content::Group);
    group.appearance.mask = Some("M0 0 H80 V96 H0 Z".into());
    let rect = Node {
        parent: Some("object".into()),
        id: "rect".into(),
        x: 0.,
        y: 0.,
        ..child(Content::Rectangle)
    };
    let s = scene(vec![board(), group, rect])?;
    assert_eq!(s.hit((140., 112.)), Some("board"));
    assert_eq!(s.hit((70., 112.)), Some("rect"));
    Ok(())
}

#[test]
fn path_stroke_matches_declared_width_in_pixels_hit_testing_and_svg() -> Result<()> {
    let mut line = child(Content::Path {
        d: "M2 20 H78".into(),
        combine: vec![],
    });
    line.fill = "#00000000".into();
    line.appearance.stroke = Some(design_core::Stroke {
        width: 4.,
        color: "#000000".into(),
    });
    let scene = scene(vec![board(), line])?;
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("test surface")?;
    let canvas = surface.canvas();
    scene.paint(canvas, View::default(), Overlay::default(), false, None);
    let pixels = canvas.peek_pixels().context("pixels")?;
    let ink: Vec<_> = (110..130)
        .filter(|&y| pixels.get_color((90, y)) == Color::BLACK)
        .collect();
    assert_eq!(ink, [118, 119, 120, 121]);
    assert_eq!(scene.hit((90., 121.)), Some("object"));
    assert_eq!(scene.hit((90., 123.)), Some("board"));
    assert!(String::from_utf8(scene.svg())?.contains(r#"stroke-width="4""#));
    Ok(())
}

#[test]
fn ellipse_stroke_stays_inside_the_hit_shape() -> Result<()> {
    let mut circle = child(Content::Ellipse);
    circle.width = 96.;
    circle.appearance.stroke = Some(design_core::Stroke {
        width: 8.,
        color: "#000000".into(),
    });
    let scene = scene(vec![board(), circle])?;
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("test surface")?;
    let canvas = surface.canvas();
    scene.paint(canvas, View::default(), Overlay::default(), false, None);
    let pixels = canvas.peek_pixels().context("pixels")?;
    // At 45 degrees the bounding box alone would leave outside ink visible.
    assert_eq!(pixels.get_color((61, 111)), Color::WHITE);
    assert_eq!(scene.hit((61., 111.)), Some("board"));
    assert_eq!(pixels.get_color((66, 116)), Color::BLACK);
    Ok(())
}

#[test]
fn nested_rotation_and_affine_move_match_visible_geometry() -> Result<()> {
    let mut group = child(Content::Frame);
    group.appearance.rotation = 90.;
    group.appearance.affine = Some([0.5, 0., 0., 1., 0., 0.]);
    let rect = Node {
        parent: Some("object".into()),
        id: "rect".into(),
        width: 50.,
        height: 40.,
        x: 0.,
        y: 0.,
        ..child(Content::Rectangle)
    };
    let s = scene(vec![board(), group, rect])?;
    // center (170,148) + rotate(10-120,10-48) = (208,38)
    assert_eq!(s.hit((208., 38.)), Some("rect"));
    assert_eq!(s.hit((65., 112.)), Some("board"));
    let (dx, dy) = s.parent_delta("rect", (12., 7.))?;
    assert!((dx - 14.).abs() < 0.001 && (dy + 12.).abs() < 0.001);
    Ok(())
}

#[test]
fn region_preview_and_axis_snapping_use_world_units() -> Result<()> {
    let s = scene(vec![board(), child(Content::Rectangle)])?;
    assert_eq!(s.focus(&["object".into()]), Some([50., 100., 240., 96.]));
    assert_eq!(s.snap("object", (-48., -94.), 4.), (-50., -94.));
    let cropped = s.crop([50., 100., 20., 30.], 1024)?;
    let image = paint::decode(&cropped)?;
    assert_eq!((image.width(), image.height()), (20, 30));
    assert!(s.crop([0., 0., f32::NAN, 2.], 1024).is_err());
    Ok(())
}

#[test]
fn ten_thousand_objects_keep_paint_order_and_exact_selection() -> Result<()> {
    let mut nodes = vec![Node {
        width: 2000.,
        height: 2000.,
        ..board()
    }];
    for i in 0..10000 {
        nodes.push(Node {
            id: format!("tile{i}"),
            x: ((i % 100) * 20) as f32,
            y: ((i / 100) * 20) as f32,
            width: 22.,
            height: 22.,
            z: 10000 - i,
            ..child(Content::Rectangle)
        });
    }
    let s = scene(nodes)?;
    for (x, y) in [
        (0., 0.),
        (1999., 1999.),
        (21., 21.),
        (421., 381.),
        (340., 378.),
        (2001., 0.),
    ] {
        let p = skia_safe::Point::new(x, y);
        let expected = s.hits.iter().rev().find(|h| h.bounds.contains(p));
        assert_eq!(s.hit((x, y)), expected.map(|h| h.id.as_str()));
        let candidates = s.spatial.candidates(Rect::new(x, y, x, y));
        assert!(candidates.len() < 256, "{} candidates", candidates.len());
    }
    let r = Rect::new(200., 300., 842., 940.);
    let expected: Vec<_> = s
        .hits
        .iter()
        .filter(|h| r.contains(h.bounds))
        .map(|h| &h.id)
        .collect();
    assert_eq!(
        s.inside([(842., 940.), (200., 300.)]).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(s.hit((21., 21.)), Some("tile0"));
    Ok(())
}

#[test]
fn changed_board_rerecords_without_reloading_unaffected_assets() -> Result<()> {
    let png = scene(vec![board()])?.png(64)?;
    let asset = "a".repeat(64);
    let image = child(Content::Image {
        asset: asset.clone(),
        fit: Default::default(),
        crop: None,
    });
    let mut other = Node {
        id: "other".into(),
        x: 450.,
        ..board()
    };
    let mut doc = Document::default();
    let edit = |put| Edit {
        put,
        remove: vec![],
    };
    doc.apply(0, &edit(vec![board(), image, other.clone()]))?;
    let first = Scene::with_assets(&doc, |_| Ok(png.clone()))?;
    other.fill = "#990022".into();
    other.z = -1;
    doc.apply(1, &edit(vec![other]))?;
    let updated = first.updated(&doc, |_| anyhow::bail!("unexpected asset load"))?;
    assert!(Arc::ptr_eq(&first.layers[0], &updated.layers[1]));
    assert!(!Arc::ptr_eq(&first.layers[1], &updated.layers[0]));
    assert_eq!(updated.hit((100., 145.)), Some("object"));
    let full = Scene::with_assets(&doc, |_| Ok(png.clone()))?;
    assert_eq!(updated.png(900)?, full.png(900)?);
    let unrelated = Document::restore(doc.revision(), doc.nodes().clone())?;
    assert!(
        updated
            .updated(&unrelated, |_| anyhow::bail!("new document"))
            .is_err()
    );
    Ok(())
}

#[test]
fn overlapping_artboards_can_be_compared_without_color_bleed() -> Result<()> {
    let blue = Node {
        id: "blue".into(),
        fill: "#0000ff".into(),
        z: 1,
        ..board()
    };
    let first = Node {
        fill: "#ff0000".into(),
        ..board()
    };
    let isolated = scene(vec![first.clone(), child(Content::Rectangle)])?;
    let s = scene(vec![first, blue, child(Content::Rectangle)])?;
    assert_eq!(s.board_count(), 2);
    assert_eq!(s.board_index("object"), Some(0));
    assert_eq!(s.hit((10., 10.)), Some("blue"));
    let (area, png) = s.object_preview("object", 144)?;
    assert_eq!(area, [50., 100., 240., 96.]);
    assert!(png == isolated.crop(area, 144)?);
    assert!(png != s.crop(area, 144)?);
    assert!(s.object_preview("missing", 144).is_err());
    let mut surface = surfaces::raster_n32_premul((896, 348)).context("test surface")?;
    let canvas = surface.canvas();
    s.present_boards(canvas, (896., 348.), 1, Some(0));
    let pixels = canvas.peek_pixels().context("pixels")?;
    assert_eq!(pixels.get_color((32, 32)), Color::RED);
    assert_eq!(pixels.get_color((480, 32)), Color::BLUE);
    assert_eq!(pixels.get_color((448, 32)), Color::from_rgb(29, 30, 33));
    Ok(())
}

#[test]
fn object_review_keeps_covering_siblings_on_the_same_board() -> Result<()> {
    let rect = child(Content::Rectangle);
    let cover = Node {
        id: "cover".into(),
        z: 1,
        fill: "#ffaa00".into(),
        width: 120.,
        ..rect.clone()
    };
    let s = scene(vec![board(), rect.clone(), cover])?;
    let (area, preview) = s.object_preview("object", 1920)?;
    assert!(preview == s.crop(area, 1920)?);
    assert!(preview != scene(vec![board(), rect])?.crop(area, 1920)?);
    Ok(())
}

fn dense_nodes(background: &str) -> Vec<Node> {
    let mut nodes = vec![Node {
        fill: background.into(),
        ..board()
    }];
    nodes.extend((0..512).map(|i| Node {
        id: format!("cell{i}"),
        width: 4.,
        height: 4.,
        x: (i % 32) as f32 * 8.,
        y: (i / 32) as f32 * 8.,
        ..child(Content::Rectangle)
    }));
    nodes
}

#[test]
fn viewport_cache_respects_identity_scale_and_memory_limit() -> Result<()> {
    let red = scene(dense_nodes("#ff0000"))?;
    let blue = scene(dense_nodes("#0000ff"))?;
    let mut cache = MotionCache::default();
    let mut surface = surfaces::raster_n32_premul((800, 600)).context("cache surface")?;
    let c = surface.canvas();
    let sample = |s: &Scene, zoom: f32, cache: &mut MotionCache| -> Result<Color> {
        s.paint(
            c,
            View { x: 2., y: 3., zoom },
            Overlay::default(),
            false,
            Some(cache),
        );
        Ok(c.peek_pixels()
            .context("pixels")?
            .get_color(((350. * zoom) as i32, 50)))
    };
    assert_eq!(sample(&red, 0.5, &mut cache)?, Color::RED);
    assert_eq!(sample(&red, 1., &mut cache)?, Color::RED);
    assert_eq!(cache.reuses(), 1);
    assert_eq!(cache.texture_pixels(), 400 * 300);
    assert_eq!(sample(&blue, 1., &mut cache)?, Color::BLUE);
    assert_eq!(sample(&blue, 1.5, &mut cache)?, Color::BLUE);
    assert_eq!(cache.reuses(), 1);
    assert_eq!(cache.texture_pixels(), 800 * 600);
    blue.paint(
        c,
        View {
            zoom: 12.,
            ..Default::default()
        },
        Overlay::default(),
        false,
        Some(&mut cache),
    );
    assert_eq!(cache.texture_pixels(), 0);
    Ok(())
}

fn compare_cached_scene(scene: &Scene, cache: &mut MotionCache) -> Result<()> {
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("comparison surface")?;
    let c = surface.canvas();
    scene.paint(c, View::default(), Overlay::default(), false, Some(cache));
    let actual = c
        .peek_pixels()
        .context("pixels")?
        .bytes()
        .context("bytes")?
        .to_vec();
    scene.paint(c, View::default(), Overlay::default(), false, None);
    let expected = c.peek_pixels().context("pixels")?;
    ensure!(
        expected.bytes() == Some(&actual),
        "cached result differs from full replay"
    );
    Ok(())
}

#[test]
fn patches_cover_old_and_new_bounds_and_dependent_styles() -> Result<()> {
    let mut doc = Document::default();
    let mut nodes = dense_nodes("#ffffff");
    nodes[2].styles.color_from = Some("cell0".into());
    let edit = |put| Edit {
        put,
        remove: vec![],
    };
    doc.apply(0, &edit(nodes))?;
    let mut cache = MotionCache::default();
    let mut stage = Scene::new(&doc)?;
    compare_cached_scene(&stage, &mut cache)?;
    let mut cell = doc.nodes()["cell0"].clone();
    cell.fill = "#884422".into();
    cell.y = 224.;
    doc.apply(1, &edit(vec![cell.clone()]))?;
    stage = stage.updated(&doc, |_| anyhow::bail!("no assets"))?;
    compare_cached_scene(&stage, &mut cache)?;
    assert_eq!(cache.patches(), 1);
    cell.x = 114.;
    doc.apply(2, &edit(vec![cell.clone()]))?;
    stage = stage.updated(&doc, |_| anyhow::bail!("no assets"))?;
    // A dropped intermediate scene must never patch an older cached texture.
    cell.x = 218.;
    doc.apply(3, &edit(vec![cell.clone()]))?;
    stage = stage.updated(&doc, |_| anyhow::bail!("no assets"))?;
    compare_cached_scene(&stage, &mut cache)?;
    assert_eq!(cache.patches(), 1);
    cell.appearance.blur = 2.;
    doc.apply(4, &edit(vec![cell]))?;
    stage = stage.updated(&doc, |_| anyhow::bail!("no assets"))?;
    compare_cached_scene(&stage, &mut cache)?;
    assert_eq!(cache.patches(), 1);
    Ok(())
}

mod contrast;
mod coverage;
mod gradients;
mod image_crop;
mod type_bounds;
