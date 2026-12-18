use super::*;

#[test]
fn composer_keeps_preferences_per_model() -> Result<()> {
    let mut desk = Desk::new(1060., 720.)?;
    desk.click("切换模型");
    desk.frame();
    save_capture(&desk.screen, "model-menu", &desk.app)?;
    desk.click("上下文窗口");
    desk.frame();
    save_capture(&desk.screen, "model-window", &desk.app)?;
    desk.click("256K");
    desk.click("思考强度");
    desk.click("高");
    desk.click("design-small");
    desk.frame();
    save_capture(&desk.screen, "model-small", &desk.app)?;
    desk.click("design-vision");
    desk.frame();
    save_capture(&desk.screen, "model-picked", &desk.app)?;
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
    assert_eq!(request.model.tuning.window, Some(262144));
    assert_eq!(request.model.tuning.effort, application::Effort::High);
    Ok(())
}

#[test]
fn narrow_picker_groups_services_and_caps_window_at_reported_capacity() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    let services = &mut desk.app.state.activity.services;
    let mut extra = services[0].clone();
    extra.id = application::ServiceId::new_v4();
    extra.name = "Cloud".into();
    extra.models = vec![application::Model {
        id: "design-pro".into(),
        window: Some(200000),
    }]
    .into();
    services.push(extra);
    desk.click("切换模型");
    desk.frame();
    desk.click("design-pro");
    desk.frame();
    save_capture(&desk.screen, "model-groups", &desk.app)?;
    desk.click("上下文窗口");
    desk.frame();
    let nodes = desk.context.accessibility().nodes;
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("自动 · 200K")));
    assert!(!nodes.iter().any(|(_, n)| n.label() == Some("256K")));
    desk.click("128K");
    desk.click("管理模型");
    desk.frame();
    assert!(desk.app.panels.settings.is_some());
    save_capture(&desk.screen, "model-services", &desk.app)?;
    Ok(())
}
