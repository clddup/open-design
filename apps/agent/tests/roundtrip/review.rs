use super::*;

pub(super) fn next_request(listener: &TcpListener) -> (TcpStream, Value) {
    let (stream, _) = listener.accept().unwrap();
    let body = receive(&stream);
    (stream, body)
}

pub(super) fn image(body: &Value, number: usize) -> &str {
    body["messages"][1]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|part| part["image_url"]["url"].as_str())
        .nth(number - 1)
        .unwrap()
}

#[test]
fn logo_proof_precedes_user_references_without_replacing_or_reordering_them() {
    let (mut host, listener, path) = create();
    let setup = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#aa4400")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![answer("created")]);
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = setup.join().unwrap();
    let state = host.snapshot().unwrap();
    host.handle(Command::Reference(
        state.current.id,
        application::Reference::Clipboard(state.scene.png(80).unwrap()),
    ))
    .unwrap();
    host.handle(Command::Send(request(&host, "看一下小尺寸")))
        .unwrap();
    let provider = thread::spawn(move || {
        let (stream, author) = next_request(&listener);
        let check = tool("review", json!({"ids":["card","card"],"domain":"logo"}));
        serve(stream, vec![check.clone()]);
        let (stream, review) = next_request(&listener);
        serve(stream, vec![answer("检查了小尺寸")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![check]);
        let (stream, repeated) = next_request(&listener);
        serve(stream, vec![answer("已复核")]);
        (author, review, repeated)
    });
    until(&mut host, |h| !h.running());
    let (author, review, repeated) = provider.join().unwrap();
    drop(host);
    let snapshot = Host::open(&path).unwrap().snapshot().unwrap();
    fs::remove_dir_all(path).unwrap();
    check_proof(&author, &review, &repeated);
    let scope = snapshot
        .messages
        .iter()
        .find_map(|m| m.review_scope.as_ref())
        .unwrap();
    assert_eq!(scope.domain, "logo");
    assert_eq!(scope.targets, ["card"]);
    let mut captures = snapshot.messages.iter().filter(|m| m.role == "capture");
    let files = &captures.next().unwrap().references;
    assert_eq!(files.len(), 2);
    assert_eq!(files[1].name, "标志缩放对照");
    assert!(captures.next().is_none());
}

fn check_proof(author: &Value, review: &Value, repeated: &Value) {
    assert!(review.get("tools").is_none());
    assert!(review["messages"][0].to_string().contains("logo_proof"));
    let ctx = chat_context(review);
    assert_eq!(ctx["domain"], "logo");
    assert_eq!(ctx["design_captures"].as_array().unwrap().len(), 1);
    assert_eq!(ctx["design_captures"][0]["image_number"], 1);
    assert_eq!(
        ctx["logo_proof"],
        json!({"image_number":2,"long_edges_px":[32,64,128]})
    );
    assert_eq!(ctx["reference_material"][0]["image_number"], 3);
    for (request, first_reference) in [(author, 2), (review, 3), (repeated, 2)] {
        let parts = &request["messages"][1]["content"];
        let divider = parts[first_reference]["text"]
            .as_str()
            .expect("missing image boundary");
        assert!(divider.contains("revision 1"));
        assert!(divider.contains(&format!("Image {first_reference}")));
        assert!(divider.contains("reference"));
        assert_eq!(parts[first_reference - 1]["type"], "image_url");
        assert_eq!(parts[first_reference + 1]["type"], "image_url");
    }
    assert!(image(review, 1) == image(author, 1));
    assert!(image(review, 2).starts_with("data:image/png;base64,iVBOR"));
    assert!(image(review, 2) != image(review, 1));
    assert!(image(review, 3) == image(author, 2));
    assert!(repeated["tools"].is_array());
    let result = &chat_context(repeated)["last_tool_result"]["result"];
    assert_eq!(result["reused"], true);
    assert_eq!(result["domain"], "logo");
    assert_eq!(result["targets"], json!(["card"]));
}

#[test]
fn same_revision_and_target_do_not_share_verdicts_across_domains() {
    compare_reviews(["web", "logo"]);
    compare_reviews(["mobile", "poster"]);
}

fn compare_reviews(domains: [&'static str; 2]) {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#997711")]);
        for domain in domains {
            let (stream, _) = author_request(&listener);
            serve(
                stream,
                vec![tool("review", json!({"ids":["card"],"domain":domain}))],
            );
            let (stream, review) = next_request(&listener);
            let ctx = chat_context(&review);
            assert!(review.get("tools").is_none());
            assert_eq!(ctx["domain"], domain);
            assert_eq!(ctx["revision"], 1);
            assert_eq!(ctx.get("logo_proof").is_some(), domain == "logo");
            let layout = ctx["design_captures"][0].get("mobile_layout");
            assert_eq!(layout.is_some(), domain == "mobile");
            let components = ctx["design_captures"][0].get("web_components");
            assert_eq!(components.is_some(), domain == "web");
            let instructions = review["messages"][0].to_string();
            for (name, focus) in [
                ("logo", "logo_proof"),
                ("web", "primary task from navigation"),
                ("mobile", "spacing between touch targets"),
                ("poster", "local contrast"),
            ] {
                assert_eq!(instructions.contains(focus), domain == name);
            }
            serve(stream, vec![answer(domain)]);
        }
        let (stream, final_ctx) = author_request(&listener);
        serve(stream, vec![answer("已比较")]);
        final_ctx
    });
    until(&mut host, |h| !h.running());
    let ctx = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(
        ctx["last_tool_result"]["result"]["visual_review"],
        domains[1]
    );
    assert_eq!(ctx["last_tool_result"]["result"]["domain"], domains[1]);
    assert!(ctx["last_tool_result"]["result"].get("reused").is_none());
}

#[test]
fn review_of_overlapping_boards_uses_the_requested_board_pixels() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#ff0000")]);
        let (stream, red) = next_request(&listener);
        let put = json!({"nodes":[{"id":"blue","name":"Blue","x":0,"y":0,
            "width":256,"height":256,"fill":"#0000ff","z":1,"type":"artboard"}]});
        serve(stream, vec![tool("create", put)]);
        let (stream, blue) = next_request(&listener);
        serve(stream, vec![tool("review", json!({"ids":["card","blue"]}))]);
        let (stream, review) = next_request(&listener);
        serve(stream, vec![answer("已比较两个画板。")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("review", json!({"ids":["blue","card"]}))]);
        let (stream, ctx) = author_request(&listener);
        serve(stream, vec![answer("已完成。")]);
        assert_eq!(ctx["last_tool_result"]["result"]["reused"], true);
        assert_eq!(
            ctx["last_tool_result"]["result"]["targets"],
            json!(["card", "blue"])
        );
        (red, blue, review)
    });
    until(&mut host, |h| !h.running());
    let (red, blue, review) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert!(review.get("tools").is_none());
    assert!(image(&red, 1) != image(&blue, 1));
    assert!(
        image(&review, 1) == image(&red, 1),
        "first capture is not the red board"
    );
    assert!(image(&review, 2) == image(&blue, 1));
}

#[test]
fn repeated_review_returns_cached_feedback_without_pausing_and_new_brief_refreshes_it() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        serve(critique(&listener), vec![answer("可调整色调")]);
        for _ in 0..2 {
            let (stream, _) = author_request(&listener);
            serve(stream, vec![tool("review", json!({"ids":["card"]}))]);
        }
        let (stream, repeated) = author_request(&listener);
        let receipt = &repeated["last_tool_result"];
        assert_eq!(receipt["result"]["visual_review"], "可调整色调");
        assert_eq!(repeated["last_tool_result"]["tool"], "review");
        assert_eq!(receipt["notices"][0]["previous_matches"], 2);
        serve(stream, vec![answer("已复核。")]);
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert_eq!(state.messages.last().unwrap().role, "status");
    assert_eq!(
        state.messages.iter().filter(|m| m.role == "review").count(),
        1
    );
    host.handle(Command::Send(request(&host, "只看对比度")))
        .unwrap();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("review", json!({"ids":["card"]}))]);
        let (stream, review) = next_request(&listener);
        serve(stream, vec![answer("对比度足够")]);
        let (stream, result) = author_request(&listener);
        serve(stream, vec![answer("已检查。")]);
        (review, result)
    });
    until(&mut host, |h| !h.running());
    let (review, result) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert!(review.get("tools").is_none());
    assert_eq!(chat_context(&review)["user_brief"][1], "只看对比度");
    assert_eq!(result["last_tool_result"]["result"]["reviewed_revision"], 1);
    assert_eq!(
        result["last_tool_result"]["result"]["visual_review"],
        "对比度足够"
    );
}

#[test]
fn repeated_review_uses_one_critique_until_an_edit_changes_the_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        serve(critique(&listener), vec![answer("建议降低亮度")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("review", json!({"ids":["card"]}))]);
        let (stream, repeated) = next_request(&listener);
        if repeated.get("tools").is_none() {
            serve(stream, vec![answer("重复的调用")]);
            let (stream, _) = author_request(&listener);
            serve(stream, vec![answer("结束")]);
            return None;
        }
        serve(stream, vec![recolor("#886600")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("review", json!({"ids":["card"]}))]);
        let (stream, fresh) = next_request(&listener);
        serve(stream, vec![answer("新版本色彩合适")]);
        let (stream, result) = author_request(&listener);
        serve(stream, vec![answer("已调暗。")]);
        Some((chat_context(&repeated), fresh, result))
    });
    until(&mut host, |h| !h.running());
    let result = provider.join().unwrap();
    let state = host.snapshot().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let (repeated, fresh, result) = result.expect("duplicate independent review request");
    assert_eq!(repeated["run_progress"]["repeated_read"], true);
    assert_eq!(
        repeated["last_tool_result"]["result"]["visual_review"],
        "建议降低亮度"
    );
    assert_eq!(repeated["last_tool_result"]["result"]["reused"], true);
    assert!(fresh.get("tools").is_none());
    assert_eq!(chat_context(&fresh)["revision"], 2);
    assert_eq!(
        result["last_tool_result"]["result"]["visual_review"],
        "新版本色彩合适"
    );
    assert_eq!(result["run_progress"]["repeated_read"], false);
    for role in ["capture", "review"] {
        assert_eq!(state.messages.iter().filter(|m| m.role == role).count(), 2);
    }
}

fn mobile_screen() -> Value {
    let nodes = json!([
        {"id":"screen","name":"Phone","x":-20,"y":300,"width":390,"height":844,
         "fill":"#ffffff","z":0,"type":"artboard"},
        {"id":"footer","parent":"screen","name":"Private layer","x":20,"y":740,"width":350,
         "height":70,"fill":"#eeeeee","z":1,"type":"frame",
         "layout":{"stack":{"axis":"column","padding":[20,0,0,10]}}},
        {"id":"button","parent":"footer","name":"Private button","x":0,"y":0,"width":330,
         "height":60,"fill":"#112233","z":0,"type":"rectangle"},
        {"id":"invisible","parent":"screen","name":"Outside","x":0,"y":900,"width":200,
         "height":80,"fill":"#ffffff","z":2,"type":"frame"},
        {"id":"overlap","name":"Other","x":-20,"y":300,"width":390,"height":844,
         "fill":"#aaaaaa","z":2,"type":"artboard"},
        {"id":"foreign","parent":"overlap","name":"Other label","x":0,"y":0,"width":100,
         "height":30,"fill":"#112233","z":1,"type":"text","text":"Other","size":14}
    ]);
    tool("create", json!({"nodes":nodes}))
}

fn serve_edit_in_chunks(stream: TcpStream, listener: &TcpListener, event: Value) {
    let raw = event["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"]
        .as_str()
        .unwrap();
    let args: Value = serde_json::from_str(raw).unwrap();
    let put = args["nodes"].as_array().unwrap();
    let mut pending = put.to_vec();
    let mut ordered: Vec<Value> = Vec::with_capacity(pending.len());
    while let Some(index) = pending.iter().position(|node| {
        node["parent"]
            .as_str()
            .is_none_or(|parent| ordered.iter().any(|existing| existing["id"] == parent))
    }) {
        ordered.push(pending.remove(index));
    }
    ordered.extend(pending);
    let mut stream = Some(stream);
    for (index, chunk) in ordered.chunks(8).enumerate() {
        let mut next = args.clone();
        next["nodes"] = json!(chunk);
        serve(stream.take().unwrap(), vec![tool("create", next)]);
        if index + 1 < ordered.len().div_ceil(8) {
            stream = Some(author_request(listener).0);
        }
    }
}

fn review_board(edit: Value, other: &'static str, domain: &'static str) -> Value {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve_edit_in_chunks(stream, &listener, edit);
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![tool(
                "review",
                json!({"ids":["screen",other],"domain":domain}),
            )],
        );
        let (stream, review) = next_request(&listener);
        serve(stream, vec![answer("检查完成。")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![answer("已复核")]);
        chat_context(&review)
    });
    until(&mut host, |h| !h.running());
    let ctx = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    ctx
}

#[test]
fn logo_review_counts_only_pixels_changed_by_paths_on_this_board() {
    let mark = json!({"id":"emblem","name":"Private","parent":"screen","x":0,"y":0,
        "width":64,"height":64,"fill":"#000000","z":0,
        "type":"path","d":"M0 0H64V64H0Z"});
    for (cover, expected) in [(false, [256, 1024, 4096]), (true, [0, 0, 0])] {
        let nodes = json!([
            {"id":"screen","name":"Logo","x":80,"y":-32,"width":128,"height":128,
             "fill":"#ffffff","z":0,"type":"artboard"},
            mark,
            {"id":"cover","name":"Cover","parent":"screen","x":if cover {0} else {64},"y":0,
             "width":64,"height":64,"fill":"#112233","z":1,"type":"rectangle"},
            {"id":"overlap","name":"Other","x":80,"y":-32,"width":128,"height":128,
             "fill":"#aaaaaa","z":1,"type":"artboard"}
        ]);
        let ctx = review_board(tool("create", json!({"nodes":nodes})), "cover", "logo");
        let captures = &ctx["design_captures"];
        assert_eq!(captures[0]["logo_path_pixels"], json!(expected));
        assert!(captures[1].get("logo_path_pixels").is_none());
        assert!(!ctx.to_string().contains("Private"));
    }
}

#[test]
fn mobile_review_measures_clipped_layout_only_on_the_requested_full_board() {
    let ctx = review_board(mobile_screen(), "footer", "mobile");
    let captures = &ctx["design_captures"];
    let layout = &captures[0]["mobile_layout"];
    assert_eq!(
        layout["boxes"],
        json!([
            ["container", 20., 740., 350., 70., 34.],
            ["shape", 30., 760., 330., 50., 34.]
        ])
    );
    assert_eq!(layout["truncated"], false);
    assert!(!ctx.to_string().contains("Private"));
    assert!(captures[1].get("mobile_layout").is_none());
}

#[test]
fn dense_mobile_sample_keeps_the_edges_and_skips_transformed_boards() {
    let mut nodes = vec![
        json!({"id":"screen","name":"Phone","x":0,"y":0,"width":390,"height":844,
                "fill":"#ffffff","z":0,"type":"artboard"}),
        json!({"id":"tilt","name":"Phone","x":420,"y":0,"width":390,"height":844,
                "fill":"#ffffff","z":1,"appearance":{"rotation":10},"type":"artboard"}),
    ];
    for row in 0..53 {
        nodes.push(
            json!({"id":format!("layer-{row}"),"parent":"screen","name":"Row",
                "x":10,"y":row*16,"width":300,"height":12,"fill":"#113355",
                "z":row,"type":"rectangle"}),
        );
    }
    let ctx = review_board(tool("create", json!({"nodes":nodes})), "tilt", "mobile");
    let captures = &ctx["design_captures"];
    let layout = &captures[0]["mobile_layout"];
    let boxes = layout["boxes"].as_array().unwrap();
    assert_eq!(layout["truncated"], true);
    assert_eq!(boxes.len(), 48);
    assert_eq!(boxes[0][2], 0.);
    assert_eq!(boxes[47][5], 0.);
    assert!(captures[1].get("mobile_layout").is_none());
}

fn web_screen(count: usize) -> Value {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/reusable.json")).unwrap();
    let mut nodes = fixture["nodes"].as_object().unwrap().clone();
    nodes["screen"]["x"] = json!(-170);
    nodes["screen"]["y"] = json!(100);
    nodes["screen"]["height"] = json!(count * 68 + 48);
    for i in 2..count {
        let mut row = nodes["secondary"].clone();
        row["id"] = json!(format!("copy-{i}"));
        row["z"] = json!(i + 1);
        nodes.insert(format!("copy-{i}"), row);
    }
    let put: Vec<_> = nodes.into_values().map(repairs::fixture_node).collect();
    tool("create", json!({"nodes":put}))
}

#[test]
fn web_review_groups_actual_component_placements_without_library_details() {
    let ctx = review_board(web_screen(2), "primary", "web");
    let captures = &ctx["design_captures"];
    let layout = &captures[0]["web_components"];
    assert_eq!(
        layout["groups"],
        json!([[[30., 24., 340., 56.], [30., 92., 340., 56.]]])
    );
    assert_eq!(layout["truncated"], false);
    assert!(captures[1].get("web_components").is_none());
    for private in ["private", "button", "secondary", "label"] {
        assert!(!ctx.to_string().contains(private), "{private}");
    }
}

#[test]
fn dense_web_review_caps_component_boxes_and_marks_the_sample() {
    let ctx = review_board(web_screen(55), "primary", "web");
    let layout = &ctx["design_captures"][0]["web_components"];
    assert_eq!(layout["truncated"], true);
    assert_eq!(layout["groups"][0].as_array().unwrap().len(), 48);
}
