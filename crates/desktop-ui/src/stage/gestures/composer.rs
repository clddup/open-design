use super::*;

#[test]
fn composer_swaps_one_action_in_place_and_enter_never_stops() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    let send = desk.find("发送");
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.app.state.activity.current_run = Some("active".into());
    desk.frame();
    desk.frame();
    assert_eq!(desk.find("停止生成"), send);
    assert!(
        !desk
            .context
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| matches!(n.label(), Some("发送" | "补充并继续")))
    );
    desk.click("设计需求");
    desk.context.input.push_key(Key::Enter);
    desk.frame();
    assert!(requests.try_recv().is_err());
    desk.click("停止生成");
    assert!(matches!(requests.try_recv()?.1,Command::Stop(id) if id=="active"));
    desk.click("设计需求");
    desk.context.input.text.push_str("改成深色");
    desk.frame();
    desk.frame();
    assert_eq!(desk.find("补充并继续"), send);
    assert!(
        !desk
            .context
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("停止生成"))
    );
    desk.context.input.push_key(Key::Escape);
    desk.frame();
    assert!(matches!(requests.try_recv()?.1,Command::Stop(id) if id=="active"));
    desk.click("设计需求");
    desk.context.input.push_key(Key::Enter);
    desk.frame();
    let (_, Command::Redirect(id, request), _) = requests.try_recv()? else {
        panic!("missing redirect")
    };
    assert_eq!(id, "active");
    assert_eq!(request.text, "改成深色");
    assert!(requests.try_recv().is_err());
    Ok(())
}

struct Paste(Workbench, cpui::ClipboardImage);

impl App for Paste {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.copy_image(self.1.clone());
        self.0.ui(ui);
    }
}

fn paste_image(mut d: Desk) -> Result<Desk> {
    let png = d.app.state.scene.png(240)?;
    let clip = cpui::ClipboardImage::from_png(png).unwrap();
    d.context.input.push_shortcut(cpui::Shortcut::command('v'));
    let mut paste = Paste(d.app, clip);
    d.context.frame(&mut d.screen, &mut paste);
    d.app = paste.0;
    Ok(d)
}

#[test]
fn only_pasting_in_the_prompt_attaches_an_image_and_keeps_the_draft() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    let (bridge, requests) = Bridge::recording();
    d.app.bridge = bridge;
    d.click("搜索会话");
    d = paste_image(d)?;
    assert!(requests.try_recv().is_err());
    d.click("设计需求");
    d.context.input.push_shortcut(cpui::Shortcut::command('v'));
    d.context.input.text.push_str("参考这张图");
    d.frame();
    assert!(requests.try_recv().is_err());
    d = paste_image(d)?;
    let (_, Command::Reference(id, application::Reference::Clipboard(data)), _) =
        requests.try_recv()?
    else {
        panic!("expected a single pasted image")
    };
    assert_eq!(id, d.app.state.current.id);
    assert_eq!(data, d.app.state.scene.png(240)?);
    d.context.input.push_key(Key::Enter);
    d.frame();
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.text, "参考这张图");
    assert!(requests.try_recv().is_err());
    Ok(())
}

fn wait_for_count(d: &mut Desk, count: usize) {
    let start = Instant::now();
    while d.app.state.attachments.len() != count {
        assert!(start.elapsed() < Duration::from_secs(3));
        d.frame();
        std::thread::sleep(Duration::from_millis(8));
    }
    d.frame();
}

#[test]
fn drop_reveals_the_composer_and_shares_thumbnail_cache_with_paste() -> Result<()> {
    let mut d = Desk::new(750., 500.)?;
    d.app.panels.hide_right = true;
    let path = d
        ._root
        .path()
        .join("品牌参考及界面设计需求-最终确认版本-2026.md");
    std::fs::write(&path, "一份设计说明")?;
    d.context.input.dropped.push(path);
    d.frame();
    assert!(!d.app.panels.hide_right);
    wait_for_count(&mut d, 1);
    d.click("设计需求");
    d = paste_image(d)?;
    wait_for_count(&mut d, 2);
    assert_eq!(d.app.state.thumbnails.len(), 1);
    assert!(d.app.state.messages.iter().all(|m| m.references.is_empty()));
    d.find("放到画布");
    save_capture(&d.screen, "composer-attachments", &d.app)?;
    d.click("移除附件 剪贴板图片");
    wait_for_count(&mut d, 1);
    assert!(d.app.state.thumbnails.is_empty());
    assert!(!d.app.state.attachments[0].image);
    Ok(())
}

#[test]
fn plus_opens_one_native_multi_picker_and_returns_focus_to_the_draft() -> Result<()> {
    let mut d = Desk::new(750., 500.)?;
    d.context.input.pointer = Some(d.find("添加附件"));
    d.context.input.pressed = true;
    d.frame();
    d.context.input.released = true;
    let output = d.context.frame(&mut d.screen, &mut d.app);
    let (id, dialog) = output.file_dialog.expect("direct file picker");
    assert_eq!(dialog.kind, cpui::FileDialogKind::OpenFiles);
    let path = d._root.path().join("参考图.png");
    std::fs::write(&path, d.app.state.scene.png(300)?)?;
    let doc = d._root.path().join("需求.txt");
    std::fs::write(&doc, "设计需求")?;
    d.context.input.file_dialog = Some((id, vec![path, doc]));
    d.frame();
    wait_for_count(&mut d, 2);
    assert_eq!(d.app.state.thumbnails.len(), 1);
    let (bridge, requests) = Bridge::recording();
    d.app.bridge = bridge;
    d.context.input.text.push_str("画一张图");
    d.frame();
    d.context.input.push_key(Key::Enter);
    d.frame();
    assert!(matches!(requests.try_recv()?.1,Command::Send(r) if r.text=="画一张图"));
    Ok(())
}

#[test]
fn dragging_files_highlights_the_prompt_and_mixed_design_drop_is_rejected() -> Result<()> {
    let mut d = Desk::new(750., 500.)?;
    d.context = Context::new(Theme {
        motion: 0.,
        ..Theme::dark()
    });
    d.context.input.file_hover = true;
    d.frame();
    d.frame();
    save_capture(&d.screen, "composer-drop", &d.app)?;
    let (bridge, requests) = Bridge::recording();
    d.app.bridge = bridge;
    d.context.input.file_hover = false;
    d.context.input.dropped = vec!["设计.opendesign".into(), "参考图.png".into()];
    d.context.frame(&mut d.screen, &mut d.app);
    assert!(d.app.notice.contains("单独拖入"));
    assert!(requests.try_recv().is_err());
    Ok(())
}

#[test]
fn running_does_not_disable_the_next_attachment_or_its_remove_button() -> Result<()> {
    let mut d = Desk::new(750., 500.)?;
    d.app.state.activity.current_run = Some("active".into());
    d.click("设计需求");
    d = paste_image(d)?;
    wait_for_count(&mut d, 1);
    d.app.state.activity.current_run = Some("active".into());
    d.frame();
    d.click("移除附件 剪贴板图片");
    wait_for_count(&mut d, 0);
    Ok(())
}
