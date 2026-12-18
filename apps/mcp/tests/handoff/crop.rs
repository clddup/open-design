use super::*;
use application::{Format, Reference};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::Path;

#[path = "large.rs"]
mod large;

fn artwork(host: &mut Host, dir: &Path) -> Value {
    change(host, vec![], Action::Artboard);
    change(host, vec![], Action::AddText("Cover".into()));
    let s = host.snapshot().unwrap();
    let image = s.scene.png(320).unwrap();
    host.handle(Command::Reference(
        s.current.id,
        Reference::Clipboard(image),
    ))
    .unwrap();
    let digest = host.snapshot().unwrap().attachments[0].digest.clone();
    change(host, vec![], Action::Image(digest));
    let path = dir.join("base.opendesign");
    host.handle(Command::Export(path.clone(), Format::Design))
        .unwrap();
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn import_crop(host: &mut Host, dir: &Path, mut package: Value) -> (String, Value) {
    let (id, photo) = package["nodes"]
        .as_object_mut()
        .unwrap()
        .iter_mut()
        .find(|(_, n)| n["content"]["kind"] == "image")
        .unwrap();
    let id = id.clone();
    photo["content"]["fit"] = json!("contain");
    photo["content"]["crop"] = json!({"left":0.0,"top":0.0,"right":0.25,"bottom":0.25});
    let content = photo["content"].clone();
    let file = dir.join("poster.opendesign");
    std::fs::write(&file, package.to_string()).unwrap();
    host.handle(Command::Import(file)).unwrap();
    (id, content)
}

fn replace_and_undo(host: &mut Host, id: &str, original: &Value, dir: &Path) {
    let s = host.snapshot().unwrap();
    let png = s.scene.png(64).unwrap();
    host.handle(Command::Reference(s.current.id, Reference::Clipboard(png)))
        .unwrap();
    let digest = host.snapshot().unwrap().attachments[0].digest.clone();
    change(host, vec![id.into()], Action::Image(digest.clone()));
    let path = dir.join("replaced.opendesign");
    host.handle(Command::Export(path.clone(), Format::Design))
        .unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let updated = &saved["nodes"][id]["content"];
    assert_eq!(updated["asset"], digest);
    assert_ne!(updated["asset"], original["asset"]);
    assert_eq!(updated["fit"], original["fit"]);
    assert_eq!(updated["crop"], original["crop"]);
    host.handle(Command::Undo).unwrap();
    assert_eq!(
        host.snapshot().unwrap().scene.png(960).unwrap(),
        s.scene.png(960).unwrap()
    );
}

#[test]
fn cropping_keeps_the_asset_and_exposes_the_same_frame_through_stdio() {
    let dir = std::env::temp_dir().join(format!("od-photo-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    let package = artwork(&mut host, &dir);
    let original = host.snapshot().unwrap().scene.png(960).unwrap();
    let (id, content) = import_crop(&mut host, &dir, package.clone());
    let cropped = host.snapshot().unwrap().scene.png(960).unwrap();
    assert_ne!(cropped, original);
    replace_and_undo(&mut host, &id, &content, &dir);
    drop(host);

    let mut host = Host::open(&dir).unwrap();
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    let mut client = Client::new(&view.grants[0].configuration().unwrap());
    let mut args = json!({"design_id":view.current.design,"revision":view.revision});
    let preview = client.call("get_preview", args.clone());
    assert_eq!(preview["content"][0]["data"], STANDARD.encode(cropped));
    let nodes = client.call("get_nodes", args.clone());
    let item = nodes["structuredContent"]["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap();
    assert_eq!(item["content"], content);
    args["id"] = content["asset"].clone();
    let asset = client.call("get_asset", args.clone());
    assert_eq!(
        asset["content"][0]["data"],
        package["assets"][content["asset"].as_str().unwrap()]
    );
    args["offset"] = json!(0);
    let page = client.call("get_asset", args);
    assert_eq!(
        page["structuredContent"]["data"],
        asset["content"][0]["data"]
    );
    assert!(page["structuredContent"]["next_offset"].is_null());
    host.handle(Command::Mcp(false)).unwrap();
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}
