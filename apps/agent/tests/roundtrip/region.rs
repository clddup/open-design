use super::*;

fn large_nodes() -> Vec<Value> {
    let mut nodes = vec![
        json!({"id":"board","name":"Overview","x":-200,"y":50,"width":600,"height":320,
            "fill":"#ffffff","z":0,"content":{"kind":"artboard"}}),
        json!({"id":"z-panel","name":"Panel","parent":"board","x":300,"y":70,
            "width":200,"height":80,"fill":"#eeeeee","z":140,"content":{"kind":"frame"}}),
        json!({"id":"z-title","name":"Title","parent":"z-panel","x":10,"y":12,
            "width":80,"height":24,"fill":"#111111","z":1,
            "content":{"kind":"text","text":"Nova","size":14}}),
    ];
    nodes.extend((0..130).map(|i| {
        json!({
            "id":format!("line-{i:03}"),"name":"Line","parent":"board","x":0,"y":i,
            "width":100,"height":1,"fill":"#112233","z":i,"content":{"kind":"rectangle"}
        })
    }));
    nodes
}

fn setup() -> (Host, TcpListener, PathBuf) {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let nodes = large_nodes();
        for chunk in nodes.chunks(8) {
            let (stream, _) = author_request(&listener);
            serve(stream, vec![tool("edit", json!({"changes":{"put":chunk}}))]);
        }
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![tool(
                "edit",
                json!({"changes":[{"id":"line-129","width":84}]}),
            )],
        );
        let (stream, _) = author_request(&listener);
        serve(stream, vec![answer("已创建。")]);
        listener
    });
    until(&mut host, |h| !h.running());
    (host, provider.join().unwrap(), path)
}

#[test]
fn drawn_region_locates_layers_beyond_the_sample_and_tracks_edits() {
    let (mut host, listener, path) = setup();
    let base = host.snapshot().unwrap().revision;
    let mut req = request(&host, "把这里的标题右移");
    req.region = Some([105., 128., 20., 20.]);
    host.handle(Command::Send(req)).unwrap();
    let provider = thread::spawn(move || {
        let (stream, before) = author_request(&listener);
        serve(
            stream,
            vec![tool("edit", json!({"changes":[{"id":"z-title","x":72}]}))],
        );
        let (stream, after) = author_request(&listener);
        serve(stream, vec![answer("已右移。")]);
        (before, after)
    });
    until(&mut host, |h| !h.running());
    let (before, after) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(before["focus_image_number"], 2);
    assert_eq!(before["focus_world_xywh"], json!([105., 128., 20., 20.]));
    assert_eq!(before["selected"], json!([]));
    assert_eq!(before["only_edit_selection"], false);
    let nodes = before["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 120);
    for id in ["z-title", "z-panel", "line-129"] {
        assert!(nodes.iter().any(|n| n["id"] == id), "missing {id}");
    }
    let region = &before["region_objects"];
    assert_eq!(region["truncated"], false);
    assert_eq!(
        region["items"][0],
        json!({"id":"z-title","parent":"z-panel","world_xywh":[110.,132.,80.,24.]})
    );
    assert_eq!(after["revision"], base + 1);
    let items = after["region_objects"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "z-panel");
    assert_eq!(items[1]["id"], "board");
}

#[test]
fn dense_region_is_bounded_and_does_not_expand_edit_permissions() {
    let (mut host, listener, path) = setup();
    let base = host.snapshot().unwrap().revision;
    let mut req = request(&host, "仅调整已选标题");
    req.scope.ids.push("z-title".into());
    req.restrict = true;
    req.region = Some([-200., 50., 100., 130.]);
    host.handle(Command::Send(req)).unwrap();
    let provider = thread::spawn(move || {
        let (stream, ctx) = author_request(&listener);
        serve(
            stream,
            vec![tool("edit", json!({"changes":[{"id":"line-129","x":8}]}))],
        );
        let (stream, rejected) = author_request(&listener);
        serve(stream, vec![answer("未更改选区外的对象。")]);
        (ctx, rejected)
    });
    until(&mut host, |h| !h.running());
    let (ctx, rejected) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let region = &ctx["region_objects"];
    assert_eq!(region["items"].as_array().unwrap().len(), 32);
    assert_eq!(region["truncated"], true);
    assert_eq!(region["items"][0]["id"], "line-129");
    assert_eq!(ctx["selected"][0]["id"], "z-title");
    assert_eq!(ctx["only_edit_selection"], true);
    assert!(rejected["last_tool_result"]["failed"].is_string());
    assert_eq!(rejected["revision"], base);
}

#[test]
fn selected_panel_includes_its_contents_before_any_inspection() {
    let (mut host, listener, path) = setup();
    let base = host.snapshot().unwrap().revision;
    let mut req = request(&host, "把选中的侧栏标题右移");
    req.scope.ids.push("z-panel".into());
    req.restrict = true;
    host.handle(Command::Send(req)).unwrap();
    let provider = thread::spawn(move || {
        let (stream, before) = author_request(&listener);
        serve(
            stream,
            vec![tool("edit", json!({"changes":[{"id":"z-title","x":72}]}))],
        );
        let (stream, after) = author_request(&listener);
        serve(stream, vec![answer("侧栏标题已右移。")]);
        (before, after)
    });
    until(&mut host, |h| !h.running());
    let (before, after) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, base + 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for (ctx, x) in [(before, 10.), (after, 72.)] {
        let nodes = ctx["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 120);
        assert!(
            nodes
                .iter()
                .any(|n| n["id"] == "z-title" && n["content"]["text"] == "Nova")
        );
        assert_eq!(ctx["selected_ids"], json!(["z-panel"]));
        assert_eq!(
            ctx["selection_descendants"],
            json!({"ids":["z-title"],"truncated":false})
        );
        let geometry = ctx["resolved_geometry"].as_array().unwrap();
        let title = geometry.iter().find(|g| g["id"] == "z-title").unwrap();
        assert_eq!(title["local_xywh"], json!([x, 12., 80., 24.]));
    }
}

#[test]
fn large_selection_retains_every_live_id_but_not_deleted_targets() {
    let (mut host, listener, path) = setup();
    let base = host.snapshot().unwrap().revision;
    let mut req = request(&host, "只删除最后一条");
    let mut ids: Vec<_> = (0..130).map(|i| format!("line-{i:03}")).collect();
    req.scope.ids = ids.clone();
    req.restrict = true;
    host.handle(Command::Send(req)).unwrap();
    let provider = thread::spawn(move || {
        let (stream, before) = author_request(&listener);
        serve(
            stream,
            vec![tool("edit", json!({"changes":{"remove":["line-129"]}}))],
        );
        let (stream, after) = author_request(&listener);
        serve(stream, vec![answer("已删除。")]);
        (before, after)
    });
    until(&mut host, |h| !h.running());
    let (before, after) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(before["selected"].as_array().unwrap().len(), 64);
    assert_eq!(before["selected_ids"], json!(ids));
    ids.pop();
    assert_eq!(after["selected_ids"], json!(ids));
    assert_eq!(after["only_edit_selection"], true);
    assert_eq!(after["revision"], base + 1);
}

#[test]
fn selected_tree_distinguishes_live_roots_from_sampled_descendants() {
    let (mut host, listener, path) = setup();
    let mut req = request(&host, "看一下这里");
    req.scope.ids = ["board", "line-001", "line-001"].map(String::from).into();
    host.handle(Command::Send(req)).unwrap();
    let provider = thread::spawn(move || {
        let (stream, ctx) = author_request(&listener);
        serve(stream, vec![answer("已查看。")]);
        ctx
    });
    until(&mut host, |h| !h.running());
    let ctx = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(ctx["selected_ids"], json!(["board", "line-001"]));
    let descendants = &ctx["selection_descendants"];
    assert_eq!(descendants["truncated"], true);
    let ids = descendants["ids"].as_array().unwrap();
    assert_eq!(ids.len(), 64);
    assert_eq!(ids[0], "line-000");
    assert_eq!(ids[1], "line-002");
    assert_eq!(ids[63], "line-064");
}
