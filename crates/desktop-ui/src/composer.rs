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
    pub(super) fn accepted(&mut self, id: &str, text: &str) {
        if self.drafts.get(id).is_some_and(|draft| draft == text) {
            self.drafts.remove(id);
        }
    }

    pub(super) fn reset_model(&mut self) {
        self.model = 0;
    }
}

impl Workbench {
    pub(super) fn compose(&mut self, ui: &mut Ui<'_>) {
        self.model_picker(ui);
        self.scope_controls(ui);
        let session = self.state.current.id.clone();
        let run = self.state.activity.current_run.clone();
        let model = self.state.activity.models.get(self.composer.model).cloned();
        let text = self.composer.drafts.entry(session.clone()).or_default();
        ui.text_input(text)
            .w_fill()
            .multiline(3)
            .placeholder(if run.is_some() {
                "补充要求，将停止原任务并从当前设计继续…"
            } else {
                "描述想要的设计，或指出需要调整的地方…"
            });
        let disabled = model.is_none() || text.trim().is_empty() || self.state.preview.is_some();
        let (stop, send) = send_controls(ui, run.is_some(), disabled);
        if stop && let Some(id) = run {
            self.send(ui, Command::Stop(id));
        } else if send && let Some(model) = model {
            let request = Request {
                conversation: session,
                model,
                text: text.clone(),
                restrict: self.composer.restrict,
                region: self.canvas.region_xywh(),
                scope: Selection {
                    design: self.state.current.design.clone(),
                    base: self.state.revision,
                    ids: self.canvas.selected.clone(),
                },
            };
            self.send(
                ui,
                match run {
                    Some(id) => Command::Redirect(id, request),
                    None => Command::Send(request),
                },
            );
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
        let mut open = false;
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
            open = ui.button("模型设置").small().outline().clicked();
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
        if open {
            self.open_settings(ui);
        }
    }
}

fn send_controls(ui: &mut Ui<'_>, running: bool, disabled: bool) -> (bool, bool) {
    let mut send = false;
    let mut stop = false;
    ui.row().w_fill().gap(8).children(|ui| {
        let label = if running {
            stop = ui.button("停止生成").outline().clicked();
            "补充并继续"
        } else {
            "发送"
        };
        send = ui
            .button(label)
            .primary()
            .w_fill()
            .disabled(disabled)
            .clicked();
    });
    (stop, send)
}
