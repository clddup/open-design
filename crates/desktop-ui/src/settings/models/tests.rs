use super::*;
use cpui::{Context, Offscreen, Theme};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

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
    enter(&mut context, &mut target, &mut app, "API Key", "fixture");
    let form = &mut app.panels.settings.as_mut().unwrap().models;
    assert_eq!(form.endpoint, endpoint);
    assert_eq!(form.key, "fixture");
    assert!(form.fetch_at.is_some());
    form.fetch_at = Some(Instant::now());
    let provider = std::thread::spawn(move || respond(listener));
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
    check_selection(&app);
    Ok(())
}

fn check_selection(app: &Workbench) {
    let enabled = &app.state.activity.services.last().unwrap().models;
    assert_eq!(enabled.len(), 2);
    assert_eq!(enabled[0].id, "two");
    assert_eq!(enabled[0].window, Some(1000000));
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
    enter(context, target, app, "应用", "");
    Ok(())
}

fn current(app: &Workbench) -> &Form {
    &app.panels.settings.as_ref().unwrap().models
}

fn respond(listener: TcpListener) {
    let (mut socket, _) = listener.accept().unwrap();
    let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
    assert_eq!(lines.next().unwrap(), "GET /v1/models HTTP/1.1");
    assert!(
        lines
            .take_while(|line| !line.is_empty())
            .any(|line| line.to_lowercase() == "authorization: bearer fixture")
    );
    let body = r#"{"data":[{"id":"one","context_length":65536},{"id":"two","context_window":1000000},{"id":"vision","context_length":200000}]}"#;
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
