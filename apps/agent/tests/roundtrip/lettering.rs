use super::*;

fn title(text: Value, spans: Value) -> Value {
    tool(
        "edit",
        json!({"changes":{"put":[
            {"id":"board","name":"海报","x":0,"y":0,"width":480,"height":140,
             "fill":"#ffffff","z":0,"content":{"kind":"artboard"}},
            {"id":"title","name":"主标题","parent":"board","x":20,"y":20,"width":440,
             "height":100,"fill":"#222222","z":1,"content":{"kind":"text","text":text,
             "size":32,"typography":{"spans":spans}}}
        ]}}),
    )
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
        let issue = &ctx["last_tool_result"];
        assert_eq!(issue["code"], "invalid_span");
        assert_eq!(
            issue["path"],
            "edit.changes.put[1].content.typography.spans[0].end"
        );
        assert_eq!(issue["expected"]["maximum"], 5);
        assert_eq!(issue["actual"], 8);
        let runs = json!([{"text":"AI🌙"},{"text":"晨光","weight":800,"color":"#ff2200"}]);
        serve(stream, vec![title(runs, json!([]))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1, "{}", ctx["last_tool_result"]);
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
