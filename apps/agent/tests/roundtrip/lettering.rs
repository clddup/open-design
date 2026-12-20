use super::*;

fn title(text: Value, spans: Value) -> Value {
    tool(
        "create",
        json!({"nodes":[
            {"id":"board","name":"海报","x":0,"y":0,"width":480,"height":140,
             "fill":"#ffffff","z":0,"type":"artboard"},
            {"id":"title","name":"主标题","parent":"board","x":20,"y":20,"width":440,
             "height":100,"fill":"#222222","z":1,"type":"text","text":text,
             "size":32,"typography":{"spans":spans}}
        ]}),
    )
}

#[test]
fn first_create_accepts_flat_and_grouped_fonts_and_update_preserves_other_styles() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let batch = json!({"nodes":[
            {"type":"artboard","id":"app","width":860,"height":540},
            {"type":"frame","parent":"app","id":"bar","width":860,"height":60},
            {"type":"rectangle","parent":"bar","id":"dot","width":12,"height":12},
            {"type":"group","parent":"app","id":"content","width":800,"height":420},
            {"type":"text","parent":"bar","id":"title","text":"标题","width":260,"height":50,
             "size":24,"weight":650,"typography":{"tracking":1.5}},
            {"type":"text","parent":"content","id":"body","text":"正文","width":300,"height":50,
             "typography":{"size":15,"weight":450,"align":"center"}}
        ]});
        serve(stream, vec![tool("create", batch)]);
        let (stream, ctx) = author_request(&listener);
        check_fonts(&ctx, 1, 24., 650, 15., 450);
        let updates = json!({"updates":[{"id":"title","weight":700},
            {"id":"body","typography":{"size":18}}]});
        serve(stream, vec![tool("update", updates)]);
        let (stream, ctx) = author_request(&listener);
        check_fonts(&ctx, 2, 24., 700, 18., 450);
        serve(stream, vec![answer("完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert!(state.messages.iter().all(|m| m.role != "retry"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn check_fonts(ctx: &Value, rev: u64, size: f64, weight: u16, body_size: f64, body_weight: u16) {
    assert_eq!(ctx["revision"], rev, "{}", ctx["last_tool_result"]);
    let nodes = ctx["nodes"].as_array().unwrap();
    let text = |id: &str| &nodes.iter().find(|n| n["id"] == id).unwrap()["content"];
    let title = text("title");
    assert_eq!(title["size"], size);
    assert_eq!(title["typography"]["weight"], weight);
    assert_eq!(title["typography"]["tracking"], 1.5);
    let body = text("body");
    assert_eq!(body["size"], body_size);
    assert_eq!(body["typography"]["weight"], body_weight);
    assert_eq!(body["typography"]["align"], "center");
}

#[test]
fn several_rejected_fields_reach_the_author_together_without_partial_changes() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let batch = json!({"nodes":[
            {"type":"artboard","id":"app","width":860,"height":540},
            {"type":"text","id":"a","parent":"app","text":"标题","width":200,"height":40,"weight":"bold"},
            {"type":"text","id":"b","parent":"app","text":"正文","width":200,"height":40,"typography":{"size":"12px"}}
        ]});
        serve(stream, vec![tool("create", batch)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        assert_eq!(ctx["total_nodes"], 0);
        let error = &ctx["last_tool_result"]["error"];
        assert_eq!(error["path"], "create.nodes[1].weight");
        assert_eq!(error["expected"], "integer");
        assert_eq!(
            error["related"][0]["path"],
            "create.nodes[2].typography.size"
        );
        assert_eq!(error["related"][0]["expected"], "number");
        serve(stream, vec![answer("参数错误，未创建")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert!(state.scene.empty());
    let retry = state.messages.iter().find(|m| m.role == "retry").unwrap();
    assert!(retry.body.contains("create.nodes[1].weight：需要整数"));
    assert!(
        retry
            .body
            .contains("create.nodes[2].typography.size：需要数字")
    );
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn rejected_offsets_can_be_replaced_by_inline_text_without_losing_the_batch() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let spans = json!([{"start":3,"end":8,"color":"#ff2200"}]);
        serve(stream, vec![title(json!("AI🌙晨光"), spans)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        let issue = &ctx["last_tool_result"]["error"];
        assert_eq!(issue["code"], "invalid_span");
        assert_eq!(issue["path"], "create.nodes[1].typography.spans[0].end");
        assert_eq!(issue["expected"]["maximum"], 5);
        assert_eq!(issue["actual"], 8);
        let runs = json!([{"text":"AI🌙"},{"text":"晨光","weight":800,"color":"#ff2200"}]);
        serve(stream, vec![title(runs, json!([]))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1, "{}", ctx["last_tool_result"]["result"]);
        let content = &ctx["nodes"][1]["content"];
        assert_eq!(content["text"], "AI🌙晨光");
        let span = &content["typography"]["spans"][0];
        assert_eq!(span["start"], 3);
        assert_eq!(span["end"], 5);
        assert_eq!(span["color"], "#ff2200");
        serve(stream, vec![answer("完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let png = host.snapshot().unwrap().scene.png(480).unwrap();
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    host.handle(Command::Redo).unwrap();
    drop(host);
    let view = Host::open(&path).unwrap().snapshot().unwrap();
    assert_eq!(view.revision, 3);
    assert_eq!(view.scene.png(480).unwrap(), png);
    fs::remove_dir_all(path).unwrap();
}
