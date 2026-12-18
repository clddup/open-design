use super::*;

fn mark() -> Node {
    Node {
        width: 128.,
        height: 128.,
        fill: "#e65321".into(),
        ..child(Content::Path {
            d: "M8 108 V20 L64 76 L120 20 V108 H97 V73 L64 106 L31 73 V108 Z
                M45 28 L64 9 L83 28 L64 47 Z M63 50 H65 V67 H63 Z"
                .into(),
            combine: vec![],
        })
    }
}

#[test]
fn path_comparison_keeps_sibling_layout_and_rejects_an_unrelated_recording() -> Result<()> {
    let mut root = board();
    root.layout.stack = Some(Default::default());
    let label = Node {
        id: "label".into(),
        z: 1,
        ..child(Content::Rectangle)
    };
    let mut invisible = mark();
    invisible.appearance.opacity = Some(0.);
    let edit = Edit {
        put: vec![root, invisible, label],
        remove: vec![],
    };
    let mut doc = Document::default();
    doc.apply(0, &edit)?;
    let scene = Scene::new(&doc)?;
    assert_eq!(
        scene.logo_path_pixels(&doc, "board", |_| unreachable!())?,
        [0, 0, 0]
    );
    let mut other = Document::default();
    other.apply(0, &edit)?;
    assert!(
        scene
            .logo_path_pixels(&other, "board", |_| unreachable!())
            .is_err()
    );
    Ok(())
}

fn decoded(png: &[u8], bg: Color) -> Result<skia_safe::Surface> {
    let image = paint::decode(png)?;
    let mut surface = surfaces::raster_n32_premul(image.dimensions()).context("test surface")?;
    surface.canvas().clear(bg);
    surface.canvas().draw_image(&image, (0, 0), None);
    Ok(surface)
}

#[test]
fn proof_magnifies_real_small_rasters_not_the_full_size_path() -> Result<()> {
    let transparent = Node {
        fill: "#00000000".into(),
        ..board()
    };
    let isolated = scene(vec![transparent.clone(), mark()])?;
    let other = Node {
        id: "blue".into(),
        fill: "#0000ff".into(),
        z: 1,
        ..board()
    };
    let s = scene(vec![transparent, mark(), other])?;
    let png = s.logo_proof(&["object".into()])?;
    assert!(png == isolated.logo_proof(&["object".into()])?);
    if let Some(dir) = std::env::var_os("OD_LAYOUT_CAPTURES") {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(std::path::Path::new(&dir).join("logo-proof.png"), &png)?;
    }
    let mut sheet = decoded(&png, Color::BLUE)?;
    let pixels = sheet.canvas().peek_pixels().context("pixels")?;
    assert_eq!((pixels.width(), pixels.height()), (816, 544));
    for (column, size) in [32, 64, 128].into_iter().enumerate() {
        let (_, reference) = isolated.object_preview("object", size)?;
        for (y0, bg) in [(8, Color::WHITE), (280, Color::from_rgb(24, 24, 27))] {
            let mut sample = decoded(&reference, bg)?;
            let expected = sample.canvas().peek_pixels().context("sample pixels")?;
            let scale = 256 / size as i32;
            for y in 0..256 {
                for x in 0..256 {
                    assert_eq!(
                        pixels.get_color((8 + 272 * column as i32 + x, y0 + y)),
                        expected.get_color((x / scale, y / scale))
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn wide_targets_are_centered_and_cropped_without_adjacent_content() -> Result<()> {
    let stripe = Node {
        width: 128.,
        height: 32.,
        fill: "#000000".into(),
        ..child(Content::Rectangle)
    };
    let s = scene(vec![board(), stripe])?;
    assert!(s.logo_proof(&[]).is_err());
    assert!(s.logo_proof(&["object".into(), "missing".into()]).is_err());
    let png = s.logo_proof(&["object".into(), "board".into()])?;
    let mut sheet = decoded(&png, Color::BLUE)?;
    let pixels = sheet.canvas().peek_pixels().context("pixels")?;
    let dark = Color::from_rgb(24, 24, 27);
    assert_eq!(pixels.height(), 1088);
    assert_eq!(pixels.get_color((136, 272 + 103)), dark);
    assert_eq!(pixels.get_color((136, 272 + 104)), Color::BLACK);
    assert_eq!(pixels.get_color((136, 272 + 167)), Color::BLACK);
    assert_eq!(pixels.get_color((136, 272 + 168)), dark);
    assert_eq!(pixels.get_color((136, 816 + 136)), Color::WHITE);
    Ok(())
}
