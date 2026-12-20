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

fn chat_context(body: &Value) -> Value {
    let content = &body["messages"][1]["content"];
    let text = if content.is_string() {
        content
    } else {
        &content[0]["text"]
    };
    serde_json::from_str(text.as_str().unwrap()).unwrap()
}

fn serve(mut stream: TcpStream, events: Vec<Value>) {
    let mut response = String::new();
    for item in events {
        response.push_str(&format!("data: {item}\r\n\r\n"));
    }
    response.push_str("data: [DONE]\r\n\r\n");
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
}

use repairs::recolor;
fn edit(color: &str) -> Value {
    let args = json!({"label":"画板配色",
        "nodes":[{"id":"card","name":"Morrow","x":0,"y":0,"width":256,"height":256,
        "z":0,"fill":color,"type":"artboard"}]});
    tool("create", args)
}

fn create() -> (Host, TcpListener, PathBuf) {
    fixture("openai", "chat/completions")
}

fn fixture(provider: &str, endpoint: &str) -> (Host, TcpListener, PathBuf) {
    configured_fixture(provider, endpoint, Default::default())
}

fn configured_fixture(
    provider: &str,
    endpoint: &str,
    options: model_gateway::ModelOptions,
) -> (Host, TcpListener, PathBuf) {
    let path = std::env::temp_dir().join(format!("od-run-{}", uuid::Uuid::new_v4()));
    let mut host = Host::open(&path).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/{endpoint}", listener.local_addr().unwrap());
    host.configure(
        Gateway::new(provider, &url, String::new(), "fixture")
            .unwrap()
            .with_options(options)
            .unwrap(),
        env!("CARGO_BIN_EXE_od-agent").into(),
    );
    host.handle(Command::Send(request(&host, "请制作一张色卡")))
        .unwrap();
    (host, listener, path)
}

fn request(h: &Host, text: &str) -> Request {
    let s = h.snapshot().unwrap();
    Request {
        conversation: s.current.id,
        scope: Selection {
            design: s.current.design,
            base: s.revision,
            ids: vec![],
        },
        text: text.into(),
        model: s.activity.first_model().unwrap(),
        restrict: false,
        region: None,
    }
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
            let context = chat_context(&body);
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
                1 => recolor("#654321"),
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

fn tool(name: &str, args: Value) -> Value {
    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]})
}

fn create_schema(body: &Value) -> &Value {
    let edit = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "create")
        .unwrap();
    &edit["function"]["parameters"]
}

fn linked_edit() -> Value {
    let sample: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/reusable.json")).unwrap();
    let nodes: Vec<_> = sample["nodes"]
        .as_object()
        .unwrap()
        .values()
        .cloned()
        .map(repairs::fixture_node)
        .collect();
    tool("create", json!({"label":"建立组件","nodes":nodes}))
}

fn check_inspected_label(context: &Value) {
    let items = &context["last_tool_result"]["result"]["items"];
    assert_eq!(items[0]["source"]["width"], 160.);
    assert_eq!(items[0]["rendered"]["width"], 340.);
    assert!(items[1]["source"].is_null());
    assert_eq!(items[1]["rendered"]["content"]["text"], "立即开始");
    assert_eq!(items[1]["text_metrics"]["lines"], 1);
    assert!(
        items[1]["text_metrics"]["unwrapped_width"]
            .as_f64()
            .unwrap()
            > 0.
    );
    assert!(items[0].get("text_metrics").is_none());
}

#[test]
fn agent_inspects_exact_resolved_instance_and_authored_source() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for round in 0..3 {
            let (stream, _) = listener.accept().unwrap();
            let body = receive(&stream);
            let context = chat_context(&body);
            let event = match round {
                0 => {
                    let schema = create_schema(&body).to_string();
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
                    tool("inspect", json!({"ids":["primary","primary/label"]}))
                }
                _ => {
                    check_inspected_label(&context);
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
    let mut request = tool("review", json!({"ids":["card"]}));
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
    (stream, chat_context(&body))
}

#[test]
fn isolated_visual_review_can_inform_a_real_refinement() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let stream = critique(&listener);
        serve(stream, vec![answer("对比过强，建议压暗")]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["last_tool_result"]["result"]["reviewed_revision"], 1);
        assert_eq!(
            ctx["last_tool_result"]["result"]["visual_review"],
            "对比过强，建议压暗"
        );
        serve(stream, vec![recolor("#dabb36")]);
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
            ctx["last_tool_result"]["error"]["message"]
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
            model: host.snapshot().unwrap().activity.first_model().unwrap(),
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
        serve(stream, vec![recolor("#00ff00")]);
        let (stream, context) = author_request(&listener);
        assert_eq!(context["nodes"][0]["fill"], "#00ff00");
        serve(stream, vec![answer("改好了")]);
    });
    until(&mut host, |h| {
        !h.snapshot().unwrap().activity.partial.is_empty()
    });
    let mut stream = rx.recv().unwrap();
    write!(stream, "data: {}\n\ndata: [DONE]\n\n", recolor("#aaaaaa")).unwrap();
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
#[path = "roundtrip/anthropic.rs"]
mod anthropic;

#[test]
fn review_cannot_execute_an_unexpected_tool_call() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        serve(critique(&listener), vec![edit("#000000")]);
        let (stream, context) = author_request(&listener);
        assert_eq!(context["revision"], 1);
        assert!(context["last_tool_result"]["error"]["message"].is_string());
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
#[path = "roundtrip/activity.rs"]
mod activity;
#[path = "roundtrip/attachments.rs"]
mod attachments;
#[path = "roundtrip/budget.rs"]
mod budget;
#[path = "roundtrip/lettering.rs"]
mod lettering;
#[path = "roundtrip/observations.rs"]
mod observations;
#[path = "roundtrip/preview.rs"]
mod preview;
#[path = "roundtrip/recovery.rs"]
mod recovery;
#[path = "roundtrip/region.rs"]
mod region;
#[path = "roundtrip/repairs.rs"]
mod repairs;
#[path = "roundtrip/responses.rs"]
mod responses;
#[path = "roundtrip/reuse.rs"]
mod reuse;
#[path = "roundtrip/review.rs"]
mod review;
#[path = "roundtrip/services.rs"]
mod services;
#[path = "roundtrip/tools.rs"]
mod tools;
