use application::{Command, Host, Provider};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn host_fetches_and_deduplicates_models_without_overwriting_the_active_service() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = Host::open(dir.path()).unwrap();
    let previous = host.snapshot().unwrap().activity.services;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/proxy/v1/responses",
        listener.local_addr().unwrap()
    );
    let provider = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let headers = BufReader::new(&stream)
            .lines()
            .map(Result::unwrap)
            .take_while(|s| !s.is_empty())
            .collect::<Vec<_>>();
        check_catalog_headers(&headers);
        let body = r#"{"data":[{"id":"two","context_length":1000000},{"id":"one"},{"id":"one"}]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    });
    let (reply, rx) = mpsc::channel();
    host.handle(Command::Discover {
        id: None,
        provider: Provider::Responses,
        endpoint,
        key: "fixture".into(),
        reply,
    })
    .unwrap();
    let models = rx.recv_timeout(Duration::from_secs(4)).unwrap().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0], application::Model::from("one"));
    assert_eq!(models[1].id, "two");
    assert_eq!(models[1].window, Some(1000000));
    provider.join().unwrap();
    assert_eq!(host.snapshot().unwrap().activity.services, previous);
}

fn check_catalog_headers(headers: &[String]) {
    assert_eq!(headers[0], "GET /proxy/v1/models HTTP/1.1");
    assert!(
        headers
            .iter()
            .any(|s| s.to_lowercase() == "authorization: bearer fixture")
    );
    assert!(headers.iter().all(|s| {
        !matches!(
            s.split(':').next().unwrap().to_ascii_lowercase().as_str(),
            "x-app" | "user-agent" | "originator"
        )
    }));
}
