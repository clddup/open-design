use super::*;
mod models;
use cpui::{IconName, Key};

#[derive(Default, PartialEq, Copy, Clone, Hash)]
enum Section {
    #[default]
    Models,
    External,
}

#[derive(Default)]
pub(super) struct Settings {
    section: Section,
    access: share::Connections,
    models: models::Form,
}

impl Workbench {
    pub(super) fn open_settings(&mut self, ui: &mut Ui<'_>) {
        self.canvas.cancel();
        self.cancel_movement(ui);
        self.panels.settings = Some(Settings {
            models: models::Form::open(self),
            ..Default::default()
        });
        ui.request_repaint();
    }
}

impl Settings {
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
                    ui.sidebar_item(&mut self.section, Section::Models, "模型服务")
                        .icon(IconName::Cpu);
                    ui.sidebar_item(&mut self.section, Section::External, "外部 Agent（MCP）")
                        .icon(IconName::Link);
                });
            ui.column().fill().items_center().children(|ui| {
                ui.key(self.section, |ui| {
                    ui.scroll().w(width).h_fill().py(40).gap(18).children(|ui| {
                        match self.section {
                            Section::Models => self.models.show(ui, app),
                            Section::External => self.access.show(ui, app),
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
        for label in ["MCP 服务", "复制配置", "返回工作台"] {
            assert!(labels.iter().any(|s| s == label), "{labels:?}");
        }
        for old in ["客户端备注", "读取范围", "创建只读连接", "添加只读连接"] {
            assert!(!labels.iter().any(|s| s == old));
        }
        app.state.grants.clear();
        assert!(
            !render(&mut app, "external-off")?
                .iter()
                .any(|s| s == "复制配置")
        );
        Ok(())
    }

    #[test]
    fn protocol_and_model_are_selectable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut host = Host::open(dir.path())?;
        host.handle(Command::Configure {
            options: Default::default(),
            provider: "responses".into(),
            endpoint: "https://api.openai.com/v1".into(),
            models: "design-large,design-small".into(),
            key: "fixture".into(),
        })?;
        let mut app = workbench(host)?;
        app.panels.settings = Some(Settings {
            models: models::Form::open(&app),
            ..Default::default()
        });
        let labels = render(&mut app, "model-settings")?;
        for label in ["API 格式", "选择模型", "应用"] {
            assert!(labels.iter().any(|s| s == label), "{labels:?}");
        }
        assert!(!labels.iter().any(|s| s.contains("fixture")));
        Ok(())
    }
}
