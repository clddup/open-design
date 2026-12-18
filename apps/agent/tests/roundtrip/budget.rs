use super::*;

#[test]
fn repeated_inspection_and_final_turn_prompt_a_reply_without_an_extra_call() {
    let options = model_gateway::ModelOptions {
        max_turns: 4,
        ..Default::default()
    };
    let (mut host, listener, path) = configured_fixture("openai", "chat/completions", options);
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#123456")]);
        let mut prompts = Vec::new();
        for _ in 0..2 {
            let (stream, body) = review::next_request(&listener);
            prompts.push(body["messages"][0].to_string());
            serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        }
        let (stream, last) = review::next_request(&listener);
        serve(stream, vec![answer("配色已调整。")]);
        (prompts, last, listener)
    });
    until(&mut host, |h| !h.running());
    let (prompts, last, listener) = provider.join().unwrap();
    assert_eq!(
        host.snapshot().unwrap().messages.last().unwrap().role,
        "status"
    );
    drop(host);
    fs::remove_dir_all(path).unwrap();
    recovery::no_request(listener);
    let final_prompt = last["messages"][0].to_string();
    for note in [
        "already read at this revision",
        "no follow-up turn for another read",
    ] {
        assert!(prompts.iter().all(|prompt| !prompt.contains(note)));
        assert!(final_prompt.contains(note), "{note}");
    }
    assert_eq!(
        chat_context(&last)["run_progress"]["remaining_after_this"],
        0
    );
    assert!(last["tools"].is_array());
}

#[test]
fn resume_keeps_the_actual_request_after_compaction_and_more_than_one_pause() {
    let options = model_gateway::ModelOptions {
        window: 65536,
        max_turns: 1,
        ..Default::default()
    };
    let (mut host, listener, path) = configured_fixture("openai", "chat/completions", options);
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![answer("收到")]);
        let (stream, _) = author_request(&listener);
        let mut change = edit("#778899");
        change["choices"][0]["delta"]["content"] = json!("正在调整。".repeat(12000));
        serve(stream, vec![change]);
        let (stream, first) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        let (stream, second) = author_request(&listener);
        serve(stream, vec![answer("已调整。")]);
        (first, second, listener)
    });
    until(&mut host, |h| !h.running());
    let text = "只改侧栏的颜色";
    host.handle(Command::Send(request(&host, text))).unwrap();
    for _ in 0..2 {
        until(&mut host, |h| !h.running());
        assert_eq!(
            host.snapshot().unwrap().messages.last().unwrap().role,
            "paused"
        );
        host.handle(Command::Resume(request(&host, "继续")))
            .unwrap();
    }
    until(&mut host, |h| !h.running());
    let (first, second, listener) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    recovery::no_request(listener);
    for ctx in [first, second] {
        assert_eq!(ctx["compacted"]["history"], true);
        assert_eq!(ctx["conversation"][1]["body"], text);
        assert_eq!(ctx["resuming"], true);
        assert_eq!(ctx["prior_edits"][0]["revision"], 1);
        assert_eq!(ctx["run_progress"]["recent_commits"], json!([]));
    }
}

#[test]
fn design_can_finish_after_sixteen_turns_and_keeps_commit_receipts_after_inspection() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for i in 0..4 {
            let (stream, _) = author_request(&listener);
            serve(stream, vec![edit(&format!("#abcdef0{i}"))]);
            for read in [
                tool("inspect", json!({"ids":["card"]})),
                tool("browse", json!({"offset":0})),
                tool("inspect", json!({"ids":["card"]})),
            ] {
                let (stream, _) = author_request(&listener);
                serve(stream, vec![read]);
            }
        }
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 4);
        let progress = &ctx["run_progress"];
        assert_eq!(progress["turn"], 17);
        assert_eq!(progress["recent_commits"][0]["committed"], 1);
        assert_eq!(progress["recent_commits"][3]["label"], "画板配色");
        assert_eq!(progress["recent_commits"][3]["committed"], 4);
        assert_eq!(progress["repeated_read"], true);
        assert_eq!(ctx["last_tool_result"]["items"][0]["source"]["id"], "card");
        let reads = ctx["recent_reads"].as_array().unwrap();
        assert_eq!(reads.len(), 1);
        assert!(reads[0].get("next_offset").is_some());
        serve(stream, vec![answer("配色已调整。")]);
    });
    until(&mut host, |h| !h.running());
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 4);
    assert_eq!(snapshot.messages.last().unwrap().role, "status");
    provider.join().unwrap();
    drop(host);
    let mut host = Host::open(&path).unwrap();
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn repeated_reads_at_one_revision_pause_instead_of_spending_the_whole_budget() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#aa1122")]);
        for i in 0..3 {
            let (stream, ctx) = author_request(&listener);
            assert_eq!(ctx["run_progress"]["repeated_read"], i == 2);
            serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        }
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = provider.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 1);
    let status = snapshot.messages.last().unwrap();
    assert_eq!(status.role, "paused");
    assert!(status.body.contains("重复读取"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn last_allowed_edit_is_not_lost_or_followed_by_an_extra_model_call() {
    let options = model_gateway::ModelOptions {
        max_turns: 16,
        ..Default::default()
    };
    let (mut host, listener, path) = configured_fixture("openai", "chat/completions", options);
    let provider = thread::spawn(move || {
        for round in 1..=16 {
            let (stream, context) = author_request(&listener);
            assert_eq!(context["revision"], round - 1);
            let history = context["conversation"].as_array().unwrap();
            assert_eq!(history.len(), 1 + (round - 1).min(6) as usize);
            assert_eq!(context["resuming"], false);
            serve(stream, vec![edit(&format!("#1234{round:02x}"))]);
        }
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = provider.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 16);
    let status = snapshot.messages.last().unwrap();
    assert_eq!(status.role, "paused");
    assert!(status.body.contains("调用上限"), "{}", status.body);
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn custom_one_turn_budget_executes_exactly_one_edit() {
    let options = model_gateway::ModelOptions {
        max_turns: 1,
        ..Default::default()
    };
    let (mut host, listener, path) = configured_fixture("openai", "chat/completions", options);
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#112233")]);
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = provider.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 1);
    assert!(snapshot.messages.last().unwrap().body.contains("1 次"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
