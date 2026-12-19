use super::*;
use application::Phase;
use std::sync::mpsc;

#[test]
fn parent_failures_identify_the_broken_link_before_retrying() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#123456")]);
        let (mut stream, _) = author_request(&listener);
        let batch = |parent: &str, kind: &str| {
            let card = json!({"id":"panel","name":"Panel","parent":"card","x":0,"y":0,
                "width":200,"height":200,"z":1,"fill":"#222222","content":{"kind":kind}});
            let child = json!({"id":"label","name":"Label","parent":parent,"x":0,"y":0,
                "width":120,"height":24,"z":1,"fill":"#FFFFFF",
                "content":{"kind":"text","text":"Submit","size":14}});
            tool("edit", json!({"changes":{"put":[card,child]}}))
        };
        for (parent, code) in [("absent", "missing_parent"), ("panel", "not_container")] {
            serve(stream, vec![batch(parent, "rectangle")]);
            let (next, ctx) = author_request(&listener);
            assert_eq!(ctx["revision"], 1);
            let issue = &ctx["last_tool_result"];
            assert_eq!(issue["code"], code);
            assert_eq!(issue["path"], r#"nodes["label"].parent"#);
            assert_eq!(issue["actual"], parent);
            assert!(issue["recovery"].as_str().unwrap().contains("frame"));
            stream = next;
        }
        serve(stream, vec![batch("panel", "frame")]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 2);
        serve(stream, vec![answer("完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn send_fragments(listener: &TcpListener, next: mpsc::Receiver<()>) {
    let (mut s, _) = author_request(listener);
    write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let op = edit("#123456");
    let function = &op["choices"][0]["delta"]["tool_calls"][0]["function"];
    let (a, b) = function["arguments"].as_str().unwrap().split_at(10);
    let chunks = [
        json!({"delta":{"reasoning_content":"private thought"}}),
        json!({"delta":{"content":"先调整配色。"}}),
        json!({"delta":{"tool_calls":[{"index":0,"function":{"name":"edit","arguments":a}}]}}),
        json!({"delta":{"tool_calls":[{"index":0,"function":{"arguments":b}}]},"finish_reason":"tool_calls"}),
    ];
    for chunk in chunks {
        write!(s, "data: {}\r\n\r\n", json!({"choices":[chunk]})).unwrap();
        // Hold the socket open even after the terminal choice, without a [DONE] sentinel.
        next.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}

#[test]
fn live_activity_precedes_commit_and_reopens_in_order() {
    let (mut host, listener, path) = create();
    let (tx, rx) = mpsc::channel();
    let provider = thread::spawn(move || {
        send_fragments(&listener, rx);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        let (stream, ctx) = author_request(&listener);
        let history = ctx["conversation"].as_array().unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[1]["body"], "先调整配色。");
        assert_eq!(history[2]["role"], "edit");
        assert_eq!(history[2]["revision"], 1);
        assert_eq!(history[2]["body"], "画板配色");
        assert!(!ctx.to_string().contains("private thought"));
        serve(stream, vec![answer("完成")]);
    });
    for phase in [Phase::Thinking, Phase::Replying, Phase::ReceivingTool(10)] {
        until(&mut host, |h| {
            h.snapshot().unwrap().activity.progress.map(|p| p.phase) == Some(phase)
        });
        let s = host.snapshot().unwrap();
        assert_eq!(s.revision, 0);
        assert_eq!(s.activity.thinking, "private thought");
        assert_eq!(
            s.activity.partial,
            if phase == Phase::Thinking {
                ""
            } else {
                "先调整配色。"
            }
        );
        tx.send(()).unwrap();
    }
    until(&mut host, |h| h.snapshot().unwrap().revision == 1);
    tx.send(()).unwrap();
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    check_history(&path);
    fs::remove_dir_all(path).unwrap();
}

fn check_history(path: &std::path::Path) {
    let messages = Host::open(path).unwrap().snapshot().unwrap().messages;
    assert_eq!(
        messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(),
        [
            "user",
            "assistant",
            "edit",
            "inspect",
            "assistant",
            "status"
        ]
    );
    assert_eq!(messages[1].body, "先调整配色。");
    assert_eq!(messages[3].body, "Morrow");
    assert_eq!(messages[4].body, "完成");
    assert!(!format!("{messages:?}").contains("private thought"));
}

#[test]
fn broken_stream_keeps_the_reply_but_never_runs_a_partial_edit() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let mut event = edit("#abcdef");
        event["choices"][0]["delta"]["content"] = json!("先试试浅蓝色。");
        event["choices"][0]["finish_reason"] = Value::Null;
        serve(stream, vec![event]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    let s = Host::open(&path).unwrap().snapshot().unwrap();
    assert_eq!(s.revision, 0);
    assert_eq!(s.messages[1].body, "先试试浅蓝色。");
    assert_eq!(s.messages[2].role, "failed");
    assert!(s.activity.progress.is_none());
    fs::remove_dir_all(path).unwrap();
}

pub(super) fn check_preview(s: &application::Snapshot) {
    let capture = s.messages.iter().find(|m| m.role == "capture").unwrap();
    assert_eq!(capture.references.len(), 1);
    let image = &capture.references[0];
    assert_eq!(image.name, "Morrow");
    assert!(s.thumbnails[&image.digest].starts_with(b"\x89PNG"));
    assert!(s.attachments.is_empty());
}

#[test]
fn blur_limit_is_advertised_and_recoverable_before_any_write() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let body = receive(&stream);
        check_design_limits(edit_schema(&body));
        let mut bad = edit("#123456");
        let args = &mut bad["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"];
        let mut input: Value = serde_json::from_str(args.as_str().unwrap()).unwrap();
        input["changes"]["put"][0]["appearance"] = json!({"blur":180});
        *args = json!(input.to_string());
        serve(stream, vec![bad]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        let issue = &ctx["last_tool_result"];
        assert_eq!(issue["code"], "out_of_range");
        assert_eq!(issue["path"], "edit.changes.put[0].appearance.blur");
        assert_eq!(issue["actual"].as_f64(), Some(180.));
        assert_eq!(issue["expected"]["maximum"].as_f64(), Some(128.));
        serve(stream, vec![edit("#123456")]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1);
        serve(stream, vec![answer("完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn check_design_limits(params: &Value) {
    let node =
        &params["properties"]["changes"]["anyOf"][0]["properties"]["put"]["items"]["properties"];
    let appearance = &node["appearance"]["properties"];
    let variants = node["content"]["oneOf"].as_array().unwrap();
    let text = variants
        .iter()
        .find_map(|v| v.pointer("/properties/typography/properties"))
        .unwrap();
    for (param, limit) in [
        (&appearance["blur"], 128.),
        (&appearance["shadow"]["properties"]["sigma"], 128.),
        (&appearance["opacity"], 1.),
        (&node["width"], 65536.),
        (&node["layout"]["properties"]["grow"], 1000.),
        (&text["weight"], 1000.),
        (&text["line_height"], 5.),
    ] {
        assert_eq!(param["maximum"].as_f64(), Some(limit), "{param}");
    }
}

fn gradient_edit(last_offset: f32) -> Value {
    tool(
        "edit",
        json!({"label":"柔光","changes":{"remove":[],"put":[{
            "id":"glow","name":"Glow","x":0,"y":0,"width":256,"height":128,"z":0,
            "fill":"#7866ff66","content":{"kind":"artboard"},
            "appearance":{"gradient":{"kind":"radial","center":[0.5,0.5],"radii":[0.5,0.5],
                "stops":[{"offset":0.5,"color":"#7866ff22"},{"offset":last_offset,"color":"#7866ff00"}]}}
        }]}}),
    )
}

#[test]
fn gradient_stop_feedback_and_schema_reach_the_model() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let body = receive(&stream);
        let schema = edit_schema(&body);
        let node = &schema["properties"]["changes"]["anyOf"][0]["properties"]["put"]["items"]["properties"];
        check_gradient_schema(&node["appearance"]["properties"]["gradient"]);
        serve(stream, vec![gradient_edit(0.25)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        let issue = &ctx["last_tool_result"];
        assert_eq!(issue["code"], "invalid_gradient");
        assert_eq!(
            issue["path"],
            "edit.changes.put[0].appearance.gradient.stops[1].offset"
        );
        assert_eq!(issue["actual"], 0.25);
        let fix = issue["recovery"].as_str().unwrap();
        assert!(fix.contains("0.5"));
        assert!(fix.contains("fill is the color at offset 0"));
        assert!(fix.contains("strictly increasing"));
        serve(stream, vec![gradient_edit(1.)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1);
        assert_eq!(ctx["nodes"][0]["appearance"]["gradient"]["kind"], "radial");
        serve(stream, vec![answer("完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn check_gradient_schema(schema: &Value) {
    let variants = schema["anyOf"][0]["oneOf"].as_array().unwrap();
    let field = |name: &str| {
        variants
            .iter()
            .find_map(|v| v["properties"].get(name))
            .unwrap()
    };
    assert_eq!(field("from")["minItems"], 2);
    assert_eq!(
        field("radii")["items"]["minimum"].as_f64().unwrap() as f32,
        0.001
    );
    let stops = field("stops");
    assert_eq!(stops["maxItems"], 15);
    assert_eq!(
        stops["items"]["properties"]["offset"]["exclusiveMinimum"],
        0
    );
}
