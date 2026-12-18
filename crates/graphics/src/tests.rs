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
        color: Some("#cc2222".into()),
        weight: Some(800),
        size: Some(30.),
    });
    t.line_height = Some(1.3);
    t.tracking = 1.;
    doc.apply(1, &update(vec![n.clone()]))?;
    let scene = Scene::new(&doc)?;
    assert!(scene.text_overflow().is_empty());
    assert_ne!(scene.png(400)?, plain);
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
