use super::*;

fn signup() -> Value {
    json!({"id":"signup","name":"注册页","x":280,"y":0,"width":256,"height":256,
        "z":0,"fill":"#101827","type":"artboard"})
}

fn form() -> Value {
    json!({"id":"form","parent":"signup","name":"注册表单","x":100,"y":12,
        "width":144,"height":232,"z":1,"fill":"#FFFFFF44","type":"frame"})
}

#[test]
fn icons_land_with_their_parent_as_editable_vectors_or_not_at_all() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (mut stream, _) = author_request(&listener);
        let mut batch = json!({"nodes":[signup(),form(),
            {"type":"icon","icon":"mail","id":"address","parent":"form","x":12,"y":12,"z":2,"size":20,"fill":"#ffffff"},
            {"type":"icon","icon":"unknown","id":"secret","parent":"form","x":12,"y":48,"z":2,"size":24,"fill":"#ff9900"}
        ]});
        for (symbol, size, x, field) in [
            ("unknown", 24, 12, "icon"),
            ("lock", 0, 12, "size"),
            ("lock", 24, 1_000_001, "x"),
        ] {
            batch["nodes"][3]["icon"] = json!(symbol);
            batch["nodes"][3]["size"] = json!(size);
            batch["nodes"][3]["x"] = json!(x);
            serve(stream, vec![tool("create", batch.clone())]);
            let (next, ctx) = author_request(&listener);
            assert_eq!(ctx["revision"], 0);
            assert_eq!(
                ctx["last_tool_result"]["error"]["path"],
                format!("create.nodes[3].{field}")
            );
            stream = next;
        }
        batch["nodes"][3]["x"] = json!(12);
        serve(stream, vec![tool("create", batch)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1, "{}", ctx["last_tool_result"]["result"]);
        let nodes = ctx["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 4);
        let lock = nodes.iter().find(|n| n["id"] == "secret").unwrap();
        assert_eq!(lock["parent"], "form");
        assert_eq!(lock["content"]["kind"], "path");
        let d = lock["content"]["d"].as_str().unwrap();
        assert!(d.starts_with('M') && d.len() < 2048);
        serve(stream, vec![answer("完成")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    check_icon_history(host, path);
}

fn check_icon_history(mut host: Host, path: PathBuf) {
    let original = host.snapshot().unwrap().scene;
    assert!(String::from_utf8_lossy(&original.svg()).contains("<path"));
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    host.handle(Command::Redo).unwrap();
    drop(host);
    let mut host = Host::open(&path).unwrap();
    let reopened = host.snapshot().unwrap();
    assert_eq!(reopened.revision, 3);
    assert_eq!(reopened.scene.png(512).unwrap(), original.png(512).unwrap());
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    let config: Value = serde_json::from_str(&view.grants[0].configuration().unwrap()).unwrap();
    let path_ipc = config["mcpServers"]["opendesign"]["env"]["OD_MCP_ENDPOINT"]
        .as_str()
        .unwrap();
    let request = json!({"name":"get_asset","arguments":{
        "design_id":view.current.design,"revision":view.revision,"id":"secret"
    }});
    #[cfg(windows)]
    let mut stream = fs::File::options()
        .read(true)
        .write(true)
        .open(path_ipc)
        .unwrap();
    #[cfg(unix)]
    let mut stream = std::os::unix::net::UnixStream::connect(path_ipc).unwrap();
    writeln!(stream, "{request}").unwrap();
    let line = std::io::BufRead::lines(std::io::BufReader::new(stream))
        .next()
        .unwrap()
        .unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    let asset = &response["structuredContent"];
    assert_eq!(asset["mimeType"], "image/svg+xml");
    assert!(asset["svg"].as_str().unwrap().contains("<path"));
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn adjust_button_label_without_replacing_its_text_or_style() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        let label = json!({"id":"rc-btn-label","name":"注册按钮","parent":"form",
            "x":16,"y":30,"width":112,"height":21,"z":1,"fill":"#112233",
            "type":"text","text":"Create account","size":15,"bold":true});
        let batch = json!({"nodes":[signup(),form(),label]});
        serve(stream, vec![tool("create", batch)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1);
        let mut expected = ctx["nodes"].clone();
        let label = expected
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|n| n["id"] == "rc-btn-label")
            .unwrap();
        label["width"] = json!(124.0);
        label["x"] = json!(10.0);
        let update = json!({"updates":[{"id":"rc-btn-label","width":124,"x":10}]});
        serve(stream, vec![tool("update", update)]);
        let (stream, ctx) = author_request(&listener);
        serve(stream, vec![answer("已调整")]);
        assert_eq!(ctx["revision"], 2, "{}", ctx["last_tool_result"]["result"]);
        assert_eq!(ctx["nodes"], expected);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert!(
        host.snapshot()
            .unwrap()
            .messages
            .iter()
            .all(|m| m.role != "retry")
    );
    drop(host);
    assert_eq!(Host::open(&path).unwrap().snapshot().unwrap().revision, 2);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn bad_adjustments_report_the_offending_entry_and_commit_only_after_correction() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![tool("create", json!({"nodes":[signup(),form()]}))],
        );
        let (mut stream, _) = author_request(&listener);
        for (bad, field, code) in [
            (
                json!({"id":"form","props":{"width":124}}),
                "props",
                "invalid_arguments",
            ),
            (
                json!({"id":"missing","width":124}),
                "id",
                "invalid_arguments",
            ),
            (json!({"id":"form","width":-5}), "width", "out_of_range"),
            (
                json!({"id":"signup","width":124}),
                "id",
                "invalid_arguments",
            ),
            (json!({"id":"form"}), "", "invalid_arguments"),
        ] {
            let update = json!({"updates":[{"id":"signup","x":410},bad]});
            serve(stream, vec![tool("update", update)]);
            let (next, ctx) = author_request(&listener);
            stream = next;
            check_adjustment_issue(&ctx["last_tool_result"]["error"], field, code);
            assert_eq!(ctx["revision"], 1);
            assert_eq!(ctx["nodes"][1]["x"], 280.0);
        }
        let update = json!({"updates":[{"id":"signup","x":410},{"id":"form","width":124}]});
        serve(stream, vec![tool("update", update)]);
        let (stream, ctx) = author_request(&listener);
        serve(stream, vec![answer("修改完成")]);
        assert_eq!(ctx["revision"], 2);
        assert_eq!(ctx["nodes"][1]["x"], 410.0);
        assert_eq!(ctx["nodes"][0]["width"], 124.0);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
}

fn check_adjustment_issue(issue: &Value, field: &str, code: &str) {
    assert_eq!(issue["code"], code);
    let path = format!("update.updates[1].{field}");
    assert_eq!(issue["path"], path.trim_end_matches('.'));
    if code == "invalid_arguments" {
        let hint = issue["recovery"].as_str().unwrap();
        assert!(hint.contains("Patch existing"));
    }
}

#[test]
fn direct_changes_append_a_board_and_edit_without_empty_lists() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#112233")]);
        let (stream, ctx) = author_request(&listener);
        let original = &ctx["nodes"][0];
        let add = json!({"nodes":[signup()],"label":"新增注册页"});
        serve(stream, vec![tool("create", add)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 2);
        assert_eq!(ctx["artboards"].as_array().unwrap().len(), 2);
        serve(stream, vec![tool("create", json!({"nodes":[form()]}))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 3);
        assert_eq!(ctx["nodes"][1]["parent"], "signup");
        serve(stream, vec![tool("delete", json!({"ids":["form"]}))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 4);
        assert_eq!(
            ctx["last_tool_result"]["result"]["removed_ids"],
            json!(["form"])
        );
        assert_eq!(ctx["last_tool_result"]["result"]["changed_count"], 0);
        assert_eq!(ctx["last_tool_result"]["result"]["layout"], json!([]));
        assert_eq!(ctx["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(&ctx["nodes"][0], original);
        serve(stream, vec![answer("已修改")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 4);
    assert!(
        state
            .messages
            .iter()
            .all(|m| m.role != "retry" && m.role != "failed")
    );
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    host.handle(Command::Redo).unwrap();
    drop(host);
    assert_eq!(Host::open(&path).unwrap().snapshot().unwrap().revision, 6);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn invalid_batches_return_paths_and_never_partially_write() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("create", json!({"nodes":[]}))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        assert_eq!(
            ctx["last_tool_result"]["error"]["code"],
            "invalid_batch_size"
        );
        let mut bad = form();
        bad["width"] = json!("144px");
        serve(
            stream,
            vec![tool("create", json!({"nodes":[signup(),bad]}))],
        );
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 0);
        assert_eq!(ctx["total_nodes"], 0);
        let issue = &ctx["last_tool_result"]["error"];
        assert_eq!(issue["code"], "invalid_arguments");
        assert_eq!(issue["path"], "create.nodes[1].width");
        assert_eq!(issue["expected"], "number");
        assert_eq!(issue["actual"], "string");
        assert!(
            issue["recovery"]
                .as_str()
                .unwrap()
                .contains("nodes[1].width")
        );
        serve(
            stream,
            vec![tool("create", json!({"nodes":[signup(),form()]}))],
        );
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1);
        assert_eq!(ctx["total_nodes"], 2);
        serve(stream, vec![answer("已补上表单")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    assert_eq!(Host::open(&path).unwrap().snapshot().unwrap().revision, 1);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn repeated_unknown_field_allows_a_reply_without_writing() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![tool("create", json!({"nodes":[signup()]}))]);
        for _ in 0..2 {
            let (stream, ctx) = author_request(&listener);
            assert_eq!(ctx["revision"], 1);
            let args = json!({"nodes":[form()],"operation":{}});
            serve(stream, vec![tool("create", args)]);
        }
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["last_tool_result"]["error"]["path"], "create.operation");
        serve(stream, vec![answer("未写入")]);
        listener
    });
    until(&mut host, |h| !h.running());
    let listener = provider.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let state = host.snapshot().unwrap();
    assert_eq!(state.revision, 1);
    assert_eq!(
        state.messages.iter().filter(|m| m.role == "retry").count(),
        2
    );
    let last = state.messages.last().unwrap();
    assert_eq!(last.role, "status");
    listener.set_nonblocking(false).unwrap();
    continue_after_failure(&mut host, listener);
    host.handle(Command::Undo).unwrap();
    assert!(!host.snapshot().unwrap().scene.empty());
    drop(host);
    assert_eq!(Host::open(&path).unwrap().snapshot().unwrap().revision, 3);
    fs::remove_dir_all(path).unwrap();
}

fn continue_after_failure(host: &mut Host, listener: TcpListener) {
    let state = host.snapshot().unwrap();
    host.handle(Command::Send(Request {
        conversation: state.current.id,
        scope: Selection {
            design: state.current.design,
            base: 1,
            ids: vec![],
        },
        restrict: false,
        region: None,
        text: "接着补完注册表单".into(),
        model: state.activity.first_model().unwrap(),
    }))
    .unwrap();
    let provider = thread::spawn(move || {
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 1);
        assert_eq!(ctx["nodes"][0]["id"], "signup");
        assert_eq!(
            ctx["conversation"].as_array().unwrap().last().unwrap()["body"],
            "接着补完注册表单"
        );
        assert_eq!(ctx["prior_edits"][0]["revision"], 1);
        assert_eq!(ctx["run_progress"]["recent_commits"], json!([]));
        assert!(ctx["last_tool_result"].is_null());
        serve(stream, vec![tool("create", json!({"nodes":[form()]}))]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 2);
        assert_eq!(ctx["artboards"].as_array().unwrap().len(), 1);
        assert_eq!(ctx["nodes"][0]["parent"], "signup");
        serve(stream, vec![answer("已补上表单")]);
    });
    until(host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(
        host.snapshot().unwrap().messages.last().unwrap().role,
        "status"
    );
}

fn place_photo(asset: &Value, right: f32) -> Value {
    tool(
        "create",
        json!({"nodes":[{
            "id":"photo","name":"图片","parent":"card","x":32,"y":32,"width":192,"height":192,
            "z":1,"fill":"#ffffff","type":"image","asset":asset,"fit":"cover",
            "crop":{"left":0.5,"right":right,"top":0.0,"bottom":1.0}
        }]}),
    )
}

fn check_photo_sampling(listener: &TcpListener, stream: TcpStream, receipt: &Value) {
    serve(stream, vec![tool("inspect", json!({"ids":["photo"]}))]);
    let (stream, inspection) = author_request(listener);
    let review = tool("review", json!({"ids":["card"],"domain":"poster"}));
    serve(stream, vec![review]);
    let (stream, _) = listener.accept().unwrap();
    let body = receive(&stream);
    serve(stream, vec![answer("图像放大三倍。")]);
    let (stream, _) = author_request(listener);
    serve(stream, vec![answer("已取右半边")]);
    let metrics = json!({"asset_px":[128,128],"crop_px":[64,128],"scale_xy":[3.,3.]});
    assert_eq!(
        receipt["reference_material"][0]["asset_px"],
        json!([128, 128])
    );
    assert_eq!(
        receipt["last_tool_result"]["result"]["layout"][0]["image_metrics"],
        metrics
    );
    assert_eq!(
        inspection["last_tool_result"]["result"]["items"][0]["image_metrics"],
        metrics
    );
    let ctx = chat_context(&body);
    let images = &ctx["design_captures"][0]["poster_images"];
    assert_eq!(images["truncated"], false);
    assert_eq!(
        images["items"],
        json!([{"world_xywh":[32.,32.,192.,192.],"image_metrics":metrics}])
    );
}

#[test]
fn authorized_reference_can_be_reframed_after_a_rejected_crop() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#fffefd")]);
        let (stream, _) = author_request(&listener);
        serve(stream, vec![answer("色卡")]);
        let (stream, ctx) = author_request(&listener);
        let asset = &ctx["reference_material"][0]["asset"];
        assert!(asset.is_string());
        serve(stream, vec![place_photo(asset, 0.25)]);
        let (stream, error) = author_request(&listener);
        assert_eq!(error["revision"], 1);
        let issue = &error["last_tool_result"]["error"];
        assert_eq!(issue["path"], "create.nodes[0].crop.right");
        assert!(issue["expected"]["minimum"].as_f64().unwrap() > 0.5);
        serve(stream, vec![place_photo(asset, 1.0)]);
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["revision"], 2);
        assert_eq!(ctx["nodes"][1]["content"]["crop"]["left"], 0.5);
        assert_eq!(&ctx["nodes"][1]["content"]["asset"], asset);
        check_photo_sampling(&listener, stream, &ctx);
    });
    until(&mut host, |h| !h.running());
    let view = host.snapshot().unwrap();
    let png = view.scene.png(128).unwrap();
    host.handle(Command::Reference(
        view.current.id.clone(),
        application::Reference::Clipboard(png),
    ))
    .unwrap();
    host.handle(Command::Send(Request {
        conversation: view.current.id,
        scope: Selection {
            design: view.current.design,
            base: 1,
            ids: vec![],
        },
        restrict: false,
        region: None,
        text: "插入参考图，只保留右半边".into(),
        model: view.activity.first_model().unwrap(),
    }))
    .unwrap();
    assert!(host.snapshot().unwrap().attachments.is_empty());
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
