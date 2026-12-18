use super::*;

#[derive(Default)]
pub(super) struct Settings {
    anthropic: bool,
    endpoint: String,
    models: String,
    key: String,
}

impl Workbench {
    pub(super) fn settings(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("模型服务").font_semibold();
            ui.spacer();
            if ui.button("取消").small().ghost().clicked() {
                self.panels.settings = None;
            }
        });
        let Some(form) = &mut self.panels.settings else {
            return;
        };
        ui.scroll().fill().gap(8).children(|ui| form.fields(ui));
        if ui
            .button("应用至本次启动")
            .primary()
            .w_fill()
            .disabled(
                !self.state.activity.running.is_empty()
                    || form.models.trim().is_empty()
                    || form.endpoint.trim().is_empty(),
            )
            .clicked()
        {
            let config = std::mem::take(form);
            self.panels.settings = None;
            self.composer.reset_model();
            self.send(
                ui,
                Command::Configure {
                    provider: if config.anthropic {
                        "anthropic"
                    } else {
                        "openai"
                    }
                    .into(),
                    endpoint: config.endpoint.trim().to_owned(),
                    models: config.models,
                    key: config.key,
                },
            );
        }
    }
}

impl Settings {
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
