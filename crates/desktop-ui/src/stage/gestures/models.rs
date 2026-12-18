use super::*;

#[test]
fn composer_keeps_preferences_per_model() -> Result<()> {
    let mut desk = Desk::new(1060., 720.)?;
    desk.click("切换模型");
    desk.frame();
    desk.find("搜索模型");
    assert!(!visible(&desk, "High"));
    desk.context.input.pointer = Some(desk.find("design-vision"));
    desk.frame();
    desk.frame();
    assert_cascade(&desk, "调整 design-vision", 1060.);
    desk.click("256K");
    desk.click("High");
    desk.frame();
    save_capture(&desk.screen, "model-cascade", &desk.app)?;
    desk.click("design-small");
    desk.frame();
    save_capture(&desk.screen, "model-small", &desk.app)?;
    desk.click("切换模型");
    desk.click("design-vision");
    desk.frame();
    save_capture(&desk.screen, "model-picked", &desk.app)?;
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.click("设计需求");
    desk.context.input.text.push_str("登录页");
    desk.frame();
    desk.click("发送");
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.model.key.id, "design-vision");
    assert_eq!(request.model.tuning.window, Some(262144));
    assert_eq!(request.model.tuning.effort, application::Effort::High);
    Ok(())
}

#[test]
fn narrow_picker_groups_services_and_caps_window_at_reported_capacity() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    let (bridge, _changes) = Bridge::recording();
    desk.app.bridge = bridge;
    let services = &mut desk.app.state.activity.services;
    let mut extra = services[0].clone();
    extra.id = application::ServiceId::new_v4();
    extra.name = "Cloud".into();
    extra.models = vec![application::Model {
        id: "design-pro".into(),
        window: Some(200000),
        max_output: None,
    }]
    .into();
    services.push(extra);
    desk.click("切换模型");
    desk.frame();
    desk.click("design-pro");
    desk.click("切换模型");
    desk.frame();
    save_capture(&desk.screen, "model-level-one", &desk.app)?;
    assert!(!visible(&desk, "High"));
    desk.click("调整 design-pro");
    desk.frame();
    assert_cascade(&desk, "调整 design-pro", 750.);
    assert!(visible(&desk, "自动 · 200K"));
    assert!(!visible(&desk, "256K"));
    desk.click("128K");
    assert_checked(&desk, &["design-pro", "128K", "默认"]);
    save_capture(&desk.screen, "model-cascade-narrow", &desk.app)?;
    desk.click("管理模型");
    desk.frame();
    assert!(desk.app.panels.settings.is_some());
    save_capture(&desk.screen, "model-services", &desk.app)?;
    Ok(())
}

#[test]
fn many_models_keep_search_and_arrow_does_not_switch_the_active_model() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    desk.context = Context::new(Theme {
        motion: 0.,
        ..Theme::dark()
    });
    for _ in 0..3 {
        desk.frame();
    }
    let (bridge, _changes) = Bridge::recording();
    desk.app.bridge = bridge;
    let service = &mut desk.app.state.activity.services[0];
    let mut models = service.models.to_vec();
    for n in 1..=10 {
        models.push(application::Model::from(
            format!("studio-vision-latest-preview-{n}").as_str(),
        ));
    }
    service.models = models.into();
    desk.click("切换模型");
    desk.click("搜索模型");
    desk.context.input.text.push_str("preview-10");
    desk.frame();
    desk.frame();
    save_capture(&desk.screen, "model-filter", &desk.app)?;
    desk.click("调整 studio-vision-latest-preview-10");
    desk.click("Medium");
    assert_cascade(&desk, "调整 studio-vision-latest-preview-10", 750.);
    save_capture(&desk.screen, "model-cascade-dark", &desk.app)?;
    desk.click("切换模型");
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.click("设计需求");
    desk.context.input.text.push_str("登录页");
    desk.frame();
    desk.click("发送");
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.model.key.id, "design-vision");
    assert_eq!(request.model.tuning.effort, application::Effort::Default);
    Ok(())
}

fn visible(desk: &Desk, label: &str) -> bool {
    desk.context
        .accessibility()
        .nodes
        .iter()
        .any(|(_, n)| n.label() == Some(label))
}

fn assert_cascade(desk: &Desk, arrow: &str, width: f32) {
    let nodes = desk.context.accessibility().nodes;
    let bounds = |label: &str| {
        desk.find(label);
        nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .unwrap()
            .1
            .bounds()
            .unwrap()
    };
    let canvas = desk.app.stage.frame.as_ref().unwrap().area;
    assert!(bounds("管理模型").x0 >= f64::from(canvas.x + canvas.width));
    for label in ["128K", "High"] {
        let option = bounds(label);
        assert!(bounds(arrow).x1 < option.x0, "{arrow}, {option:?}");
        assert!(option.x1 <= f64::from(width));
    }
}

#[test]
fn hovering_another_service_keeps_both_levels_visible() -> Result<()> {
    let mut desk = Desk::new(1240., 800.)?;
    desk.app.panels.right = 480.;
    let (bridge, _changes) = Bridge::recording();
    desk.app.bridge = bridge;
    let services = &mut desk.app.state.activity.services;
    for (name, ids) in [
        (
            "Relay",
            vec!["vision-flash-1017", "vision-flash-1214", "vision-pro"],
        ),
        ("Cloud", vec!["nova-4.7", "nova-4.7-build-fast"]),
        ("Local", vec!["design-compact"]),
    ] {
        let mut extra = services[0].clone();
        extra.id = application::ServiceId::new_v4();
        extra.name = name.into();
        extra.models = ids
            .into_iter()
            .map(|id| application::Model {
                id: id.into(),
                window: Some(1_000_000),
                max_output: None,
            })
            .collect::<Vec<_>>()
            .into();
        services.push(extra);
    }
    desk.frame();
    desk.click("切换模型");
    desk.click("vision-flash-1214");
    desk.click("切换模型");
    desk.context.input.pointer = Some(desk.find("vision-flash-1214"));
    desk.frame();
    desk.frame();
    assert_cascade(&desk, "调整 vision-flash-1214", 1240.);
    desk.click("272K");
    desk.click("High");
    desk.context.input.pointer = Some(desk.find("vision-flash-1214"));
    desk.frame();
    assert_checked(&desk, &["vision-flash-1214", "272K", "High"]);
    save_capture(&desk.screen, "model-cascade-services", &desk.app)?;
    Ok(())
}

fn assert_checked(desk: &Desk, expected: &[&str]) {
    let nodes = desk.context.accessibility().nodes;
    let checked = nodes
        .iter()
        .filter(|(_, n)| {
            n.role() == cpui::accesskit::Role::MenuItemCheckBox
                && n.toggled() == Some(cpui::accesskit::Toggled::True)
        })
        .filter_map(|(_, n)| n.label())
        .collect::<Vec<_>>();
    assert_eq!(checked, expected);
}

#[test]
fn minimum_panel_keeps_options_bound_to_the_hovered_model() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    desk.app.panels.right = 300.;
    desk.frame();
    desk.click("切换模型");
    desk.click("调整 design-small");
    desk.click("Medium");
    assert_cascade(&desk, "调整 design-small", 750.);
    assert_checked(&desk, &["design-vision", "自动", "Medium"]);
    desk.click("调整 design-vision");
    assert_checked(&desk, &["design-vision", "自动", "默认"]);
    desk.click("调整 design-small");
    assert_checked(&desk, &["design-vision", "自动", "Medium"]);
    desk.context.input.push_key(Key::Escape);
    desk.frame();
    desk.frame();
    assert!(!visible(&desk, "High") && !visible(&desk, "管理模型"));
    Ok(())
}

#[test]
fn reopened_workbench_restores_selection_and_tuning_for_each_model() -> Result<()> {
    let mut desk = Desk::new(1060., 720.)?;
    desk.click("切换模型");
    desk.click("调整 design-vision");
    desk.click("256K");
    desk.click("High");
    desk.click("调整 design-small");
    desk.click("Medium");
    desk.click("design-small");
    drop(desk.app);
    desk.app = workbench(Host::open(desk._root.path())?)?;
    desk.context = Context::new(Theme {
        motion: 0.,
        ..Theme::light()
    });
    for _ in 0..3 {
        desk.frame();
    }
    desk.click("切换模型");
    desk.click("调整 design-small");
    assert_checked(&desk, &["design-small", "自动", "Medium"]);
    desk.click("调整 design-vision");
    assert_checked(&desk, &["design-small", "256K", "High"]);
    Ok(())
}
