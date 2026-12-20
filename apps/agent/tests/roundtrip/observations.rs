use super::*;

#[test]
fn faint_text_report_identifies_the_background_and_refreshes_after_recoloring() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#ffffff")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![subtitle("#cccccc")]);
        let (stream, faint) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["sub"]}))]);
        let (stream, read) = author_request(&listener);
        serve(
            stream,
            vec![tool(
                "update",
                json!({"updates":[{"id":"sub","fill":"#111111"}]}),
            )],
        );
        let (stream, fixed) = author_request(&listener);
        serve(stream, vec![answer("已加深副标题。")]);
        (faint, read, fixed)
    });
    until(&mut host, |h| !h.running());
    let (faint, read, fixed) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let metrics = &faint["text_issues"]["sub"];
    assert_eq!(metrics["overflow"], false);
    let pair = &metrics["contrast"];
    assert_eq!(pair["background_id"], "card");
    assert_eq!(pair["foreground"], "#cccccc");
    assert_eq!(pair["background"], "#ffffff");
    assert_eq!(pair["low"], true);
    assert!((pair["ratio"].as_f64().unwrap() - 1.6059).abs() < 0.001);
    assert_eq!(
        &read["last_tool_result"]["result"]["items"][0]["text_metrics"],
        metrics
    );
    assert_eq!(fixed["revision"], 3);
    assert_eq!(fixed["text_issues"], json!({}));
    assert_eq!(
        fixed["text_contrast"],
        json!({"checked":1,"unchecked":0,"low":0,"limited":false})
    );
}

#[test]
fn latest_edit_remains_visible_outside_the_first_page_of_a_large_design() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#123456")]);
        let (stream, _) = author_request(&listener);
        let nodes: Vec<_> = (0..132)
            .map(|i| {
                json!({
                    "id":format!("row-{i:03}"),"name":"Stripe","parent":"card",
                    "x":4,"y":i,"width":100,"height":1,"fill":"#00ffaa","z":i,
                    "type":"rectangle"
                })
            })
            .collect();
        serve(stream, vec![tool("create", json!({"nodes":nodes}))]);
        let (stream, many) = author_request(&listener);
        let result = &many["last_tool_result"]["result"];
        assert_eq!(result["changed_count"], 132);
        assert_eq!(result["layout"].as_array().unwrap().len(), 16);
        assert_eq!(result["changed_ids"].as_array().unwrap().len(), 16);
        serve(
            stream,
            vec![tool(
                "update",
                json!({"updates":[{"id":"row-131","width":96}]}),
            )],
        );
        let (stream, after) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        let (stream, follow_up) = author_request(&listener);
        serve(stream, vec![answer("已调整末行。")]);
        check_last_row(&after);
        check_last_row(&follow_up);
        for context in [&after, &follow_up] {
            let layout = &context["last_tool_result"]["result"]["child_layout"];
            assert_eq!(layout["truncated"], true);
            assert_eq!(layout["groups"]["card"].as_array().unwrap().len(), 128);
        }
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = provider.join().unwrap();
    resume_large_design(&mut host, listener.try_clone().unwrap());
    drop(host);
    let mut host = Host::open(&path).unwrap();
    resume_large_design(&mut host, listener);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn check_last_row(ctx: &Value) {
    assert_eq!(ctx["revision"], 3);
    let nodes = ctx["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 120);
    assert!(
        nodes
            .iter()
            .any(|n| n["id"] == "row-131" && n["width"] == 96.0)
    );
    assert!(nodes.iter().any(|n| n["id"] == "card"));
}

fn resume_large_design(host: &mut Host, listener: TcpListener) {
    let url = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    host.configure(
        Gateway::new("openai", &url, String::new(), "fixture").unwrap(),
        env!("CARGO_BIN_EXE_od-agent").into(),
    );
    host.handle(Command::Resume(request(host, "继续"))).unwrap();
    let provider = thread::spawn(move || {
        let (stream, ctx) = author_request(&listener);
        serve(stream, vec![answer("末行已经调整。")]);
        ctx
    });
    until(host, |h| !h.running());
    let ctx = provider.join().unwrap();
    assert_eq!(ctx["run_progress"]["recent_commits"], json!([]));
    assert_eq!(ctx["recent_reads"], json!([]));
    check_last_row(&ctx);
}

#[test]
fn covered_label_identifies_the_blocker_until_it_moves() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![label(320., true)]);
        let (stream, clear) = author_request(&listener);
        let put = json!({"nodes":[{"id":"banner","name":"Banner","parent":"card",
            "x":0,"y":0,"width":360,"height":72,"z":2,"fill":"#668899","type":"rectangle"}]});
        serve(stream, vec![tool("create", put)]);
        let (stream, hidden) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["label"]}))]);
        let (stream, read) = author_request(&listener);
        let move_down = json!({"updates":[{"id":"banner","y":104}]});
        serve(stream, vec![tool("update", move_down)]);
        let (stream, fixed) = author_request(&listener);
        serve(stream, vec![answer("已移开遮挡标题的色块。")]);
        assert_eq!(clear["text_issues"], json!({}));
        let issue = &hidden["text_issues"]["label"];
        assert_eq!(
            hidden["text_coverage"],
            json!({"checked":1,"limited":false,"covered":1})
        );
        assert_eq!(issue["covered_by"], "banner");
        assert_eq!(issue["overflow"], false);
        assert_eq!(hidden["text_overflow_ids"], json!([]));
        assert_eq!(
            &read["last_tool_result"]["result"]["items"][0]["text_metrics"],
            issue
        );
        assert_eq!(fixed["revision"], 3);
        assert_eq!(fixed["text_coverage"]["covered"], 0);
        assert_eq!(fixed["text_issues"], json!({}));
        assert_eq!(fixed["recent_reads"], json!([]));
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn inspected_nodes_survive_follow_up_reads_but_not_a_new_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#e8d4be")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        let (stream, inspected) = author_request(&listener);
        serve(stream, vec![tool("search_nodes", json!({}))]);
        let (stream, browsed) = author_request(&listener);
        serve(stream, vec![recolor("#af6e3b")]);
        let (stream, changed) = author_request(&listener);
        serve(stream, vec![answer("已调整色卡。")]);
        assert_eq!(inspected["recent_reads"], json!([]));
        assert_eq!(
            browsed["recent_reads"],
            json!([inspected["last_tool_result"]["result"]])
        );
        assert_eq!(
            browsed["last_tool_result"]["result"]["items"][0]["id"],
            "card"
        );
        assert_eq!(changed["revision"], 2);
        assert_eq!(changed["recent_reads"], json!([]));
    });
    until(&mut host, |h| !h.running());
    drop(host);
    fs::remove_dir_all(path).unwrap();
    provider.join().unwrap();
}

fn label(width: f64, new_board: bool) -> Value {
    if !new_board {
        return tool("update", json!({"updates":[{"id":"label","width":width}]}));
    }
    let mut nodes = vec![json!({
        "id":"label","name":"Title","parent":"card","x":12,"y":16,
        "width":width,"height":48,"fill":"#222222","z":1,
        "type":"text","size":24,"text":"Weekly activity"
    })];
    if new_board {
        nodes.push(
            json!({"id":"card","name":"Overview","width":400,"height":256,"x":0,"y":0,
            "fill":"#ffffff","z":0,"type":"artboard"}),
        );
    }
    tool("create", json!({"label":"修改标题","nodes":nodes}))
}

#[test]
fn real_measurements_guide_an_edit_then_clear_on_the_next_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![label(54., true)]);
        let (stream, first) = author_request(&listener);
        let problem = &first["text_issues"]["label"];
        assert!(problem["lines"].as_u64().unwrap() > 1);
        assert!(
            problem["required_height_at_current_width"]
                .as_f64()
                .unwrap()
                > 48.
        );
        serve(stream, vec![tool("inspect", json!({"ids":["label"]}))]);
        let (stream, read) = author_request(&listener);
        assert_eq!(
            &read["last_tool_result"]["result"]["items"][0]["text_metrics"],
            problem
        );
        let width = problem["unwrapped_width"].as_f64().unwrap() + 4.;
        serve(stream, vec![label(width, false)]);
        let (stream, fixed) = author_request(&listener);
        serve(stream, vec![answer("已调整标题宽度。")]);
        assert_eq!(fixed["revision"], 2);
        assert_eq!(fixed["text_issues"], json!({}));
        assert_eq!(fixed["recent_reads"], json!([]));
        assert_eq!(fixed["text_overflow_ids"], json!([]));
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let result = host.snapshot().unwrap();
    assert_eq!(result.scene.text_metrics("label").unwrap().lines, 1);
    assert_eq!(result.scene.text("label"), Some("Weekly activity"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn missing_inspect_ids_do_not_discard_valid_reads_or_abort_follow_up_edits() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#e8d4be")]);
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![tool("inspect", json!({"ids":["gone","card"]}))],
        );
        let (stream, mixed) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["missing"]}))]);
        let (stream, empty) = author_request(&listener);
        serve(stream, vec![recolor("#123456")]);
        let (stream, changed) = author_request(&listener);
        serve(stream, vec![answer("已完成")]);
        assert_eq!(
            mixed["last_tool_result"]["result"]["items"][0]["source"]["id"],
            "card"
        );
        assert_eq!(
            mixed["last_tool_result"]["result"]["missing_ids"],
            json!(["gone"])
        );
        assert_eq!(empty["last_tool_result"]["result"]["items"], json!([]));
        assert_eq!(
            empty["last_tool_result"]["result"]["missing_ids"],
            json!(["missing"])
        );
        assert!(
            empty["last_tool_result"]["result"]["recovery"]
                .as_str()
                .unwrap()
                .contains("search_nodes")
        );
        assert_eq!(changed["revision"], 2);
    });
    until(&mut host, |h| !h.running());
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 2);
    assert_eq!(state.messages.last().unwrap().role, "status");
    provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn repeated_sidebar_work_outside_the_receipt_sample_is_visible_after_inspection() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#ffffff")]);
        for round in 0..3 {
            let (stream, _) = author_request(&listener);
            serve(stream, vec![sidebar_change(round)]);
        }
        let (stream, edited) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["nav"]}))]);
        let (stream, _) = listener.accept().unwrap();
        let request = receive(&stream);
        serve(stream, vec![answer("侧栏已调整。")]);
        (edited, request)
    });
    until(&mut host, |h| !h.running());
    let (edited, request) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 4);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let checked = chat_context(&request);
    for ctx in [edited, checked] {
        assert!(
            !ctx["run_progress"]["reworked_ids"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let commits = ctx["run_progress"]["recent_commits"].as_array().unwrap();
        for receipt in &commits[1..] {
            assert_eq!(receipt["changed_count"], 17);
            assert_eq!(receipt["changed_ids"].as_array().unwrap().len(), 16);
        }
    }
}

#[test]
fn sidebar_edits_report_current_layout_and_rewrites_without_another_inspection() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![label(54., true)]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["label"]}))]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![label(320., false)]);
        let (stream, fixed) = author_request(&listener);
        serve(stream, vec![tool("inspect", json!({"ids":["card"]}))]);
        let (stream, checked) = author_request(&listener);
        serve(
            stream,
            vec![tool("update", json!({"updates":[{"id":"label","y":28}]}))],
        );
        let (stream, moved) = author_request(&listener);
        serve(stream, vec![answer("标题已改成一行并对齐。")]);
        (fixed, checked, moved)
    });
    until(&mut host, |h| !h.running());
    let (fixed, checked, moved) = provider.join().unwrap();
    let snapshot = host.snapshot().unwrap();
    assert_eq!(snapshot.revision, 3);
    assert_eq!(snapshot.messages.last().unwrap().role, "status");
    drop(host);
    fs::remove_dir_all(path).unwrap();

    let receipt = &fixed["last_tool_result"]["result"];
    assert_eq!(receipt["changed_ids"], json!(["label"]));
    let item = &receipt["layout"][0];
    assert_eq!(item["id"], "label");
    assert_eq!(item["local_xywh"], json!([12., 16., 320., 48.]));
    assert_eq!(item["lines"], 1);
    assert_eq!(item["overflow"], false);
    assert_eq!(
        checked["run_progress"]["recent_commits"][1]["changed_ids"],
        json!(["label"])
    );
    assert!(
        checked["run_progress"]["recent_commits"][1]
            .get("layout")
            .is_none()
    );
    assert_eq!(
        moved["last_tool_result"]["result"]["layout"][0]["local_xywh"][1],
        28.
    );
    assert_eq!(moved["run_progress"]["reworked_ids"], json!(["label"]));
}

fn sidebar() -> Value {
    let mut nodes = vec![
        json!({"id":"card","name":"Dashboard","x":0,"y":0,"width":640,"height":480,
            "fill":"#ffffff","z":0,"type":"artboard"}),
        json!({"id":"nav","name":"Navigation","parent":"card","x":10,"y":20,
            "width":200,"height":400,"fill":"#112233","z":0,"type":"frame",
            "layout":{"stack":{"axis":"column","gap":8,"padding":[12,0,0,16]}}}),
    ];
    for (z, id) in ["top", "middle", "bottom"].iter().enumerate() {
        nodes.push(json!({"id":id,"name":id,"parent":"nav","x":0,"y":0,
            "width":160,"height":44,"fill":"#334455","z":z,"type":"rectangle"}));
    }
    tool("create", json!({"nodes":nodes}))
}

#[test]
fn editing_one_row_reports_reflowed_siblings_without_inspecting_them_again() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let mut contexts = vec![];
        for step in [
            sidebar(),
            tool("inspect", json!({"ids":["nav"]})),
            tool("update", json!({"updates":[{"id":"top","height":36}]})),
            tool("delete", json!({"ids":["middle"]})),
            answer("已收紧导航。"),
        ] {
            let (stream, context) = author_request(&listener);
            contexts.push(context);
            serve(stream, vec![step]);
        }
        contexts
    });
    until(&mut host, |h| !h.running());
    let contexts = provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 3);
    assert_eq!(state.messages.last().unwrap().role, "status");
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for (index, y, count) in [(2, 116., 3), (3, 108., 3), (4, 56., 2)] {
        let result = &contexts[index]["last_tool_result"]["result"];
        let layout = &result["child_layout"];
        assert_eq!(layout["truncated"], false);
        let rows = layout["groups"]["nav"].as_array().unwrap();
        assert_eq!(rows.len(), count);
        let bottom = rows.iter().find(|n| n["id"] == "bottom").unwrap();
        assert_eq!(bottom["local_xywh"], json!([16., y, 160., 44.]));
        assert_eq!(bottom["z"], 2);
    }
    assert_eq!(
        contexts[3]["last_tool_result"]["result"]["changed_ids"],
        json!(["top"])
    );
    assert_eq!(
        contexts[4]["last_tool_result"]["result"]["changed_count"],
        0
    );
    assert_eq!(contexts[4]["recent_reads"], json!([]));
    for commit in contexts[4]["run_progress"]["recent_commits"]
        .as_array()
        .unwrap()
    {
        assert!(commit.get("child_layout").is_none());
    }
}

fn sidebar_change(round: usize) -> Value {
    let mut rows: Vec<_> = (0..16)
        .map(|i| json!({"id":format!("item-{i}"),"y":i*5+round*80}))
        .collect();
    rows.push(json!({"id":"nav","width":110+round}));
    if round != 0 {
        return tool("update", json!({"updates":rows}));
    }
    for (i, row) in rows.iter_mut().enumerate() {
        row["parent"] = json!("card");
        row["type"] = json!(if i == 16 { "frame" } else { "rectangle" });
        if i < 16 {
            row["width"] = json!(100);
        }
        row["height"] = json!(3);
        row["fill"] = json!("#234567");
    }
    tool("create", json!({"nodes":rows}))
}

fn subtitle(fill: &str) -> Value {
    tool(
        "create",
        json!({"nodes":[{
            "id":"sub","parent":"card","name":"Subtitle","x":12,"y":16,
            "width":215,"height":32,"fill":fill,"z":1,
            "type":"text","size":16,"text":"Monthly revenue"
        }]}),
    )
}
