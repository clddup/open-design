use super::*;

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

fn setup() -> (std::path::PathBuf, Host, Client) {
    let dir = std::env::temp_dir().join(format!("od-workspace-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    host.handle(Command::Mcp(true)).unwrap();
    let access = host.snapshot().unwrap().grants.remove(0);
    let client = Client::new(&access.configuration().unwrap());
    (dir, host, client)
}

pub(super) fn verify_selection_pages(
    client: &mut Client,
    id: &str,
    revision: u64,
    nodes: &[Value],
) {
    let ids: Vec<_> = nodes.iter().map(|n| &n["id"]).collect();
    let mut args = json!({"design_id":id,"revision":revision,"ids":ids});
    let mut offset = 0;
    loop {
        let data = client.call("get_nodes", args.clone());
        let page = &data["structuredContent"]["data"];
        let items = page["items"].as_array().unwrap();
        assert!(!items.is_empty());
        assert_eq!(&nodes[offset..offset + items.len()], items);
        offset += items.len();
        if page["next_offset"].is_null() {
            assert_eq!(offset, nodes.len());
            break;
        }
        assert_eq!(page["next_offset"], offset);
        args["offset"] = page["next_offset"].clone();
    }
}

#[test]
fn web_handoff_keeps_reference_dimensions_without_prescribing_a_fixed_page() {
    let (dir, mut host, mut client) = setup();
    let mut fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/reusable.json")).unwrap();
    fixture["nodes"]["screen"]["width"] = json!(1440);
    fixture["nodes"]["screen"]["height"] = json!(900);
    let file = dir.join("web.opendesign");
    std::fs::write(&file, serde_json::to_vec(&fixture).unwrap()).unwrap();
    host.handle(Command::Import(file)).unwrap();
    let result = client.call("get_design", json!({}));
    let payload = &result["structuredContent"];
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&text, payload);
    let data = &payload["data"];
    let board = data["artboards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == "screen")
        .unwrap();
    assert_eq!(board["width"].as_f64(), Some(1440.));
    assert_eq!(board["height"].as_f64(), Some(900.));
    let guidance = data["web_guidance"].as_str().unwrap();
    let prompt = application::design_prompt(payload["design_id"].as_str().unwrap());
    assert!(prompt.contains(guidance));
    for rule in [
        "网页",
        "明确要求固定尺寸",
        "响应式",
        "等比缩放",
        "禁止滚动",
        "窄屏",
    ] {
        assert!(guidance.contains(rule), "missing {rule}");
    }
    assert!(!guidance.contains("1440"));
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_preference_does_not_enable_sharing_or_prevent_recovery() {
    let dir = std::env::temp_dir().join(format!("od-pref-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("mcp.json"), b"{}").unwrap();
    let mut host = Host::open(&dir).unwrap();
    let view = host.snapshot().unwrap();
    assert!(view.grants.is_empty());
    assert!(view.mcp_error.is_some());
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    assert!(!view.grants[0].all_designs);
    assert!(view.mcp_error.is_none());
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

fn rename(host: &mut Host, title: &str) {
    let mut c = host.snapshot().unwrap().current;
    c.title = title.into();
    host.handle(Command::Properties(c)).unwrap();
}

#[test]
fn one_stdio_client_survives_restarts_but_not_disabled_service() {
    let (dir, mut host, mut client) = setup();
    change(&mut host, vec![], Action::Artboard);
    host.handle(Command::McpAll(true)).unwrap();
    let original = host.snapshot().unwrap().grants.remove(0);
    let prompt = original.setup_prompt().unwrap();
    assert!(prompt.contains("OD_MCP_ENDPOINT"));
    assert!(!prompt.contains("OD_MCP_CAPABILITY") && !prompt.contains("OD_MCP_PORT"));
    assert!(application::design_prompt(&original.design).contains(&original.design));
    assert!(
        client.call("get_design", json!({}))["structuredContent"]["design_id"] == original.design
    );
    drop(host);
    assert_eq!(client.call("list_designs", json!({}))["isError"], true);
    let mut host = Host::open(&dir).unwrap();
    let restored = host.snapshot().unwrap().grants.remove(0);
    assert!(restored.all_designs);
    assert_ne!(restored.id, original.id);
    assert_eq!(
        restored.configuration().unwrap(),
        original.configuration().unwrap()
    );
    let data = client.call("get_design", json!({"design_id":original.design}));
    assert_eq!(data["structuredContent"]["revision"], 1);
    assert_eq!(
        client.call(
            "get_design",
            json!({"design_id":original.design,"revision":0})
        )["isError"],
        true
    );
    host.handle(Command::Mcp(false)).unwrap();
    assert_eq!(client.call("list_designs", json!({}))["isError"], true);
    drop(host);
    let mut host = Host::open(&dir).unwrap();
    assert!(host.snapshot().unwrap().grants.is_empty());
    host.handle(Command::Mcp(true)).unwrap();
    assert_eq!(
        client.call("list_designs", json!({}))["structuredContent"]["scope"],
        "current"
    );
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn workspace_resolves_design_session_and_unique_title_without_mixing_boards() {
    let (dir, mut host, mut client) = setup();
    let file = dir.join("登录与注册.opendesign");
    std::fs::write(
        &file,
        include_bytes!("../../../../tests/fixtures/reusable.json"),
    )
    .unwrap();
    host.handle(Command::Import(file)).unwrap();
    rename(&mut host, "登录与注册");
    let first = host.snapshot().unwrap().current;
    host.handle(Command::New { reuse: false }).unwrap();
    rename(&mut host, "另一份设计");
    let second = host.snapshot().unwrap().current;
    let query = json!({"query":"登录"});
    assert_eq!(
        client.call("list_designs", query.clone())["structuredContent"]["designs"],
        json!([])
    );
    host.handle(Command::McpAll(true)).unwrap();
    let list = client.call("list_designs", query);
    let item = &list["structuredContent"]["designs"][0];
    assert_eq!(item["name"], first.title);
    assert_eq!(item["session_id"], first.id);
    assert_eq!(item["design_id"], first.design);
    assert_eq!(item["active"], false);
    verify_selectors(&mut client, &first.title, &first.design, &first.id);
    assert_eq!(
        client.call("get_design", json!({}))["structuredContent"]["design_id"],
        second.design
    );
    verify_board(&mut client, &first.design);
    host.handle(Command::Switch(first.id.clone())).unwrap();
    assert_eq!(
        client.call("get_design", json!({"design_id":second.design}))["structuredContent"]["design_id"],
        second.design
    );
    host.handle(Command::McpAll(false)).unwrap();
    assert_eq!(
        client.call("get_design", json!({"design_id":second.design}))["isError"],
        true
    );
    verify_board(&mut client, &first.design);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

fn verify_selectors(client: &mut Client, title: &str, design: &str, id: &str) {
    for selector in [title, design, id] {
        let result = client.call("get_design", json!({"design_id":selector}));
        assert_eq!(result["structuredContent"]["design_id"], design);
        assert_eq!(
            result["structuredContent"]["data"]["artboards"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}

fn verify_board(client: &mut Client, id: &str) {
    let args = json!({"design_id":id,"revision":1,"artboard":"Public"});
    let nodes = client.call("get_nodes", args.clone());
    let items = nodes["structuredContent"]["data"]["items"]
        .as_array()
        .unwrap();
    assert_eq!(items.len(), 7);
    assert!(items.iter().any(|n| n["content"]["text"] == "立即开始"));
    assert!(!nodes.to_string().contains("private"));
    let styles = client.call("get_styles", args.clone());
    assert_eq!(
        styles["structuredContent"]["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    let preview = client.call("get_preview", args);
    assert_eq!(preview["content"][0]["type"], "image");
    assert_eq!(
        preview,
        client.call(
            "get_preview",
            json!({"design_id":id,"revision":1,"artboard":"screen"})
        )
    );
}

#[test]
fn shared_canvas_aliases_are_deduplicated_and_ambiguous_titles_fail_closed() {
    let (dir, mut host, mut client) = setup();
    host.handle(Command::McpAll(true)).unwrap();
    let first = host.snapshot().unwrap().current;
    rename(&mut host, "页面");
    host.handle(Command::New { reuse: true }).unwrap();
    rename(&mut host, "共享别名");
    let list = client.call("list_designs", json!({}));
    assert_eq!(
        list["structuredContent"]["designs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for title in ["页面", "共享别名"] {
        assert_eq!(
            client.call("get_design", json!({"design_id":title}))["structuredContent"]["design_id"],
            first.design
        );
    }
    host.handle(Command::New { reuse: false }).unwrap();
    rename(&mut host, "页面");
    let bad = client.call("get_design", json!({"design_id":"页面"}));
    assert_eq!(bad["isError"], true);
    assert!(bad.to_string().contains("ambiguous_design"));
    let current = host.snapshot().unwrap().current;
    host.handle(Command::Delete(current.id)).unwrap();
    host.handle(Command::New { reuse: false }).unwrap();
    rename(&mut host, &current.design);
    assert_eq!(
        client.call("get_design", json!({"design_id":current.design}))["isError"],
        true
    );
    assert_eq!(
        client.call("get_design", json!({"design_id":"页面"}))["structuredContent"]["design_id"],
        first.design
    );
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}
