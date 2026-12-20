use super::*;
#[path = "repairs/parameters.rs"]
mod parameters;

pub(super) fn fixture_node(mut node: Value) -> Value {
    let mut content = node.as_object_mut().unwrap().remove("content").unwrap();
    let fields = content.as_object_mut().unwrap();
    node["type"] = fields.remove("kind").unwrap();
    node.as_object_mut().unwrap().append(fields);
    node
}

pub(super) fn recolor(color: &str) -> Value {
    tool(
        "update",
        json!({"label":"画板配色","updates":[{"id":"card","fill":color}]}),
    )
}

fn group(calls: Vec<Value>) -> Value {
    let calls: Vec<_> = calls
        .into_iter()
        .enumerate()
        .map(|(i, mut event)| {
            let mut call = event["choices"][0]["delta"]["tool_calls"][0].take();
            call["index"] = json!(i);
            call["id"] = json!(format!("call-{i}"));
            call
        })
        .collect();
    json!({"choices":[{"delta":{"tool_calls":calls},"finish_reason":"tool_calls"}]})
}

#[test]
fn mixed_group_is_rejected_before_any_partial_write() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![group(vec![edit("#123456"), tool("get_canvas", json!({}))])],
        );
        let (stream, retry) = author_request(&listener);
        assert_eq!(retry["revision"], 0);
        serve(stream, vec![edit("#123456")]);
        let (stream, next) = author_request(&listener);
        assert_eq!(next["revision"], 1);
        serve(stream, vec![answer("已创建画板")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

pub(super) fn send(listener: &TcpListener, event: Value) -> Value {
    let (stream, context) = author_request(listener);
    serve(stream, vec![event]);
    context
}

#[test]
fn grouped_reads_keep_order_revision_and_individual_preview_numbers() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, edit("#123456"));
        send(
            &listener,
            group(vec![
                tool("get_canvas", json!({})),
                tool("get_tree", json!({"root":"card"})),
                tool("search_icons", json!({"query":"security"})),
                tool("preview", json!({"id":"card"})),
                tool("preview", json!({"artboard":"card","region":[0,0,100,100]})),
                tool("get_resources", json!({"kind":"colors"})),
                tool("inspect", json!({"ids":[]})),
                tool("guidance", json!({"domain":"web","topic":"forms"})),
            ]),
        );
        let (stream, body) = review::next_request(&listener);
        serve(stream, vec![answer("已核对")]);
        body
    });
    until(&mut host, |h| !h.running());
    let body = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let results = &chat_context(&body)["tool_results"];
    for i in 0..8 {
        assert_eq!(results[i]["index"], i);
        assert_eq!(results[i]["revision"], 1);
        assert_eq!(results[i]["ok"], i != 6);
    }
    assert_eq!(results[0]["result"]["artboards"][0]["node_count"], 1);
    assert_eq!(results[1]["result"]["items"][0]["id"], "card");
    assert!(
        results[2]["result"]["items"]
            .as_array()
            .unwrap()
            .contains(&json!("lock"))
    );
    assert_eq!(results[3]["result"]["image_number"], 2);
    assert_eq!(results[4]["result"]["image_number"], 3);
    assert_ne!(review::image(&body, 2), review::image(&body, 3));
    assert_eq!(results[5]["result"]["items"][0]["fill"], "#123456");
    assert!(
        results[7]["result"]["guidance"]
            .as_str()
            .unwrap()
            .contains("forms")
    );
}

#[test]
fn repeated_and_alternating_errors_can_be_corrected_without_partial_writes() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let bad = tool(
            "create",
            json!({"nodes":[{"type":"artboard","id":"page","width":-1,"height":20}]}),
        );
        let missing = recolor("#445566");
        for rejected in [
            bad.clone(),
            bad.clone(),
            missing.clone(),
            bad.clone(),
            missing,
            bad,
        ] {
            let ctx = send(&listener, rejected);
            assert_eq!(ctx["revision"], 0);
        }
        let ctx = send(&listener, edit("#123456"));
        assert_eq!(
            ctx["last_tool_result"]["error"]["path"],
            "create.nodes[0].width"
        );
        assert_eq!(ctx["last_tool_result"]["committed"], false);
        let ctx = send(&listener, answer("完成"));
        assert_eq!(ctx["run_progress"]["recent_edit_errors"], json!([]));
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn batch_ceiling_is_atomic_and_not_a_first_turn_design_rule() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let mut nodes: Vec<_> = (0..257)
            .map(|i| json!({"type":"artboard","id":format!("b{i}"),"width":32,"height":32}))
            .collect();
        send(&listener, tool("create", json!({"nodes":nodes})));
        nodes.truncate(10);
        let rejected = send(&listener, tool("create", json!({"nodes":nodes})));
        assert_eq!(rejected["revision"], 0);
        assert_eq!(
            rejected["last_tool_result"]["error"]["code"],
            "batch_too_large"
        );
        let ctx = send(&listener, answer("完成"));
        assert_eq!(ctx["total_nodes"], 10);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn duplicate_remaps_style_links_excludes_groups_and_delete_protects_references() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || duplicate_remaps_scenario(listener));
    until(&mut host, |h| !h.running());
    let [copy, blocked, shallow, deleted] = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 3);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let result = &copy["last_tool_result"]["result"];
    assert_eq!(result["created_count"], 4);
    let ids = &result["id_map"];
    assert_eq!(ids["kit"], "copy");
    assert!(ids.get("dot").is_none());
    let node = |key: &str| {
        copy["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == ids[key])
            .unwrap()
    };
    assert_eq!(node("kit")["x"], 1000.);
    assert_eq!(node("kit")["name"], "Copy");
    assert_eq!(node("label")["parent"], ids["button"]);
    assert_eq!(node("label")["styles"]["color_from"], ids["ink"]);
    for ctx in [blocked, shallow] {
        assert_eq!(ctx["revision"], 2);
        assert_eq!(ctx["last_tool_result"]["ok"], false);
    }
    assert_eq!(deleted["last_tool_result"]["result"]["removed_count"], 4);
}

#[test]
fn targeted_search_expands_instances_and_binds_cursors_to_query_and_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || targeted_search_scenario(listener));
    until(&mut host, |h| !h.running());
    let [first, needle, next, wrong, virtual_edit, stale] = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let item = &first["last_tool_result"]["result"]["items"][0];
    assert_eq!(item["text"], "立即开始");
    assert_eq!(item["virtual"], true);
    assert!(item.get("name").is_none());
    assert_eq!(
        needle["last_tool_result"]["result"]["items"][0]["id"],
        "primary/label"
    );
    assert_eq!(
        next["last_tool_result"]["result"]["items"][0]["text"],
        "查看示例"
    );
    assert_eq!(stale["revision"], 2);
    for ctx in [wrong, virtual_edit, stale] {
        assert_eq!(ctx["last_tool_result"]["ok"], false);
    }
}

#[test]
fn patch_merges_nested_properties_clears_spans_and_rejects_wrong_type_or_collision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || patch_merges_scenario(listener));
    until(&mut host, |h| !h.running());
    let [collision, invalid, checked] = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for ctx in [collision, invalid] {
        assert_eq!(ctx["revision"], 1);
        assert_eq!(ctx["last_tool_result"]["committed"], false);
    }
    assert_eq!(checked["revision"], 2);
    let item = &checked["last_tool_result"]["result"]["items"][0];
    assert!(item.get("rendered").is_none());
    assert_eq!(item["geometry"]["local_xywh"][2], 250.);
    let node = &item["source"];
    assert_eq!(node["appearance"]["rotation"], 10.);
    assert!(node["appearance"]["opacity"].is_null());
    let typo = &node["content"]["typography"];
    assert_eq!(typo["tracking"], 1.5);
    assert_eq!(typo["weight"], 600);
    assert!(typo["spans"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(node["content"]["text"], "短");
}

fn duplicate_remaps_scenario(listener: TcpListener) -> [Value; 4] {
    send(&listener, linked_edit());
    send(
        &listener,
        tool(
            "duplicate",
            json!({"source":"kit","id":"copy","name":"Copy","position":{"x":1000,"y":20},"exclude_subtrees":["dot"]}),
        ),
    );
    let copy = send(
        &listener,
        tool("delete", json!({"ids":["button"],"recursive":true})),
    );
    let blocked = send(&listener, tool("delete", json!({"ids":["copy"]})));
    let shallow = send(
        &listener,
        tool("delete", json!({"ids":["copy"],"recursive":true})),
    );
    let deleted = send(&listener, answer("已核对"));
    [copy, blocked, shallow, deleted]
}

fn targeted_search_scenario(listener: TcpListener) -> [Value; 6] {
    send(&listener, linked_edit());
    let mut search = json!({"root":"screen","types":["text"],"expand_instances":true,"fields":["text","parent"],"limit":1});
    send(&listener, tool("search_nodes", search.clone()));
    let first = send(
        &listener,
        tool(
            "search_nodes",
            json!({"query":"立即","expand_instances":true,"types":["text"],"region":[0,0,400,300]}),
        ),
    );
    let result = &first["last_tool_result"]["result"];
    search["cursor"] = result["next_cursor"].clone();
    search["limit"] = json!(2);
    let needle = send(&listener, tool("search_nodes", search.clone()));
    let next = send(
        &listener,
        tool("get_tree", json!({"cursor":search["cursor"]})),
    );
    let wrong = send(
        &listener,
        tool(
            "update",
            json!({"updates":[{"id":"primary/label","text":"no"}]}),
        ),
    );
    let virtual_edit = send(
        &listener,
        tool(
            "update",
            json!({"updates":[{"id":"screen","name":"changed"}]}),
        ),
    );
    send(&listener, tool("search_nodes", search));
    let stale = send(&listener, answer("完成"));
    [first, needle, next, wrong, virtual_edit, stale]
}

fn patch_merges_scenario(listener: TcpListener) -> [Value; 3] {
    send(
        &listener,
        tool(
            "create",
            json!({"nodes":[
                {"type":"artboard","id":"page","width":400,"height":300},
                {"type":"text","id":"heading","parent":"page","width":250,"height":60,"text":[{"text":"Test title","weight":700}],"typography":{"tracking":1.5},"appearance":{"rotation":10,"opacity":0.7}}
            ]}),
        ),
    );
    send(
        &listener,
        tool(
            "create",
            json!({"nodes":[{"type":"frame","id":"heading","parent":"page","width":40,"height":30}]}),
        ),
    );
    let collision = send(
        &listener,
        tool(
            "update",
            json!({"updates":[{"id":"page","text":"not text"}]}),
        ),
    );
    let invalid = send(
        &listener,
        tool(
            "update",
            json!({"updates":[{"id":"heading","text":"短","typography":{"weight":600},"unset":["appearance.opacity"]}]}),
        ),
    );
    send(
        &listener,
        tool(
            "inspect",
            json!({"ids":["heading"],"include":["source","geometry"]}),
        ),
    );
    let checked = send(&listener, answer("已修改"));
    [collision, invalid, checked]
}

#[test]
fn duplicate_customizes_only_retained_copies_in_one_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, linked_edit());
        let copy = |second: Value| {
            tool(
                "duplicate",
                json!({
                    "source":"kit","id":"new","exclude_subtrees":["dot"],
                    "overrides":[{"target":"label","text":"新标题","fill":"#dd5500"},second]
                }),
            )
        };
        send(&listener, copy(json!({"target":"dot","fill":"#ffffff"})));
        let excluded = send(&listener, copy(json!({"target":"label","text":"重复"})));
        let repeated = send(&listener, copy(json!({"target":"kit","text":"无效"})));
        let wrong_type = send(&listener, copy(json!({"target":"kit","fill":"#aaaaaa"})));
        let copied = send(&listener, answer("复制完成"));
        ([excluded, repeated, wrong_type], copied)
    });
    until(&mut host, |h| !h.running());
    let (errors, copied) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 2);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for ctx in errors {
        assert_eq!(ctx["revision"], 1);
        assert_eq!(
            ctx["last_tool_result"]["error"]["path"],
            "duplicate.overrides[1]"
        );
    }
    let ids = &copied["last_tool_result"]["result"]["id_map"];
    let nodes = copied["nodes"].as_array().unwrap();
    let node = |id: &str| nodes.iter().find(|n| n["id"] == id).unwrap();
    let label = node(ids["label"].as_str().unwrap());
    assert_eq!(node("new")["fill"], "#aaaaaa");
    assert_eq!(label["content"]["text"], "新标题");
    assert_eq!(label["fill"], "#dd5500");
    assert!(label["styles"]["color_from"].is_null());
    assert_eq!(label["styles"]["text_from"], ids["ink"]);
    assert_eq!(node("label")["styles"]["color_from"], "ink");
    assert_eq!(node("label")["content"]["text"], "private default");
}

fn related_boards() -> Value {
    let mut nodes = Vec::new();
    for i in 0..3 {
        let board = format!("board-{i}");
        nodes.push(json!({"id":board,"type":"artboard","x":i*1400,"width":1280,"height":900}));
        for j in 0..16 {
            let parent = format!("section-{i}-{j}");
            nodes.push(json!({"id":parent,"type":"frame","parent":board,"y":j*50,"width":240,"height":48,"fill":"#eeeeee"}));
            nodes.push(json!({"id":format!("symbol-{i}-{j}"),"type":"icon","icon":"settings","parent":parent,"x":8,"y":12,"size":24}));
            nodes.push(json!({"id":format!("label-{i}-{j}"),"type":"text","parent":parent,"text":format!("菜单 {j}"),"x":40,"y":12,"width":150,"height":24}));
        }
    }
    tool("create", json!({"nodes":nodes}))
}

fn check_request_size(body: &Value, ctx: &Value) {
    let bytes = |v: &Value| serde_json::to_vec(v).unwrap().len();
    let payload = bytes(&body["messages"][0]) + bytes(&body["tools"]) + bytes(ctx);
    // Exclude provider-specific image encoding from the regression budget.
    assert!(payload < 60 * 1024, "author input grew to {payload} bytes");
    eprintln!(
        "author bytes: instructions={}, tools={}, context={}, nodes={}, sum={payload}, total={}",
        bytes(&body["messages"][0]),
        bytes(&body["tools"]),
        bytes(ctx),
        bytes(&ctx["nodes"]),
        bytes(body)
    );
}

#[test]
fn related_boards_keep_the_author_request_small_and_inspection_exact() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, related_boards());
        send(&listener, tool("get_canvas", json!({})));
        let (stream, body) = review::next_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["symbol-0-0"]}))]);
        let inspected = send(&listener, answer("已检查"));
        (body, inspected)
    });
    until(&mut host, |h| !h.running());
    let (body, inspected) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let ctx = chat_context(&body);
    assert_eq!(ctx["total_nodes"], 147);
    let nodes = ctx["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 120);
    let path = nodes
        .iter()
        .find(|n| n["content"]["kind"] == "path")
        .unwrap();
    assert_eq!(path["content"], json!({"kind":"path","path_omitted":true}));
    assert!(
        ctx["artboards"]
            .as_array()
            .unwrap()
            .contains(&json!(["board-1", "board-1", 1400., 0., 1280., 900.]))
    );
    let regions = ctx["board_region_samples"].as_array().unwrap();
    assert_eq!(regions.len(), 24);
    assert!(
        regions
            .iter()
            .any(|r| r[0] == "board-1" && r[5] == 240. && r[6] == 48.)
    );
    check_request_size(&body, &ctx);
    assert!(
        inspected["last_tool_result"]["result"]["items"][0]["source"]["content"]["d"]
            .as_str()
            .unwrap()
            .starts_with('M')
    );
}
