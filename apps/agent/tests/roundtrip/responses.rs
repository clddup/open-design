use super::*;

#[test]
fn responses_stream_includes_real_image_and_commits_only_the_final_call() {
    let (mut host, listener, path) = fixture("responses", "responses");
    let provider = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let body = receive(&stream);
        assert!(body.get("messages").is_none());
        assert_eq!(body["store"], false);
        assert!(
            body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "create")
        );
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        let args = edit("#fefefe")["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"]
            .clone();
        let call =
            json!({"type":"function_call","arguments":args,"name":"create","status":"completed"});
        serve(
            stream,
            vec![
                json!({"type":"response.function_call_arguments.delta","delta":args}),
                json!({"type":"response.completed","response":{"status":"completed","output":[call]}}),
            ],
        );
        finish_with_text(&listener);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let result = host.snapshot().unwrap();
    assert_eq!(result.revision, 1);
    assert_eq!(result.messages[2].role, "summary");
    assert_eq!(result.messages[2].body, "检查颜色");
    assert_eq!(result.messages[3].role, "assistant");
    assert_eq!(
        result
            .messages
            .iter()
            .filter(|m| m.role == "assistant")
            .map(|m| m.body.as_str())
            .collect::<String>(),
        "完成。"
    );
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn finish_with_text(listener: &TcpListener) {
    let (stream, _) = listener.accept().unwrap();
    let second = receive(&stream);
    let image = &second["input"][1]["content"][0];
    assert_eq!(image["type"], "input_image");
    assert!(
        image["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    serve(
        stream,
        vec![
            json!({"type":"response.reasoning_summary_text.delta","delta":"检查颜色"}),
            json!({"type":"response.output_text.delta","delta":"完成"}),
            json!({"type":"response.completed","response":{"status":"completed","output":[
                {"type":"message","content":[{"type":"output_text","text":"完成。"}]}]}}),
        ],
    );
}
