use super::*;
use serde_json::json;

pub(super) fn check(file: &Path, design: Value, state: &Snapshot) -> Result<()> {
    let png = fs::read(file.with_extension("png"))?;
    ensure!(png == state.scene.png(8192)?, "标志 PNG 与验收版本不一致");
    ensure!(
        fs::read_to_string(file.with_extension("svg"))?.contains("<path"),
        "SVG 缺少矢量路径"
    );
    let dir = file.with_extension("path-check");
    fs::create_dir(&dir)?;
    let result = compare(&dir, file, design, &png);
    fs::remove_dir_all(dir)?;
    result
}

fn compare(dir: &Path, file: &Path, mut design: Value, png: &[u8]) -> Result<()> {
    let mut host = Host::open(dir)?;
    host.handle(Command::Import(file.into()))?;
    let original = host.snapshot()?;
    ensure!(
        original.scene.png(8192)? == png,
        "标志重开后与导出像素不一致"
    );
    let board = [original
        .scene
        .board_id(0)
        .context("缺少标志画板")?
        .to_owned()];
    // Move only the path geometry outside its local clip (including stroke).
    // Removing a child could move the wordmark and give a false positive.
    for node in design["nodes"]
        .as_object_mut()
        .context("缺少节点")?
        .values_mut()
    {
        if node["content"]["kind"] == "path" {
            node["content"] = json!({"kind":"path","d":"M-1024 -1024h1"});
        }
    }
    let control = dir.join("control.opendesign");
    fs::write(&control, serde_json::to_vec(&design)?)?;
    host.handle(Command::Import(control))?;
    let changed = host.snapshot()?;
    ensure!(changed.scene.png(8192)? != png, "标志路径没有可见贡献");
    ensure!(
        changed.scene.logo_proof(&board)? != original.scene.logo_proof(&board)?,
        "标志路径在全部小尺寸下消失"
    );
    host.handle(Command::Export(
        file.with_extension("control.svg"),
        Format::Svg,
    ))?;
    host.handle(Command::Export(
        file.with_extension("control.png"),
        Format::Png,
    ))?;
    Ok(())
}

fn package(covered: bool) -> Value {
    json!({"format":"opendesign","version":1,"assets":{},"nodes":{
        "board":{"id":"board","name":"Logo","width":256,"height":128,
            "x":-60,"y":30,"fill":"#ffffff","z":0,"content":{"kind":"artboard"}},
        "mark":{"id":"mark","name":"Mark","parent":"board","width":88,"height":88,
            "x":12,"y":20,"fill":"#b05d38","z":0,
            "content":{"kind":"path","d":"M4 80V8L44 48L84 8V80H68V47L44 71L20 47V80Z"}},
        "cover":{"id":"cover","name":"Cover","parent":"board","width":88,"height":88,
            "x":if covered {12} else {256},"y":20,"fill":"#ffffff","z":1,
            "content":{"kind":"rectangle"}},
        "word":{"id":"word","name":"Wordmark","parent":"board","width":140,"height":48,
            "x":108,"y":46,"fill":"#402112","z":2,
            "content":{"kind":"text","text":"Morrow","size":28}}
    }})
}

#[test]
fn logo_requires_more_than_an_outlined_wordmark_and_a_covered_path() -> Result<()> {
    let dir = env::temp_dir().join(format!("od-logo-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir)?;
    let case = logo_case();
    for covered in [false, true] {
        let file = dir.join(if covered {
            "covered.opendesign"
        } else {
            "visible.opendesign"
        });
        fs::write(&file, serde_json::to_vec(&package(covered))?)?;
        host.handle(Command::Import(file.clone()))?;
        for format in [Format::Png, Format::Svg] {
            host.handle(Command::Export(file.clone(), format))?;
        }
        let result = check_objects(&file, &case, case.title, &host.snapshot()?);
        if covered {
            assert!(result.unwrap_err().to_string().contains("路径没有可见贡献"));
        } else {
            assert_eq!(result?, "word");
            if let Some(dir) = env::var_os("OD_LAYOUT_CAPTURES") {
                fs::create_dir_all(&dir)?;
                for ext in ["png", "svg", "control.svg", "control.png"] {
                    fs::copy(
                        file.with_extension(ext),
                        Path::new(&dir).join(format!("logo.{ext}")),
                    )?;
                }
            }
        }
    }
    drop(host);
    fs::remove_dir_all(dir)?;
    Ok(())
}
