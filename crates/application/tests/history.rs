use anyhow::Result;
use application::{Command, Host};
use std::time::Instant;
use storage::Store;

#[test]
fn snapshots_share_history_and_append_only_committed_messages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut host = Host::open(dir.path())?;
    let id = host.snapshot()?.current.id;
    let mut writer = Store::open(dir.path())?;
    for i in 0..1000 {
        writer.message(
            &id,
            "assistant",
            &format!("第 {i} 条：{}", "回答".repeat(64)),
        )?;
    }
    let first = host.snapshot()?;
    let start = Instant::now();
    for _ in 0..50 {
        assert_eq!(host.snapshot()?.messages.len(), 1000);
    }
    eprintln!("1000 messages: {:?}/snapshot", start.elapsed() / 50);
    assert_eq!(first.messages.as_ptr(), host.snapshot()?.messages.as_ptr());
    writer.attach(&id, b"brief", "brief.txt", false)?;
    writer.message(&id, "user", "接着改")?;
    let next = host.snapshot()?;
    assert_eq!(first.messages.len(), 1000);
    assert_eq!(
        first.messages[0].body.as_ptr(),
        next.messages[0].body.as_ptr()
    );
    assert_eq!(next.messages.len(), 1001);
    assert_eq!(next.messages[1000].references[0].name, "brief.txt");
    host.handle(Command::New { reuse: false })?;
    assert!(host.snapshot()?.messages.is_empty());
    writer.message(&id, "assistant", "已完成")?;
    host.handle(Command::Switch(id))?;
    let restored = host.snapshot()?;
    assert_eq!(restored.messages.len(), 1002);
    assert_eq!(restored.messages[1000].body, "接着改");
    assert_eq!(restored.messages[1001].body, "已完成");
    Ok(())
}
