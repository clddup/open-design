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
    let note = "no follow-up turn for another read";
    assert!(prompts.iter().all(|prompt| !prompt.contains(note)));
    assert!(final_prompt.contains(note));
    assert_eq!(chat_context(&last)["last_tool_result"]["tool"], "inspect");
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
            serve(
                stream,
                vec![(if i == 0 { edit } else { recolor })(&format!(
                    "#abcdef0{i}"
                ))],
            );
            for read in [
                tool("inspect", json!({"ids":["card"]})),
                tool("search_nodes", json!({})),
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
        assert_eq!(
            ctx["last_tool_result"]["result"]["items"][0]["source"]["id"],
            "card"
        );
        let reads = ctx["recent_reads"].as_array().unwrap();
        assert_eq!(reads.len(), 1);
        assert!(reads[0].get("next_cursor").is_some());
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

fn first_page(request: &Value) -> Value {
    assert!(
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "search_nodes")
    );
    let ctx = chat_context(request);
    assert!(ctx["last_tool_result"]["notices"] == json!([]));
    assert!(ctx["last_tool_result"]["ok"] == true);
    assert!(ctx["last_tool_result"]["result"]["next_cursor"].is_string());
    assert_eq!(
        ctx["last_tool_result"]["result"]["items"]
            .as_array()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(ctx["board_label_samples"]["card"][0][2], "地址管理");
    ctx
}

fn large_board(listener: &TcpListener) {
    let (stream, _) = author_request(listener);
    serve(stream, vec![edit("#ffffff")]);
    let (stream, _) = author_request(listener);
    let mut nodes: Vec<_> = (0..64)
        .map(|i| {
            json!({
                "id":format!("row-{i}"), "parent":"card", "name":"row", "x":0, "y":i,
                "width":10, "height":1, "fill":"#eeeeee", "z":i, "type":"rectangle"
            })
        })
        .collect();
    nodes.push(
        json!({"id":"title", "parent":"card", "name":"label", "x":0, "y":80,
        "width":120, "height":24, "fill":"#333333", "z":65,
        "type":"text", "text":"地址管理", "size":14}),
    );
    serve(stream, vec![tool("create", json!({"nodes":nodes}))]);
}

#[test]
fn repeated_search_returns_the_full_page_with_separate_advice_and_all_tools() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        large_board(&listener);
        check_search_pages(&listener);
        let (stream, last) = author_request(&listener);
        assert!(last["last_tool_result"]["notices"] == json!([]));
        assert_eq!(
            last["last_tool_result"]["result"]["next_cursor"],
            Value::Null
        );
        serve(stream, vec![recolor("#eeeeee")]);
        let (stream, changed) = author_request(&listener);
        assert_eq!(changed["run_progress"]["repeated_read"], false);
        serve(stream, vec![answer("已调整。")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 3);
    assert_eq!(snapshot.messages.last().unwrap().role, "status");
    assert!(
        snapshot
            .messages
            .iter()
            .all(|m| !m.body.contains("This read succeeded"))
    );
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn repeated_search_respects_total_budget_and_resume_gets_fresh_labels_not_old_reads() {
    let options = model_gateway::ModelOptions {
        max_turns: 6,
        ..Default::default()
    };
    let (mut host, listener, path) = configured_fixture("openai", "chat/completions", options);
    let provider = thread::spawn(move || {
        large_board(&listener);
        for _ in 0..4 {
            let (stream, _) = author_request(&listener);
            serve(stream, vec![tool("search_nodes", json!({}))]);
        }
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["resuming"], true);
        assert_eq!(ctx["recent_reads"], json!([]));
        assert_eq!(ctx["run_progress"]["repeated_read"], false);
        assert_eq!(ctx["board_label_samples"]["card"][0][2], "地址管理");
        serve(stream, vec![answer("已找到。")]);
    });
    until(&mut host, |h| !h.running());
    let snapshot = host.snapshot().unwrap();
    let last = snapshot.messages.last().unwrap();
    assert_eq!(last.role, "paused");
    assert!(last.body.contains("调用上限（6 次）"));
    assert_eq!(
        snapshot
            .messages
            .iter()
            .filter(|m| m.role == "query")
            .count(),
        4
    );
    host.handle(Command::Resume(request(&host, "继续")))
        .unwrap();
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn repeated_inspections_can_continue_until_the_model_decides_to_finish() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#aa1122")]);
        for i in 0..=8 {
            let (stream, ctx) = author_request(&listener);
            assert_eq!(ctx["run_progress"]["repeated_read"], i >= 2);
            if i >= 2 {
                assert_eq!(ctx["last_tool_result"]["tool"], "inspect");
                assert_eq!(
                    ctx["last_tool_result"]["notices"][0]["previous_matches"],
                    (i - 1).min(6)
                );
                assert_eq!(
                    ctx["last_tool_result"]["result"]["items"][0]["source"]["id"],
                    "card"
                );
            }
            if i == 8 {
                serve(stream, vec![answer("已核对。")]);
            } else {
                serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
            }
        }
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 1);
    assert_eq!(snapshot.messages.last().unwrap().role, "status");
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
            serve(
                stream,
                vec![(if round == 1 { edit } else { recolor })(&format!(
                    "#1234{round:02x}"
                ))],
            );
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

fn check_search_pages(listener: &TcpListener) {
    let (stream, _) = author_request(listener);
    let page = tool("search_nodes", json!({}));
    serve(stream, vec![page.clone()]);
    let (stream, first) = review::next_request(listener);
    let original = first_page(&first);
    let mut stream = stream;
    for prior in 1..=3 {
        serve(stream, vec![page.clone()]);
        let (next, body) = review::next_request(listener);
        let ctx = chat_context(&body);
        assert_eq!(body["tools"], first["tools"]);
        assert_eq!(
            ctx["last_tool_result"]["result"],
            original["last_tool_result"]["result"]
        );
        assert_eq!(ctx["last_tool_result"]["tool"], "search_nodes");
        assert_eq!(
            ctx["last_tool_result"]["notices"][0]["previous_matches"],
            prior
        );
        assert_eq!(ctx["recent_reads"], json!([]));
        stream = next;
    }
    serve(
        stream,
        vec![tool(
            "search_nodes",
            json!({"cursor":original["last_tool_result"]["result"]["next_cursor"]}),
        )],
    );
}
