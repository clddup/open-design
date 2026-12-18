use super::*;

pub(super) fn check(state: &Snapshot) -> Result<()> {
    let board = state.scene.board_id(0).context("缺少 Web 画板")?;
    let groups = state
        .scene
        .repeated_components(board)
        .context("无法测量组件")?;
    ensure!(
        groups.iter().any(|group| separated(group)),
        "未找到同一组件的两处互不重叠的布局，请检查实例、裁剪和透明度"
    );
    Ok(())
}

// Two boxes are disjoint if either axis has a pair of disjoint intervals.
// Compare the earliest end with the latest start, not every possible pair.
fn separated(group: &[[f32; 4]]) -> bool {
    [0, 1].into_iter().any(|axis| {
        let mut end = f32::INFINITY;
        let mut start = f32::NEG_INFINITY;
        for b in group {
            end = end.min(b[axis] + b[axis + 2]);
            start = start.max(b[axis]);
        }
        end <= start
    })
}

#[test]
fn web_requires_distinct_placements_after_layout_and_clipping() -> Result<()> {
    use serde_json::json;
    let dir = env::temp_dir().join(format!("od-web-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir)?;
    let file = dir.join("screen.opendesign");
    let mut design: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/reusable.json"))?;
    let nodes = design["nodes"].as_object_mut().unwrap();
    nodes.remove("kit");
    nodes.remove("ink");
    nodes["label"].as_object_mut().unwrap().remove("styles");
    nodes["button"]["parent"] = json!("screen");
    nodes["button"]["z"] = json!(0);
    nodes.remove("secondary");
    let mut import = |value: &Value| -> Result<Snapshot> {
        fs::write(&file, serde_json::to_vec(value)?)?;
        host.handle(Command::Import(file.clone()))?;
        host.snapshot()
    };
    let stacked = import(&design)?;
    check(&stacked)?;
    let groups = stacked.scene.repeated_components("screen").unwrap();
    assert_eq!(
        groups,
        vec![vec![[30., 24., 340., 56.], [30., 92., 340., 56.]]]
    );
    design["nodes"]["screen"]
        .as_object_mut()
        .unwrap()
        .remove("layout");
    let nodes = &mut design["nodes"];
    nodes["primary"]["x"] = json!(10);
    nodes["primary"]["y"] = json!(24);
    assert!(check(&import(&design)?).is_err());
    design["nodes"]["primary"]["y"] = json!(300);
    assert!(check(&import(&design)?).is_err());
    design["nodes"]["primary"]["y"] = json!(270);
    let clipped = import(&design)?;
    check(&clipped)?;
    assert_eq!(
        clipped.scene.repeated_components("screen").unwrap()[0][1][3],
        30.
    );
    design["nodes"]["screen"]["appearance"] = json!({"opacity":0});
    assert!(check(&import(&design)?).is_err());
    drop(host);
    fs::remove_dir_all(dir)?;
    Ok(())
}
