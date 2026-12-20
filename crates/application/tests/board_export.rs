use anyhow::Result;
use application::{Action, Command, Format, Host, Selection};
use serde_json::{Value, json};
use std::{fs, path::Path};

// The second artboard covers the first. A region crop would include its paint.
fn overlapping(root: &Path) -> Result<Host> {
    let mut file: Value =
        serde_json::from_slice(include_bytes!("../../../tests/fixtures/reusable.json"))?;
    for id in ["screen", "kit"] {
        file["nodes"][id]["x"] = json!(-480);
        file["nodes"][id]["y"] = json!(190);
    }
    file["nodes"]["kit"]["z"] = json!(1);
    file["nodes"]["kit"]["fill"] = json!("#fe0011");
    let path = root.join("overlap.opendesign");
    fs::write(&path, serde_json::to_vec(&file)?)?;
    let mut host = Host::open(root)?;
    host.handle(Command::Import(path))?;
    Ok(host)
}

#[test]
fn board_export_uses_only_its_recording_including_cross_board_instances() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut host = overlapping(dir.path())?;
    let state = host.snapshot()?;
    let file = dir.path().join("screen");
    for format in [
        Format::BoardPng("screen".into()),
        Format::BoardSvg("screen".into()),
    ] {
        host.dispatch(state.target(), Command::Export(file.clone(), format))?;
    }
    let (bounds, isolated) = state.scene.object_preview("screen", 8192)?;
    assert_eq!(bounds, [-480., 190., 400., 300.]);
    assert!(isolated != state.scene.png(8192)?);
    assert!(fs::read(file.with_extension("png"))? == isolated);
    let svg = fs::read_to_string(file.with_extension("svg"))?.to_ascii_lowercase();
    assert!(svg.contains("width=\"400\"") && svg.contains("height=\"300\""));
    assert!(svg.contains("<path") && svg.contains("#2946cf"));
    assert!(!svg.contains("#fe0011") && !svg.contains("<image"));
    assert_eq!(host.snapshot()?.revision, state.revision);
    Ok(())
}

#[test]
fn invalid_or_stale_board_exports_never_replace_an_existing_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut host = overlapping(dir.path())?;
    let state = host.snapshot()?;
    let file = dir.path().join("existing.png");
    fs::write(&file, b"original")?;
    let save = |id: &str| Command::ExportFromDialog(file.clone(), Format::BoardPng(id.into()));
    for id in ["missing", "primary", "primary/label"] {
        assert!(host.dispatch(state.target(), save(id)).is_err());
    }
    host.handle(Command::Import(dir.path().join("overlap.opendesign")))?;
    let other = host.snapshot()?;
    assert_ne!(other.current.design, state.current.design);
    assert_eq!(other.revision, state.revision);
    assert!(host.dispatch(state.target(), save("screen")).is_err());
    host.handle(Command::Switch(state.current.id.clone()))?;
    let scope = Selection {
        base: state.revision,
        design: state.current.design.clone(),
        ids: vec!["screen".into()],
    };
    host.handle(Command::Change(scope, Action::Move(30., 0.)))?;
    assert!(host.dispatch(state.target(), save("screen")).is_err());
    host.handle(Command::Preview(Some(state.revision)))?;
    assert!(
        host.dispatch(host.snapshot()?.target(), save("screen"))
            .is_err()
    );
    assert_eq!(fs::read(&file)?, b"original");
    Ok(())
}

#[test]
fn separate_files_are_isolated_sanitized_and_never_overwrite() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut host = overlapping(root.path())?;
    let file = root.path().join("overlap.opendesign");
    let mut data: Value = serde_json::from_slice(&fs::read(&file)?)?;
    for id in ["screen", "kit"] {
        data["nodes"][id]["name"] = json!("../资产:台账");
    }
    fs::write(&file, serde_json::to_vec(&data)?)?;
    host.handle(Command::Import(file))?;
    let state = host.snapshot()?;
    let folder = root.path().join("images");
    fs::create_dir(&folder)?;
    let existing = folder.join("_资产_台账.png");
    fs::write(&existing, b"original")?;
    let ids = vec!["screen".into(), "kit".into()];
    for format in [Format::BoardsPng(ids.clone()), Format::BoardsSvg(ids)] {
        host.dispatch(
            state.target(),
            Command::ExportFromDialog(folder.clone(), format),
        )?;
    }
    assert_eq!(fs::read(existing)?, b"original");
    for (n, id) in [(2, "screen"), (3, "kit")] {
        let output = fs::read(folder.join(format!("_资产_台账 ({n}).png")))?;
        assert!(output == state.scene.board_png(id, 8192)?);
    }
    let svg = fs::read_to_string(folder.join("_资产_台账.svg"))?.to_ascii_lowercase();
    assert!(!svg.contains("#fe0011"));
    let second = fs::read_to_string(folder.join("_资产_台账 (2).svg"))?.to_ascii_lowercase();
    assert!(second.contains("#fe0011"));
    assert_eq!(fs::read_dir(folder)?.count(), 5);
    Ok(())
}

#[test]
fn batch_validates_every_board_and_target_before_writing() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut host = overlapping(root.path())?;
    let target = host.snapshot()?.target();
    let folder = root.path().join("empty");
    fs::create_dir(&folder)?;
    let batch = |id: &str| {
        Command::ExportFromDialog(
            folder.clone(),
            Format::BoardsPng(vec!["screen".into(), id.into()]),
        )
    };
    for id in ["screen", "primary", "unknown"] {
        assert!(host.dispatch(target.clone(), batch(id)).is_err());
    }
    host.handle(Command::Import(root.path().join("overlap.opendesign")))?;
    assert!(host.dispatch(target, batch("kit")).is_err());
    assert_eq!(fs::read_dir(folder)?.count(), 0);
    Ok(())
}
