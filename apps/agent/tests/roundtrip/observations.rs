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
