use super::*;
use design_core::{Gradient, GradientStop, Stops};

fn stops() -> Stops {
    Stops(vec![
        GradientStop {
            offset: 0.5,
            color: "#00ff00".into(),
        },
        GradientStop {
            offset: 1.,
            color: "#0000ff00".into(),
        },
    ])
}

fn sample(scene: &Scene, point: (i32, i32)) -> Result<Color> {
    let mut surface = surfaces::raster_n32_premul((400, 300)).context("surface")?;
    let c = surface.canvas();
    c.clear(Color::TRANSPARENT);
    scene.draw_layers(c);
    Ok(c.peek_pixels().context("pixels")?.get_color(point))
}

#[test]
fn radial_gradient_obeys_local_ellipse_and_alpha_in_export() -> Result<()> {
    let mut node = board();
    node.fill = "#ff0000".into();
    node.appearance.gradient = Some(Box::new(Gradient::Radial {
        center: [0.25, 0.5],
        radii: [0.2, 0.5],
        stops: stops(),
    }));
    let scene = scene(vec![node])?;
    let svg = String::from_utf8(scene.svg())?;
    assert!(svg.contains("radialGradient"), "{svg}");
    assert!(
        svg.contains("gradientTransform") && svg.contains("stop-opacity"),
        "{svg}"
    );
    assert!(sample(&scene, (100, 150))?.r() > 248);
    assert!(sample(&scene, (140, 150))?.g() > 248);
    assert!(sample(&scene, (100, 225))?.g() > 248);
    assert!((120..=136).contains(&sample(&scene, (160, 150))?.a()));
    assert_eq!(sample(&scene, (182, 150))?.a(), 0);
    Ok(())
}

#[test]
fn linear_gradient_direction_is_independent_of_aspect_ratio() -> Result<()> {
    let mut n = child(Content::Rectangle);
    n.fill = "#ff0000".into();
    n.appearance.gradient = Some(Box::new(Gradient::Linear {
        from: [0., 0.],
        to: [0., 1.],
        stops: stops(),
    }));
    let vertical = scene(vec![board(), n.clone()])?;
    assert_eq!(
        sample(&vertical, (64, 148))?,
        sample(&vertical, (270, 148))?
    );
    assert!(sample(&vertical, (64, 148))?.g() > 248);
    assert!(sample(&vertical, (64, 100))?.r() > 248);
    let svg = String::from_utf8(vertical.svg())?;
    assert!(
        svg.contains("linearGradient") && svg.contains("stop-opacity"),
        "{svg}"
    );
    n.appearance.gradient = None;
    n.appearance.gradient_to = Some("#00ff00".into());
    let diagonal = scene(vec![board(), n])?;
    assert_ne!(
        sample(&diagonal, (64, 148))?,
        sample(&diagonal, (270, 148))?
    );
    Ok(())
}

#[test]
fn malformed_gradients_never_replace_a_committed_board() -> Result<()> {
    let mut doc = Document::default();
    doc.apply(
        0,
        &Edit {
            put: vec![board()],
            ..Default::default()
        },
    )?;
    let radial = |radii, stops| Gradient::Radial {
        center: [0.5; 2],
        radii,
        stops,
    };
    let mut bad = stops();
    bad.0[1].color = "#xx".into();
    let mut repeated = stops();
    repeated.0[1].offset = 0.5;
    for (value, path) in [
        (
            Gradient::Linear {
                from: [0.; 2],
                to: [0.; 2],
                stops: stops(),
            },
            "gradient.to",
        ),
        (radial([0.5, 0.], stops()), "gradient.radii[1]"),
        (radial([0.5; 2], bad), "gradient.stops[1].color"),
        (radial([0.5; 2], repeated), "gradient.stops[1].offset"),
        (radial([0.5; 2], Stops(vec![])), "gradient.stops"),
    ] {
        let mut n = board();
        n.appearance.gradient = Some(Box::new(value));
        let edit = Edit {
            put: vec![n],
            ..Default::default()
        };
        let err = doc.apply(1, &edit).unwrap_err();
        assert_eq!(
            err.downcast_ref::<design_core::GradientError>()
                .unwrap()
                .field,
            path
        );
        assert_eq!(doc.revision(), 1);
        assert_eq!(doc.nodes()["board"], board());
    }
    Ok(())
}
