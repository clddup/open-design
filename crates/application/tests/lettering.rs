use anyhow::Result;
use application::{Action, Command, Format, Host, Selection};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn edit(host: &mut Host, root: &Path, text: &str) -> Result<Vec<(u64, u64)>> {
    let s = host.snapshot()?;
    host.dispatch(
        s.target(),
        Command::Change(
            Selection {
                design: s.current.design,
                base: s.revision,
                ids: vec!["ink".into()],
            },
            Action::Text(text.into()),
        ),
    )?;
    let file = root.join(format!("{}.opendesign", s.revision));
    host.handle(Command::Export(file.clone(), Format::Design))?;
    let package: Value = serde_json::from_slice(&fs::read(file)?)?;
    let content = &package["nodes"]["ink"]["content"];
    assert_eq!(content["text"], text);
    let ranges = content["typography"]["spans"].as_array().unwrap();
    if let [first, second] = ranges.as_slice() {
        assert_eq!(first["color"], "#ac1b45");
        assert_eq!(first["size"].as_f64(), Some(21.));
        assert_eq!(second["color"], "#006bcc");
        assert_eq!(second["weight"], 800);
    }
    Ok(ranges
        .iter()
        .map(|s| (s["start"].as_u64().unwrap(), s["end"].as_u64().unwrap()))
        .collect())
}

#[test]
fn editing_a_title_keeps_inline_styles_on_unaffected_text() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut host = Host::open(root)?;
    let path = root.join("rich.opendesign");
    let mut fixture: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/reusable.json"))?;
    let ink = &mut fixture["nodes"]["ink"]["content"];
    ink["text"] = json!("A晨光B蓝天C");
    ink["typography"]["spans"] = json!([
        {"start":1,"end":3,"color":"#ac1b45","size":21},
        {"start":4,"end":6,"color":"#006bcc","weight":800}
    ]);
    fs::write(&path, serde_json::to_vec(&fixture)?)?;
    host.handle(Command::Import(path))?;
    let before = host.snapshot()?.scene.png(900)?;
    assert_eq!(edit(&mut host, root, "🌙A晨光B蓝天C")?, [(2, 4), (5, 7)]);
    host.handle(Command::Undo)?;
    assert_eq!(host.snapshot()?.scene.png(900)?, before);
    host.handle(Command::Redo)?;
    for (value, ranges) in [
        ("🌙A晨曦微光B蓝天C", [(2, 6), (7, 9)]),
        ("🌙A未来B蓝天C", [(2, 4), (5, 7)]),
        ("🌙A未来B蓝天✨C", [(2, 4), (5, 7)]),
        ("🌙A未·天✨C", [(2, 3), (4, 5)]),
    ] {
        assert_eq!(edit(&mut host, root, value)?, ranges);
    }
    drop(host);
    let mut reopened = Host::open(root)?;
    assert_eq!(reopened.snapshot()?.scene.text("ink"), Some("🌙A未·天✨C"));
    assert_eq!(edit(&mut reopened, root, "🌙A未天✨C")?, [(2, 3), (3, 4)]);
    assert_eq!(edit(&mut reopened, root, "🌙A未·天✨C")?, [(2, 3), (4, 5)]);
    assert!(edit(&mut reopened, root, "全新标题")?.is_empty());
    Ok(())
}
