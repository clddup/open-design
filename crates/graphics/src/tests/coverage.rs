use super::*;

fn label() -> Node {
    child(Content::Text {
        text: "Account".into(),
        size: 24.,
        bold: false,
        typography: Typography::default(),
    })
}

fn banner() -> Node {
    Node {
        id: "banner".into(),
        x: 40.,
        y: 90.,
        width: 152.,
        height: 60.,
        z: 1,
        fill: "#116633".into(),
        ..child(Content::Rectangle)
    }
}

#[test]
fn ink_is_completely_hidden_even_when_the_text_box_is_not() -> Result<()> {
    let cover = banner();
    let hidden = scene(vec![board(), label(), cover.clone()])?;
    let without_text = scene(vec![board(), cover.clone()])?;
    assert_eq!(hidden.png(400)?, without_text.png(400)?);
    let report = hidden.text_coverage();
    assert_eq!(report.checked, 1);
    assert!(!report.limited);
    assert_eq!(report.covered_by["object"], "banner");
    let mut behind = cover;
    behind.z = -1;
    let visible = scene(vec![board(), label(), behind])?;
    assert_ne!(visible.png(400)?, hidden.png(400)?);
    assert!(visible.text_coverage().covered_by.is_empty());
    Ok(())
}

#[test]
fn overlap_does_not_prove_an_opaque_cover() -> Result<()> {
    let mut cases = vec![banner(); 8];
    cases[0].fill = "#11663388".into();
    cases[1].appearance.gradient_to = Some("#ffffff00".into());
    cases[2].appearance.mask = Some("M0 0 L10 0 L10 10 Z".into());
    cases[3].appearance.rotation = 45.;
    cases[4].content = Content::Group;
    cases[5].width = 50.;
    cases[6].content = Content::Ellipse;
    cases[6].x = 50.;
    cases[7].appearance.blend = design_core::Blend::Multiply;
    for cover in cases {
        let image = scene(vec![board(), label(), cover.clone()])?;
        assert!(image.text_coverage().covered_by.is_empty(), "{cover:?}");
        assert_ne!(image.png(400)?, scene(vec![board(), cover])?.png(400)?);
    }
    Ok(())
}

#[test]
fn all_ancestor_clips_and_opacity_apply_to_the_occluder() -> Result<()> {
    let mut group = Node {
        id: "group".into(),
        content: Content::Group,
        width: 50.,
        ..banner()
    };
    let cover = Node {
        parent: Some(group.id.clone()),
        x: 0.,
        y: 0.,
        ..banner()
    };
    let render = |g: &Node| scene(vec![board(), label(), g.clone(), cover.clone()]);
    assert!(render(&group)?.text_coverage().covered_by.is_empty());
    group.width = cover.width;
    group.appearance.opacity = Some(0.3);
    assert!(render(&group)?.text_coverage().covered_by.is_empty());
    group.appearance.opacity = None;
    assert_eq!(
        render(&group)?.text_coverage().covered_by["object"],
        "banner"
    );
    Ok(())
}

#[test]
fn instance_descendants_can_cover_text_but_other_boards_cannot() -> Result<()> {
    let mut definition = board();
    definition.id = "library".into();
    definition.z = 10;
    let master = Node {
        id: "master".into(),
        parent: Some(definition.id.clone()),
        content: Content::Component,
        fill: "#00000000".into(),
        ..banner()
    };
    let cover = Node {
        parent: Some(master.id.clone()),
        x: 0.,
        y: 0.,
        ..banner()
    };
    let mut nodes = vec![board(), label(), definition, master, cover];
    assert!(scene(nodes.clone())?.text_coverage().covered_by.is_empty());
    nodes.push(Node {
        id: "copy".into(),
        content: Content::Instance {
            component: "master".into(),
            overrides: vec![],
        },
        ..banner()
    });
    let image = scene(nodes)?;
    assert_eq!(image.text_coverage().covered_by["object"], "copy/banner");
    Ok(())
}

#[test]
fn dense_overlays_report_incomplete_checks_instead_of_claiming_success() -> Result<()> {
    let mut nodes = vec![board()];
    for i in 0..520 {
        nodes.push(Node {
            id: format!("text{i}"),
            ..label()
        });
        nodes.push(Node {
            id: format!("cover{i}"),
            z: i + 1,
            ..banner()
        });
    }
    let image = scene(nodes)?;
    let report = image.text_coverage();
    assert!(report.limited);
    assert!((1..520).contains(&report.checked));
    assert_eq!(report.covered_by.len(), report.checked);
    assert!(report.covered_by.values().all(|id| id == "cover519"));
    let contrast = image.text_contrast();
    assert!(contrast.limited);
    assert_eq!(contrast.total, 520);
    assert!(contrast.pairs.is_empty());
    Ok(())
}
