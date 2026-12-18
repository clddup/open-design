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
    let args = json!({"operation":operation}).to_string();
    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"design","arguments":args}}]},"finish_reason":"tool_calls"}]})
}

fn create() -> (Host, TcpListener, PathBuf) {
    let path = std::env::temp_dir().join(format!("od-run-{}", uuid::Uuid::new_v4()));
    let mut host = Host::open(&path).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    host.configure(
        Gateway::new("openai", &url, String::new(), "fixture").unwrap(),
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
    let id = host.snapshot().unwrap().current.id;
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
