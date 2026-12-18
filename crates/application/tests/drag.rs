use anyhow::Result;
use application::{Action, Command, Host, Selection, Snapshot};
use std::sync::{Arc, mpsc};

fn pick(view: &Snapshot) -> Selection {
    Selection {
        design: view.current.design.clone(),
        base: view.revision,
        ids: vec!["primary".into()],
    }
}

#[test]
fn overlapping_selection_transforms_each_real_layer_only_once() -> Result<()> {
    let (_dir, mut host) = setup()?;
    let start = host.snapshot()?;
    let original = start.scene.png(900)?;
    for (action, boards) in [
        (Action::Scale(2.), 2),
        (Action::Copy, 4),
        (Action::Delete, 0),
    ] {
        let selected = Selection {
            ids: ["kit", "button", "label", "screen", "primary", "primary"]
                .map(String::from)
                .into(),
            ..pick(&host.snapshot()?)
        };
        let scaling = matches!(action, Action::Scale(_));
        host.handle(Command::Change(selected, action))?;
        let current = host.snapshot()?;
        assert_eq!(current.scene.board_count(), boards);
        if scaling {
            assert_eq!(
                current.scene.focus(&["button".into()]),
                Some([520., 48., 320., 112.])
            );
            assert_eq!(
                current.scene.focus(&["primary".into()]),
                Some([60., 48., 680., 112.])
            );
        }
        host.handle(Command::Undo)?;
        assert!(host.snapshot()?.scene.png(900)? == original);
    }
    Ok(())
}

fn setup() -> Result<(tempfile::TempDir, Host)> {
    let dir = tempfile::tempdir()?;
    let mut host = Host::open(dir.path())?;
    let file = dir.path().join("Buttons.opendesign");
    std::fs::write(
        &file,
        include_bytes!("../../../tests/fixtures/reusable.json"),
    )?;
    host.handle(Command::Import(file))?;
    Ok((dir, host))
}

fn preview(host: &mut Host, view: &Snapshot, dy: f32) -> Result<Arc<graphics::Scene>> {
    let (reply, rx) = mpsc::channel();
    host.dispatch(
        view.target(),
        Command::PreviewMove(pick(view), (0., dy), reply),
    )?;
    rx.recv()?
}

#[test]
fn move_previews_reflow_siblings_without_publishing_then_commit_exact_scene_once() -> Result<()> {
    let (dir, mut host) = setup()?;
    let start = host.snapshot()?;
    let a = preview(&mut host, &start, 135.)?;
    let b = preview(&mut host, &start, 175.)?;
    assert_eq!(a.hit((90., 165.)), Some("primary"));
    assert_eq!(b.hit((90., 165.)), Some("screen"));
    assert_eq!(b.hit((90., 218.)), Some("primary"));
    assert_eq!(b.hit((90., 40.)), Some("secondary"));
    let current = host.snapshot()?;
    assert!(Arc::ptr_eq(&current.scene, &start.scene));
    assert_eq!(current.messages.len(), start.messages.len());
    assert_eq!(Host::open(dir.path())?.snapshot()?.revision, start.revision);
    host.handle(Command::Change(pick(&start), Action::Move(0., 175.)))?;
    let moved = host.snapshot()?;
    assert_eq!(moved.revision, start.revision + 1);
    assert!(Arc::ptr_eq(&moved.scene, &b));
    host.handle(Command::Undo)?;
    assert_eq!(host.snapshot()?.scene.png(900)?, start.scene.png(900)?);
    Ok(())
}

#[test]
fn stale_or_mismatched_drag_cannot_replace_an_intervening_edit() -> Result<()> {
    let (_dir, mut host) = setup()?;
    let start = host.snapshot()?;
    let a = preview(&mut host, &start, 135.)?;
    host.handle(Command::Change(pick(&start), Action::Move(0., 175.)))?;
    let moved = host.snapshot()?;
    assert!(!Arc::ptr_eq(&moved.scene, &a));
    assert_eq!(moved.scene.hit((90., 218.)), Some("primary"));
    assert!(preview(&mut host, &start, 135.).is_err());
    assert!(
        host.handle(Command::Change(pick(&start), Action::Move(0., 135.)))
            .is_err()
    );
    host.handle(Command::Preview(Some(start.revision)))?;
    let past = host.snapshot()?;
    assert!(preview(&mut host, &past, 135.).is_err());
    host.handle(Command::Preview(None))?;
    assert!(Arc::ptr_eq(&host.snapshot()?.scene, &moved.scene));
    Ok(())
}

#[test]
fn cancelled_and_failed_drags_never_publish_the_temporary_scene() -> Result<()> {
    let (dir, mut host) = setup()?;
    let start = host.snapshot()?;
    let cancelled = preview(&mut host, &start, 175.)?;
    host.handle(Command::CancelMove)?;
    assert_eq!(Arc::strong_count(&cancelled), 1);
    assert!(preview(&mut host, &start, f32::NAN).is_err());
    let pending = preview(&mut host, &start, 175.)?;
    let mut concurrent = Host::open(dir.path())?;
    concurrent.handle(Command::Change(pick(&start), Action::Move(0., 135.)))?;
    assert!(
        host.handle(Command::Change(pick(&start), Action::Move(0., 175.)))
            .is_err()
    );
    assert_eq!(Arc::strong_count(&pending), 1);
    let rolled_back = host.snapshot()?;
    assert!(Arc::ptr_eq(&rolled_back.scene, &start.scene));
    assert_eq!(rolled_back.revision, start.revision);
    let disk = Host::open(dir.path())?.snapshot()?;
    assert_eq!(disk.revision, start.revision + 1);
    assert_eq!(disk.scene.hit((90., 165.)), Some("primary"));
    Ok(())
}
