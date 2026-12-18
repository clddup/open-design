use super::*;

pub(super) fn check(file: &Path, design: Value, state: &Snapshot) -> Result<()> {
    let reference = state
        .messages
        .iter()
        .filter(|m| m.role == "user")
        .flat_map(|m| &m.references)
        .find(|a| a.image)
        .context("缺少已发送的摄影素材")?;
    let png = fs::read(file.with_extension("png"))?;
    ensure!(png == state.scene.png(8192)?, "PNG 与验收版本渲染不一致");
    verify_photo(file, design, &reference.digest, &png)
}

fn verify_photo(file: &Path, design: Value, asset: &str, png: &[u8]) -> Result<()> {
    ensure!(
        png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            && png.get(16..20) == Some(&1800_u32.to_be_bytes())
            && png.get(20..24) == Some(&2400_u32.to_be_bytes()),
        "导出 PNG 不是 1800×2400"
    );
    let dir = file.with_extension("photo-check");
    fs::create_dir(&dir)?;
    let result = compare(&dir, file, design, asset, png);
    fs::remove_dir_all(dir)?;
    result
}

// Compare two imports so asset normalization cannot itself cause a difference.
// Hide the image layers instead of deleting them: removing children could reflow a stack.
fn compare(dir: &Path, file: &Path, mut design: Value, asset: &str, png: &[u8]) -> Result<()> {
    let mut host = Host::open(dir)?;
    host.handle(Command::Import(file.into()))?;
    let original = host.snapshot()?;
    ensure!(
        original.scene.png(8192)? == png,
        "海报重开后与导出像素不一致"
    );
    let mut count = 0;
    for (id, node) in design["nodes"].as_object_mut().context("缺少节点")? {
        if node["content"]["kind"] != "image" || node["content"]["asset"] != asset {
            continue;
        }
        node["appearance"]["opacity"] = 0.into();
        count += 1;
        if let Some(m) = original.scene.image_metrics(id) {
            println!(
                "素材 {:?}，裁剪 {:?}，1:1 导出倍率 {:?}",
                m.asset_px, m.crop_px, m.scale_xy
            );
        }
    }
    ensure!(count > 0, "没有使用提供的摄影素材");
    let hidden = dir.join("hidden.opendesign");
    fs::write(&hidden, serde_json::to_vec(&design)?)?;
    host.handle(Command::Import(hidden))?;
    ensure!(
        host.snapshot()?.scene.png(8192)? != png,
        "隐藏摄影素材后海报没有可见变化"
    );
    Ok(())
}

#[test]
fn poster_requires_real_export_dimensions_and_a_visible_photo_contribution() -> Result<()> {
    let dir = env::temp_dir().join(format!("od-poster-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir)?;
    let board = serde_json::json!({"id":"board","name":"Poster","x":0,"y":0,
        "width":1800,"height":2400,"fill":"#112244","z":0,"content":{"kind":"artboard"}});
    let package = serde_json::json!({"format":"opendesign","version":1,
        "assets":{},"nodes":{"board":board}});
    let initial = dir.join("board.opendesign");
    fs::write(&initial, serde_json::to_vec(&package)?)?;
    host.handle(Command::Import(initial))?;
    let snapshot = host.snapshot()?;
    let card = snapshot.scene.png(120)?;
    host.handle(Command::Reference(
        snapshot.current.id,
        Reference::Clipboard(card.clone()),
    ))?;
    let asset = host.snapshot()?.attachments[0].digest.clone();
    host.handle(Command::Change(
        Selection {
            design: snapshot.current.design,
            base: snapshot.revision,
            ids: vec![],
        },
        application::Action::Image(asset.clone()),
    ))?;
    let file = dir.join("photo.opendesign");
    host.handle(Command::Export(file.clone(), Format::Design))?;
    let mut design: Value = serde_json::from_slice(&fs::read(&file)?)?;
    let png = host.snapshot()?.scene.png(8192)?;
    assert!(verify_photo(&file, design.clone(), &asset, &card).is_err());
    assert!(
        verify_photo(&file, design.clone(), &asset, &png)
            .unwrap_err()
            .to_string()
            .contains("没有可见变化")
    );
    design["nodes"]["board"]["fill"] = "#ffffff".into();
    let visible = dir.join("visible.opendesign");
    fs::write(&visible, serde_json::to_vec(&design)?)?;
    host.handle(Command::Import(visible.clone()))?;
    host.handle(Command::Export(visible.clone(), Format::Png))?;
    let png = fs::read(visible.with_extension("png"))?;
    verify_photo(&visible, design, &asset, &png)?;
    drop(host);
    fs::remove_dir_all(dir)?;
    Ok(())
}
