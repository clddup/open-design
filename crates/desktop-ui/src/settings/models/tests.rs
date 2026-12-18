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
    point: (f32, f32),
    text: &str,
) {
    context.input.pointer = Some(point);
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
    let mut context = Context::new(Theme::light());
    for _ in 0..3 {
        context.frame(&mut target, &mut app);
    }
    enter(&mut context, &mut target, &mut app, (520., 168.), &endpoint);
    enter(&mut context, &mut target, &mut app, (520., 218.), "fixture");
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
    assert!(current(&app).selection().is_empty());
    enter(&mut context, &mut target, &mut app, (510., 268.), "tw");
    stage::save_capture(&target, "search-models", &app)?;
    enter(&mut context, &mut target, &mut app, (510., 306.), "");
    assert_eq!(current(&app).selection(), "two,one");
    enter(&mut context, &mut target, &mut app, (432., 573.), "");
    assert!(!current(&app).options.compression);
    enter(&mut context, &mut target, &mut app, (916., 636.), "");
    while app.panels.settings.is_some() {
        context.frame(&mut target, &mut app);
        assert!(start.elapsed() < Duration::from_secs(5), "apply timeout");
        std::thread::sleep(Duration::from_millis(10));
    }
    app.drain();
    assert!(!app.state.activity.options.compression);
    assert_eq!(app.state.activity.models, ["two", "one"]);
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
    let body = r#"{"data":[{"id":"one"},{"id":"two"}]}"#;
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
