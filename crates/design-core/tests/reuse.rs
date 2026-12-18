use anyhow::Result;
use design_core::*;
use std::collections::BTreeMap;

fn example() -> Result<Document> {
    let mut package: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/reusable.json"))?;
    let nodes: BTreeMap<String, Node> = serde_json::from_value(package["nodes"].take())?;
    Document::restore(1, nodes)
}

fn change(node: Node) -> Edit {
    Edit {
        put: vec![node],
        remove: vec![],
    }
}

#[test]
fn overlapping_roots_visit_source_layers_once_without_following_instances() -> Result<()> {
    let mut doc = example()?;
    let roots = [
        "button",
        "screen",
        "primary",
        "primary",
        "gone",
        "primary/label",
    ];
    let ids: Vec<_> = doc.subtrees(roots).map(|n| n.id.as_str()).collect();
    assert_eq!(
        ids,
        ["button", "screen", "primary", "dot", "label", "secondary"]
    );
    assert_eq!(doc.subtrees(["primary"]).count(), 1);
    assert_eq!(doc.subtree("button").len(), 3);
    let scope = ["screen".to_owned(), "primary".to_owned()];
    let mut outside = doc.nodes()["label"].clone();
    outside.fill = "#010203".into();
    assert!(
        doc.commit_scoped(1, &change(outside), Some(&scope), |_| Ok(()))
            .is_err()
    );
    let mut inside = doc.nodes()["secondary"].clone();
    inside.height = 44.;
    doc.commit_scoped(1, &change(inside), Some(&scope), |_| Ok(()))?;
    assert_eq!(doc.revision(), 2);
    Ok(())
}

#[test]
fn nested_layout_follows_master_and_style_changes_without_materializing_copies() -> Result<()> {
    let mut doc = example()?;
    assert_eq!(doc.rendered(Some("screen")).count(), 7);
    let secondary = doc.resolved("secondary").unwrap();
    assert_eq!(
        (secondary.x, secondary.y, secondary.width),
        (30., 92., 340.)
    );
    let label = doc.resolved("primary/label").unwrap();
    assert_eq!((label.x, label.y, label.width), (34., 14., 292.));
    assert_eq!(label.fill, "#ffffff");
    assert!(
        matches!(&label.content,Content::Text{text,size:18.,typography,..} if text=="立即开始" && typography.weight==Some(600))
    );
    let mut master = doc.nodes()["button"].clone();
    master.fill = "#ff5511".into();
    master.layout.stack.as_mut().unwrap().gap = 18.;
    let undo = doc.apply(1, &change(master))?;
    assert_eq!(doc.resolved("primary").unwrap().fill, "#ff5511");
    assert_eq!(doc.resolved("secondary").unwrap().fill, "#152131");
    assert_eq!(doc.resolved("secondary/label").unwrap().x, 44.);
    doc.apply(2, &undo)?;
    assert_eq!(doc.resolved("secondary/label").unwrap().x, 34.);
    let mut ink = doc.nodes()["ink"].clone();
    ink.fill = "#ffeedd".into();
    doc.apply(3, &change(ink))?;
    assert_eq!(doc.resolved("primary/label").unwrap().fill, "#ffeedd");
    assert_eq!(doc.nodes()["label"].fill, "#333333");
    assert!(!doc.nodes().contains_key("primary/label"));
    Ok(())
}

#[test]
fn local_only_does_not_reflow_unselected_siblings_or_mutate_remote_instances() -> Result<()> {
    let mut doc = example()?;
    for id in ["primary", "button", "ink"] {
        let mut node = doc.nodes()[id].clone();
        node.height += 10.;
        node.fill = "#fedcba".into();
        let err = doc
            .commit_scoped(1, &change(node), Some(&[id.to_string()]), |_| Ok(()))
            .unwrap_err();
        assert!(err.to_string().contains("outside selection"), "{err}");
        assert_eq!(doc.revision(), 1);
        assert_eq!(doc.resolved("secondary").unwrap().y, 92.);
        assert_eq!(doc.resolved("primary/label").unwrap().fill, "#ffffff");
    }
    let mut instance = doc.nodes()["primary"].clone();
    if let Content::Instance { overrides, .. } = &mut instance.content {
        overrides[0].text = Some("继续".into());
    }
    doc.commit_scoped(1, &change(instance), Some(&["primary".into()]), |_| Ok(()))?;
    assert!(
        matches!(&doc.resolved("primary/label").unwrap().content,Content::Text{text,..} if text=="继续")
    );
    Ok(())
}

#[test]
fn dangling_links_cycles_and_invalid_overrides_fail_atomically() -> Result<()> {
    let mut doc = example()?;
    let mut cyclic = doc.nodes()["primary"].clone();
    cyclic.parent = Some("button".into());
    assert!(doc.apply(1, &change(cyclic)).is_err());
    for id in ["button", "ink", "label"] {
        assert!(
            doc.apply(
                1,
                &Edit {
                    put: vec![],
                    remove: vec![id.into()]
                }
            )
            .is_err()
        );
    }
    let mut instance = doc.nodes()["primary"].clone();
    if let Content::Instance { overrides, .. } = &mut instance.content {
        overrides[0].target = "ink".into();
    }
    assert!(doc.apply(1, &change(instance)).is_err());
    let mut source = doc.nodes()["ink"].clone();
    source.styles.text_from = Some("label".into());
    assert!(doc.apply(1, &change(source)).is_err());
    assert_eq!(doc.revision(), 1);
    assert_eq!(doc.rendered(Some("screen")).count(), 7);
    Ok(())
}

#[test]
fn stack_distributes_remaining_space_after_limits_and_ignores_absolute_layers() -> Result<()> {
    let mut doc = example()?;
    let mut first = doc.nodes()["primary"].clone();
    let mut second = doc.nodes()["secondary"].clone();
    first.layout.grow = 1.;
    second.layout.grow = 2.;
    first.layout.max = Some([200., 70.]);
    let overlay = Node {
        id: "overlay".into(),
        layout: Layout {
            absolute: true,
            ..Default::default()
        },
        x: 5.,
        y: 9.,
        ..first.clone()
    };
    doc.apply(
        1,
        &Edit {
            put: vec![first, second, overlay],
            remove: vec![],
        },
    )?;
    let a = doc.resolved("primary").unwrap();
    let b = doc.resolved("secondary").unwrap();
    assert_eq!((a.width, a.height), (200., 70.));
    assert_eq!((b.y, b.height), (106., 170.));
    assert_eq!(doc.resolved("overlay").unwrap().x, 5.);
    Ok(())
}

#[test]
fn board_change_hints_include_indirect_layout_and_style_dependents() -> Result<()> {
    let mut doc = example()?;
    let screen = |d: &Document| d.boards().find(|(root, _)| root.id == "screen").unwrap().1;
    let original = screen(&doc);
    let unrelated = screen(&example()?);
    let mut ink = doc.nodes()["ink"].clone();
    ink.fill = "#ffeedd".into();
    doc.apply(1, &change(ink))?;
    let changed = doc.board_changes("screen", &original).unwrap();
    assert_eq!(changed.len(), 2);
    assert!(changed.contains("primary/label"));
    assert!(changed.contains("secondary/label"));
    assert!(doc.board_changes("screen", &unrelated).is_none());
    let intermediate = screen(&doc);
    let mut master = doc.nodes()["button"].clone();
    master.layout.stack.as_mut().unwrap().gap = 18.;
    doc.apply(2, &change(master))?;
    assert!(doc.board_changes("screen", &original).is_none());
    let shifted = doc.board_changes("screen", &intermediate).unwrap();
    assert!(shifted.contains("secondary/label"));
    assert!(shifted.contains("primary/label"));
    Ok(())
}

#[test]
fn preview_reuses_exact_projection_but_never_bypasses_scope_or_failure_rollback() -> Result<()> {
    let mut doc = example()?;
    let original = serde_json::to_vec(&doc)?;
    let mut node = doc.nodes()["primary"].clone();
    node.height += 12.;
    let edit = change(node);
    let board = |doc: &Document| doc.boards().find(|(n, _)| n.id == "screen").unwrap().1;
    doc.preview(1, edit.clone(), |_| Ok(()))?;
    assert_eq!(original, serde_json::to_vec(&doc)?);
    assert!(
        doc.commit_scoped(1, &edit, Some(&["primary".into()]), |_| Ok(()))
            .is_err()
    );
    assert!(!doc.has_preview(&edit));
    assert_eq!(original, serde_json::to_vec(&doc)?);
    assert!(
        doc.preview::<()>(1, edit.clone(), |_| anyhow::bail!("render failure"))
            .is_err()
    );
    assert!(!doc.has_preview(&edit));
    assert_eq!(original, serde_json::to_vec(&doc)?);
    let key = doc.preview(1, edit.clone(), |d| Ok(board(d)))?;
    assert!(key != board(&doc));
    doc.apply(1, &edit)?;
    assert!(key == board(&doc));
    assert!(!doc.has_preview(&edit));
    Ok(())
}
