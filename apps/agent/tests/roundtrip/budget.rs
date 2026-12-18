use super::*;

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
        serve(stream, vec![answer("配色已调整。")]);
    });
    until(&mut host, |h| !h.running());
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 4);
    assert_eq!(snapshot.messages.last().unwrap().role, "status");
    provider.join().unwrap();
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
