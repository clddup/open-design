use super::*;

#[test]
fn pages_allow_resizing_but_not_a_change_of_scope() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, linked_edit());
        let pages = |root: &str, kind: &str, limit: usize, tree: &Value, resource: &Value| {
            group(vec![
                tool("get_tree", json!({"root":root,"limit":limit,"cursor":tree})),
                tool(
                    "get_resources",
                    json!({"kind":kind,"limit":limit,"cursor":resource}),
                ),
            ])
        };
        send(
            &listener,
            pages("kit", "colors", 1, &Value::Null, &Value::Null),
        );
        let (stream, first) = author_request(&listener);
        let results = &first["tool_results"];
        let tree = &results[0]["result"]["next_cursor"];
        let colors = &results[1]["result"]["next_cursor"];
        serve(stream, vec![pages("kit", "colors", 2, tree, colors)]);
        let second = send(&listener, pages("screen", "typography", 2, tree, colors));
        let rejected = send(&listener, answer("已核对"));
        (first, second, rejected)
    });
    until(&mut host, |h| !h.running());
    let (first, second, rejected) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for i in 0..2 {
        let start = &first["tool_results"][i]["result"];
        assert!(start["next_cursor"].is_string());
        let rows = second["tool_results"][i]["result"]["items"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(!rows.contains(&start["items"][0]));
        assert_eq!(rejected["tool_results"][i]["ok"], false);
    }
}

#[test]
fn inspect_fields_are_independent_and_writes_identify_inheritance() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, linked_edit());
        send(
            &listener,
            tool(
                "update",
                json!({"updates":[{"id":"label","fill":"#AA1122","size":22},{"id":"primary","radius":5}]}),
            ),
        );
        let view = |include| tool("inspect", json!({"ids":["label"],"include":include}));
        let changed = send(
            &listener,
            group(vec![
                view(json!(["source", "references"])),
                view(json!(["references", "source"])),
                view(json!(["source", "source", "references"])),
            ]),
        );
        (changed, send(&listener, answer("已核对")))
    });
    until(&mut host, |h| !h.running());
    let (changed, checked) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let layout = changed["last_tool_result"]["result"]["layout"]
        .as_array()
        .unwrap();
    let item = |id: &str| layout.iter().find(|n| n["id"] == id).unwrap();
    assert_eq!(
        item("label")["inherited"],
        json!({"fill":"ink","text_style":"ink"})
    );
    assert_eq!(item("primary")["inherited"]["component"], "button");
    let results = &checked["tool_results"];
    let node = &results[0]["result"]["items"][0];
    assert_eq!(node["source"]["fill"], "#AA1122");
    assert_eq!(node["references"]["styles"]["color_from"], "ink");
    for i in 1..3 {
        assert_eq!(node, &results[i]["result"]["items"][0]);
    }
}

#[test]
fn full_preview_icon_lookup_and_invalid_targets_share_a_read_group() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, tool("preview", json!({})));
        let empty = send(
            &listener,
            tool(
                "create",
                json!({"nodes":[
                    {"type":"artboard","id":"board","x":-10,"y":20,"width":100,"height":80},
                    {"type":"icon","id":"glyph","parent":"board","icon":"lock","width":16,"height":16}
                ]}),
            ),
        );
        send(
            &listener,
            group(vec![
                tool("search_icons", json!({"query":" lock ","limit":1})),
                tool("search_nodes", json!({"types":["path"]})),
                tool("preview", json!({})),
                tool("preview", json!({"region":[0,0,0,5]})),
                tool("search_nodes", json!({"region":[0,0,5,-1]})),
                tool("review", json!({"ids":["board","missing"]})),
            ]),
        );
        let (stream, body) = review::next_request(&listener);
        serve(stream, vec![answer("已核对")]);
        (empty, body)
    });
    until(&mut host, |h| !h.running());
    let (empty, body) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(empty["last_tool_result"]["ok"], false);
    let results = &chat_context(&body)["tool_results"];
    assert_eq!(results[0]["result"]["items"], json!(["lock"]));
    assert_eq!(results[1]["result"]["items"][0]["id"], "glyph");
    assert_eq!(
        results[2]["result"]["world_xywh"],
        json!([-10.0, 20.0, 100.0, 80.0])
    );
    assert_eq!(results[2]["result"]["image_number"], 2);
    assert!(review::image(&body, 2).starts_with("data:image/png;base64,"));
    assert_eq!(results[3]["error"]["path"], "preview.region[2]");
    assert_eq!(results[4]["error"]["path"], "search_nodes.region[3]");
    assert_eq!(results[5]["error"]["path"], "review.ids[1]");
}

#[test]
fn invalid_writes_leave_the_revision_and_object_count_unchanged() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        send(&listener, linked_edit());
        let (mut stream, original) = author_request(&listener);
        for (name, args, field) in [
            (
                "create",
                json!({"nodes":[{"type":"icon","id":"new","parent":"kit","icon":"lock","width":12,"height":10}]}),
                "nodes[0].height",
            ),
            (
                "create",
                json!({"nodes":[{"type":"ellipse","id":"new","parent":"kit","width":12,"height":10}],"reuse":{"parent":"new","roots":["dot"]}}),
                "reuse.parent",
            ),
            (
                "duplicate",
                json!({"source":"button","exclude_subtrees":["dot","screen"]}),
                "exclude_subtrees[1]",
            ),
            ("delete", json!({"ids":["screen"]}), "recursive"),
            (
                "update",
                json!({"updates":[{"id":"kit","x":0},{"id":"button","appearance":{"stroke":{"width":1}}}]}),
                "updates[1].appearance.stroke.color",
            ),
        ] {
            serve(stream, vec![tool(name, args)]);
            let (next, ctx) = author_request(&listener);
            stream = next;
            assert_eq!(ctx["revision"], 1);
            assert_eq!(ctx["total_nodes"], original["total_nodes"]);
            assert_eq!(
                ctx["last_tool_result"]["error"]["path"],
                format!("{name}.{field}")
            );
        }
        serve(stream, vec![answer("已核对")]);
    });
    until(&mut host, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 1);
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
