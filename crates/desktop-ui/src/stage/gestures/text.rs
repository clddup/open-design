use super::*;

fn editing() -> Result<Desk> {
    let mut desk = Desk::new(750., 500.)?;
    let at = desk.point(100., 52.);
    desk.drag(at, at);
    desk.click("编辑选区");
    desk.click("编辑文字");
    assert_eq!(desk.app.text, "立即开始");
    desk.app.text = "我的修改".into();
    desk.frame();
    Ok(desk)
}

// Commit through the real host while the UI still has the old text open.
fn intervene(desk: &mut Desk, id: &str, action: Action, refresh: bool) -> Result<()> {
    let mut other = Host::open(desk._root.path())?;
    let mut scope = desk.app.selection();
    scope.ids = vec![id.into()];
    other.handle(Command::Change(scope, action))?;
    let (bridge, state) = Bridge::start(other)?;
    desk.app.bridge = bridge;
    if refresh {
        desk.app.state = state;
        desk.app
            .canvas
            .selected
            .retain(|id| desk.app.state.scene.has(id));
        desk.frame();
    }
    Ok(())
}

#[test]
fn deleted_target_keeps_a_copyable_draft_without_recreating_it() -> Result<()> {
    let mut d = editing()?;
    intervene(&mut d, "primary", Action::Delete, true)?;
    d.context.input.push_key(Key::Enter);
    d.frame();
    assert_eq!(d.app.text, "我的修改");
    assert!(d.app.canvas.selected.is_empty());
    assert!(!d.app.panels.saving_text);
    d.click("取消");
    assert!(d.app.panels.edit_text.is_none());
    assert_eq!(d.app.state.revision, 2);
    Ok(())
}

#[test]
fn double_click_uses_the_same_conflict_check_for_plain_text() -> Result<()> {
    let mut d = Desk::new(750., 500.)?;
    let at = d.point(550., 180.);
    d.drag(at, at);
    d.drag(at, at);
    assert_eq!(d.app.text, "private sample");
    d.app.text = "改字".into();
    intervene(&mut d, "ink", Action::Text("已更新".into()), true)?;
    d.click("载入新版");
    assert_eq!(d.app.text, "已更新");
    assert_eq!(d.app.state.revision, 2);
    Ok(())
}

#[test]
fn enter_cannot_overwrite_a_concurrent_change_to_the_same_label() -> Result<()> {
    let mut d = editing()?;
    intervene(&mut d, "primary", Action::Text("新版本".into()), true)?;
    d.context.input.push_key(Key::Enter);
    d.frame();
    assert_eq!(d.app.text, "我的修改");
    assert_eq!(d.app.state.scene.text("primary"), Some("新版本"));
    save_capture(&d.screen, "text-conflict", &d.app)?;
    d.click("覆盖新版");
    d.until_revision(3);
    assert_eq!(d.app.state.scene.text("primary"), Some("我的修改"));
    assert!(d.app.panels.edit_text.is_none());
    d.click("撤销");
    d.until_revision(4);
    assert_eq!(d.app.state.scene.text("primary"), Some("新版本"));
    Ok(())
}

#[test]
fn unrelated_edits_do_not_interrupt_typing() -> Result<()> {
    let mut d = editing()?;
    intervene(&mut d, "secondary", Action::Text("另一项".into()), true)?;
    d.context.input.push_key(Key::Enter);
    d.frame();
    d.until_revision(3);
    assert_eq!(d.app.state.scene.text("secondary"), Some("另一项"));
    assert_eq!(d.app.state.scene.text("primary"), Some("我的修改"));
    Ok(())
}

#[test]
fn a_revision_race_on_submit_preserves_the_draft_and_allows_reloading() -> Result<()> {
    let mut d = editing()?;
    intervene(&mut d, "primary", Action::Text("新版本".into()), false)?;
    d.context.input.push_key(Key::Enter);
    let start = Instant::now();
    while d.app.state.revision < 2 {
        d.context.frame(&mut d.screen, &mut d.app);
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(8));
    }
    assert!(d.app.notice.contains("版本已经变化"));
    d.app.notice.clear();
    assert_eq!(d.app.text, "我的修改");
    d.frame();
    d.click("载入新版");
    assert_eq!(d.app.text, "新版本");
    assert_eq!(d.app.state.revision, 2);
    Ok(())
}
