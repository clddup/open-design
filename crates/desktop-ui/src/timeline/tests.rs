use super::*;
use cpui::{Context, Offscreen, Theme};
use std::time::Instant;

mod history;

fn example() -> Result<(tempfile::TempDir, Workbench)> {
    let dir = tempfile::tempdir()?;
    let mut host = Host::open(dir.path())?;
    let source = dir.path().join("Folio.opendesign");
    std::fs::write(
        &source,
        include_bytes!("../../../../tests/fixtures/folio.json"),
    )?;
    host.handle(Command::Import(source))?;
    let s = host.snapshot()?;
    let id = &s.current.id;
    let mut store = storage::Store::open(dir.path())?;
    store.attach(id, &s.scene.png(640)?, "销售概览.png", true)?;
    let a = store.attachments(id)?.remove(0);
    store.message(id, "user", "参考这张图，让销售概览更清晰。")?;
    for (role, text) in [
        (
            "assistant",
            "我会把净销售额和趋势放在一起，让人一眼看出这个月的变化。",
        ),
        ("guidance", "Web 界面"),
        ("inspect", "月度趋势、净销售额、折线图"),
        (
            "assistant",
            "趋势图已经有了。我再检查一下渠道占比和订单状态。",
        ),
    ] {
        store.message(id, role, text)?;
        if role == "inspect" {
            store.capture(
                id,
                &[storage::Attachment {
                    digest: a.digest.clone(),
                    name: "销售概览".into(),
                    image: true,
                }],
            )?;
        }
    }
    drop(store);
    drop(host);
    let mut app = workbench(Host::open(dir.path())?)?;
    assert_eq!(app.state.thumbnails.len(), 1);
    assert!(app.state.attachments.is_empty());
    running(&mut app, id);
    Ok((dir, app))
}

fn running(app: &mut Workbench, id: &str) {
    app.state.activity.current_run = Some("example".into());
    app.state.activity.running.push(id.to_owned());
    fixture_model(app);
    app.state.activity.progress = Some(Progress {
        compacted: false,
        started: Instant::now() - Duration::from_secs(24),
        last_event: Instant::now(),
        model: "design-vision".into(),
        phase: Phase::ReceivingTool(14673),
    });
}

#[test]
fn ordered_messages_expand_and_keep_user_reference_after_reopen() -> Result<()> {
    let (_dir, mut app) = example()?;
    let mut target = Offscreen::new(1420., 900., 1.).unwrap();
    let mut context = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..4 {
        context.frame(&mut target, &mut app);
    }
    stage::save_capture(&target, "conversation", &app)?;
    click(&mut context, &mut target, &mut app, "已检查设计对象");
    assert!(app.panels.timeline.expanded.contains(&4));
    click(&mut context, &mut target, &mut app, "已截取设计预览");
    assert!(app.panels.timeline.expanded.contains(&5));
    stage::save_capture(&target, "conversation-detail", &app)?;
    Ok(())
}

fn click(context: &mut Context, target: &mut Offscreen, app: &mut Workbench, label: &str) {
    let nodes = context.accessibility().nodes;
    let control = nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .unwrap()
        .1
        .bounds()
        .unwrap();
    context.input.pointer = Some((
        (control.x0 + control.x1) as f32 / 2.,
        (control.y0 + control.y1) as f32 / 2.,
    ));
    context.input.pressed = true;
    context.frame(target, app);
    context.input.released = true;
    context.frame(target, app);
    context.frame(target, app);
}

#[test]
fn failure_can_be_edited_without_an_automatic_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let host = Host::open(dir.path())?;
    let id = host.snapshot()?.current.id;
    let mut store = storage::Store::open(dir.path())?;
    let text = "帮我做一个深色的登录页面，标题用大号字体，登录按钮放在表单下方。";
    store.message(&id, "user", text)?;
    store.message(&id, "assistant", "我先安排表单和标题。")?;
    store.message(&id, "failed", "等待模型服务超时")?;
    let mut app = workbench(host)?;
    fixture_model(&mut app);
    let mut target = Offscreen::new(750., 500., 1.).unwrap();
    let mut context = Context::new(Theme {
        motion: 0.,
        ..Theme::dark()
    });
    for _ in 0..4 {
        context.frame(&mut target, &mut app);
    }
    stage::save_capture(&target, "conversation-failed", &app)?;
    let (bridge, requests) = Bridge::recording();
    app.bridge = bridge;
    click(&mut context, &mut target, &mut app, "重新编辑");
    assert!(requests.try_recv().is_err());
    click(&mut context, &mut target, &mut app, "发送");
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.text, text);
    assert_eq!(request.conversation, id);
    Ok(())
}

#[test]
fn streamed_thinking_keeps_the_toggle_still_and_bounds_expanded_text() -> Result<()> {
    let (_dir, mut app) = example()?;
    app.state.messages = messages([message("user", "设计登录页")]);
    app.state.activity.progress.as_mut().unwrap().phase = Phase::Thinking;
    let mut target = Offscreen::new(1098., 720., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    let mut top = None;
    for chunk in [
        "Review the spacing of the header and the form. ".repeat(4),
        "\n\n检查图标和按钮的对齐关系。\n\n".repeat(7),
        "1.2-5.6-7.9 0.4 ".repeat(15),
        "检查所有输入框的边距。".repeat(13),
    ] {
        app.state.activity.thinking.push_str(&chunk);
        let y = toggle_y(&mut ctx, &mut target, &mut app, "展开");
        assert_eq!(y, *top.get_or_insert(y));
    }
    stage::save_capture(&target, "thinking-collapsed", &app)?;
    click(&mut ctx, &mut target, &mut app, "展开");
    let expanded = toggle_y(&mut ctx, &mut target, &mut app, "收起");
    assert_eq!(expanded - top.unwrap(), 6. * 18.);
    app.state
        .activity
        .thinking
        .push_str(&"\n流式输出".repeat(80));
    assert_eq!(toggle_y(&mut ctx, &mut target, &mut app, "收起"), expanded);
    stage::save_capture(&target, "thinking-expanded", &app)?;
    click(&mut ctx, &mut target, &mut app, "收起");
    assert_eq!(
        toggle_y(&mut ctx, &mut target, &mut app, "展开"),
        top.unwrap()
    );
    Ok(())
}

fn toggle_y(ctx: &mut Context, target: &mut Offscreen, app: &mut Workbench, label: &str) -> f64 {
    for _ in 0..4 {
        ctx.frame(target, app);
    }
    ctx.accessibility()
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .and_then(|(_, n)| n.bounds())
        .expect("thinking toggle")
        .y0
}

#[test]
fn scrolling_expanded_summary_preserves_reading_position_as_text_arrives() -> Result<()> {
    let (_dir, mut app) = example()?;
    app.state.messages = Default::default();
    let activity = &mut app.state.activity;
    activity.summary = true;
    activity.progress.as_mut().unwrap().phase = Phase::Thinking;
    activity.partial = "检查文字和颜色是否有足够的对比度。\n".repeat(12);
    activity.partial.push_str(&"第二项\n".repeat(10));
    let mut target = Offscreen::new(940., 720., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::dark()
    });
    ctx.set_system_text_scale(1.25);
    let folded = toggle_y(&mut ctx, &mut target, &mut app, "展开");
    click(&mut ctx, &mut target, &mut app, "展开");
    let y = toggle_y(&mut ctx, &mut target, &mut app, "收起");
    stage::save_capture(&target, "thinking-zoom", &app)?;
    assert!((y - folded - 135.).abs() <= 1., "{folded} to {y}");
    let sample = |target: &Offscreen| {
        let image = target.snapshot();
        image
            .pixels
            .chunks_exact(image.width as usize)
            .skip(y as usize - 110)
            .take(80)
            .flat_map(|row| row[730..840].iter().copied())
            .collect::<Vec<_>>()
    };
    let latest = sample(&target);
    ctx.input.pointer = Some((770., y as f32 - 90.));
    ctx.input.scroll = -280.;
    assert_eq!(toggle_y(&mut ctx, &mut target, &mut app, "收起"), y);
    let previous = sample(&target);
    assert!(previous != latest, "wheel should reveal earlier text");
    app.state.activity.partial.push_str(&"新内容\n".repeat(20));
    assert_eq!(toggle_y(&mut ctx, &mut target, &mut app, "收起"), y);
    assert!(sample(&target) == previous, "reading position moved");
    stage::save_capture(&target, "thinking-scrolled", &app)?;
    Ok(())
}

#[test]
fn thinking_preview_is_live_and_can_expand_without_hiding_the_reply() -> Result<()> {
    let (_dir, mut app) = example()?;
    let a = &mut app.state.activity;
    a.progress.as_mut().unwrap().phase = Phase::Thinking;
    a.thinking = "先检查页面的留白和信息层级。把净销售额作为第一视觉层，趋势图放在数字下方，图例与渠道分布对齐。再检查窄屏布局，确认统计卡片的最小宽度和文字可读性。检查按钮的对齐和颜色对比度，避免右侧的提示与图形重叠。".into();
    let mut target = Offscreen::new(1420., 900., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    stage::save_capture(&target, "thinking", &app)?;
    click(&mut ctx, &mut target, &mut app, "展开");
    assert!(app.panels.timeline.show_thinking);
    app.state.activity.progress.as_mut().unwrap().phase = Phase::Replying;
    app.state.activity.partial = "正在调整统计卡片。".into();
    ctx.frame(&mut target, &mut app);
    click(&mut ctx, &mut target, &mut app, "收起");
    assert!(!app.panels.timeline.show_thinking);
    assert_eq!(app.state.activity.partial, "正在调整统计卡片。");
    Ok(())
}

fn fixture_model(app: &mut Workbench) {
    app.state.activity.services = vec![application::Service {
        id: application::ServiceId::new_v4(),
        name: "Demo".into(),
        provider: application::Provider::OpenAi,
        endpoint: "http://localhost".into(),
        has_key: false,
        enabled: true,
        models: vec!["design-vision".into()].into(),
    }];
}

fn messages(items: impl IntoIterator<Item = Message>) -> Arc<Vec<Arc<Message>>> {
    Arc::new(items.into_iter().map(Arc::new).collect())
}

fn message(role: &str, body: &str) -> Message {
    Message {
        role: role.into(),
        body: body.into(),
        revision: None,
        review_scope: None,
        references: vec![],
        scope: None,
    }
}

#[test]
fn reply_whitespace_does_not_push_the_next_tool_down() -> Result<()> {
    let (_dir, mut app) = example()?;
    app.panels.right = 520.;
    let text = "我会在登录页右侧添加注册页，沿用原有的配色和排版。";
    let reply = format!("{text}\n\n");
    app.state.messages = messages([
        message("user", "再加一个注册页"),
        message("inspect", "登录页"),
        message("assistant", text),
        message("retry", "缺少必填字段"),
        message("assistant", &reply),
        message("browse", "画板"),
        message("assistant", "  \r\n  "),
        message("recovery", "从 v1 继续。模型达到输出上限。"),
    ]);
    let mut target = Offscreen::new(1420., 760., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    stage::save_capture(&target, "timeline-spacing", &app)?;
    let rows = ctx
        .accessibility()
        .nodes
        .iter()
        .filter(|(_, n)| {
            matches!(
                n.label(),
                Some(
                    "已检查设计对象"
                        | "已请求修正参数"
                        | "已读取画布结构"
                        | "输出截断，尝试分批继续"
                )
            )
        })
        .map(|(_, n)| n.bounds().unwrap().y0)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1] - rows[0], rows[2] - rows[1], "{rows:?}");
    assert!(rows[3] - rows[2] <= 34., "{rows:?}");
    assert_eq!(app.state.messages[4].body, reply);
    Ok(())
}

#[test]
fn failed_turn_with_edits_can_continue_from_the_committed_revision() -> Result<()> {
    let (_dir, mut app) = example()?;
    app.state.activity = Default::default();
    fixture_model(&mut app);
    let mut edit = message("edit", "调整侧边栏");
    edit.revision = Some(app.state.revision);
    app.state.messages = messages([
        message("user", "让侧边栏更紧凑"),
        edit,
        message("inspect", "菜单"),
        message("failed", "已达本次设计调用上限（16 次），保留已提交内容"),
    ]);
    let (bridge, requests) = Bridge::recording();
    app.bridge = bridge;
    let mut target = Offscreen::new(750., 500., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    stage::save_capture(&target, "conversation-interrupted", &app)?;
    assert!(
        requests
            .try_iter()
            .all(|(_, cmd, _)| matches!(cmd, Command::View(..)))
    );
    click(&mut ctx, &mut target, &mut app, "继续生成");
    let (_, Command::Resume(request), _) = requests.try_recv()? else {
        panic!("missing continuation");
    };
    assert_eq!(request.scope.base, app.state.revision);
    assert_eq!(request.conversation, app.state.current.id);
    Ok(())
}

#[test]
fn paused_turn_reopens_and_continues_only_on_click_without_sending_the_draft() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let host = Host::open(dir.path())?;
    let id = host.snapshot()?.current.id;
    drop(host);
    let mut store = storage::Store::open(dir.path())?;
    store.message(&id, "user", "做一张海报")?;
    store.message(&id, "paused", "模型达到输出上限，本次操作未提交。")?;
    drop(store);
    let mut app = workbench(Host::open(dir.path())?)?;
    assert_eq!(app.state.current.last_turn, Some(storage::LastTurn::Paused));
    fixture_model(&mut app);
    let draft = "这是另一条草稿";
    app.composer.recover(&id, draft);
    let (bridge, requests) = Bridge::recording();
    app.bridge = bridge;
    let mut target = Offscreen::new(750., 500., 1.).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    stage::save_capture(&target, "conversation-paused", &app)?;
    assert!(
        requests
            .try_iter()
            .all(|(_, cmd, _)| matches!(cmd, Command::View(..)))
    );
    click(&mut ctx, &mut target, &mut app, "继续生成");
    let (_, Command::Resume(request), _) = requests.try_recv()? else {
        panic!("missing continuation")
    };
    assert_eq!(request.conversation, id);
    assert_eq!(request.scope.base, app.state.revision);
    assert_eq!(request.text, "从当前画布继续，分小批完成剩余内容。");
    click(&mut ctx, &mut target, &mut app, "发送");
    let (_, Command::Send(draft_request), _) = requests.try_recv()? else {
        panic!("missing draft")
    };
    assert_eq!(draft_request.text, draft);
    Ok(())
}
