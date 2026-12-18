use super::*;

#[test]
fn region_preview_and_axis_snapping_use_world_units() -> Result<()> {
    let s = scene(vec![board(), child(Content::Rectangle)])?;
    assert_eq!(s.focus(&["object".into()]), Some([50., 100., 240., 96.]));
    let snap = s.snap(&["object".into()], (-48., -94.), 4.);
    assert_eq!(snap.delta, (-50., -94.));
    let cropped = s.crop([50., 100., 20., 30.], 1024)?;
    let image = paint::decode(&cropped)?;
    assert_eq!((image.width(), image.height()), (20, 30));
    assert!(s.crop([0., 0., f32::NAN, 2.], 1024).is_err());
    Ok(())
}

fn square(id: &str, x: f32, y: f32, size: f32) -> Node {
    Node {
        id: id.into(),
        x,
        y,
        width: size,
        height: size,
        ..child(Content::Rectangle)
    }
}

#[test]
fn same_parent_group_excludes_itself_and_keeps_screen_space_tolerance() -> Result<()> {
    let s = scene(vec![
        board(),
        square("left", 40., 40., 20.),
        square("right", 80., 40., 20.),
        square("reference", 160., 210., 20.),
    ])?;
    let ids = ["right".into(), "left".into()];
    for z in [0.5, 1., 2., 8.] {
        let near = (60. - 3. / z, 13.);
        assert_eq!(s.snap(&ids, near, 4. / z).delta, (60., 13.));
        let far = (60. - 4. / z, 13.);
        assert_eq!(s.snap(&ids, far, 4. / z).delta, far);
    }
    assert_eq!(s.snap(&ids, (2., 7.), 4.).delta, (2., 7.));
    let mixed = ["left".into(), "board".into()];
    assert_eq!(s.snap(&mixed, (-38., 7.), 4.).delta, (-38., 7.));
    Ok(())
}

fn aligned_scene(left: f32, anchor: f32) -> Result<Scene> {
    scene(vec![
        board(),
        square("drag", left, 60., 40.),
        square("below", anchor, 180., 60.),
        square("across", 240., 50., 60.),
    ])
}

#[test]
fn guides_follow_the_outline_then_preview_and_never_enter_exports() -> Result<()> {
    let initial = aligned_scene(30., 70.)?;
    let preview = aligned_scene(80., 70.)?;
    let before = preview.png(400)?;
    let ids = ["drag".into()];
    assert_eq!(preview.snap(&ids, (3.19, 0.8), 4.).delta, (0., 0.));
    let snap = initial.snap(&ids, (48., 2.), 4.);
    assert_eq!(snap.delta, (50., 0.));
    let mut surface = surfaces::raster_n32_premul((810, 610)).context("surface")?;
    let c = surface.canvas();
    for zoom in [1., 2.] {
        let view = View {
            zoom,
            x: 4.5,
            y: 4.5,
        };
        let at = |v: i32| 4 + v * zoom as i32;
        for (s, delta) in [(&initial, snap.delta), (&preview, (0., 0.))] {
            let overlay = Overlay {
                selected: &ids,
                snap: Some(&snap),
                delta,
                marquee: None,
            };
            s.paint(c, view, overlay, false, None);
            let pixels = c.peek_pixels().context("pixels")?;
            let guide = Color::from_rgb(240, 58, 128);
            assert_eq!(pixels.get_color((at(100), at(135))), guide);
            assert_eq!(pixels.get_color((at(180), at(80))), guide);
            assert_eq!(pixels.get_color((at(100) + 1, at(135))), Color::WHITE);
            assert_eq!(pixels.get_color((at(100), at(250))), Color::WHITE);
            assert_eq!(pixels.get_color((at(320), at(80))), Color::WHITE);
        }
    }
    preview.paint(c, View::default(), Overlay::default(), false, None);
    assert_eq!(c.peek_pixels().unwrap().get_color((100, 135)), Color::WHITE);
    assert_eq!(preview.png(400)?, before);
    Ok(())
}

#[test]
fn a_preview_that_reflows_the_reference_does_not_draw_a_stale_guide() -> Result<()> {
    let ids = ["drag".into()];
    let snap = aligned_scene(30., 70.)?.snap(&ids, (48., 2.), 4.);
    let moved = aligned_scene(80., 110.)?;
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("surface")?;
    let c = surface.canvas();
    let overlay = Overlay {
        selected: &ids,
        snap: Some(&snap),
        ..Default::default()
    };
    moved.paint(
        c,
        View {
            x: 0.5,
            ..Default::default()
        },
        overlay,
        false,
        None,
    );
    assert_eq!(c.peek_pixels().unwrap().get_color((100, 135)), Color::WHITE);
    Ok(())
}
