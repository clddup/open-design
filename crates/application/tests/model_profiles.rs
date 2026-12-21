use anyhow::Result;
use application::{Command, Configuration, Host, Provider, ServiceId};
use std::fs;
use uuid::Uuid;

fn service(id: Option<ServiceId>, key: String) -> Command {
    Command::Configure(Configuration {
        id,
        name: "Studio".into(),
        provider: Provider::Responses,
        endpoint: "https://models.example.invalid/v1".into(),
        models: vec!["image-ui".into(), "design".into()],
        key,
    })
}

#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "需要交互式系统凭据存储，不得在自动测试中访问用户钥匙串"]
fn credential_roundtrip_is_scoped_to_original_service() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = Uuid::new_v4().to_string();
    let mut host = Host::open(dir.path())?;
    host.handle(service(None, key.clone()))?;
    let id = host.snapshot()?.activity.services.last().unwrap().id;
    drop(host);
    let file = dir.path().join("model-services.json");
    let original = fs::read_to_string(&file)?;
    let mut host = Host::open(dir.path())?;
    let restored = host.snapshot()?.activity.services.last().unwrap().clone();
    host.handle(service(Some(id), String::new()))?;
    drop(host);
    fs::write(
        &file,
        original.replace("models.example.invalid", "other.example.invalid"),
    )?;
    let denied = Host::open(dir.path())?.snapshot()?.activity;
    fs::write(&file, &original)?;
    let mut host = Host::open(dir.path())?;
    host.handle(Command::RemoveService(id))?;
    assert!(!original.contains(&key));
    assert!(restored.enabled && restored.has_key && restored.id == id);
    assert!(denied.config_error.is_some());
    assert!(!denied.services.last().unwrap().enabled);
    assert!(
        Host::open(dir.path())?
            .snapshot()?
            .activity
            .services
            .iter()
            .all(|s| s.id != id)
    );
    Ok(())
}

#[test]
fn invalid_settings_are_not_overwritten_and_do_not_block_designs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("model-services.json");
    fs::write(&file, b"{")?;
    let mut host = Host::open(dir.path())?;
    let state = host.snapshot()?;
    assert!(state.activity.config_error.is_some());
    assert!(
        host.handle(service(None, Uuid::new_v4().to_string()))
            .is_err()
    );
    assert_eq!(fs::read(&file)?, b"{");
    host.handle(Command::New { reuse: false })?;
    assert_ne!(state.current.id, host.snapshot()?.current.id);
    Ok(())
}

fn local(name: &str) -> Command {
    Command::Configure(Configuration {
        id: None,
        name: name.into(),
        provider: Provider::OpenAi,
        endpoint: "http://localhost:1234/v1".into(),
        key: String::new(),
        models: vec!["local".into()],
    })
}

#[test]
fn busy_settings_lock_blocks_writes_until_released() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut host = Host::open(dir.path())?;
    let lock = fs::File::create_new(dir.path().join("model-services.lock"))?;
    lock.try_lock()?;
    let failure = host.handle(local("A")).unwrap_err();
    assert!(format!("{failure:#}").contains("另一实例正在保存模型配置"));
    let path = dir.path().join("model-services.json");
    assert!(!path.try_exists()?);
    drop(lock);
    host.handle(local("A"))?;
    assert!(path.try_exists()?);
    Ok(())
}

#[test]
fn stale_instance_cannot_overwrite_newer_model_settings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut old = Host::open(dir.path())?;
    let mut new = Host::open(dir.path())?;
    new.handle(local("A"))?;
    new.handle(local("B"))?;
    let id = new.snapshot()?.activity.services.last().unwrap().id;
    new.handle(Command::EnableService(id, false))?;
    assert!(old.handle(local("old")).is_err());
    assert!(
        !old.snapshot()?
            .activity
            .services
            .iter()
            .any(|s| s.name == "old")
    );
    drop(new);
    drop(old);
    let reopened = Host::open(dir.path())?.snapshot()?.activity;
    let services = &reopened.services[reopened.services.len() - 2..];
    assert_eq!(services[0].name, "A");
    assert!(services[0].enabled);
    assert_eq!(services[1].id, id);
    assert!(!services[1].enabled);
    Ok(())
}
