use super::*;

#[test]
fn inspected_nodes_survive_follow_up_reads_but_not_a_new_revision() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        let (stream, _) = author_request(&listener);
        serve(stream, vec![edit("#e8d4be")]);
        let (stream, _) = author_request(&listener);
        serve(
            stream,
            vec![tool(json!({"action":"inspect","ids":["card"]}))],
        );
        let (stream, inspected) = author_request(&listener);
        serve(stream, vec![tool(json!({"action":"browse","offset":0}))]);
        let (stream, browsed) = author_request(&listener);
        serve(stream, vec![edit("#af6e3b")]);
        let (stream, changed) = author_request(&listener);
        serve(stream, vec![answer("已调整色卡。")]);
        assert_eq!(inspected["recent_reads"], json!([]));
        assert_eq!(
            browsed["recent_reads"],
            json!([inspected["last_tool_result"]])
        );
        assert_eq!(browsed["last_tool_result"]["items"][0]["id"], "card");
        assert_eq!(changed["revision"], 2);
        assert_eq!(changed["recent_reads"], json!([]));
    });
    until(&mut host, |h| !h.running());
    drop(host);
    fs::remove_dir_all(path).unwrap();
    provider.join().unwrap();
}

fn label(width: f64, new_board: bool) -> Value {
    let mut nodes = vec![json!({
        "id":"label","name":"Title","parent":"card","x":12,"y":16,
        "width":width,"height":48,"fill":"#222222","z":1,
        "content":{"kind":"text","size":24,"text":"Weekly activity"}
    })];
    if new_board {
        nodes.push(
            json!({"id":"card","name":"Overview","width":400,"height":256,"x":0,"y":0,
            "fill":"#ffffff","z":0,"content":{"kind":"artboard"}}),
        );
    }
    tool(json!({"action":"edit","label":"修改标题","changes":{"put":nodes,"remove":[]}}))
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
        serve(
            stream,
            vec![tool(json!({"action":"inspect","ids":["label"]}))],
        );
        let (stream, read) = author_request(&listener);
        assert_eq!(
            &read["last_tool_result"]["items"][0]["text_metrics"],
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
