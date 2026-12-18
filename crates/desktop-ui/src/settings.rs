use super::*;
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
    anthropic: bool,
    endpoint: String,
    models: String,
    key: String,
}

impl Workbench {
    pub(super) fn open_settings(&mut self, ui: &mut Ui<'_>) {
        self.canvas.cancel();
        self.panels.settings = Some(Settings::default());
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
                    ui.scroll().w(width).h_fill().py(32).gap(14).children(|ui| {
                        match self.section {
                            Section::Models => close |= self.models(ui, app),
                            Section::External => self.access.show(ui, app),
                        }
                    });
                });
            });
        });
        !close
    }

    fn models(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) -> bool {
        ui.text("模型服务").text_size(21).font_semibold();
        if !app.state.activity.models.is_empty() {
            ui.text(format!("当前服务：{}", app.state.activity.service))
                .muted()
                .truncate();
        }
        ui.separator();
        self.fields(ui);
        let busy = !app.state.activity.running.is_empty();
        if busy {
            ui.text("请等待设计任务结束后再更换模型服务。")
                .muted()
                .text_sm();
        }
        if ui
            .button("应用至本次启动")
            .primary()
            .disabled(busy || self.models.trim().is_empty() || self.endpoint.trim().is_empty())
            .clicked()
        {
            app.composer.reset_model();
            app.send(
                ui,
                Command::Configure {
                    provider: if self.anthropic {
                        "anthropic"
                    } else {
                        "openai"
                    }
                    .into(),
                    endpoint: self.endpoint.trim().into(),
                    models: std::mem::take(&mut self.models),
                    key: std::mem::take(&mut self.key),
                },
            );
            return true;
        }
        false
    }

    fn fields(&mut self, ui: &mut Ui<'_>) {
        ui.text("协议").muted().text_sm();
        ui.row().gap(6).children(|ui| {
            for (is_anthropic, name) in [(false, "OpenAI 兼容"), (true, "Anthropic")] {
                let button = ui.button(name).small();
                if if is_anthropic == self.anthropic {
                    button.primary().clicked()
                } else {
                    button.outline().clicked()
                } {
                    self.anthropic = is_anthropic;
                }
            }
        });
        let hint = if self.anthropic {
            "https://…/v1/messages"
        } else {
            "https://…/v1/chat/completions"
        };
        ui.text("完整请求地址").text_sm().muted();
        ui.text_input(&mut self.endpoint).w_fill().placeholder(hint);
        ui.text("模型名称").text_sm().muted();
        ui.text_input(&mut self.models)
            .w_fill()
            .placeholder("多个模型用英文逗号分隔");
        ui.text("API Key").text_sm().muted();
        ui.text_input(&mut self.key)
            .password()
            .w_fill()
            .placeholder("本机服务可留空");
        ui.separator();
        ui.text("仅本次启动有效，不写入工作区。应用设置不会发送请求。")
            .text_sm()
            .muted();
        ui.text(
            "发送消息后，所选服务将收到会话上下文、引用资料、作品结构和预览。按需视觉复核会单独请求同一模型，可能额外计费。仅使用你信任的服务。",
        )
        .text_sm()
        .muted();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Offscreen, Theme};

    fn grant(host: &mut Host) -> Result<()> {
        let design = host.snapshot()?.current.design;
        host.handle(Command::Change(
            Selection {
                design: design.clone(),
                base: 0,
                ids: vec![],
            },
            Action::Artboard,
        ))?;
        host.handle(Command::Grant {
            design,
            client: "Test Client".into(),
            board: None,
        })?;
        Ok(())
    }

    #[test]
    fn external_connections_belong_to_settings_not_the_workbench() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut host = Host::open(dir.path())?;
        grant(&mut host)?;
        host.handle(Command::New { reuse: false })?;
        let mut app = workbench(host)?;
        let mut target = Offscreen::new(1060., 720., 1.).unwrap();
        let mut context = Context::new(Theme::light());
        let mut labels = |app: &mut Workbench| {
            for _ in 0..3 {
                context.frame(&mut target, app);
            }
            context
                .accessibility()
                .nodes
                .into_iter()
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let workspace = labels(&mut app);
        assert!(workspace.iter().any(|s| s == "设置"));
        assert!(!workspace.iter().any(|s| s.contains("MCP")));
        app.panels.settings = Some(Settings {
            section: Section::External,
            ..Default::default()
        });
        let settings = labels(&mut app);
        for action in [
            "外部 Agent（MCP）",
            "撤销授权",
            "复制连接配置",
            "返回工作台",
        ] {
            assert!(
                settings.iter().any(|s| s == action),
                "{action}: {settings:?}"
            );
        }
        assert!(!settings.iter().any(|s| s == "创建只读连接"));
        app.panels.settings = None;
        assert!(!labels(&mut app).iter().any(|s| s.contains("MCP")));
        Ok(())
    }

    #[test]
    fn adding_a_client_requires_an_explicit_scope() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut host = Host::open(dir.path())?;
        grant(&mut host)?;
        let mut app = workbench(host)?;
        let mut settings = Settings {
            section: Section::External,
            ..Default::default()
        };
        settings.access = share::Connections::named(&app.state.current.design);
        app.panels.settings = Some(settings);
        let mut target = Offscreen::new(1060., 720., 1.).unwrap();
        let mut context = Context::new(Theme::light());
        for _ in 0..3 {
            context.frame(&mut target, &mut app);
        }
        stage::save_capture(&target, "external-connections")?;
        assert!(
            context
                .accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("创建只读连接") && n.is_disabled())
        );
        assert_eq!(app.state.grants.len(), 1);
        Ok(())
    }
}
