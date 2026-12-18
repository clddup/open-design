use super::*;

fn label(fill: &str) -> Node {
    Node {
        fill: fill.into(),
        z: 1,
        ..child(Content::Text {
            text: "Amount".into(),
            size: 16.,
            bold: false,
            typography: Typography::default(),
        })
    }
}

#[test]
fn evaluates_srgb_without_rounding_at_the_warning_threshold() -> Result<()> {
    for (fill, ratio, low) in [
        ("#000000", 21., false),
        ("#ffffff", 1., true),
        ("#ff0000", 3.9985, false),
        ("#949494", 3.0335, false),
        ("#959595", 2.9953, true),
    ] {
        let s = scene(vec![board(), label(fill)])?;
        let pair = &s.text_contrast().pairs["object"];
        assert!((pair.ratio - ratio).abs() < 0.001, "{fill}: {}", pair.ratio);
        assert_eq!(pair.low(), low);
    }
    Ok(())
}

#[test]
fn contrast_uses_resolved_instance_colors_and_only_the_owning_board() -> Result<()> {
    let library = Node {
        id: "library".into(),
        z: 2,
        ..board()
    };
    let component = Node {
        id: "button".into(),
        parent: Some("library".into()),
        fill: "#ffffff".into(),
        ..child(Content::Component)
    };
    let title = Node {
        parent: Some("button".into()),
        x: 8.,
        y: 8.,
        width: 180.,
        height: 40.,
        ..label("#000000")
    };
    let copy = Node {
        id: "copy".into(),
        ..child(Content::Instance {
            component: "button".into(),
            overrides: vec![design_core::Override {
                target: "button".into(),
                fill: Some("#222222".into()),
                text: None,
            }],
        })
    };
    let s = scene(vec![board(), copy, library, component, title])?;
    let report = s.text_contrast();
    assert_eq!(report.total, 2);
    assert_eq!(report.pairs["object"].ratio, 21.);
    assert_eq!(report.pairs["copy/object"].background_id, "copy");
    assert_eq!(report.pairs["copy/object"].background, "#222222");
    assert!(report.pairs["copy/object"].low());
    Ok(())
}

#[test]
fn uncertain_paint_is_not_treated_as_a_clear_view_of_the_board() -> Result<()> {
    let panel = Node {
        id: "panel".into(),
        x: 40.,
        y: 90.,
        ..child(Content::Rectangle)
    };
    let mut cases = vec![panel.clone(); 6];
    cases[0].fill = "#11223388".into();
    cases[1].appearance.gradient_to = Some("#776655".into());
    cases[2].appearance.blur = 4.;
    cases[3].width = 30.;
    cases[4].z = 2;
    cases[5].appearance.mask = Some("M0 0 H80 V30 Z".into());
    for surface in cases {
        let s = scene(vec![board(), surface.clone(), label("#eeeeee")])?;
        assert_eq!(s.text_contrast().total, 1);
        assert!(s.text_contrast().pairs.is_empty(), "{surface:?}");
    }
    let clear = Node {
        fill: "#00000000".into(),
        ..panel
    };
    let s = scene(vec![board(), clear, label("#eeeeee")])?;
    assert_eq!(s.text_contrast().pairs["object"].background_id, "board");
    let s = scene(vec![board(), label("#00000077")])?;
    assert!(s.text_contrast().pairs.is_empty());
    Ok(())
}

#[test]
fn a_shadow_can_reach_the_label_without_its_source_intersecting() -> Result<()> {
    let mut panel = Node {
        id: "panel".into(),
        x: 35.,
        y: 10.,
        height: 50.,
        fill: "#000000".into(),
        ..child(Content::Rectangle)
    };
    let render = |panel| scene(vec![board(), panel, label("#eeeeee")]);
    let clear = render(panel.clone())?;
    assert!(clear.text_contrast().pairs["object"].low());
    panel.appearance.shadow = Some(design_core::Shadow {
        x: 0.,
        y: 88.,
        sigma: 1.,
        color: "#000000".into(),
    });
    let shadow = render(panel)?;
    assert_eq!(sample(&shadow, (45, 110))?, Color::BLACK);
    assert_eq!(shadow.hit((45., 110.)), Some("board"));
    assert!(shadow.text_contrast().pairs.is_empty());
    Ok(())
}

#[test]
fn photo_under_text_does_not_report_the_boards_contrast() -> Result<()> {
    let photo = Node {
        id: "photo".into(),
        x: 40.,
        y: 90.,
        ..child(Content::Image {
            asset: "a".repeat(64),
            fit: Default::default(),
            crop: None,
        })
    };
    let mut doc = Document::default();
    doc.apply(
        0,
        &Edit {
            put: vec![board(), photo, label("#eeeeee")],
            ..Default::default()
        },
    )?;
    let png = scene(vec![board()])?.png(64)?;
    let s = Scene::with_assets(&doc, |_| Ok(png.clone()))?;
    assert!(s.text_contrast().pairs.is_empty());
    Ok(())
}
