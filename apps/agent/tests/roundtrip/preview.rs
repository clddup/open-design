use super::review::{image, next_request};
use super::*;

fn panels() -> Value {
    let left = json!({"id":"left","name":"Left","parent":"card","x":0,"y":0,
        "width":128,"height":256,"fill":"#dd3311","z":1,"content":{"kind":"frame"}});
    let right = json!({"id":"right","name":"Right","parent":"card","x":128,"y":0,
        "width":128,"height":256,"fill":"#aa1111","z":2,"content":{"kind":"frame"}});
    tool("edit", json!({"changes":{"put":[left,right]}}))
}

fn cover() -> Value {
    let board = json!({"id":"blue","name":"Blue","x":0,"y":0,
        "width":256,"height":256,"fill":"#0000ff","z":1,"content":{"kind":"artboard"}});
    tool("edit", json!({"changes":{"put":[board]}}))
}

fn exchange(listener: &TcpListener, step: Value) -> Value {
    let (stream, body) = next_request(listener);
    serve(stream, vec![step]);
    body
}

#[test]
fn author_sees_the_exact_board_after_inspection_changes_and_deletion() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        exchange(&listener, edit("#ff0000"));
        let empty = exchange(&listener, panels());
        let red = exchange(&listener, cover());
        let blue = exchange(&listener, tool("inspect", json!({"ids":["left","right"]})));
        let checked = exchange(
            &listener,
            tool("edit", json!({"changes":[{"id":"left","width":110}]})),
        );
        let changed = exchange(
            &listener,
            tool("edit", json!({"changes":{"remove":["left","right"]}})),
        );
        let deleted = exchange(&listener, tool("inspect", json!({"ids":["card","blue"]})));
        let both = exchange(
            &listener,
            tool(
                "edit",
                json!({"changes":[{"id":"card","x":10},{"id":"blue","x":300}]}),
            ),
        );
        let moved = exchange(&listener, answer("已调整两页。"));
        (empty, red, blue, checked, changed, deleted, both, moved)
    });
    until(&mut host, |h| !h.running());
    let (empty, red, blue, checked, changed, deleted, both, moved) = provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().revision, 6);
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for overview in [&red, &both, &moved] {
        assert!(chat_context(overview)["focus_image_number"].is_null());
        assert_eq!(
            overview["messages"][1]["content"].as_array().unwrap().len(),
            2
        );
    }
    for (body, rev) in [(&checked, 3), (&changed, 4), (&deleted, 5)] {
        let ctx = chat_context(body);
        assert_eq!(ctx["revision"], rev);
        assert_eq!(ctx["focus_artboard_id"], "card");
        assert_eq!(ctx["focus_image_number"], 2);
        assert!(image(body, 1) == image(&blue, 1));
    }
    assert!(image(&checked, 2) == image(&red, 1));
    assert!(image(&changed, 2) != image(&red, 1));
    assert!(image(&deleted, 2) == image(&empty, 1));
}

#[test]
fn wide_overview_keeps_a_readable_detail_and_does_not_change_selection() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        exchange(&listener, edit("#ff0000"));
        exchange(&listener, panels());
        let red = exchange(&listener, cover());
        let move_board = tool("edit", json!({"changes":[{"id":"card","x":2400}]}));
        exchange(&listener, move_board);
        let side = exchange(&listener, answer("已分开画板。"));
        (red, side)
    });
    until(&mut host, |h| !h.running());
    let (red, side) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let ctx = chat_context(&side);
    assert_eq!(ctx["focus_source"], "artboard");
    assert_eq!(ctx["focus_artboard_id"], "card");
    assert_eq!(ctx["focus_world_xywh"], json!([2400., 0., 256., 256.]));
    assert_eq!(ctx["selected"], json!([]));
    assert_eq!(ctx["only_edit_selection"], false);
    assert!(image(&side, 2) == image(&red, 1));
    assert!(image(&side, 1) != image(&side, 2));
}

#[test]
fn selection_isolated_from_other_boards_but_drawn_region_keeps_all_layers() {
    let (mut host, listener, path) = create();
    let setup = thread::spawn(move || {
        exchange(&listener, edit("#ff0000"));
        exchange(&listener, panels());
        let red = exchange(&listener, cover());
        let blue = exchange(&listener, answer("已创建。"));
        (listener, red, blue)
    });
    until(&mut host, |h| !h.running());
    let (listener, red, blue) = setup.join().unwrap();
    let state = host.snapshot().unwrap();
    let reference = application::Reference::Clipboard(state.scene.png(64).unwrap());
    host.handle(Command::Reference(state.current.id, reference))
        .unwrap();
    let provider = thread::spawn(move || {
        let selected = exchange(&listener, tool("inspect", json!({"ids":["blue"]})));
        let checked = exchange(&listener, answer("已查看选区。"));
        let region = exchange(&listener, answer("已查看范围。"));
        (selected, checked, region)
    });
    for region in [None, Some([0., 0., 256., 256.])] {
        let mut req = request(&host, "只看这里");
        req.scope.ids = vec!["left".into(), "right".into()];
        req.region = region;
        host.handle(Command::Send(req)).unwrap();
        until(&mut host, |h| !h.running());
    }
    let (selected, checked, region) = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    for body in [&selected, &checked, &region] {
        let ctx = chat_context(body);
        assert_eq!(ctx["reference_material"][0]["image_number"], 3);
        assert!(image(body, 3) == image(&selected, 3));
        assert!(image(body, 1) == image(&blue, 1));
    }
    assert!(image(&selected, 2) == image(&red, 1));
    assert!(image(&checked, 2) == image(&red, 1));
    assert!(image(&region, 2) == image(&blue, 1));
    assert!(chat_context(&region)["focus_artboard_id"].is_null());
}

#[test]
fn removing_part_of_a_selection_keeps_the_survivor_on_its_own_artboard() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        exchange(&listener, edit("#ff0000"));
        exchange(&listener, panels());
        exchange(&listener, cover());
        exchange(&listener, answer("已叠放。"));
        exchange(
            &listener,
            tool("edit", json!({"changes":{"remove":["left"]}})),
        );
        exchange(&listener, answer("已删除左侧。"))
    });
    until(&mut host, |h| !h.running());
    let mut req = request(&host, "只删左边");
    req.scope.ids = vec!["left".into(), "right".into()];
    req.restrict = true;
    host.handle(Command::Send(req)).unwrap();
    until(&mut host, |h| !h.running());
    let body = provider.join().unwrap();
    drop(host);
    fs::remove_dir_all(path).unwrap();
    let ctx = chat_context(&body);
    assert_eq!(ctx["selected_ids"], json!(["right"]));
    assert_eq!(ctx["focus_artboard_id"], "card");
    assert_eq!(ctx["focus_source"], "selection");
    assert_eq!(ctx["focus_world_xywh"], json!([128., 0., 128., 256.]));
}
