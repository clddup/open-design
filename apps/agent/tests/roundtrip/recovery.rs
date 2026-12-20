use super::*;

fn truncated(mut event: Value) -> Value {
    event["choices"][0]["finish_reason"] = json!("length");
    event
}

pub(super) fn no_request(listener: TcpListener) {
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn truncated_edit_resumes_from_committed_canvas_without_replaying_arguments() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#123456")]);
        let (stream, before) = author_request(&listener);
        let mut rejected = truncated(edit("#ddee00"));
        rejected["choices"][0]["delta"]["content"] = json!("正在调色。");
        serve(stream, vec![rejected]);
        let (stream, resumed) = author_request(&listener);
        assert_eq!(resumed["revision"], 1);
        assert_eq!(resumed["last_tool_result"], before["last_tool_result"]);
        assert_eq!(resumed["conversation"][1]["role"], "edit");
        assert_eq!(resumed["conversation"][1]["revision"], 1);
        assert_eq!(resumed["conversation"][2]["body"], "正在调色。");
        assert_eq!(resumed["conversation"].as_array().unwrap().len(), 3);
        assert!(!resumed.to_string().contains("#ddee00"));
        serve(stream, vec![recolor("#654321")]);
        let (stream, context) = author_request(&listener);
        assert_eq!(context["revision"], 2);
        serve(stream, vec![answer("完成。")]);
        listener
    });
    until(&mut host, |h| !h.running());
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 2);
    let messages = &snapshot.messages;
    let index = messages.iter().position(|m| m.role == "recovery").unwrap();
    assert_eq!(messages[index - 1].body, "正在调色。");
    assert!(messages[index].body.contains("v1"));
    assert_eq!(messages[index + 1].revision, Some(2));
    assert_eq!(messages.last().unwrap().role, "status");
    no_request(provider.join().unwrap());
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn repeated_truncation_stops_after_one_recovery() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![
                json!({"choices":[{"delta":{"reasoning_content":"hidden-preview"},"finish_reason":"length"}]}),
            ],
        );
        let (stream, _) = listener.accept().unwrap();
        let body = receive(&stream);
        assert!(!body.to_string().contains("hidden-preview"));
        assert!(body.to_string().contains("output limit"));
        serve(stream, vec![truncated(edit("#ddee00"))]);
        listener
    });
    until(&mut host, |h| !h.running());
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 0);
    assert_eq!(
        snapshot
            .messages
            .iter()
            .filter(|m| m.role == "recovery")
            .count(),
        1
    );
    let last = snapshot.messages.last().unwrap();
    assert_eq!(last.role, "paused");
    assert!(last.body.contains("输出上限"));
    no_request(provider.join().unwrap());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn partial_edit() -> Value {
    let mut event = truncated(edit("#123456"));
    event["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"] =
        json!(r#"{"nodes":[{"id":"partial-card","#);
    event
}

#[test]
fn recovery_is_cancellable_and_does_not_forward_partial_json() {
    let (mut host, listener, path) = create();
    let (tx, rx) = std::sync::mpsc::channel();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![partial_edit()]);
        let (stream, context) = author_request(&listener);
        assert!(!context.to_string().contains("partial-card"));
        tx.send(()).unwrap();
        (stream, listener)
    });
    until(&mut host, |h| !h.running() || rx.try_recv().is_ok());
    let id = host.snapshot().unwrap().activity.current_run.unwrap();
    let (stream, listener) = provider.join().unwrap();
    serve(stream, vec![edit("#ffffff")]);
    host.handle(Command::Stop(id)).unwrap();
    host.poll().unwrap();
    let state = host.snapshot().unwrap();
    assert_eq!(state.messages.last().unwrap().role, "stopped");
    assert_eq!(state.revision, 0);
    no_request(listener);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn no_recovery_when_budget_exhausted_or_transport_fails() {
    for turns in [1, 2] {
        let options = model_gateway::ModelOptions {
            max_turns: turns,
            ..Default::default()
        };
        let (mut host, listener, path) = configured_fixture("openai", "chat/completions", options);
        let provider = thread::spawn(move || {
            let (mut stream, _) = author_request(&listener);
            if turns == 1 {
                serve(stream, vec![partial_edit()]);
            } else {
                write!(
                    stream,
                    "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n"
                )
                .unwrap();
            }
            listener
        });
        until(&mut host, |h| !h.running());
        let state = host.snapshot().unwrap();
        let failure = state.messages.last().unwrap();
        assert_eq!(failure.role, if turns == 1 { "paused" } else { "failed" });
        assert!(
            failure
                .body
                .contains(if turns == 1 { "输出上限" } else { "429" }),
            "{}",
            failure.body
        );
        assert!(state.messages.iter().all(|m| m.role != "recovery"));
        assert_eq!(state.revision, 0);
        no_request(provider.join().unwrap());
        drop(host);
        fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn stale_canvas_does_not_auto_resume_or_overwrite_a_human_edit() {
    let (mut host, listener, path) = create();
    let (tx, rx) = std::sync::mpsc::channel();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#123456")]);
        let (stream, _) = author_request(&listener);
        tx.send(stream).unwrap();
        listener
    });
    until(&mut host, |h| h.snapshot().unwrap().revision == 1);
    let stream = rx.recv_timeout(Duration::from_secs(4)).unwrap();
    host.handle(Command::Change(
        Selection {
            design: host.snapshot().unwrap().current.design,
            base: 1,
            ids: vec![],
        },
        application::Action::AddText("手动添加".into()),
    ))
    .unwrap();
    serve(stream, vec![partial_edit()]);
    until(&mut host, |h| !h.running());
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 2);
    assert!(state.messages.last().unwrap().body.contains("画布已变化"));
    no_request(provider.join().unwrap());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_new_commit_allows_the_next_truncated_batch_to_resume() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for (revision, color) in [(0, "#123456"), (1, "#abcdef")] {
            let (stream, start) = author_request(&listener);
            assert_eq!(start["revision"], revision);
            serve(stream, vec![partial_edit()]);
            let (stream, raised) = author_request(&listener);
            assert_eq!(raised["revision"], revision);
            serve(
                stream,
                vec![(if revision == 0 { edit } else { recolor })(color)],
            );
        }
        let (stream, context) = author_request(&listener);
        assert_eq!(context["revision"], 2);
        serve(stream, vec![answer("完成。")]);
        listener
    });
    until(&mut host, |h| !h.running());
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 2);
    assert_eq!(state.messages.last().unwrap().role, "status");
    assert_eq!(
        state
            .messages
            .iter()
            .filter(|m| m.role == "recovery")
            .count(),
        2
    );
    no_request(provider.join().unwrap());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn read_only_steps_do_not_unlock_more_retries_at_the_same_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![partial_edit()]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("search_nodes", json!({}))]);
        let (stream, context) = author_request(&listener);
        assert_eq!(context["revision"], 0);
        serve(stream, vec![partial_edit()]);
        listener
    });
    until(&mut host, |h| !h.running());
    let state = host.snapshot().unwrap();
    assert_eq!(state.messages.last().unwrap().role, "paused");
    assert_eq!(state.revision, 0);
    no_request(provider.join().unwrap());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
