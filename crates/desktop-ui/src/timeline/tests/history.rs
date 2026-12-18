use super::*;

fn row(i: usize) -> Message {
    if i % 2 == 1 {
        return message("assistant", &"已校正间距与字号。".repeat(i % 7 + 1));
    }
    let mut item = message("edit", "更新导航");
    item.revision = Some(i as u64);
    item
}

fn visible(ctx: &Context) -> Vec<(String, f64)> {
    ctx.accessibility()
        .nodes
        .iter()
        .filter_map(|(_, n)| {
            let text = n.label()?.strip_prefix("更新导航  ·  v")?;
            let y = n.bounds()?.y0;
            (100.0..355.0).contains(&y).then(|| (text.to_owned(), y))
        })
        .collect()
}

fn settle(ctx: &mut Context, target: &mut Offscreen, app: &mut Workbench) {
    for _ in 0..5 {
        ctx.frame(target, app);
    }
}

#[test]
fn long_history_renders_only_near_the_viewport_and_keeps_its_anchor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut app = workbench(Host::open(dir.path())?)?;
    app.state.messages = messages((0..=1000).map(row));
    let mut target = Offscreen::new(750., 500., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    settle(&mut ctx, &mut target, &mut app);
    let start = Instant::now();
    for _ in 0..8 {
        ctx.frame(&mut target, &mut app);
    }
    let nodes = ctx.accessibility().nodes;
    eprintln!(
        "1001 messages: {:?}/frame, {} accessibility nodes",
        start.elapsed() / 8,
        nodes.len()
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.label() == Some("更新导航  ·  v1000"))
    );
    assert!(
        nodes.len() < 250,
        "built offscreen history: {}",
        nodes.len()
    );
    ctx.input.pointer = Some((620., 225.));
    ctx.input.scroll = -720.;
    settle(&mut ctx, &mut target, &mut app);
    let anchor = visible(&ctx);
    assert!(
        !anchor.is_empty() && anchor.iter().all(|(v, _)| v != "1000"),
        "{anchor:?}"
    );
    Arc::make_mut(&mut app.state.messages).push(Arc::new(row(1001)));
    app.state.activity.partial = "刚到达的回复".repeat(30);
    settle(&mut ctx, &mut target, &mut app);
    assert_eq!(visible(&ctx), anchor);
    Ok(())
}

#[test]
fn long_history_follows_new_revisions_at_bottom_and_old_buttons_keep_their_revision() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut app = workbench(Host::open(dir.path())?)?;
    let (bridge, requests) = Bridge::recording();
    app.bridge = bridge;
    app.state.messages = messages((1..=1000).map(row));
    let mut target = Offscreen::new(750., 500., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::dark()
    });
    settle(&mut ctx, &mut target, &mut app);
    Arc::make_mut(&mut app.state.messages).extend((1001..=1010).map(row).map(Arc::new));
    settle(&mut ctx, &mut target, &mut app);
    stage::save_capture(&target, "long-bottom", &app)?;
    assert!(visible(&ctx).iter().any(|(v, _)| v == "1010"));
    ctx.input.pointer = Some((620., 225.));
    ctx.input.scroll = -100_000.;
    settle(&mut ctx, &mut target, &mut app);
    assert!(visible(&ctx).iter().any(|(v, _)| v == "2"));
    click(&mut ctx, &mut target, &mut app, "更新导航  ·  v2");
    assert!(
        requests
            .try_iter()
            .any(|(_, cmd, _)| matches!(cmd, Command::Preview(Some(2))))
    );
    Ok(())
}
