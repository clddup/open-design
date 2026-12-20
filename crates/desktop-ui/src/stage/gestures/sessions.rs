use super::*;

fn other_session(desk: &mut Desk) -> storage::Conversation {
    let before = desk.app.state.current.clone();
    desk.click("新建会话");
    let start = Instant::now();
    while desk.app.state.current.id == before.id {
        desk.frame();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    desk.frame();
    before
}

fn context_menu(desk: &mut Desk, id: &str) {
    for y in (120..380).step_by(12) {
        desk.context.input.pointer = Some((175., y as f32));
        desk.frame();
        if desk.app.panels.hovered_session.as_deref() == Some(id) {
            desk.context.input.secondary = true;
            desk.frame();
            desk.frame();
            assert!(desk.app.stage.session_menu_open);
            assert!(desk.app.stage.backdrop.is_some());
            return;
        }
    }
    panic!("missing session row");
}

#[test]
fn right_click_copies_the_target_session_and_design_without_switching() -> Result<()> {
    let mut desk = Desk::new(1160., 720.)?;
    let target = other_session(&mut desk);
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    for (label, expected) in [
        ("复制会话 ID", target.id.clone()),
        ("复制作品 ID", target.design.clone()),
        ("复制作品提示词", application::design_prompt(&target.design)),
    ] {
        context_menu(&mut desk, &target.id);
        if label == "复制会话 ID" {
            save_capture(&desk.screen, "session-menu", &desk.app)?;
        }
        desk.context.input.pointer = Some(desk.find(label));
        desk.context.input.pressed = true;
        desk.context.input.down = true;
        desk.frame();
        desk.context.input.down = false;
        desk.context.input.released = true;
        let output = desk.context.frame(&mut desk.screen, &mut desk.app);
        assert_eq!(output.clipboard, Some(expected));
        desk.frame();
        assert!(desk.app.stage.backdrop.is_none());
        assert!(requests.try_recv().is_err());
    }
    Ok(())
}

#[test]
fn right_click_edits_pins_and_confirms_deletion_of_the_other_row() -> Result<()> {
    let mut desk = Desk::new(1160., 720.)?;
    let target = other_session(&mut desk);
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    context_menu(&mut desk, &target.id);
    desk.click("重命名");
    let (id, title) = desk.app.panels.row_rename.as_mut().unwrap();
    assert_eq!(id, &target.id);
    *title = "登录注册".into();
    desk.frame();
    desk.click("保存名称");
    let (_, Command::Properties(rename), _) = requests.try_recv()? else {
        panic!("missing rename")
    };
    assert_eq!(rename.id, target.id);
    assert_eq!(rename.title, "登录注册");
    context_menu(&mut desk, &target.id);
    desk.click("置顶");
    let (_, Command::Properties(pin), _) = requests.try_recv()? else {
        panic!("missing pin")
    };
    assert_eq!(pin.id, target.id);
    assert!(pin.pinned);
    context_menu(&mut desk, &target.id);
    desk.click("删除会话");
    assert_eq!(desk.app.panels.delete_target.as_ref(), Some(&target.id));
    assert!(requests.try_recv().is_err());
    desk.click("确认删除");
    let (_, Command::Delete(id), _) = requests.try_recv()? else {
        panic!("missing delete")
    };
    assert_eq!(id, target.id);
    assert!(requests.try_recv().is_err());
    Ok(())
}

fn hover_session(desk: &mut Desk) {
    assert!(
        !desk
            .context
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("删除会话"))
    );

    let mut hovered = false;
    for y in [130., 150., 170., 190., 210., 230., 250., 270., 290.] {
        desk.context.input.pointer = Some((100., y));
        let out = desk.context.frame(&mut desk.screen, &mut desk.app);
        if desk.app.panels.hovered_session.is_some() {
            assert!(
                out.repaint,
                "hover must schedule layout before the first click"
            );
        }
        desk.frame();
        if desk
            .context
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("删除会话"))
        {
            hovered = true;
            break;
        }
    }
    assert!(hovered, "no session row showed its delete action");
}

fn hover_hint(desk: &mut Desk, label: &str) {
    desk.context.input.pointer = Some(desk.find(label));
    settle_hint(desk, label);
}

fn settle_hint(desk: &mut Desk, label: &str) {
    let now = desk.context.input.time.unwrap_or_else(Instant::now);
    for ms in [0, 140, 160] {
        desk.context.input.time = Some(now + Duration::from_millis(ms));
        desk.frame();
    }
    assert!(desk.app.stage.hint, "missing {label} overlay");
    assert!(desk.app.stage.backdrop.is_some());
    desk.find("设计画布");
}

// The fixture is light and empty here. Check the bubble on the canvas side of
// the seam, without relying on a specific font or matching individual glyphs.
fn check_hint_pixels(desk: &Desk, x: f32, y: f32) {
    let area = desk.app.stage.frame.as_ref().unwrap().area;
    let pixels = desk.screen.snapshot();
    let left = (x.max(area.x) * area.scale).ceil() as usize;
    let top = (y.max(area.y) * area.scale).ceil() as usize;
    let dark = pixels
        .pixels
        .chunks_exact(pixels.width as usize)
        .skip(top)
        .take(32)
        .flat_map(|row| &row[left..left + 8])
        .filter(|p| p.to_le_bytes()[..3].iter().all(|v| *v < 90))
        .count();
    assert!(dark > 40, "missing tooltip inside viewport at {left},{top}");
}

#[test]
fn toolbar_hints_cover_the_viewport_without_swallowing_the_next_click() -> Result<()> {
    let mut desk = Desk::new(1160., 720.)?;
    let before = desk.app.canvas.view;
    hover_hint(&mut desk, "选择");
    let (x, y) = desk.find("选择");
    check_hint_pixels(&desk, x, y);
    save_capture(&desk.screen, "hint-select", &desk.app)?;
    let cached = desk.app.stage.backdrop.clone().unwrap();
    for label in ["抓手", "圈定", "新建画板", "撤销", "重做", "放大画布"] {
        hover_hint(&mut desk, label);
        assert_eq!(
            cached.rgba().as_ptr(),
            desk.app.stage.backdrop.as_ref().unwrap().rgba().as_ptr()
        );
    }
    assert_eq!(desk.app.canvas.view, before);
    let point = desk.point(100., 52.);
    desk.drag(point, point);
    assert_eq!(desk.app.canvas.selected, ["primary"]);
    assert!(desk.app.stage.backdrop.is_none());
    Ok(())
}

#[test]
fn session_title_and_trash_hints_crossing_the_canvas_are_composited() -> Result<()> {
    let mut desk = Desk::new(1160., 720.)?;
    let id = &desk.app.state.current.id;
    let row = desk
        .app
        .state
        .conversations
        .iter_mut()
        .find(|c| &c.id == id)
        .unwrap();
    row.title = "这是一段很长的会话标题用来检查跨越边界的提示是否完整显示".into();
    desk.frame();
    desk.frame();
    hover_session(&mut desk);
    let y = desk.find("删除会话").1;
    desk.context.input.pointer = Some((90., y));
    settle_hint(&mut desk, "会话标题");
    let edge = desk.app.stage.frame.as_ref().unwrap().area.x;
    check_hint_pixels(&desk, edge + 60., y + 16.);
    save_capture(&desk.screen, "hint-title", &desk.app)?;
    hover_hint(&mut desk, "删除会话");
    check_hint_pixels(&desk, edge, y + 16.);
    save_capture(&desk.screen, "hint-delete", &desk.app)?;
    desk.context.input.pointer = None;
    desk.frame();
    assert!(desk.app.stage.backdrop.is_none());
    Ok(())
}

#[test]
fn scaled_toolbar_hint_repaints_on_design_change_and_releases_on_exit() -> Result<()> {
    let mut desk = Desk::new(1160., 720.)?;
    desk.screen = Offscreen::new(1160., 720., 1.25).unwrap();
    desk.frame();
    desk.frame();
    let area = desk.app.stage.frame.as_ref().unwrap().area;
    assert_eq!(area.scale, 1.25);
    desk.context.input.pointer = Some((area.x + 22., area.y - 23.));
    settle_hint(&mut desk, "选择");
    check_hint_pixels(&desk, area.x + 22., area.y);
    let before = desk.app.stage.backdrop.clone().unwrap();
    desk.app.canvas.selected = vec!["primary".into()];
    desk.frame();
    desk.frame();
    let after = desk.app.stage.backdrop.as_ref().unwrap();
    assert!(before.rgba() != after.rgba());
    check_hint_pixels(&desk, area.x + 22., area.y);
    desk.context.input.pointer = None;
    desk.frame();
    assert!(desk.app.stage.backdrop.is_none());
    Ok(())
}

#[test]
fn session_delete_is_hover_only_and_confirmation_is_modal() -> Result<()> {
    let mut desk = Desk::new(1000., 670.)?;
    hover_session(&mut desk);
    let trash = desk.find("删除会话");
    desk.context.input.pointer = Some(trash);
    for _ in 0..6 {
        desk.frame();
        assert_eq!(desk.find("删除会话"), trash);
    }
    desk.click("删除会话");
    desk.frame();
    let accessibility = desk.context.accessibility();
    let labels: Vec<_> = accessibility
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label())
        .collect();
    assert!(labels.contains(&"删除会话？"));
    assert!(labels.contains(&"确认删除"));
    assert!(!labels.contains(&"删除后无法恢复"));
    assert!(desk.app.stage.backdrop.is_some());
    save_capture(&desk.screen, "delete-dialog", &desk.app)?;
    let count = desk.app.state.conversations.len();
    desk.click("取消");
    assert!(desk.app.stage.backdrop.is_none());
    assert!(desk.app.panels.delete_target.is_none());
    assert_eq!(desk.app.state.conversations.len(), count);
    desk.find("设计画布");
    Ok(())
}
