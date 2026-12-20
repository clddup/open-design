use super::repairs::send;
use super::*;

fn page() -> Value {
    tool(
        "create",
        json!({"nodes":[
            {"type":"artboard","id":"home","width":800,"height":600},
            {"type":"frame","id":"nav","parent":"home","x":8,"y":4,"z":2,"width":180,"height":560},
            {"type":"text","id":"tab","parent":"nav","width":120,"height":30,"text":"首页"},
            {"type":"text","id":"old","parent":"home","x":200,"width":480,"height":60,"text":"首页正文"}
        ]}),
    )
}

fn distinct(roots: Value) -> Value {
    tool(
        "create",
        json!({"nodes":[
        {"type":"artboard","id":"orders","x":880,"width":800,"height":600},
        {"type":"text","id":"orders.00001","parent":"orders","x":200,"width":480,"height":60,"text":"订单明细"}
    ],"reuse":{"parent":"orders","roots":roots,"overrides":[{"target":"tab","text":"订单"}]}}),
    )
}

#[test]
fn create_combines_shared_navigation_and_new_content_atomically() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, page());
        send(&listener, distinct(json!(["home"])));
        let board = send(&listener, distinct(json!(["nav", "tab"])));
        let overlap = send(&listener, distinct(json!(["nav"])));
        let created = send(&listener, answer("已创建"));
        (board, overlap, created)
    });
    until(&mut host, |h| !h.running());
    let (board, overlap, ctx) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 2);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for invalid in [board, overlap] {
        assert_eq!(invalid["revision"], 1);
        assert_eq!(invalid["total_nodes"], 4);
        assert_eq!(invalid["last_tool_result"]["committed"], false);
    }
    let result = &ctx["last_tool_result"]["result"];
    assert_eq!(
        result["reuse"],
        json!({"parent":"orders","copied_count":2,"new_count":2})
    );
    assert_eq!(ctx["total_nodes"], 8);
    assert_eq!(ctx["matching_text_boards"], json!([]));
    let map = &result["id_map"];
    let nodes = ctx["nodes"].as_array().unwrap();
    let node = |id: &Value| nodes.iter().find(|n| n["id"] == *id).unwrap();
    let nav = node(&map["nav"]);
    assert_eq!(nav["parent"], "orders");
    assert_eq!(nav["x"], 8.);
    assert_eq!(nav["z"], 2);
    assert_eq!(node(&map["tab"])["parent"], map["nav"]);
    assert_eq!(node(&map["tab"])["content"]["text"], "订单");
    assert_eq!(node(&json!("orders.00001"))["content"]["text"], "订单明细");
    assert_eq!(node(&json!("tab"))["content"]["text"], "首页");
    assert!(map.get("old").is_none());
}

#[test]
fn whole_copy_is_explicit_and_stays_addressable_after_five_searches() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, page());
        let mut args =
            json!({"source":"home","name":"新页面","id":"other","position":{"x":920,"y":0}});
        send(&listener, tool("duplicate", args.clone()));
        args["exact_copy"] = json!(true);
        let stopped = send(&listener, tool("duplicate", args));
        let search = || tool("search_nodes", json!({"root":"other","types":["text"]}));
        let copy = send(&listener, search());
        for _ in 1..5 {
            send(&listener, search());
        }
        let id = &copy["last_tool_result"]["result"]["id_map"]["old"];
        let after = send(
            &listener,
            tool("update", json!({"updates":[{"id":id,"text":"新正文"}]})),
        );
        let edited = send(&listener, answer("已更新"));
        (stopped, copy, after, edited)
    });
    until(&mut host, |h| !h.running());
    let (stopped, copy, after, edited) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 3);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(stopped["revision"], 1);
    assert_eq!(
        stopped["last_tool_result"]["error"]["path"],
        "duplicate.exact_copy"
    );
    assert_eq!(after["matching_text_boards"], json!([["home", "other"]]));
    assert_eq!(
        after["run_progress"]["copy_ids"],
        copy["last_tool_result"]["result"]["id_map"]
    );
    assert!(after["run_progress"]["copy_ids"]["old"].is_string());
    let record = &after["run_progress"]["recent_commits"][1]["copy"];
    assert_eq!(record["source"], "home");
    assert_eq!(record["target"], "other");
    assert_eq!(record["unchanged_content"], true);
    assert_eq!(edited["total_nodes"], 8);
    assert_eq!(edited["matching_text_boards"], json!([]));
    assert!(edited["run_progress"].get("copy_ids").is_none());
}

fn large_page() -> Value {
    let mut nodes = vec![
        json!({"type":"artboard","id":"source","width":1280,"height":900}),
        json!({"type":"frame","id":"body","parent":"source","width":1000,"height":900}),
    ];
    for i in 0..172 {
        nodes.push(
            json!({"type":"rectangle","id":format!("r{i}"),"parent":"body",
            "width":20,"height":20,"x":i%20*30,"y":i/20*30}),
        );
    }
    tool("create", json!({"nodes":nodes}))
}

#[test]
fn two_renamed_copies_of_174_layers_and_over_budget_reuse_leave_no_placeholders() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, large_page());
        let copy = |id: &str| tool("duplicate", json!({"source":"source","id":id,"name":id}));
        send(&listener, copy("first"));
        let first = send(&listener, copy("second"));
        let mut nodes = vec![json!({"type":"artboard","id":"new","width":1280,"height":900})];
        for i in 0..83 {
            nodes.push(json!({"type":"rectangle","id":format!("n{i}"),"parent":"new","width":20,"height":20}));
        }
        let second = send(
            &listener,
            tool(
                "create",
                json!({"nodes":nodes,"reuse":{"parent":"new","roots":["body"]}}),
            ),
        );
        let limit = send(&listener, answer("未写入"));
        (first, second, limit)
    });
    until(&mut host, |h| !h.running());
    let (first, second, limit) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for ctx in [first, second] {
        assert_eq!(
            ctx["last_tool_result"]["error"]["path"],
            "duplicate.exact_copy"
        );
        assert_eq!(ctx["total_nodes"], 174);
    }
    assert_eq!(
        limit["last_tool_result"]["error"]["code"],
        "batch_too_large"
    );
    assert_eq!(limit["total_nodes"], 174);
    assert_eq!(limit["artboards"].as_array().unwrap().len(), 1);
}
