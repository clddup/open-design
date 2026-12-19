use super::*;

// Exercise the examples actually sent over the wire, not a second set of fixtures.
fn example(body: &Value, nodes: usize) -> Value {
    let content = &body["messages"][0]["content"];
    let text = content
        .as_str()
        .or_else(|| content[0]["text"].as_str())
        .unwrap();
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| {
            v["changes"]["put"]
                .as_array()
                .is_some_and(|a| a.len() == nodes)
        })
        .expect("missing complete edit example")
}

fn misplaced(field: &str) -> Value {
    tool("edit", json!({"changes":{"put":[{(field):"artboard"}]}}))
}

fn nested_icons() -> Value {
    tool("edit", json!({"changes":{"icons":[]}}))
}

fn parallel_tools() -> Value {
    json!({"choices":[{"delta":{"tool_calls":[
        {"index":0,"function":{"name":"browse","arguments":"{\"offset\":0}"}},
        {"index":1,"function":{"name":"inspect","arguments":"{\"ids\":[\"page\"]}"}}
    ]},"finish_reason":"tool_calls"}]})
}

#[test]
fn protocol_violation_retries_once_before_failing() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![parallel_tools()]);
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

#[test]
fn misplaced_icons_are_accepted_only_after_safe_normalization() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let page = json!({
            "id":"page","name":"Page","x":0,"y":0,"width":240,"height":160,
            "z":0,"fill":"#ffffff","content":{"kind":"artboard"}
        });
        let icon = json!({
            "id":"lock","icon":"lock","parent":"page","x":8,"y":8,
            "size":16,"fill":"#111111","z":1
        });
        serve(
            stream,
            vec![tool(
                "edit",
                json!({"changes":{"put":[page],"icons":[icon]}}),
            )],
        );
        let (stream, next) = author_request(&listener);
        assert_eq!(next["revision"], 1);
        assert_eq!(next["last_tool_result"]["changed_count"], 2);
        assert_eq!(next["total_nodes"], 2);
        serve(stream, vec![answer("已完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 1);
    assert!(state.messages.iter().all(|m| m.role != "retry"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn example_creates_nested_layers_and_does_not_follow_the_commit() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, first) = review::next_request(&listener);
        serve(stream, vec![tool("edit", example(&first, 3))]);
        let (stream, next) = review::next_request(&listener);
        serve(stream, vec![answer("完成")]);
        assert!(
            !next["messages"][0]
                .to_string()
                .contains("The canvas is empty")
        );
        let ctx = chat_context(&next);
        assert_eq!(ctx["revision"], 1);
        assert_eq!(ctx["total_nodes"], 3);
        assert!(
            ctx["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["parent"] == "action")
        );
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn failed_edits_shrink_to_a_valid_first_write_then_reset() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let mut bad = misplaced("kind");
        bad["choices"][0]["delta"]["content"] = json!("重复的设计计划");
        serve(stream, vec![bad]);
        let (stream, retry) = review::next_request(&listener);
        let ctx = chat_context(&retry);
        assert_eq!(
            example(&retry, 1)["changes"]["put"][0]["content"]["kind"],
            "artboard"
        );
        let issue = &ctx["last_tool_result"];
        assert_eq!(issue["path"], "edit.changes.put[0].kind");
        assert_eq!(issue["expected"], "node.content.kind");
        assert!(issue["recovery"].as_str().unwrap().contains("content.kind"));
        assert!(!ctx["conversation"].to_string().contains("重复的设计计划"));
        let changes = json!({"put":[{"id":"discarded-node"}]}).to_string();
        serve(stream, vec![tool("edit", json!({"changes":changes}))]);
        let (stream, next) = review::next_request(&listener);
        let ctx = chat_context(&next);
        assert_eq!(ctx["revision"], 0);
        assert!(
            ctx["last_tool_result"]["recovery"]
                .as_str()
                .unwrap()
                .contains("not a string")
        );
        assert!(!next.to_string().contains("discarded-node"));
        let history = &ctx["run_progress"]["recent_edit_errors"];
        assert_eq!(history[0]["expected"], "node.content.kind");
        assert_eq!(history[1]["path"], "edit.changes");
        serve(stream, vec![tool("edit", example(&next, 1))]);
        let (stream, ctx) = author_request(&listener);
        serve(stream, vec![answer("已创建画板")]);
        assert_eq!(ctx["revision"], 1);
        assert_eq!(ctx["total_nodes"], 1);
        assert_eq!(ctx["run_progress"]["recent_edit_errors"], json!([]));
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert!(state.messages.iter().any(|m| m.body == "重复的设计计划"));
    assert!(
        !state
            .messages
            .iter()
            .any(|m| m.body.contains("discarded-node"))
    );
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn oversized_first_batch_is_rejected_without_partial_commit() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let mut put = vec![json!({
            "id":"page","name":"Page","x":0,"y":0,"width":1440,"height":900,
            "z":0,"fill":"#F8FAFC","content":{"kind":"artboard"}
        })];
        for index in 0..8 {
            put.push(json!({
                "id":format!("region-{index}"),"name":format!("Region {index}"),
                "parent":"page","x":index as f32 * 40.,"y":index as f32 * 40.,
                "width":240,"height":120,"z":index + 1,"fill":"#FFFFFF",
                "content":{"kind":"frame"}
            }));
        }
        serve(stream, vec![tool("edit", json!({"changes":{"put":put}}))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        assert_eq!(ctx["total_nodes"], 0);
        assert_eq!(ctx["last_tool_result"]["code"], "batch_too_large");
        assert_eq!(ctx["last_tool_result"]["expected"]["maximum"], 8);
        assert!(
            ctx["last_tool_result"]["recovery"]
                .as_str()
                .unwrap()
                .contains("next complete region")
        );
        let page = json!({"changes":{"put":[{"id":"page","name":"Page","x":0,"y":0,
            "width":1440,"height":900,"z":0,"fill":"#F8FAFC","content":{"kind":"artboard"}}]}});
        serve(stream, vec![tool("edit", page)]);
        let (stream, next) = author_request(&listener);
        assert_eq!(next["revision"], 1);
        serve(stream, vec![answer("已创建基础画板")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 1);
    assert!(!state.scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn alternating_errors_pause_even_when_a_read_intervenes() {
    let read = tool("browse", json!({"offset":0}));
    check_pause(
        vec![
            misplaced("kind"),
            nested_icons(),
            read,
            misplaced("kind"),
            nested_icons(),
        ],
        4,
    );
}

#[test]
fn five_failed_initial_writes_pause_without_another_request() {
    check_pause(
        vec![
            misplaced("kind"),
            tool("edit", json!({"changes":"{}"})),
            nested_icons(),
            misplaced("type"),
            nested_icons(),
        ],
        5,
    );
}

fn check_pause(events: Vec<Value>, failures: usize) {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for (i, event) in events.into_iter().enumerate() {
            let (stream, ctx) = author_request(&listener);
            if i == 2 && failures == 4 {
                assert_eq!(ctx["last_tool_result"]["path"], "edit.changes");
            }
            assert_eq!(ctx["revision"], 0);
            serve(stream, vec![event]);
        }
        listener
    });
    until(&mut host, |h| !h.running());
    recovery::no_request(provider.join().unwrap());
    let state = host.snapshot().unwrap();
    assert!(state.scene.empty());
    let last = state.messages.last().unwrap();
    assert_eq!(last.role, "paused");
    assert!(last.body.contains(&format!("{failures} 次编辑")));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
