use super::*;
use application::{Choice, Configuration, Effort, Model, Provider};

fn send(host: &mut Host, model: Choice) -> anyhow::Result<()> {
    let state = host.snapshot()?;
    host.handle(Command::Send(Request {
        conversation: state.current.id,
        scope: Selection {
            base: state.revision,
            ids: vec![],
            design: state.current.design,
        },
        restrict: false,
        region: None,
        text: "检查当前配色".into(),
        model,
    }))
}

fn exchange(host: &mut Host, listener: &TcpListener, model: Choice) -> Value {
    listener.set_nonblocking(true).unwrap();
    send(host, model).unwrap();
    let start = Instant::now();
    let stream = loop {
        if let Ok((stream, _)) = listener.accept() {
            break stream;
        }
        host.poll().unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(6) && host.running(),
            "expected request on selected service"
        );
        thread::sleep(Duration::from_millis(5));
    };
    stream.set_nonblocking(false).unwrap();
    let body = receive(&stream);
    serve(stream, vec![answer("已检查")]);
    until(host, |h| !h.running());
    body
}

#[test]
fn same_model_id_routes_to_selected_service_and_uses_its_own_window_and_effort()
-> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("od-models-{}", uuid::Uuid::new_v4()));
    let mut host = Host::open(&dir)?;
    let first = TcpListener::bind("127.0.0.1:0")?;
    let second = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/v1", first.local_addr()?);
    host.configure(
        Gateway::new("openai", &url, String::new(), "shared")?,
        env!("CARGO_BIN_EXE_od-agent").into(),
    );
    host.handle(Command::Configure(Configuration {
        id: None,
        name: "Other".into(),
        provider: Provider::OpenAi,
        endpoint: format!("http://{}/v1", second.local_addr()?),
        key: String::new(),
        models: vec![Model {
            id: "shared".into(),
            window: Some(1_000_000),
            max_output: Some(65536),
        }],
    }))?;
    let activity = host.snapshot()?.activity;
    let original = activity.first_model().unwrap();
    let mut other = original.clone();
    let id = activity.services[1].id;
    other.key.service = id;
    other.tuning.effort = Effort::High;
    other.tuning.window = Some(1_048_576);
    assert!(send(&mut host, other.clone()).is_err());
    assert!(host.snapshot()?.messages.is_empty());
    other.tuning.window = None;
    let request = exchange(&mut host, &second, other.clone());
    assert_eq!(request["model"], "shared");
    assert_eq!(request["max_completion_tokens"], 65536);
    assert_eq!(request["reasoning_effort"], "high");
    let request = exchange(&mut host, &first, original);
    assert!(request.get("max_completion_tokens").is_none());
    assert!(request.get("reasoning_effort").is_none());
    host.handle(Command::EnableService(id, false))?;
    assert!(send(&mut host, other.clone()).is_err());
    host.handle(Command::RemoveService(id))?;
    assert!(send(&mut host, other).is_err());
    drop(host);
    fs::remove_dir_all(dir)?;
    Ok(())
}
