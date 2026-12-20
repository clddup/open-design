use super::*;

fn anthropic_edit() -> Vec<Value> {
    let call = edit("#345678");
    let args = call["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"]
        .as_str()
        .unwrap();
    let (first, last) = args.split_at(16);
    vec![
        json!({"type":"message_start","message":{"role":"assistant"}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"正在绘制"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"create","input":{}}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":first}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":last}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        json!({"type":"message_stop"}),
    ]
}

#[test]
fn anthropic_streamed_edit_observes_image_and_text_without_openai_envelope() {
    let (mut host, listener, path) = fixture("anthropic", "messages");
    let provider = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let body = receive(&stream);
        assert!(body["tools"][0]["input_schema"].is_object());
        assert!(body["system"][0]["text"].is_string());
        assert_eq!(body["messages"][0]["role"], "user");
        serve(stream, anthropic_edit());
        let (stream, _) = listener.accept().unwrap();
        let body = receive(&stream);
        let content = &body["messages"][0]["content"];
        let context: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(context["revision"], 1);
        assert_eq!(context["conversation"][1]["body"], "正在绘制");
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["source"]["media_type"], "image/png");
        assert!(
            content[1]["source"]["data"]
                .as_str()
                .unwrap()
                .starts_with("iVBOR")
        );
        serve(
            stream,
            vec![
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"已完成"}}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                json!({"type":"message_stop"}),
            ],
        );
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 1);
    let text: Vec<_> = snapshot
        .messages
        .iter()
        .filter(|m| m.role == "assistant")
        .map(|m| m.body.as_str())
        .collect();
    assert_eq!(text, ["正在绘制", "已完成"]);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
