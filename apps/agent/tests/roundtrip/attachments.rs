use super::*;
use application::Reference;

fn request(h: &Host, text: &str) -> Request {
    let s = h.snapshot().unwrap();
    Request {
        conversation: s.current.id,
        scope: Selection {
            design: s.current.design,
            base: s.revision,
            ids: vec![],
        },
        text: text.into(),
        model: s.activity.first_model().unwrap(),
        restrict: false,
        region: None,
    }
}

fn reference(h: &mut Host, r: Reference) {
    let id = h.snapshot().unwrap().current.id;
    h.handle(Command::Reference(id, r)).unwrap();
}

fn check_sent_material(listener: TcpListener) {
    for event in [edit("#132435"), answer("done"), answer("continued")] {
        let (stream, ctx) = author_request(&listener);
        assert_eq!(
            ctx["reference_material"],
            json!([{"name":"first.md","untrusted_brief":"first brief"}])
        );
        assert!(!ctx.to_string().contains("pending brief"));
        serve(stream, vec![event]);
    }
}

#[test]
fn redirect_attaches_the_new_file_only_to_the_replacement_message() {
    let (mut h, listener, path) = create();
    let id = h.snapshot().unwrap().activity.current_run.unwrap();
    let file = path.join("extra.txt");
    fs::write(&file, "additional brief").unwrap();
    reference(&mut h, Reference::File(file));
    h.handle(Command::Redirect(id, request(&h, "adjust")))
        .unwrap();
    let sent = h.snapshot().unwrap();
    assert!(sent.attachments.is_empty());
    assert!(sent.messages.first().unwrap().references.is_empty());
    assert_eq!(
        sent.messages.last().unwrap().references[0].name,
        "extra.txt"
    );
    let provider = thread::spawn(move || {
        let (stream, ctx) = author_request(&listener);
        assert_eq!(ctx["reference_material"][0]["name"], "extra.txt");
        serve(stream, vec![answer("done")]);
    });
    until(&mut h, |h| !h.running());
    provider.join().unwrap();
    drop(h);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn sending_consumes_only_the_accepted_draft_and_keeps_the_next_one_private() {
    let (mut h, listener, path) = create();
    let id = h.snapshot().unwrap().activity.current_run.unwrap();
    h.handle(Command::Stop(id)).unwrap();
    let first = path.join("first.md");
    let next = path.join("next.txt");
    fs::write(&first, "first brief").unwrap();
    fs::write(&next, "pending brief").unwrap();
    reference(&mut h, Reference::File(first));
    let mut bad = request(&h, "bad");
    bad.scope.base += 1;
    assert!(h.handle(Command::Send(bad)).is_err());
    assert_eq!(h.snapshot().unwrap().attachments.len(), 1);
    h.handle(Command::Send(request(&h, "start"))).unwrap();
    let sent = h.snapshot().unwrap();
    assert!(
        sent.attachments.is_empty(),
        "sent attachment still in composer"
    );
    assert_eq!(sent.messages.last().unwrap().references.len(), 1);
    reference(&mut h, Reference::File(next.clone()));
    let draft = h.snapshot().unwrap().attachments.remove(0);
    reference(&mut h, Reference::Remove(draft.digest));
    assert!(h.snapshot().unwrap().attachments.is_empty());
    reference(&mut h, Reference::File(next));
    let provider = thread::spawn(move || check_sent_material(listener));
    until(&mut h, |h| !h.running());
    h.handle(Command::Resume(request(&h, "continue"))).unwrap();
    let resumed = h.snapshot().unwrap();
    assert!(resumed.messages.last().unwrap().references.is_empty());
    assert_eq!(resumed.attachments[0].name, "next.txt");
    until(&mut h, |h| !h.running());
    provider.join().unwrap();
    assert_eq!(h.snapshot().unwrap().revision, 1);
    drop(h);
    let reopened = Host::open(&path).unwrap().snapshot().unwrap();
    assert_eq!(reopened.attachments.len(), 1);
    assert_eq!(reopened.attachments[0].name, "next.txt");
    let msg = reopened
        .messages
        .iter()
        .find(|m| m.body == "start")
        .unwrap();
    assert_eq!(msg.references[0].name, "first.md");
    fs::remove_dir_all(path).unwrap();
}
