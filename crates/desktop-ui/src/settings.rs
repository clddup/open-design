use super::*;
mod icons;
mod models;
use cpui::{IconName, Key};

#[derive(Default, PartialEq, Copy, Clone, Hash)]
enum Section {
    #[default]
    Models,
    External,
    Icons,
}

#[derive(Default)]
pub(super) struct Settings {
    section: Section,
    access: share::Connections,
    models: models::Form,
    icons: icons::Form,
}

impl Workbench {
    pub(super) fn open_settings(&mut self, ui: &mut Ui<'_>) {
        self.canvas.cancel();
        self.cancel_movement(ui);
        self.panels.settings = Some(Settings::default());
        ui.request_repaint();
    }
}

impl Settings {
    fn navigation(&mut self, ui: &mut Ui<'_>) {
        // Sidebar items use the muted fill for selection; the rail already uses that fill.
        let mut nav = ui.theme();
        let contrast = if nav.is_dark() { 0.15 } else { 0.10 };
        nav.muted = nav.muted.mix(nav.foreground, contrast);
        nav.row_height = nav.row_height.max(32.);
        ui.with_theme(nav, |ui| {
            ui.sidebar_item(&mut self.section, Section::Models, "模型服务")
                .icon(IconName::Cpu);
            ui.sidebar_item(&mut self.section, Section::External, "外部 Agent（MCP）")
                .icon(IconName::Link);
            ui.sidebar_item(&mut self.section, Section::Icons, "图标目录")
                .icon(IconName::Sparkle);
        });
    }

    pub(super) fn show(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) -> bool {
        let mut close = ui.take_key(Key::Escape);
        let width = (ui.window_size().0 - 284.).min(640.);
        ui.row().fill().items_stretch().children(|ui| {
            ui.column()
                .w(220)
                .h_fill()
                .bg_muted()
                .p(16)
                .gap(6)
                .children(|ui| {
                    close |= ui
                        .button("返回工作台")
                        .icon(IconName::ArrowLeft)
                        .ghost()
                        .tooltip("Esc")
                        .clicked();
                    ui.separator();
                    ui.sidebar_label("设置");
                    self.navigation(ui);
                });
            ui.column().fill().items_center().children(|ui| {
                ui.key(self.section, |ui| {
                    ui.scroll().w(width).h_fill().py(40).gap(18).children(|ui| {
                        match self.section {
                            Section::Models => self.models.show(ui, app),
                            Section::External => self.access.show(ui, app),
                            Section::Icons => self.icons.show(ui, app),
                        }
                    });
                });
            });
        });
        !close
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Offscreen, Theme};

    fn render(app: &mut Workbench, name: &str) -> Result<Vec<String>> {
        let mut target = Offscreen::new(1060., 720., 1.).unwrap();
        let mut context = Context::new(Theme::light());
        for _ in 0..3 {
            context.frame(&mut target, app);
        }
        stage::save_capture(&target, name, app)?;
        Ok(context
            .accessibility()
            .nodes
            .into_iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect())
    }

    #[test]
    fn mcp_is_a_single_settings_toggle_even_without_a_design() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut host = Host::open(dir.path())?;
        host.handle(Command::Mcp(true))?;
        let mut app = workbench(host)?;
        assert!(
            !render(&mut app, "workspace")?
                .iter()
                .any(|s| s.contains("MCP"))
        );
        app.panels.settings = Some(Settings {
            section: Section::External,
            ..Default::default()
        });
        let labels = render(&mut app, "external-connections")?;
        for label in ["MCP 服务", "复制接入提示词", "返回工作台"] {
            assert!(labels.iter().any(|s| s == label), "{labels:?}");
        }
        for old in [
            "交付当前作品",
            "复制作品提示词",
            "复制 ID",
            "复制配置",
            "客户端备注",
            "读取范围",
            "创建只读连接",
            "添加只读连接",
        ] {
            assert!(!labels.iter().any(|s| s == old));
        }
        app.state.grants.clear();
        assert!(
            !render(&mut app, "external-off")?
                .iter()
                .any(|s| s == "复制接入提示词")
        );
        Ok(())
    }

    #[test]
    fn protocol_and_model_are_selectable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut host = Host::open(dir.path())?;
        host.handle(Command::Configure(application::Configuration {
            id: None,
            name: "Studio".into(),
            provider: application::Provider::Responses,
            endpoint: "http://127.0.0.1:1234/v1".into(),
            models: vec!["design-large".into(), "design-small".into()],
            key: if cfg!(any(target_os = "macos", windows)) {
                "fixture".into()
            } else {
                String::new()
            },
        }))?;
        let mut app = workbench(host)?;
        app.panels.settings = Some(Settings::default());
        let labels = render(&mut app, "model-settings")?;
        for label in ["添加服务", "编辑 Studio", "启用 Studio"] {
            assert!(labels.iter().any(|s| s == label), "{labels:?}");
        }
        let id = app.state.activity.services.last().unwrap().id;
        drop(app);
        Host::open(dir.path())?.handle(Command::RemoveService(id))?;
        assert!(!labels.iter().any(|s| s.contains("fixture")));
        Ok(())
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use cpui::{Context, Offscreen, Theme};

    fn row(context: &Context, label: &str) -> (usize, usize) {
        let nodes = context.accessibility().nodes;
        let rect = nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .unwrap()
            .1
            .bounds()
            .unwrap();
        (
            (rect.x1 - 9.) as usize,
            ((rect.y0 + rect.y1) * 0.5) as usize,
        )
    }

    fn contrast(target: &Offscreen, (x, y): (usize, usize)) -> u8 {
        let snapshot = target.snapshot();
        let line = y * snapshot.width as usize;
        let background = snapshot.pixels[line + 8] as u8;
        (snapshot.pixels[line + x] as u8).abs_diff(background)
    }

    #[test]
    fn current_settings_page_stays_distinct_from_hover_and_idle() -> Result<()> {
        for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let dir = tempfile::tempdir()?;
            let mut app = workbench(Host::open(dir.path())?)?;
            app.panels.settings = Some(Settings::default());
            let mut target = Offscreen::new(1060., 720., 1.).unwrap();
            let mut ctx = Context::new(Theme {
                motion: 0.,
                ..theme
            });
            for _ in 0..3 {
                ctx.frame(&mut target, &mut app);
            }
            let models = row(&ctx, "模型服务");
            let external = row(&ctx, "外部 Agent（MCP）");
            stage::save_capture(&target, &format!("settings-{name}"), &app)?;
            assert!(contrast(&target, models) >= 16, "{name} selected model");
            assert_eq!(contrast(&target, external), 0);
            ctx.input.pointer = Some((external.0 as f32, external.1 as f32));
            ctx.frame(&mut target, &mut app);
            let hover = contrast(&target, external);
            assert!(
                hover > 0 && hover < contrast(&target, models),
                "{name} hover: {hover}"
            );
            ctx.input.pressed = true;
            ctx.frame(&mut target, &mut app);
            ctx.input.released = true;
            ctx.frame(&mut target, &mut app);
            ctx.input.pointer = None;
            for _ in 0..3 {
                ctx.frame(&mut target, &mut app);
            }
            stage::save_capture(&target, &format!("settings-mcp-{name}"), &app)?;
            assert_eq!(contrast(&target, models), 0, "{name} inactive model");
            assert!(contrast(&target, external) >= 16, "{name} selected MCP");
        }
        Ok(())
    }
}
