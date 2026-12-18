use application::{Action, Command, Host, Selection};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command as Process, Stdio};
use uuid::Uuid;

struct Client(Child);

impl Client {
    fn new(config: &str) -> Self {
        let settings: Value = serde_json::from_str(config).unwrap();
        let env = &settings["mcpServers"]["opendesign"]["env"];
        let process = Process::new(env!("CARGO_BIN_EXE_od-mcp"))
            .env_clear()
            .envs(
                env.as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k, v.as_str().unwrap())),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut client = Self(process);
        assert!(client.rpc("initialize",json!({"protocolVersion":"2025-11-25"}))["capabilities"]["tools"].is_object());
        let tools = client.rpc("tools/list", json!({}));
        let list = tools["tools"].as_array().unwrap();
        assert_eq!(list.len(), 8);
        assert!(
            list.iter()
                .all(|t| t["annotations"]["readOnlyHint"] == true)
        );
        client
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let stdin = self.0.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
        )
        .unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        BufReader::new(self.0.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let mut response: Value = serde_json::from_str(&line).unwrap();
        assert!(response.get("error").is_none(), "{response}");
        response["result"].take()
    }
    fn call(&mut self, name: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.0.stdin.take();
        assert!(self.0.wait().unwrap().success());
    }
}

fn change(host: &mut Host, ids: Vec<String>, action: Action) {
    let s = host.snapshot().unwrap();
    host.handle(Command::Change(
        Selection {
            base: s.revision,
            design: s.current.design,
            ids,
        },
        action,
    ))
    .unwrap()
}

#[test]
fn scoped_continuous_handoff_over_stdio() {
    let dir = std::env::temp_dir().join(format!("od-read-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    change(&mut host, vec![], Action::Artboard);
    change(&mut host, vec![], Action::Artboard);
    let snapshot = host.snapshot().unwrap();
    let id = snapshot.current.design;
    let first = snapshot.scene.hit((40., 40.)).unwrap().to_string();
    let second = snapshot.scene.hit((1100., 40.)).unwrap().to_string();
    change(
        &mut host,
        vec![second.clone()],
        Action::AddText("unshared".into()),
    );
    host.handle(Command::Grant {
        design: id.clone(),
        client: "local".into(),
        board: Some(first.clone()),
    })
    .unwrap();
    let access = host.snapshot().unwrap().grants.remove(0);
    let mut client = Client::new(&access.configuration().unwrap());
    let args = verify_scope(&mut client, &id);
    change(
        &mut host,
        vec![first],
        Action::AddText("new version".into()),
    );
    verify_updates(&mut client, &id, &args);
    verify_denials(&mut client, &id, &second);
    assert!(access.seconds_since_access().is_some());
    host.handle(Command::Revoke(access.id)).unwrap();
    assert_eq!(client.call("get_design", args)["isError"], true);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

fn verify_scope(client: &mut Client, id: &str) -> Value {
    let list = client.call("list_designs", json!({}));
    assert_eq!(list["structuredContent"]["designs"][0]["design_id"], id);
    let args = json!({"design_id":id,"revision":3});
    let data = client.call("get_nodes", args.clone());
    assert_eq!(
        data["structuredContent"]["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!data.to_string().contains("unshared"));
    assert_eq!(
        client.call("get_preview", args.clone())["content"][0]["type"],
        "image"
    );
    args
}
fn verify_updates(client: &mut Client, id: &str, args: &Value) {
    assert!(
        !client
            .call("get_nodes", args.clone())
            .to_string()
            .contains("new version")
    );
    assert_eq!(
        client.call("get_design", json!({"design_id":id}))["structuredContent"]["revision"],
        4
    );
    assert!(
        client
            .call("get_nodes", json!({"design_id":id,"revision":4}))
            .to_string()
            .contains("new version")
    );
    let diff = client.call(
        "get_changes",
        json!({"design_id":id,"since":3,"revision":4}),
    );
    assert_eq!(
        diff["structuredContent"]["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
fn verify_denials(client: &mut Client, id: &str, second: &str) {
    for (tool, input) in [
        (
            "get_preview",
            json!({"design_id":id,"revision":4,"artboard":second}),
        ),
        (
            "get_nodes",
            json!({"design_id":id,"revision":3,"ids":[second]}),
        ),
        ("get_design", json!({"design_id":id,"revision":2})),
        ("get_nodes", json!({"design_id":"other","revision":4})),
        (
            "get_nodes",
            json!({"design_id":id,"revision":3,"filePath":"untrusted"}),
        ),
        ("apply", json!({})),
    ] {
        assert_eq!(client.call(tool, input)["isError"], true);
    }
}

#[test]
fn scoped_components_reveal_resolved_geometry_not_private_definitions() {
    let dir = std::env::temp_dir().join(format!("od-links-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    let file = dir.join("buttons.opendesign");
    std::fs::write(
        &file,
        include_bytes!("../../../tests/fixtures/reusable.json"),
    )
    .unwrap();
    host.handle(Command::Import(file)).unwrap();
    let id = host.snapshot().unwrap().current.design;
    host.handle(Command::Grant {
        design: id.clone(),
        board: Some("screen".into()),
        client: "local".into(),
    })
    .unwrap();
    let access = host.snapshot().unwrap().grants.remove(0);
    let mut client = Client::new(&access.configuration().unwrap());
    let args = json!({"design_id":id,"revision":1});
    verify_resolved(&mut client, &args);
    let before = client.call("get_preview", args.clone());
    assert_eq!(before["content"][0]["type"], "image");
    change(&mut host, vec!["ink".into()], Action::Scale(1.5));
    let current = json!({"design_id":id,"revision":2});
    let changes = client.call(
        "get_changes",
        json!({"design_id":id,"since":1,"revision":2}),
    );
    assert_eq!(
        changes["structuredContent"]["data"]["items"],
        json!([{"changed":"primary/label"},{"changed":"secondary/label"}])
    );
    let after = client.call("get_preview", current);
    assert_eq!(after["content"][0]["type"], "image");
    assert_ne!(before, after);
    assert_eq!(before, client.call("get_preview", args));
    change(&mut host, vec!["button".into()], Action::Copy);
    assert_eq!(
        client.call(
            "get_changes",
            json!({"design_id":id,"since":2,"revision":3})
        )["structuredContent"]["data"]["items"],
        json!([])
    );
    host.handle(Command::Revoke(access.id)).unwrap();
    drop(client);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

fn verify_resolved(client: &mut Client, args: &Value) {
    let all = client.call("get_nodes", args.clone());
    assert!(!all.to_string().contains("private"));
    let items = all["structuredContent"]["data"]["items"]
        .as_array()
        .unwrap();
    assert_eq!(items.len(), 7);
    let label = items.iter().find(|v| v["id"] == "primary/label").unwrap();
    assert_eq!(label["content"]["text"], "立即开始");
    assert_eq!(label["width"], 292.);
    assert_eq!(label["fill"], "#ffffff");
    let links = client.call("get_components", args.clone());
    let items = links["structuredContent"]["data"]["items"]
        .as_array()
        .unwrap();
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|n| n["kind"] == "instance" && n["component"] == "button")
    );
    let mut selected = args.clone();
    selected["ids"] = json!(["primary/label"]);
    let styles = client.call("get_styles", selected.clone());
    assert_eq!(
        styles["structuredContent"]["data"]["items"][0]["text"]["size"],
        18.
    );
    assert_eq!(
        styles["structuredContent"]["data"]["items"][0]["tokens"]["color_from"],
        "ink"
    );
    let metrics = &styles["structuredContent"]["data"]["items"][0]["text"]["metrics"];
    assert_eq!(metrics["lines"], 1);
    assert!(metrics["first_baseline"].as_f64().unwrap() > 0.);
    assert!(!styles.to_string().contains("private"));
    for hidden in ["button", "ink", "label", "kit"] {
        selected["ids"] = json!([hidden]);
        for name in ["get_nodes", "get_styles"] {
            assert_eq!(client.call(name, selected.clone())["isError"], true);
        }
    }
}

#[test]
fn app_toggle_follows_only_the_active_design_until_disabled() {
    let dir = std::env::temp_dir().join(format!("od-active-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    host.handle(Command::Mcp(true)).unwrap();
    host.handle(Command::Mcp(true)).unwrap();
    let mut snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.grants.len(), 1);
    let first = snapshot.current.design;
    let connection = snapshot.grants.remove(0);
    let mut client = Client::new(&connection.configuration().unwrap());
    change(&mut host, vec![], Action::Artboard);
    assert_eq!(
        client.call("list_designs", json!({}))["structuredContent"]["designs"][0]["design_id"],
        first
    );
    host.handle(Command::New { reuse: false }).unwrap();
    let second = host.snapshot().unwrap().current.design;
    assert_ne!(second, first);
    assert_eq!(
        client.call("list_designs", json!({}))["structuredContent"]["designs"][0]["design_id"],
        second
    );
    assert_eq!(
        client.call("get_design", json!({"design_id":first}))["isError"],
        true
    );
    host.handle(Command::Mcp(false)).unwrap();
    assert_eq!(client.call("list_designs", json!({}))["isError"], true);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

fn read_pages(client: &mut Client, name: &str, id: &str, revision: u64) -> Vec<Value> {
    let mut items = vec![];
    loop {
        let reply = client.call(
            name,
            json!({"design_id":id,"revision":revision,"offset":items.len()}),
        );
        let content = &reply["structuredContent"];
        assert_eq!(content["revision"], revision, "{name}");
        assert_eq!(content["design_id"], id);
        let data = &content["data"];
        let page = data["items"].as_array().unwrap();
        assert!(page.len() <= 64);
        items.extend(page.iter().cloned());
        if data["next_offset"].is_null() {
            return items;
        }
        assert!(!page.is_empty());
        assert_eq!(data["next_offset"], items.len());
    }
}

fn check_typography(styles: &[Value], view: &application::Snapshot) {
    let mut checked = 0;
    for style in styles.iter().filter(|s| s.get("text").is_some()) {
        let id = style["id"].as_str().unwrap();
        let measured = view.scene.text_metrics(id).unwrap();
        let published = &style["text"]["metrics"];
        assert_eq!(published["lines"], measured.lines, "{id}");
        assert_eq!(
            published["first_baseline"].as_f64().map(|v| v as f32),
            measured.first_baseline,
            "{id}"
        );
        for (key, expected) in [
            ("paint_offset", measured.paint_offset.as_slice()),
            ("ink_xywh", measured.ink_xywh.as_slice()),
        ] {
            for (i, v) in expected.iter().enumerate() {
                let actual = published[key][i].as_f64().unwrap();
                assert!(
                    (actual - f64::from(*v)).abs() < 0.01,
                    "{id} {key}: {actual} != {v}"
                );
            }
        }
        checked += 1;
    }
    assert!(checked > 10);
}

#[test]
fn web_design_handoff_captures_one_complete_revision() {
    let dir = std::env::temp_dir().join(format!("od-page-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    let file = dir.join("folio.opendesign");
    std::fs::write(&file, include_bytes!("../../../tests/fixtures/folio.json")).unwrap();
    host.handle(Command::Import(file)).unwrap();
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    assert!(
        view.scene.text_overflow().is_empty(),
        "{:?}",
        view.scene.text_overflow()
    );
    let coverage = view.scene.text_coverage();
    assert!(coverage.checked > 0 && !coverage.limited);
    assert!(coverage.covered_by.is_empty(), "{:?}", coverage.covered_by);
    let mut client = Client::new(&view.grants[0].configuration().unwrap());
    let list = client.call("list_designs", json!({}));
    let id = list["structuredContent"]["designs"][0]["design_id"]
        .as_str()
        .unwrap();
    let reply = client.call("get_design", json!({"design_id":id}));
    let design = &reply["structuredContent"];
    let revision = design["revision"].as_u64().unwrap();
    let nodes = read_pages(&mut client, "get_nodes", id, revision);
    let styles = read_pages(&mut client, "get_styles", id, revision);
    let components = read_pages(&mut client, "get_components", id, revision);
    assert!(nodes.len() > 64);
    assert_eq!(nodes.len(), styles.len());
    check_typography(&styles, &view);
    assert_eq!(design["data"]["count"], nodes.len());
    assert_eq!(components.len(), 3);
    let preview = client.call("get_preview", json!({"design_id":id,"revision":revision}));
    let png = &preview["content"][0]["data"];
    assert!(png.as_str().unwrap().starts_with("iVBOR"));
    if let Some(output) = std::env::var_os("OD_HANDOFF_CAPTURE") {
        let data = json!({"design":design,"nodes":nodes,"styles":styles,"components":components,"png":png});
        let mut out = std::fs::File::create_new(output).unwrap();
        serde_json::to_writer(&mut out, &data).unwrap();
    }
    host.handle(Command::Mcp(false)).unwrap();
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clients_only_observe_drag_on_release() {
    let dir = std::env::temp_dir().join(format!("od-drag-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    change(&mut host, vec![], Action::Artboard);
    change(&mut host, vec![], Action::AddText("Title".into()));
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    let mut client = Client::new(&view.grants[0].configuration().unwrap());
    let id = &view.current.design;
    let ids = vec![view.scene.hit((30., 30.)).unwrap().to_string()];
    let args = json!({"design_id":id,"revision":2});
    let png = |c: &mut Client, a: Value| {
        c.call("get_preview", a)["content"][0]["data"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let before = png(&mut client, args.clone());
    let pick = Selection {
        base: 2,
        design: id.clone(),
        ids: ids.clone(),
    };
    let (reply, rx) = std::sync::mpsc::channel();
    host.handle(Command::PreviewMove(pick, (0., 160.), reply))
        .unwrap();
    let draft = rx.recv().unwrap().unwrap();
    assert_eq!(draft.hit((30., 190.)), Some(ids[0].as_str()));
    let latest = |c: &mut Client| {
        c.call("get_design", json!({"design_id": id}))["structuredContent"]["revision"].clone()
    };
    assert_eq!(latest(&mut client), 2);
    assert_eq!(png(&mut client, args.clone()), before);
    let next = json!({"design_id":id,"revision":3});
    assert_eq!(client.call("get_nodes", next.clone())["isError"], true);
    change(&mut host, ids, Action::Move(0., 160.));
    assert_eq!(latest(&mut client), 3);
    assert_ne!(png(&mut client, next), before);
    assert_eq!(png(&mut client, args), before);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn radial_gradient_survives_package_restart_and_stdio() {
    use application::Format;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = std::env::temp_dir().join(format!("od-gradient-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    let file = dir.join("glow.opendesign");
    let gradient = json!({"kind":"radial","center":[0.5,0.25],"radii":[0.5,0.5],
        "stops":[{"offset":0.5,"color":"#aabbcc80"},{"offset":1.0,"color":"#aabbcc00"}]});
    let design = json!({"format":"opendesign","version":1,"assets":{},"nodes":{
        "glow":{"id":"glow","name":"Glow","x":0,"y":0,"width":240,"height":96,"z":0,
        "fill":"#aabbcc","content":{"kind":"artboard"},"appearance":{"gradient":gradient}}
    }});
    std::fs::write(&file, design.to_string()).unwrap();
    host.handle(Command::Import(file)).unwrap();
    let copy = dir.join("copy.opendesign");
    host.handle(Command::Export(copy.clone(), Format::Design))
        .unwrap();
    let original = host.snapshot().unwrap().scene.png(240).unwrap();
    host.handle(Command::Import(copy)).unwrap();
    drop(host);

    let mut host = Host::open(&dir).unwrap();
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    assert_eq!(view.scene.png(240).unwrap(), original);
    let mut client = Client::new(&view.grants[0].configuration().unwrap());
    let args = json!({"design_id":view.current.design,"revision":view.revision});
    for method in ["get_styles", "get_nodes"] {
        let response = client.call(method, args.clone());
        let item = &response["structuredContent"]["data"]["items"][0];
        assert_eq!(item["appearance"]["gradient"], gradient);
        assert_eq!(item["fill"], "#aabbcc");
    }
    let preview = client.call("get_preview", args);
    assert_eq!(preview["content"][0]["type"], "image");
    assert_eq!(preview["content"][0]["data"], STANDARD.encode(&original));
    host.handle(Command::Mcp(false)).unwrap();
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[path = "handoff/crop.rs"]
mod crop;
