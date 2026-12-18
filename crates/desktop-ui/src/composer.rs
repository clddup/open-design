use super::*;
use application::Request;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Composer {
    drafts: HashMap<String, String>,
    model: usize,
    restrict: bool,
}

impl Composer {
    pub(super) fn reset_model(&mut self) {
        self.model = 0;
    }
}

impl Workbench {
    pub(super) fn compose(&mut self, ui: &mut Ui<'_>) {
        self.references(ui);
        self.model_picker(ui);
        self.scope_controls(ui);
        let session = self.state.current.id.clone();
        let activity = &self.state.activity;
        let running = activity.running.contains(&session);
        let ready = !activity.models.is_empty();
        let text = self.composer.drafts.entry(session.clone()).or_default();
        ui.text_input(text)
            .w_fill()
            .multiline(3)
            .placeholder("描述想要的设计，或指出需要调整的地方…");
        if running {
            if ui.button("停止生成").w_fill().clicked() {
                self.send(ui, Command::Stop(session));
            }
        } else if ui
            .button("发送")
            .primary()
            .w_fill()
            .disabled(!ready || text.trim().is_empty() || self.state.preview.is_some())
            .clicked()
        {
            let request = Request {
                conversation: session,
                model: activity.models[self.composer.model].clone(),
                text: std::mem::take(text),
                restrict: self.composer.restrict,
                region: self.canvas.region_xywh(),
                scope: Selection {
                    design: self.state.current.design.clone(),
                    base: self.state.revision,
                    ids: self.canvas.selected.clone(),
                },
            };
            self.send(ui, Command::Send(request));
        }
    }
    fn scope_controls(&mut self, ui: &mut Ui<'_>) {
        if !self.canvas.selected.is_empty() {
            ui.checkbox(&mut self.composer.restrict, "仅修改选区及其子对象");
        } else {
            self.composer.restrict = false;
        }
        if let Some([_, _, w, h]) = self.canvas.region_xywh() {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(format!("指示区域 {w:.0} × {h:.0} · 仅作参考"))
                    .muted()
                    .text_sm();
                ui.spacer();
                if ui.button("×").small().ghost().clicked() {
                    self.canvas.region = None;
                }
            });
        }
    }
    fn model_picker(&mut self, ui: &mut Ui<'_>) {
        let activity = &self.state.activity;
        let ready = !activity.models.is_empty();
        ui.separator();
        ui.row().w_fill().items_center().children(|ui| {
            if let Some(model) = activity.models.get(self.composer.model) {
                if ui
                    .button(model)
                    .small()
                    .ghost()
                    .tooltip(&activity.service)
                    .clicked()
                {
                    self.composer.model = (self.composer.model + 1) % activity.models.len();
                }
            } else {
                ui.text("未配置模型").font_medium();
            }
            ui.spacer();
            if ui.button("模型设置").small().outline().clicked() {
                self.panels.settings = Some(Default::default());
            }
        });
        if ready {
            ui.text(format!(
                "将向 {} 发送会话、设计结构、选区和预览",
                activity.service
            ))
            .muted()
            .text_sm();
        } else {
            ui.text(&activity.service).muted().text_sm();
        }
    }
}
