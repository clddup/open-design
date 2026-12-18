//! Use an actual subprocess and streamed localhost provider, not a mocked Host.
use application::{Command, Host, Request, Selection};
use model_gateway::Gateway;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn receive(stream: &TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut input = BufReader::new(stream);
    let mut size = 0;
    for raw in input.by_ref().lines() {
        let line = raw.unwrap().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(len) = line.strip_prefix("content-length: ") {
            size = len.parse().unwrap();
        }
    }
    let mut buf = vec![0; size];
    input.read_exact(&mut buf).unwrap();
    serde_json::from_slice(&buf).unwrap()
}

fn serve(mut stream: TcpStream, events: Vec<Value>) {
    let mut response = String::new();
    for item in events {
        response.push_str(&format!("data: {item}\r\n\r\n"));
    }
    response.push_str("data: [DONE]\r\n\r\n");
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
}

fn edit(color: &str) -> Value {
    let operation = json!({"action":"edit","label":"画板配色",
        "changes":{"remove":[],"put":[{"id":"card","name":"Morrow","x":0,"y":0,"width":256,"height":256,
        "z":0,"fill":color,"content":{"kind":"artboard"}}]}});
    tool(operation)
}

fn create() -> (Host, TcpListener, PathBuf) {
    fixture("openai", "chat/completions")
}

fn fixture(provider: &str, endpoint: &str) -> (Host, TcpListener, PathBuf) {
    let path = std::env::temp_dir().join(format!("od-run-{}", uuid::Uuid::new_v4()));
    let mut host = Host::open(&path).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/{endpoint}", listener.local_addr().unwrap());
    host.configure(
        Gateway::new(provider, &url, String::new(), "fixture").unwrap(),
        env!("CARGO_BIN_EXE_od-agent").into(),
    );
    let s = host.snapshot().unwrap();
    host.handle(Command::Send(Request {
        conversation: s.current.id,
        scope: Selection {
            base: 0,
            ids: vec![],
            design: s.current.design,
        },
        restrict: false,
        region: None,
        text: "请制作一张色卡".into(),
        model: "fixture".into(),
    }))
    .unwrap();
    (host, listener, path)
}

fn until(host: &mut Host, done: impl Fn(&Host) -> bool) {
    let start = Instant::now();
    while !done(host) {
        host.poll().unwrap();
        assert!(start.elapsed() < Duration::from_secs(8), "worker timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn streaming_agent_reads_back_real_pixels_and_groups_undo() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for round in 0..3 {
            let (stream, _) = listener.accept().unwrap();
            let body = receive(&stream);
            let content = &body["messages"][1]["content"];
            let context: Value =
                serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(context["revision"], round);
            assert_eq!(context["conversation"][0]["body"], "请制作一张色卡");
            if round > 0 {
                assert!(
                    content[1]["image_url"]["url"]
                        .as_str()
                        .unwrap()
                        .starts_with("data:image/png;base64,iVBOR")
                );
            }
            let event = match round {
                0 => edit("#123456"),
                1 => edit("#654321"),
                _ => {
                    json!({"choices":[{"delta":{"content":"已完成色卡。"},"finish_reason":"stop"}]})
                }
            };
            serve(stream, vec![event]);
        }
    });
    until(&mut host, |h| !h.running());
    assert_eq!(host.snapshot().unwrap().revision, 2);
    provider.join().unwrap();
    assert!(
        host.snapshot()
            .unwrap()
            .messages
            .iter()
            .any(|m| m.role == "assistant" && m.body == "已完成色卡。")
    );
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    host.handle(Command::Redo).unwrap();
    drop(host);
    let restored = Host::open(&path).unwrap().snapshot().unwrap();
    assert!(!restored.scene.empty());
    assert_eq!(restored.revision, 4);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn stop_revokes_in_flight_response() {
    let (mut host, listener, path) = create();
    let (tx, rx) = std::sync::mpsc::channel();
    let provider = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        receive(&stream);
        tx.send(()).unwrap();
        stream
    });
    until(&mut host, |_| rx.try_recv().is_ok());
    let id = host.snapshot().unwrap().activity.current_run.unwrap();
    let stream = provider.join().unwrap();
    serve(stream, vec![edit("#aaaaaa")]);
    host.handle(Command::Stop(id)).unwrap();
    thread::sleep(Duration::from_millis(100));
    host.poll().unwrap();
    assert!(!host.running());
    assert_eq!(host.snapshot().unwrap().revision, 0);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn tool(operation: Value) -> Value {
    let args = json!({"operation":operation}).to_string();
    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"design","arguments":args}}]},"finish_reason":"tool_calls"}]})
}

fn linked_edit() -> Value {
    let sample: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/reusable.json")).unwrap();
    let nodes: Vec<_> = sample["nodes"].as_object().unwrap().values().collect();
    tool(json!({"action":"edit","label":"建立组件","changes":{"put":nodes,"remove":[]}}))
}

#[test]
fn agent_inspects_exact_resolved_instance_and_authored_source() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for round in 0..3 {
            let (stream, _) = listener.accept().unwrap();
            let body = receive(&stream);
            let context: Value =
                serde_json::from_str(body["messages"][1]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            let event = match round {
                0 => {
                    let schema = body["tools"][0]["function"]["parameters"].to_string();
                    for field in ["stack", "component", "overrides", "color_from", "text_from"] {
                        assert!(schema.contains(field));
                    }
                    linked_edit()
                }
                1 => {
                    let geometry = context["resolved_geometry"].as_array().unwrap();
                    let label = geometry
                        .iter()
                        .find(|n| n["id"] == "primary/label")
                        .unwrap();
                    assert_eq!(label["local_xywh"][2], 292.);
                    tool(json!({"action":"inspect","ids":["primary","primary/label"]}))
                }
                _ => {
                    let items = &context["last_tool_result"]["items"];
                    assert_eq!(items[0]["source"]["width"], 160.);
                    assert_eq!(items[0]["rendered"]["width"], 340.);
                    assert!(items[1]["source"].is_null());
                    assert_eq!(items[1]["rendered"]["content"]["text"], "立即开始");
                    json!({"choices":[{"delta":{"content":"已检查组件。"},"finish_reason":"stop"}]})
                }
            };
            serve(stream, vec![event]);
        }
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(
        host.snapshot().unwrap().scene.text("primary"),
        Some("立即开始")
    );
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn answer(text: &str) -> Value {
    json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]})
}

fn critique(listener: &TcpListener) -> TcpStream {
    let (stream, _) = listener.accept().unwrap();
    receive(&stream);
    serve(stream, vec![edit("#ffff00")]);
    let (stream, _) = listener.accept().unwrap();
    receive(&stream);
    let mut request = tool(json!({"action":"review","ids":["card"]}));
    request["choices"][0]["delta"]["content"] = json!("作者自评：非常好");
    serve(stream, vec![request]);
    let (stream, _) = listener.accept().unwrap();
    let body = receive(&stream);
    assert!(body.get("tools").is_none());
    assert!(!body.to_string().contains("作者自评"));
    let content = &body["messages"][1]["content"];
    let observation: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(observation["user_brief"][0], "请制作一张色卡");
    assert_eq!(observation["revision"], 1);
    assert_eq!(observation["design_captures"][0]["id"], "card");
    assert!(
        content[1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,iVBOR")
    );
    stream
}

fn author_request(listener: &TcpListener) -> (TcpStream, Value) {
    let (stream, _) = listener.accept().unwrap();
    let body = receive(&stream);
    assert!(body["tools"].is_array());
    let context: Value =
        serde_json::from_str(body["messages"][1]["content"][0]["text"].as_str().unwrap()).unwrap();
    (stream, context)
}

#[test]
fn isolated_visual_review_can_inform_a_real_refinement() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let stream = critique(&listener);
        serve(stream, vec![answer("对比过强，建议压暗")]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["last_tool_result"]["reviewed_revision"], 1);
        assert_eq!(
            ctx["last_tool_result"]["visual_review"],
            "对比过强，建议压暗"
        );
        serve(stream, vec![edit("#dabb36")]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 2);
        assert_eq!(ctx["nodes"][0]["fill"], "#dabb36");
        serve(stream, vec![answer("已调整色卡。")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    let state = Host::open(&path).unwrap().snapshot().unwrap();
    assert_eq!(state.revision, 2);
    activity::check_preview(&state);
    let review = state.messages.iter().find(|m| m.role == "review").unwrap();
    assert_eq!(review.revision, Some(1));
    assert!(review.body.contains("对比过强"));
    assert_eq!(
        state
            .messages
            .iter()
            .filter(|m| m.role == "assistant")
            .count(),
        2
    );
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn concurrent_human_edit_discards_review_of_stale_pixels() {
    let (mut host, listener, path) = create();
    let (tx, rx) = std::sync::mpsc::channel();
    let provider = thread::spawn(move || {
        let stream = critique(&listener);
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        serve(stream, vec![answer("不要转发这次旧结论")]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 2);
        assert!(
            ctx["last_tool_result"]["failed"]
                .as_str()
                .unwrap()
                .contains("stale review")
        );
        assert!(!ctx.to_string().contains("不要转发这次旧结论"));
        serve(stream, vec![answer("已看到新版本。")]);
    });
    until(&mut host, |h| {
        h.snapshot().unwrap().activity.reviewing == Some(1)
    });
    let s = host.snapshot().unwrap();
    host.handle(Command::Change(
        Selection {
            design: s.current.design,
            base: 1,
            ids: vec![],
        },
        application::Action::AddText("用户加入的标题".into()),
    ))
    .unwrap();
    tx.send(()).unwrap();
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let current = host.snapshot().unwrap();
    assert_eq!(current.revision, 2);
    assert!(current.messages.iter().all(|m| m.role != "review"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn redirect(host: &Host, id: &str, base: u64) -> Command {
    let current = host.snapshot().unwrap().current;
    Command::Redirect(
        id.to_owned(),
        Request {
            conversation: current.id,
            scope: Selection {
                base,
                ids: vec!["card".into()],
                design: current.design,
            },
            restrict: true,
            region: None,
            text: "这张色卡保留，只换成绿色".into(),
            model: "fixture".into(),
        },
    )
}

#[test]
fn correction_revokes_only_the_previous_run_and_keeps_committed_work() {
    let (mut host, listener, path) = create();
    let (tx, rx) = std::sync::mpsc::channel();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#ffeedd")]);
        let (mut stream, _) = author_request(&listener);
        let text = json!({"choices":[{"delta":{"content":"尝试另一种颜色"}}]});
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {text}\n\n").unwrap();
        tx.send(stream).unwrap();
        let (stream, context) = author_request(&listener);
        assert_eq!(context["revision"], 1);
        assert_eq!(context["only_edit_selection"], true);
        assert_eq!(context["selected"][0]["id"], "card");
        assert_eq!(context["conversation"][1]["body"], "尝试另一种颜色");
        assert_eq!(
            context["conversation"][2]["body"],
            "这张色卡保留，只换成绿色"
        );
        serve(stream, vec![edit("#00ff00")]);
        let (stream, context) = author_request(&listener);
        assert_eq!(context["nodes"][0]["fill"], "#00ff00");
        serve(stream, vec![answer("改好了")]);
    });
    until(&mut host, |h| {
        !h.snapshot().unwrap().activity.partial.is_empty()
    });
    let mut stream = rx.recv().unwrap();
    write!(stream, "data: {}\n\ndata: [DONE]\n\n", edit("#aaaaaa")).unwrap();
    let id = host.snapshot().unwrap().activity.current_run.unwrap();
    assert!(host.handle(redirect(&host, &id, 0)).is_err());
    host.handle(redirect(&host, &id, 1)).unwrap();
    assert!(host.handle(Command::Stop(id)).is_err());
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 2);
    host.handle(Command::Undo).unwrap();
    assert!(!host.snapshot().unwrap().scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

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
        json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"design","input":{}}}),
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
        assert!(body["system"].is_string());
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

#[test]
fn review_cannot_execute_an_unexpected_tool_call() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        serve(critique(&listener), vec![edit("#000000")]);
        let (stream, context) = author_request(&listener);
        assert_eq!(context["revision"], 1);
        assert!(context["last_tool_result"]["failed"].is_string());
        serve(stream, vec![answer("需要重新检查")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 1);
    assert!(snapshot.messages.iter().all(|m| m.role != "review"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
#[path = "roundtrip/budget.rs"]
mod budget;

#[path = "roundtrip/observations.rs"]
mod observations;

#[path = "roundtrip/activity.rs"]
mod activity;
#[path = "roundtrip/responses.rs"]
mod responses;
