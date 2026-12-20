use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{advance, pause, resume};

struct Fixture {
    socket: TcpStream,
    headers: Vec<String>,
    request: Value,
    updates: UnboundedReceiver<String>,
    reader: tokio::task::JoinHandle<Result<Answer>>,
}

async fn connected(provider: Provider) -> Result<Fixture> {
    connect(
        provider,
        ModelOptions {
            effort: Effort::Medium,
            max_output: Some(8192),
            ..Default::default()
        },
    )
    .await
}

async fn connect(provider: Provider, options: ModelOptions) -> Result<Fixture> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let gateway =
        Gateway::new(provider.name(), &url, "fixture".into(), "example")?.with_options(options)?;
    let (tx, mut updates) = unbounded_channel();
    let reader = tokio::spawn(async move {
        let prompt = Prompt {
            instructions: "test",
            model: "example",
            context: &json!({}),
            images: &[],
        };
        gateway
            .generate(prompt, move |u| tx.send(format!("{u:?}")).unwrap())
            .await
    });
    let (mut socket, _) = listener.accept().await?;
    let (headers, request) = receive(&mut socket).await?;
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .await?;
    assert_eq!(updates.recv().await.as_deref(), Some("Connected"));
    Ok(Fixture {
        socket,
        headers,
        request,
        updates,
        reader,
    })
}

impl Fixture {
    async fn emit(&mut self, event: Value) -> Result<()> {
        self.socket
            .write_all(format!("data: {event}\n\n").as_bytes())
            .await?;
        Ok(())
    }
    async fn finish(mut self, events: Vec<Value>) -> Result<(Result<Answer>, Vec<String>)> {
        let mut data = String::new();
        for event in events {
            data.push_str(&format!("data: {event}\n\n"));
        }
        data.push_str("data: [DONE]\n\n");
        self.socket.write_all(data.as_bytes()).await?;
        drop(self.socket);
        let result = self.reader.await?;
        let mut updates = vec![];
        while let Some(event) = self.updates.recv().await {
            updates.push(event);
        }
        Ok((result, updates))
    }
}

async fn elapse(seconds: u64) {
    pause();
    advance(Duration::from_secs(seconds)).await;
    resume();
}

#[tokio::test]
async fn active_requests_do_not_share_a_deadline() -> Result<()> {
    let start = tokio::time::Instant::now();
    for _ in 0..2 {
        let mut f = connected(Provider::OpenAi).await?;
        for _ in 0..7 {
            f.emit(json!({"choices":[{"delta":{"content":"a"}}]}))
                .await?;
            assert_eq!(f.updates.recv().await.as_deref(), Some("Text(\"a\")"));
            elapse(70).await;
        }
        f.emit(json!({"choices":[{"delta":{},"finish_reason":"stop"}]}))
            .await?;
        assert_eq!(f.reader.await??.text, "aaaaaaa");
    }
    assert!(start.elapsed() >= Duration::from_secs(980));
    Ok(())
}

#[tokio::test]
async fn idle_body_reports_a_read_stall_not_a_decoding_error() -> Result<()> {
    let f = connected(Provider::OpenAi).await?;
    pause();
    let error = f.reader.await?.unwrap_err();
    assert_eq!(error.to_string(), "模型响应中断：120 秒未收到数据");
    Ok(())
}

#[tokio::test]
async fn provider_parameters_are_sent_on_wire() -> Result<()> {
    for provider in [Provider::OpenAi, Provider::Responses, Provider::Anthropic] {
        let f = connected(provider).await?;
        let body = &f.request;
        let (limit, effort) = match provider {
            Provider::OpenAi => (&body["max_completion_tokens"], &body["reasoning_effort"]),
            Provider::Responses => (&body["max_output_tokens"], &body["reasoning"]["effort"]),
            Provider::Anthropic => (&body["max_tokens"], &body["output_config"]["effort"]),
        };
        assert_eq!(limit, 8192, "{provider:?}");
        assert_eq!(effort, "medium", "{provider:?}");
        f.reader.abort();
    }
    Ok(())
}

#[tokio::test]
async fn each_provider_advertises_the_exact_callable_schemas() -> Result<()> {
    for provider in [Provider::OpenAi, Provider::Responses, Provider::Anthropic] {
        let f = connected(provider).await?;
        let wire = f.request["tools"].as_array().unwrap();
        assert_eq!(wire.len(), TOOLS.len());
        for spec in TOOLS.iter() {
            let def = wire
                .iter()
                .map(|item| item.get("function").unwrap_or(item))
                .find(|item| item["name"] == spec.name)
                .unwrap();
            let schema = def.get("parameters").unwrap_or(&def["input_schema"]);
            assert!(
                schema == &spec.parameters,
                "schema drift: {provider:?} {}",
                spec.name
            );
            assert_eq!(def["description"], spec.description);
        }
        f.reader.abort();
    }
    Ok(())
}

#[tokio::test]
async fn unknown_function_is_not_dispatched_as_an_edit() -> Result<()> {
    let f = connected(Provider::OpenAi).await?;
    let call = json!({"index":0,"function":{"name":"unknown","arguments":"{}"}});
    let event = json!({"choices":[{"delta":{"tool_calls":[call]},"finish_reason":"tool_calls"}]});
    let error = f.finish(vec![event]).await?.0.unwrap_err();
    assert!(error.is::<ToolCallProtocolError>());
    assert!(error.to_string().contains("未注册操作"));
    Ok(())
}

#[tokio::test]
async fn truncated_or_mismatched_chat_tool_never_executes() -> Result<()> {
    for reason in [Value::Null, json!("stop")] {
        let f = connected(Provider::OpenAi).await?;
        let event = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"create","arguments":"{}"}}]},"finish_reason":reason}]});
        assert!(f.finish(vec![event]).await?.0.is_err(), "{reason}");
    }
    Ok(())
}

#[tokio::test]
async fn responses_reports_argument_bytes_once_with_or_without_deltas() -> Result<()> {
    let completed = json!({"type":"response.completed","response":{"status":"completed",
        "output":[{"type":"function_call","name":"create","arguments":"{}","status":"completed"}]}});
    for parts in [vec!["{", "}"], vec!["{"], vec![]] {
        let mut events: Vec<_> = parts
            .iter()
            .map(|p| json!({"type":"response.function_call_arguments.delta","delta":p}))
            .collect();
        events.push(completed.clone());
        let (res, updates) = connected(Provider::Responses).await?.finish(events).await?;
        assert_eq!(Value::Object(res?.calls.remove(0).arguments), json!({}));
        let expected = if parts.is_empty() {
            vec!["Arguments(2)"]
        } else {
            vec!["Arguments(1)", "Arguments(2)"]
        };
        assert_eq!(updates, expected);
    }
    Ok(())
}

#[tokio::test]
async fn responses_rejects_multiple_writes_and_incomplete_calls() -> Result<()> {
    let call =
        json!({"type":"function_call","name":"create","arguments":"{}","status":"completed"});
    for output in [
        json!([call, call]),
        json!([{"type":"function_call","name":"create","arguments":"{}","status":"incomplete"}]),
    ] {
        let frame =
            json!({"type":"response.completed","response":{"status":"completed","output":output}});
        let error = connected(Provider::Responses)
            .await?
            .finish(vec![frame])
            .await?
            .0
            .unwrap_err();
        assert!(!error.to_string().is_empty(), "{output}");
    }
    Ok(())
}

#[tokio::test]
async fn anthropic_tool_requires_matching_index() -> Result<()> {
    for index in [0, 1] {
        let events = vec![
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"create"}}),
            json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":"{}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
            json!({"type":"message_stop"}),
        ];
        let (res, _) = connected(Provider::Anthropic).await?.finish(events).await?;
        assert_eq!(res.is_ok(), index == 1, "{res:?}");
    }
    Ok(())
}

#[tokio::test]
async fn output_limit_preserves_reply_but_rejects_mutation() -> Result<()> {
    let cases = [
        (
            Provider::OpenAi,
            vec![json!({"choices":[{"delta":{"content":"已读","tool_calls":[
                    {"index":0,"function":{"name":"create","arguments":"{}"}}
                ]},"finish_reason":"length"}]})],
        ),
        (
            Provider::Responses,
            vec![
                json!({"type":"response.output_text.delta","delta":"已读"}),
                json!({"type":"response.function_call_arguments.delta","delta":"{}"}),
                json!({"type":"response.incomplete","response":{
                    "incomplete_details":{"reason":"max_output_tokens"}
                }}),
            ],
        ),
        (
            Provider::Anthropic,
            vec![
                json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"已读"}}),
                json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"create"}}),
                json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{}"}}),
                json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}),
            ],
        ),
    ];
    for (provider, events) in cases {
        let (result, updates) = connected(provider).await?.finish(events).await?;
        assert!(
            updates.contains(&"Text(\"已读\")".to_string()),
            "{provider:?} {updates:?}"
        );
        let err = result.unwrap_err();
        assert!(err.is::<OutputLimit>(), "{provider:?} {err}");
        assert!(err.to_string().contains("输出上限"), "{provider:?} {err}");
    }
    Ok(())
}

async fn receive(socket: &mut TcpStream) -> Result<(Vec<String>, Value)> {
    let mut input = BufReader::new(socket);
    let mut headers = vec![];
    let mut len = 0;
    loop {
        let mut line = String::new();
        ensure!(input.read_line(&mut line).await? > 0, "missing header");
        if line.trim().is_empty() {
            break;
        }
        headers.push(line.trim().to_ascii_lowercase());
        if let Some(size) = line.to_lowercase().strip_prefix("content-length: ") {
            len = size.trim().parse()?;
        }
    }
    let mut data = vec![0; len];
    input.read_exact(&mut data).await?;
    Ok((headers, serde_json::from_slice(&data)?))
}

#[tokio::test]
async fn protocol_headers_and_automatic_output_are_sent_on_wire() -> Result<()> {
    for provider in [Provider::OpenAi, Provider::Responses, Provider::Anthropic] {
        let f = connect(provider, ModelOptions::default()).await?;
        let has = |s: &str| f.headers.iter().any(|h| h == s);
        let anthropic = provider == Provider::Anthropic;
        assert!(has("accept: text/event-stream"));
        assert!(has("content-type: application/json"));
        assert_eq!(has("authorization: bearer fixture"), !anthropic);
        assert_eq!(has("x-api-key: fixture"), anthropic);
        assert_eq!(has("anthropic-version: 2023-06-01"), anthropic);
        assert!(f.request.get("max_completion_tokens").is_none());
        assert!(f.request.get("max_output_tokens").is_none());
        assert_eq!(f.request.get("max_tokens").is_some(), anthropic);
        if provider == Provider::OpenAi {
            assert_eq!(f.request["stream_options"]["include_usage"], true);
        }
        let ua: Vec<_> = f
            .headers
            .iter()
            .filter_map(|s| s.strip_prefix("user-agent: "))
            .collect();
        assert_eq!(ua.len(), 1);
        assert!(!ua[0].contains("opendesign"));
        if anthropic {
            assert_eq!(ua[0], "claude-cli/2.1.322 (external, sdk-cli)");
        } else {
            assert!(ua[0].starts_with("codex-app-server/0.169.0 ("));
            assert!(ua[0].ends_with(')'));
        }
        assert_eq!(has("x-app: cli"), anthropic);
        assert!(!f.headers.iter().any(|h| h.starts_with("originator:")));
        f.reader.abort();
    }
    Ok(())
}

#[tokio::test]
async fn reasoning_only_limit_reports_usage_without_recording_preview() -> Result<()> {
    let events = vec![
        json!({"choices":[{"delta":{"reasoning_content":"private"}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"length"}]}),
        json!({"choices":[],"usage":{"completion_tokens":8123,
            "completion_tokens_details":{"reasoning_tokens":8119}}}),
    ];
    let (res, _) = connected(Provider::OpenAi).await?.finish(events).await?;
    let msg = res.unwrap_err().to_string();
    assert!(
        msg.contains("仅收到思考") && !msg.contains("private"),
        "{msg}"
    );
    assert!(msg.contains("8123") && msg.contains("8119"), "{msg}");
    Ok(())
}

#[tokio::test]
async fn length_does_not_wait_for_missing_usage_or_invent_counts() -> Result<()> {
    let mut f = connected(Provider::OpenAi).await?;
    f.emit(json!({"choices":[{"delta":{"reasoning_content":"preview"},"finish_reason":"length"}]}))
        .await?;
    let msg = tokio::time::timeout(Duration::from_secs(2), f.reader)
        .await??
        .unwrap_err()
        .to_string();
    assert!(
        msg.contains("仅收到思考") && !msg.contains("tokens"),
        "{msg}"
    );
    Ok(())
}

#[tokio::test]
async fn unrelated_stops_are_not_output_limits() -> Result<()> {
    let cases = [
        (
            Provider::Responses,
            json!({"type":"response.incomplete","response":{
                "incomplete_details":{"reason":"content_filter"}
            }}),
        ),
        (
            Provider::Anthropic,
            json!({"type":"message_delta","delta":{
                "stop_reason":"model_context_window_exceeded"
            }}),
        ),
    ];
    for (provider, stop) in cases {
        let (res, _) = connected(provider).await?.finish(vec![stop]).await?;
        assert!(!res.unwrap_err().is::<OutputLimit>());
    }
    Ok(())
}

#[tokio::test]
async fn only_explicit_reasoning_summaries_are_persistent() -> Result<()> {
    let events = vec![
        json!({"type":"response.reasoning_text.delta","delta":"preview"}),
        json!({"type":"response.reasoning_summary_text.delta","delta":"summary"}),
        json!({"type":"response.completed","response":{"status":"completed","output":[
            {"type":"reasoning","encrypted_content":"opaque"},
            {"type":"message","content":[{"type":"output_text","text":"ok"}]}]}}),
    ];
    let (result, updates) = connected(Provider::Responses).await?.finish(events).await?;
    assert_eq!(result?.text, "ok");
    let content: Vec<_> = updates
        .iter()
        .filter(|s| s.as_str() != "Thinking")
        .collect();
    assert_eq!(
        content,
        [
            "ThinkingText(\"preview\")",
            "Summary(\"summary\")",
            "Text(\"ok\")"
        ]
    );
    Ok(())
}

#[tokio::test]
async fn single_model_call_still_has_a_deadline() -> Result<()> {
    let mut f = connected(Provider::OpenAi).await?;
    for _ in 0..13 {
        f.emit(json!({"choices":[{"delta":{"content":"a"}}]}))
            .await?;
        assert_eq!(f.updates.recv().await.as_deref(), Some("Text(\"a\")"));
        elapse(70).await;
    }
    let error = f.reader.await?.unwrap_err();
    assert!(
        error.to_string().contains("单次模型请求超过 15 分钟"),
        "{error}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_signatures_and_redacted_blocks_stay_out_of_the_preview() -> Result<()> {
    let frames = vec![
        json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"preview"}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"opaque"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":"opaque"}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"ok"}}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
        json!({"type":"message_stop"}),
    ];
    let (reply, updates) = connected(Provider::Anthropic).await?.finish(frames).await?;
    assert_eq!(reply?.text, "ok");
    let content: Vec<_> = updates
        .iter()
        .filter(|s| s.as_str() != "Thinking")
        .collect();
    assert_eq!(content, ["ThinkingText(\"preview\")", "Text(\"ok\")"]);
    Ok(())
}

mod groups;
