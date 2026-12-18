use super::*;
use cpui::{Context, Offscreen, Theme};
use std::time::{Duration, Instant};

struct Desk {
    app: Workbench,
    context: Context,
    screen: Offscreen,
    _root: tempfile::TempDir,
}

impl Desk {
    fn new(width: f32, height: f32) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let mut host = Host::open(root.path())?;
        let path = root.path().join("Components.opendesign");
        std::fs::write(
            &path,
            include_bytes!("../../../../tests/fixtures/reusable.json"),
        )?;
        host.handle(Command::Import(path))?;
        host.handle(Command::Configure {
            provider: "responses".into(),
            endpoint: "http://127.0.0.1:1/v1".into(),
            models: "design-vision,design-small".into(),
            key: String::new(),
        })?;
        let mut desk = Self {
            app: workbench(host)?,
            context: Context::new(Theme {
                motion: 0.,
                ..Theme::light()
            }),
            screen: Offscreen::new(width, height, 1.).unwrap(),
            _root: root,
        };
        for _ in 0..3 {
            desk.frame();
        }
        Ok(desk)
    }

    fn frame(&mut self) {
        self.context.frame(&mut self.screen, &mut self.app);
        assert!(self.app.notice.is_empty(), "{}", self.app.notice);
    }

    fn find(&self, label: &str) -> (f32, f32) {
        let nodes = self.context.accessibility().nodes;
        let rect = nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .unwrap_or_else(|| {
                panic!(
                    "{label} not found: {:?}",
                    nodes
                        .iter()
                        .filter_map(|(_, n)| n.label())
                        .collect::<Vec<_>>()
                )
            })
            .1
            .bounds()
            .unwrap();
        (
            ((rect.x0 + rect.x1) * 0.5) as f32,
            ((rect.y0 + rect.y1) * 0.5) as f32,
        )
    }

    fn click(&mut self, label: &str) {
        let point = self.find(label);
        self.drag(point, point);
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.context.input.pointer = Some(from);
        self.context.input.pressed = true;
        self.context.input.down = true;
        self.frame();
        self.context.input.pointer = Some(to);
        self.context.input.down = true;
        self.frame();
        self.context.input.down = false;
        self.context.input.released = true;
        self.frame();
        self.frame();
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let area = self.app.stage.frame.as_ref().unwrap().area;
        let view = self.app.canvas.view;
        (
            area.x + view.x + x * view.zoom,
            area.y + view.y + y * view.zoom,
        )
    }

    fn until_revision(&mut self, revision: u64) {
        let start = Instant::now();
        while self.app.state.revision < revision {
            self.frame();
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "missing revision {revision}"
            );
            std::thread::sleep(Duration::from_millis(8));
        }
    }
}

#[test]
fn selection_follows_the_prompt_and_can_be_dismissed() -> Result<()> {
    let mut desk = Desk::new(1240., 760.)?;
    let point = desk.point(100., 52.);
    desk.drag(point, point);
    assert_eq!(desk.app.canvas.selected, ["primary"]);
    desk.click("仅改选区");
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.click("设计需求");
    desk.context.input.text.push_str("把这个按钮改成深绿色");
    desk.frame();
    save_capture(&desk.screen, "selection", &desk.app)?;
    desk.context
        .input
        .push_shortcut(cpui::Shortcut::command(Key::Enter));
    desk.frame();
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.model, "design-vision");
    assert_eq!(request.scope.ids, ["primary"]);
    assert_eq!(request.scope.base, 1);
    assert!(request.restrict && request.region.is_none());
    assert_eq!(request.text, "把这个按钮改成深绿色");
    desk.click("移除指示");
    assert!(desk.app.canvas.selected.is_empty());
    assert!(desk.app.canvas.region.is_none());
    Ok(())
}

#[test]
fn narrow_window_regions_and_edit_menu_use_the_same_canvas() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    desk.click("圈定");
    desk.drag(desk.point(15., 15.), desk.point(390., 172.));
    let [x, y, w, h] = desk.app.canvas.region_xywh().expect("region");
    for (got, want) in [x, y, w, h].into_iter().zip([15., 15., 375., 157.]) {
        assert!((got - want).abs() < 0.01);
    }
    save_capture(&desk.screen, "region", &desk.app)?;
    desk.click("移除指示");
    let at = desk.point(130., 120.);
    desk.drag(at, at);
    assert_eq!(desk.app.canvas.selected, ["secondary"]);
    desk.click("编辑选区");
    save_capture(&desk.screen, "object-menu", &desk.app)?;
    desk.click("删除");
    desk.until_revision(2);
    assert!(!desk.app.state.scene.has("secondary"));
    desk.click("撤销");
    desk.until_revision(3);
    assert!(desk.app.state.scene.has("secondary"));
    Ok(())
}

#[test]
fn toolbar_text_is_opt_in_and_commits_one_revision() -> Result<()> {
    let mut desk = Desk::new(1100., 700.)?;
    assert!(desk.app.panels.edit_text.is_none());
    desk.click("添加文字");
    assert!(desk.app.panels.edit_text.is_some());
    desk.context.input.text.push_str("新的标题");
    desk.frame();
    assert_eq!(desk.app.text, "新的标题");
    desk.context.input.push_key(Key::Enter);
    desk.frame();
    desk.until_revision(2);
    assert!(desk.app.panels.edit_text.is_none());
    desk.click("撤销");
    desk.until_revision(3);
    assert!(!desk.app.state.can_undo);
    Ok(())
}

#[test]
fn export_formats_only_appear_when_requested() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    let has_png = |desk: &Desk| {
        desk.context
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("PNG"))
    };
    assert!(!has_png(&desk));
    desk.click("导出");
    assert!(has_png(&desk));
    desk.context.input.push_key(Key::Escape);
    desk.frame();
    assert!(!has_png(&desk));
    Ok(())
}

#[test]
fn ime_and_plain_enter_do_not_send_but_the_button_sends_the_world_region() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    desk.click("圈定");
    desk.drag(desk.point(15., 15.), desk.point(390., 172.));
    let world = desk.app.canvas.region_xywh();
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.click("设计需求");
    desk.context.input.text.push_str("这里");
    desk.frame();
    desk.context.input.preedit = "tai".into();
    desk.context
        .input
        .push_shortcut(cpui::Shortcut::command(Key::Enter));
    desk.frame();
    desk.context.input.preedit.clear();
    desk.context.input.push_key(Key::Enter);
    desk.frame();
    desk.context.input.text.push_str("太挤了");
    desk.frame();
    assert!(requests.try_recv().is_err());
    desk.click("发送");
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.region, world);
    assert!(request.scope.ids.is_empty() && !request.restrict);
    assert_eq!(request.text, "这里\n太挤了");
    Ok(())
}

#[test]
fn new_conversation_shortcut_reveals_and_focuses_the_prompt_without_a_sidebar() -> Result<()> {
    let mut desk = Desk::new(750., 500.)?;
    desk.click("会话");
    assert!(desk.app.panels.hide_right);
    let previous = desk.app.state.current.id.clone();
    desk.context
        .input
        .push_shortcut(cpui::Shortcut::command('n'));
    desk.frame();
    let start = Instant::now();
    while desk.app.state.current.id == previous {
        desk.frame();
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "missing new session"
        );
    }
    assert!(desk.app.state.scene.empty());
    desk.frame();
    desk.context.input.text.push_str("新设计");
    desk.frame();
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.context
        .input
        .push_shortcut(cpui::Shortcut::command(Key::Enter));
    desk.frame();
    let (_, Command::Send(request), _) = requests.try_recv()? else {
        panic!("missing send")
    };
    assert_eq!(request.conversation, desk.app.state.current.id);
    assert_eq!(request.text, "新设计");
    Ok(())
}

#[test]
fn duplicate_shortcut_is_scoped_to_canvas_focus() -> Result<()> {
    let mut desk = Desk::new(1100., 700.)?;
    let at = desk.point(130., 120.);
    desk.drag(at, at);
    let (bridge, requests) = Bridge::recording();
    desk.app.bridge = bridge;
    desk.context
        .input
        .push_shortcut(cpui::Shortcut::command('d'));
    desk.frame();
    let (_, Command::Change(scope, Action::Copy), _) = requests.try_recv()? else {
        panic!("missing copy")
    };
    assert_eq!(scope.ids, ["secondary"]);
    desk.click("设计需求");
    desk.context
        .input
        .push_shortcut(cpui::Shortcut::command('d'));
    desk.frame();
    assert!(requests.try_recv().is_err());
    Ok(())
}

#[test]
fn session_menu_can_rename_and_still_open_model_preferences() -> Result<()> {
    let mut desk = Desk::new(1000., 670.)?;
    desk.click("会话选项");
    desk.click("重命名");
    assert!(desk.app.panels.rename.is_some());
    desk.app.panels.rename = Some("小屏测试".into());
    desk.frame();
    desk.click("保存名称");
    let start = Instant::now();
    while desk.app.state.current.title != "小屏测试" {
        desk.frame();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    desk.click("会话选项");
    desk.click("模型设置");
    assert!(desk.app.panels.settings.is_some());
    Ok(())
}
