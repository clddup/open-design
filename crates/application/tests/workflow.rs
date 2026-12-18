use anyhow::Result;
use application::{Action, Command, Format, Host, Selection};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("od-test-{}", Uuid::new_v4())))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}

fn change(h: &mut Host, a: Action) -> Result<()> {
    let s = h.snapshot()?;
    h.handle(Command::Change(
        Selection {
            base: s.revision,
            design: s.current.design,
            ids: vec![],
        },
        a,
    ))
}

#[test]
fn edit_export_undo_preview_and_reopen() -> Result<()> {
    let dir = Temp::new();
    let mut h = Host::open(&dir.0)?;
    change(&mut h, Action::Artboard)?;
    let base = h.snapshot()?;
    change(&mut h, Action::AddText("Morrow 晨光".into()))?;
    let filled = h.snapshot()?;
    assert_ne!(filled.scene.hit((30., 30.)), base.scene.hit((30., 30.)));
    let pixels = filled.scene.png(960)?;
    assert_ne!(base.scene.png(960)?, pixels);
    let file = dir.0.join("board");
    h.handle(Command::Export(file.clone(), Format::Png))?;
    assert_eq!(std::fs::read(file.with_extension("png"))?, pixels);
    h.handle(Command::Export(file.clone(), Format::Svg))?;
    assert!(fs::read_to_string(file.with_extension("svg"))?.contains("<path"));
    h.handle(Command::Undo)?;
    assert_eq!(h.snapshot()?.scene.png(960)?, base.scene.png(960)?);
    h.handle(Command::Redo)?;
    h.handle(Command::Preview(Some(1)))?;
    assert!(h.handle(Command::Undo).is_err());
    assert_eq!(h.snapshot()?.scene.png(960)?, base.scene.png(960)?);
    h.handle(Command::Preview(None))?;
    drop(h);
    let mut h = Host::open(&dir.0)?;
    assert_eq!(h.snapshot()?.revision, 4);
    assert_eq!(h.snapshot()?.scene.png(960)?, pixels);
    h.handle(Command::Restore(1))?;
    assert_eq!(h.snapshot()?.revision, 5);
    h.handle(Command::Undo)?;
    assert_eq!(h.snapshot()?.scene.png(960)?, pixels);
    Ok(())
}

#[test]
fn two_sessions_share_one_design_not_private_messages() -> Result<()> {
    let dir = Temp::new();
    let mut h = Host::open(&dir.0)?;
    change(&mut h, Action::Artboard)?;
    let a = h.snapshot()?;
    h.handle(Command::New { reuse: true })?;
    let b = h.snapshot()?;
    assert_ne!(a.current.id, b.current.id);
    assert_eq!(a.current.design, b.current.design);
    assert!(b.messages.is_empty());
    change(&mut h, Action::AddText("From B".into()))?;
    h.handle(Command::Switch(a.current.id))?;
    assert_eq!(h.snapshot()?.revision, 2);
    assert_eq!(h.snapshot()?.messages.len(), 1);
    h.handle(Command::New { reuse: false })?;
    assert!(h.snapshot()?.scene.empty());
    Ok(())
}

#[test]
fn stale_storage_commit_never_publishes_candidate() -> Result<()> {
    let dir = Temp::new();
    let mut winner = Host::open(&dir.0)?;
    let mut loser = Host::open(&dir.0)?;
    change(&mut winner, Action::Artboard)?;
    assert!(change(&mut loser, Action::Artboard).is_err());
    let old = loser.snapshot()?;
    assert!(old.scene.empty() && !old.can_undo);
    assert_eq!(old.revision, 0);
    loser.handle(Command::Switch(old.current.id))?;
    assert_eq!(loser.snapshot()?.revision, 1);
    Ok(())
}

#[test]
fn references_do_not_grant_assets_to_other_designs_or_leak_into_export() -> Result<()> {
    use application::Reference;
    let dir = Temp::new();
    let mut h = Host::open(&dir.0)?;
    change(&mut h, Action::Artboard)?;
    let s = h.snapshot()?;
    let png = s.scene.png(128)?;
    let attach = || Command::Reference(s.current.id.clone(), Reference::Clipboard(png.clone()));
    h.handle(attach())?;
    h.handle(attach())?;
    let first = h.snapshot()?;
    assert_eq!(first.attachments.len(), 1);
    let digest = first.attachments[0].digest.clone();
    let export = |h: &mut Host, stem: &str| -> Result<serde_json::Value> {
        let path = dir.0.join(stem);
        h.handle(Command::Export(path.clone(), Format::Design))?;
        Ok(serde_json::from_slice(&fs::read(
            path.with_extension("opendesign"),
        )?)?)
    };
    assert_eq!(export(&mut h, "empty")?["assets"], serde_json::json!({}));
    change(&mut h, Action::Image(digest.clone()))?;
    h.handle(Command::Reference(
        s.current.id.clone(),
        Reference::Remove(digest.clone()),
    ))?;
    assert!(export(&mut h, "placed")?["assets"][&digest].is_string());
    h.handle(Command::New { reuse: false })?;
    change(&mut h, Action::Artboard)?;
    assert!(change(&mut h, Action::Image(digest)).is_err());
    h.handle(Command::Switch(s.current.id))?;
    let before = h.snapshot()?.scene.png(960)?;
    drop(h);
    assert_eq!(Host::open(&dir.0)?.snapshot()?.scene.png(960)?, before);
    Ok(())
}

#[test]
fn recovery_can_read_either_side_of_a_checkpoint() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    change(&mut host, Action::Artboard)?;
    let board = host.snapshot()?;
    let id = board.scene.hit((100., 100.)).unwrap().to_string();
    for base in 1..=65 {
        let selection = Selection {
            base,
            design: board.current.design.clone(),
            ids: vec![id.clone()],
        };
        host.handle(Command::Change(selection, Action::Move(1., 0.)))?;
    }
    drop(host);
    let store = storage::Store::reader(&dir.0)?;
    for rev in [1, 63, 64, 65, 66] {
        let doc = store.load(&board.current.design, rev)?;
        assert_eq!(doc.revision(), rev);
        assert_eq!(doc.nodes()[&id].x, rev as f32 - 1.);
    }
    assert!(store.load(&board.current.design, 67).is_err());
    Ok(())
}
