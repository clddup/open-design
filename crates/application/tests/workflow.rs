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
fn only_an_exact_confirmed_export_path_can_be_replaced() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    change(&mut host, Action::Artboard)?;
    let stale = host.snapshot()?.target();
    change(&mut host, Action::AddText("new".into()))?;
    let file = dir.0.join("board.png");
    fs::write(&file, b"original")?;
    let save = |path| Command::ExportFromDialog(path, Format::Png);
    assert!(host.dispatch(stale, save(file.clone())).is_err());
    assert!(
        host.handle(Command::Export(file.clone(), Format::Png))
            .is_err()
    );
    assert!(host.handle(save(dir.0.join("board"))).is_err());
    assert!(host.handle(save(dir.0.join("board.svg"))).is_err());
    assert_eq!(fs::read(&file)?, b"original");
    let upper = dir.0.join("case.PNG");
    fs::write(&upper, b"replace")?;
    host.handle(save(upper.clone()))?;
    assert_eq!(fs::read(upper)?, host.snapshot()?.scene.png(8192)?);
    host.handle(save(dir.0.join("new")))?;
    assert!(dir.0.join("new.png").is_file());
    Ok(())
}

#[cfg(unix)]
#[test]
fn export_does_not_replace_links_or_read_only_files() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    change(&mut host, Action::Artboard)?;
    let file = dir.0.join("original.svg");
    let link = dir.0.join("link.svg");
    fs::write(&file, b"original")?;
    std::os::unix::fs::symlink(&file, &link)?;
    assert!(
        host.handle(Command::ExportFromDialog(link.clone(), Format::Svg))
            .is_err()
    );
    assert!(link.is_symlink());
    let mut permissions = file.metadata()?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions)?;
    assert!(
        host.handle(Command::ExportFromDialog(file.clone(), Format::Svg))
            .is_err()
    );
    assert_eq!(fs::read(&file)?, b"original");
    Ok(())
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
fn switching_sessions_keeps_their_existing_order() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    let first = host.snapshot()?.current.id;
    host.handle(Command::New { reuse: false })?;
    let second = host.snapshot()?.current.id;
    let before: Vec<_> = host
        .snapshot()?
        .conversations
        .into_iter()
        .map(|c| c.id)
        .collect();
    host.handle(Command::Switch(first.clone()))?;
    let after: Vec<_> = host
        .snapshot()?
        .conversations
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(after, before);
    assert_eq!(host.snapshot()?.current.id, first);
    assert!(after.contains(&second));
    Ok(())
}

#[test]
fn deleting_sessions_switches_to_another_and_recreates_the_last_one() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    let first = host.snapshot()?.current.id;
    host.handle(Command::New { reuse: false })?;
    let second = host.snapshot()?.current.id;
    host.handle(Command::Delete(first.clone()))?;
    let remaining = host.snapshot()?;
    assert_eq!(remaining.current.id, second);
    assert_eq!(remaining.conversations.len(), 1);
    host.handle(Command::Delete(second))?;
    let recreated = host.snapshot()?;
    assert_eq!(recreated.conversations.len(), 1);
    assert_ne!(recreated.current.id, first);
    Ok(())
}

#[test]
fn deleting_one_of_two_sessions_sharing_a_design_keeps_the_design() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    change(&mut host, Action::Artboard)?;
    let first = host.snapshot()?;
    host.handle(Command::New { reuse: true })?;
    let second = host.snapshot()?.current.id;
    host.handle(Command::Delete(second))?;
    let snapshot = host.snapshot()?;
    assert_eq!(snapshot.current.design, first.current.design);
    assert_eq!(snapshot.revision, 1);
    assert!(!snapshot.scene.empty());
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
    let mut host = Host::open(&dir.0)?;
    for expected in [64., 63., 62.] {
        host.handle(Command::Undo)?;
        let doc = store.load(&board.current.design, host.snapshot()?.revision)?;
        assert_eq!(doc.nodes()[&id].x, expected);
    }
    Ok(())
}

#[test]
fn portable_design_is_independent_and_rejects_invalid_files_atomically() -> Result<()> {
    let source = Temp::new();
    let mut h = Host::open(&source.0)?;
    change(&mut h, Action::Artboard)?;
    change(&mut h, Action::AddText("原生设计".into()))?;
    let s = h.snapshot()?;
    h.handle(Command::Reference(
        s.current.id,
        application::Reference::Clipboard(s.scene.png(200)?),
    ))?;
    let asset = h.snapshot()?.attachments[0].digest.clone();
    change(&mut h, Action::Image(asset.clone()))?;
    let file = source.0.join("example.opendesign");
    h.handle(Command::Export(file.clone(), Format::Design))?;
    assert!(
        h.handle(Command::Export(file.clone(), Format::Design))
            .is_err()
    );
    let pixels = h.snapshot()?.scene.png(960)?;
    drop(h);

    let dest = Temp::new();
    let mut other = Host::open(&dest.0)?;
    reject_invalid(&mut other, &file, &asset)?;
    other.handle(Command::Import(file))?;
    drop(source);
    let imported = other.snapshot()?;
    assert!(imported.attachments.is_empty() && imported.grants.is_empty());
    assert_eq!(imported.messages.len(), 1);
    assert_eq!(imported.scene.png(960)?, pixels);
    assert!(!imported.can_undo && !imported.can_redo);
    change(&mut other, Action::AddText("独立编辑".into()))?;
    drop(other);
    let mut other = Host::open(&dest.0)?;
    other.handle(Command::Undo)?;
    assert!(!other.snapshot()?.can_undo);
    drop(other);
    assert_eq!(Host::open(&dest.0)?.snapshot()?.scene.png(960)?, pixels);
    Ok(())
}

fn reject_invalid(other: &mut Host, file: &std::path::Path, asset: &str) -> Result<()> {
    let original = other.snapshot()?.current.id;
    let valid: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
    let invalid = file.with_file_name("bad.opendesign");
    for (keys, value) in [
        (vec!["version"], serde_json::json!(2)),
        (vec!["assets", asset], serde_json::json!("QUJD")),
        (vec!["assets"], serde_json::json!({})),
        (vec!["conversation"], serde_json::json!("private")),
        (
            vec!["nodes", "bad"],
            valid["nodes"]
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap()
                .clone(),
        ),
    ] {
        let mut data = valid.clone();
        *keys.into_iter().fold(&mut data, |v, k| &mut v[k]) = value;
        fs::write(&invalid, serde_json::to_vec(&data)?)?;
        assert!(other.handle(Command::Import(invalid.clone())).is_err());
        assert_eq!(other.snapshot()?.current.id, original);
        assert_eq!(other.snapshot()?.conversations.len(), 1);
    }
    Ok(())
}

#[test]
fn delayed_actions_cannot_target_a_different_session_or_revision() -> Result<()> {
    let dir = Temp::new();
    let mut h = Host::open(&dir.0)?;
    change(&mut h, Action::Artboard)?;
    let old = h.snapshot()?.target();
    change(&mut h, Action::AddText("later".into()))?;
    assert!(h.dispatch(old.clone(), Command::Undo).is_err());
    h.handle(Command::New { reuse: false })?;
    change(&mut h, Action::Artboard)?;
    assert!(h.dispatch(old.clone(), Command::Undo).is_err());
    let path = dir.0.join("wrong.opendesign");
    assert!(
        h.dispatch(old, Command::Export(path.clone(), Format::Design))
            .is_err()
    );
    assert!(!path.exists());
    assert_eq!(h.snapshot()?.revision, 1);
    Ok(())
}

#[test]
fn model_configuration_survives_restart_and_invalid_replacements_are_atomic() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    let configure = |endpoint: &str| {
        Command::Configure(application::Configuration {
            id: None,
            name: String::new(),
            provider: application::Provider::Anthropic,
            endpoint: endpoint.into(),
            key: String::new(),
            models: vec!["local-one".into(), "local-two".into()],
        })
    };
    host.handle(configure("http://127.0.0.1:8080/v1/messages"))?;
    let id = host.snapshot()?.activity.services.last().unwrap().id;
    drop(host);
    let mut host = Host::open(&dir.0)?;
    assert_eq!(
        host.snapshot()?.activity.services.last().map(|s| s.id),
        Some(id)
    );
    for url in [
        "http://example.org",
        "https://example.org",
        "http://localhost/?token=x",
    ] {
        assert!(host.handle(configure(url)).is_err());
    }
    let view = host.snapshot()?;
    assert_eq!(
        view.activity.services.last().unwrap().name,
        "http://127.0.0.1:8080"
    );
    assert_eq!(
        view.activity.services.last().unwrap().models.as_ref(),
        [
            application::Model::from("local-one"),
            application::Model::from("local-two")
        ]
    );
    assert!(view.messages.is_empty());
    assert!(
        !fs::read(dir.0.join("workspace.sqlite"))?
            .windows(9)
            .any(|b| b == b"local-one")
    );
    Ok(())
}

#[test]
fn instance_text_override_is_undoable_without_changing_master_or_sibling() -> Result<()> {
    let dir = Temp::new();
    let mut host = Host::open(&dir.0)?;
    let file = dir.0.join("work.opendesign");
    fs::write(
        &file,
        include_bytes!("../../../tests/fixtures/reusable.json"),
    )?;
    host.handle(Command::Import(file))?;
    let current = host.snapshot()?;
    assert_eq!(current.scene.hit((80., 48.)), Some("primary"));
    assert_eq!(current.scene.text("primary"), Some("立即开始"));
    assert_eq!(
        current.scene.focus(&["primary".into()]),
        Some([30., 24., 340., 56.])
    );
    let before = current.scene.png(1240)?;
    host.handle(Command::Change(
        Selection {
            design: current.current.design,
            base: current.revision,
            ids: vec!["primary".into()],
        },
        Action::Text("继续设计".into()),
    ))?;
    let new = host.snapshot()?.scene;
    assert_eq!(new.text("primary"), Some("继续设计"));
    assert_eq!(new.text("secondary"), Some("查看示例"));
    assert_eq!(new.text("label"), Some("private default"));
    assert_ne!(before, new.png(1240)?);
    host.handle(Command::Undo)?;
    assert_eq!(before, host.snapshot()?.scene.png(1240)?);
    host.handle(Command::Redo)?;
    let export = dir.0.join("reexport.opendesign");
    host.handle(Command::Export(export.clone(), Format::Design))?;
    let raw = fs::read_to_string(&export)?;
    assert!(!raw.contains("primary/label"));
    host.handle(Command::Import(export))?;
    assert_eq!(host.snapshot()?.scene.png(1240)?, new.png(1240)?);
    Ok(())
}

#[test]
fn sidebar_uses_turn_events_not_message_text_and_recovers_unfinished_requests() -> Result<()> {
    use storage::{LastTurn, Store};
    let dir = Temp::new();
    let mut store = Store::open(&dir.0)?;
    let id = store.create(None)?;
    let state = |store: &Store| store.list().unwrap().remove(0).last_turn;
    assert_eq!(state(&store), None);
    store.message(&id, "user", "测试")?;
    store.message(&id, "assistant", "本次回复已结束")?;
    drop(store);
    let mut store = Store::open(&dir.0)?;
    assert_eq!(state(&store), Some(LastTurn::Unfinished));
    store.message(&id, "stopped", "test")?;
    assert_eq!(state(&store), Some(LastTurn::Stopped));
    store.message(&id, "user", "已停止")?;
    assert_eq!(state(&store), Some(LastTurn::Unfinished));
    store.message(&id, "failed", "test")?;
    assert_eq!(state(&store), Some(LastTurn::Failed));
    store.message(&id, "user", "test")?;
    store.message(&id, "status", "已停止")?;
    assert_eq!(state(&store), None);
    assert_eq!(
        store
            .messages(&id)?
            .iter()
            .map(|m| m.role.clone())
            .collect::<Vec<_>>(),
        [
            "user",
            "assistant",
            "stopped",
            "user",
            "failed",
            "user",
            "status"
        ]
    );
    Ok(())
}
