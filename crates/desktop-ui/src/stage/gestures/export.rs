use super::*;
use std::fs;

fn save_dialog(d: &mut Desk, label: &str) -> cpui::Id {
    d.click("导出");
    d.context.input.pointer = Some(d.find(label));
    d.context.input.pressed = true;
    d.frame();
    d.context.input.released = true;
    let output = d.context.frame(&mut d.screen, &mut d.app);
    let (id, dialog) = output.file_dialog.expect("save dialog");
    assert_eq!(dialog.kind, cpui::FileDialogKind::SaveFile);
    id
}

#[test]
fn native_save_replaces_only_the_confirmed_file_for_each_format() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    for (label, ext) in [("PNG", "png"), ("SVG", "svg"), ("导出作品", "opendesign")] {
        let path = d._root.path().join(format!("作品.{ext}"));
        fs::write(&path, b"old")?;
        let id = save_dialog(&mut d, label);
        d.context.input.file_dialog = Some((id, vec![path.clone()]));
        d.frame();
        let start = Instant::now();
        while fs::read(&path)? == b"old" {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{label} not replaced"
            );
            std::thread::sleep(Duration::from_millis(10));
            d.frame();
        }
        let bytes = fs::read(&path)?;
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
