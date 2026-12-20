use super::*;
use std::fs;

fn choose(d: &mut Desk, label: &str) -> (cpui::Id, cpui::FileDialog) {
    d.context.input.pointer = Some(d.find(label));
    d.context.input.pressed = true;
    d.frame();
    d.context.input.released = true;
    d.context
        .frame(&mut d.screen, &mut d.app)
        .file_dialog
        .expect("native dialog")
}

fn save_dialog(d: &mut Desk, label: &str) -> cpui::Id {
    d.click("导出");
    let action = match label {
        "画板 PNG" => "导出 1 张画板",
        "导出作品" => {
            d.click("可编辑作品");
            "导出作品"
        }
        _ => {
            d.click("整张画布");
            d.click(label);
            "导出全图"
        }
    };
    let (id, dialog) = choose(d, action);
    assert_eq!(dialog.kind, cpui::FileDialogKind::SaveFile);
    if label == "画板 PNG" {
        assert_eq!(dialog.file_name.as_deref(), Some("Public.png"));
    }
    id
}

fn replace(d: &mut Desk, id: cpui::Id, path: &std::path::Path) -> Result<Vec<u8>> {
    fs::write(path, b"old")?;
    d.context.input.file_dialog = Some((id, vec![path.to_owned()]));
    d.frame();
    let start = Instant::now();
    loop {
        let bytes = fs::read(path)?;
        if bytes != b"old" {
            return Ok(bytes);
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "file not replaced"
        );
        std::thread::sleep(Duration::from_millis(10));
        d.frame();
    }
}

#[test]
fn board_save_pins_the_selected_objects_artboard_before_the_dialog() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    let point = desk.point(100., 52.);
    desk.drag(point, point);
    assert_eq!(desk.app.canvas.selected, ["primary"]);
    desk.click("导出");
    for label in [
        "Public",
        "private library",
        "按画板",
        "整张画布",
        "可编辑作品",
        "PNG",
        "SVG",
        "导出 1 张画板",
    ] {
        assert!((0.0..750.).contains(&desk.find(label).0), "{label}");
    }
    save_capture(&desk.screen, "board-export", &desk.app)?;
    desk.context.input.push_key(Key::Escape);
    desk.frame();
    let id = save_dialog(&mut desk, "画板 PNG");
    desk.app.canvas.selected = vec!["kit".into()];
    let path = desk._root.path().join("board.png");
    let png = replace(&mut desk, id, &path)?;
    assert!(png == desk.app.state.scene.object_preview("screen", 8192)?.1);
    let id = save_dialog(&mut desk, "PNG");
    let png = replace(&mut desk, id, &path)?;
    assert!(png == desk.app.state.scene.png(8192)?);
    Ok(())
}

#[test]
fn board_picker_handles_empty_single_and_cross_board_selections() -> Result<()> {
    let mut desk = Desk::new(1420., 900.)?;
    for (ids, count) in [
        (vec![], 2),
        (vec!["primary", "secondary"], 1),
        (vec!["screen"], 1),
        (vec!["primary", "kit"], 2),
    ] {
        desk.app.canvas.selected = ids.into_iter().map(String::from).collect();
        desk.click("导出");
        desk.find(&format!("导出 {count} 张画板"));
        desk.click("取消");
        assert!(desk.app.panels.exporting.is_none());
    }
    Ok(())
}

#[test]
fn choose_named_board_or_save_all_as_separate_files() -> Result<()> {
    let mut desk = Desk::new(1420., 900.)?;
    desk.click("导出");
    assert!(desk.app.stage.backdrop.is_some());
    desk.click("取消全选");
    desk.find("导出 0 张画板");
    desk.click("Public");
    desk.click("SVG");
    let (id, dialog) = choose(&mut desk, "导出 1 张画板");
    assert_eq!(dialog.file_name.as_deref(), Some("Public.svg"));
    desk.context.input.file_dialog = Some((id, vec![]));
    desk.frame();
    desk.click("导出");
    let (id, dialog) = choose(&mut desk, "导出 2 张画板");
    assert_eq!(dialog.kind, cpui::FileDialogKind::OpenFolder);
    let folder = desk._root.path().join("output");
    fs::create_dir(&folder)?;
    desk.context.input.file_dialog = Some((id, vec![folder.clone()]));
    desk.frame();
    let start = Instant::now();
    while fs::read_dir(&folder)?
        .filter_map(|f| f.ok())
        .filter(|f| f.path().extension().is_some_and(|s| s == "png"))
        .count()
        < 2
    {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
        desk.frame();
    }
    for (name, id) in [("Public.png", "screen"), ("private library.png", "kit")] {
        assert!(fs::read(folder.join(name))? == desk.app.state.scene.board_png(id, 8192)?);
    }
    Ok(())
}

#[test]
fn native_save_replaces_only_the_confirmed_file_for_each_format() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    for (label, ext) in [("PNG", "png"), ("SVG", "svg"), ("导出作品", "opendesign")] {
        let path = d._root.path().join(format!("作品.{ext}"));
        let id = save_dialog(&mut d, label);
        let bytes = replace(&mut d, id, &path)?;
        match ext {
            "png" => assert_eq!(bytes, d.app.state.scene.png(8192)?),
            "svg" => {
                // Skia allocates fresh clip-path IDs for each export.
                let svg = String::from_utf8(bytes)?;
                let expected = String::from_utf8(d.app.state.scene.svg())?;
                assert!(svg.contains("<path") && svg.trim_end().ends_with("</svg>"));
                assert!(
                    svg.lines()
                        .filter(|s| s.contains("<path"))
                        .eq(expected.lines().filter(|s| s.contains("<path")))
                );
            }
            _ => {
                let root = tempfile::tempdir()?;
                let mut reopened = Host::open(root.path())?;
                reopened.handle(Command::Import(path))?;
                assert_eq!(
                    reopened.snapshot()?.scene.png(480)?,
                    d.app.state.scene.png(480)?
                );
            }
        }
    }
    Ok(())
}

#[test]
fn cancelling_save_does_not_authorize_a_late_dialog_result() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    let id = save_dialog(&mut d, "PNG");
    let (bridge, requests) = Bridge::recording();
    d.app.bridge = bridge;
    d.context.input.file_dialog = Some((id, vec![]));
    d.frame();
    assert!(d.app.panels.pending_export.is_none());
    d.context.input.file_dialog = Some((id, vec![d._root.path().join("other.png")]));
    d.frame();
    assert!(
        requests
            .try_iter()
            .all(|(_, cmd, _)| matches!(cmd, Command::View(..)))
    );
    Ok(())
}
