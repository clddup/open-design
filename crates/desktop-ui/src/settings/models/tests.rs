use super::*;
use cpui::{Context, Offscreen, Theme};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

const HAS_VAULT: bool = cfg!(any(target_os = "macos", windows));

fn enter(
    context: &mut Context,
    target: &mut Offscreen,
    app: &mut Workbench,
    label: &str,
    text: &str,
) {
    let nodes = context.accessibility().nodes;
    let b = nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .unwrap_or_else(|| {
            panic!(
                "missing {label} {:?}",
                nodes
                    .iter()
                    .filter_map(|(_, n)| n.label())
                    .collect::<Vec<_>>()
            )
        })
        .1
        .bounds()
        .unwrap();
    context.input.pointer = Some(((b.x0 + b.x1) as f32 / 2., (b.y0 + b.y1) as f32 / 2.));
    context.input.pressed = true;
    context.frame(target, app);
    context.input.released = true;
    context.frame(target, app);
    context.input.text.push_str(text);
    context.frame(target, app);
}

#[test]
fn remote_http_waits_for_an_explicit_catalog_request() {
    let mut form = Form {
        endpoint: "https://models.example.test/v1".into(),
        key: "fixture".into(),
        ..Form::default()
    };
    form.changed(false, false, form.provider);
    assert!(form.fetch_at.is_some());
    for endpoint in [
        "http://192.0.2.1:5003/v1",
        "HTTP://localhost.example.test/v1",
    ] {
        form.endpoint = endpoint.into();
        form.changed(false, true, form.provider);
        assert!(form.key.is_empty() && form.fetch_at.is_none());
        form.changed(true, false, form.provider);
        assert!(form.fetch_at.is_none());
        form.key = "fixture".into();
        form.changed(false, false, form.provider);
        assert!(form.fetch_at.is_none());
    }
}

#[test]
fn entering_connection_fetches_catalog_and_applies_chosen_model() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/v1", listener.local_addr()?);
    let dir = tempfile::tempdir()?;
    let mut app = workbench(Host::open(dir.path())?)?;
    app.panels.settings = Some(Settings::default());
    let mut target = Offscreen::new(1060., 720., 1.).unwrap();
    let mut context = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..3 {
        context.frame(&mut target, &mut app);
    }
    enter(&mut context, &mut target, &mut app, "API 地址", &endpoint);
    let key = if HAS_VAULT { "fixture" } else { "" };
    enter(&mut context, &mut target, &mut app, "API Key", key);
    let form = &mut app.panels.settings.as_mut().unwrap().models;
    assert_eq!(form.endpoint, endpoint);
    assert_eq!(form.key, key);
    assert!(form.fetch_at.is_some());
    form.fetch_at = Some(Instant::now());
    let first = listener.try_clone()?;
    let provider = std::thread::spawn(move || respond(first));
    let start = Instant::now();
    while current(&app).models.is_empty() {
        context.frame(&mut target, &mut app);
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "model fetch timeout"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    provider.join().unwrap();
    context.frame(&mut target, &mut app);
    choose(&mut context, &mut target, &mut app)?;
    while app.panels.settings.is_some() {
        context.frame(&mut target, &mut app);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "apply timeout: {}",
            app.notice
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    app.drain();
    drop(app);
    check_reopened(dir.path(), listener)
}

fn check_reopened(root: &std::path::Path, listener: TcpListener) -> Result<()> {
    let restored = workbench(Host::open(root)?)?;
    check_selection(&restored);
    let service = restored.state.activity.services.last().unwrap();
    assert_eq!(service.has_key, HAS_VAULT);
    assert!(service.enabled);
    let id = service.id;
    let endpoint = service.endpoint.clone();
    drop(restored);
    let mut host = Host::open(root)?;
    let provider = std::thread::spawn(move || respond(listener));
    let (reply, rx) = mpsc::channel();
    host.handle(Command::Discover {
        id: Some(id),
        provider: Provider::OpenAi,
        endpoint,
        key: String::new(),
        reply,
    })?;
    let models = rx.recv_timeout(Duration::from_secs(4));
    host.handle(Command::RemoveService(id))?;
    assert_eq!(models??.len(), 3);
    provider.join().unwrap();
    Ok(())
}

fn check_selection(app: &Workbench) {
    let enabled = &app.state.activity.services.last().unwrap().models;
    assert_eq!(enabled.len(), 2);
    assert_eq!(enabled[0].id, "two");
    assert_eq!(enabled[0].window, Some(1000000));
    assert_eq!(enabled[0].max_output, Some(65536));
    assert_eq!(enabled[1].id, "vision");
}

fn choose(context: &mut Context, target: &mut Offscreen, app: &mut Workbench) -> Result<()> {
    assert!(!current(app).models.iter().any(|(_, on)| *on));
    enter(context, target, app, "vision", "");
    enter(context, target, app, "two", "");
    stage::save_capture(target, "model-list", app)?;
    enter(context, target, app, "搜索模型", "tw");
    enter(context, target, app, "全不选", "");
    assert!(!current(app).models[1].1 && current(app).models[2].1);
    enter(context, target, app, "全选", "");
    stage::save_capture(target, "search-models", app)?;
    assert!(!current(app).models[0].1);
    enter(context, target, app, "保存", "");
    Ok(())
}

fn current(app: &Workbench) -> &Form {
    &app.panels.settings.as_ref().unwrap().models
}

fn respond(listener: TcpListener) {
    let (mut socket, _) = listener.accept().unwrap();
    let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
    assert_eq!(lines.next().unwrap(), "GET /v1/models HTTP/1.1");
    let headers: Vec<_> = lines
        .take_while(|line| !line.is_empty())
        .map(|line| line.to_lowercase())
        .collect();
    assert!(
        headers
            .iter()
            .any(|line| line == "accept: application/json")
    );
    assert_eq!(
        headers
            .iter()
            .any(|line| line == "authorization: bearer fixture"),
        HAS_VAULT
    );
    let body = r#"{"data":[{"id":"one","context_length":65536},{"id":"two","context_window":1000000,"max_output_tokens":65536},{"id":"vision","context_length":200000}]}"#;
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
