use anyhow::Result;
use application::{Action, Command, Host, Selection};

fn change(host: &mut Host, action: Action) -> Result<()> {
    let state = host.snapshot()?;
    let target = Selection {
        base: state.revision,
        design: state.current.design,
        ids: vec![],
    };
    host.handle(Command::Change(target, action))
}

#[test]
fn reopen_undo_redo_and_branch_across_conversations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || Host::open(dir.path());
    let mut host = open()?;
    change(&mut host, Action::Artboard)?;
    let initial = host.snapshot()?;
    host.handle(Command::New { reuse: true })?;
    change(&mut host, Action::AddText("旧分支".into()))?;
    let filled = host.snapshot()?.scene.png(960)?;
    drop(host);
    let mut host = open()?;
    assert!(host.snapshot()?.can_undo);
    host.handle(Command::Undo)?;
    assert!(host.snapshot()?.scene.png(960)? == initial.scene.png(960)?);
    host.handle(Command::Switch(initial.current.id))?;
    drop(host);
    let mut host = open()?;
    assert!(host.snapshot()?.can_redo);
    host.handle(Command::Undo)?;
    assert!(host.snapshot()?.scene.empty());
    assert!(!host.snapshot()?.can_undo);
    drop(host);
    let mut host = open()?;
    host.handle(Command::Redo)?;
    host.handle(Command::Redo)?;
    assert!(host.snapshot()?.scene.png(960)? == filled);
    host.handle(Command::Undo)?;
    change(&mut host, Action::AddText("新分支".into()))?;
    drop(host);
    let mut host = open()?;
    assert!(!host.snapshot()?.can_redo);
    assert!(host.handle(Command::Redo).is_err());
    host.handle(Command::Preview(Some(2)))?;
    assert!(host.snapshot()?.scene.png(960)? == filled);
    assert!(host.handle(Command::Undo).is_err());
    Ok(())
}

#[test]
fn stale_undo_cannot_pop_another_writers_step() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut writer = Host::open(dir.path())?;
    change(&mut writer, Action::Artboard)?;
    let mut stale = Host::open(dir.path())?;
    change(&mut writer, Action::AddText("另一个窗口".into()))?;
    assert!(stale.handle(Command::Undo).is_err());
    let unchanged = stale.snapshot()?;
    assert!(unchanged.can_undo && !unchanged.can_redo);
    assert_eq!(unchanged.revision, 1);
    stale.handle(Command::Switch(unchanged.current.id))?;
    assert_eq!(stale.snapshot()?.revision, 2);
    stale.handle(Command::Undo)?;
    assert!(stale.snapshot()?.scene.png(960)? == unchanged.scene.png(960)?);
    drop(stale);
    let mut reopened = Host::open(dir.path())?;
    reopened.handle(Command::Redo)?;
    assert!(reopened.snapshot()?.scene.png(960)? == writer.snapshot()?.scene.png(960)?);
    Ok(())
}
