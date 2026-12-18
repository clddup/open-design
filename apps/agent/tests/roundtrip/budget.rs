use super::*;

#[test]
fn last_allowed_edit_is_not_lost_or_followed_by_an_extra_model_call() {
    let (mut host, listener, path) = create();
    let provider = thread::spawn(move || {
        for round in 1..=16 {
            let (stream, context) = author_request(&listener);
            assert_eq!(context["revision"], 0);
            let event = if round < 16 {
                tool(json!({"action":"browse","offset":0}))
            } else {
                edit("#abcdef")
            };
            serve(stream, vec![event]);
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
    assert_eq!(status.role, "failed");
    assert!(status.body.contains("调用上限"), "{}", status.body);
    host.handle(Command::Undo).unwrap();
    assert!(host.snapshot().unwrap().scene.empty());
    drop(host);
    fs::remove_dir_all(path).unwrap();
}
